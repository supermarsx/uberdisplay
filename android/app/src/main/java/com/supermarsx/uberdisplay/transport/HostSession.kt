package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.media.CodecCapabilities
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.FramedPacketWriter
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.protocol.StreamChunkParser
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.SocketTimeoutException
import java.util.concurrent.atomic.AtomicReference

/**
 * One host on one byte stream, whatever carries it: admission, this tablet's `Capabilities`,
 * `DeviceInfo` and profile sync (through [HostLink]), the decoder session, the display
 * report, and input going back. The TCP listener and the USB accessory link both run their
 * connections through here.
 *
 * Only one host is served at a time, across all transports: the outbox, the decoder and
 * [HostLink] are shared. The first link wins; a second one is turned away with [Outcome.BUSY]
 * before anything is read from or written to it.
 */
class HostSession(
    private val config: ConnectionSettings,
    /** Whether this host may stay. Runs on the calling thread and may block on the user. */
    private val admit: () -> Boolean = { true },
    /** False once the transport that started this session was stopped or restarted. */
    private val stillWanted: () -> Boolean = { true },
    private val control: TcpPacketLoop.Control? = null,
    private val transport: String = TRANSPORT_TCP,
    private val env: Env = AppEnv
) {
    /** What a session needs from the rest of the app; replaced in tests. */
    interface Env {
        fun codecMask(): Int

        /** Null when the report cannot be made; nothing is sent then. */
        fun displayCaps(): Packet.DisplayCaps?

        fun onSessionStarted()

        fun onSessionEnded()

        /** The PC at [peer] sent its id and name. */
        fun onHostInfo(info: Packet.HostInfo, peer: String) = Unit

        /** The PC answered a `HostAction`, or asked for another page of its buttons. */
        fun onHostActionResult(result: Packet.HostActionResult) = Unit

        fun onConfigure(packet: Packet.Configure)

        fun onFrame(packet: Packet.Frame)
    }

    enum class Outcome {
        /** Another host is connected; this one was not touched. */
        BUSY,

        /** Turned away by the Connection settings or by the user. */
        REJECTED,

        /** The host was served and is gone. */
        ENDED
    }

    private var displayCapsSent = false

    /**
     * Serves the host on [input]/[output] until the stream ends, fails or goes quiet for
     * longer than the stream allows. [peerLabel] is the host's address, or
     * [KnownHosts.USB_ACCESSORY]. Neither stream is closed here.
     */
    fun run(input: InputStream, output: OutputStream, peerLabel: String): Outcome {
        if (!active.compareAndSet(null, this)) {
            TransportStatus.tcpRejected += 1
            Diagnostics.logInfo("host_busy transport=$transport")
            return Outcome.BUSY
        }
        var admitted = false
        // For the diagnostics report: the stream ending by itself is the ordinary case.
        var endReason = "the PC closed the connection"
        try {
            // Decide whether this host may stay before reading anything from it.
            if (!admit() || !stillWanted()) {
                TransportStatus.tcpRejected += 1
                Diagnostics.logInfo("tcp_rejected")
                return Outcome.REJECTED
            }
            admitted = true
            TransportStatus.tcpConnections += 1
            TransportStatus.lastTcpConnectionAt = System.currentTimeMillis()
            TransportStatus.lastHostAddress = peerLabel
            TransportStatus.lastHostId = ""
            peer = peerLabel
            TransportStatus.linkTransport = transport
            val outbox = TransportOutbox.tcpQueue
            // Never replay input that was queued while no host was connected.
            outbox.drain()
            val senderLoop = TcpSenderLoop(outbox, config.sendPollMs.toLong())
            senderLoop.start(output)
            // Nothing decoded for an earlier host carries over to this one.
            env.onSessionStarted()
            sendCapabilities()
            // DeviceInfo follows the first Capabilities; profile sync starts from there.
            HostLink.connected(peerLabel)
            // The panel may still be switching modes; tell the host if the rate changes.
            ClientDisplay.onRefreshChanged = { if (active.get() === this) sendCapabilities() }
            TransportStatus.tcpActive = true
            try {
                val parser = StreamChunkParser(env::onConfigure, env::onFrame, ::onPacket)
                TcpPacketLoop(parser, control = control).run(input)
            } catch (_: SocketTimeoutException) {
                endReason = "nothing arrived from the PC within the idle timeout"
                Diagnostics.logInfo("tcp_idle_timeout")
            } finally {
                senderLoop.stop()
            }
        } catch (e: Exception) {
            endReason = if (stillWanted()) "${e.javaClass.simpleName}: ${e.message}" else "the listener was stopped"
            if (admitted && stillWanted()) {
                Diagnostics.logError("tcp_session_ended ${e.javaClass.simpleName}: ${e.message}")
            }
        } finally {
            if (admitted) {
                TransportStatus.lastDisconnectReason = endReason
                TransportStatus.lastDisconnectAt = System.currentTimeMillis()
                TransportStatus.tcpActive = false
                TransportStatus.linkTransport = ""
                hostCapFlags = null
                com.supermarsx.uberdisplay.input.HostKeyboardLayout.forget()
                // The host let go of every key it held for this device when the link went.
                com.supermarsx.uberdisplay.input.RemoteKeys.linkLost()
                HostLink.disconnected()
                ClientDisplay.onRefreshChanged = null
                // Frees the codec; the next host starts a new stream with its own Configure.
                env.onSessionEnded()
            }
            active.compareAndSet(this, null)
            if (admitted) notify { onEnded?.invoke() }
        }
        return if (admitted) Outcome.ENDED else Outcome.REJECTED
    }

    /** Everything from the host that is neither `Configure` nor `Frame`. */
    private fun onPacket(packet: Packet) {
        // Sticky for the connection: the host may send Capabilities more than once.
        if (packet is Packet.Capabilities) hostCapFlags = (hostCapFlags ?: 0) or packet.flags
        if (packet is Packet.Capabilities && !displayCapsSent &&
            (packet.flags and DeviceProtocol.CAP_FLAG_DISPLAY_CAPS) != 0
        ) {
            // Once per connection, and before profile sync answers the same Capabilities, so
            // it is the first thing after DeviceInfo.
            displayCapsSent = true
            val caps = try {
                env.displayCaps()
            } catch (e: RuntimeException) {
                Diagnostics.logError("display_caps_failed", e)
                null
            }
            if (caps != null) HostLink.send(caps)
        }
        if (packet is Packet.HostInfo) {
            // Same on every transport: the PC says who it is, whatever address it came from.
            try {
                env.onHostInfo(packet, peer)
            } catch (e: RuntimeException) {
                Diagnostics.logError("host_info_failed", e)
            }
            return
        }
        if (packet is Packet.HostActionResult) {
            try {
                env.onHostActionResult(packet)
            } catch (e: RuntimeException) {
                Diagnostics.logError("host_action_result_failed", e)
            }
            return
        }
        HostLink.dispatch(packet)
    }

    @Volatile
    private var peer = ""

    /**
     * `data_type 17`, `codecMask u32le`, `flags u32le`, then `refreshHz u16le`: the refresh
     * rate of this tablet's display in whole Hz (0 = unknown), so the host need not send
     * more frames than can be shown.
     */
    private fun sendCapabilities() {
        HostLink.send(
            Packet.Capabilities(
                codecMask = env.codecMask(),
                flags = DeviceProtocol.CLIENT_CAP_FLAGS,
                refreshHz = ClientDisplay.refreshHz
            )
        )
    }

    /** The app's own decoder, codec list and display. */
    object AppEnv : Env {
        @Volatile
        private var cachedCodecMask: Int? = null

        // Listing the codecs is slow, and the answer does not change while the app runs.
        override fun codecMask(): Int =
            cachedCodecMask ?: CodecCapabilities.getCodecMask().also { cachedCodecMask = it }

        override fun displayCaps(): Packet.DisplayCaps? =
            com.supermarsx.uberdisplay.media.DeviceDisplay.capsForHost()

        override fun onSessionStarted() = AppServices.decoderController.onSessionStarted()

        override fun onSessionEnded() = AppServices.decoderController.onSessionEnded()

        override fun onHostInfo(info: Packet.HostInfo, peer: String) {
            Diagnostics.logInfo("host_info version=${info.version} named=${info.name.isNotEmpty()}")
            TransportStatus.lastHostId = info.hostId
            // "Match the PC" follows the layout; a change switches the open keyboard at once.
            com.supermarsx.uberdisplay.input.HostKeyboardLayout.report(
                info.keyboardLayout.ifEmpty { null }, info.os, info.language, info.installedLayouts
            )
            val prefs = com.supermarsx.uberdisplay.sync.DeviceSync.prefsOrNull() ?: return
            HostRegistry.identify(
                prefs, info.hostId, info.name, peer, TransportStatus.lastHostRoute, System.currentTimeMillis()
            )
        }

        override fun onHostActionResult(result: Packet.HostActionResult) =
            com.supermarsx.uberdisplay.input.HostActions.deliver(result)

        override fun onConfigure(packet: Packet.Configure) {
            AppServices.decoderController.onConfigure(packet)
            notify { onVideoConfigure?.invoke(packet) }
        }

        override fun onFrame(packet: Packet.Frame) =
            AppServices.decoderController.onFrame(packet.data, packet.timestamp100ns, packet.keyframe)
    }

    /** The host said goodbye on a transport that has a way to say it. */
    class HostBye : IOException("host closed the session")

    companion object {
        const val TRANSPORT_TCP = "tcp"
        const val TRANSPORT_ACCESSORY = "usb-accessory"

        private val active = AtomicReference<HostSession?>(null)

        /** Called on the session's thread after a host that was served has gone. */
        @Volatile
        var onEnded: (() -> Unit)? = null

        /** Called on the session's thread when the app's decoder got a `Configure`. */
        @Volatile
        var onVideoConfigure: ((Packet.Configure) -> Unit)? = null

        // An observer's fault must not change how a session ends.
        private inline fun notify(action: () -> Unit) {
            try {
                action()
            } catch (e: RuntimeException) {
                Diagnostics.logError("host_session_observer_failed", e)
            }
        }

        /**
         * The `Capabilities` flags of the host being served; null until it has sent them and
         * after it has gone.
         */
        @Volatile
        var hostCapFlags: Int? = null
            private set

        /** True while any transport is serving (or admitting) a host. */
        val busy: Boolean get() = active.get() != null
    }
}
