package com.supermarsx.uberdisplay.transport

import java.util.concurrent.ConcurrentLinkedQueue

class TcpSenderQueue {
    private val queue = ConcurrentLinkedQueue<ByteArray>()

    fun enqueue(bytes: ByteArray) {
        // No logging here: this runs once per frame (FrameDone) and per input event.
        queue.add(bytes)
    }

    fun drain(): List<ByteArray> {
        val items = mutableListOf<ByteArray>()
        while (true) {
            val item = queue.poll() ?: break
            items.add(item)
        }
        return items
    }

    fun size(): Int {
        return queue.size
    }
}
