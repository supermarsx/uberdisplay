package com.supermarsx.uberdisplay.input.gestures

import com.supermarsx.uberdisplay.input.touchpad.PointerCurve
import com.supermarsx.uberdisplay.input.touchpad.TouchpadEngine
import kotlin.math.exp
import kotlin.math.hypot

/**
 * Turns recognised gestures into what their assigned actions do: mouse buttons, pointer
 * motion, wheel movement, key combinations, macros and the actions that happen on the device.
 * No Android types; results go to [Effects]. Wheel units, the pointer curve and the glide
 * after a scroll are the Touchpad's, so both feel the same.
 *
 * Call [tick] while [busy] or at [deadline]: clicks are a press and a release a moment apart,
 * and a scroll glides on after the fingers lift.
 */
class GestureDispatcher(private val effects: Effects) {
    interface Effects {
        /** The full mouse button state changed (`MouseEvent.buttons` bits). */
        fun buttons(mask: Int)

        /** Pointer motion in counts. */
        fun move(dx: Float, dy: Float)

        /** Wheel movement, 120 per notch; positive [v] is away from the user, positive [h] right. */
        fun scroll(v: Float, h: Float, precise: Boolean)

        /** A zoom began or ended: Ctrl is held on the PC in between. */
        fun zoom(active: Boolean)

        /** Plays a key combination written in the macro syntax. */
        fun keys(text: String)

        /** Plays the macro pad button with this label. */
        fun macro(label: String)

        /** Keyboard overlay, session menu, toggle touch, toggle pen. */
        fun local(action: GestureAction)

        /** [gesture] ran [action]: the moment for a haptic tick. */
        fun fired(gesture: Gesture, action: GestureAction)

        /** [action] needs mouse input and the connected PC does not accept it. */
        fun unavailable(gesture: Gesture, action: GestureAction)
    }

    var bindings = GestureBindings()

    private class Step(val at: Long, val mask: Int)

    /** Presses and releases still to come, for clicks. */
    private val steps = ArrayDeque<Step>()
    private var pulse = 0

    /** Buttons held by a drag in progress or a latched drag. */
    private var held = 0
    private var latched = false
    private var sent = 0

    private var fingerSpeed = 0f
    private var zooming = false
    private var zoomAcc = 0f

    // Scrolling and the glide after it, in wheel units per millisecond.
    private var velV = 0f
    private var velH = 0f
    private var lastScrollAt = 0L
    private var scrolled = false
    private var gliding = false
    private var glideV = 0f
    private var glideH = 0f
    private var glideAt = 0L

    /** True while [tick] has to run every frame: a scroll is gliding. */
    val busy: Boolean get() = gliding

    /** When [tick] has to be called next for a click; null for never. */
    val deadline: Long? get() = steps.firstOrNull()?.at

    /** The button state last reported. */
    val buttons: Int get() = sent

    /** True while the left button is latched by a drag with no finger down. */
    val dragLatched: Boolean get() = latched

    // region gestures

    /** A gesture that happens once. */
    fun gesture(now: Long, gesture: Gesture) {
        tick(now)
        gliding = false
        // A tap ends a latched drag; nothing else happens with it.
        if (latched && gesture == Gesture.TAP) {
            unlatch()
            effects.fired(gesture, GestureAction.Drag)
            return
        }
        once(now, gesture, bindings.actionFor(gesture))
    }

    /** A long-press drag, two-finger drag, pinch or rotate began. */
    fun begin(now: Long, gesture: Gesture) {
        tick(now)
        gliding = false
        fingerSpeed = 0f
        val action = bindings.actionFor(gesture)
        when (action) {
            GestureAction.None -> Unit
            GestureAction.Drag -> if (mouse(gesture, action)) {
                latched = false
                held = held or TouchpadEngine.BUTTON_LEFT
                sync()
                effects.fired(gesture, action)
            }
            GestureAction.Scroll -> if (mouse(gesture, action)) {
                scrolled = false
                velV = 0f
                velH = 0f
                lastScrollAt = now
            }
            GestureAction.Zoom -> if (mouse(gesture, action)) {
                zooming = true
                zoomAcc = 0f
                effects.zoom(true)
            }
            // Anything that happens once is done as the movement begins.
            else -> once(now, gesture, action)
        }
    }

