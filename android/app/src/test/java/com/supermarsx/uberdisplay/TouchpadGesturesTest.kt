package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.gestures.Gesture
import com.supermarsx.uberdisplay.input.gestures.GestureAction
import com.supermarsx.uberdisplay.input.gestures.GestureDispatcher
import com.supermarsx.uberdisplay.input.gestures.GestureSettings
import com.supermarsx.uberdisplay.input.gestures.TouchMode
import com.supermarsx.uberdisplay.input.touchpad.PadLayout
import com.supermarsx.uberdisplay.input.touchpad.TouchpadEngine
import com.supermarsx.uberdisplay.input.touchpad.TouchpadGestures
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The Touchpad's fingers through the shared gesture recogniser, with the Touch gestures settings. */
class TouchpadGesturesTest {
    private class Out : TouchpadGestures.Output {
        val buttons = ArrayList<Int>()
        val keys = ArrayList<String>()
        val locals = ArrayList<GestureAction>()
        val drags = ArrayList<GestureDispatcher.Drag>()
        var moveX = 0f
        var moveY = 0f
        var wheelV = 0f
        var clicks = 0

        override fun move(dx: Float, dy: Float) {
            moveX += dx
            moveY += dy
        }

        override fun scroll(v: Float, h: Float, precise: Boolean) {
            wheelV += v
        }

        override fun buttons(mask: Int) {
            buttons.add(mask)
        }

        override fun zoom(active: Boolean) = Unit

        override fun keys(text: String) {
            keys.add(text)
        }

        override fun macro(label: String) = Unit

        override fun local(action: GestureAction) {
            locals.add(action)
        }

        override fun click() {
            clicks++
        }

        override fun drag(state: GestureDispatcher.Drag) {
            drags.add(state)
        }
    }

    private class MapReader(private val values: Map<String, Any>) : GestureSettings.Reader {
        override fun string(key: String): String? = values[key] as? String
        override fun int(key: String, default: Int): Int = values[key] as? Int ?: default
        override fun bool(key: String, default: Boolean): Boolean = values[key] as? Boolean ?: default
    }

    private fun pad(vararg values: Pair<String, Any>): Pair<TouchpadGestures, Out> {
        val out = Out()
        val gestures = TouchpadGestures(out)
        // The pad sits 100 dp in from the left of the view, 400 by 300 dp.
        gestures.pad = PadLayout.Rect(100f, 0f, 500f, 300f)
        gestures.apply(GestureSettings.loadPointer(MapReader(values.toMap()), mouse = true), false, 80f, 1f)
        return gestures to out
    }

    private fun p(id: Int, x: Float, y: Float) = TouchpadEngine.Point(id, x, y, 10f)

    @Test
    fun thePadIsAlwaysInPointerModeWhateverTheSecondScreenUses() {
        val settings = GestureSettings.loadPointer(MapReader(mapOf("gesture_mode" to "direct")), mouse = true)
        assertEquals(TouchMode.POINTER, settings.effective)
        assertTrue(settings.config.pointer)
    }

    @Test
    fun whatDirectTouchLeavesToThePcIsStillInUseForTheTouchpad() {
        val direct = MapReader(mapOf("gesture_mode" to "direct"))
        val secondScreen = GestureSettings.load(direct, hostTouchInjection = null, mouse = true).config.claimed
        val used = GestureSettings.inUse(direct, mouse = true)
        for (gesture in listOf(Gesture.TAP, Gesture.TAP_DRAG, Gesture.PINCH, Gesture.LONG_PRESS, Gesture.TWO_DRAG)) {
            assertFalse("$gesture is left to the PC on the Second screen", gesture in secondScreen)
            assertTrue("$gesture is used on the Touchpad", gesture in used)
        }
        // A gesture with no action is in use nowhere.
        assertFalse(Gesture.ROTATE in used)
    }

    @Test
    fun aTapClicksAndOneFingerMovesThePointer() {
        val (g, out) = pad()
        g.down(0, 1, 200f, 100f, 10f)
        g.up(50, 1)
        // A left-click tap with the default double and triple tap clicks at once.
        assertEquals(listOf(1), out.buttons)
        g.tick(1000)
        assertEquals(listOf(1, 0), out.buttons)
        g.down(2000, 1, 200f, 100f, 10f)
        g.move(2020, listOf(p(1, 220f, 100f)))
        g.move(2040, listOf(p(1, 240f, 100f)))
        assertTrue(out.moveX > 0f)
    }

    @Test
    fun aTwoFingerTapIsARightClickAndTwoFingersScroll() {
        val (g, out) = pad()
        g.down(0, 1, 200f, 100f, 10f)
        g.down(10, 2, 300f, 100f, 10f)
        g.up(60, 1)
        g.up(70, 2)
        g.tick(1000)
        assertEquals(listOf(2, 0), out.buttons)

        g.down(2000, 1, 200f, 100f, 10f)
        g.down(2010, 2, 300f, 100f, 10f)
        g.move(2030, listOf(p(1, 200f, 140f), p(2, 300f, 140f)))
        g.move(2050, listOf(p(1, 200f, 180f), p(2, 300f, 180f)))
        assertTrue(out.wheelV != 0f)
    }

    @Test
    fun aSwipeRunsTheSharedSettingAndALocalActionGoesToTheScreen() {
        val (g, out) = pad("gesture_swipe3_up" to "keys:Ctrl+Alt+T", "gesture_four_tap" to "keyboard")
        g.down(0, 1, 200f, 200f, 10f)
        g.down(5, 2, 300f, 200f, 10f)
        g.down(10, 3, 400f, 200f, 10f)
        g.move(30, listOf(p(1, 200f, 120f), p(2, 300f, 120f), p(3, 400f, 120f)))
        assertEquals(listOf("Ctrl+Alt+T"), out.keys)
        for (id in 1..3) g.up(40L + id, id)

        for (id in 1..4) g.down(1000L + id, id, 100f + id * 80f, 200f, 10f)
        for (id in 1..4) g.up(1060L + id, id)
        assertEquals(listOf<GestureAction>(GestureAction.Keyboard), out.locals)
    }

    @Test
    fun aHeldButtonAtTheEdgeOfThePadKeepsMovingAndDragLockShows() {
        val (g, out) = pad("gesture_drag_lock" to true)
        // Long press, then move: a left-button drag.
        g.down(0, 1, 300f, 150f, 10f)
        g.tick(500)
        g.move(600, listOf(p(1, 340f, 150f)))
        assertEquals(listOf(1), out.buttons)
        // At the right edge of the pad (x = 500 on the view), not of the view.
        g.move(620, listOf(p(1, 495f, 150f)))
        assertTrue(g.busy)
        val before = out.moveX
        g.tick(700)
        assertTrue(out.moveX > before)
        g.up(720, 1)
        assertFalse(g.busy)
        assertTrue(g.dragLatched)
        assertEquals(listOf(GestureDispatcher.Drag.HELD, GestureDispatcher.Drag.LOCKED), out.drags)
        // Five seconds without movement let it go.
        g.tick(720 + 5000)
        assertFalse(g.dragLatched)
        assertEquals(listOf(1, 0), out.buttons)
    }
}
