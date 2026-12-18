package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.protocol.FramedPacketWriter
import com.supermarsx.uberdisplay.protocol.Packet

/**
 * Where the listener hands over what is not video: a host arriving and leaving, and the
 * packets that are neither `Configure` nor `Frame`. All three calls come from the listener
 * thread, one connection at a time.
 */
object HostLink {
    interface Listener {
        /** A host was admitted and this tablet's `Capabilities` are already queued. */
        fun onConnected(address: String)

        fun onPacket(packet: Packet)

        fun onDisconnected()
    }

    @Volatile
    var listener: Listener? = null

    fun connected(address: String) {
        guarded { it.onConnected(address) }
    }

    fun dispatch(packet: Packet) {
        guarded { it.onPacket(packet) }
    }

    fun disconnected() {
        guarded { it.onDisconnected() }
    }

    /** Queues [packet] for the connected host. */
    fun send(packet: Packet) {
        val framed = FramedPacketWriter().write(packet)
        if (framed.isNotEmpty()) TransportOutbox.tcpQueue.enqueue(framed)
    }

    // A fault in the handling of one packet must not take the connection down.
    private inline fun guarded(action: (Listener) -> Unit) {
        val target = listener ?: return
        try {
            action(target)
        } catch (e: RuntimeException) {
            com.supermarsx.uberdisplay.Diagnostics.logError("host_link_failed", e)
        }
    }
}
