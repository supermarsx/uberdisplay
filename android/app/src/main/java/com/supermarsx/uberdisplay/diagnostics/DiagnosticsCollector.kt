package com.supermarsx.uberdisplay.diagnostics

import android.content.Context
import android.content.pm.ApplicationInfo
import android.os.Build
import androidx.core.content.pm.PackageInfoCompat
import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.input.InputStats
import com.supermarsx.uberdisplay.media.DeviceDisplay
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.sonarpen.SonarPenStatus
import com.supermarsx.uberdisplay.sync.DeviceSync
import com.supermarsx.uberdisplay.transport.AccessoryLink
import com.supermarsx.uberdisplay.transport.KnownHosts
import com.supermarsx.uberdisplay.transport.TransportOutbox
import com.supermarsx.uberdisplay.transport.TransportStatus
import com.supermarsx.uberdisplay.transport.UsbTether
import com.supermarsx.uberdisplay.ui.SessionUi
import com.supermarsx.uberdisplay.ui.UsbCheck
import java.net.NetworkInterface

/**
 * Reads the app and the device into a [DiagnosticsReport.Snapshot]. Some of it is slow (the
 * decoder list the first time, the USB debugging checks), so [collect] belongs on a
 * background thread; one instance keeps the slow parts for a few seconds between calls.
 */
class DiagnosticsCollector(context: Context) {
    private val context = context.applicationContext

    private var usb: DiagnosticsReport.Usb? = null
    private var usbAtMs = 0L
    private var app: DiagnosticsReport.App? = null

    fun collect(): DiagnosticsReport.Snapshot {
        val now = System.currentTimeMillis()
        val tether = safe(null) { UsbTether.current() }
        return DiagnosticsReport.Snapshot(
            generatedAtMs = now,
            app = app(),
            transport = transport(tether),
            usb = usb(now, tether),
            video = DiagnosticsReport.Video(
                AppServices.decoderController.getStatus(),
                AppServices.decoderController.lowLatency
            ),
            display = safe(null) { DeviceDisplay.probe(context) },
            input = input(),
            sync = sync(),
            events = Diagnostics.events(),
            recording = Diagnostics.isEnabled(),
            screenTest = com.supermarsx.uberdisplay.screentest.ScreenTestResults.summary()
        )
    }

    private fun app(): DiagnosticsReport.App {
        val prefs = SessionUi.prefs(context)
        val base = app ?: run {
            val info = safe(null) { context.packageManager.getPackageInfo(context.packageName, 0) }
            val debug = context.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
            DiagnosticsReport.App(
                versionName = info?.versionName.orEmpty(),
                versionCode = info?.let { PackageInfoCompat.getLongVersionCode(it) } ?: 0,
                buildType = if (debug) "debug" else "release",
                androidRelease = Build.VERSION.RELEASE.orEmpty(),
                sdk = Build.VERSION.SDK_INT,
                manufacturer = Build.MANUFACTURER.orEmpty(),
                model = Build.MODEL.orEmpty()
            ).also { app = it }
        }
        // Both can change while the screen is open: the PC may rename this device.
        return base.copy(
            deviceName = prefs.getString(DeviceSync.KEY_NAME, null)?.trim().orEmpty(),
            deviceId = safe("") { DeviceProtocol.hex(DeviceSync.deviceId()) },
            battery = safe("") {
                val saver = com.supermarsx.uberdisplay.power.BatterySaver
                saver.describe(context) + (if (saver.exempt(context)) " Not restricted by the system." else " Restricted by system battery optimisation.")
            },
            announcement = safe("") {
                com.supermarsx.uberdisplay.ui.HostText.discovery(context, com.supermarsx.uberdisplay.transport.Discovery.state)
            },
            listener = safe("") {
                val life = com.supermarsx.uberdisplay.ui.ListenerLifecycle
                when {
                    life.idleStopped -> "stopped after ${life.idleStopMinutes} min with no PC"
                    SessionUi.paused -> "paused on a session screen"
                    SessionUi.link() == SessionUi.Link.OFF -> "not running"
                    else -> "running while the app is open"
                }
            }
        )
    }

    private fun transport(tether: UsbTether.Active?): DiagnosticsReport.Transport {
        val settings = SessionUi.settings(context)
        val prefs = SessionUi.prefs(context)
        return DiagnosticsReport.Transport(
            usbMode = settings.usbMode,
            usbKind = settings.usbKind,
            configuredPort = settings.port,
            network = settings.network,
            allow = settings.allow,
            autoListen = prefs.getBoolean("connection_auto_listen", false),
            idleTimeoutSec = settings.idleTimeoutSec,
            listenerState = TransportStatus.tcpState.name,
            listenerPort = TransportStatus.tcpPort,
            accessoryState = TransportStatus.aoapState.name,
            linked = TransportStatus.tcpActive,
            linkTransport = TransportStatus.linkTransport,
            lastHost = TransportStatus.lastHostAddress,
            connections = TransportStatus.tcpConnections,
            rejected = TransportStatus.tcpRejected,
            lastConnectionAtMs = TransportStatus.lastTcpConnectionAt,
            bytesIn = TransportStatus.bytesIn,
            bytesOut = TransportStatus.bytesOut,
            packetsIn = TransportStatus.tcpPacketsIn.toLong(),
            packetsOut = TransportStatus.tcpPacketsOut.toLong(),
            outboxQueued = TransportOutbox.tcpQueue.size(),
            lastDisconnectReason = TransportStatus.lastDisconnectReason,
            lastDisconnectAtMs = TransportStatus.lastDisconnectAt,
            interfaces = interfaces(tether),
            offeredAddresses = safe(emptyList()) { SessionUi.addresses(context) }
        )
    }