    /** Movement of a gesture that began; see [GestureRecognizer.Output.change]. */
    fun change(now: Long, gesture: Gesture, dx: Float, dy: Float, amount: Float, dtMs: Float) {
        if (!bindings.mouse) return
        val dt = dtMs.coerceAtLeast(1f)
        when (bindings.actionFor(gesture)) {
            GestureAction.Drag -> if (gesture.kind == GestureKind.MOTION) pointerMotion(dx, dy, dt)
            GestureAction.Scroll -> if (gesture.kind == GestureKind.MOTION) {
                scrollBy(now, dx, dy, dt)
            } else {
                // A pinch or a turn scrolls up and down: opening or clockwise is down.
                scrollBy(now, 0f, -lengthOf(gesture, amount), dt)
            }
            GestureAction.Zoom -> if (zooming) {
                // Opening the fingers, turning clockwise or dragging up zooms in.
                zoomAcc += if (gesture.kind == GestureKind.MOTION) -dy else lengthOf(gesture, amount)
                while (zoomAcc >= TouchpadEngine.PINCH_STEP_DP) {
                    effects.scroll(TouchpadEngine.NOTCH, 0f, false)
                    zoomAcc -= TouchpadEngine.PINCH_STEP_DP
                }
                while (zoomAcc <= -TouchpadEngine.PINCH_STEP_DP) {
                    effects.scroll(-TouchpadEngine.NOTCH, 0f, false)
                    zoomAcc += TouchpadEngine.PINCH_STEP_DP
                }
            }
            else -> Unit
        }
    }

    fun end(now: Long, gesture: Gesture) {
        when (bindings.actionFor(gesture)) {
            GestureAction.Drag -> if (held != 0) {
                // With drag lock the button stays down until the next tap.
                if (bindings.dragLock) latched = true else unlatch()
            }
            GestureAction.Scroll -> startGlide(now)
            GestureAction.Zoom -> endZoom()
            else -> Unit
        }
    }

    /** Pointer mode: one finger moved by ([dx], [dy]) dp. */
    fun pointer(now: Long, dx: Float, dy: Float, dtMs: Float) {
        gliding = false
        if (!bindings.mouse) return
        pointerMotion(dx, dy, dtMs.coerceAtLeast(1f))
    }

    /** The touches were taken away or the screen is left: everything held is let go. */
    fun reset() {
        steps.clear()
        pulse = 0
        held = 0
        latched = false
        gliding = false
        scrolled = false
        endZoom()
        sync()
    }

    /** The PC went away and let go of everything itself: only forget. */
    fun forget() {
        steps.clear()
        pulse = 0
        held = 0
        latched = false
        gliding = false
        scrolled = false
        zooming = false
        sent = 0
    }

    // endregion

    private fun once(now: Long, gesture: Gesture, action: GestureAction) {
        when (action) {
            GestureAction.None, GestureAction.Scroll, GestureAction.Zoom -> return
            GestureAction.LeftClick -> if (!click(now, gesture, action, TouchpadEngine.BUTTON_LEFT, 1)) return
            GestureAction.RightClick -> if (!click(now, gesture, action, TouchpadEngine.BUTTON_RIGHT, 1)) return
            GestureAction.MiddleClick -> if (!click(now, gesture, action, TouchpadEngine.BUTTON_MIDDLE, 1)) return
            GestureAction.DoubleClick -> if (!click(now, gesture, action, TouchpadEngine.BUTTON_LEFT, 2)) return
            GestureAction.Drag -> {
                // Once: the left button is latched, and let go by doing it again or by a tap.
                if (!mouse(gesture, action)) return
                if (latched) {
                    unlatch()
                } else {
                    latched = true
                    held = held or TouchpadEngine.BUTTON_LEFT
                    sync()
                }
            }
            GestureAction.Back ->
                if (bindings.mouse) click(now, gesture, action, BUTTON_BACK, 1) else effects.keys(BACK_KEYS)
            GestureAction.Forward ->
                if (bindings.mouse) click(now, gesture, action, BUTTON_FORWARD, 1) else effects.keys(FORWARD_KEYS)
            is GestureAction.Keys -> effects.keys(action.text)
            is GestureAction.MacroButton -> effects.macro(action.label)
            GestureAction.Keyboard, GestureAction.Menu, GestureAction.ToggleTouch, GestureAction.TogglePen ->
                effects.local(action)
            else -> effects.keys(GestureAction.fixedKeys(action) ?: return)
        }
        effects.fired(gesture, action)
    }

    private fun mouse(gesture: Gesture, action: GestureAction): Boolean {
        if (bindings.mouse) return true
        effects.unavailable(gesture, action)
        return false
    }

