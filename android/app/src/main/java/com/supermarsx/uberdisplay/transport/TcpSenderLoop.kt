package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.protocol.StreamChunkWriter
import java.io.OutputStream

class TcpSenderLoop(
    private val queue: TcpSenderQueue,
    /** How often the outbox is checked. Short enough that typed keys feel immediate. */
    private val pollMs: Long = ConnectionSettings.DEFAULT_SEND_POLL_MS.toLong()
) {
    @Volatile
    private var running = false
    private var thread: Thread? = null
    private val chunkWriter = StreamChunkWriter()

    fun start(output: OutputStream) {
        if (running) return
        running = true
        thread = Thread {
            while (running) {
                val items = queue.drain()
                for (item in items) {
                    try {
                        val chunks = chunkWriter.wrapChunks(0, item)
                        TransportStatus.tcpPacketsOut += 1
                        for (chunk in chunks) {
                            output.write(chunk)
                            TransportStatus.bytesOut += chunk.size
                        }
                        output.flush()
                    } catch (_: Exception) {
                        running = false
                        return@Thread
                    }
                }
                try {
                    Thread.sleep(pollMs.coerceAtLeast(1L))
                } catch (_: InterruptedException) {
                    return@Thread
                }
            }
        }.also { it.start() }
    }

    fun stop() {
        running = false
        val worker = thread
        thread = null
        worker?.interrupt()
        // So nothing of this session is written after the caller moves on. A write that is
        // stuck is not waited for: closing the stream is what ends it.
        if (worker != null && worker !== Thread.currentThread()) {
            try {
                worker.join(STOP_WAIT_MS)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
            }
        }
    }

    private companion object {
        const val STOP_WAIT_MS = 200L
    }
}
