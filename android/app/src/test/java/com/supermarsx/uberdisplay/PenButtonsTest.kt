package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.PenAction
import com.supermarsx.uberdisplay.input.PenButtonBits
import com.supermarsx.uberdisplay.input.PenButtonConfig
import com.supermarsx.uberdisplay.input.PenButtonMap
import com.supermarsx.uberdisplay.input.PenButtonTracker
import com.supermarsx.uberdisplay.input.PenGesture
import com.supermarsx.uberdisplay.input.PenHold
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PenButtonsTest {
    private val none = emptyList<PenGesture>()

    private fun tracker(double: Boolean = false, long: Boolean = false) = PenButtonTracker(
        PenButtonConfig(clickMs = 400, doubleClickMs = 300, flickPx = 50f, doubleAssigned = double, longAssigned = long)
    )

    private fun PenButtonTracker.down(now: Long, touching: Boolean = false, x: Float = 0f, y: Float = 0f) =
        sample(now, true, touching, x, y)

    private fun PenButtonTracker.up(now: Long, touching: Boolean = false, x: Float = 0f, y: Float = 0f) =
        sample(now, false, touching, x, y)

    // region mapping

    @Test
    fun holdValuesMapAndUnknownFallsBackToBarrel() {
        assertEquals(PenHold.BARREL, PenButtonMap.hold("barrel"))
        assertEquals(PenHold.ERASER, PenButtonMap.hold("eraser"))
        assertEquals(PenHold.PAN, PenButtonMap.hold("pan"))
        assertEquals(PenHold.CTRL, PenButtonMap.hold("ctrl"))
        assertEquals(PenHold.ALT, PenButtonMap.hold("alt"))
        assertEquals(PenHold.SHIFT, PenButtonMap.hold("shift"))
        assertEquals(PenHold.SPACE, PenButtonMap.hold("space"))
        assertEquals(PenHold.NONE, PenButtonMap.hold("none"))
        assertEquals(PenHold.BARREL, PenButtonMap.hold(null))
        assertEquals(PenHold.BARREL, PenButtonMap.hold("something else"))
    }

    @Test
    fun onlyTheModifierHoldsCarryAKey() {
        assertEquals(113, PenHold.CTRL.keyCode)
        assertEquals(57, PenHold.ALT.keyCode)
        assertEquals(59, PenHold.SHIFT.keyCode)
        assertEquals(62, PenHold.SPACE.keyCode)
        for (hold in listOf(PenHold.BARREL, PenHold.ERASER, PenHold.PAN, PenHold.NONE)) assertFalse(hold.isKey)
    }

    @Test
    fun actionValuesMap() {
        assertEquals(PenAction.None, PenButtonMap.action("none", "Ctrl+C", "Copy"))
        assertEquals(PenAction.RightClick, PenButtonMap.action("right_click", null, null))
        assertEquals(PenAction.EraserToggle, PenButtonMap.action("eraser_toggle", null, null))
        assertEquals(PenAction.SessionMenu, PenButtonMap.action("menu", null, null))
        assertEquals(PenAction.KeyboardOverlay, PenButtonMap.action("keyboard", null, null))
        assertEquals(PenAction.Rotate, PenButtonMap.action("rotate", null, null))
        assertEquals(PenAction.ToggleTouch, PenButtonMap.action("touch", null, null))
        assertEquals(PenAction.Undo, PenButtonMap.action("undo", null, null))
        assertEquals(PenAction.Redo, PenButtonMap.action("redo", null, null))
        assertEquals(PenAction.Keys("Ctrl+C"), PenButtonMap.action("keys", " Ctrl+C ", "Copy"))
        assertEquals(PenAction.MacroButton("Copy"), PenButtonMap.action("macro", "Ctrl+C", "Copy"))
        assertEquals(PenAction.None, PenButtonMap.action(null, "Ctrl+C", "Copy"))
        assertEquals(PenAction.None, PenButtonMap.action("unknown", "Ctrl+C", "Copy"))
    }

    @Test
    fun unfinishedAssignmentIsNothing() {
        assertEquals(PenAction.None, PenButtonMap.action("keys", "  ", "Copy"))
        assertEquals(PenAction.None, PenButtonMap.action("keys", null, null))
        assertEquals(PenAction.None, PenButtonMap.action("macro", "Ctrl+C", ""))
        assertEquals(PenAction.None, PenButtonMap.action("macro", null, null))
    }

    @Test
    fun everyActionRoundTripsThroughItsValue() {
        val actions = listOf(
            PenAction.None, PenAction.RightClick, PenAction.EraserToggle, PenAction.SessionMenu,
            PenAction.KeyboardOverlay, PenAction.Rotate, PenAction.ToggleTouch, PenAction.Undo,
            PenAction.Redo, PenAction.Keys("Alt+Tab"), PenAction.MacroButton("Save")
        )
        for (action in actions) {
            assertEquals(action, PenButtonMap.action(PenButtonMap.valueOf(action), "Alt+Tab", "Save"))
        }
    }

    @Test
    fun emptySettingsGiveTheDefaults() {
        val profile = PenButtonMap.profile { null }
        assertEquals(PenHold.BARREL, profile.hold)
        assertEquals(PenAction.None, profile.click)
        assertEquals(PenAction.None, profile.doubleClick)
        assertEquals(PenAction.None, profile.longPress)
        for (gesture in PenGesture.values()) assertEquals(PenAction.None, profile.actionFor(gesture))
    }

    @Test
    fun combinationsSavedBeforeTheActionListStillApply() {
        val stored = mapOf("pen_macro_click" to "Ctrl+Z", "pen_macro_double_click" to "Ctrl+Y")
        val profile = PenButtonMap.profile { stored[it] }
        assertEquals(PenAction.Keys("Ctrl+Z"), profile.click)
        assertEquals(PenAction.Keys("Ctrl+Y"), profile.doubleClick)
        assertEquals(PenAction.None, profile.longPress)
    }

    @Test
    fun profileReadsEveryAssignment() {
        val stored = mapOf(
            "pen_side_button" to "space",
            "pen_button_click" to "undo",
            "pen_macro_click" to "Ctrl+C",
            "pen_button_double" to "macro",
            "pen_button_double_macro" to "Save",
            "pen_button_long" to "keys",
            "pen_macro_long_press" to "Alt+Tab",
            "pen_macro_swipe_left" to "Ctrl+Left"
        )
        val profile = PenButtonMap.profile { stored[it] }
        assertEquals(PenHold.SPACE, profile.hold)
        assertEquals(PenAction.Undo, profile.actionFor(PenGesture.CLICK))
        assertEquals(PenAction.MacroButton("Save"), profile.actionFor(PenGesture.DOUBLE_CLICK))
        assertEquals(PenAction.Keys("Alt+Tab"), profile.actionFor(PenGesture.LONG_PRESS))
        assertEquals(PenAction.Keys("Ctrl+Left"), profile.actionFor(PenGesture.FLICK_LEFT))
        assertEquals(PenAction.None, profile.actionFor(PenGesture.FLICK_UP))
    }

    @Test
    fun buttonBits() {
        assertTrue(PenButtonBits.side(0x20))
        assertTrue(PenButtonBits.side(0x02))
        assertFalse(PenButtonBits.side(0x40))
        assertTrue(PenButtonBits.second(0x40))
        assertTrue(PenButtonBits.second(0x04))
        assertFalse(PenButtonBits.second(0x20))
        assertFalse(PenButtonBits.side(0))
    }

    // endregion

    // region recogniser

    @Test
    fun clickFiresOnReleaseWhenNoDoubleClickIsAssigned() {
        val t = tracker()
        assertEquals(none, t.down(1000))
        assertNull(t.deadline)
        assertEquals(listOf(PenGesture.CLICK), t.up(1100))
        assertNull(t.deadline)
    }

    @Test
    fun withoutDoubleClickTwoQuickClicksAreTwoClicks() {
        val t = tracker()
        t.down(1000)
        assertEquals(listOf(PenGesture.CLICK), t.up(1050))
        t.down(1100)
        assertEquals(listOf(PenGesture.CLICK), t.up(1150))
    }

    @Test
    fun clickWaitsForTheWindowWhenDoubleClickIsAssigned() {
        val t = tracker(double = true)
        t.down(1000)
        assertEquals(none, t.up(1100))
        assertEquals(1400L, t.deadline)
        assertEquals(none, t.poll(1399))
        assertEquals(listOf(PenGesture.CLICK), t.poll(1400))
        assertNull(t.deadline)
        assertEquals(none, t.poll(2000))
    }

    @Test
    fun doubleClickDoesNotFireTheSingleClick() {
        val t = tracker(double = true)
        val seen = ArrayList<PenGesture>()
        seen += t.down(1000)
        seen += t.up(1100)
        seen += t.down(1250)
        seen += t.up(1330)
        seen += t.poll(5000)
        assertEquals(listOf(PenGesture.DOUBLE_CLICK), seen)
        assertNull(t.deadline)
    }

    @Test
    fun secondPressAfterTheWindowIsTwoClicks() {
        val t = tracker(double = true)
        t.down(1000)
        t.up(1100)
        // The timer was late: the new press delivers the click that was waiting.
        assertEquals(listOf(PenGesture.CLICK), t.down(1400))
        assertEquals(none, t.up(1450))
        assertEquals(listOf(PenGesture.CLICK), t.poll(1750))
    }

    @Test
    fun thirdClickStartsANewSequence() {
        val t = tracker(double = true)
        t.down(1000)
        t.up(1050)
        t.down(1100)
        assertEquals(listOf(PenGesture.DOUBLE_CLICK), t.up(1150))
        t.down(1200)
        assertEquals(none, t.up(1250))
        assertEquals(listOf(PenGesture.CLICK), t.poll(1550))
    }

    @Test
    fun slowPressIsNotAClick() {
        val t = tracker()
        t.down(1000)
        assertEquals(none, t.up(1400))
    }

    @Test
    fun longPressFiresWhileHeldAndNotAgainOnRelease() {
        val t = tracker(long = true)
        t.down(1000)
        assertEquals(1400L, t.deadline)
        assertEquals(none, t.poll(1399))
        assertEquals(listOf(PenGesture.LONG_PRESS), t.poll(1400))
        assertNull(t.deadline)
        assertEquals(none, t.down(1500))
        assertEquals(none, t.up(1600))
    }

    @Test
    fun longPressFiresOnALateRelease() {
        val t = tracker(long = true)
        t.down(1000)
        assertEquals(listOf(PenGesture.LONG_PRESS), t.up(1500))
    }

    @Test
    fun longPressIsNotRecognisedUnlessAssigned() {
        val t = tracker()
        t.down(1000)
        assertNull(t.deadline)
        assertEquals(none, t.poll(3000))
        assertEquals(none, t.up(3100))
    }

    @Test
    fun quickClickStillWorksWhenLongPressIsAssigned() {
        val t = tracker(long = true)
        t.down(1000)
        assertEquals(listOf(PenGesture.CLICK), t.up(1200))
        assertEquals(none, t.poll(1400))
    }

    @Test
    fun drawingWithTheButtonHeldIsNeitherClickNorLongPress() {
        val t = tracker(double = true, long = true)
        t.down(1000)
        assertEquals(none, t.down(1050, touching = true))
        assertNull(t.deadline)
        assertEquals(none, t.poll(1500))
        assertEquals(none, t.up(1600))
        assertEquals(none, t.poll(5000))
    }

    @Test
    fun pressThatStartsOnTheGlassIsSpent() {
        val t = tracker(long = true)
        assertEquals(none, t.down(1000, touching = true))
        assertNull(t.deadline)
        assertEquals(none, t.up(1100))
    }

    @Test
    fun flickFiresOnceAndCancelsClickAndLongPress() {
        val t = tracker(long = true)
        t.down(1000)
        assertEquals(none, t.down(1050, x = 30f))
        assertEquals(listOf(PenGesture.FLICK_RIGHT), t.down(1100, x = 60f))
        assertEquals(none, t.down(1150, x = 200f))
        assertEquals(none, t.poll(1500))
        assertEquals(none, t.up(1600, x = 200f))
    }

    @Test
    fun flickDirections() {
        fun flick(x: Float, y: Float): List<PenGesture> {
            val t = tracker()
            t.down(0, x = 100f, y = 100f)
            return t.down(10, x = 100f + x, y = 100f + y)
        }
        assertEquals(listOf(PenGesture.FLICK_UP), flick(0f, -60f))
        assertEquals(listOf(PenGesture.FLICK_DOWN), flick(0f, 60f))
        assertEquals(listOf(PenGesture.FLICK_LEFT), flick(-60f, 10f))
        assertEquals(listOf(PenGesture.FLICK_RIGHT), flick(60f, -10f))
        assertEquals(none, flick(40f, 40f))
    }

    @Test
    fun noFlickAfterALongPress() {
        val t = tracker(long = true)
        t.down(1000)
        assertEquals(listOf(PenGesture.LONG_PRESS), t.poll(1400))
        assertEquals(none, t.down(1500, x = 300f))
    }

    @Test
    fun firstClickIsDeliveredWhenTheSecondPressBecomesSomethingElse() {
        // Second press turns into drawing.
        var t = tracker(double = true)
        t.down(1000)
        t.up(1050)
        t.down(1100)
        assertEquals(listOf(PenGesture.CLICK), t.down(1150, touching = true))
        assertEquals(none, t.up(1300))

        // Second press turns into a long-press.
        t = tracker(double = true, long = true)
        t.down(1000)
        t.up(1050)
        t.down(1100)
        assertEquals(listOf(PenGesture.CLICK, PenGesture.LONG_PRESS), t.poll(1500))
        assertEquals(none, t.up(1600))

        // Second press is held too long with no long-press assigned.
        t = tracker(double = true)
        t.down(1000)
        t.up(1050)
        t.down(1100)
        assertEquals(listOf(PenGesture.CLICK), t.up(1600))

        // Second press turns into a flick.
        t = tracker(double = true)
        t.down(1000)
        t.up(1050)
        t.down(1100)
        assertEquals(listOf(PenGesture.CLICK, PenGesture.FLICK_DOWN), t.down(1150, y = 80f))
    }

    @Test
    fun resetDropsAWaitingClick() {
        val t = tracker(double = true)
        t.down(1000)
        t.up(1050)
        t.reset()
        assertNull(t.deadline)
        assertEquals(none, t.poll(5000))
        assertFalse(t.isPressed)
    }

    // endregion
}
