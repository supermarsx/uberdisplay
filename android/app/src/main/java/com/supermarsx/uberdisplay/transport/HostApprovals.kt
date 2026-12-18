package com.supermarsx.uberdisplay.transport

import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * Hands "may this PC connect?" questions from the listener thread to whatever screen is in
 * front. The listener blocks in [ask] until the user answers, the wait times out, or the
 * listener stops.
 */
object HostApprovals {
    class Request(val address: String, val loopback: Boolean) {
        internal val latch = CountDownLatch(1)

        @Volatile
        internal var allowed = false
    }

    @Volatile
    var pending: Request? = null
        private set

    /** Called (on the listener thread) when a new request appears. */
    @Volatile
    var onRequest: ((Request) -> Unit)? = null

    fun ask(address: String, loopback: Boolean, timeoutMs: Long = ASK_TIMEOUT_MS): Boolean {
        val request = Request(address, loopback)
        pending = request
        onRequest?.invoke(request)
        try {
            request.latch.await(timeoutMs, TimeUnit.MILLISECONDS)
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
        }
        if (pending === request) pending = null
        return request.allowed
    }

    fun answer(request: Request, allow: Boolean) {
        request.allowed = allow
        if (pending === request) pending = null
        request.latch.countDown()
    }

    /** Denies whatever is waiting; used when the listener stops. */
    fun cancel() {
        pending?.let { answer(it, false) }
    }

    const val ASK_TIMEOUT_MS = 30_000L
}
