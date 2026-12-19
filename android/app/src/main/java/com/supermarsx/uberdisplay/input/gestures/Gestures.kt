package com.supermarsx.uberdisplay.input.gestures

import com.supermarsx.uberdisplay.input.touchpad.PointerAccel
import com.supermarsx.uberdisplay.input.touchpad.TouchpadConfig

/*
 * Touch gestures on the Second screen and on the Touchpad: what the gestures are, what each setting value means
 * and which gestures the device acts on in each touch input mode. Nothing in this file, the
 * recogniser or the dispatcher uses Android types, so all of it is unit-tested on the JVM.
 * Lengths are in dp and times in milliseconds, passed in by the caller.
 */

/** How touches on the Second screen go to the PC (`gesture_mode`). */
enum class TouchMode(val value: String) {
    /** Contacts are forwarded as multi-touch. */
    DIRECT("direct"),

    /** Gestures become mouse and key input; nothing is forwarded as touch. */
    POINTER("pointer"),

    /** Direct touch while the PC injects touch, Pointer otherwise. */
    AUTO("auto");

    companion object {
        const val KEY = "gesture_mode"
        const val DEFAULT = "direct"

        fun of(value: String?): TouchMode = values().firstOrNull { it.value == value } ?: DIRECT

        /**
         * The mode in effect. [hostTouchInjection] is whether the PC injects this device's
         * touch: null while the PC has not said, which is always the case today because the
         * protocol has no packet for it, and Automatic then works as Direct touch.
         */
        fun effective(mode: TouchMode, hostTouchInjection: Boolean?): TouchMode = when (mode) {
            AUTO -> if (hostTouchInjection == false) POINTER else DIRECT
            else -> mode
        }
    }
}

/** How a gesture is delivered: once, or as a movement that lasts while the fingers move. */
enum class GestureKind { DISCRETE, MOTION, SCALAR }

/**
 * Every assignable gesture. [key] is the setting holding its action, [default] the action it
 * has until one is chosen (the same value as the `android:defaultValue` in prefs_input.xml).
 */
enum class Gesture(val key: String, val kind: GestureKind, val default: String) {
    TAP("gesture_tap", GestureKind.DISCRETE, "left_click"),
    DOUBLE_TAP("gesture_double_tap", GestureKind.DISCRETE, "double_click"),
    TRIPLE_TAP("gesture_triple_tap", GestureKind.DISCRETE, "triple_click"),

    /** Tap-and-a-half: a tap, then a touch that stays down and moves. */
    TAP_DRAG("gesture_tap_drag", GestureKind.MOTION, "drag"),
    LONG_PRESS("gesture_long_press", GestureKind.DISCRETE, "right_click"),
    LONG_PRESS_DRAG("gesture_long_press_drag", GestureKind.MOTION, "drag"),
    TWO_TAP("gesture_two_tap", GestureKind.DISCRETE, "right_click"),

    /** A two-finger tap, then two fingers that stay down and move. */
    TWO_TAP_DRAG("gesture_two_tap_drag", GestureKind.MOTION, "drag_right"),
    TWO_DRAG("gesture_two_drag", GestureKind.MOTION, "scroll"),
    PINCH("gesture_pinch", GestureKind.SCALAR, "zoom"),
    ROTATE("gesture_rotate", GestureKind.SCALAR, "none"),
    THREE_TAP("gesture_three_tap", GestureKind.DISCRETE, "middle_click"),
    THREE_DOUBLE_TAP("gesture_three_double_tap", GestureKind.DISCRETE, "none"),

    /** The three-finger long press. */
    THREE_HOLD("gesture_three_hold", GestureKind.DISCRETE, "none"),

    /** Three fingers moving together. While it has an action the three-finger swipes are off. */
    THREE_DRAG("gesture_three_drag", GestureKind.MOTION, "none"),
    SWIPE3_UP("gesture_swipe3_up", GestureKind.DISCRETE, "task_view"),
    SWIPE3_DOWN("gesture_swipe3_down", GestureKind.DISCRETE, "show_desktop"),
    SWIPE3_LEFT("gesture_swipe3_left", GestureKind.DISCRETE, "switch_app"),
    SWIPE3_RIGHT("gesture_swipe3_right", GestureKind.DISCRETE, "switch_app_prev"),
    FOUR_TAP("gesture_four_tap", GestureKind.DISCRETE, "notifications"),
    SWIPE4_UP("gesture_swipe4_up", GestureKind.DISCRETE, "task_view"),
    SWIPE4_DOWN("gesture_swipe4_down", GestureKind.DISCRETE, "show_desktop"),
    SWIPE4_LEFT("gesture_swipe4_left", GestureKind.DISCRETE, "desktop_next"),
    SWIPE4_RIGHT("gesture_swipe4_right", GestureKind.DISCRETE, "desktop_prev"),
    EDGE_LEFT("gesture_edge_left", GestureKind.DISCRETE, "none"),
    EDGE_RIGHT("gesture_edge_right", GestureKind.DISCRETE, "none"),
    EDGE_TOP("gesture_edge_top", GestureKind.DISCRETE, "none"),
    EDGE_BOTTOM("gesture_edge_bottom", GestureKind.DISCRETE, "none");

