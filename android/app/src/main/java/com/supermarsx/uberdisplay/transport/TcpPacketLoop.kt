package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.protocol.ByteQueue
import com.supermarsx.uberdisplay.protocol.Handshake
import com.supermarsx.uberdisplay.protocol.StreamChunkParser
import java.io.InputStream

/**
 * Reads the host's byte stream: the handshake line up to the first NUL, then
 * `stream_id (u8) / chunk_len (u16le) / chunk bytes` chunks handed to [chunkParser].
 */
class TcpPacketLoop(
    private val chunkParser: StreamChunkParser = StreamChunkParser(),
    private val nowMs: () -> Long = { System.nanoTime() / 1_000_000 },
    private val control: Control? = null
) {
    /**
     * What a transport adds around the packet streams, such as the USB accessory link's
     * heartbeat. Either call may throw an `IOException` to end the session.
     */
    interface Control {
        /** Called with every chunk header, before the chunk's bytes have arrived. */
        fun check(streamId: Int, length: Int)

        /** True when the chunk was the transport's own and carries no packet bytes. */
        fun consume(streamId: Int, bytes: ByteArray, offset: Int, length: Int): Boolean
    }

    private val pending = ByteQueue(READ_BUFFER_SIZE * 2)
    private var handshakeDone = false

    private var bytesIn = 0L
    private var chunksIn = 0L
    private var summaryAt = Long.MIN_VALUE
    private var summaryBytes = 0L
    private var summaryFrames = 0L

    fun run(input: InputStream) {
        val buffer = ByteArray(READ_BUFFER_SIZE)
        while (true) {
            val count = input.read(buffer)
            if (count <= 0) return
            feed(buffer, 0, count)
        }
    }

    /** Takes bytes exactly as they came off the socket, split at any boundary. */
    fun feed(bytes: ByteArray, offset: Int = 0, length: Int = bytes.size) {
        pending.append(bytes, offset, length)
        bytesIn += length
        TransportStatus.bytesIn += length
        if (!handshakeDone) {
            parseHandshake()
        }
        if (handshakeDone) {
            parseChunks()
            logSummary()
        }
    }

    private fun parseHandshake() {
        val nullIndex = pending.indexOf(0)
        if (nullIndex == -1) {
            // A real handshake is 17 bytes; do not buffer a stream that never ends its line.
            if (pending.size > MAX_HANDSHAKE_BYTES) throw java.net.ProtocolException("no handshake")
            return
        }
        val line = pending.copyOut(0, nullIndex).toString(Charsets.UTF_8)
        pending.skip(nullIndex + 1)
        val version = runCatching { Handshake.parseVersion(line) }.getOrNull()
        if (version != null) {
            Diagnostics.logInfo("tcp_handshake version=$version")
            handshakeDone = true
        } else {
            Diagnostics.logError("tcp_handshake invalid")
        }
    }

    private fun parseChunks() {
        while (pending.size >= CHUNK_HEADER) {
            val streamId = pending.peek(0)
            val chunkLen = pending.peekU16le(1)
            control?.check(streamId, chunkLen)
            if (pending.size < CHUNK_HEADER + chunkLen) return
            pending.view(CHUNK_HEADER, chunkLen) { array, start, len ->
                if (control?.consume(streamId, array, start, len) != true) {
                    chunkParser.appendChunk(streamId, array, start, len)
                }
            }
            pending.skip(CHUNK_HEADER + chunkLen)
            chunksIn++
        }
    }

    /** One line every few seconds while diagnostics are on, instead of one per chunk. */
    private fun logSummary() {
        if (!Diagnostics.isEnabled()) return
        val now = nowMs()
        if (summaryAt == Long.MIN_VALUE) {
            summaryAt = now
            return
        }
        val elapsed = now - summaryAt
        if (elapsed < SUMMARY_INTERVAL_MS) return
        val frames = chunkParser.frameCount
        val kbit = (bytesIn - summaryBytes) * 8 / elapsed
        val fps = (frames - summaryFrames) * 1000f / elapsed
        Diagnostics.logInfo(
            "tcp_rx bytes=$bytesIn chunks=$chunksIn packets=${chunkParser.packetCount} " +
                "frames=$frames kbit_s=$kbit fps=${"%.1f".format(java.util.Locale.US, fps)}"
        )
        summaryAt = now
        summaryBytes = bytesIn
        summaryFrames = frames
    }

    private companion object {
        const val READ_BUFFER_SIZE = 64 * 1024
        const val CHUNK_HEADER = 3
        const val MAX_HANDSHAKE_BYTES = 4096
        const val SUMMARY_INTERVAL_MS = 5_000L
    }
}
