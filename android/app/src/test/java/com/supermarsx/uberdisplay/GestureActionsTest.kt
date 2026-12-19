package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.gestures.Gesture
import com.supermarsx.uberdisplay.input.gestures.GestureAction
import com.supermarsx.uberdisplay.input.gestures.GestureBindings
import com.supermarsx.uberdisplay.input.gestures.GestureDispatcher
import com.supermarsx.uberdisplay.input.gestures.GestureKind
import com.supermarsx.uberdisplay.input.gestures.GestureSettings
import com.supermarsx.uberdisplay.input.gestures.TouchMode
import com.supermarsx.uberdisplay.input.touchpad.PointerAccel
import com.supermarsx.uberdisplay.settings.SettingsDefaults
import com.supermarsx.uberdisplay.sync.SyncedSettings
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * What gestures do: setting values to actions, which gestures the device acts on in each
 * touch input mode, the earlier key-combination settings, and the mouse, key and local
 * effects of every action.
 */
class GestureActionsTest {
    private class Effects : GestureDispatcher.Effects {
        val buttons = ArrayList<Int>()
        var moveX = 0f
        var moveY = 0f
        var wheelV = 0f
        var wheelH = 0f
        val notches = ArrayList<Float>()
        val zooms = ArrayList<Boolean>()
        val keys = ArrayList<String>()
        val macros = ArrayList<String>()
        val locals = ArrayList<GestureAction>()
        val fired = ArrayList<Gesture>()
        val unavailable = ArrayList<GestureAction>()

        override fun buttons(mask: Int) {
            buttons.add(mask)
        }

        override fun move(dx: Float, dy: Float) {
            moveX += dx
            moveY += dy
        }

        override fun scroll(v: Float, h: Float, precise: Boolean) {
            if (precise) {
                wheelV += v
                wheelH += h
            } else {
                notches.add(v)
            }
        }

        override fun zoom(active: Boolean) {
            zooms.add(active)
        }

        override fun keys(text: String) {
            keys.add(text)
        }

        override fun macro(label: String) {
            macros.add(label)
        }

        override fun local(action: GestureAction) {
            locals.add(action)
        }

        override fun fired(gesture: Gesture, action: GestureAction) {
            fired.add(gesture)
        }

        override fun unavailable(gesture: Gesture, action: GestureAction) {
            unavailable.add(action)
        }

        val drags = ArrayList<GestureDispatcher.Drag>()

        override fun drag(state: GestureDispatcher.Drag) {
            drags.add(state)
        }
    }

    private fun dispatcher(
        vararg actions: Pair<Gesture, GestureAction>,
        mouse: Boolean = true,
        dragLock: Boolean = false,
        natural: Boolean = true,
        scrollSpeed: Float = 1f,
        inertiaMs: Float = 0f
    ): Pair<GestureDispatcher, Effects> {
        val effects = Effects()
        val dispatcher = GestureDispatcher(effects)
        dispatcher.bindings = GestureBindings(
            actions = actions.toMap(), dragLock = dragLock, naturalScroll = natural, scrollSpeed = scrollSpeed,
            inertiaMs = inertiaMs, speed = 1f, accel = PointerAccel.OFF, mouse = mouse
        )
        return dispatcher to effects
    }

    private class MapReader(private val values: Map<String, Any>) : GestureSettings.Reader {
        override fun string(key: String): String? = values[key] as? String
        override fun int(key: String, default: Int): Int = values[key] as? Int ?: default
        override fun bool(key: String, default: Boolean): Boolean = values[key] as? Boolean ?: default
    }

    private fun load(vararg values: Pair<String, Any>, touch: Boolean? = null, mouse: Boolean = true): GestureSettings =
        GestureSettings.load(MapReader(values.toMap()), touch, mouse)

    // region values

    @Test
    fun everyValueNamesItsAction() {
        assertEquals(GestureAction.LeftClick, GestureAction.parse("left_click"))
        assertEquals(GestureAction.Scroll, GestureAction.parse("scroll"))
        assertEquals(GestureAction.TogglePen, GestureAction.parse("toggle_pen"))
        assertEquals(GestureAction.Keys("Ctrl+Shift+Z"), GestureAction.parse("keys:Ctrl+Shift+Z"))
        assertEquals(GestureAction.Keys("Ctrl+Z"), GestureAction.parse("keys:  Ctrl+Z "))
        assertEquals(GestureAction.MacroButton("Save: all"), GestureAction.parse("macro:Save: all"))
    }

    @Test
    fun unfinishedAndUnknownValuesAreNoAction() {
        for (value in listOf(null, "", "none", "keys", "keys:", "keys:   ", "macro", "macro:", "fly", "LEFT_CLICK")) {
            assertEquals(value, GestureAction.None, GestureAction.parse(value))
        }
    }

    @Test
    fun actionsStoreAsTheValuesThatNameThem() {
        val actions = listOf(
            GestureAction.None, GestureAction.LeftClick, GestureAction.RightClick, GestureAction.MiddleClick,
            GestureAction.DoubleClick, GestureAction.Drag, GestureAction.Scroll, GestureAction.Zoom,
            GestureAction.Back, GestureAction.Forward, GestureAction.TaskView, GestureAction.ShowDesktop,
            GestureAction.SwitchApp, GestureAction.DesktopNext, GestureAction.DesktopPrev, GestureAction.Keyboard,
            GestureAction.Menu, GestureAction.ToggleTouch, GestureAction.TogglePen,
            GestureAction.Keys("Alt+F4"), GestureAction.MacroButton("Undo")
        )
        for (action in actions) assertEquals(action, GestureAction.parse(GestureAction.store(action)))
        assertEquals("keys:Alt+F4", GestureAction.store(GestureAction.Keys("Alt+F4")))
        assertEquals("macro:Undo", GestureAction.store(GestureAction.MacroButton("Undo")))
    }

