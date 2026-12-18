package com.supermarsx.uberdisplay.protocol

/**
 * A growable first-in first-out byte buffer over one [ByteArray]. Bytes are appended at the
 * tail and consumed from the head with bulk copies only, so a 25 Mbit/s stream costs a few
 * `arraycopy` calls per frame instead of one boxed object per byte.
 */
class ByteQueue(initialCapacity: Int = 8 * 1024) {
    private var array = ByteArray(initialCapacity.coerceAtLeast(16))
    private var head = 0
    private var tail = 0

    val size: Int
        get() = tail - head

    fun clear() {
        head = 0
        tail = 0
    }

    fun append(source: ByteArray, offset: Int = 0, length: Int = source.size) {
        if (length <= 0) return
        ensureRoom(length)
        System.arraycopy(source, offset, array, tail, length)
        tail += length
    }

    /** The unsigned byte [index] places after the head. */
    fun peek(index: Int): Int = array[head + index].toInt() and 0xFF

    fun peekU16le(index: Int): Int = peek(index) or (peek(index + 1) shl 8)

    fun peekI32le(index: Int): Int = peek(index) or (peek(index + 1) shl 8) or
        (peek(index + 2) shl 16) or (peek(index + 3) shl 24)

    /** Position of the first [value] relative to the head, or -1. */
    fun indexOf(value: Byte): Int {
        for (i in head until tail) {
            if (array[i] == value) return i - head
        }
        return -1
    }

    fun skip(count: Int) {
        head += count.coerceIn(0, size)
        if (head == tail) clear()
    }

    /** Copies [length] bytes starting [index] places after the head, without consuming them. */
    fun copyOut(index: Int, length: Int): ByteArray = array.copyOfRange(head + index, head + index + length)

    /**
     * Hands [length] bytes starting [index] places after the head to [sink] in place. The
     * array is only valid during the call and must not be modified.
     */
    fun <T> view(index: Int, length: Int, sink: (ByteArray, Int, Int) -> T): T =
        sink(array, head + index, length)

    private fun ensureRoom(extra: Int) {
        if (tail + extra <= array.size) return
        val used = size
        val needed = used.toLong() + extra
        if (needed > MAX_CAPACITY) throw IllegalStateException("byte queue over $MAX_CAPACITY bytes")
        if (needed <= array.size) {
            // Enough room once the consumed bytes at the front are reclaimed.
            System.arraycopy(array, head, array, 0, used)
        } else {
            var capacity = array.size.toLong()
            while (capacity < needed) capacity *= 2
            val grown = ByteArray(capacity.coerceAtMost(MAX_CAPACITY.toLong()).toInt())
            System.arraycopy(array, head, grown, 0, used)
            array = grown
        }
        head = 0
        tail = used
    }

    companion object {
        const val MAX_CAPACITY = 64 * 1024 * 1024
    }
}
