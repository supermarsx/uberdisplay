package com.supermarsx.uberdisplay.screentest

import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

class ScreenTestResultsTest {
    @Before
    fun start() = ScreenTestResults.clear()

    @After
    fun finish() = ScreenTestResults.clear()

    @Test
    fun nothingUntilTheTestWasOpened() {
        assertNull(ScreenTestResults.summary())
        // Figures alone, with no pattern shown, are not a run of the test.
        ScreenTestResults.touch(3, 120f)
        assertNull(ScreenTestResults.summary())
    }

    @Test
    fun patternsAreCountedOnce() {
        ScreenTestResults.viewed(ScreenTestPattern.BLACK, 23)
        ScreenTestResults.viewed(ScreenTestPattern.WHITE, 23)
        ScreenTestResults.viewed(ScreenTestPattern.BLACK, 23)
        val summary = ScreenTestResults.summary()!!
        assertEquals(2, summary.patternsViewed)
        assertEquals(23, summary.patternsAvailable)
        assertTrue(summary.refresh.isEmpty())
        assertEquals(0, summary.maxContacts)
        assertNull(summary.traceCoverage)
        assertNull(summary.decoder)
    }

    @Test
    fun oneRefreshResultPerModeAndTheLatestWins() {
        ScreenTestResults.viewed(ScreenTestPattern.MOTION, 23)
        ScreenTestResults.motion(RefreshResult(120f, 118.2f, 600, 9, 16.7f))
        ScreenTestResults.motion(RefreshResult(60f, 60f, 300, 0, 16.7f))
        ScreenTestResults.motion(RefreshResult(120f, 119.9f, 2400, 1, 8.4f))
        val refresh = ScreenTestResults.summary()!!.refresh
        assertEquals(listOf(120f, 60f), refresh.map { it.nominalHz })
        assertEquals(2400, refresh[0].frames)
        assertEquals(1, refresh[0].dropped)
    }

    @Test
    fun touchFiguresOnlyGoUp() {
        ScreenTestResults.viewed(ScreenTestPattern.TOUCH_POINTS, 23)
        ScreenTestResults.touch(5, 238f)
        ScreenTestResults.touch(2, 120f)
        ScreenTestResults.touch(3, 241f)
        val summary = ScreenTestResults.summary()!!
        assertEquals(5, summary.maxContacts)
        assertEquals(241f, summary.touchSampleHz, 0f)
    }

    @Test
    fun linesOfAFullRun() {
        val lines = ScreenTestResults.lines(
            ScreenTestSummary(
                patternsViewed = 12,
                patternsAvailable = 24,
                refresh = listOf(
                    RefreshResult(120f, 119.84f, 2400, 3, 8.56f),
                    RefreshResult(59.94f, 59.9f, 600, 0, 16.7f)
                ),
                maxContacts = 10,
                touchSampleHz = 239.6f,
                traceCoverage = 0.973f,
                decoder = "H.264 320x240 through c2.qti.avc.decoder (hardware), 300 frames shown, no error"
            )
        )
        assertEquals(
            listOf(
                "Patterns viewed: 12 of 24",
                "Refresh: the 120 Hz mode delivered 119.8 Hz over 2400 frames, 3 dropped, 99% of frames within 8.6 ms",
                "Refresh: the 59.94 Hz mode delivered 59.9 Hz over 600 frames, 0 dropped, 99% of frames within 16.7 ms",
                "Touch contacts at once: 10",
                "Touch sample rate: about 240 per second",
                "Trace grid: 97% of cells touched",
                "Local decode test: H.264 320x240 through c2.qti.avc.decoder (hardware), 300 frames shown, no error"
            ),
            lines
        )
    }

