package com.supermarsx.uberdisplay.transport

import java.io.IOException
import java.io.InputStream
import java.net.SocketTimeoutException
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.TimeUnit

/**
 * Carries bytes from the thread that reads the USB accessory to the thread that runs the
 * session. A read on the accessory cannot be interrupted and on some devices does not even
 * return when the accessory is closed, so the session must not sit in it: it reads from
 * here instead, where a read can time out and [close] always ends it.
 *
 * Bounded: when the session falls behind, [put] blocks and the USB link holds the host back.
 */
class HandoffInputStream(capacity: Int = DEFAULT_CAPACITY) : InputStream() {
    private val queue = ArrayBlockingQueue<ByteArray>(capacity)
    private var current: ByteArray = EMPTY
    private var position = 0
    private var ended = false

    @Volatile
    var closed = false
        private set

    /** Longest wait for the next byte; 0 waits for ever. Takes effect on the next read. */
    @Volatile
    var readTimeoutMs = 0L

    /**
     * Hands over a copy of [length] bytes of [buffer]. Blocks while the queue is full and
     * returns false once the stream is closed, which tells the reading thread to stop.
     */
    fun put(buffer: ByteArray, length: Int): Boolean {
        if (length <= 0) return !closed
        return enqueue(buffer.copyOf(length))
    }

    /** The source ended; readers see end of stream after what is already queued. */
    fun finish() {
        enqueue(EOF)
    }

    private fun enqueue(item: ByteArray): Boolean {
        try {
            while (!closed) {
                if (queue.offer(item, SLICE_MS, TimeUnit.MILLISECONDS)) return true
            }
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
        }
        return false
    }

    private fun fill(): Boolean {
        while (position >= current.size) {
            if (ended) return false
            val timeout = readTimeoutMs
            val deadline = System.nanoTime() + timeout * 1_000_000
            var next: ByteArray? = null
            while (next == null) {
                if (closed) throw IOException("USB link closed")
                var wait = SLICE_MS
                if (timeout > 0) {
                    val left = (deadline - System.nanoTime()) / 1_000_000
                    if (left <= 0) throw SocketTimeoutException("USB host went quiet")
                    wait = minOf(wait, left)
                }
                try {
                    next = queue.poll(wait, TimeUnit.MILLISECONDS)
                } catch (_: InterruptedException) {
                    Thread.currentThread().interrupt()
                    throw IOException("interrupted")
                }
            }
            if (next === EOF) {
                ended = true
                return false
            }
            current = next
            position = 0
        }
        return true
    }

    override fun read(): Int = if (fill()) current[position++].toInt() and 0xFF else -1

    override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
        if (length == 0) return 0
        if (!fill()) return -1
        val count = minOf(length, current.size - position)
        System.arraycopy(current, position, buffer, offset, count)
        position += count
        return count
    }

    override fun available(): Int = current.size - position

    /** Ends every read and [put], now and later. Safe from any thread. */
    override fun close() {
        closed = true
        queue.clear()
    }

    private companion object {
        const val DEFAULT_CAPACITY = 64
        const val SLICE_MS = 100L
        val EMPTY = ByteArray(0)
        val EOF = ByteArray(0)
    }
}
