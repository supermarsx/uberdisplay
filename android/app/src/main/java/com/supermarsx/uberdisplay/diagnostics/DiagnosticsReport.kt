package com.supermarsx.uberdisplay.diagnostics

import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.media.DecoderStatus
import com.supermarsx.uberdisplay.media.DecoderTuning
import com.supermarsx.uberdisplay.media.DeviceDisplay
import com.supermarsx.uberdisplay.media.VideoPhase
import com.supermarsx.uberdisplay.transport.KnownHosts
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone

/**
 * Turns a plain [Snapshot] of the app into the text of the diagnostics screen and report.
 * Nothing here touches Android, so it runs in plain JVM tests; gathering the snapshot is
 * [DiagnosticsCollector]'s job.
 */
object DiagnosticsReport {
    data class App(
        val versionName: String,
        val versionCode: Long,
        /** "debug" or "release". */
        val buildType: String,
        val androidRelease: String,
        val sdk: Int,
        val manufacturer: String,
        val model: String,
        /** The friendly name the user or the PC gave this device; empty when none. */
        val deviceName: String = "",
        /** The id that tells this device apart on the PC, as hex; empty when unknown. */
        val deviceId: String = "",
        /** Battery level, charging and the app's saver, as one line; empty when unknown. */
        val battery: String = "",
        /** Whether the device is announced on the network, as one line; empty when unknown. */
        val announcement: String = "",
        /** Why the listener runs or does not, as one line; empty when unknown. */
        val listener: String = ""
    )

    data class Iface(val name: String, val up: Boolean, val addresses: List<String>, val tether: Boolean = false)

    data class Transport(
        /** True when "USB cable" is chosen, false for Wi-Fi. */
        val usbMode: Boolean,
        /** `ConnectionSettings.usbKind`: adb, accessory or tether. */
        val usbKind: String,
        val configuredPort: Int,
        /** The "listen on" setting: auto, wifi, ethernet or any. */
        val network: String = "auto",
        /** The "who can connect" setting: anyone, approved or single. */
        val allow: String = "anyone",
        val autoListen: Boolean = false,
        val idleTimeoutSec: Int = 0,
        /** `TransportStatus.tcpState` by name: STOPPED, LISTENING or WAITING. */
        val listenerState: String = "STOPPED",
        val listenerPort: Int = 0,
        /** `TransportStatus.aoapState` by name, for the direct USB link. */
        val accessoryState: String = "STOPPED",
        val linked: Boolean = false,
        /** "tcp" or "usb-accessory" while linked, else empty. */
        val linkTransport: String = "",
        val lastHost: String = "",
        val connections: Int = 0,
        val rejected: Int = 0,
        val lastConnectionAtMs: Long = 0,
        val bytesIn: Long = 0,
        val bytesOut: Long = 0,
        val packetsIn: Long = 0,
        val packetsOut: Long = 0,
        val outboxQueued: Int = 0,
        val lastDisconnectReason: String = "",
        val lastDisconnectAtMs: Long = 0,
        val interfaces: List<Iface> = emptyList(),
        /** The addresses the app offers a PC, after the "listen on" setting. */
        val offeredAddresses: List<String> = emptyList()
    )

    data class Usb(
        val cable: Boolean,
        val debugSetting: Boolean = false,
        val debugUsbFunction: Boolean = false,
        val debugService: Boolean = false,
        val debugBroadcast: Boolean = false,
        /** The active USB functions as the system lists them, for example "mtp,adb". */
        val usbFunctions: String = "",
        val accessorySupported: Boolean = true,
        val accessoryAttached: Boolean = false,
        val accessoryPermission: Boolean = false,
        val accessoryOpen: Boolean = false,
        val accessorySession: Boolean = false,
        val accessoryAwaitingPermission: Boolean = false,
        val accessoryError: String? = null,
        val tetherInterface: String? = null,
        val tetherAddress: String? = null
    )

    data class Video(val status: DecoderStatus, val lowLatency: Boolean = true)

    data class Input(
        val touchEnabled: Boolean = true,
        val penEnabled: Boolean = true,
        val touchPackets: Long = 0,
        val penPackets: Long = 0,
        val keyPackets: Long = 0,
        val toolsSeen: List<String> = emptyList(),
        /** The setting "Use SonarPen in sessions". */
        val sonarPenEnabled: Boolean = false,
        val microphoneAllowed: Boolean = false,
        val sonarPenRunning: Boolean = false,
        val sonarPenLastState: Int? = null,
        val sonarPenButtonPresses: Long = 0
    )

