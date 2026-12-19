package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.TouchFeedbackTracker
import com.supermarsx.uberdisplay.input.TouchFeedbackTracker.Companion.KIND_PEN
import com.supermarsx.uberdisplay.input.TouchFeedbackTracker.Companion.KIND_PEN_HOVER
import com.supermarsx.uberdisplay.input.TouchFeedbackTracker.Companion.KIND_TOUCH
import com.supermarsx.uberdisplay.input.TouchFeedbackTracker.Companion.PHASE_DOWN
import com.supermarsx.uberdisplay.input.TouchFeedbackTracker.Companion.PHASE_FREE
import com.supermarsx.uberdisplay.input.TouchFeedbackTracker.Companion.PHASE_HOVER
import com.supermarsx.uberdisplay.input.TouchFeedbackTracker.Companion.PHASE_RELEASED
import com.supermarsx.uberdisplay.input.TouchFeedbackTracker.Companion.TOOL_ERASER
import com.supermarsx.uberdisplay.input.TouchFeedbackTracker.Companion.TOOL_FINGER
import com.supermarsx.uberdisplay.input.TouchFeedbackTracker.Companion.TOOL_STYLUS
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TouchFeedbackTrackerTest {
    private fun finger(t: TouchFeedbackTracker, id: Int, x: Float, y: Float, now: Long, sent: Boolean = true) =
        t.down(id, TOOL_FINGER, x, y, 1f, false, sent, now)

    @Test
    fun downTracksPositionToolAndSentState() {
        val t = TouchFeedbackTracker()
        val slot = finger(t, 3, 10f, 20f, 100L)
        assertTrue(slot >= 0)
        assertEquals(PHASE_DOWN, t.phase(slot))
        assertEquals(3, t.pointerId(slot))
        assertEquals(TOOL_FINGER, t.tool(slot))
        assertEquals(10f, t.x(slot), 0f)
        assertEquals(20f, t.y(slot), 0f)
        assertTrue(t.sent(slot))
        assertEquals(1, t.activeCount())
        assertTrue(t.hasAny())
    }

    @Test
    fun eachPointerIdHasItsOwnSlot() {
        val t = TouchFeedbackTracker()
        val a = finger(t, 0, 1f, 1f, 0L)
        val b = finger(t, 1, 2f, 2f, 5L)
        val c = finger(t, 2, 3f, 3f, 9L)
        assertEquals(3, setOf(a, b, c).size)
        assertEquals(3, t.activeCount())

        assertTrue(t.move(1, TOOL_FINGER, 50f, 60f, 1f, false, true))
        assertEquals(50f, t.x(b), 0f)
        assertEquals(60f, t.y(b), 0f)
        // The others did not move.
        assertEquals(1f, t.x(a), 0f)
        assertEquals(3f, t.x(c), 0f)
    }

    @Test
    fun startPositionStaysWhereThePointerLanded() {
        val t = TouchFeedbackTracker()
        val slot = finger(t, 0, 10f, 20f, 0L)
        t.move(0, TOOL_FINGER, 300f, 400f, 1f, false, true)
        assertEquals(10f, t.startX(slot), 0f)
        assertEquals(20f, t.startY(slot), 0f)
        assertEquals(300f, t.x(slot), 0f)
    }

    @Test
    fun moveOfAnUnknownPointerIsIgnored() {
        val t = TouchFeedbackTracker()
        assertFalse(t.move(7, TOOL_FINGER, 1f, 1f, 1f, false, true))
        assertFalse(t.hasAny())
    }

    @Test
    fun sentStateCanChangeDuringAGesture() {
        val t = TouchFeedbackTracker()
        val slot = finger(t, 0, 1f, 1f, 0L, sent = true)
        t.move(0, TOOL_FINGER, 2f, 2f, 1f, false, false)
        assertFalse(t.sent(slot))
    }

    @Test
    fun upFadesThenFreesTheSlot() {
        val t = TouchFeedbackTracker()
        t.releaseMs = 200L
        val slot = finger(t, 0, 5f, 6f, 0L)
        t.up(0, 1000L)
        assertEquals(PHASE_RELEASED, t.phase(slot))
        assertEquals(0, t.activeCount())
        // It stays where it was released.
        assertEquals(5f, t.x(slot), 0f)

        assertEquals(0f, t.releaseProgress(slot, 1000L), 0f)
        assertEquals(0.5f, t.releaseProgress(slot, 1100L), 0.0001f)
        assertTrue(t.prune(1100L))
        assertEquals(PHASE_RELEASED, t.phase(slot))

        assertFalse(t.prune(1200L))
        assertEquals(PHASE_FREE, t.phase(slot))
        assertFalse(t.hasAny())
    }

    @Test
    fun releaseProgressIsClamped() {
        val t = TouchFeedbackTracker()
        t.releaseMs = 100L
        val slot = finger(t, 0, 0f, 0f, 0L)
        t.up(0, 500L)
        assertEquals(0f, t.releaseProgress(slot, 400L), 0f)
        assertEquals(1f, t.releaseProgress(slot, 9000L), 0f)
    }

    @Test
    fun zeroReleaseTimeFreesAtOnce() {
        val t = TouchFeedbackTracker()
        t.releaseMs = 0L
        val slot = finger(t, 0, 0f, 0f, 0L)
        t.up(0, 10L)
        assertEquals(PHASE_FREE, t.phase(slot))
        assertFalse(t.prune(10L))
    }

    @Test
    fun oneFingerLiftingLeavesTheOthersDown() {
        val t = TouchFeedbackTracker()
        val a = finger(t, 0, 1f, 1f, 0L)
        val b = finger(t, 1, 2f, 2f, 0L)
        t.up(0, 50L)
        assertEquals(PHASE_RELEASED, t.phase(a))
        assertEquals(PHASE_DOWN, t.phase(b))
        assertTrue(t.move(1, TOOL_FINGER, 9f, 9f, 1f, false, true))
        // A released pointer no longer follows moves.
        assertFalse(t.move(0, TOOL_FINGER, 9f, 9f, 1f, false, true))
        assertEquals(1f, t.x(a), 0f)
    }

    @Test
    fun cancelReleasesEveryPointerThatIsDown() {
        val t = TouchFeedbackTracker()
        val a = finger(t, 0, 1f, 1f, 0L)
        val b = finger(t, 1, 2f, 2f, 0L)
        val pen = t.hover(5, TOOL_STYLUS, 3f, 3f, false, true)
        t.cancel(100L)
        assertEquals(PHASE_RELEASED, t.phase(a))
        assertEquals(PHASE_RELEASED, t.phase(b))
        // A hovering pen is not part of the cancelled gesture.
        assertEquals(PHASE_HOVER, t.phase(pen))
    }

    @Test
    fun aNewDownForTheSameIdKeepsTheOldRippleInItsOwnSlot() {
        val t = TouchFeedbackTracker()
        val first = finger(t, 0, 1f, 1f, 0L)
        t.up(0, 10L)
        val second = finger(t, 0, 40f, 40f, 20L)
        assertNotEquals(first, second)
        assertEquals(PHASE_RELEASED, t.phase(first))
        assertEquals(PHASE_DOWN, t.phase(second))
        assertEquals(second, t.slotOf(0))
    }

    @Test
    fun aRepeatedDownForAPointerThatIsDownReusesItsSlot() {
        val t = TouchFeedbackTracker()
        val first = finger(t, 0, 1f, 1f, 0L)
        val second = finger(t, 0, 8f, 8f, 5L)
        assertEquals(first, second)
        assertEquals(1, t.activeCount())
        assertEquals(8f, t.x(first), 0f)
    }

    @Test
    fun capacityIsFixedAndFadingSlotsAreReusedOldestFirst() {
        val t = TouchFeedbackTracker(capacity = 3)
        val a = finger(t, 0, 0f, 0f, 0L)
        val b = finger(t, 1, 0f, 0f, 0L)
        val c = finger(t, 2, 0f, 0f, 0L)
        // Full of pointers that are down: a fourth is not tracked, and nothing is disturbed.
        assertEquals(-1, finger(t, 3, 0f, 0f, 1L))
        assertEquals(3, t.activeCount())

        t.up(1, 10L)
        t.up(0, 20L)
        // The slot released first is taken first.
        assertEquals(b, finger(t, 4, 0f, 0f, 30L))
        assertEquals(a, finger(t, 5, 0f, 0f, 31L))
        assertEquals(PHASE_DOWN, t.phase(c))
        assertEquals(-1, finger(t, 6, 0f, 0f, 32L))
    }

    @Test
    fun stylusCarriesPressureAndButton() {
        val t = TouchFeedbackTracker()
        val slot = t.down(0, TOOL_STYLUS, 1f, 1f, 0.25f, false, true, 0L)
        assertEquals(TOOL_STYLUS, t.tool(slot))
        assertEquals(0.25f, t.pressure(slot), 0f)
        assertFalse(t.button(slot))

        t.move(0, TOOL_STYLUS, 2f, 2f, 0.75f, true, true)
        assertEquals(0.75f, t.pressure(slot), 0f)
        assertTrue(t.button(slot))
    }

    @Test
    fun pressureIsClampedToTheUnitRange() {
        val t = TouchFeedbackTracker()
        val slot = t.down(0, TOOL_STYLUS, 0f, 0f, 1.8f, false, true, 0L)
        assertEquals(1f, t.pressure(slot), 0f)
        t.move(0, TOOL_STYLUS, 0f, 0f, -0.5f, false, true)
        assertEquals(0f, t.pressure(slot), 0f)
    }

    @Test
    fun eraserIsItsOwnToolAndCanReplaceTheStylusMidStroke() {
        val t = TouchFeedbackTracker()
        val slot = t.down(0, TOOL_ERASER, 0f, 0f, 0.5f, false, true, 0L)
        assertEquals(TOOL_ERASER, t.tool(slot))
        t.move(0, TOOL_STYLUS, 0f, 0f, 0.5f, false, true)
        assertEquals(TOOL_STYLUS, t.tool(slot))
    }

    @Test
    fun hoverHasNoPressureAndLeavesNothingBehind() {
        val t = TouchFeedbackTracker()
        val slot = t.hover(0, TOOL_STYLUS, 4f, 5f, true, false)
        assertEquals(PHASE_HOVER, t.phase(slot))
        assertEquals(0f, t.pressure(slot), 0f)
        assertTrue(t.button(slot))
        assertFalse(t.sent(slot))

        // Moving keeps the same slot.
        assertEquals(slot, t.hover(0, TOOL_STYLUS, 6f, 7f, false, true))
        assertEquals(6f, t.x(slot), 0f)
        assertTrue(t.sent(slot))

        t.hoverExit(0)
        assertEquals(PHASE_FREE, t.phase(slot))
        assertFalse(t.hasAny())
    }

    @Test
    fun aHoveringPenKeepsItsSlotWhenItLands() {
        val t = TouchFeedbackTracker()
        val hover = t.hover(0, TOOL_STYLUS, 1f, 1f, false, true)
        val down = t.down(0, TOOL_STYLUS, 2f, 2f, 0.4f, false, true, 10L)
        assertEquals(hover, down)
        assertEquals(PHASE_DOWN, t.phase(down))
        assertEquals(1, t.activeCount())
    }

    @Test
    fun hoverReportsDoNotReplaceAPointerThatIsDown() {
        val t = TouchFeedbackTracker()
        val slot = t.down(0, TOOL_STYLUS, 2f, 2f, 0.4f, false, true, 0L)
        assertEquals(slot, t.hover(0, TOOL_STYLUS, 9f, 9f, false, true))
        assertEquals(PHASE_DOWN, t.phase(slot))
        assertEquals(2f, t.x(slot), 0f)
        // Nor does the hover ending lift it.
        t.hoverExit(0)
        assertEquals(PHASE_DOWN, t.phase(slot))
    }

    @Test
    fun sinceDownCountsFromTheTouch() {
        val t = TouchFeedbackTracker()
        val slot = finger(t, 0, 0f, 0f, 1000L)
        assertEquals(150L, t.sinceDown(slot, 1150L))
        // An event stamped slightly ahead of the frame clock never goes negative.
        assertEquals(0L, t.sinceDown(slot, 990L))
    }

    @Test
    fun clearForgetsEverythingWithoutAFade() {
        val t = TouchFeedbackTracker()
        finger(t, 0, 0f, 0f, 0L)
        finger(t, 1, 0f, 0f, 0L)
        t.up(1, 5L)
        t.hover(9, TOOL_STYLUS, 0f, 0f, false, true)
        t.clear()
        assertFalse(t.hasAny())
        assertFalse(t.prune(6L))
    }

    @Test
    fun kindFollowsToolAndHover() {
        assertEquals(KIND_TOUCH, TouchFeedbackTracker.kindOf(TOOL_FINGER, false))
        assertEquals(KIND_PEN, TouchFeedbackTracker.kindOf(TOOL_STYLUS, false))
        assertEquals(KIND_PEN, TouchFeedbackTracker.kindOf(TOOL_ERASER, false))
        assertEquals(KIND_PEN_HOVER, TouchFeedbackTracker.kindOf(TOOL_STYLUS, true))
        assertEquals(KIND_PEN_HOVER, TouchFeedbackTracker.kindOf(TOOL_ERASER, true))
    }

    @Test
    fun animationsFollowTheSystemAnimatorScale() {
        assertFalse(TouchFeedbackTracker.animationsEnabled(0f))
        assertTrue(TouchFeedbackTracker.animationsEnabled(1f))
        assertTrue(TouchFeedbackTracker.animationsEnabled(0.5f))
    }
}
