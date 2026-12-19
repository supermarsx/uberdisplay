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
 * a scroll glides on after the fingers lift, a locked drag lets go when its time is up and a
 * drag at the edge of the surface keeps the pointer moving.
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

        /** A drag holds a button, has it locked with no finger down, or neither any more. */
        fun drag(state: Drag) = Unit
    }

    /** What a drag is doing to a mouse button, for the mark on screen. */
    enum class Drag { NONE, HELD, LOCKED }

    var bindings = GestureBindings()

    private class Step(val at: Long, val mask: Int)

    /** Presses and releases still to come, for clicks. */
    private val steps = ArrayDeque<Step>()
    private var pulse = 0

    /** Buttons held by a drag in progress or a latched drag. */
    private var held = 0
    private var latched = false
    private var lockAt = 0L
    private var sent = 0
    private var dragSent = Drag.NONE

    /** The click of a tap is being kept down for the touch that followed it. */
    private var suspended = false

    // The pointer keeps moving while a held button's finger is at the edge of the surface.
    private var pushX = 0f
    private var pushY = 0f
    private var pushAt = 0L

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

    /** True while [tick] has to run every frame: a scroll is gliding or a drag is at the edge. */
    val busy: Boolean get() = gliding || pushing

    private val pushing: Boolean get() = held != 0 && bindings.edgePush && (pushX != 0f || pushY != 0f)

    /** When [tick] has to be called next, for a click or a locked drag's time limit; null for never. */
    val deadline: Long?
        get() {
            val step = steps.firstOrNull()?.at
            val lock = if (latched && bindings.dragLockMs > 0) lockAt + bindings.dragLockMs else null
            return if (step != null && lock != null) minOf(step, lock) else step ?: lock
        }

    /** True while a drag holds a button, with a finger down or locked. */
    val holding: Boolean get() = held != 0

    /** The button state last reported. */
    val buttons: Int get() = sent

    /** True while a button is latched by a drag with no finger down. */
    val dragLatched: Boolean get() = latched

    // region gestures

    /** A gesture that happens once. */
    fun gesture(now: Long, gesture: Gesture) {
        tick(now)
        gliding = false
        // A tap ends a latched drag; nothing else happens with it.
        if (latched && gesture in Gesture.ONE_TAPS) {
            unlatch()
            effects.fired(gesture, GestureAction.Drag)
            return
        }
        once(now, gesture, bindings.actionFor(gesture))
    }

    /** A drag, pinch or rotate began. */
    fun begin(now: Long, gesture: Gesture) {
        tick(now)
        gliding = false
        fingerSpeed = 0f
        val action = bindings.actionFor(gesture)
        when (action) {
            GestureAction.None -> letGo()
            GestureAction.Drag, GestureAction.DragRight -> if (mouse(gesture, action)) {
                val bit = dragBit(action)
                if (suspended && pulse == bit) {
                    // Tap-and-a-half: the button of the tap never came up and now drags.
                    suspended = false
                    pulse = 0
                } else {
                    letGo()
                }
                latched = false
                held = held or bit
                sync()
                effects.fired(gesture, action)
            }
            GestureAction.Scroll -> if (mouse(gesture, action)) {
                letGo()
                scrollBegin(now)
            }
            GestureAction.Zoom -> if (mouse(gesture, action)) {
                letGo()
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
            GestureAction.Drag, GestureAction.DragRight -> if (gesture.kind == GestureKind.MOTION) {
                lockAt = now
                pointerMotion(dx, dy, dt)
            }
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
            GestureAction.Drag, GestureAction.DragRight -> if (held != 0) {
                edge(0f, 0f)
                // With drag lock the button stays down until the next tap, or its time is up.
                if (bindings.dragLock) {
                    latched = true
                    lockAt = now
                    sync()
                } else {
                    unlatch()
                }
            }
            GestureAction.Scroll -> startGlide(now)
            GestureAction.Zoom -> endZoom()
            else -> Unit
        }
    }

    /** Pointer mode: one finger moved by ([dx], [dy]) dp. */
    fun pointer(now: Long, dx: Float, dy: Float, dtMs: Float) {
        gliding = false
        letGo()
        if (!bindings.mouse) return
        lockAt = now
        pointerMotion(dx, dy, dtMs.coerceAtLeast(1f))
    }

    /**
     * A touch landed that may carry a tap on as a drag ([GestureRecognizer.Output.follow]):
     * while [active], the tap's button stays down instead of coming up when its time is over.
     */
    fun follow(now: Long, active: Boolean) {
        tick(now)
        if (active) {
            // Only the last press of a click is kept, when nothing but its release is left.
            if (pulse != 0 && holdingOn && steps.size == 1) {
                suspended = true
                steps.clear()
            }
        } else {
            letGo()
        }
    }

    /**
     * Where the finger of a held button is on a surface of [width] by [height] dp. Within
     * [EDGE_PUSH_DP] of an edge the pointer keeps moving that way, so a drag does not end
     * where the surface does. Call with every move; a size of 0 switches it off.
     */
    fun edgeAt(now: Long, x: Float, y: Float, width: Float, height: Float) {
        if (width <= 0f || height <= 0f) return edge(0f, 0f)
        val dx = if (x <= EDGE_PUSH_DP) -1f else if (x >= width - EDGE_PUSH_DP) 1f else 0f
        val dy = if (y <= EDGE_PUSH_DP) -1f else if (y >= height - EDGE_PUSH_DP) 1f else 0f
        if (!pushing) pushAt = now
        edge(dx, dy)
    }

    /** The direction the pointer keeps moving in while a button is held; 0, 0 for none. */
    fun edge(dx: Float, dy: Float) {
        pushX = dx
        pushY = dy
    }

    /** Scrolling that is not a gesture's: the scroll strip of the Touchpad. */
    fun scrollBegin(now: Long) {
        gliding = false
        scrolled = false
        velV = 0f
        velH = 0f
        lastScrollAt = now
    }

    fun scrollMove(now: Long, dxDp: Float, dyDp: Float, dtMs: Float) = scrollBy(now, dxDp, dyDp, dtMs.coerceAtLeast(1f))

    fun scrollEnd(now: Long) = startGlide(now)

    /** A touch landed: what was gliding stops. */
    fun touch() {
        gliding = false
    }

    /** The touches were taken away or the screen is left: everything held is let go. */
    fun reset() {
        steps.clear()
        pulse = 0
        held = 0
        latched = false
        suspended = false
        holdingOn = false
        edge(0f, 0f)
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
        suspended = false
        holdingOn = false
        edge(0f, 0f)
        gliding = false
        scrolled = false
        zooming = false
        sent = 0
        reportDrag()
    }

    // endregion

    private fun once(now: Long, gesture: Gesture, action: GestureAction) {
        when (action) {
            GestureAction.None, GestureAction.Scroll, GestureAction.Zoom -> return
            GestureAction.LeftClick -> if (!click(now, gesture, action, TouchpadEngine.BUTTON_LEFT, 1)) return
            GestureAction.RightClick -> if (!click(now, gesture, action, TouchpadEngine.BUTTON_RIGHT, 1)) return
            GestureAction.MiddleClick -> if (!click(now, gesture, action, TouchpadEngine.BUTTON_MIDDLE, 1)) return
            // Taps that are reported one by one: the clicks before this one have been made.
            GestureAction.DoubleClick -> {
                val count = if (bindings.chained && gesture == Gesture.DOUBLE_TAP) 1 else 2
                if (!click(now, gesture, action, TouchpadEngine.BUTTON_LEFT, count)) return
            }
            GestureAction.TripleClick -> {
                val count = if (bindings.chained && gesture == Gesture.TRIPLE_TAP) 1 else 3
                if (!click(now, gesture, action, TouchpadEngine.BUTTON_LEFT, count)) return
            }
            GestureAction.Drag, GestureAction.DragRight -> {
                // Once: the button is latched, and let go by doing it again or by a tap.
                if (!mouse(gesture, action)) return
                letGo()
                if (latched) {
                    unlatch()
                } else {
                    latched = true
                    lockAt = now
                    held = held or dragBit(action)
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

    private fun dragBit(action: GestureAction): Int = when (action) {
        GestureAction.Drag -> TouchpadEngine.BUTTON_LEFT
        GestureAction.DragRight -> TouchpadEngine.BUTTON_RIGHT
        else -> 0
    }

    /**
     * How long the last press of a click on [gesture] stays down. A tap whose tap-and-a-half
     * drags with the same button keeps it down for [GestureBindings.tapHoldMs], so that the
     * drag carries on with one press instead of a click followed by a press, which the PC
     * would read as a double-click.
     */
    private fun holdFor(gesture: Gesture, bit: Int): Long {
        val drag = when {
            gesture in Gesture.ONE_TAPS && bindings.chained -> Gesture.TAP_DRAG
            gesture == Gesture.TWO_TAP -> Gesture.TWO_TAP_DRAG
            else -> return CLICK_MS
        }
        return if (dragBit(bindings.actionFor(drag)) == bit) maxOf(bindings.tapHoldMs, CLICK_MS) else CLICK_MS
    }

    /** [count] presses of [bit], each let go [CLICK_MS] later. */
    private fun click(now: Long, gesture: Gesture, action: GestureAction, bit: Int, count: Int): Boolean {
        if (!mouse(gesture, action)) return false
        // A click still in progress is finished first.
        letGo()
        var at = now
        for (index in 0 until count) {
            if (index == 0) {
                pulse = bit
                sync()
            } else {
                steps.addLast(Step(at, bit))
            }
            val last = index == count - 1
            val hold = if (last) holdFor(gesture, bit) else CLICK_MS
            holdingOn = last && hold > CLICK_MS
            at += hold
            steps.addLast(Step(at, 0))
            at += CLICK_GAP_MS
        }
        return true
    }

    /** True while the press in progress is one that a following touch may keep down. */
    private var holdingOn = false

    /** Ends a click in progress at once, also one kept down for a following touch. */
    private fun letGo() {
        suspended = false
        holdingOn = false
        if (steps.isEmpty() && pulse == 0) return
        steps.clear()
        if (pulse != 0) {
            pulse = 0
            sync()
        }
    }

    private fun unlatch() {
        latched = false
        held = 0
        edge(0f, 0f)
        sync()
    }

    private fun sync() {
        val mask = held or pulse
        if (mask != sent) {
            sent = mask
            effects.buttons(mask)
        }
        reportDrag()
    }

    private fun reportDrag() {
        val state = when {
            held == 0 -> Drag.NONE
            latched -> Drag.LOCKED
            else -> Drag.HELD
        }
        if (state == dragSent) return
        dragSent = state
        effects.drag(state)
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
        val h = if (bindings.scrollHorizontal) -dxDp * unit * sign else 0f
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
            if (steps.isEmpty()) holdingOn = false
            sync()
        }
        if (latched && bindings.dragLockMs > 0 && now - lockAt >= bindings.dragLockMs) unlatch()
        if (pushing) {
            val dt = (now - pushAt).coerceIn(0L, 100L).toFloat()
            pushAt = now
            if (dt > 0f && bindings.mouse) {
                val k = EDGE_PUSH_DP_PER_S * dt / 1000f * PointerCurve.COUNTS_PER_DP * bindings.speed
                effects.move(pushX * k, pushY * k)
            }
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
        /** How close to the edge of the surface a held button's finger keeps the pointer moving. */
        const val EDGE_PUSH_DP = 12f

        /** How fast it moves then, as finger travel per second. */
        const val EDGE_PUSH_DP_PER_S = 320f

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