    data class Sync(
        val enabled: Boolean,
        val connected: Boolean = false,
        /** Null while no PC is connected. */
        val hostSyncs: Boolean? = null,
        /** The status line Settings shows. */
        val statusText: String = "",
        val state: String? = null,
        val problem: String? = null,
        val stateAtMs: Long = 0,
        /** "sent" (this device pushed), "received" (the PC pushed) or "same"; null when never. */
        val lastKind: String? = null,
        val lastAtMs: Long = 0,
        val profileTimestampMs: Long = 0,
        val hosts: List<KnownHosts.Host> = emptyList()
    )

    data class Snapshot(
        val generatedAtMs: Long,
        val app: App,
        val transport: Transport,
        val usb: Usb,
        val video: Video,
        /** Null while the display has not been probed yet. */
        val display: DeviceDisplay.Snapshot?,
        val input: Input,
        val sync: Sync,
        val events: List<Diagnostics.Event> = emptyList(),
        /** False when the "Enable diagnostics" setting is off, so nothing is being recorded. */
        val recording: Boolean = true,
        /** What the screen test measured in this run of the app; null when it was not used. */
        val screenTest: com.supermarsx.uberdisplay.screentest.ScreenTestSummary? = null
    )

    class Section(val title: String, val lines: List<String>) {
        val text: String get() = lines.joinToString("\n")
    }

    /** What must not leave the device unasked, for [Redactor]: the friendly name and the id. */
    fun redactorFor(app: App): Redactor = Redactor(names = listOf(app.deviceName), ids = listOf(app.deviceId))

    /**
     * The report as sections, in the order they are shown. With a [redactor], addresses, ids
     * and the device name are replaced by placeholders. [newestFirst] turns the event log
     * round, which reads better on a screen that refreshes.
     */
    fun sections(
        snapshot: Snapshot,
        redactor: Redactor? = null,
        zone: TimeZone = TimeZone.getDefault(),
        newestFirst: Boolean = false
    ): List<Section> {
        val time = Clock(zone)
        val raw = listOfNotNull(
            Section("Transport", transport(snapshot.transport, time)),
            Section("USB", usb(snapshot.usb)),
            Section("Video", video(snapshot.video)),
            Section("Display", display(snapshot.display)),
            Section("Input", input(snapshot.input)),
            Section("Sync", sync(snapshot.sync, time)),
            Section("App", app(snapshot.app)),
            snapshot.screenTest?.let {
                Section("Screen test", com.supermarsx.uberdisplay.screentest.ScreenTestResults.lines(it))
            },
            Section(
                if (newestFirst) "Event log (newest first)" else "Event log (oldest first)",
                events(snapshot.events, snapshot.recording, time, newestFirst)
            )
        )
        if (redactor == null) return raw
        return raw.map { section -> Section(section.title, section.lines.map(redactor::redact)) }
    }

    /** The whole report as one text, for copying and sharing. */
    fun text(
        snapshot: Snapshot,
        redactor: Redactor? = null,
        zone: TimeZone = TimeZone.getDefault(),
        newestFirst: Boolean = false
    ): String {
        val time = Clock(zone)
        val out = StringBuilder()
        out.append("UberDisplay diagnostics report\n")
        out.append("Generated: ").append(time.full(snapshot.generatedAtMs)).append('\n')
        out.append(
            if (redactor == null) "Addresses and ids: included\n"
            else "Addresses and ids: replaced by placeholders\n"
        )
        for (section in sections(snapshot, redactor, zone, newestFirst)) {
            out.append('\n').append("== ").append(section.title).append(" ==\n")
            for (line in section.lines) out.append(line).append('\n')
        }
        return out.toString()
    }

    // region sections

