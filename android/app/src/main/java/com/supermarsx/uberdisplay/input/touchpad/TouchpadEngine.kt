package com.supermarsx.uberdisplay.input.touchpad

import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.hypot

/**
 * Turns finger and pen samples on the Touchpad surface into pointer motion, wheel movement,
 * button states and swipe actions. No Android types: positions are in dp, times in
 * milliseconds on one clock, and results go to [Output].
 *
 * Taps follow the usual touchpad rules. A one-finger tap presses the left button at once and
 * holds it for a moment: a second touch inside that time drags (or, lifted again quickly,
 * makes a double-click), otherwise the button is let go when the time is up. Call [tick]
 * while [busy] so those times, and the glide after a scroll, run without touch events.
 */
class TouchpadEngine(private val out: Output) {
    interface Output {
        /** Pointer motion in counts, already scaled by speed and acceleration. */
        fun move(dx: Float, dy: Float)

        /** Wheel movement, 120 per notch; positive [v] is away from the user, positive [h] right. */
        fun scroll(v: Float, h: Float, precise: Boolean)

        /** The full button state changed. */
        fun buttons(mask: Int)

        /** A button was pressed here (tap, strip or pen): the moment for a haptic tick. */
        fun click()

        /** A pinch began or ended; wheel movement in between is a zoom. */
        fun zoom(active: Boolean)

        /** Three or four fingers travelled far enough in one direction. */
        fun swipe(fingers: Int, direction: Direction)
    }

    enum class Direction { UP, DOWN, LEFT, RIGHT }

    /** One finger contact in a move sample. [major] is the larger axis of the contact. */
    class Point(val id: Int, val x: Float, val y: Float, val major: Float)

    var config = TouchpadConfig()
    var layout = PadLayout()

    private class Touch(var x: Float, var y: Float) {
        var startX = x
        var startY = y
    }

    private enum class Mode { IDLE, PENDING, MOVE, EDGE, TWO, SCROLL, PINCH, SWIPE, DONE }

    private enum class Tap { IDLE, HELD, DRAG_PENDING, DRAGGING, LOCKED, LOCKED_TOUCH }

    private val touches = LinkedHashMap<Int, Touch>()
    private val stripTouches = HashMap<Int, Int>()
    private val ignored = HashSet<Int>()

    private var mode = Mode.IDLE
    private var gestureStart = 0L
    private var pendingSince = 0L
    private var maxFingers = 0
    private var moved = false

    // Centroid and finger spread: where the current finger group started, and the last sample.
    private var baseCx = 0f
    private var baseCy = 0f
    private var baseSpread = 0f
    private var lastCx = 0f
    private var lastCy = 0f
    private var lastSpread = 0f
    private var lastMoveAt = 0L
    private var fingerSpeed = 0f

    private var pinchAcc = 0f
    private var zooming = false

    // Scrolling and the glide after it, in wheel units per millisecond.
    private var scrolled = false
    private var lastScrollAt = 0L
    private var velV = 0f
    private var velH = 0f
    private var gliding = false
    private var glideV = 0f
    private var glideH = 0f
    private var glideAt = 0L

    // Buttons: the strip, the tap machine, a short right or middle click, and the pen.
    private var stripButtons = 0
    private var tap = Tap.IDLE
    private var tapDeadline = 0L
    private var tapButton = 0
    private var pulse = 0
    private var pulseDeadline = 0L
    private var penButtons = 0
    private var sentButtons = 0

    private var penNear = false
    private var penX = 0f
    private var penY = 0f
    private var penLeftAt = NEVER

    /** True while [tick] has work to do without any touch: a held tap, a click, a glide. */
    val busy: Boolean get() = gliding || tap == Tap.HELD || pulse != 0

    /** The button state last reported. */
    val buttons: Int get() = sentButtons

    /** True while a drag is locked on with no finger down. */
    val dragLocked: Boolean get() = tap == Tap.LOCKED || tap == Tap.LOCKED_TOUCH