    @Test
    fun linesSayWhatWasNotMeasured() {
        assertEquals(
            listOf(
                "Patterns viewed: 1 of 23",
                "Refresh: not measured (the moving bar test was not run)",
                "Touch contacts at once: not measured",
                "Touch sample rate: not measured",
                "Trace grid: not used",
                "Local decode test: not run"
            ),
            ScreenTestResults.lines(ScreenTestSummary(patternsViewed = 1, patternsAvailable = 23))
        )
    }

    @Test
    fun clearForgetsTheRun() {
        ScreenTestResults.viewed(ScreenTestPattern.TOUCH_TRACE, 23)
        ScreenTestResults.trace(0.5f)
        ScreenTestResults.decoder("H.264")
        assertEquals(0.5f, ScreenTestResults.summary()!!.traceCoverage!!, 0f)
        ScreenTestResults.clear()
        assertNull(ScreenTestResults.summary())
    }

    @Test
    fun hdrAndDecoderPatternsAreOnlyOfferedWhereTheyWork() {
        val all = ScreenTestPattern.available(hdr = true, decoder = true)
        assertEquals(ScreenTestPattern.values().toList(), all)
        val plain = ScreenTestPattern.available(hdr = false, decoder = false)
        assertFalse(ScreenTestPattern.HDR in plain)
        assertFalse(ScreenTestPattern.DECODER in plain)
        assertEquals(all.size - 2, plain.size)
        assertTrue(ScreenTestPattern.HDR in ScreenTestPattern.available(hdr = true, decoder = false))
    }

    @Test
    fun steppingWrapsRoundAtBothEnds() {
        val list = ScreenTestPattern.available(hdr = false, decoder = true)
        assertEquals(ScreenTestPattern.WHITE, ScreenTestPattern.step(list, ScreenTestPattern.BLACK, 1))
        assertEquals(ScreenTestPattern.RESULTS, ScreenTestPattern.step(list, ScreenTestPattern.BLACK, -1))
        assertEquals(ScreenTestPattern.BLACK, ScreenTestPattern.step(list, ScreenTestPattern.RESULTS, 1))
        // HDR is skipped where it is not offered, and a pattern no longer offered restarts the list.
        assertEquals(ScreenTestPattern.MOTION, ScreenTestPattern.step(list, ScreenTestPattern.CONTRAST, 1))
        assertEquals(ScreenTestPattern.BLACK, ScreenTestPattern.step(list, ScreenTestPattern.HDR, 1))
    }

    @Test
    fun touchTestsDoNotStepOnATapAndSolidsHaveAColour() {
        for (pattern in ScreenTestPattern.values()) {
            assertEquals(pattern.name, pattern.group != ScreenTestGroup.TOUCH, pattern.tapSteps)
        }
        assertEquals(0xFF000000.toInt(), ScreenTestPattern.BLACK.solid)
        assertEquals(0xFFFFFFFF.toInt(), ScreenTestPattern.WHITE.solid)
        assertEquals(0xFF808080.toInt(), ScreenTestPattern.GREY_50.solid)
        assertNull(ScreenTestPattern.GRADIENT.solid)
    }

    @Test
    fun testClipBarCrossesThePictureOnce() {
        assertEquals(0, TestClipPicture.barLeft(0))
        assertEquals(TestClipPicture.WIDTH - 24, TestClipPicture.barLeft(TestClipPicture.FRAMES - 1))
        val lefts = (0 until TestClipPicture.FRAMES).map { TestClipPicture.barLeft(it) }
        assertTrue(lefts.zipWithNext().all { (a, b) -> b > a })
        // The bar is white, the ramp behind it is not, and every sample is a legal video level.
        assertEquals(235, TestClipPicture.luma(5, 10, 0))
        assertTrue(TestClipPicture.luma(200, 10, 0) < 235)
        for (frame in 0 until TestClipPicture.FRAMES) {
            for (y in 0 until TestClipPicture.HEIGHT step 7) {
                for (x in 0 until TestClipPicture.WIDTH step 5) {
                    assertTrue(TestClipPicture.luma(x, y, frame) in 16..235)
                }
            }
        }
    }
}
