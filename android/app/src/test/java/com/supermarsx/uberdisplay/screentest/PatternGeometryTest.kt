package com.supermarsx.uberdisplay.screentest

import com.supermarsx.uberdisplay.screentest.PatternGeometry.Box
import com.supermarsx.uberdisplay.screentest.PatternGeometry.Insets
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PatternGeometryTest {
    @Test
    fun rampCoversEveryPixelOnceFromBlackToWhite() {
        for (steps in PatternGeometry.RAMP_STEPS) {
            for (length in listOf(2560, 1600, 1080, 257)) {
                val ramp = PatternGeometry.rampSteps(steps, length)
                assertEquals(minOf(steps, length), ramp.size)
                assertEquals(0, ramp.first().start)
                assertEquals(length, ramp.last().end)
                assertEquals(0, ramp.first().level)
                assertEquals(255, ramp.last().level)
                for (index in 1 until ramp.size) {
                    assertEquals("no gap or overlap", ramp[index - 1].end, ramp[index].start)
                    assertTrue("levels rise", ramp[index].level > ramp[index - 1].level)
                    assertTrue("no empty band", ramp[index].end > ramp[index].start)
                }
            }
        }
    }

    @Test
    fun rampOf256StepsHasEveryLevel() {
        val ramp = PatternGeometry.rampSteps(256, 2560)
        assertEquals((0..255).toList(), ramp.map { it.level })
        assertTrue(ramp.all { it.end - it.start == 10 })
    }

    @Test
    fun rampBandsDifferByAtMostOnePixel() {
        val widths = PatternGeometry.rampSteps(64, 1601).map { it.end - it.start }
        assertTrue(widths.toString(), widths.maxOrNull()!! - widths.minOrNull()!! <= 1)
    }

    @Test
    fun rampWithNothingToDrawIsEmptyAndOneStepIsWhite() {
        assertTrue(PatternGeometry.rampSteps(8, 0).isEmpty())
        assertEquals(listOf(PatternGeometry.Step(0, 100, 255)), PatternGeometry.rampSteps(1, 100))
        // More steps than pixels: one band per pixel.
        assertEquals(4, PatternGeometry.rampSteps(256, 4).size)
    }

    @Test
    fun gridLinesStartAtZeroAndAlwaysIncludeTheLastPixel() {
        assertArrayEquals(intArrayOf(0, 16, 32, 48, 63), PatternGeometry.gridLines(64, 16))
        // The last pixel already holds a line: it is not added twice.
        assertArrayEquals(intArrayOf(0, 16, 32, 48, 64), PatternGeometry.gridLines(65, 16))
        assertArrayEquals(intArrayOf(0), PatternGeometry.gridLines(1, 16))
        assertEquals(0, PatternGeometry.gridLines(0, 16).size)
        val lines = PatternGeometry.gridLines(2560, 44)
        assertEquals(0, lines.first())
        assertEquals(2559, lines.last())
        assertTrue(lines.toList().zipWithNext().all { (a, b) -> b > a && b - a <= 44 })
    }

    @Test
    fun checkerboardCellsAlternateInBothDirections() {
        assertTrue(PatternGeometry.checkerLit(0, 0, 1))
        assertFalse(PatternGeometry.checkerLit(1, 0, 1))
        assertFalse(PatternGeometry.checkerLit(0, 1, 1))
        assertTrue(PatternGeometry.checkerLit(1, 1, 1))
        // Two-pixel cells: a 2x2 block shares one state.
        for (y in 0..1) for (x in 0..1) assertTrue(PatternGeometry.checkerLit(x, y, 2))
        for (y in 0..1) for (x in 2..3) assertFalse(PatternGeometry.checkerLit(x, y, 2))
        for (y in 2..3) for (x in 2..3) assertTrue(PatternGeometry.checkerLit(x, y, 2))
        // Half of any even area is lit.
        var lit = 0
        for (y in 0 until 8) for (x in 0 until 8) if (PatternGeometry.checkerLit(x, y, 1)) lit++
        assertEquals(32, lit)
        // A tile of twice the cell repeats exactly.
        for (cell in 1..3) {
            for (y in 0 until 12) for (x in 0 until 12) {
                assertEquals(
                    PatternGeometry.checkerLit(x, y, cell),
                    PatternGeometry.checkerLit(x + 2 * cell, y + 2 * cell, cell)
                )
            }
        }
    }

    @Test
    fun stripesAreAsWideOnAsOff() {
        assertEquals(listOf(true, false, true, false), (0..3).map { PatternGeometry.stripeLit(it, 1) })
        assertEquals(
            listOf(true, true, true, false, false, false, true),
            (0..6).map { PatternGeometry.stripeLit(it, 3) }
        )
    }

    @Test
    fun safeAreaIsTheScreenLessTheInsets() {
        assertEquals(Box(0, 0, 2560, 1600), PatternGeometry.safeArea(2560, 1600, Insets()))
        assertEquals(Box(0, 48, 2560, 1528), PatternGeometry.safeArea(2560, 1600, Insets(top = 48, bottom = 72)))
        assertEquals(
            Box(90, 0, 2340, 1017),
            PatternGeometry.safeArea(2400, 1080, Insets(left = 90, right = 60, bottom = 63))
        )
        assertTrue(Insets().none)
        assertFalse(Insets(left = 1).none)
    }

    @Test
    fun safeAreaNeverTurnsInsideOut() {
        val box = PatternGeometry.safeArea(100, 100, Insets(left = 80, top = 70, right = 80, bottom = 70))
        assertTrue(box.width >= 0 && box.height >= 0)
        assertTrue(box.empty)
        assertEquals(Box(0, 0, 100, 100), PatternGeometry.safeArea(100, 100, Insets(-5, -5, -5, -5)))
    }

    @Test
    fun patchGridFillsTheAreaWithEqualPatchesAndGaps() {
        val patches = PatternGeometry.patchGrid(Box(0, 0, 1280, 1600), 4, 2, 32)
        assertEquals(8, patches.size)
        assertTrue(patches.all { it.width == patches[0].width && it.height == patches[0].height })
        assertEquals(32, patches[0].left)
        assertEquals(32, patches[0].top)
        assertEquals(32, patches[1].left - patches[0].right)
        assertEquals(32, patches[4].top - patches[0].bottom)
        // Row by row: the fifth patch starts the second row.
        assertEquals(patches[0].left, patches[4].left)
        assertTrue(patches.all { it.right <= 1280 - 32 && it.bottom <= 1600 - 32 })
        // Inside an offset area the patches move with it.
        val moved = PatternGeometry.patchGrid(Box(100, 50, 1380, 1650), 4, 2, 32)
        assertEquals(patches.map { Box(it.left + 100, it.top + 50, it.right + 100, it.bottom + 50) }, moved)
    }

    @Test
    fun patchGridThatDoesNotFitIsEmpty() {
        assertTrue(PatternGeometry.patchGrid(Box(0, 0, 100, 100), 4, 2, 40).isEmpty())
        assertTrue(PatternGeometry.patchGrid(Box(0, 0, 0, 100), 4, 2, 4).isEmpty())
        assertTrue(PatternGeometry.patchGrid(Box(0, 0, 100, 100), 0, 2, 4).isEmpty())
    }

    @Test
    fun bandsCutTheAreaWithNoGaps() {
        val bands = PatternGeometry.bands(Box(0, 10, 2560, 1611), 5)
        assertEquals(5, bands.size)
        assertEquals(10, bands.first().top)
        assertEquals(1611, bands.last().bottom)
        for (index in 1 until bands.size) assertEquals(bands[index - 1].bottom, bands[index].top)
        assertTrue(bands.all { it.left == 0 && it.right == 2560 })
    }

    @Test
    fun sweepStepsThroughTheColoursAndStartsAgain() {
        assertEquals(0, PatternGeometry.sweepIndex(0, 2000, 5))
        assertEquals(0, PatternGeometry.sweepIndex(1999, 2000, 5))
        assertEquals(1, PatternGeometry.sweepIndex(2000, 2000, 5))
        assertEquals(4, PatternGeometry.sweepIndex(9999, 2000, 5))
        assertEquals(0, PatternGeometry.sweepIndex(10_000, 2000, 5))
        assertEquals(0, PatternGeometry.sweepIndex(-5, 2000, 5))
    }

    @Test
    fun barMovesByTimeAndComesBackIn() {
        val width = 2560
        val bar = 64
        // It starts just off the left edge and is half way after half the crossing time.
        assertEquals(-bar, PatternGeometry.barLeft(0, width, bar, 2000))
        assertEquals((width + bar) / 2 - bar, PatternGeometry.barLeft(1_000_000_000, width, bar, 2000))
        // One whole crossing later it is where it started.
        assertEquals(-bar, PatternGeometry.barLeft(2_000_000_000, width, bar, 2000))
        // At 120 Hz every frame moves it the same distance, give or take a pixel.
        val period = 8_333_333L
        val steps = (0 until 100).map { PatternGeometry.barLeft(it * period, width, bar, 2000) }
            .zipWithNext { a, b -> b - a }
        assertTrue(steps.toString(), steps.all { it in 10..11 })
        // A missed frame is a jump of twice that.
        val jump = PatternGeometry.barLeft(12 * period, width, bar, 2000) -
            PatternGeometry.barLeft(10 * period, width, bar, 2000)
        assertTrue(jump in 21..22)
    }

    @Test
    fun nearBlackAndNearWhiteLevelsMirrorEachOther() {
        assertEquals(8, PatternGeometry.NEAR_BLACK.size)
        assertTrue(PatternGeometry.NEAR_BLACK.all { it in 1..16 })
        assertEquals(PatternGeometry.NEAR_BLACK.map { 255 - it }, PatternGeometry.NEAR_WHITE)
        assertEquals(254, PatternGeometry.NEAR_WHITE.first())
    }
}
