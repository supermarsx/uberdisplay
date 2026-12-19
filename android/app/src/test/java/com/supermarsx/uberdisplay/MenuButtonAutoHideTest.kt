package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.ui.MenuButtonAutoHide
import com.supermarsx.uberdisplay.ui.MenuButtonAutoHide.Look
import com.supermarsx.uberdisplay.ui.MenuButtonAutoHide.Mode
import com.supermarsx.uberdisplay.ui.MenuButtonReveal
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MenuButtonAutoHideTest {
    private fun watching(mode: Mode, delayMs: Long = 3000L): MenuButtonAutoHide {
        val state = MenuButtonAutoHide()
        state.configure(mode, delayMs, 0L)
        state.setPicture(true, 0L)
        return state
    }

    @Test
    fun settingValuesMapToModes() {
        assertEquals(Mode.NEVER, Mode.of("never"))
        assertEquals(Mode.HIDE, Mode.of("hide"))
        assertEquals(Mode.FADE, Mode.of("fade"))
        assertEquals(Mode.FADE, Mode.of(null))
        assertEquals(Mode.FADE, Mode.of("other"))
    }

    @Test
    fun itFadesOnlyAfterTheDelay() {
        val state = watching(Mode.FADE)
        assertEquals(3000L, state.deadline())
        assertEquals(Look.SHOWN, state.tick(2999L))
        assertEquals(Look.FADED, state.tick(3000L))
        assertNull(state.deadline())
        assertEquals(0.45f, state.opacity(45), 0.001f)
    }

    @Test
    fun hideModeHidesCompletely() {
        val state = watching(Mode.HIDE)
        assertEquals(Look.HIDDEN, state.tick(3000L))
        assertEquals(0f, state.opacity(45), 0f)
    }

    @Test
    fun neverModeStaysShown() {
        val state = watching(Mode.NEVER)
        assertNull(state.deadline())
        assertEquals(Look.SHOWN, state.tick(1_000_000L))
        assertEquals(MenuButtonAutoHide.SHOWN_OPACITY, state.opacity(45), 0f)
    }

    @Test
    fun nothingHidesBeforeThePictureIsShowing() {
        val state = MenuButtonAutoHide()
        state.configure(Mode.HIDE, 3000L, 0L)
        assertNull(state.deadline())
        assertEquals(Look.SHOWN, state.tick(60_000L))
        // The wait starts when the picture does.
        state.setPicture(true, 60_000L)
        assertEquals(63_000L, state.deadline())
        assertEquals(Look.SHOWN, state.tick(62_000L))
        assertEquals(Look.HIDDEN, state.tick(63_000L))
        // And losing the picture shows the button again.
        state.setPicture(false, 70_000L)
        assertEquals(Look.SHOWN, state.look)
    }

    @Test
    fun anOpenMenuKeepsTheButtonShown() {
        val state = watching(Mode.HIDE)
        state.setMenuOpen(true, 1000L)
        assertNull(state.deadline())
        assertEquals(Look.SHOWN, state.tick(100_000L))
        // Closing it starts the wait from that moment.
        state.setMenuOpen(false, 100_000L)
        assertEquals(103_000L, state.deadline())
        assertEquals(Look.SHOWN, state.tick(102_999L))
        assertEquals(Look.HIDDEN, state.tick(103_000L))
    }

    @Test
    fun openingTheMenuWhileHiddenShowsTheButton() {
        val state = watching(Mode.HIDE)
        state.tick(5000L)
        assertEquals(Look.HIDDEN, state.look)
        state.setMenuOpen(true, 6000L)
        assertEquals(Look.SHOWN, state.look)
    }

    @Test
    fun draggingKeepsTheButtonShown() {
        val state = watching(Mode.FADE)
        state.setDragging(true, 2000L)
        assertEquals(Look.SHOWN, state.tick(50_000L))
        state.setDragging(false, 50_000L)
        assertEquals(53_000L, state.deadline())
        assertEquals(Look.FADED, state.tick(53_000L))
    }

    @Test
    fun wakingRestartsTheWait() {
        val state = watching(Mode.HIDE)
        state.tick(3000L)
        assertEquals(Look.HIDDEN, state.look)
        state.wake(10_000L)
        assertEquals(Look.SHOWN, state.look)
        assertEquals(13_000L, state.deadline())
        state.wake(12_000L)
        assertEquals(Look.SHOWN, state.tick(14_000L))
        assertEquals(Look.HIDDEN, state.tick(15_000L))
    }

    @Test
    fun aPressOnAHiddenButtonOnlyBringsItBack() {
        val state = watching(Mode.HIDE)
        // Hidden by the time of the press, even if nothing ticked in between.
        assertTrue(state.press(4000L))
        assertEquals(Look.SHOWN, state.look)
        // The next press is an ordinary one.
        assertFalse(state.press(4500L))
    }

    @Test
    fun aPressOnAFadedOrShownButtonIsAnOrdinaryPress() {
        val faded = watching(Mode.FADE)
        faded.tick(5000L)
        assertEquals(Look.FADED, faded.look)
        assertFalse(faded.press(6000L))
        assertEquals(Look.SHOWN, faded.look)
        val shown = watching(Mode.HIDE)
        assertFalse(shown.press(1000L))
    }

    @Test
    fun newSettingsShowTheButtonAndApplyAtOnce() {
        val state = watching(Mode.HIDE)
        state.tick(3000L)
        state.configure(Mode.FADE, 1000L, 20_000L)
        assertEquals(Look.SHOWN, state.look)
        assertEquals(Look.FADED, state.tick(21_000L))
        state.configure(Mode.NEVER, 1000L, 30_000L)
        assertEquals(Look.SHOWN, state.tick(90_000L))
    }

    @Test
    fun fadedOpacityIsNeverMoreThanShown() {
        val state = watching(Mode.FADE)
        state.tick(3000L)
        assertEquals(MenuButtonAutoHide.SHOWN_OPACITY, state.opacity(100), 0f)
        assertEquals(0.1f, state.opacity(10), 0.001f)
        assertEquals(0f, state.opacity(-20), 0f)
    }

    // region reveal gestures

    private fun reveal() = MenuButtonReveal(tapMs = 300L, tapSlop = 20f, swipeMs = 600L)

    @Test
    fun aQuickThreeFingerTapIsRecognised() {
        val reveal = reveal()
        reveal.down(500f, 500f, 0L)
        reveal.pointerDown(2)
        reveal.pointerDown(3)
        reveal.move(505f, 498f)
        val stroke = reveal.up(505f, 498f, 150L)
        assertNotNull(stroke)
        assertTrue(reveal.isThreeFingerTap(stroke!!))
        assertFalse(reveal.isQuickSwipe(stroke))
    }

    @Test
    fun otherFingerCountsSlowTapsAndMovedTapsAreNotAThreeFingerTap() {
        val two = reveal()
        two.down(500f, 500f, 0L)
        two.pointerDown(2)
        assertFalse(two.isThreeFingerTap(two.up(500f, 500f, 100L)!!))

        val four = reveal()
        four.down(500f, 500f, 0L)
        four.pointerDown(3)
        four.pointerDown(4)
        assertFalse(four.isThreeFingerTap(four.up(500f, 500f, 100L)!!))

        val slow = reveal()
        slow.down(500f, 500f, 0L)
        slow.pointerDown(3)
        assertFalse(slow.isThreeFingerTap(slow.up(500f, 500f, 300L)!!))

        val moved = reveal()
        moved.down(500f, 500f, 0L)
        moved.pointerDown(3)
        moved.move(560f, 500f)
        // Moving back does not make it a tap again.
        assertFalse(moved.isThreeFingerTap(moved.up(500f, 500f, 100L)!!))
    }

    @Test
    fun aQuickOneFingerStrokeIsASwipeCandidate() {
        val reveal = reveal()
        reveal.down(5f, 600f, 0L)
        reveal.move(120f, 604f)
        val stroke = reveal.up(200f, 606f, 250L)!!
        assertTrue(reveal.isQuickSwipe(stroke))
        assertEquals(5f, stroke.startX, 0f)
        assertEquals(200f, stroke.endX, 0f)

        val slow = reveal()
        slow.down(5f, 600f, 0L)
        assertFalse(slow.isQuickSwipe(slow.up(200f, 600f, 900L)!!))

        val still = reveal()
        still.down(5f, 600f, 0L)
        assertFalse(still.isQuickSwipe(still.up(6f, 600f, 100L)!!))
    }

    @Test
    fun aCancelledOrUnstartedGestureGivesNothing() {
        val reveal = reveal()
        assertNull(reveal.up(0f, 0f, 10L))
        reveal.down(5f, 5f, 0L)
        reveal.cancel()
        reveal.pointerDown(3)
        assertNull(reveal.up(5f, 5f, 50L))
    }

    // endregion
}
