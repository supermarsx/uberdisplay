package com.supermarsx.uberdisplay

import android.util.Log

/**
 * The app's log: every message goes to logcat and into a rolling in-memory list that the
 * diagnostics screen and report show. Turning diagnostics off stops both.
 */
object Diagnostics {
    enum class Severity { INFO, ERROR }

    /** One recorded message. [atMs] is wall-clock time. */
    data class Event(val atMs: Long, val severity: Severity, val message: String)

    /** How many events are kept; the oldest are dropped first. */
    const val MAX_EVENTS = 500

    @Volatile
    private var enabled: Boolean = true

    private val events = ArrayDeque<Event>()

    fun setEnabled(value: Boolean) {
        enabled = value
    }

    fun isEnabled(): Boolean = enabled

    fun logInfo(message: String) {
        if (!enabled) return
        record(Severity.INFO, message)
        Log.i("Diagnostics", message)
    }

    fun logError(message: String, throwable: Throwable? = null) {
        if (!enabled) return
        if (throwable == null) {
            record(Severity.ERROR, message)
            Log.e("Diagnostics", message)
        } else {
            record(Severity.ERROR, "$message (${throwable.javaClass.simpleName}: ${throwable.message})")
            Log.e("Diagnostics", message, throwable)
        }
    }

    /** Adds to the in-memory list only. Uses no Android class, so it runs anywhere. */
    internal fun record(severity: Severity, message: String, atMs: Long = System.currentTimeMillis()) {
        synchronized(events) {
            while (events.size >= MAX_EVENTS) events.removeFirst()
            events.addLast(Event(atMs, severity, message))
        }
    }

    /** The recorded events, oldest first. */
    fun events(): List<Event> = synchronized(events) { events.toList() }

    fun clearEvents() {
        synchronized(events) { events.clear() }
    }
}