    companion object {
        /** Up, down, left, right, as the swipes are listed. */
        val SWIPES3 = listOf(SWIPE3_UP, SWIPE3_DOWN, SWIPE3_LEFT, SWIPE3_RIGHT)
        val SWIPES4 = listOf(SWIPE4_UP, SWIPE4_DOWN, SWIPE4_LEFT, SWIPE4_RIGHT)
        val EDGES = listOf(EDGE_LEFT, EDGE_RIGHT, EDGE_TOP, EDGE_BOTTOM)

        /** Windows makes these itself from real touch; the device only does on request. */
        val WINDOWS_NATIVE = setOf(LONG_PRESS, LONG_PRESS_DRAG, TWO_DRAG, PINCH, ROTATE)

        /** One finger tapping and dragging is what Direct touch is: always sent as touch there. */
        val ALWAYS_TOUCH = setOf(TAP, DOUBLE_TAP, TRIPLE_TAP, TAP_DRAG)

        /** The taps of one finger: any of them lets go of a locked drag. */
        val ONE_TAPS = setOf(TAP, DOUBLE_TAP, TRIPLE_TAP)

        /** Every gesture with the action it has until one is chosen. */
        fun defaultActions(): Map<Gesture, GestureAction> = values().associateWith { GestureAction.parse(it.default) }

        fun ofKey(key: String?): Gesture? = values().firstOrNull { it.key == key }
    }
}

/** What a gesture does. */
sealed class GestureAction(val value: String, val needsMouse: Boolean = false) {
    object None : GestureAction("none")
    object LeftClick : GestureAction("left_click", true)
    object RightClick : GestureAction("right_click", true)
    object MiddleClick : GestureAction("middle_click", true)
    object DoubleClick : GestureAction("double_click", true)
    object TripleClick : GestureAction("triple_click", true)

    /** While the fingers move: the left button is held. Once: the left button is latched. */
    object Drag : GestureAction("drag", true)

    /** The same with the right button. */
    object DragRight : GestureAction("drag_right", true)
    object Scroll : GestureAction("scroll", true)

    /** Ctrl held on the PC plus the wheel. */
    object Zoom : GestureAction("zoom", true)

    /** The mouse's back and forward buttons; Alt+Left and Alt+Right for a PC without mouse input. */
    object Back : GestureAction("back")
    object Forward : GestureAction("forward")
    object TaskView : GestureAction("task_view")
    object ShowDesktop : GestureAction("show_desktop")
    object SwitchApp : GestureAction("switch_app")
    object SwitchAppPrev : GestureAction("switch_app_prev")

    /** Win+A: the Action Center of Windows 10, quick settings on Windows 11. */
    object ActionCenter : GestureAction("action_center")

    /** Win+N: the notification centre of Windows 11. */
    object Notifications : GestureAction("notifications")
    object DesktopNext : GestureAction("desktop_next")
    object DesktopPrev : GestureAction("desktop_prev")
    object Keyboard : GestureAction("keyboard")
    object Menu : GestureAction("menu")
    object ToggleTouch : GestureAction("toggle_touch")
    object TogglePen : GestureAction("toggle_pen")

    /** A key combination in the macro syntax, stored as `keys:Ctrl+Z`. */
    data class Keys(val text: String) : GestureAction(KEYS, false)

    /** The macro pad button with this label, stored as `macro:Label`. */
    data class MacroButton(val label: String) : GestureAction(MACRO, false)