    // region fingers

    fun down(now: Long, id: Int, x: Float, y: Float, major: Float) {
        tick(now)
        val zone = layout.zoneAt(x, y)
        if (zone.button != 0) {
            stripTouches[id] = zone.button
            stripButtons = stripButtons or zone.button
            out.click()
            sync()
            return
        }
        if (penBlocks(now) || isPalm(major)) {
            ignored.add(id)
            // A palm landing during a tap means the hand is resting, not tapping.
            if (touches.isNotEmpty()) moved = true
            return
        }
        gliding = false
        val first = touches.isEmpty()
        touches[id] = Touch(x, y)
        if (first) {
            beginGesture(now, zone)
        } else {
            maxFingers = maxOf(maxFingers, touches.size)
            regroup(now)
        }
    }

    fun move(now: Long, points: List<Point>) {
        tick(now)
        var dropped = false
        for (point in points) {
            val touch = touches[point.id] ?: continue
            if (isPalm(point.major)) {
                // A contact that grows into a palm is taken out for the rest of its life.
                touches.remove(point.id)
                ignored.add(point.id)
                moved = true
                dropped = true
                continue
            }
            touch.x = point.x
            touch.y = point.y
        }
        if (dropped) {
            if (touches.isEmpty()) endGesture(now) else regroup(now)
            return
        }
        if (touches.isEmpty()) return

        val cx = centroidX()
        val cy = centroidY()
        val spread = spread()
        val dt = (now - lastMoveAt).coerceIn(1L, 100L).toFloat()
        if (!moved && touches.values.any { hypot(it.x - it.startX, it.y - it.startY) > config.tapSlopDp }) {
            moved = true
        }
        when (mode) {
            Mode.PENDING -> {
                val touch = touches.values.first()
                val far = hypot(touch.x - touch.startX, touch.y - touch.startY) > config.tapSlopDp
                // Past the slop it is a movement; held past the tap time, even a small one is.
                if (far || now - pendingSince > config.tapMs) {
                    mode = Mode.MOVE
                    if (tap == Tap.DRAG_PENDING) tap = Tap.DRAGGING
                    fingerSpeed = 0f
                }
            }
            Mode.MOVE -> {
                val dx = cx - lastCx
                val dy = cy - lastCy
                if (dx != 0f || dy != 0f) {
                    val speed = hypot(dx, dy) / dt * 1000f
                    fingerSpeed = if (fingerSpeed == 0f) speed else (fingerSpeed + speed) / 2f
                    val k = PointerCurve.COUNTS_PER_DP * config.speed * PointerCurve.gain(config.accel, fingerSpeed)
                    out.move(dx * k, dy * k)
                }
            }
            Mode.EDGE -> {
                if (scrolled) {
                    scrollBy(now, 0f, cy - lastCy, dt, vertical = true)
                } else if (abs(cy - baseCy) > config.scrollSlopDp) {
                    scrolled = true
                    moved = true
                    resetScrollSpeed(now)
                }
            }
            Mode.TWO -> decideTwo(now, cx, cy, spread)
            Mode.SCROLL -> scrollBy(now, cx - lastCx, cy - lastCy, dt, vertical = false)
            Mode.PINCH -> {
                pinchAcc += spread - lastSpread
                while (pinchAcc >= PINCH_STEP_DP) {
                    out.scroll(NOTCH, 0f, false)
                    pinchAcc -= PINCH_STEP_DP
                }
                while (pinchAcc <= -PINCH_STEP_DP) {
                    out.scroll(-NOTCH, 0f, false)
                    pinchAcc += PINCH_STEP_DP
                }
            }
            Mode.SWIPE -> {
                val dx = cx - baseCx
                val dy = cy - baseCy
                if (hypot(dx, dy) >= config.swipeDp) {
                    moved = true
                    mode = Mode.DONE
                    val direction = if (abs(dy) >= abs(dx)) {
                        if (dy < 0) Direction.UP else Direction.DOWN
                    } else {
                        if (dx < 0) Direction.LEFT else Direction.RIGHT
                    }
                    out.swipe(touches.size, direction)
                }
            }
            Mode.IDLE, Mode.DONE -> Unit
        }
        lastCx = cx
        lastCy = cy
        lastSpread = spread
        lastMoveAt = now
    }

