package com.supermarsx.uberdisplay.input

import kotlin.math.abs

/*
 * The pen side button: what each setting value means and how presses become click,
 * double-click, long-press and flick. Nothing here uses Android types, so it is unit-tested
 * on the JVM; time and positions are passed in.
 */

/** What the side button does while it is held and the pen is drawing (`pen_side_button`). */
enum class PenHold(val value: String, val keyCode: Int = 0) {
    /** The barrel button goes to the PC as the pen reports it. */
    BARREL("barrel"),
    ERASER("eraser"),

    /** The pen drags as a finger, which pans or scrolls on the PC. */
    PAN("pan"),

    // Android KeyEvent codes, written out because this file has no Android imports.
    CTRL("ctrl", 113),
    ALT("alt", 57),
    SHIFT("shift", 59),
    SPACE("space", 62),
    NONE("none");

    val isKey: Boolean get() = keyCode != 0
}

/** What a click, double-click, long-press or flick of the side button does. */
sealed class PenAction {
    object None : PenAction()
    object RightClick : PenAction()
    object EraserToggle : PenAction()
    object SessionMenu : PenAction()
    object KeyboardOverlay : PenAction()
    object Rotate : PenAction()
    object ToggleTouch : PenAction()
    object Undo : PenAction()
    object Redo : PenAction()

    /** A key combination in the [Macro] syntax. */
    data class Keys(val text: String) : PenAction()

    /** The macro pad button with this label. */
    data class MacroButton(val label: String) : PenAction()
}

enum class PenGesture { CLICK, DOUBLE_CLICK, LONG_PRESS, FLICK_UP, FLICK_DOWN, FLICK_LEFT, FLICK_RIGHT }

/** Every side-button assignment, as read from the settings. */
data class PenButtonProfile(
    val hold: PenHold = PenHold.BARREL,
    val click: PenAction = PenAction.None,
    val doubleClick: PenAction = PenAction.None,
    val longPress: PenAction = PenAction.None,
    /** Key combinations for flick up, down, left, right; blank for nothing. */
    val flicks: List<String> = listOf("", "", "", "")
) {
    fun actionFor(gesture: PenGesture): PenAction = when (gesture) {
        PenGesture.CLICK -> click
        PenGesture.DOUBLE_CLICK -> doubleClick
        PenGesture.LONG_PRESS -> longPress
        PenGesture.FLICK_UP -> flick(0)
        PenGesture.FLICK_DOWN -> flick(1)
        PenGesture.FLICK_LEFT -> flick(2)
        PenGesture.FLICK_RIGHT -> flick(3)
    }

    private fun flick(index: Int): PenAction {
        val text = flicks.getOrNull(index).orEmpty().trim()
        return if (text.isEmpty()) PenAction.None else PenAction.Keys(text)
    }
}

/** Setting value to action, and back. */
object PenButtonMap {
    const val KEY_HOLD = "pen_side_button"
    const val KEY_CLICK = "pen_button_click"
    const val KEY_CLICK_KEYS = "pen_macro_click"
    const val KEY_CLICK_MACRO = "pen_button_click_macro"
    const val KEY_DOUBLE = "pen_button_double"
    const val KEY_DOUBLE_KEYS = "pen_macro_double_click"
    const val KEY_DOUBLE_MACRO = "pen_button_double_macro"
    const val KEY_LONG = "pen_button_long"
    const val KEY_LONG_KEYS = "pen_macro_long_press"
    const val KEY_LONG_MACRO = "pen_button_long_macro"
    val KEYS_FLICK = listOf(
        "pen_macro_swipe_up", "pen_macro_swipe_down", "pen_macro_swipe_left", "pen_macro_swipe_right"
    )

    const val ACTION_NONE = "none"
    const val ACTION_RIGHT_CLICK = "right_click"
    const val ACTION_ERASER_TOGGLE = "eraser_toggle"
    const val ACTION_MENU = "menu"
    const val ACTION_KEYBOARD = "keyboard"
    const val ACTION_ROTATE = "rotate"
    const val ACTION_TOUCH = "touch"
    const val ACTION_UNDO = "undo"
    const val ACTION_REDO = "redo"
    const val ACTION_MACRO = "macro"
    const val ACTION_KEYS = "keys"

    /**
     * Click and double-click default to "key combination" with an empty combination, which
     * does nothing and keeps combinations saved before the other actions existed working.
     */
    const val DEFAULT_CLICK = ACTION_KEYS
    const val DEFAULT_DOUBLE = ACTION_KEYS
    const val DEFAULT_LONG = ACTION_NONE