    @Test
    fun everyGestureHasAUsableDefaultAndItsOwnSetting() {
        assertEquals(Gesture.values().size, Gesture.values().map { it.key }.toSet().size)
        for (gesture in Gesture.values()) {
            assertTrue(gesture.key, gesture.key.startsWith("gesture_"))
            val action = GestureAction.parse(gesture.default)
            assertEquals(gesture.name, gesture.default, GestureAction.store(action))
            assertEquals(gesture, Gesture.ofKey(gesture.key))
            // Gestures that last have an action that lasts, or none.
            if (gesture.kind != GestureKind.DISCRETE) {
                val lasting = setOf(
                    GestureAction.Drag, GestureAction.DragRight, GestureAction.Scroll, GestureAction.Zoom, GestureAction.None
                )
                assertTrue(gesture.name, action in lasting)
            }
        }
        assertNull(Gesture.ofKey("gesture_tap_ms"))
    }

    @Test
    fun theDefaultsAreTheOnesAsked() {
        val settings = load()
        val actions = settings.bindings.actions
        assertEquals(GestureAction.LeftClick, actions[Gesture.TAP])
        assertEquals(GestureAction.DoubleClick, actions[Gesture.DOUBLE_TAP])
        assertEquals(GestureAction.RightClick, actions[Gesture.LONG_PRESS])
        assertEquals(GestureAction.Drag, actions[Gesture.LONG_PRESS_DRAG])
        assertEquals(GestureAction.RightClick, actions[Gesture.TWO_TAP])
        assertEquals(GestureAction.Scroll, actions[Gesture.TWO_DRAG])
        assertEquals(GestureAction.Zoom, actions[Gesture.PINCH])
        assertEquals(GestureAction.None, actions[Gesture.ROTATE])
        assertEquals(GestureAction.MiddleClick, actions[Gesture.THREE_TAP])
        assertEquals(GestureAction.TaskView, actions[Gesture.SWIPE3_UP])
        assertEquals(GestureAction.DesktopNext, actions[Gesture.SWIPE4_LEFT])
        assertEquals(GestureAction.None, actions[Gesture.EDGE_LEFT])
        assertEquals(TouchMode.DIRECT, settings.mode)
        assertFalse(settings.directOverride)
        assertEquals(300L, settings.config.tapMs)
        assertEquals(24f, settings.config.tapSlopDp, 0f)
        assertEquals(300L, settings.config.doubleTapMs)
        assertEquals(500L, settings.config.longPressMs)
        assertEquals(8f, settings.config.scrollSlopDp, 0f)
        assertEquals(16f, settings.config.pinchSlopDp, 0f)
        assertEquals(15f, settings.config.rotateSlopDeg, 0f)
        assertEquals(48f, settings.config.swipeDp, 0f)
        assertEquals(24f, settings.config.edgeDp, 0f)
        assertFalse(settings.config.palm)
        assertEquals(100f, settings.config.palmMajorDp, 0f)
        assertTrue(settings.bindings.naturalScroll)
        assertEquals(1f, settings.bindings.scrollSpeed, 0f)
        assertEquals(325f, settings.bindings.inertiaMs, 0f)
        assertTrue(settings.haptics)
    }

    @Test
    fun storedValuesAreRead() {
        val settings = load(
            "gesture_mode" to "pointer", "gesture_tap" to "keys:Enter", "gesture_long_press_ms" to 800,
            "gesture_scroll_natural" to false, "gesture_scroll_speed" to 250, "gesture_scroll_inertia" to "off",
            "gesture_palm" to true, "gesture_palm_dp" to 60, "gesture_drag_lock" to true,
            "touchpad_speed" to 200, "touchpad_accel" to "off", "gesture_haptics" to false
        )
        assertEquals(TouchMode.POINTER, settings.effective)
        assertTrue(settings.config.pointer)
        assertEquals(GestureAction.Keys("Enter"), settings.bindings.actions[Gesture.TAP])
        assertEquals(800L, settings.config.longPressMs)
        assertFalse(settings.bindings.naturalScroll)
        assertEquals(2.5f, settings.bindings.scrollSpeed, 0f)
        assertEquals(0f, settings.bindings.inertiaMs, 0f)
        assertTrue(settings.config.palm)
        assertEquals(60f, settings.config.palmMajorDp, 0f)
        assertTrue(settings.bindings.dragLock)
        assertEquals(2f, settings.bindings.speed, 0f)
        assertEquals(PointerAccel.OFF, settings.bindings.accel)
        assertFalse(settings.haptics)
    }

    // endregion

    // region modes and claims

    @Test
    fun automaticIsDirectTouchUntilThePcSaysTouchIsOff() {
        assertEquals(TouchMode.DIRECT, TouchMode.effective(TouchMode.AUTO, null))
        assertEquals(TouchMode.DIRECT, TouchMode.effective(TouchMode.AUTO, true))
        assertEquals(TouchMode.POINTER, TouchMode.effective(TouchMode.AUTO, false))
        assertEquals(TouchMode.POINTER, TouchMode.effective(TouchMode.POINTER, true))
        assertEquals(TouchMode.DIRECT, TouchMode.effective(TouchMode.DIRECT, false))
        assertEquals(TouchMode.DIRECT, TouchMode.of(null))
        assertEquals(TouchMode.DIRECT, TouchMode.of("sideways"))
        assertEquals(TouchMode.AUTO, TouchMode.of("auto"))
        assertEquals(TouchMode.DIRECT, load("gesture_mode" to "auto").effective)
        assertEquals(TouchMode.POINTER, load("gesture_mode" to "auto", touch = false).effective)
    }

    @Test
    fun pointerModeActsOnEveryGestureThatHasAnAction() {
        val settings = load("gesture_mode" to "pointer")
        val claimed = settings.config.claimed
        // The defaults: rotate, the three-finger double tap, hold and drag and the edges have no action.
        val none = setOf(Gesture.ROTATE, Gesture.THREE_DOUBLE_TAP, Gesture.THREE_HOLD, Gesture.THREE_DRAG) + Gesture.EDGES
        assertEquals(Gesture.values().toSet() - none, claimed)
        // A double-click double-tap and a triple-click triple-tap on a left-click tap are each
        // one more click: the taps are reported as they happen and none waits for the next.
        assertTrue(settings.config.eager)
        assertTrue(settings.bindings.chained)
        assertFalse(load("gesture_mode" to "pointer", "gesture_double_tap" to "keys:Enter").config.eager)
        assertFalse(load("gesture_mode" to "pointer", "gesture_triple_tap" to "middle_click").config.eager)
    }