    /** [count] presses of [bit], each let go [CLICK_MS] later. */
    private fun click(now: Long, gesture: Gesture, action: GestureAction, bit: Int, count: Int): Boolean {
        if (!mouse(gesture, action)) return false
        // A click still in progress is finished first.
        steps.clear()
        if (pulse != 0) {
            pulse = 0
            sync()
        }
        var at = now
        for (index in 0 until count) {
            if (index == 0) {
                pulse = bit
                sync()
            } else {
                steps.addLast(Step(at, bit))
            }
            at += CLICK_MS
            steps.addLast(Step(at, 0))
            at += CLICK_GAP_MS
        }
        return true
    }

    private fun unlatch() {
        latched = false
        held = 0
        sync()
    }

    private fun sync() {
        val mask = held or pulse
        if (mask == sent) return
        sent = mask
        effects.buttons(mask)
    }

    private fun pointerMotion(dx: Float, dy: Float, dt: Float) {
        if (dx == 0f && dy == 0f) return
        val speed = hypot(dx, dy) / dt * 1000f
        fingerSpeed = if (fingerSpeed == 0f) speed else (fingerSpeed + speed) / 2f
        val k = PointerCurve.COUNTS_PER_DP * bindings.speed * PointerCurve.gain(bindings.accel, fingerSpeed)
        effects.move(dx * k, dy * k)
    }

    /** A pinch's change in dp, or a turn's degrees as the dp that zoom or scroll as much. */
    private fun lengthOf(gesture: Gesture, amount: Float): Float =
        if (gesture == Gesture.ROTATE) amount * DP_PER_DEGREE else amount

    private fun scrollBy(now: Long, dxDp: Float, dyDp: Float, dt: Float) {
        val unit = TouchpadEngine.NOTCH / TouchpadEngine.NOTCH_DP * bindings.scrollSpeed
        val sign = if (bindings.naturalScroll) 1f else -1f
        val v = dyDp * unit * sign
        val h = -dxDp * unit * sign
        if (v == 0f && h == 0f) return
        effects.scroll(v, h, true)
        velV = (velV + v / dt) / 2f
        velH = (velH + h / dt) / 2f
        lastScrollAt = now
        scrolled = true
    }

    /** Fingers that were still scrolling when they left carry on for a while. */
    private fun startGlide(now: Long) {
        val was = scrolled
        scrolled = false
        if (!was || bindings.inertiaMs <= 0f || now - lastScrollAt > GLIDE_STALE_MS) return
        val speed = hypot(velV, velH)
        if (speed < GLIDE_START) return
        val limit = if (speed > GLIDE_MAX) GLIDE_MAX / speed else 1f
        glideV = velV * limit
        glideH = velH * limit
        glideAt = now
        gliding = true
    }

    private fun endZoom() {
        if (!zooming) return
        zooming = false
        effects.zoom(false)
    }

    /** Runs what depends on time alone. Safe to call at any time, also with an older [now]. */
    fun tick(now: Long) {
        while (true) {
            val step = steps.firstOrNull() ?: break
            if (step.at > now) break
            steps.removeFirst()
            pulse = step.mask
            sync()
        }
        if (gliding) {
            val dt = (now - glideAt).toFloat()
            if (dt > 0f) {
                // Speed falls off exponentially; this is the distance covered meanwhile.
                val tau = bindings.inertiaMs.coerceAtLeast(1f)
                val keep = exp(-dt / tau)
                val reach = tau * (1f - keep)
                effects.scroll(glideV * reach, glideH * reach, true)
                glideV *= keep
                glideH *= keep
                glideAt = now
                if (hypot(glideV, glideH) < GLIDE_STOP || bindings.inertiaMs <= 0f) gliding = false
            }
        }
    }

    companion object {
        const val BUTTON_BACK = 8
        const val BUTTON_FORWARD = 16

        /** How long a click is held, and the pause before the second click of a double-click. */
        const val CLICK_MS = 16L
        const val CLICK_GAP_MS = 60L

        /** What back and forward play on a PC that takes no mouse input. */
        const val BACK_KEYS = "Alt+Left"
        const val FORWARD_KEYS = "Alt+Right"

        /** A turn of 15 degrees zooms one step, as 36 dp of pinch does. */
        const val DP_PER_DEGREE = TouchpadEngine.PINCH_STEP_DP / 15f

        // The glide, in wheel units per millisecond; the Touchpad's values.
        private const val GLIDE_START = 0.3f
        private const val GLIDE_STOP = 0.05f
        private const val GLIDE_MAX = 12f
        private const val GLIDE_STALE_MS = 100L
    }
}