    fun up(now: Long, id: Int) {
        tick(now)
        val bit = stripTouches.remove(id)
        if (bit != null) {
            if (stripTouches.values.none { it == bit }) stripButtons = stripButtons and bit.inv()
            sync()
            return
        }
        if (ignored.remove(id)) return
        if (touches.remove(id) == null) return
        if (touches.isEmpty()) endGesture(now) else regroup(now)
    }

    /** The system took the touches away: nothing in progress counts, everything is let go. */
    fun cancel(now: Long) {
        tick(now)
        dropFingers()
        ignored.clear()
        stripTouches.clear()
        stripButtons = 0
        pulse = 0
        sync()
    }

    private fun beginGesture(now: Long, zone: PadLayout.Zone) {
        gestureStart = now
        pendingSince = now
        maxFingers = 1
        moved = false
        scrolled = false
        mode = if (zone == PadLayout.Zone.SCROLL) Mode.EDGE else Mode.PENDING
        rebase(now)
        when (tap) {
            Tap.HELD -> if (config.tapDrag && mode == Mode.PENDING) tap = Tap.DRAG_PENDING else releaseTap()
            Tap.LOCKED -> tap = Tap.LOCKED_TOUCH
            else -> Unit
        }
    }

    /** The number of fingers changed: start measuring again and pick the mode for the count. */
    private fun regroup(now: Long) {
        endZoom()
        rebase(now)
        pendingSince = now
        // A second finger means the touch after a tap was not the start of a drag.
        if (tap == Tap.DRAG_PENDING && touches.size > 1) releaseTap()
        val dragging = tap == Tap.DRAGGING || tap == Tap.LOCKED_TOUCH
        mode = when {
            mode == Mode.DONE -> Mode.DONE
            // A drag carries on with however many fingers are down.
            dragging && touches.size > 1 -> Mode.MOVE
            touches.size == 1 -> Mode.PENDING
            touches.size == 2 -> Mode.TWO
            touches.size <= 4 -> Mode.SWIPE
            else -> Mode.DONE
        }
    }

    private fun rebase(now: Long) {
        for (touch in touches.values) {
            touch.startX = touch.x
            touch.startY = touch.y
        }
        baseCx = centroidX()
        baseCy = centroidY()
        baseSpread = spread()
        lastCx = baseCx
        lastCy = baseCy
        lastSpread = baseSpread
        lastMoveAt = now
        fingerSpeed = 0f
    }

    /**
     * Two fingers that travel together scroll; two that move apart or together pinch. The
     * larger of the two measures decides, once it is past its slop.
     */
    private fun decideTwo(now: Long, cx: Float, cy: Float, spread: Float) {
        val shift = hypot(cx - baseCx, cy - baseCy)
        val change = abs(spread - baseSpread)
        if (config.pinchZoom && change >= config.pinchSlopDp && change > shift * PINCH_RATIO) {
            mode = Mode.PINCH
            moved = true
            pinchAcc = 0f
            zooming = true
            out.zoom(true)
        } else if (config.scroll && shift >= config.scrollSlopDp &&
            (!config.pinchZoom || shift >= change || shift >= config.scrollSlopDp * 3)
        ) {
            mode = Mode.SCROLL
            moved = true
            scrolled = true
            resetScrollSpeed(now)
        }
    }

    private fun resetScrollSpeed(now: Long) {
        velV = 0f
        velH = 0f
        lastScrollAt = now
    }