    @Test
    fun aThreeFingerDragTakesThePlaceOfTheThreeFingerSwipes() {
        val claimed = load("gesture_mode" to "pointer", "gesture_three_drag" to "drag").config.claimed
        assertTrue(Gesture.THREE_DRAG in claimed)
        for (swipe in Gesture.SWIPES3) assertFalse(swipe.name, swipe in claimed)
        for (swipe in Gesture.SWIPES4) assertTrue(swipe.name, swipe in claimed)
    }

    @Test
    fun theNewDefaultsAreTheOnesAsked() {
        val actions = load().bindings.actions
        assertEquals(GestureAction.TripleClick, actions[Gesture.TRIPLE_TAP])
        assertEquals(GestureAction.Drag, actions[Gesture.TAP_DRAG])
        assertEquals(GestureAction.DragRight, actions[Gesture.TWO_TAP_DRAG])
        assertEquals(GestureAction.None, actions[Gesture.THREE_DOUBLE_TAP])
        assertEquals(GestureAction.None, actions[Gesture.THREE_DRAG])
        assertEquals(GestureAction.ShowDesktop, actions[Gesture.SWIPE3_DOWN])
        assertEquals(GestureAction.SwitchApp, actions[Gesture.SWIPE3_LEFT])
        assertEquals(GestureAction.SwitchAppPrev, actions[Gesture.SWIPE3_RIGHT])
        assertEquals(GestureAction.Notifications, actions[Gesture.FOUR_TAP])
        assertEquals(GestureAction.DesktopPrev, actions[Gesture.SWIPE4_RIGHT])
        val settings = load()
        assertEquals(180L, settings.config.tapDragMs)
        assertFalse(settings.bindings.dragLock)
        assertEquals(5000L, settings.bindings.dragLockMs)
        assertTrue(settings.bindings.edgePush)
        assertEquals(0L, load("gesture_drag_lock_seconds" to 0).bindings.dragLockMs)
    }

    @Test
    fun aDoubleTapWithItsOwnActionIsWaitedFor() {
        assertTrue(Gesture.DOUBLE_TAP in load("gesture_mode" to "pointer", "gesture_double_tap" to "keys:Enter").config.claimed)
        assertTrue(Gesture.DOUBLE_TAP in load("gesture_mode" to "pointer", "gesture_tap" to "right_click").config.claimed)
        assertFalse(Gesture.DOUBLE_TAP in load("gesture_mode" to "pointer", "gesture_double_tap" to "none").config.claimed)
    }

    @Test
    fun directTouchLeavesToWindowsWhatWindowsDoesItself() {
        val settings = load()
        val claimed = settings.config.claimed
        assertFalse(settings.config.pointer)
        for (gesture in Gesture.ALWAYS_TOUCH + Gesture.WINDOWS_NATIVE) assertFalse(gesture.name, gesture in claimed)
        // Windows has no two-finger tap-and-drag or four-finger tap of its own: they are the
        // device's, the drag only right after a two-finger tap the device already took.
        assertEquals(
            setOf(Gesture.TWO_TAP, Gesture.TWO_TAP_DRAG, Gesture.THREE_TAP, Gesture.FOUR_TAP) +
                Gesture.SWIPES3 + Gesture.SWIPES4,
            claimed
        )
        assertEquals(
            setOf(Gesture.LONG_PRESS, Gesture.LONG_PRESS_DRAG, Gesture.TWO_DRAG, Gesture.PINCH, Gesture.ROTATE),
            Gesture.WINDOWS_NATIVE
        )
    }

    @Test
    fun theOverrideHandsTheWindowsGesturesToTheDeviceButNeverTaps() {
        val claimed = load("gesture_direct_override" to true, "gesture_rotate" to "zoom").config.claimed
        for (gesture in Gesture.WINDOWS_NATIVE) assertTrue(gesture.name, gesture in claimed)
        assertFalse(Gesture.TAP in claimed)
        assertFalse(Gesture.DOUBLE_TAP in claimed)
        // Overridden, but with no action: still Windows.
        assertFalse(Gesture.ROTATE in load("gesture_direct_override" to true).config.claimed)
    }

    @Test
    fun directTouchWithNothingToRecogniseIsPlainForwarding() {
        val quiet = Gesture.values().filter { it !in Gesture.WINDOWS_NATIVE && it !in Gesture.ALWAYS_TOUCH }
            .map { it.key to "none" as Any }.toTypedArray()
        assertFalse(load(*quiet).recognises)
        assertTrue(load().recognises)
        assertTrue(load(*quiet, "gesture_palm" to true).recognises)
        assertTrue(load(*quiet, "gesture_mode" to "pointer").recognises)
    }

    @Test
    fun onlyTheGestureThatTurnsTouchOnWorksWhileTouchIsOff() {
        val settings = load("gesture_three_hold" to "toggle_touch", "gesture_tap" to "toggle_touch")
        // In Direct touch a tap is touch, so it cannot be the way back.
        assertEquals(
            setOf(Gesture.THREE_HOLD),
            GestureSettings.wakeGestures(settings.effective, settings.directOverride, settings.bindings.actions)
        )
        val pointer = load("gesture_mode" to "pointer", "gesture_tap" to "toggle_touch")
        assertEquals(
            setOf(Gesture.TAP),
            GestureSettings.wakeGestures(pointer.effective, pointer.directOverride, pointer.bindings.actions)
        )
        val plain = load()
        assertTrue(GestureSettings.wakeGestures(plain.effective, false, plain.bindings.actions).isEmpty())
    }

    // endregion

    // region the two earlier key-combination settings

