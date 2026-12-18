package com.supermarsx.uberdisplay.protocol

import java.net.ProtocolException

/** Per-stream accumulator: `u32le` length prefixed packets, possibly split across chunks. */
class StreamBuffer(private val maxPacketSize: Int = MAX_PACKET_SIZE) {
    private val data = ByteQueue()

    fun append(bytes: ByteArray) {
        data.append(bytes, 0, bytes.size)
    }

    fun append(bytes: ByteArray, offset: Int, length: Int) {
        data.append(bytes, offset, length)
    }

    fun clear() {
        data.clear()
    }

    fun size(): Int = data.size

    /**
     * The next complete packet, or null when more bytes are needed. A length of zero or less
     * is dropped and also reads as null, so the caller waits for the next chunk.
     */
    @Throws(ProtocolException::class)
    fun readPacket(): ByteArray? {
        if (data.size < 4) return null
        val len = data.peekI32le(0)
        if (len <= 0) {
            data.skip(4)
            return null
        }
        // A corrupt length would otherwise make the tablet buffer until it runs out of memory.
        if (len > maxPacketSize) throw ProtocolException("packet of $len bytes exceeds $maxPacketSize")
        if (data.size - 4 < len) return null
        val packet = data.copyOut(4, len)
        data.skip(4 + len)
        return packet
    }

    companion object {
        /** Far above any access unit the host produces (keyframes are a few hundred KB). */
        const val MAX_PACKET_SIZE = 16 * 1024 * 1024
    }
}