    private fun scrollBy(now: Long, dxDp: Float, dyDp: Float, dt: Float, vertical: Boolean) {
        val unit = NOTCH / NOTCH_DP * config.scrollSpeed
        val sign = if (config.naturalScroll) 1f else -1f
        val v = dyDp * unit * sign
        val h = if (!vertical && config.scrollHorizontal) -dxDp * unit * sign else 0f
        if (v == 0f && h == 0f) return
        out.scroll(v, h, true)
        velV = (velV + v / dt) / 2f
        velH = (velH + h / dt) / 2f
        lastScrollAt = now
    }

    private fun endGesture(now: Long) {
        val was = mode
        endZoom()
        mode = Mode.IDLE
        val quick = !moved && was != Mode.DONE && was != Mode.EDGE && now - gestureStart <= config.tapMs

        // Fingers that were still scrolling when they left carry on for a while.
        val couldGlide = was == Mode.SCROLL || was == Mode.EDGE || was == Mode.PENDING
        if (scrolled && couldGlide && config.inertiaMs > 0f && now - lastScrollAt <= GLIDE_STALE_MS) {
            val speed = hypot(velV, velH)
            if (speed >= GLIDE_START) {
                val limit = if (speed > GLIDE_MAX) GLIDE_MAX / speed else 1f
                glideV = velV * limit
                glideH = velH * limit
                glideAt = now
                gliding = true
            }
        }
        scrolled = false

        when (tap) {
            Tap.DRAG_PENDING -> {
                releaseTap()
                // Tap, tap: the second click of a double-click.
                if (quick && maxFingers == 1) pressTap(now)
            }
            Tap.DRAGGING -> if (config.dragLock) tap = Tap.LOCKED else releaseTap()
            // A tap ends a locked drag; anything else leaves it on.
            Tap.LOCKED_TOUCH -> if (quick) releaseTap() else tap = Tap.LOCKED
            else -> if (quick) {
                when (maxFingers) {
                    1 -> if (config.tapClick) pressTap(now)
                    2 -> if (config.twoFingerTap) click(now, BUTTON_RIGHT)
                    3 -> if (config.threeFingerTap) click(now, BUTTON_MIDDLE)
                }
            }
        }
    }

    private fun dropFingers() {
        endZoom()
        touches.clear()
        mode = Mode.IDLE
        scrolled = false
        gliding = false
        if (tap != Tap.IDLE) releaseTap()
    }

    private fun endZoom() {
        if (!zooming) return
        zooming = false
        out.zoom(false)
    }

    private fun isPalm(major: Float): Boolean = config.palmSize && major > config.palmMajorDp

    /**
     * True while fingers are to be ignored because the pen is near or has just left, for the
     * fingers the view hands to the gesture recogniser instead of this engine.
     */
    fun fingersBlocked(now: Long): Boolean = penBlocks(now)

    private fun penBlocks(now: Long): Boolean =
        config.palmPen && (penNear || (penLeftAt != NEVER && now - penLeftAt < config.palmPenMs))

    private fun centroidX(): Float = touches.values.sumOf { it.x.toDouble() }.toFloat() / touches.size

    private fun centroidY(): Float = touches.values.sumOf { it.y.toDouble() }.toFloat() / touches.size

    /** Distance between the first two fingers; 0 with fewer. */
    private fun spread(): Float {
        if (touches.size < 2) return 0f
        val iterator = touches.values.iterator()
        val a = iterator.next()
        val b = iterator.next()
        return hypot(a.x - b.x, a.y - b.y)
    }

    // endregion

    // region buttons

    private fun pressTap(now: Long) {
        tapButton = BUTTON_LEFT
        tap = Tap.HELD
        tapDeadline = now + if (config.tapDrag) config.dragWindowMs else CLICK_MS
        out.click()
        sync()
    }

    private fun releaseTap() {
        tapButton = 0
        tap = Tap.IDLE
        sync()
    }