    @Test
    fun anEarlierKeyCombinationKeepsPlayingUntilAnActionIsChosen() {
        val old = mapOf("gesture_two_finger_tap" to "Ctrl+Z", "gesture_three_finger_tap" to " Ctrl+Y ")
        assertEquals("keys:Ctrl+Z", GestureSettings.actionValue(Gesture.TWO_TAP) { old[it] })
        assertEquals("keys:Ctrl+Y", GestureSettings.actionValue(Gesture.THREE_TAP) { old[it] })
        assertEquals("left_click", GestureSettings.actionValue(Gesture.TAP) { old[it] })
        val settings = load("gesture_two_finger_tap" to "Ctrl+Z")
        assertEquals(GestureAction.Keys("Ctrl+Z"), settings.bindings.actions[Gesture.TWO_TAP])
        assertEquals(GestureAction.MiddleClick, settings.bindings.actions[Gesture.THREE_TAP])

        // A chosen action wins, also "none".
        val chosen = old + ("gesture_two_tap" to "none")
        assertEquals("none", GestureSettings.actionValue(Gesture.TWO_TAP) { chosen[it] })
        // A blank combination was never an assignment.
        assertEquals("right_click", GestureSettings.actionValue(Gesture.TWO_TAP) { mapOf("gesture_two_finger_tap" to "  ")[it] })
    }

    @Test
    fun theMigrationWritesOnlyWhatIsMissing() {
        val old = mapOf("gesture_two_finger_tap" to "Ctrl+Z", "gesture_three_finger_tap" to "")
        assertEquals(mapOf("gesture_two_tap" to "keys:Ctrl+Z"), GestureSettings.migration { old[it] })
        val done = old + ("gesture_two_tap" to "right_click")
        assertTrue(GestureSettings.migration { done[it] }.isEmpty())
        assertTrue(GestureSettings.migration { null }.isEmpty())
    }

    // endregion

    // region what actions do

    @Test
    fun aClickIsAPressAndAReleaseAMomentApart() {
        for ((action, bit) in listOf(
            GestureAction.LeftClick to 1, GestureAction.RightClick to 2, GestureAction.MiddleClick to 4,
            GestureAction.Back to 8, GestureAction.Forward to 16
        )) {
            val (d, fx) = dispatcher(Gesture.TAP to action)
            d.gesture(1000, Gesture.TAP)
            assertEquals(listOf(bit), fx.buttons)
            assertEquals(1000L + GestureDispatcher.CLICK_MS, d.deadline)
            d.tick(1000 + GestureDispatcher.CLICK_MS - 1)
            assertEquals(listOf(bit), fx.buttons)
            d.tick(1000 + GestureDispatcher.CLICK_MS)
            assertEquals(listOf(bit, 0), fx.buttons)
            assertNull(d.deadline)
            assertEquals(listOf(Gesture.TAP), fx.fired)
        }
    }

    @Test
    fun aDoubleClickIsTwoClicks() {
        val (d, fx) = dispatcher(Gesture.DOUBLE_TAP to GestureAction.DoubleClick)
        d.gesture(0, Gesture.DOUBLE_TAP)
        d.tick(5000)
        assertEquals(listOf(1, 0, 1, 0), fx.buttons)
        assertNull(d.deadline)
    }

    @Test
    fun aNewClickFinishesTheOneInProgress() {
        val (d, fx) = dispatcher(Gesture.TAP to GestureAction.LeftClick, Gesture.TWO_TAP to GestureAction.RightClick)
        d.gesture(0, Gesture.TAP)
        d.gesture(5, Gesture.TWO_TAP)
        d.tick(1000)
        assertEquals(listOf(1, 0, 2, 0), fx.buttons)
    }

    @Test
    fun mouseActionsSayThatThePcTakesNoMouseInput() {
        val (d, fx) = dispatcher(
            Gesture.TAP to GestureAction.LeftClick, Gesture.TWO_DRAG to GestureAction.Scroll,
            Gesture.PINCH to GestureAction.Zoom, Gesture.LONG_PRESS_DRAG to GestureAction.Drag,
            mouse = false
        )
        d.gesture(0, Gesture.TAP)
        d.begin(10, Gesture.TWO_DRAG)
        d.change(20, Gesture.TWO_DRAG, 0f, 40f, 0f, 10f)
        d.end(30, Gesture.TWO_DRAG)
        d.begin(40, Gesture.PINCH)
        d.change(50, Gesture.PINCH, 0f, 0f, 80f, 10f)
        d.end(60, Gesture.PINCH)
        d.begin(70, Gesture.LONG_PRESS_DRAG)
        d.change(80, Gesture.LONG_PRESS_DRAG, 10f, 10f, 0f, 10f)
        d.end(90, Gesture.LONG_PRESS_DRAG)
        d.pointer(100, 10f, 10f, 10f)
        d.tick(1000)
        assertTrue(fx.buttons.isEmpty())
        assertTrue(fx.zooms.isEmpty())
        assertTrue(fx.notches.isEmpty())
        assertEquals(0f, fx.wheelV, 0f)
        assertEquals(0f, fx.moveX, 0f)
        assertTrue(fx.fired.isEmpty())
        assertEquals(
            listOf(GestureAction.LeftClick, GestureAction.Scroll, GestureAction.Zoom, GestureAction.Drag),
            fx.unavailable
        )
        assertFalse(d.busy)
    }

    @Test
    fun backAndForwardFallBackToKeysWithoutMouseInput() {
        val (d, fx) = dispatcher(Gesture.SWIPE3_LEFT to GestureAction.Back, Gesture.SWIPE3_RIGHT to GestureAction.Forward, mouse = false)
        d.gesture(0, Gesture.SWIPE3_LEFT)
        d.gesture(10, Gesture.SWIPE3_RIGHT)
        assertEquals(listOf("Alt+Left", "Alt+Right"), fx.keys)
        assertTrue(fx.buttons.isEmpty())
        assertTrue(fx.unavailable.isEmpty())
    }

    @Test
    fun keyActionsPlayTheirCombination() {
        val (d, fx) = dispatcher(
            Gesture.SWIPE3_UP to GestureAction.TaskView, Gesture.SWIPE3_DOWN to GestureAction.ShowDesktop,
            Gesture.SWIPE3_LEFT to GestureAction.SwitchApp, Gesture.SWIPE4_LEFT to GestureAction.DesktopNext,
            Gesture.SWIPE4_RIGHT to GestureAction.DesktopPrev, Gesture.TWO_TAP to GestureAction.Keys("Ctrl+Z"),
            mouse = false
        )
        for (gesture in listOf(
            Gesture.SWIPE3_UP, Gesture.SWIPE3_DOWN, Gesture.SWIPE3_LEFT, Gesture.SWIPE4_LEFT, Gesture.SWIPE4_RIGHT,
            Gesture.TWO_TAP
        )) d.gesture(0, gesture)
        assertEquals(listOf("Win+Tab", "Win+D", "Alt+Tab", "Ctrl+Win+Right", "Ctrl+Win+Left", "Ctrl+Z"), fx.keys)
        assertEquals(6, fx.fired.size)
    }