    private fun transport(t: Transport, time: Clock): List<String> {
        val lines = ArrayList<String>()
        lines += "Mode: " + if (t.usbMode) "USB cable" else "Wi-Fi"
        lines += "USB mode: " + usbKindName(t.usbKind) + if (t.usbMode) "" else " (not in use while Wi-Fi is chosen)"
        lines += "Listener: " + when (t.listenerState) {
            "LISTENING" -> "Listening on port ${t.listenerPort}"
            "WAITING" -> "Starting on port ${t.listenerPort}"
            else -> "Not listening (configured port ${t.configuredPort})"
        }
        lines += "Direct USB link: " + when (t.accessoryState) {
            "LISTENING" -> "Open"
            "WAITING" -> "Waiting for the PC to open it"
            else -> "Off"
        }
        lines += "Host: " + when {
            t.linked && t.lastHost.isNotEmpty() -> "Connected to ${t.lastHost} over ${linkName(t.linkTransport)}"
            t.linked -> "Connected over ${linkName(t.linkTransport)}"
            t.lastHost.isNotEmpty() -> "Not connected (last host ${t.lastHost})"
            else -> "Not connected"
        }
        lines += "Listen on: ${t.network}; who can connect: ${t.allow}; keep listening in the background: ${yesNo(t.autoListen)}"
        lines += "Idle timeout: " + if (t.idleTimeoutSec > 0) "${t.idleTimeoutSec} s" else "off"
        lines += "Addresses offered to the PC: " + t.offeredAddresses.joinToString(", ").ifEmpty { "none" }
        if (t.interfaces.isEmpty()) {
            lines += "Interfaces: none found"
        } else {
            lines += "Interfaces:"
            for (iface in t.interfaces) {
                lines += "  ${iface.name} (${if (iface.up) "up" else "down"}${if (iface.tether) ", USB tether" else ""}): " +
                    iface.addresses.joinToString(", ").ifEmpty { "no address" }
            }
        }
        lines += "Connections since the app started: ${t.connections} accepted, ${t.rejected} turned away"
        lines += "Last connection: " + time.fullOr(t.lastConnectionAtMs, "none")
        lines += "Received: ${bytes(t.bytesIn)} in ${count(t.packetsIn)} packets"
        lines += "Sent: ${bytes(t.bytesOut)} in ${count(t.packetsOut)} packets; ${t.outboxQueued} queued"
        lines += "Last disconnect: " + if (t.lastDisconnectAtMs <= 0) {
            "none"
        } else {
            "${t.lastDisconnectReason.ifEmpty { "reason unknown" }} (${time.full(t.lastDisconnectAtMs)})"
        }
        return lines
    }

    private fun usb(u: Usb): List<String> {
        val lines = ArrayList<String>()
        lines += "Cable to a computer: ${yesNo(u.cable)}"
        val any = u.debugSetting || u.debugUsbFunction || u.debugService || u.debugBroadcast
        lines += "USB debugging: " + if (any) "on (at least one signal says yes)" else "off (no signal says yes)"
        lines += "  System setting: ${yesNo(u.debugSetting)}"
        lines += "  USB function list contains adb: ${yesNo(u.debugUsbFunction)}" +
            if (u.usbFunctions.isEmpty()) " (list not readable)" else " (${u.usbFunctions})"
        lines += "  Debugging service running: ${yesNo(u.debugService)}"
        lines += "  USB state broadcast: ${yesNo(u.debugBroadcast)}"
        if (!u.accessorySupported) {
            lines += "Direct USB (accessory): not supported by this device"
        } else {
            lines += "Direct USB (accessory):"
            lines += "  Attached by a PC: ${yesNo(u.accessoryAttached)}"
            lines += "  Permission: " + when {
                u.accessoryPermission -> "granted"
                u.accessoryAwaitingPermission -> "the system question is on screen"
                else -> "not granted"
            }
            lines += "  Link open: ${yesNo(u.accessoryOpen)}"
            lines += "  Host session on it: ${yesNo(u.accessorySession)}"
        }
        u.accessoryError?.let { lines += "  Last error: $it" }
        lines += "USB tethering: " + if (u.tetherInterface != null) {
            "on, interface ${u.tetherInterface}, address ${u.tetherAddress.orEmpty().ifEmpty { "none" }}"
        } else {
            "off (no tether interface is up)"
        }
        return lines
    }

