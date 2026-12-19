package com.supermarsx.uberdisplay.screentest

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class FramePacingTest {
    private fun periodNs(hz: Double): Long = Math.round(1e9 / hz)

    /** Frame times of a steady run at [hz], with the frames in [skipped] never delivered. */
    private fun run(hz: Double, frames: Int, skipped: Set<Int> = emptySet(), jitterNs: Long = 0): FramePacing {
        val pacing = FramePacing()
        pacing.reset(hz)
        val period = periodNs(hz)
        for (index in 0..frames) {
            if (index in skipped) continue
            // Alternating early and late, as real frame times are.
            val jitter = if (index % 2 == 0) jitterNs else -jitterNs
            pacing.frame(1_000_000_000L + index * period + jitter)
        }
        return pacing
    }

    @Test
    fun steadyRunsDeliverTheirRateWithNoDrops() {
        for (hz in listOf(60.0, 90.0, 120.0, 144.0, 240.0)) {
            val pacing = run(hz, 600)
            assertEquals(600, pacing.frames)
            assertEquals(hz, pacing.meanHz(), 0.01)
            assertEquals(0, pacing.dropped)
            assertEquals(1000.0 / hz, pacing.percentileMs(99.0), 0.001)
            assertEquals(1000.0 / hz, pacing.percentileMs(50.0), 0.001)
            assertEquals(periodNs(hz), pacing.worstNs)
        }
    }

    @Test
    fun jitterOfLessThanHalfAPeriodIsNotADrop() {
        for (hz in listOf(60.0, 120.0, 240.0)) {
            val pacing = run(hz, 600, jitterNs = periodNs(hz) / 5)
            assertEquals(0, pacing.dropped)
            assertEquals(hz, pacing.meanHz(), 0.1)
        }
    }

    @Test
    fun aMissedFrameCountsOnceAndShowsInTheRate() {
        // One frame in ten is never delivered.
        val skipped = (5 until 600 step 10).toSet()
        for (hz in listOf(60.0, 120.0, 240.0)) {
            val pacing = run(hz, 600, skipped)
            assertEquals(60, pacing.dropped)
            assertEquals(540, pacing.frames)
            assertEquals(hz * 0.9, pacing.meanHz(), 0.05)
            assertEquals(2 * periodNs(hz), pacing.worstNs)
        }
    }

    @Test
    fun aLongStallCountsEveryRefreshItCovered() {
        val period = periodNs(120.0)
        val pacing = FramePacing()
        pacing.reset(120.0)
        pacing.frame(0)
        pacing.frame(period)
        // 100 ms with nothing: twelve refreshes, eleven of them missed.
        pacing.frame(period + 12 * period)
        assertEquals(11, pacing.dropped)
        assertEquals(2, pacing.frames)
    }

    @Test
    fun percentilesAt60Hz() {
        // 100 frames: 96 on time, 3 took two refreshes, 1 took three.
        val period = periodNs(60.0)
        val pacing = FramePacing()
        pacing.reset(60.0)
        var time = 0L
        pacing.frame(time)
        for (index in 0 until 100) {
            time += when {
                index == 50 -> 3 * period
                index % 25 == 0 -> 2 * period
                else -> period
            }
            pacing.frame(time)
        }
        assertEquals(16.667, pacing.percentileMs(50.0), 0.001)
        assertEquals(16.667, pacing.percentileMs(96.0), 0.001)
        assertEquals(33.333, pacing.percentileMs(97.0), 0.001)
        assertEquals(33.333, pacing.percentileMs(99.0), 0.001)
        assertEquals(50.0, pacing.percentileMs(100.0), 0.001)
        // Indices 0, 25 and 75 took two refreshes, index 50 three.
        assertEquals(3 * 1 + 2, pacing.dropped)
    }

    @Test
    fun percentilesAt120And240Hz() {
        for ((hz, expectedMs) in listOf(120.0 to 8.333, 240.0 to 4.167)) {
            // Two slow frames in 198: the 98th percentile is still an on-time frame.
            val pacing = run(hz, 200, skipped = setOf(40, 120))
            assertEquals(198, pacing.frames)
            assertEquals(expectedMs, pacing.percentileMs(98.0), 0.001)
            assertEquals(2 * expectedMs, pacing.percentileMs(99.5), 0.001)
            assertEquals(2, pacing.dropped)
        }
    }

    @Test
    fun aDisplayThatRunsSlowerThanItsModeDropsEveryOtherRefresh() {
        // The mode says 120 Hz but frames only come at 60.
        val pacing = FramePacing()
        pacing.reset(120.0)
        for (index in 0..120) pacing.frame(index * periodNs(60.0))
        assertEquals(60.0, pacing.meanHz(), 0.01)
        assertEquals(120, pacing.dropped)
    }

    @Test
    fun missedRoundsToTheNearestWholeRefresh() {
        val period = periodNs(240.0)
        assertEquals(0, FramePacing.missed(period, period))
        assertEquals(0, FramePacing.missed(period * 14 / 10, period))
        assertEquals(1, FramePacing.missed(period * 16 / 10, period))
        assertEquals(1, FramePacing.missed(2 * period, period))
        assertEquals(3, FramePacing.missed(4 * period, period))
        // A frame that came early is not a negative miss, and no period means no count.
        assertEquals(0, FramePacing.missed(period / 3, period))
        assertEquals(0, FramePacing.missed(period, 0))
    }

    @Test
    fun percentileIsNearestRank() {
        val values = longArrayOf(5, 1, 4, 2, 3)
        assertEquals(1, FramePacing.percentileNs(values, 0.0))
        assertEquals(1, FramePacing.percentileNs(values, 20.0))
        assertEquals(3, FramePacing.percentileNs(values, 50.0))
        assertEquals(5, FramePacing.percentileNs(values, 99.0))
        assertEquals(5, FramePacing.percentileNs(values, 100.0))
        assertEquals(0, FramePacing.percentileNs(LongArray(0), 99.0))
    }

    @Test
    fun timesThatDoNotMoveForwardAreIgnored() {
        val pacing = FramePacing()
        pacing.reset(60.0)
        pacing.frame(1000)
        pacing.frame(1000)
        pacing.frame(500)
        assertEquals(0, pacing.frames)
        assertEquals(0.0, pacing.meanHz(), 0.0)
        assertEquals(0.0, pacing.percentileMs(99.0), 0.0)
    }

    @Test
    fun recentKeepsOnlyTheNewestIntervalsOldestFirst() {
        val pacing = FramePacing(capacity = 4)
        pacing.reset(0.0)
        var time = 0L
        pacing.frame(time)
        for (interval in 1L..6L) {
            time += interval
            pacing.frame(time)
        }
        assertArrayEquals(longArrayOf(3, 4, 5, 6), pacing.recent())
        // Totals still cover everything.
        assertEquals(6, pacing.frames)
        assertEquals(6, pacing.worstNs)
        // No rate given: nothing can count as dropped.
        assertEquals(0, pacing.dropped)
        // A shorter destination gets the newest ones.
        val two = LongArray(2)
        assertEquals(2, pacing.recent(two))
        assertArrayEquals(longArrayOf(5, 6), two)
        val six = LongArray(6)
        assertEquals(4, pacing.recent(six))
        assertArrayEquals(longArrayOf(3, 4, 5, 6, 0, 0), six)
    }

    @Test
    fun resetStartsOver() {
        val pacing = run(60.0, 100, skipped = setOf(10))
        assertTrue(pacing.dropped > 0)
        pacing.reset(120.0)
        assertEquals(0, pacing.frames)
        assertEquals(0, pacing.dropped)
        assertEquals(0, pacing.worstNs)
        assertEquals(0, pacing.recent().size)
        assertEquals(120.0, pacing.nominalHz, 0.0)
        // The first frame after a reset has nothing to be measured against.
        pacing.frame(5_000_000_000L)
        assertEquals(0, pacing.frames)
    }

    @Test
    fun refreshChoicesAreTheModesAtTheCurrentSize() {
        val current = RefreshChoices.Mode(3, 2560, 1600, 120f)
        val all = listOf(
            RefreshChoices.Mode(1, 2560, 1600, 60f),
            RefreshChoices.Mode(2, 1920, 1200, 60f),
            current,
            RefreshChoices.Mode(4, 2560, 1600, 144f),
            RefreshChoices.Mode(5, 1920, 1200, 144f),
            RefreshChoices.Mode(6, 2560, 1600, 240f),
            RefreshChoices.Mode(7, 2560, 1600, 59.94f),
            // The same rate twice (some devices list a mode more than once).
            RefreshChoices.Mode(8, 2560, 1600, 120f)
        )
        assertEquals(listOf(7, 1, 3, 4, 6), RefreshChoices.atSize(current, all).map { it.id })
    }

    @Test
    fun refreshChoicesOfADisplayWithOneMode() {
        val only = RefreshChoices.Mode(1, 1280, 800, 60f)
        assertEquals(listOf(only), RefreshChoices.atSize(only, listOf(only)))
        assertTrue(RefreshChoices.atSize(only, emptyList()).isEmpty())
    }
}