    const val UNDO_KEYS = "Ctrl+Z"
    const val REDO_KEYS = "Ctrl+Y"

    /** Unknown and missing values fall back to the barrel button, the default. */
    fun hold(value: String?): PenHold =
        PenHold.values().firstOrNull { it.value == value } ?: PenHold.BARREL

    /**
     * The action a setting value names. [keys] and [macro] are the companion settings read
     * by "key combination" and "macro"; when the one that is needed is blank the result is
     * [PenAction.None], so an unfinished assignment never counts as assigned.
     */
    fun action(value: String?, keys: String?, macro: String?): PenAction = when (value) {
        ACTION_RIGHT_CLICK -> PenAction.RightClick
        ACTION_ERASER_TOGGLE -> PenAction.EraserToggle
        ACTION_MENU -> PenAction.SessionMenu
        ACTION_KEYBOARD -> PenAction.KeyboardOverlay
        ACTION_ROTATE -> PenAction.Rotate
        ACTION_TOUCH -> PenAction.ToggleTouch
        ACTION_UNDO -> PenAction.Undo
        ACTION_REDO -> PenAction.Redo
        ACTION_MACRO -> macro.orEmpty().let { if (it.isBlank()) PenAction.None else PenAction.MacroButton(it) }
        ACTION_KEYS -> keys.orEmpty().trim().let { if (it.isEmpty()) PenAction.None else PenAction.Keys(it) }
        else -> PenAction.None
    }

    /** The setting value that selects [action]. */
    fun valueOf(action: PenAction): String = when (action) {
        PenAction.None -> ACTION_NONE
        PenAction.RightClick -> ACTION_RIGHT_CLICK
        PenAction.EraserToggle -> ACTION_ERASER_TOGGLE
        PenAction.SessionMenu -> ACTION_MENU
        PenAction.KeyboardOverlay -> ACTION_KEYBOARD
        PenAction.Rotate -> ACTION_ROTATE
        PenAction.ToggleTouch -> ACTION_TOUCH
        PenAction.Undo -> ACTION_UNDO
        PenAction.Redo -> ACTION_REDO
        is PenAction.MacroButton -> ACTION_MACRO
        is PenAction.Keys -> ACTION_KEYS
    }

    /** Builds the profile from stored settings; [read] returns null for an unset key. */
    fun profile(read: (String) -> String?): PenButtonProfile = PenButtonProfile(
        hold = hold(read(KEY_HOLD)),
        click = action(read(KEY_CLICK) ?: DEFAULT_CLICK, read(KEY_CLICK_KEYS), read(KEY_CLICK_MACRO)),
        doubleClick = action(read(KEY_DOUBLE) ?: DEFAULT_DOUBLE, read(KEY_DOUBLE_KEYS), read(KEY_DOUBLE_MACRO)),
        longPress = action(read(KEY_LONG) ?: DEFAULT_LONG, read(KEY_LONG_KEYS), read(KEY_LONG_MACRO)),
        flicks = KEYS_FLICK.map { read(it).orEmpty() }
    )
}

/** Which bits of a stylus event's button state are the side button and the second button. */
object PenButtonBits {
    const val STYLUS_PRIMARY = 0x20
    const val STYLUS_SECONDARY = 0x40

    // Some pens report their buttons as mouse buttons instead.
    const val MOUSE_SECONDARY = 0x02
    const val MOUSE_TERTIARY = 0x04

    fun side(buttonState: Int): Boolean = buttonState and (STYLUS_PRIMARY or MOUSE_SECONDARY) != 0

    fun second(buttonState: Int): Boolean = buttonState and (STYLUS_SECONDARY or MOUSE_TERTIARY) != 0
}

data class PenButtonConfig(
    /** A press shorter than this is a click; one held still for this long is a long-press. */
    val clickMs: Long = 450,
    /** A second press that starts within this time of a click makes a double-click. */
    val doubleClickMs: Long = 450,
    /** How far the pen travels with the button held to count as a flick. */
    val flickPx: Float = 96f,
    /** Whether a double-click does anything. Only then is a click held back to wait for one. */
    val doubleAssigned: Boolean = false,
    /** Whether a long-press does anything. Without it a long hold is simply not a click. */
    val longAssigned: Boolean = false
)

