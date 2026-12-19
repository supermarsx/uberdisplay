package com.supermarsx.uberdisplay.screentest

import com.supermarsx.uberdisplay.screentest.EdgeZones.Edge
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TouchStatsTest {
    /** Feeds [count] samples at [hz], with times in whole milliseconds as events carry them. */
    private fun feed(stats: TouchStats, hz: Double, count: Int, startMs: Long = 10_000) {
        for (index in 0 until count) stats.sample(startMs + Math.round(index * 1000.0 / hz))
    }

    @Test
    fun mostContactsAtOnceIsKept() {
        val stats = TouchStats()
        stats.contacts(1)
        stats.contacts(2)
        stats.contacts(5)
        stats.contacts(3)
        stats.contacts(0)
        assertEquals(0, stats.contacts)
        assertEquals(5, stats.maxContacts)
        stats.contacts(2)
        assertEquals(5, stats.maxContacts)
    }

    @Test
    fun sampleRateOfSteadyMoves() {
        for (hz in listOf(60.0, 120.0, 240.0, 360.0)) {
            val stats = TouchStats()
            feed(stats, hz, (hz * 2).toInt())
            // Whole-millisecond times cost a little accuracy at the fast end.
            assertEquals(hz, stats.sampleHz, hz * 0.02)
            assertEquals(hz, stats.peakHz, hz * 0.03)
            assertEquals((hz * 2).toLong(), stats.samples)
        }
    }

    @Test
    fun noEstimateFromAFewSamples() {
        val stats = TouchStats()
        feed(stats, 120.0, 8)
        assertEquals(0.0, stats.sampleHz, 0.0)
        assertEquals(8, stats.samples)
    }

    @Test
    fun aPauseDoesNotLowerTheRate() {
        val stats = TouchStats()
        feed(stats, 120.0, 120, startMs = 1_000)
        val before = stats.sampleHz
        // The finger rests for a second, then moves on.
        feed(stats, 120.0, 120, startMs = 3_000)
        assertEquals(120.0, before, 3.0)
        assertEquals(120.0, stats.sampleHz, 3.0)
        assertEquals(120.0, stats.peakHz, 4.0)
    }

    @Test
    fun aNewGestureStartsANewEstimate() {
        val stats = TouchStats()
        feed(stats, 240.0, 240, startMs = 1_000)
        stats.gestureEnded()
        // Too few samples in the second stroke: the earlier estimate stands.
        feed(stats, 60.0, 5, startMs = 2_010)
        assertEquals(240.0, stats.sampleHz, 6.0)
    }

    @Test
    fun batchedSamplesCountLikeAnyOther() {
        // Three historical samples and the newest per frame at 60 frames per second.
        val stats = TouchStats()
        var time = 5_000.0
        for (frame in 0 until 60) {
            for (sample in 0 until 4) {
                stats.sample(Math.round(time))
                time += 1000.0 / 240
            }
        }
        assertEquals(240.0, stats.sampleHz, 6.0)
    }

    @Test
    fun resetForgetsEverything() {
        val stats = TouchStats()
        stats.contacts(4)
        feed(stats, 120.0, 100)
        stats.reset()
        assertEquals(0, stats.maxContacts)
        assertEquals(0, stats.samples)
        assertEquals(0.0, stats.sampleHz, 0.0)
        assertEquals(0.0, stats.peakHz, 0.0)
    }

    @Test
    fun traceGridCoversTheScreenWithAPartCellAtTheFarEdges() {
        val grid = TraceGrid(2560, 1600, 100)
        assertEquals(26, grid.columns)
        assertEquals(16, grid.rows)
        assertEquals(416, grid.total)
        assertEquals(0, grid.touched)
        val exact = TraceGrid(1000, 500, 100)
        assertEquals(10 to 5, exact.columns to exact.rows)
    }

    @Test
    fun traceGridMarksEachCellOnce() {
        val grid = TraceGrid(1000, 500, 100)
        assertTrue(grid.mark(5f, 5f))
        assertFalse(grid.mark(99.9f, 99.9f))
        assertTrue(grid.mark(100f, 0f))
        assertTrue(grid.isMarked(0, 0))
        assertTrue(grid.isMarked(1, 0))
        assertFalse(grid.isMarked(2, 0))
        assertEquals(2, grid.touched)
        assertEquals(2f / 50f, grid.fraction, 1e-6f)
    }

    @Test
    fun traceGridTakesSamplesOnTheVeryEdgeAndRefusesOnesOutside() {
        val grid = TraceGrid(1000, 500, 100)
        // Some panels report the size itself for the last pixel.
        assertTrue(grid.mark(1000f, 500f))
        assertTrue(grid.isMarked(9, 4))
        assertFalse(grid.mark(-1f, 20f))
        assertFalse(grid.mark(Float.NaN, 20f))
        assertFalse(grid.isMarked(-1, 0))
        assertFalse(grid.isMarked(10, 0))
        assertEquals(1, grid.touched)
    }

    @Test
    fun traceGridFullyTracedHasNoDeadCells() {
        val grid = TraceGrid(640, 480, 64)
        for (y in 0 until 480 step 16) for (x in 0 until 640 step 16) grid.mark(x.toFloat(), y.toFloat())
        assertEquals(grid.total, grid.touched)
        assertEquals(1f, grid.fraction, 0f)
        grid.clear()
        assertEquals(0, grid.touched)
        assertFalse(grid.isMarked(0, 0))
    }

    @Test
    fun traceGridLeavesADeadZoneUnmarked() {
        // A panel that reports nothing between x = 200 and x = 300.
        val grid = TraceGrid(500, 100, 100)
        for (x in 0 until 500 step 10) {
            if (x in 200 until 300) continue
            grid.mark(x.toFloat(), 50f)
        }
        assertEquals(4, grid.touched)
        assertFalse(grid.isMarked(2, 0))
    }

    @Test
    fun emptyTraceGridIsHarmless() {
        val grid = TraceGrid(0, 0, 100)
        assertEquals(0, grid.total)
        assertFalse(grid.mark(1f, 1f))
        assertEquals(0f, grid.fraction, 0f)
    }

    @Test
    fun edgeIsTheSideATouchStartsOn() {
        val w = 2560
        val h = 1600
        assertEquals(Edge.LEFT, EdgeZones.edgeAt(3f, 800f, w, h, 48))
        assertEquals(Edge.RIGHT, EdgeZones.edgeAt(2555f, 800f, w, h, 48))
        assertEquals(Edge.TOP, EdgeZones.edgeAt(1280f, 10f, w, h, 48))
        assertEquals(Edge.BOTTOM, EdgeZones.edgeAt(1280f, 1590f, w, h, 48))
        assertNull(EdgeZones.edgeAt(1280f, 800f, w, h, 48))
        // Just inside and just outside the band.
        assertEquals(Edge.LEFT, EdgeZones.edgeAt(47f, 800f, w, h, 48))
        assertNull(EdgeZones.edgeAt(48f, 800f, w, h, 48))
        assertEquals(Edge.RIGHT, EdgeZones.edgeAt(2512f, 800f, w, h, 48))
        assertNull(EdgeZones.edgeAt(2511f, 800f, w, h, 48))
    }

    @Test
    fun inACornerTheNearerEdgeWins() {
        assertEquals(Edge.TOP, EdgeZones.edgeAt(30f, 5f, 2560, 1600, 48))
        assertEquals(Edge.LEFT, EdgeZones.edgeAt(5f, 30f, 2560, 1600, 48))
        assertEquals(Edge.BOTTOM, EdgeZones.edgeAt(2530f, 1597f, 2560, 1600, 48))
        assertNull(EdgeZones.edgeAt(10f, 10f, 0, 0, 48))
        assertNull(EdgeZones.edgeAt(10f, 10f, 100, 100, 0))
    }

    @Test
    fun edgeCountsKeepStartedAndTakenApart() {
        val counts = EdgeZones.Counts()
        counts.started(Edge.LEFT)
        counts.started(Edge.LEFT)
        counts.taken(Edge.LEFT)
        counts.started(Edge.BOTTOM)
        assertEquals(2, counts.startedAt(Edge.LEFT))
        assertEquals(1, counts.takenAt(Edge.LEFT))
        assertEquals(1, counts.startedAt(Edge.BOTTOM))
        assertEquals(0, counts.takenAt(Edge.BOTTOM))
        assertEquals(0, counts.startedAt(Edge.TOP))
        counts.clear()
        assertEquals(0, counts.startedAt(Edge.LEFT))
        assertEquals(0, counts.takenAt(Edge.LEFT))
    }
}