    /** A press that lets go by itself: the right and middle clicks of multi-finger taps. */
    private fun click(now: Long, bit: Int) {
        if (pulse != 0) {
            pulse = 0
            sync()
        }
        pulse = bit
        pulseDeadline = now + CLICK_MS
        out.click()
        sync()
    }

    private fun sync() {
        val mask = stripButtons or tapButton or pulse or penButtons
        if (mask == sentButtons) return
        sentButtons = mask
        out.buttons(mask)
    }

    // endregion

    /**
     * The pen as a pointer: it moves the pointer while it hovers or touches, the tip is the
     * left button and [side] the right one. [near] is false once it has left the screen.
     * Pen movement is not accelerated.
     */
    fun pen(now: Long, x: Float, y: Float, near: Boolean, tip: Boolean, side: Boolean) {
        tick(now)
        if (!near) {
            if (penNear) {
                penNear = false
                penLeftAt = now
            }
            setPenButtons(0)
            return
        }
        if (!penNear) {
            penNear = true
            // The hand holding the pen is on the glass: what the fingers were doing ends.
            if (config.palmPen && touches.isNotEmpty()) {
                ignored.addAll(touches.keys)
                dropFingers()
            }
            gliding = false
        } else {
            val dx = x - penX
            val dy = y - penY
            if (dx != 0f || dy != 0f) {
                val k = PointerCurve.COUNTS_PER_DP * config.speed
                out.move(dx * k, dy * k)
            }
        }
        penX = x
        penY = y
        setPenButtons((if (tip) BUTTON_LEFT else 0) or (if (side) BUTTON_RIGHT else 0))
    }

    private fun setPenButtons(mask: Int) {
        if (mask == penButtons) return
        if (mask and penButtons.inv() != 0) out.click()
        penButtons = mask
        sync()
    }

    /** Runs what depends on time alone. Safe to call at any time, also with an older [now]. */
    fun tick(now: Long) {
        if (tap == Tap.HELD && now >= tapDeadline) releaseTap()
        if (pulse != 0 && now >= pulseDeadline) {
            pulse = 0
            sync()
        }
        if (gliding) {
            val dt = (now - glideAt).toFloat()
            if (dt > 0f) {
                // Speed falls off exponentially; this is the distance covered meanwhile.
                val tau = config.inertiaMs.coerceAtLeast(1f)
                val keep = exp(-dt / tau)
                val reach = tau * (1f - keep)
                out.scroll(glideV * reach, glideH * reach, true)
                glideV *= keep
                glideH *= keep
                glideAt = now
                if (hypot(glideV, glideH) < GLIDE_STOP || config.inertiaMs <= 0f) gliding = false
            }
        }
    }

    /** Lets go of everything, for when the screen is left or the PC is gone. */
    fun reset() {
        dropFingers()
        ignored.clear()
        stripTouches.clear()
        stripButtons = 0
        pulse = 0
        penButtons = 0
        penNear = false
        penLeftAt = NEVER
        sync()
    }

    companion object {
        const val BUTTON_LEFT = 1
        const val BUTTON_RIGHT = 2
        const val BUTTON_MIDDLE = 4

        /** Wheel units of one notch. */
        const val NOTCH = 120f

        /** Finger travel that scrolls one notch at scroll speed 100 %. */
        const val NOTCH_DP = 40f

        /** Change of finger spread that zooms one step. */
        const val PINCH_STEP_DP = 36f

        /** How long a click made by a tap is held when nothing waits for a drag. */
        const val CLICK_MS = 12L

        /** A pinch changes the spread at least this much faster than the fingers travel. */
        private const val PINCH_RATIO = 1.5f

        // The glide, in wheel units per millisecond.
        private const val GLIDE_START = 0.3f
        private const val GLIDE_STOP = 0.05f
        private const val GLIDE_MAX = 12f

        /** Fingers that rested this long before lifting had stopped scrolling. */
        private const val GLIDE_STALE_MS = 100L

        private const val NEVER = Long.MIN_VALUE
    }
}