    @Test
    fun macrosAndLocalActionsGoWhereTheyBelong() {
        val (d, fx) = dispatcher(
            Gesture.THREE_TAP to GestureAction.MacroButton("Save"), Gesture.THREE_HOLD to GestureAction.Menu,
            Gesture.EDGE_BOTTOM to GestureAction.Keyboard, Gesture.EDGE_LEFT to GestureAction.ToggleTouch,
            Gesture.EDGE_RIGHT to GestureAction.TogglePen
        )
        d.gesture(0, Gesture.THREE_TAP)
        d.gesture(0, Gesture.THREE_HOLD)
        d.gesture(0, Gesture.EDGE_BOTTOM)
        d.gesture(0, Gesture.EDGE_LEFT)
        d.gesture(0, Gesture.EDGE_RIGHT)
        assertEquals(listOf("Save"), fx.macros)
        assertEquals(
            listOf(GestureAction.Menu, GestureAction.Keyboard, GestureAction.ToggleTouch, GestureAction.TogglePen),
            fx.locals
        )
        assertTrue(fx.buttons.isEmpty())
        assertTrue(fx.keys.isEmpty())
    }

    @Test
    fun aGestureWithoutAnActionDoesNothing() {
        val (d, fx) = dispatcher(Gesture.TAP to GestureAction.None)
        d.gesture(0, Gesture.TAP)
        d.gesture(0, Gesture.TWO_TAP)
        d.begin(0, Gesture.TWO_DRAG)
        d.change(10, Gesture.TWO_DRAG, 5f, 5f, 0f, 10f)
        d.end(20, Gesture.TWO_DRAG)
        assertTrue(fx.buttons.isEmpty())
        assertTrue(fx.fired.isEmpty())
        assertEquals(0f, fx.wheelV, 0f)
        assertNull(d.deadline)
    }

    @Test
    fun aLongPressDragHoldsTheLeftButtonWhileItMovesThePointer() {
        val (d, fx) = dispatcher(Gesture.LONG_PRESS_DRAG to GestureAction.Drag)
        d.begin(0, Gesture.LONG_PRESS_DRAG)
        assertEquals(listOf(1), fx.buttons)
        d.change(10, Gesture.LONG_PRESS_DRAG, 10f, -4f, 0f, 10f)
        // 1.5 counts per dp at speed 100 % with acceleration off.
        assertEquals(15f, fx.moveX, 0.001f)
        assertEquals(-6f, fx.moveY, 0.001f)
        d.end(20, Gesture.LONG_PRESS_DRAG)
        assertEquals(listOf(1, 0), fx.buttons)
        assertFalse(d.dragLatched)
    }

    @Test
    fun dragLockKeepsTheButtonUntilTheNextTap() {
        val (d, fx) = dispatcher(
            Gesture.LONG_PRESS_DRAG to GestureAction.Drag, Gesture.TAP to GestureAction.LeftClick, dragLock = true
        )
        d.begin(0, Gesture.LONG_PRESS_DRAG)
        d.end(20, Gesture.LONG_PRESS_DRAG)
        assertEquals(listOf(1), fx.buttons)
        assertTrue(d.dragLatched)
        // The pointer still moves with the button held.
        d.pointer(30, 10f, 0f, 10f)
        assertEquals(15f, fx.moveX, 0.001f)
        // The tap lets go and is not a click of its own.
        d.gesture(100, Gesture.TAP)
        d.tick(1000)
        assertEquals(listOf(1, 0), fx.buttons)
        assertFalse(d.dragLatched)
        // The tap after that clicks again.
        d.gesture(2000, Gesture.TAP)
        d.tick(3000)
        assertEquals(listOf(1, 0, 1, 0), fx.buttons)
    }

    @Test
    fun aLockedDragLetsGoWhenItsTimeIsUp() {
        val effects = Effects()
        val d = GestureDispatcher(effects)
        d.bindings = GestureBindings(
            actions = mapOf(Gesture.TAP_DRAG to GestureAction.Drag), dragLock = true, dragLockMs = 5000,
            accel = PointerAccel.OFF, mouse = true
        )
        d.begin(0, Gesture.TAP_DRAG)
        d.change(100, Gesture.TAP_DRAG, 10f, 0f, 0f, 10f)
        d.end(200, Gesture.TAP_DRAG)
        assertTrue(d.dragLatched)
        assertEquals(5200L, d.deadline)
        // Moving the pointer with the button locked starts the time again.
        d.pointer(1000, 5f, 0f, 10f)
        assertEquals(6000L, d.deadline)
        d.tick(5999)
        assertTrue(d.dragLatched)
        assertEquals(listOf(1), effects.buttons)
        d.tick(6000)
        assertFalse(d.dragLatched)
        assertEquals(listOf(1, 0), effects.buttons)
        assertNull(d.deadline)
        // The overlay is told: held, locked, let go.
        assertEquals(
            listOf(GestureDispatcher.Drag.HELD, GestureDispatcher.Drag.LOCKED, GestureDispatcher.Drag.NONE), effects.drags
        )
    }

    @Test
    fun aLockedDragWithoutATimeoutWaitsForTheTap() {
        val effects = Effects()
        val d = GestureDispatcher(effects)
        d.bindings = GestureBindings(
            actions = mapOf(Gesture.LONG_PRESS_DRAG to GestureAction.Drag, Gesture.TAP to GestureAction.LeftClick),
            dragLock = true, dragLockMs = 0, mouse = true
        )
        d.begin(0, Gesture.LONG_PRESS_DRAG)
        d.end(100, Gesture.LONG_PRESS_DRAG)
        assertNull(d.deadline)
        d.tick(1_000_000)
        assertTrue(d.dragLatched)
        d.gesture(1_000_100, Gesture.TAP)
        assertFalse(d.dragLatched)
        assertEquals(listOf(1, 0), effects.buttons)
    }