    companion object {
        const val KEYS = "keys"
        const val MACRO = "macro"
        const val KEYS_PREFIX = "keys:"
        const val MACRO_PREFIX = "macro:"

        private val simple: List<GestureAction> by lazy {
            listOf(
                None, LeftClick, RightClick, MiddleClick, DoubleClick, TripleClick, Drag, DragRight, Scroll, Zoom,
                Back, Forward, TaskView, ShowDesktop, SwitchApp, SwitchAppPrev, ActionCenter, Notifications,
                DesktopNext, DesktopPrev, Keyboard, Menu, ToggleTouch, TogglePen
            )
        }

        /**
         * The action a stored value names. A combination or macro that was never filled in,
         * and anything unknown, is [None], so an unfinished assignment never counts.
         */
        fun parse(value: String?): GestureAction {
            val text = value.orEmpty()
            if (text.startsWith(KEYS_PREFIX)) {
                val keys = text.substring(KEYS_PREFIX.length).trim()
                return if (keys.isEmpty()) None else Keys(keys)
            }
            if (text.startsWith(MACRO_PREFIX)) {
                val label = text.substring(MACRO_PREFIX.length)
                return if (label.isBlank()) None else MacroButton(label)
            }
            return simple.firstOrNull { it.value == text } ?: None
        }

        /** The stored value of [action]. */
        fun store(action: GestureAction): String = when (action) {
            is Keys -> KEYS_PREFIX + action.text
            is MacroButton -> MACRO_PREFIX + action.label
            else -> action.value
        }

        /** The key combination that plays a fixed action on the PC, or null. */
        fun fixedKeys(action: GestureAction): String? = when (action) {
            TaskView -> "Win+Tab"
            ShowDesktop -> "Win+D"
            SwitchApp -> "Alt+Tab"
            SwitchAppPrev -> "Alt+Shift+Tab"
            ActionCenter -> "Win+A"
            Notifications -> "Win+N"
            DesktopNext -> "Ctrl+Win+Right"
            DesktopPrev -> "Ctrl+Win+Left"
            else -> null
        }
    }
}

/** Everything the recogniser reads from the settings. */
data class GestureConfig(
    /** Longest touch that still counts as a tap. */
    val tapMs: Long = 300,
    /** A finger that travels further than this is moving, not tapping or holding. */
    val tapSlopDp: Float = 24f,
    /** A tap that starts within this time of the one before makes a double- or triple-tap. */
    val doubleTapMs: Long = 300,
    /** A touch that starts within this time of a tap, and stays down, drags (tap-and-a-half). */
    val tapDragMs: Long = 180,
    /** How long a finger rests before it is a long press; also the three-finger hold. */
    val longPressMs: Long = 500,
    /** Travel of two fingers together before they drag. */
    val scrollSlopDp: Float = 8f,
    /** Change of the distance between two fingers before they pinch. */
    val pinchSlopDp: Float = 16f,
    /** Turn of two fingers, in degrees, before they rotate. */
    val rotateSlopDeg: Float = 15f,
    /** Travel that makes a three- or four-finger swipe or an edge swipe. */
    val swipeDp: Float = 48f,
    /** How close to an edge a touch starts to count as coming from that edge. */
    val edgeDp: Float = 24f,
    /** Ignore contacts larger than [palmMajorDp]. */
    val palm: Boolean = false,
    val palmMajorDp: Float = 100f,
    /** The gestures the device acts on. Any other is left alone or, in Direct touch, sent as touch. */
    val claimed: Set<Gesture> = emptySet(),
    /**
     * True in Pointer mode: one moving finger moves the pointer and nothing is ever handed
     * back. False in Direct touch: whatever is not a claimed gesture is released as touch.
     */
    val pointer: Boolean = false,
    /** Direct touch: how long a contact is held back to see whether more fingers follow. */
    val gatherMs: Long = 80,
    /** How far one finger travels before it moves the pointer; taps of several fingers use [tapSlopDp]. */
    val moveSlopDp: Float = tapSlopDp,
    /**
     * One-finger taps are reported as they happen (tap, then double-tap, then triple-tap)
     * instead of a tap waiting to see whether another follows. Right when each is the click
     * before plus one more; see [GestureSettings.eager].
     */
    val eager: Boolean = false
)