/**
 * Turns the side button's state over time into gestures.
 *
 * Feed every pen sample to [sample]. While [deadline] is not null, call [poll] at that time:
 * that is how a long-press fires while the button is still held and how a click that waited
 * for a possible second click is delivered. A click is delivered at once when no double-click
 * is assigned, and never together with the double-click it turned into.
 */
class PenButtonTracker(var config: PenButtonConfig = PenButtonConfig()) {
    private var pressed = false
    private var downAt = 0L
    private var startX = 0f
    private var startY = 0f

    /** This press was used for drawing or a flick, so it is not a click or long-press. */
    private var spent = false
    private var longFired = false

    /** This press began inside the double-click window of a click that has not been delivered. */
    private var second = false

    /** When the click that is waiting for a second one was released. */
    private var pendingAt = NEVER

    val isPressed: Boolean get() = pressed

    /** When [poll] has to be called next, on the clock of the times passed in. */
    val deadline: Long?
        get() = when {
            pressed && config.longAssigned && !spent && !longFired -> downAt + config.clickMs
            !pressed && pendingAt != NEVER -> pendingAt + config.doubleClickMs
            else -> null
        }

    /**
     * One pen sample. [pressed] is the side button, [touching] whether the tip is on the
     * glass, [x] and [y] where the pen is, in the unit of [PenButtonConfig.flickPx].
     */
    fun sample(now: Long, pressed: Boolean, touching: Boolean, x: Float, y: Float): List<PenGesture> {
        val out = ArrayList<PenGesture>(2)
        if (this.pressed && pressed) {
            if (touching) {
                spend(out)
            } else if (!spent && !longFired) {
                val dx = x - startX
                val dy = y - startY
                if (abs(dx) > config.flickPx || abs(dy) > config.flickPx) {
                    spend(out)
                    out.add(
                        if (abs(dy) >= abs(dx)) {
                            if (dy < 0) PenGesture.FLICK_UP else PenGesture.FLICK_DOWN
                        } else {
                            if (dx < 0) PenGesture.FLICK_LEFT else PenGesture.FLICK_RIGHT
                        }
                    )
                }
            }
        }
        // Before a release is looked at, so a late timer cannot turn a long hold into nothing.
        fireLongPress(now, out)
        if (pressed && !this.pressed) {
            second = false
            if (pendingAt != NEVER) {
                if (now - pendingAt < config.doubleClickMs) second = true else out.add(PenGesture.CLICK)
                pendingAt = NEVER
            }
            this.pressed = true
            downAt = now
            startX = x
            startY = y
            spent = false
            longFired = false
            if (touching) spend(out)
        } else if (!pressed && this.pressed) {
            this.pressed = false
            if (!spent && !longFired) {
                if (now - downAt < config.clickMs) {
                    when {
                        second -> out.add(PenGesture.DOUBLE_CLICK)
                        config.doubleAssigned -> pendingAt = now
                        else -> out.add(PenGesture.CLICK)
                    }
                } else if (second) {
                    // Held too long to be the second click: the first one still counts.
                    out.add(PenGesture.CLICK)
                }
            }
            second = false
        }
        firePendingClick(now, out)
        return out
    }

    /** Call at [deadline]. Safe to call at any time. */
    fun poll(now: Long): List<PenGesture> {
        val out = ArrayList<PenGesture>(2)
        fireLongPress(now, out)
        firePendingClick(now, out)
        return out
    }

    /** Forgets everything, including a click that was waiting. */
    fun reset() {
        pressed = false
        spent = false
        longFired = false
        second = false
        pendingAt = NEVER
    }

    private fun spend(out: MutableList<PenGesture>) {
        if (spent) return
        spent = true
        deliverFirstClick(out)
    }

    /** The click this press might have doubled is delivered once the press turns into something else. */
    private fun deliverFirstClick(out: MutableList<PenGesture>) {
        if (second) {
            second = false
            out.add(PenGesture.CLICK)
        }
    }

    private fun fireLongPress(now: Long, out: MutableList<PenGesture>) {
        if (pressed && config.longAssigned && !spent && !longFired && now - downAt >= config.clickMs) {
            longFired = true
            deliverFirstClick(out)
            out.add(PenGesture.LONG_PRESS)
        }
    }

    private fun firePendingClick(now: Long, out: MutableList<PenGesture>) {
        if (!pressed && pendingAt != NEVER && now - pendingAt >= config.doubleClickMs) {
            pendingAt = NEVER
            out.add(PenGesture.CLICK)
        }
    }

    private companion object {
        const val NEVER = Long.MIN_VALUE
    }
}