    @Test
    fun aTapAndAHalfKeepsTheTapsButtonDownForTheDrag() {
        val effects = Effects()
        val d = GestureDispatcher(effects)
        d.bindings = GestureBindings(
            actions = mapOf(Gesture.TAP to GestureAction.LeftClick, Gesture.TAP_DRAG to GestureAction.Drag),
            chained = true, tapHoldMs = 180, accel = PointerAccel.OFF, mouse = true
        )
        d.gesture(0, Gesture.TAP)
        assertEquals(listOf(1), effects.buttons)
        // The button of the tap stays down for the drag window, not just a click.
        assertEquals(180L, d.deadline)
        d.follow(100, true)
        assertNull(d.deadline)
        d.begin(400, Gesture.TAP_DRAG)
        d.change(420, Gesture.TAP_DRAG, 10f, 0f, 0f, 10f)
        d.end(500, Gesture.TAP_DRAG)
        // One press for tap and drag: the PC sees no double-click.
        assertEquals(listOf(1, 0), effects.buttons)

        // A touch that turns out not to drag lets the button go at once.
        d.gesture(1000, Gesture.TAP)
        d.follow(1050, true)
        d.follow(1100, false)
        assertEquals(listOf(1, 0, 1, 0), effects.buttons)
    }

    @Test
    fun eagerDoubleAndTripleTapsAreOneMoreClickEach() {
        val effects = Effects()
        val d = GestureDispatcher(effects)
        d.bindings = GestureBindings(
            actions = mapOf(
                Gesture.TAP to GestureAction.LeftClick, Gesture.DOUBLE_TAP to GestureAction.DoubleClick,
                Gesture.TRIPLE_TAP to GestureAction.TripleClick
            ),
            chained = true, mouse = true
        )
        d.gesture(0, Gesture.TAP)
        d.tick(150)
        d.gesture(150, Gesture.DOUBLE_TAP)
        d.tick(300)
        d.gesture(300, Gesture.TRIPLE_TAP)
        d.tick(1000)
        assertEquals(listOf(1, 0, 1, 0, 1, 0), effects.buttons)

        // Reported after waiting, the same actions make the whole click count themselves.
        val (waiting, fx) = dispatcher(Gesture.TRIPLE_TAP to GestureAction.TripleClick)
        waiting.gesture(0, Gesture.TRIPLE_TAP)
        waiting.tick(5000)
        assertEquals(listOf(1, 0, 1, 0, 1, 0), fx.buttons)
    }

    @Test
    fun aTwoFingerTapDragHoldsTheRightButton() {
        val (d, fx) = dispatcher(Gesture.TWO_TAP_DRAG to GestureAction.DragRight)
        d.begin(0, Gesture.TWO_TAP_DRAG)
        assertEquals(listOf(2), fx.buttons)
        d.change(10, Gesture.TWO_TAP_DRAG, 10f, 0f, 0f, 10f)
        assertEquals(15f, fx.moveX, 0.001f)
        d.end(20, Gesture.TWO_TAP_DRAG)
        assertEquals(listOf(2, 0), fx.buttons)
    }

    @Test
    fun aHeldButtonAtTheEdgeKeepsThePointerMoving() {
        val (d, fx) = dispatcher(Gesture.LONG_PRESS_DRAG to GestureAction.Drag)
        d.begin(0, Gesture.LONG_PRESS_DRAG)
        d.edgeAt(0, 795f, 300f, 800f, 600f)
        assertTrue(d.busy)
        d.tick(100)
        // 320 dp per second for 100 ms, 1.5 counts per dp.
        assertEquals(48f, fx.moveX, 0.01f)
        assertEquals(0f, fx.moveY, 0f)
        d.edgeAt(100, 400f, 300f, 800f, 600f)
        assertFalse(d.busy)
        d.end(200, Gesture.LONG_PRESS_DRAG)

        // Switched off, or with no button held: nothing.
        val effects = Effects()
        val off = GestureDispatcher(effects)
        off.bindings = GestureBindings(actions = mapOf(Gesture.LONG_PRESS_DRAG to GestureAction.Drag), edgePush = false)
        off.begin(0, Gesture.LONG_PRESS_DRAG)
        off.edgeAt(0, 795f, 300f, 800f, 600f)
        assertFalse(off.busy)
        val (idle, _) = dispatcher()
        idle.edgeAt(0, 795f, 300f, 800f, 600f)
        assertFalse(idle.busy)
    }

    @Test
    fun theNewWindowsActionsPlayTheirKeys() {
        val (d, fx) = dispatcher(
            Gesture.SWIPE3_RIGHT to GestureAction.SwitchAppPrev, Gesture.FOUR_TAP to GestureAction.Notifications,
            Gesture.THREE_DOUBLE_TAP to GestureAction.ActionCenter
        )
        d.gesture(0, Gesture.SWIPE3_RIGHT)
        d.gesture(0, Gesture.FOUR_TAP)
        d.gesture(0, Gesture.THREE_DOUBLE_TAP)
        assertEquals(listOf("Alt+Shift+Tab", "Win+N", "Win+A"), fx.keys)
    }

    @Test
    fun dragOnAGestureThatHappensOnceLatchesAndUnlatches() {
        val (d, fx) = dispatcher(Gesture.THREE_TAP to GestureAction.Drag)
        d.gesture(0, Gesture.THREE_TAP)
        assertEquals(listOf(1), fx.buttons)
        assertTrue(d.dragLatched)
        d.gesture(500, Gesture.THREE_TAP)
        assertEquals(listOf(1, 0), fx.buttons)
        assertFalse(d.dragLatched)
    }

    @Test
    fun aTwoFingerDragScrollsNaturallyOrReversed() {
        val (natural, fx) = dispatcher(Gesture.TWO_DRAG to GestureAction.Scroll)
        natural.begin(0, Gesture.TWO_DRAG)
        // 40 dp is one notch at 100 %; fingers moving down scroll away from the user.
        natural.change(10, Gesture.TWO_DRAG, 20f, 40f, 0f, 10f)
        assertEquals(120f, fx.wheelV, 0.001f)
        assertEquals(-60f, fx.wheelH, 0.001f)
        assertTrue(fx.buttons.isEmpty())

        val (reversed, back) = dispatcher(Gesture.TWO_DRAG to GestureAction.Scroll, natural = false, scrollSpeed = 2f)
        reversed.begin(0, Gesture.TWO_DRAG)
        reversed.change(10, Gesture.TWO_DRAG, 20f, 40f, 0f, 10f)
        assertEquals(-240f, back.wheelV, 0.001f)
        assertEquals(120f, back.wheelH, 0.001f)
    }