    private fun video(v: Video): List<String> {
        val s = v.status
        val lines = ArrayList<String>()
        val configured = s.width > 0 && s.height > 0
        lines += "State: " + phaseText(VideoPhase.of(s), s)
        lines += "Codec: " + if (configured) "${DeviceDisplay.codecName(s.codecId)} (${s.mimeType})" else "none configured"
        lines += "Decoder: " + when {
            !s.decoderStarted && !s.surfaceBound -> "not running (no session screen is showing video)"
            !s.decoderStarted -> "not running"
            else -> s.decoderName + when (s.hardware) {
                true -> " (hardware)"
                false -> " (software)"
                null -> ""
            }
        }
        lines += "Configured size: " + if (configured) "${s.width}x${s.height}" else "none"
        lines += "Output size: " + if (s.outputWidth > 0 && s.outputHeight > 0) "${s.outputWidth}x${s.outputHeight}" else "not reported yet"
        lines += "Frames: ${s.framesReceived} received, ${s.framesDecoded} decoded, ${s.framesRendered} shown, " +
            "${s.framesDropped} dropped, ${s.framesSkipped} skipped"
        lines += "Frame rate: " + String.format(Locale.US, "%.1f fps", s.fps) +
            String.format(Locale.US, " shown, %.1f fps received", s.streamFps)
        if (s.decoderStarted) {
            lines += "Decoder limit at this size: " + (s.decoderMaxFps?.let { "$it fps" } ?: "not reported")
        }
        lines += "Keyframe requests: ${s.keyframeRequests}" + if (s.awaitingKeyframe) " (waiting for a keyframe now)" else ""
        lines += "Time to first picture: " + (s.firstPictureMs?.let { "$it ms" } ?: "no picture yet")
        lines += "Last frame received: " + (s.msSinceLastFrame?.let { "$it ms ago" } ?: "none") +
            "; last picture shown: " + (s.msSinceLastPicture?.let { "$it ms ago" } ?: "none")
        lines += "Low-latency decoding: ${onOff(v.lowLatency)}" + when (s.tuning) {
            null -> ""
            DecoderTuning.FASTEST -> " (decoder set to run as fast as it can)"
            DecoderTuning.STREAM_RATE -> " (decoder set to the stream's rate)"
            DecoderTuning.PLAIN -> " (decoder runs with plain settings)"
        }
        lines += "Last decoder error: " + (s.lastError ?: "none")
        return lines
    }

    private fun phaseText(phase: VideoPhase, s: DecoderStatus): String = when (phase) {
        VideoPhase.IDLE -> "No stream configured"
        VideoPhase.STARTING -> "Starting, no picture yet"
        VideoPhase.PLAYING -> "Showing video"
        VideoPhase.STALLED -> "Stalled: nothing received for ${(s.msSinceLastFrame ?: 0) / 1000} s"
        VideoPhase.DECODER_STUCK -> "Stalled: frames arrive but the decoder shows no picture"
        VideoPhase.DECODER_FAILED -> "No decoder could be started"
    }

    private fun display(d: DeviceDisplay.Snapshot?): List<String> {
        if (d == null) return listOf("Reading the display")
        val lines = ArrayList<String>()
        val max = d.maxResolution
        lines += "Current mode: ${d.current.width}x${d.current.height} at ${DeviceDisplay.formatHz(d.current.refresh)} Hz"
        lines += "Largest mode: ${max.width}x${max.height}; highest refresh rate: ${DeviceDisplay.formatHz(d.maxRefresh)} Hz"
        lines += "Density: ${d.densityDpi} dpi"
        lines += "HDR: " + DeviceDisplay.hdrNames(d.hdrMask).joinToString(", ").ifEmpty { "none" }
        if (d.codecs.isEmpty()) {
            lines += "Decoders: none found"
        } else {
            lines += "Decoders (best per codec):"
            for (codec in d.codecs) {
                lines += "  ${DeviceDisplay.codecName(codec.codecId)}: ${if (codec.hardware) "hardware" else "software"}, " +
                    "up to ${codec.maxWidth}x${codec.maxHeight} at ${codec.maxFpsAtMax} fps" +
                    (DeviceDisplay.rateFor(d, codec.codecId)?.let { "; ${it.fps} fps at ${it.width}x${it.height}" } ?: "")
            }
        }
        lines += "Modes (${d.modes.size}):"
        for (mode in d.modes) lines += "  ${mode.width}x${mode.height} at ${DeviceDisplay.formatHz(mode.refresh)} Hz"
        lines += "Sizes are in the device's natural orientation."
        return lines
    }

    private fun input(i: Input): List<String> = listOf(
        "Touch forwarding: ${onOff(i.touchEnabled)}; pen forwarding: ${onOff(i.penEnabled)}",
        "Packets sent since the app started: ${i.touchPackets} touch, ${i.penPackets} pen, ${i.keyPackets} key",
        "Pointer types seen: " + i.toolsSeen.joinToString(", ").ifEmpty { "none yet" },
        "SonarPen: " + when {
            !i.sonarPenEnabled -> "off in Settings"
            !i.microphoneAllowed -> "on in Settings, but the microphone permission is not granted"
            i.sonarPenRunning -> "running"
            else -> "on in Settings, not running (it runs while a session screen is open)"
        },
        "SonarPen last reported state: " + (i.sonarPenLastState?.toString() ?: "none") +
            "; button presses: ${i.sonarPenButtonPresses}"
    )

