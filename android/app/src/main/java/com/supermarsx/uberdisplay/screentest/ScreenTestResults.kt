package com.supermarsx.uberdisplay.screentest

import java.util.Locale

/** What one run of the moving-bar test measured in one display mode. */
data class RefreshResult(
    /** The refresh rate the display said it ran at. */
    val nominalHz: Float,
    /** Frames per second actually delivered. */
    val deliveredHz: Float,
    val frames: Long,
    val dropped: Long,
    /** The frame time 99 percent of the last frames stayed within, in milliseconds. */
    val p99Ms: Float
)

/** The results of the screen test so far; see [ScreenTestResults]. */
data class ScreenTestSummary(
    val patternsViewed: Int,
    val patternsAvailable: Int,
    /** One entry per display mode the moving-bar test ran in, in the order they were tried. */
    val refresh: List<RefreshResult> = emptyList(),
    /** 0 when no touch test was used. */
    val maxContacts: Int = 0,
    /** Touch samples per second, 0 when not measured. */
    val touchSampleHz: Float = 0f,
    /** Share of the trace grid touched, 0..1; null when the trace grid was not used. */
    val traceCoverage: Float? = null,
    /** The outcome of the local decode test as one line; null when it was not run. */
    val decoder: String? = null
)

/**
 * The screen tester's results since the app started. Kept in memory only: they describe
 * this run of the app, and the diagnostics report includes them when there are any.
 */
object ScreenTestResults {
    private val lock = Any()
    private val viewed = LinkedHashSet<ScreenTestPattern>()
    private var available = 0
    private val refresh = LinkedHashMap<Int, RefreshResult>()
    private var maxContacts = 0
    private var touchSampleHz = 0f
    private var traceCoverage: Float? = null
    private var decoder: String? = null

    /** [pattern] was shown; [availableCount] is how many this device offers. */
    fun viewed(pattern: ScreenTestPattern, availableCount: Int) = synchronized(lock) {
        viewed.add(pattern)
        available = availableCount
    }

    /** The latest figures of the moving-bar test; a later run in the same mode replaces them. */
    fun motion(result: RefreshResult) = synchronized(lock) {
        refresh[Math.round(result.nominalHz * 100f)] = result
    }

    /** Contacts and sample rate only ever go up: the best a touch test has seen. */
    fun touch(contacts: Int, sampleHz: Float) = synchronized(lock) {
        if (contacts > maxContacts) maxContacts = contacts
        if (sampleHz > touchSampleHz) touchSampleHz = sampleHz
    }

    fun trace(coverage: Float) = synchronized(lock) {
        traceCoverage = coverage.coerceIn(0f, 1f)
    }

    fun decoder(line: String) = synchronized(lock) {
        decoder = line
    }

    fun clear() = synchronized(lock) {
        viewed.clear()
        available = 0
        refresh.clear()
        maxContacts = 0
        touchSampleHz = 0f
        traceCoverage = null
        decoder = null
    }

    /** Null until the screen test has been opened. */
    fun summary(): ScreenTestSummary? = synchronized(lock) {
        if (viewed.isEmpty()) return null
        ScreenTestSummary(
            patternsViewed = viewed.size,
            patternsAvailable = maxOf(available, viewed.size),
            refresh = refresh.values.toList(),
            maxContacts = maxContacts,
            touchSampleHz = touchSampleHz,
            traceCoverage = traceCoverage,
            decoder = decoder
        )
    }

    /** The summary as the lines of the diagnostics report and of the results page. */
    fun lines(s: ScreenTestSummary): List<String> {
        val lines = ArrayList<String>()
        lines += "Patterns viewed: ${s.patternsViewed} of ${s.patternsAvailable}"
        if (s.refresh.isEmpty()) {
            lines += "Refresh: not measured (the moving bar test was not run)"
        } else {
            for (r in s.refresh) {
                lines += "Refresh: the ${hz(r.nominalHz)} Hz mode delivered ${one(r.deliveredHz)} Hz over " +
                    "${r.frames} frames, ${r.dropped} dropped, 99% of frames within ${one(r.p99Ms)} ms"
            }
        }
        lines += "Touch contacts at once: " + if (s.maxContacts > 0) s.maxContacts.toString() else "not measured"
        lines += "Touch sample rate: " +
            if (s.touchSampleHz > 0f) "about ${Math.round(s.touchSampleHz)} per second" else "not measured"
        lines += "Trace grid: " +
            (s.traceCoverage?.let { "${Math.round(it * 100f)}% of cells touched" } ?: "not used")
        lines += "Local decode test: " + (s.decoder ?: "not run")
        return lines
    }

    private fun one(value: Float): String = String.format(Locale.US, "%.1f", value)

    /** "120" for 120.0, "59.94" for 59.94. */
    private fun hz(value: Float): String {
        val whole = Math.round(value)
        return if (Math.abs(value - whole) < 0.05f) whole.toString() else String.format(Locale.US, "%.2f", value)
    }
}