    @Test
    fun aScrollGlidesOnWithInertiaAndStopsWithout() {
        val (d, fx) = dispatcher(Gesture.TWO_DRAG to GestureAction.Scroll, inertiaMs = 325f)
        d.begin(0, Gesture.TWO_DRAG)
        for (step in 1..5) d.change(step * 10L, Gesture.TWO_DRAG, 0f, 10f, 0f, 10f)
        d.end(55, Gesture.TWO_DRAG)
        assertTrue(d.busy)
        val before = fx.wheelV
        d.tick(100)
        assertTrue(fx.wheelV > before)
        d.tick(20_000)
        assertFalse(d.busy)
        // A new gesture stops the glide at once.
        d.begin(30_000, Gesture.TWO_DRAG)
        for (step in 1..5) d.change(30_000 + step * 10L, Gesture.TWO_DRAG, 0f, 10f, 0f, 10f)
        d.end(30_055, Gesture.TWO_DRAG)
        assertTrue(d.busy)
        d.pointer(30_060, 1f, 0f, 10f)
        assertFalse(d.busy)

        val (still, _) = dispatcher(Gesture.TWO_DRAG to GestureAction.Scroll, inertiaMs = 0f)
        still.begin(0, Gesture.TWO_DRAG)
        for (step in 1..5) still.change(step * 10L, Gesture.TWO_DRAG, 0f, 10f, 0f, 10f)
        still.end(55, Gesture.TWO_DRAG)
        assertFalse(still.busy)
    }

    @Test
    fun fingersThatRestedBeforeLiftingDoNotGlide() {
        val (d, _) = dispatcher(Gesture.TWO_DRAG to GestureAction.Scroll, inertiaMs = 325f)
        d.begin(0, Gesture.TWO_DRAG)
        for (step in 1..5) d.change(step * 10L, Gesture.TWO_DRAG, 0f, 10f, 0f, 10f)
        d.end(400, Gesture.TWO_DRAG)
        assertFalse(d.busy)
    }

    @Test
    fun aPinchZoomsInWholeNotchesWithCtrlHeld() {
        val (d, fx) = dispatcher(Gesture.PINCH to GestureAction.Zoom)
        d.begin(0, Gesture.PINCH)
        assertEquals(listOf(true), fx.zooms)
        d.change(10, Gesture.PINCH, 0f, 0f, 20f, 10f)
        assertTrue(fx.notches.isEmpty())
        d.change(20, Gesture.PINCH, 0f, 0f, 20f, 10f)
        assertEquals(listOf(120f), fx.notches)
        d.change(30, Gesture.PINCH, 0f, 0f, -80f, 10f)
        assertEquals(listOf(120f, -120f, -120f), fx.notches)
        d.end(40, Gesture.PINCH)
        assertEquals(listOf(true, false), fx.zooms)
        assertEquals(0f, fx.wheelV, 0f)
    }

    @Test
    fun aTurnOfFifteenDegreesZoomsOneStep() {
        val (d, fx) = dispatcher(Gesture.ROTATE to GestureAction.Zoom)
        d.begin(0, Gesture.ROTATE)
        d.change(10, Gesture.ROTATE, 0f, 0f, 16f, 10f)
        d.change(20, Gesture.ROTATE, 0f, 0f, -32f, 10f)
        d.end(30, Gesture.ROTATE)
        assertEquals(listOf(120f, -120f, -120f), fx.notches)
        assertEquals(listOf(true, false), fx.zooms)
    }

    @Test
    fun aPinchSetToScrollScrolls() {
        val (d, fx) = dispatcher(Gesture.PINCH to GestureAction.Scroll)
        d.begin(0, Gesture.PINCH)
        d.change(10, Gesture.PINCH, 0f, 0f, 40f, 10f)
        d.end(20, Gesture.PINCH)
        assertEquals(-120f, fx.wheelV, 0.001f)
        assertTrue(fx.zooms.isEmpty())
    }

    @Test
    fun anActionThatHappensOnceRunsAsAMovementBegins() {
        val (d, fx) = dispatcher(Gesture.TWO_DRAG to GestureAction.Keys("Ctrl+Tab"))
        d.begin(0, Gesture.TWO_DRAG)
        d.change(10, Gesture.TWO_DRAG, 0f, 40f, 0f, 10f)
        d.change(20, Gesture.TWO_DRAG, 0f, 40f, 0f, 10f)
        d.end(30, Gesture.TWO_DRAG)
        assertEquals(listOf("Ctrl+Tab"), fx.keys)
        assertEquals(0f, fx.wheelV, 0f)
    }

    @Test
    fun thePointerFollowsOneFingerWithTheTouchpadCurve() {
        val (d, fx) = dispatcher()
        d.pointer(0, 10f, 20f, 10f)
        assertEquals(15f, fx.moveX, 0.001f)
        assertEquals(30f, fx.moveY, 0.001f)

        val effects = Effects()
        val fast = GestureDispatcher(effects)
        fast.bindings = GestureBindings(speed = 2f, accel = PointerAccel.MEDIUM, mouse = true)
        // 10 dp in 10 ms is 1000 dp per second: gain 0.6 + 1.2 = 1.8.
        fast.pointer(0, 10f, 0f, 10f)
        assertEquals(10f * 1.5f * 2f * 1.8f, effects.moveX, 0.01f)
    }

    @Test
    fun resetLetsGoOfEverything() {
        val (d, fx) = dispatcher(
            Gesture.LONG_PRESS_DRAG to GestureAction.Drag, Gesture.PINCH to GestureAction.Zoom,
            Gesture.TAP to GestureAction.DoubleClick, dragLock = true
        )
        d.begin(0, Gesture.LONG_PRESS_DRAG)
        d.end(10, Gesture.LONG_PRESS_DRAG)
        d.begin(20, Gesture.PINCH)
        d.reset()
        assertEquals(listOf(1, 0), fx.buttons)
        assertEquals(listOf(true, false), fx.zooms)
        assertFalse(d.dragLatched)
        assertNull(d.deadline)
        assertEquals(0, d.buttons)

        // Forgetting sends nothing: the PC is gone.
        d.begin(100, Gesture.LONG_PRESS_DRAG)
        d.forget()
        assertEquals(listOf(1, 0, 1), fx.buttons)
        assertEquals(0, d.buttons)
    }

