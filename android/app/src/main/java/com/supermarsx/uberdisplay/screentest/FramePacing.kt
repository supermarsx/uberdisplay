package com.supermarsx.uberdisplay.screentest

/**
 * Frame pacing from the times at which frames were delivered (`Choreographer` frame times,
 * in nanoseconds): the rate actually delivered, how many refreshes were missed, and how long
 * the slowest frames took. Plain arithmetic, no Android.
 *
 * Totals run from the last [reset]; percentiles and [recent] cover the last [capacity]
 * frames.
 */
class FramePacing(private val capacity: Int = 600) {
    private val ring = LongArray(capacity.coerceAtLeast(1))
    private var ringCount = 0
    private var ringNext = 0
    private var lastNs = Long.MIN_VALUE
    private var periodNs = 0L

    /** Frame intervals counted since the last [reset]. */
    var frames = 0L
        private set

    /** Refreshes that passed without a frame since the last [reset]. */
    var dropped = 0L
        private set

    /** The longest frame interval since the last [reset], in nanoseconds. */
    var worstNs = 0L
        private set

    private var totalNs = 0L

    /** The refresh rate the display says it runs at, as given to [reset]; 0 when unknown. */
    var nominalHz = 0.0
        private set

    /** Starts over. [nominalHz] is the display's refresh rate; missed refreshes count against it. */
    fun reset(nominalHz: Double) {
        this.nominalHz = if (nominalHz > 0) nominalHz else 0.0
        periodNs = if (nominalHz > 0) Math.round(1e9 / nominalHz) else 0L
        ringCount = 0
        ringNext = 0
        lastNs = Long.MIN_VALUE
        frames = 0
        dropped = 0
        worstNs = 0
        totalNs = 0
    }

    /** A frame was delivered at [timeNs]. Times that do not move forward are ignored. */
    fun frame(timeNs: Long) {
        val previous = lastNs
        if (previous != Long.MIN_VALUE && timeNs <= previous) return
        lastNs = timeNs
        if (previous == Long.MIN_VALUE) return
        val interval = timeNs - previous
        frames++
        totalNs += interval
        if (interval > worstNs) worstNs = interval
        dropped += missed(interval, periodNs)
        ring[ringNext] = interval
        ringNext = (ringNext + 1) % ring.size
        if (ringCount < ring.size) ringCount++
    }

    /** Frames per second delivered since the last [reset]; 0 before the second frame. */
    fun meanHz(): Double = if (totalNs <= 0) 0.0 else frames * 1e9 / totalNs

    /** The last intervals in nanoseconds, oldest first, for the graph. */
    fun recent(): LongArray {
        val out = LongArray(ringCount)
        recent(out)
        return out
    }

    /**
     * Copies the last intervals into [into], oldest first, without allocating; returns how
     * many were written (the newest ones when [into] is too short for all of them).
     */
    fun recent(into: LongArray): Int {
        val count = minOf(ringCount, into.size)
        val start = (if (ringCount < ring.size) 0 else ringNext) + (ringCount - count)
        for (index in 0 until count) into[index] = ring[(start + index) % ring.size]
        return count
    }

    /** How many intervals [recent] holds at most. */
    val window: Int get() = ring.size

    /**
     * The frame time in milliseconds that [percent] percent of the recent frames stayed
     * within (nearest rank); 0 when there are none.
     */
    fun percentileMs(percent: Double): Double = percentileNs(recent(), percent) / 1e6

    companion object {
        /**
         * Refreshes that passed without a frame during one [intervalNs], on a display whose
         * refresh takes [periodNs]. Half a period of jitter either way is not a miss.
         */
        fun missed(intervalNs: Long, periodNs: Long): Int {
            if (periodNs <= 0 || intervalNs <= 0) return 0
            val periods = (intervalNs + periodNs / 2) / periodNs
            return (periods - 1).coerceIn(0, Int.MAX_VALUE.toLong()).toInt()
        }

        /** The value [percent] percent of [values] do not exceed (nearest rank); 0 when empty. */
        fun percentileNs(values: LongArray, percent: Double): Long {
            if (values.isEmpty()) return 0
            val sorted = values.sortedArray()
            val rank = Math.ceil(percent.coerceIn(0.0, 100.0) / 100.0 * sorted.size).toInt()
            return sorted[(rank - 1).coerceIn(0, sorted.size - 1)]
        }
    }
}

/** The refresh rates a display offers without changing its picture size. */
object RefreshChoices {
    /** One display mode: the system's id for it, its size and its refresh rate. */
    data class Mode(val id: Int, val width: Int, val height: Int, val refresh: Float)

    /**
     * The modes of [all] with the size of [current], slowest first, one per refresh rate.
     * Nothing is assumed about which rates exist: the list is whatever the display reports.
     */
    fun atSize(current: Mode, all: List<Mode>): List<Mode> = all
        .filter { it.width == current.width && it.height == current.height && it.refresh > 0f }
        .sortedWith(compareBy<Mode>({ it.refresh }, { it.id }))
        .distinctBy { Math.round(it.refresh * 100f) }
}