/** What the dispatcher reads from the settings. */
data class GestureBindings(
    val actions: Map<Gesture, GestureAction> = emptyMap(),
    /** A drag's button stays held after the fingers lift, until the next tap. */
    val dragLock: Boolean = false,
    /** A locked drag lets go by itself after this long without movement; 0 for never. */
    val dragLockMs: Long = 0,
    /** While a button is held and the finger is at the edge of the surface, the pointer keeps moving. */
    val edgePush: Boolean = true,
    /** Taps arrive as [GestureConfig.eager] says: a double-tap is then one more click, not two. */
    val chained: Boolean = false,
    /** How long a tap's button stays down so that a tap-and-a-half carries on with it. */
    val tapHoldMs: Long = 180,
    /** Sideways scrolling. */
    val scrollHorizontal: Boolean = true,
    /** Natural: the content follows the fingers. */
    val naturalScroll: Boolean = true,
    /** Scroll speed, 1 = 100 %. */
    val scrollSpeed: Float = 1f,
    /** Time constant of the glide after a scroll; 0 for none. */
    val inertiaMs: Float = 325f,
    /** Pointer speed and acceleration, shared with Touchpad mode. */
    val speed: Float = 1f,
    val accel: PointerAccel = PointerAccel.MEDIUM,
    /** Whether the connected PC accepts `MouseEvent`. Without it mouse actions do nothing. */
    val mouse: Boolean = true
) {
    fun actionFor(gesture: Gesture): GestureAction = actions[gesture] ?: GestureAction.None
}