    // endregion

    // region the settings as shipped

    private fun prefsXml(): String {
        val file = File("src/main/res/xml/prefs_input.xml")
        assertTrue("run from the app module: ${file.absolutePath}", file.exists())
        return file.readText()
    }

    private fun attribute(xml: String, key: String, name: String): String? {
        val row = Regex("<[A-Za-z.]+ android:key=\"" + Regex.escape(key) + "\"[^>]*>").find(xml)?.value ?: return null
        return Regex(name + "=\"([^\"]*)\"").find(row)?.groupValues?.get(1)
    }

    @Test
    fun theSettingsScreenHasEveryGestureWithTheSameDefault() {
        val xml = prefsXml()
        for (gesture in Gesture.values()) {
            assertEquals(gesture.key, gesture.default, attribute(xml, gesture.key, "android:defaultValue"))
        }
        assertEquals(TouchMode.DEFAULT, attribute(xml, TouchMode.KEY, "android:defaultValue"))
    }

    @Test
    fun theSettingsScreenAndTheReaderAgreeOnEveryThreshold() {
        val xml = prefsXml()
        val settings = load()
        val expected = mapOf(
            GestureSettings.KEY_TAP_MS to settings.config.tapMs.toInt(),
            GestureSettings.KEY_TAP_SLOP to settings.config.tapSlopDp.toInt(),
            GestureSettings.KEY_DOUBLE_TAP_MS to settings.config.doubleTapMs.toInt(),
            GestureSettings.KEY_TAP_DRAG_MS to settings.config.tapDragMs.toInt(),
            GestureSettings.KEY_DRAG_LOCK_SECONDS to (settings.bindings.dragLockMs / 1000).toInt(),
            GestureSettings.KEY_LONG_PRESS_MS to settings.config.longPressMs.toInt(),
            GestureSettings.KEY_SCROLL_SLOP to settings.config.scrollSlopDp.toInt(),
            GestureSettings.KEY_PINCH_SLOP to settings.config.pinchSlopDp.toInt(),
            GestureSettings.KEY_ROTATE_SLOP to settings.config.rotateSlopDeg.toInt(),
            GestureSettings.KEY_SWIPE_DP to settings.config.swipeDp.toInt(),
            GestureSettings.KEY_EDGE_DP to settings.config.edgeDp.toInt(),
            GestureSettings.KEY_PALM_DP to settings.config.palmMajorDp.toInt(),
            GestureSettings.KEY_SCROLL_SPEED to (settings.bindings.scrollSpeed * 100).toInt()
        )
        for ((key, value) in expected) {
            assertEquals(key, value.toString(), attribute(xml, key, "android:defaultValue"))
        }
        assertEquals("false", attribute(xml, GestureSettings.KEY_DIRECT_OVERRIDE, "android:defaultValue"))
        assertEquals("false", attribute(xml, GestureSettings.KEY_DRAG_LOCK, "android:defaultValue"))
        assertEquals("true", attribute(xml, GestureSettings.KEY_DRAG_EDGE, "android:defaultValue"))
        assertEquals("false", attribute(xml, GestureSettings.KEY_PALM, "android:defaultValue"))
        assertEquals("true", attribute(xml, GestureSettings.KEY_SCROLL_NATURAL, "android:defaultValue"))
        assertEquals("true", attribute(xml, GestureSettings.KEY_HAPTICS, "android:defaultValue"))
        assertEquals("normal", attribute(xml, GestureSettings.KEY_SCROLL_INERTIA, "android:defaultValue"))
    }

    @Test
    fun everyGestureSettingIsStoredAndSynced() {
        val xml = prefsXml()
        val keys = Regex("android:key=\"(gesture_[a-z0-9_]+)\"").findAll(xml).map { it.groupValues[1] }.toList()
        assertTrue(keys.size >= Gesture.values().size + 15)
        for (key in keys) {
            assertTrue(key, SyncedSettings.isSynced(key))
            val tag = Regex("<([A-Za-z.]+) android:key=\"" + Regex.escape(key) + "\"").find(xml)!!.groupValues[1]
            // Rows that store a value have a default, which is what search, reset and the changed mark use.
            if (SettingsDefaults.typeOf(tag) != null) assertNotNull(key, attribute(xml, key, "android:defaultValue"))
        }
        // No expanders in these sections.
        assertFalse(xml.contains("initialExpandedChildrenCount"))
    }

    @Test
    fun theActionListsOfferOnlyValuesThatAreActions() {
        val strings = File("src/main/res/values/strings_gestures.xml").readText()
        fun items(name: String): List<String> {
            val body = Regex("<string-array name=\"$name\">(.*?)</string-array>", RegexOption.DOT_MATCHES_ALL)
                .find(strings)!!.groupValues[1]
            return Regex("<item>(.*?)</item>").findAll(body).map { it.groupValues[1] }.toList()
        }
        for (kind in listOf("action", "motion", "scalar")) {
            val values = items("gesture_${kind}_values")
            assertEquals(kind, values.size, items("gesture_${kind}_entries").size)
            for (value in values) {
                // "keys" and "macro" ask for the rest and store keys:... or macro:...
                if (value == GestureAction.KEYS || value == GestureAction.MACRO || value == "none") continue
                assertTrue(value, GestureAction.parse(value) != GestureAction.None)
            }
        }
        // Each gesture's default is on the list of its kind.
        for (gesture in Gesture.values()) {
            val list = when (gesture.kind) {
                GestureKind.DISCRETE -> "gesture_action_values"
                GestureKind.MOTION -> "gesture_motion_values"
                GestureKind.SCALAR -> "gesture_scalar_values"
            }
            assertTrue(gesture.name, gesture.default in items(list))
        }
        assertEquals(listOf("direct", "pointer", "auto"), items("gesture_mode_values"))
    }

    // endregion
}
