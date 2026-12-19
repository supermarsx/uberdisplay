package com.supermarsx.uberdisplay.transport

import java.io.IOException
import java.io.OutputStream
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.TimeUnit

/**
 * The only thread that writes to the USB accessory. A write there blocks for as long as
 * the host does not read, and nothing can interrupt it, so callers hand their bytes to a
 * bounded queue instead and learn from an `IOException` when the link has stopped moving:
 * the queue stayed full, or one write has been stuck, for [writeTimeoutMs].
 *
 * Also sends the idle heartbeat while [heartbeat] is on, and keeps every USB transfer off
 * a multiple of 512 bytes, so the host's read never waits for a zero-length packet that
 * some devices do not send.
 */
class AccessoryWriter(
    private val sink: OutputStream,
    private val writeTimeoutMs: Long = DEFAULT_WRITE_TIMEOUT_MS,
    private val heartbeatMs: Long = AccessoryCodec.HEARTBEAT_MS,
    capacity: Int = DEFAULT_CAPACITY,
    /** Called once, on whichever thread noticed, when the link is given up. */
    private val onFailure: (IOException) -> Unit = {}
) {
    private val queue = ArrayBlockingQueue<ByteArray>(capacity)
    private var thread: Thread? = null

    @Volatile
    private var closed = false

    @Volatile
    private var failed = false

    /** `System.nanoTime()` of the write in flight, or 0. */
    @Volatile
    private var writeStartedAt = 0L

    /** While true, a heartbeat chunk is written whenever nothing else was for [heartbeatMs]. */
    @Volatile
    var heartbeat = false

    /** For code that wants a stream: every `write` is one [send]. */
    val stream: OutputStream = object : OutputStream() {
        override fun write(value: Int) = send(byteArrayOf(value.toByte()))

        override fun write(bytes: ByteArray, offset: Int, length: Int) {
            if (length > 0) send(bytes.copyOfRange(offset, offset + length))
        }
    }

    fun start() {
        if (thread != null) return
        thread = Thread({ loop() }, "usb-accessory-writer").also {
            it.isDaemon = true
            it.start()
        }
    }

    /** Queues [bytes] (not copied) to be written in order. */
    @Throws(IOException::class)
    fun send(bytes: ByteArray) {
        if (closed || failed) throw IOException("USB link closed")
        if (stalled()) throw fail(IOException("USB write timed out"))
        val accepted = try {
            queue.offer(bytes, writeTimeoutMs, TimeUnit.MILLISECONDS)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            throw IOException("interrupted")
        }
        if (!accepted) throw fail(IOException("USB write queue full"))
    }

    private fun stalled(): Boolean {
        val started = writeStartedAt
        return started != 0L && (System.nanoTime() - started) / 1_000_000 > writeTimeoutMs
    }

    private fun fail(error: IOException): IOException {
        val first = !failed
        failed = true
        if (first && !closed) onFailure(error)
        return error
    }

    private fun loop() {
        val batch = java.io.ByteArrayOutputStream(MAX_TRANSFER_BYTES)
        var carried: ByteArray? = null
        try {
            while (!closed && !failed) {
                val first = carried ?: queue.poll(heartbeatMs, TimeUnit.MILLISECONDS)
                carried = null
                if (first == null) {
                    if (heartbeat) write(AccessoryCodec.controlChunk(AccessoryCodec.CONTROL_HEARTBEAT))
                    continue
                }
                if (first.size >= MAX_TRANSFER_BYTES) {
                    var offset = 0
                    while (offset < first.size) {
                        val count = minOf(MAX_TRANSFER_BYTES, first.size - offset)
                        write(first.copyOfRange(offset, offset + count))
                        offset += count
                    }
                    continue
                }
                // Small packets (frame acknowledgements, input) share one transfer.
                batch.reset()
                batch.write(first)
                while (true) {
                    val more = queue.poll() ?: break
                    if (batch.size() + more.size > MAX_TRANSFER_BYTES) {
                        carried = more
                        break
                    }
                    batch.write(more)
                }
                write(batch.toByteArray())
            }
        } catch (e: IOException) {
            fail(e)
        } catch (_: InterruptedException) {
        } finally {
            writeStartedAt = 0
        }
    }

    private fun write(bytes: ByteArray) {
        writeStartedAt = System.nanoTime()
        if (bytes.size % USB_PACKET_BYTES == 0 && bytes.size > 1) {
            sink.write(bytes, 0, bytes.size - 1)
            sink.write(bytes, bytes.size - 1, 1)
        } else {
            sink.write(bytes, 0, bytes.size)
        }
        sink.flush()
        writeStartedAt = 0
    }

    /**
     * Stops the writer. With [drainMs] above 0, what is already queued gets that long to go
     * out first. The writer thread is not waited for: it may be stuck in a write that only
     * closing the accessory ends.
     */
    fun close(drainMs: Long = 0) {
        val deadline = System.nanoTime() + drainMs * 1_000_000
        while (drainMs > 0 && !failed && !stalled() &&
            (queue.isNotEmpty() || writeStartedAt != 0L) && System.nanoTime() < deadline
        ) {
            try {
                Thread.sleep(5)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
                break
            }
        }
        closed = true
        queue.clear()
        thread?.interrupt()
    }

    companion object {
        const val DEFAULT_WRITE_TIMEOUT_MS = 3_000L
        const val DEFAULT_CAPACITY = 256

        /** The most one accessory transfer carries. */
        const val MAX_TRANSFER_BYTES = 16 * 1024

        /** High-speed bulk packet size; 512 also covers full speed (64) . */
        const val USB_PACKET_BYTES = 512
    }
}
