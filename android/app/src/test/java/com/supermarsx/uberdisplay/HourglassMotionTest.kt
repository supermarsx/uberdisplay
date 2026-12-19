package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.ui.HourglassMotion
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HourglassMotionTest {
    private val eps = 1e-4f

    @Test
    fun sharedProportions() {
        assertEquals(24f, HourglassMotion.VIEWPORT, 0f)
        assertEquals(3f, HourglassMotion.BAR_TOP_Y, 0f)
        assertEquals(21f, HourglassMotion.BAR_BOTTOM_Y, 0f)
        assertEquals(2f, HourglassMotion.NECK_WIDTH, 0f)
        assertEquals(12f, HourglassMotion.CENTER, 0f)
        assertEquals(2400L, HourglassMotion.CYCLE_MS)
        // The two bulbs are the same height either side of the centre.
        assertEquals(
            HourglassMotion.CENTER - HourglassMotion.GLASS_TOP_Y,
            HourglassMotion.GLASS_BOTTOM_Y - HourglassMotion.CENTER,
            eps
        )
    }

    @Test
    fun startsWithFullTopAndEmptyBottom() {
        val f = HourglassMotion.frameAt(0f)
        assertEquals(HourglassMotion.TOP_FULL, f.topLevel, eps)
        assertEquals(1f, f.bottomNear, eps)
        assertEquals(1f, f.bottomFar, eps)
        assertEquals(0f, f.rotationDegrees, 0f)
        assertTrue(f.streamOn)
    }

    @Test
    fun sandDrainsSteadilyWhileTheGlassStandsUpright() {
        var previous = HourglassMotion.frameAt(0f)
        var p = 0.01f
        while (p < HourglassMotion.DRAIN_END) {
            val f = HourglassMotion.frameAt(p)
            assertTrue("top falls at $p", f.topLevel < previous.topLevel)
            assertTrue("pile grows at $p", f.bottomNear < previous.bottomNear)
            assertEquals(1f, f.bottomFar, eps)
            assertEquals(0f, f.rotationDegrees, 0f)
            assertTrue(f.streamOn)
            previous = f
            p += 0.01f
        }
    }

    @Test
    fun halfwayThroughTheDrainHalfTheSandHasMoved() {
        val f = HourglassMotion.frameAt(HourglassMotion.DRAIN_END / 2f)
        assertEquals(HourglassMotion.TOP_FULL / 2f, f.topLevel, eps)
        assertEquals(1f - HourglassMotion.BOTTOM_FULL / 2f, f.bottomNear, eps)
    }

    @Test
    fun drainEndsWithEmptyTopSettledPileAndNoStream() {
        val f = HourglassMotion.frameAt(HourglassMotion.DRAIN_END)
        assertEquals(0f, f.topLevel, eps)
        assertEquals(1f - HourglassMotion.BOTTOM_FULL, f.bottomNear, eps)
        assertEquals(1f, f.bottomFar, eps)
        assertFalse(f.streamOn)
        assertEquals(0f, f.rotationDegrees, eps)
    }

    @Test
    fun turnIsAnEasedHalfRotation() {
        val start = HourglassMotion.DRAIN_END
        val span = 1f - start
        val quarter = HourglassMotion.frameAt(start + span * 0.25f).rotationDegrees
        val middle = HourglassMotion.frameAt(start + span * 0.5f).rotationDegrees
        val threeQuarter = HourglassMotion.frameAt(start + span * 0.75f).rotationDegrees
        assertEquals(90f, middle, 0.01f)
        // Eased: slow at both ends, so less than linear early and more than linear late.
        assertTrue(quarter < 45f)
        assertTrue(threeQuarter > 135f)
        assertEquals(180f, quarter + threeQuarter, 0.01f)
        assertEquals(180f, HourglassMotion.frameAt(1f).rotationDegrees, eps)

        var previous = -1f
        var p = start
        while (p <= 1f) {
            val f = HourglassMotion.frameAt(p)
            assertTrue(f.rotationDegrees >= previous)
            assertFalse(f.streamOn)
            assertEquals(0f, f.topLevel, 0f)
            previous = f.rotationDegrees
            p += 0.005f
        }
    }

    @Test
    fun endOfCycleMatchesTheStartTurnedOver() {
        // After a half turn the bottom bulb is on top: its sand must sit where a full top
        // bulb's sand sits, so the loop restarts without a jump.
        val end = HourglassMotion.frameAt(1f)
        val start = HourglassMotion.frameAt(0f)
        assertEquals(180f, end.rotationDegrees, eps)
        assertEquals(0f, end.bottomNear, eps)
        assertEquals(start.topLevel, end.bottomFar, eps)
        assertEquals(0f, end.topLevel, eps)
    }

    @Test
    fun sandBandStaysInsideTheBulb() {
        var p = 0f
        while (p <= 1f) {
            val f = HourglassMotion.frameAt(p)
            assertTrue(f.topLevel in 0f..1f)
            assertTrue(f.bottomNear in 0f..1f)
            assertTrue(f.bottomFar in 0f..1f)
            assertTrue(f.bottomFar >= f.bottomNear)
            p += 0.01f
        }
    }

    @Test
    fun outOfRangePhasesAreClamped() {
        assertEquals(HourglassMotion.frameAt(0f), HourglassMotion.frameAt(-3f))
        assertEquals(HourglassMotion.frameAt(1f), HourglassMotion.frameAt(7f))
        assertEquals(HourglassMotion.frameAt(0f), HourglassMotion.frameAt(Float.NaN))
    }

    @Test
    fun phaseWrapsEveryCycle() {
        assertEquals(0f, HourglassMotion.phaseAt(0), 0f)
        assertEquals(0.5f, HourglassMotion.phaseAt(1200), eps)
        assertEquals(0f, HourglassMotion.phaseAt(2400), 0f)
        assertEquals(0.25f, HourglassMotion.phaseAt(2400 * 3 + 600), eps)
        assertEquals(0.75f, HourglassMotion.phaseAt(-600), eps)
        assertEquals(0.5f, HourglassMotion.phaseAt(500, 1000), eps)
        assertEquals(0f, HourglassMotion.phaseAt(500, 0), 0f)
    }

    @Test
    fun staticFrameIsAnUprightHalfRunGlass() {
        val f = HourglassMotion.staticFrame()
        assertEquals(0f, f.rotationDegrees, 0f)
        assertTrue(f.topLevel > 0f)
        assertTrue(f.bottomNear < 1f)
        assertEquals(HourglassMotion.staticFrame(), f)
    }

    @Test
    fun removeAnimationsSettingSwitchesAnimationOff() {
        assertFalse(HourglassMotion.animationsEnabled(0f))
        assertFalse(HourglassMotion.animationsEnabled(Float.NaN))
        assertTrue(HourglassMotion.animationsEnabled(1f))
        assertTrue(HourglassMotion.animationsEnabled(0.5f))
    }

    @Test
    fun easingRunsFromZeroToOne() {
        assertEquals(0f, HourglassMotion.easeInOut(0f), 0f)
        assertEquals(0.5f, HourglassMotion.easeInOut(0.5f), eps)
        assertEquals(1f, HourglassMotion.easeInOut(1f), 0f)
        assertEquals(0f, HourglassMotion.easeInOut(-1f), 0f)
        assertEquals(1f, HourglassMotion.easeInOut(2f), 0f)
    }

    @Test
    fun levelsMapOntoTheViewport() {
        val start = HourglassMotion.frameAt(0f)
        assertEquals(5f, HourglassMotion.topSurfaceY(start), eps)
        assertEquals(HourglassMotion.GLASS_BOTTOM_Y, HourglassMotion.bottomNearY(start), eps)
        val drained = HourglassMotion.frameAt(HourglassMotion.DRAIN_END)
        assertEquals(12f, HourglassMotion.topSurfaceY(drained), eps)
        assertEquals(15.5f, HourglassMotion.bottomNearY(drained), eps)
        assertEquals(HourglassMotion.GLASS_BOTTOM_Y, HourglassMotion.bottomFarY(drained), eps)
    }
}