    private fun sync(s: Sync, time: Clock): List<String> {
        val lines = ArrayList<String>()
        lines += "Settings sync: ${onOff(s.enabled)}"
        if (s.statusText.isNotBlank()) lines += "Status: " + s.statusText.lines().joinToString("; ")
        lines += "PC connected: ${yesNo(s.connected)}" + when (s.hostSyncs) {
            true -> "; the PC supports sync"
            false -> "; the PC has not offered sync"
            null -> ""
        }
        lines += "Last step: " + if (s.state == null) {
            "none since the PC connected"
        } else {
            s.state + (s.problem?.let { " ($it)" } ?: "") + " at " + time.full(s.stateAtMs)
        }
        lines += "Last completed sync: " + if (s.lastAtMs <= 0) {
            "never"
        } else {
            when (s.lastKind) {
                "sent" -> "this device sent its settings"
                "received" -> "the PC sent its settings"
                else -> "both sides already matched"
            } + " at " + time.full(s.lastAtMs)
        }
        lines += "Settings last changed: " + time.fullOr(s.profileTimestampMs, "not recorded")
        if (s.hosts.isEmpty()) {
            lines += "PCs seen: none"
        } else {
            lines += "PCs seen (${s.hosts.size}):"
            for (host in s.hosts) {
                val name = if (KnownHosts.isLoopback(host.address)) "${host.address} (over USB)" else host.address
                lines += "  $name, last connected ${time.full(host.lastConnectedMs)}"
            }
        }
        return lines
    }

    private fun app(a: App): List<String> = listOf(
        "Version: ${a.versionName} (build ${a.versionCode})",
        "Build type: ${a.buildType}",
        "Android: ${a.androidRelease} (API ${a.sdk})",
        "Model: " + listOf(a.manufacturer, a.model).filter { it.isNotBlank() }.joinToString(" ").ifEmpty { "unknown" },
        "Device name: " + a.deviceName.ifEmpty { "not set" },
        "Device id: " + a.deviceId.ifEmpty { "not created yet" }
    ) + listOf(
        "Battery: " to a.battery,
        "Network announcement: " to a.announcement,
        "Listener: " to a.listener
    ).filter { it.second.isNotEmpty() }.map { it.first + it.second }

    private fun events(
        events: List<Diagnostics.Event>,
        recording: Boolean,
        time: Clock,
        newestFirst: Boolean
    ): List<String> {
        val lines = ArrayList<String>()
        if (!recording) {
            lines += "Recording is off. Turn on diagnostics in Settings, Advanced to record events."
        }
        if (events.isEmpty()) {
            if (recording) lines += "No events recorded yet."
            return lines
        }
        val ordered = if (newestFirst) events.asReversed() else events
        for (event in ordered) {
            val mark = if (event.severity == Diagnostics.Severity.ERROR) "ERROR" else "INFO "
            lines += "${time.short(event.atMs)} $mark ${event.message}"
        }
        return lines
    }

    // endregion

    // region words

    private fun usbKindName(kind: String): String = when (kind) {
        "accessory" -> "Direct USB (accessory)"
        "tether" -> "USB tethering"
        "adb" -> "USB debugging (adb forward)"
        else -> "Automatic (accessory, then tethering, then debugging bridge)"
    }

    private fun linkName(transport: String): String = when (transport) {
        "usb-accessory" -> "direct USB"
        "tcp" -> "TCP"
        else -> transport.ifEmpty { "an unknown link" }
    }

    private fun yesNo(value: Boolean): String = if (value) "yes" else "no"

    private fun onOff(value: Boolean): String = if (value) "on" else "off"

    private fun count(value: Long): String = String.format(Locale.US, "%,d", value)

    /** "1,234 bytes" up to a kilobyte, then also the rounded size: "5,242,880 bytes (5.0 MB)". */
    fun bytes(value: Long): String {
        val exact = count(value) + " bytes"
        if (value < 1024) return exact
        val units = arrayOf("KB", "MB", "GB", "TB")
        var scaled = value / 1024.0
        var unit = 0
        while (scaled >= 1024 && unit < units.size - 1) {
            scaled /= 1024
            unit++
        }
        return exact + String.format(Locale.US, " (%.1f %s)", scaled, units[unit])
    }

    private class Clock(zone: TimeZone) {
        private val fullFormat = SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.US).apply { timeZone = zone }
        private val shortFormat = SimpleDateFormat("HH:mm:ss.SSS", Locale.US).apply { timeZone = zone }

        fun full(atMs: Long): String = fullFormat.format(Date(atMs))

        fun fullOr(atMs: Long, none: String): String = if (atMs <= 0) none else full(atMs)

        fun short(atMs: Long): String = shortFormat.format(Date(atMs))
    }

    // endregion
}