    /** Every interface that is not loopback, with all its addresses (IPv4 and IPv6). */
    private fun interfaces(tether: UsbTether.Active?): List<DiagnosticsReport.Iface> = safe(emptyList()) {
        val found = ArrayList<DiagnosticsReport.Iface>()
        val all = NetworkInterface.getNetworkInterfaces() ?: return@safe found
        for (nif in all) {
            if (nif.isLoopback) continue
            val addresses = nif.inetAddresses.toList().mapNotNull { it.hostAddress }
            // Interfaces that are down and hold nothing only add noise.
            if (!nif.isUp && addresses.isEmpty()) continue
            found.add(DiagnosticsReport.Iface(nif.name, nif.isUp, addresses, tether = nif.name == tether?.name))
        }
        found.sortedBy { it.name }
    }

    private fun usb(now: Long, tether: UsbTether.Active?): DiagnosticsReport.Usb {
        val cached = usb
        // The debugging checks may start a process each; a few seconds between them is plenty.
        val slow = if (cached != null && now - usbAtMs < USB_INTERVAL_MS) {
            cached
        } else {
            val signals = safe(null) { UsbCheck.debuggingSignals(context) }
            DiagnosticsReport.Usb(
                cable = safe(false) { UsbCheck.cablePlugged(context) },
                debugSetting = signals?.setting ?: false,
                debugUsbFunction = signals?.usbFunction ?: false,
                debugService = signals?.service ?: false,
                debugBroadcast = signals?.broadcast ?: false,
                usbFunctions = signals?.functions.orEmpty()
            ).also {
                usb = it
                usbAtMs = now
            }
        }
        val accessory = safe(null) { AccessoryLink.status(context) }
        return slow.copy(
            accessorySupported = accessory?.supported ?: true,
            accessoryAttached = accessory?.attached ?: false,
            accessoryPermission = accessory?.permission ?: false,
            accessoryOpen = accessory?.open ?: false,
            accessorySession = accessory?.session ?: false,
            accessoryAwaitingPermission = accessory?.awaitingPermission ?: false,
            accessoryError = accessory?.error,
            tetherInterface = tether?.name,
            tetherAddress = tether?.address
        )
    }

    private fun input(): DiagnosticsReport.Input {
        val prefs = SessionUi.prefs(context)
        return DiagnosticsReport.Input(
            touchEnabled = prefs.getBoolean("input_touch", true),
            penEnabled = prefs.getBoolean("input_pen", true),
            touchPackets = InputStats.touchPackets.get(),
            penPackets = InputStats.penPackets.get(),
            keyPackets = InputStats.keyPackets.get(),
            toolsSeen = InputStats.toolsSeen(),
            sonarPenEnabled = prefs.getBoolean("sonarpen_session", false),
            microphoneAllowed = safe(false) {
                SonarPenStatus.currentStatus(context) == SonarPenStatus.Status.READY
            },
            sonarPenRunning = InputStats.sonarPenRunning,
            sonarPenLastState = InputStats.sonarPenLastState,
            sonarPenButtonPresses = InputStats.sonarPenButtonPresses.get()
        )
    }

    private fun sync(): DiagnosticsReport.Sync {
        val facts = safe(null) { DeviceSync.facts() }
        return DiagnosticsReport.Sync(
            enabled = facts?.enabled ?: false,
            connected = facts?.connected ?: false,
            hostSyncs = facts?.hostSyncs,
            statusText = safe("") { DeviceSync.statusText(context) },
            state = facts?.state,
            problem = facts?.problem,
            stateAtMs = facts?.stateAtMs ?: 0,
            lastKind = facts?.lastKind,
            lastAtMs = facts?.lastAtMs ?: 0,
            profileTimestampMs = facts?.profileTimestampMs ?: 0,
            hosts = safe(emptyList()) { KnownHosts.load(SessionUi.prefs(context)) }
        )
    }

    /** One part that cannot be read must not cost the rest of the report. */
    private inline fun <T> safe(fallback: T, read: () -> T): T = try {
        read()
    } catch (_: Exception) {
        fallback
    }

    private companion object {
        const val USB_INTERVAL_MS = 3_000L
    }
}
