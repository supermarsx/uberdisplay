package com.supermarsx.uberdisplay.ui

import kotlin.math.abs

/**
 * Decides when the Menu button of a session screen is fully shown, faded or hidden.
 * Time is passed in (milliseconds from any steady clock), so there are no Android types
 * here and the whole thing is unit-tested.
 *
 * The button only goes idle while the PC's picture is showing, the menu is closed and the
 * button is not being moved, and then only after [delayMs] without it being used.
 */
class MenuButtonAutoHide(mode: Mode = Mode.FADE, delayMs: Long = 3000L) {
    enum class Mode {
        /** Always fully shown. */
        NEVER,

        /** Goes translucent when idle; still works as a button. */
        FADE,

        /** Disappears when idle; a reveal gesture brings it back. */
        HIDE;

        companion object {
            fun of(value: String?): Mode = when (value) {
                "never" -> NEVER
                "hide" -> HIDE
                else -> FADE
            }
        }
    }

    enum class Look { SHOWN, FADED, HIDDEN }

    var mode: Mode = mode
        private set
    var delayMs: Long = delayMs.coerceAtLeast(0L)
        private set

    var menuOpen = false
        private set
    var dragging = false
        private set
    var picture = false
        private set

    private var activeAt = 0L
    private var idle = false

    /** What the button looks like right now. Call [tick] first to bring it up to date. */
    val look: Look
        get() = when {
            !idle || held() -> Look.SHOWN
            mode == Mode.HIDE -> Look.HIDDEN
            else -> Look.FADED
        }

    private fun held(): Boolean = mode == Mode.NEVER || menuOpen || dragging || !picture

    /** New settings count as use: the button shows and the wait starts again. */
    fun configure(mode: Mode, delayMs: Long, now: Long) {
        this.mode = mode
        this.delayMs = delayMs.coerceAtLeast(0L)
        wake(now)
    }

    /** The button was used or asked for: show it and start the wait again. */
    fun wake(now: Long) {
        idle = false
        activeAt = now
    }

    fun setMenuOpen(open: Boolean, now: Long) {
        if (menuOpen == open) return
        menuOpen = open
        wake(now)
    }

    fun setDragging(value: Boolean, now: Long) {
        if (dragging == value) return
        dragging = value
        wake(now)
    }

    /** Whether the PC's picture is on screen. Without it there is nothing to keep clear. */
    fun setPicture(showing: Boolean, now: Long) {
        if (picture == showing) return
        picture = showing
        wake(now)
    }

    /**
     * A press landed on the button. Returns true when the button was hidden, in which case
     * the press only brings it back and must not open the menu.
     */
    fun press(now: Long): Boolean {
        tick(now)
        val wasHidden = look == Look.HIDDEN
        wake(now)
        return wasHidden
    }

    /** Moves to idle once the wait is over. Returns the look afterwards. */
    fun tick(now: Long): Look {
        if (!idle && !held() && now - activeAt >= delayMs) idle = true
        return look
    }

    /** When [tick] should next be called, or null while nothing is waiting to happen. */
    fun deadline(): Long? = if (idle || held()) null else activeAt + delayMs

    /** The button's opacity, 0 to 1, with [idlePercent] used while faded. */
    fun opacity(idlePercent: Int): Float = when (look) {
        Look.SHOWN -> SHOWN_OPACITY
        Look.FADED -> (idlePercent.coerceIn(0, 100) / 100f).coerceAtMost(SHOWN_OPACITY)
        Look.HIDDEN -> 0f
    }

    companion object {
        /** Slightly see-through even when in use, so the picture under it stays readable. */
        const val SHOWN_OPACITY = 0.9f
    }
}

/**
 * Recognises the gestures that bring a faded or hidden Menu button back while watching the
 * finger touches of the session screen pass by. It only observes: the touches still go to
 * the PC. Coordinates are pixels in the session screen; no Android types.
 */
class MenuButtonReveal(
    private val tapMs: Long,
    private val tapSlop: Float,
    private val swipeMs: Long
) {
    /** What a finished gesture was. */
    class Stroke(
        val fingers: Int,
        val durationMs: Long,
        val moved: Boolean,
        val startX: Float,
        val startY: Float,
        val endX: Float,
        val endY: Float
    )

    private var active = false
    private var startAt = 0L
    private var startX = 0f
    private var startY = 0f
    private var lastX = 0f
    private var lastY = 0f
    private var fingers = 0
    private var moved = false

    fun down(x: Float, y: Float, now: Long) {
        active = true
        startAt = now
        startX = x
        startY = y
        lastX = x
        lastY = y
        fingers = 1
        moved = false
    }

    /** Another finger landed; [count] is how many are down now. */
    fun pointerDown(count: Int) {
        if (active) fingers = maxOf(fingers, count)
    }

    /** The first finger is now at ([x], [y]). */
    fun move(x: Float, y: Float) {
        if (!active) return
        lastX = x
        lastY = y
        if (abs(x - startX) > tapSlop || abs(y - startY) > tapSlop) moved = true
    }

    fun cancel() {
        active = false
    }

    /** The last finger lifted. Returns the stroke, or null when none was being followed. */
    fun up(x: Float, y: Float, now: Long): Stroke? {
        if (!active) return null
        move(x, y)
        active = false
        return Stroke(fingers, now - startAt, moved, startX, startY, lastX, lastY)
    }

    /** A quick tap with exactly three fingers that stayed in place. */
    fun isThreeFingerTap(stroke: Stroke): Boolean =
        stroke.fingers == 3 && !stroke.moved && stroke.durationMs < tapMs

    /** A quick one-finger stroke; whether it came in from the button's edge is the geometry's call. */
    fun isQuickSwipe(stroke: Stroke): Boolean =
        stroke.fingers == 1 && stroke.moved && stroke.durationMs < swipeMs
}
