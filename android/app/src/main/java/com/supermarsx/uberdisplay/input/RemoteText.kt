package com.supermarsx.uberdisplay.input

import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.FramedPacketWriter
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.transport.HostSession
import com.supermarsx.uberdisplay.transport.TransportOutbox
import com.supermarsx.uberdisplay.transport.TransportStatus

/**
 * Sends typed characters to the host as `TextInput` (spec.md §7.5), only to a host whose
 * `Capabilities` flags say it accepts them. To any other host nothing is sent and the
 * keyboard falls back to key positions.
 */
object RemoteText : TextSender {
    private val writer = FramedPacketWriter()

    /** True, false, or null while no host has sent its `Capabilities`. */
    fun hostSupport(): Boolean? =
        HostSession.hostCapFlags?.let { (it and DeviceProtocol.CAP_FLAG_TEXT_INPUT) != 0 }

    override fun acceptsText(): Boolean = TransportStatus.tcpActive && hostSupport() == true

    override fun sendText(text: String): Boolean {
        if (text.isEmpty() || !acceptsText()) return false
        TransportOutbox.tcpQueue.enqueue(writer.write(Packet.TextInput(text = text)))
        InputStats.keyPackets.incrementAndGet()
        return true
    }
}
