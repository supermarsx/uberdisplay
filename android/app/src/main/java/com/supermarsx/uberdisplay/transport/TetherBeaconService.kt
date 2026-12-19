package com.supermarsx.uberdisplay.transport

import android.app.Application
import android.os.Handler
import android.os.Looper
import androidx.preference.PreferenceManager
import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.sync.DeviceSync
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.SocketTimeoutException

/**
 * Runs the USB tethering announcement of [TetherBeacon]: every few seconds the main thread
 * looks at the inputs (USB mode, tether interface, listener), and while an announcement is
 * wanted one worker thread holds a UDP socket bound to the tether address only. It answers
 * queries from the PC and sends the announcement to the tether network's broadcast address.
 * When the tether goes down, the address changes or the listener stops, the socket is closed;
 * it is opened again when the inputs come back.
 */
object TetherBeaconService {
    private const val TICK_MS = 3_000L
    private const val RECEIVE_TIMEOUT_MS = 500

    private val handler = Handler(Looper.getMainLooper())
    private var app: Application? = null
    private var current: TetherBeacon.Wanted? = null
    private var worker: Worker? = null

    /** True while the announcement is being sent on the tethered link. */
    @Volatile
    var announcing: Boolean = false
        private set

    private val tick = object : Runnable {
        override fun run() {
            evaluate()
            handler.postDelayed(this, TICK_MS)
        }
    }

    fun install(application: Application) {
        if (app != null) return
        app = application
        handler.post(tick)
    }

    private fun evaluate() {
        val context = app ?: return
        val settings = ConnectionSettings.load(PreferenceManager.getDefaultSharedPreferences(context))
        val listening = TransportStatus.tcpState == TransportStatus.State.LISTENING ||
            TransportStatus.tcpActive
        // Reading the interfaces is cheap, but there is nothing to read for outside USB.
        val tether = if (settings.usbTether) UsbTether.current(context) else null
        val wanted = TetherBeacon.wanted(settings, tether, listening, TransportStatus.tcpPort)
        if (wanted == current && worker?.isAlive == true) return
        worker?.finish()
        worker = null
        current = wanted
        announcing = false
        if (wanted != null) {
            worker = Worker(wanted).also { it.start() }
        }
    }

    /** The announcement as it is right now: the name or the listening state may change. */
    private fun announcement(port: Int): ByteArray = TetherBeacon.encodeAnnouncement(
        DeviceSync.deviceId(),
        port,
        HANDSHAKE_PROTO,
        TransportStatus.tcpState == TransportStatus.State.LISTENING,
        DeviceSync.deviceName().ifBlank {
            listOfNotNull(android.os.Build.MANUFACTURER, android.os.Build.MODEL).joinToString(" ")
        }
    )

    /** The handshake version announced as `proto` (spec.md 7.1). */
    private const val HANDSHAKE_PROTO = 4

    private class Worker(private val wanted: TetherBeacon.Wanted) : Thread("tether-beacon") {
        @Volatile
        private var done = false
        @Volatile
        private var socket: DatagramSocket? = null

        init {
            isDaemon = true
        }

        fun finish() {
            done = true
            runCatching { socket?.close() }
        }

        override fun run() {
            val bound = try {
                DatagramSocket(null).apply {
                    reuseAddress = true
                    broadcast = true
                    soTimeout = RECEIVE_TIMEOUT_MS
                    bind(InetSocketAddress(InetAddress.getByName(wanted.address), TetherBeacon.PORT))
                }
            } catch (e: Exception) {
                Diagnostics.logError("tether_beacon_bind_failed", e)
                return
            }
            socket = bound
            if (done) {
                bound.close()
                return
            }
            announcing = true
            Diagnostics.logInfo("tether_beacon_start")
            val broadcast = wanted.broadcast?.let { runCatching { InetAddress.getByName(it) }.getOrNull() }
            val buffer = ByteArray(512)
            var lastSent = 0L
            try {
                while (!done) {
                    val now = android.os.SystemClock.elapsedRealtime()
                    if (broadcast != null && now - lastSent >= TetherBeacon.INTERVAL_MS) {
                        lastSent = now
                        val data = announcement(wanted.port)
                        runCatching { bound.send(DatagramPacket(data, data.size, broadcast, TetherBeacon.PORT)) }
                    }
                    val packet = DatagramPacket(buffer, buffer.size)
                    try {
                        bound.receive(packet)
                    } catch (_: SocketTimeoutException) {
                        continue
                    }
                    if (TetherBeacon.isQuery(packet.data, packet.length)) {
                        val data = announcement(wanted.port)
                        runCatching { bound.send(DatagramPacket(data, data.size, packet.socketAddress)) }
                    }
                }
            } catch (e: Exception) {
                if (!done) Diagnostics.logError("tether_beacon_stopped", e)
            } finally {
                runCatching { bound.close() }
                announcing = false
            }
        }
    }
}