/** The gesture settings as stored, read into what the recogniser and the dispatcher use. */
class GestureSettings(
    val mode: TouchMode,
    /** The mode in effect: [mode] with Automatic resolved. */
    val effective: TouchMode,
    val directOverride: Boolean,
    val config: GestureConfig,
    val bindings: GestureBindings,
    val haptics: Boolean
) {
    /** How the stored values are read; a missing key returns null or the default given. */
    interface Reader {
        fun string(key: String): String?
        fun int(key: String, default: Int): Int
        fun bool(key: String, default: Boolean): Boolean
    }

    /** True when touches need the recogniser at all; false is plain forwarding, as before gestures. */
    val recognises: Boolean
        get() = effective == TouchMode.POINTER || config.claimed.isNotEmpty() || config.palm

    companion object {
        const val KEY_DIRECT_OVERRIDE = "gesture_direct_override"
        const val KEY_DRAG_LOCK = "gesture_drag_lock"
        const val KEY_TAP_MS = "gesture_tap_ms"
        const val KEY_TAP_SLOP = "gesture_tap_slop"
        const val KEY_DOUBLE_TAP_MS = "gesture_double_tap_ms"
        const val KEY_TAP_DRAG_MS = "gesture_tap_drag_ms"
        const val KEY_DRAG_LOCK_SECONDS = "gesture_drag_lock_seconds"
        const val KEY_DRAG_EDGE = "gesture_drag_edge"
        const val KEY_LONG_PRESS_MS = "gesture_long_press_ms"
        const val KEY_SCROLL_SLOP = "gesture_scroll_slop"
        const val KEY_PINCH_SLOP = "gesture_pinch_slop"
        const val KEY_ROTATE_SLOP = "gesture_rotate_slop"
        const val KEY_SWIPE_DP = "gesture_swipe_dp"
        const val KEY_EDGE_DP = "gesture_edge_dp"
        const val KEY_PALM = "gesture_palm"
        const val KEY_PALM_DP = "gesture_palm_dp"
        const val KEY_SCROLL_NATURAL = "gesture_scroll_natural"
        const val KEY_SCROLL_SPEED = "gesture_scroll_speed"
        const val KEY_SCROLL_INERTIA = "gesture_scroll_inertia"
        const val KEY_HAPTICS = "gesture_haptics"

        /** The key combinations of the two settings that existed before gestures had actions. */
        const val LEGACY_TWO_TAP = "gesture_two_finger_tap"
        const val LEGACY_THREE_TAP = "gesture_three_finger_tap"

        /** The earlier key-combination setting a gesture took over, or null. */
        fun legacyKey(gesture: Gesture): String? = when (gesture) {
            Gesture.TWO_TAP -> LEGACY_TWO_TAP
            Gesture.THREE_TAP -> LEGACY_THREE_TAP
            else -> null
        }

        /**
         * The stored value of a gesture's action. A gesture with no action chosen yet whose
         * earlier key-combination setting holds something keeps playing that combination.
         */
        fun actionValue(gesture: Gesture, read: (String) -> String?): String {
            read(gesture.key)?.let { return it }
            val legacy = legacyKey(gesture)?.let { read(it) }.orEmpty().trim()
            return if (legacy.isNotEmpty()) GestureAction.KEYS_PREFIX + legacy else gesture.default
        }

        /**
         * What to write so the settings show what [actionValue] already does: the action of
         * each gesture that has none stored but an earlier key combination. Empty once done.
         */
        fun migration(read: (String) -> String?): Map<String, String> {
            val out = LinkedHashMap<String, String>()
            for (gesture in Gesture.values()) {
                val legacy = legacyKey(gesture) ?: continue
                if (read(gesture.key) != null) continue
                val keys = read(legacy).orEmpty().trim()
                if (keys.isNotEmpty()) out[gesture.key] = GestureAction.KEYS_PREFIX + keys
            }
            out.putAll(padMigration(read))
            return out
        }

        /**
         * The gestures the device acts on. In Pointer mode every gesture with an action. In
         * Direct touch one finger tapping and dragging is always touch, the gestures Windows
         * makes itself are the device's only with [directOverride], and the rest are the
         * device's when they have an action. Three fingers either drag or swipe: while the
         * three-finger drag has an action the three-finger swipes are left out.
         */
        fun claims(
            mode: TouchMode,
            directOverride: Boolean,
            actions: Map<Gesture, GestureAction>
        ): Set<Gesture> {
            val out = LinkedHashSet<Gesture>()
            for (gesture in Gesture.values()) {
                val action = actions[gesture] ?: GestureAction.None
                if (action == GestureAction.None) continue
                if (mode != TouchMode.POINTER) {
                    if (gesture in Gesture.ALWAYS_TOUCH) continue
                    if (gesture in Gesture.WINDOWS_NATIVE && !directOverride) continue
                }
                out.add(gesture)
            }
            if (Gesture.THREE_DRAG in out) out.removeAll(Gesture.SWIPES3)
            return out
        }

        /**
         * Whether one-finger taps can be acted on as they happen: a left-click tap whose
         * double-tap is a double-click (or nothing) and whose triple-tap is a triple-click (or
         * nothing). Each tap is then simply one more click and none has to wait for the next.
         * With any other choice a tap waits for the multi-tap interval before it counts.
         */
        fun eager(actions: Map<Gesture, GestureAction>): Boolean {
            val double = actions[Gesture.DOUBLE_TAP] ?: GestureAction.None
            val triple = actions[Gesture.TRIPLE_TAP] ?: GestureAction.None
            return actions[Gesture.TAP] == GestureAction.LeftClick &&
                (double == GestureAction.None || double == GestureAction.DoubleClick) &&
                (triple == GestureAction.None || triple == GestureAction.TripleClick)
        }

        /**
         * The gesture settings the Touchpad had of its own before it used these: the action of
         * each three- and four-finger swipe that has none stored here yet, with a custom
         * action as its `touchpad_custom_*` key combination. Empty once done.
         */
        fun padMigration(read: (String) -> String?): Map<String, String> {
            val out = LinkedHashMap<String, String>()
            for (fingers in 3..4) {
                for (direction in listOf("up", "down", "left", "right")) {
                    val key = "gesture_swipe${fingers}_$direction"
                    if (read(key) != null) continue
                    val old = read("touchpad_swipe${fingers}_$direction") ?: continue
                    val value = when (old) {
                        "none", "task_view", "show_desktop", "switch_app", "desktop_next", "desktop_prev" -> old
                        "custom_a", "custom_b", "custom_c" -> {
                            val keys = read("touchpad_$old").orEmpty().trim()
                            if (keys.isEmpty()) "none" else GestureAction.KEYS_PREFIX + keys
                        }
                        else -> continue
                    }
                    // The Touchpad's own default is not a choice anyone made.
                    val wasDefault = old == when (direction) {
                        "up" -> "task_view"
                        "down" -> "show_desktop"
                        "left" -> if (fingers == 4) "desktop_next" else "switch_app"
                        else -> if (fingers == 4) "desktop_prev" else "switch_app"
                    }
                    if (!wasDefault) out[key] = value
                }
            }
            return out
        }

        /**
         * The gestures that still work while touch input is switched off: those set to turn it
         * back on, so that switching it off with a gesture is not a one-way street.
         */
        fun wakeGestures(
            mode: TouchMode,
            directOverride: Boolean,
            actions: Map<Gesture, GestureAction>
        ): Set<Gesture> = claims(mode, directOverride, actions)
            .filterTo(LinkedHashSet()) { actions[it] == GestureAction.ToggleTouch }

        /**
         * Reads everything. [hostTouchInjection] and [mouse] describe the connected PC; see
         * [TouchMode.effective] and [GestureBindings.mouse].
         */
        fun load(reader: Reader, hostTouchInjection: Boolean?, mouse: Boolean): GestureSettings {
            val mode = TouchMode.of(reader.string(TouchMode.KEY))
            val effective = TouchMode.effective(mode, hostTouchInjection)
            val override = reader.bool(KEY_DIRECT_OVERRIDE, false)
            val actions = LinkedHashMap<Gesture, GestureAction>()
            for (gesture in Gesture.values()) {
                actions[gesture] = GestureAction.parse(actionValue(gesture) { reader.string(it) })
            }
            val pointer = effective == TouchMode.POINTER
            val tapSlop = reader.int(KEY_TAP_SLOP, 24).toFloat()
            val config = GestureConfig(
                tapMs = reader.int(KEY_TAP_MS, 300).toLong(),
                tapSlopDp = tapSlop,
                doubleTapMs = reader.int(KEY_DOUBLE_TAP_MS, 300).toLong(),
                tapDragMs = reader.int(KEY_TAP_DRAG_MS, 180).toLong(),
                longPressMs = reader.int(KEY_LONG_PRESS_MS, 500).toLong(),
                scrollSlopDp = reader.int(KEY_SCROLL_SLOP, 8).toFloat(),
                pinchSlopDp = reader.int(KEY_PINCH_SLOP, 16).toFloat(),
                rotateSlopDeg = reader.int(KEY_ROTATE_SLOP, 15).toFloat(),
                swipeDp = reader.int(KEY_SWIPE_DP, 48).toFloat(),
                edgeDp = reader.int(KEY_EDGE_DP, 24).toFloat(),
                palm = reader.bool(KEY_PALM, false),
                palmMajorDp = reader.int(KEY_PALM_DP, 100).toFloat(),
                claimed = claims(effective, override, actions),
                pointer = pointer,
                // A pointer needs less travel to start moving than a tap may wander.
                moveSlopDp = if (pointer) tapSlop / 2f else tapSlop,
                eager = pointer && eager(actions)
            )
            val bindings = GestureBindings(
                actions = actions,
                dragLock = reader.bool(KEY_DRAG_LOCK, false),
                dragLockMs = reader.int(KEY_DRAG_LOCK_SECONDS, 5) * 1000L,
                edgePush = reader.bool(KEY_DRAG_EDGE, true),
                chained = config.eager,
                tapHoldMs = config.tapDragMs,
                naturalScroll = reader.bool(KEY_SCROLL_NATURAL, true),
                scrollSpeed = reader.int(KEY_SCROLL_SPEED, 100) / 100f,
                inertiaMs = TouchpadConfig.inertiaMs(reader.string(KEY_SCROLL_INERTIA)),
                // Pointer speed and acceleration are the Touchpad's: one pointer feel for both.
                speed = reader.int("touchpad_speed", 100) / 100f,
                accel = PointerAccel.of(reader.string("touchpad_accel")),
                mouse = mouse
            )
            return GestureSettings(mode, effective, override, config, bindings, reader.bool(KEY_HAPTICS, true))
        }

        /**
         * The same settings as the Touchpad and Keyboard and touchpad use them: always Pointer
         * mode, whatever `gesture_mode` says for the Second screen, so every gesture with an
         * action is the device's and one finger moves the pointer.
         */
        fun loadPointer(reader: Reader, mouse: Boolean): GestureSettings {
            val pointer = object : Reader by reader {
                override fun string(key: String): String? =
                    if (key == TouchMode.KEY) TouchMode.POINTER.value else reader.string(key)
            }
            return load(pointer, hostTouchInjection = null, mouse = mouse)
        }

        /**
         * The gestures the device acts on somewhere: on the Second screen in the mode in
         * effect, or on the Touchpad, which always works as Pointer. A setting that only
         * Direct touch leaves to the PC still matters for the Touchpad.
         */
        fun inUse(reader: Reader, mouse: Boolean): Set<Gesture> =
            load(reader, hostTouchInjection = null, mouse = mouse).config.claimed +
                loadPointer(reader, mouse).config.claimed
    }
}

/** The ring that fills while a finger rests towards a long press. */
object HoldRing {
    /** Nothing is drawn for the first part of the wait, so a tap never flashes a ring. */
    const val QUIET_MS = 120L

    /**
     * How much of the ring is filled at [now]: 0 until [QUIET_MS] after [startAt], then
     * rising in a straight line to 1 at [fireAt], where it stays.
     */
    fun fraction(now: Long, startAt: Long, fireAt: Long): Float {
        if (now >= fireAt) return 1f
        val from = startAt + QUIET_MS
        if (now <= from) return 0f
        return (now - from).toFloat() / (fireAt - from).toFloat()
    }
}
