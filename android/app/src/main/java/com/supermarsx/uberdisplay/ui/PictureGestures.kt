package com.supermarsx.uberdisplay.ui

import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import kotlin.math.abs
import kotlin.math.hypot

/**
 * "Local zoom": while [enabled], two fingers put down together pinch and drag the picture on
 * this device instead of going to the PC. Everything else is passed on untouched: the pen,
 * a single finger, and a second finger that joins a touch the PC already has.
 *
 * To tell the two apart without the PC seeing a stray tap, a finger's first contact is held
 * back for a moment. It is passed on, late but unchanged, as soon as the finger moves, lifts
 * or the moment is over; it is dropped when a second finger lands first.
 *
 * While not [enabled] nothing is held back and every event goes straight through.
 */
class PictureGestures(private val view: View, private val listener: Listener) {
    interface Listener {
        /**
         * Two fingers moved: [factor] is the change of their distance (1 = none), [dx] and
         * [dy] the movement of the point between them, which is at [focusX], [focusY].
         */
        fun onPictureGesture(focusX: Float, focusY: Float, factor: Float, dx: Float, dy: Float)
    }

    var enabled = false

    private enum class State { IDLE, HOLDING, LOCAL, FORWARDING }

    private var state = State.IDLE

    /** Read-only, for the touch feedback marks: a first contact is held back, not yet decided. */
    val pending: Boolean get() = state == State.HOLDING
    private var held: MotionEvent? = null
    private var forward: ((MotionEvent) -> Boolean)? = null
    private val slop = ViewConfiguration.get(view.context).scaledTouchSlop
    private val release = Runnable { releaseHeld() }

    private var baseline = false
    private var lastSpan = 0f
    private var lastX = 0f
    private var lastY = 0f

    /** Every touch event of the surface comes through here; [forward] sends one on to the PC. */
    fun handle(event: MotionEvent, forward: (MotionEvent) -> Boolean): Boolean {
        val action = event.actionMasked
        val ends = action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL
        if (action == MotionEvent.ACTION_DOWN) {
            dropHeld()
            if (!enabled || hasStylus(event)) {
                state = State.FORWARDING
                return forward(event)
            }
            held = MotionEvent.obtain(event)
            this.forward = forward
            state = State.HOLDING
            view.postDelayed(release, HOLD_MS)
            return true
        }
        when (state) {
            State.HOLDING -> {
                if (action == MotionEvent.ACTION_POINTER_DOWN && !hasStylus(event)) {
                    // A second finger before anything was sent: this gesture stays here.
                    dropHeld()
                    state = State.LOCAL
                    baseline = false
                    return true
                }
                val start = held
                if (action == MotionEvent.ACTION_MOVE && start != null &&
                    abs(event.x - start.x) <= slop && abs(event.y - start.y) <= slop
                ) {
                    return true
                }
                releaseHeld()
                val handled = forward(event)
                if (ends) state = State.IDLE
                return handled
            }
            State.LOCAL -> {
                when (action) {
                    MotionEvent.ACTION_MOVE -> pinch(event)
                    // The set of fingers changed: measure afresh from the next move.
                    else -> baseline = false
                }
                if (ends) state = State.IDLE
                return true
            }
            else -> {
                val handled = forward(event)
                if (ends) state = State.IDLE
                return handled
            }
        }
    }

    /** Forgets a gesture in progress; call when the screen stops. */
    fun reset() {
        dropHeld()
        state = State.IDLE
        baseline = false
    }

    private fun pinch(event: MotionEvent) {
        val two = event.pointerCount >= 2
        val x = if (two) (event.getX(0) + event.getX(1)) / 2f else event.getX(0)
        val y = if (two) (event.getY(0) + event.getY(1)) / 2f else event.getY(0)
        val span = if (two) hypot(event.getX(0) - event.getX(1), event.getY(0) - event.getY(1)) else 0f
        if (baseline) {
            val factor = if (two && lastSpan > MIN_SPAN && span > MIN_SPAN) span / lastSpan else 1f
            listener.onPictureGesture(x, y, factor, x - lastX, y - lastY)
        }
        baseline = true
        lastSpan = span
        lastX = x
        lastY = y
    }

    /** Sends the held-back first contact on, late but unchanged. */
    private fun releaseHeld() {
        view.removeCallbacks(release)
        val event = held ?: return
        held = null
        if (state == State.HOLDING) state = State.FORWARDING
        forward?.invoke(event)
        event.recycle()
    }

    private fun dropHeld() {
        view.removeCallbacks(release)
        held?.recycle()
        held = null
    }

    private fun hasStylus(event: MotionEvent): Boolean {
        for (i in 0 until event.pointerCount) {
            val tool = event.getToolType(i)
            if (tool == MotionEvent.TOOL_TYPE_STYLUS || tool == MotionEvent.TOOL_TYPE_ERASER) return true
        }
        return false
    }

    companion object {
        /** How long a first contact waits for a second finger. */
        private const val HOLD_MS = 90L
        private const val MIN_SPAN = 24f
    }
}
