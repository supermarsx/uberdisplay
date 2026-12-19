package com.supermarsx.uberdisplay.input.gestures

import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.hypot

/**
 * Names what the fingers on the Second screen are doing: taps, long presses, drags, pinches,
 * turns, swipes, edge swipes and holds. No Android types: positions are in dp on the touch
 * surface, times in milliseconds on one clock, and results go to [Output].
 *
 * One sequence runs from the first finger down until the last one lifts. In Pointer mode
 * ([GestureConfig.pointer]) everything belongs to the device. In Direct touch the contacts
 * are held back while a claimed gesture is still possible and handed over with
 * [Output.release] as soon as none is; from then on the sequence is touch and nothing more
 * is reported for it.
 *
 * Call [tick] at [deadline]: that is how a long press arms while the finger rests, how a tap
 * that waited for a second one is delivered and how held-back contacts are let go on time.
 */
class GestureRecognizer(private val out: Output) {
    interface Output {
        /** A gesture that happens once. */
        fun gesture(now: Long, gesture: Gesture)

        /** A long-press drag, two-finger drag, pinch or rotate began. */
        fun begin(now: Long, gesture: Gesture)

        /**
         * Movement since the last report. Drags give [dx] and [dy] in dp; a pinch gives the
         * change of finger distance in dp as [amount], a rotate the turn in degrees
         * (clockwise positive). [dtMs] is the time the movement took.
         */
        fun change(now: Long, gesture: Gesture, dx: Float, dy: Float, amount: Float, dtMs: Float)

        fun end(now: Long, gesture: Gesture)

        /** Pointer mode: one finger moved. */
        fun pointer(now: Long, dx: Float, dy: Float, dtMs: Float)

        /** Fingers rest at ([x], [y]) towards a long press or hold that is due at [fireAt]. */
        fun hold(x: Float, y: Float, startAt: Long, fireAt: Long)

        /** The long press is ready: lifting now makes it, moving starts the long-press drag. */
        fun holdArmed(now: Long)

        /** The wait is over, one way or the other. */
        fun holdEnd()

        /** Direct touch: this sequence is not a device gesture; send the contacts as touch. */
        fun release()
    }

    /** One finger contact in a move sample. [major] is the larger axis of the contact. */
    class Point(val id: Int, val x: Float, val y: Float, val major: Float)

    var config = GestureConfig()

    /** The size of the touch surface, for the edges. */
    var width = 0f
    var height = 0f

    private class Touch(var x: Float, var y: Float) {
        var startX = x
        var startY = y
    }

    private enum class State {
        IDLE,

        /** One finger, nothing decided. */
        ONE,

        /** One finger travelling in from an edge, not yet far enough. */
        EDGE,

        /** One finger has rested for the long-press time. */
        ARMED,
        LONG_DRAG,

        /** Pointer mode: one finger moving the pointer. */
        POINTER,

        /** Two fingers, nothing decided. */
        TWO,
        TWO_DRAG,
        PINCH,
        ROTATE,

        /** Three or four fingers, nothing decided. */
        MULTI,

        /** Some fingers of a possible multi-finger tap have lifted. */
        LIFTING,

        /** Over for the device: nothing more until every finger has lifted. */
        DONE,

        /** Handed over as touch. */
        RELEASED
    }

    private val touches = LinkedHashMap<Int, Touch>()
    private val ignored = HashSet<Int>()

    private var state = State.IDLE
    private var seqStart = 0L
    private var lastLanding = 0L
    private var multiSince = 0L
    private var maxFingers = 0
    private var moved = false
    private var holdShown = false
    private var edge: Gesture? = null
    private var edgeX = 0f
    private var edgeY = 0f

    // Centroid, finger distance and finger angle: where the group started, and the last sample.
    private var baseCx = 0f
    private var baseCy = 0f
    private var baseSpread = 0f
    private var baseAngle = 0f
    private var lastCx = 0f
    private var lastCy = 0f
    private var lastSpread = 0f
    private var lastAngle = 0f
    private var lastMoveAt = 0L

    /** When the tap that is waiting for a second one was made. */
    private var pendingTapAt = NEVER
    private var pendingTapX = 0f
    private var pendingTapY = 0f

    /** This sequence began as the possible second tap of a double-tap. */
    private var second = false

    /** True while the contacts of this sequence have been handed over as touch. */
    val released: Boolean get() = state == State.RELEASED

    /** True while fingers are down in a sequence the device still holds or owns. */
    val holding: Boolean get() = state != State.IDLE && state != State.RELEASED

    /** How many fingers are down, palms not counted. */
    val fingers: Int get() = touches.size

    /** True for a contact left out as a palm. */
    fun ignores(id: Int): Boolean = id in ignored

    /** True where a touch would start an edge swipe that has an action. */
    fun edgeCandidate(x: Float, y: Float): Boolean = edgesAt(x, y).isNotEmpty()

    /** When [tick] has to be called next, on the clock of the times passed in; null for never. */
    val deadline: Long?
        get() {
            var at = Long.MAX_VALUE
            if (pendingTapAt != NEVER && touches.isEmpty()) at = minOf(at, pendingTapAt + config.doubleTapMs)
            if (state == State.ONE && !moved && holdClaimed()) at = minOf(at, seqStart + config.longPressMs)
            if (state == State.MULTI && threeHoldPossible()) at = minOf(at, multiSince + config.longPressMs)
            if (!config.pointer && undecided()) {
                val until = possibleUntil()
                if (until != Long.MAX_VALUE) at = minOf(at, if (until == Long.MIN_VALUE) 0L else until + 1)
            }
            return if (at == Long.MAX_VALUE) null else at
        }

    // region events

    fun down(now: Long, id: Int, x: Float, y: Float, major: Float) {
        tick(now)
        if (isPalm(major)) {
            ignored.add(id)
            // A palm landing during a touch means the hand is resting, not tapping.
            if (touches.isNotEmpty()) moved = true
            return
        }
        val first = touches.isEmpty()
        touches[id] = Touch(x, y)
        if (first) {
            begin(now, x, y)
        } else if (state != State.DONE && state != State.RELEASED) {
            lastLanding = now
            grow(now)
        }
        checkRelease(now)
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
            if (touches.isEmpty()) allUp(now) else shrink(now)
            return
        }
        if (touches.isEmpty()) return

        val cx = centroidX()
        val cy = centroidY()
        val spread = spread()
        val angle = angle()
        val dt = (now - lastMoveAt).coerceIn(1L, 100L).toFloat()
        val wasMoved = moved
        if (!moved && touches.values.any { hypot(it.x - it.startX, it.y - it.startY) > config.tapSlopDp }) {
            moved = true
        }
        when (state) {
            State.ONE -> if (moved) {
                endHold()
                spendSecond(now)
                val touch = touches.values.first()
                edge = inwardEdge(touch)
                if (edge != null) {
                    state = State.EDGE
                    edgeX = touch.startX
                    edgeY = touch.startY
                    edgeTravel(now, touch)
                } else {
                    startPointer(now)
                }
            }
            State.EDGE -> edgeTravel(now, touches.values.first())
            State.ARMED -> if (moved) {
                endHold()
                if (Gesture.LONG_PRESS_DRAG in config.claimed) {
                    state = State.LONG_DRAG
                    out.begin(now, Gesture.LONG_PRESS_DRAG)
                } else {
                    startPointer(now)
                }
            }
            State.LONG_DRAG -> {
                val dx = cx - lastCx
                val dy = cy - lastCy
                if (dx != 0f || dy != 0f) out.change(now, Gesture.LONG_PRESS_DRAG, dx, dy, 0f, dt)
            }
            State.POINTER -> {
                val dx = cx - lastCx
                val dy = cy - lastCy
                if (dx != 0f || dy != 0f) out.pointer(now, dx, dy, dt)
            }
            State.TWO -> {
                if (moved && !wasMoved) endHold()
                decideTwo(now, cx, cy, spread, angle)
            }
            State.TWO_DRAG -> {
                val dx = cx - lastCx
                val dy = cy - lastCy
                if (dx != 0f || dy != 0f) out.change(now, Gesture.TWO_DRAG, dx, dy, 0f, dt)
            }
            State.PINCH -> {
                val amount = spread - lastSpread
                if (amount != 0f) out.change(now, Gesture.PINCH, 0f, 0f, amount, dt)
            }
            State.ROTATE -> {
                val amount = turn(angle, lastAngle)
                if (amount != 0f) out.change(now, Gesture.ROTATE, 0f, 0f, amount, dt)
            }
            State.MULTI -> {
                if (moved) endHold()
                val dx = cx - baseCx
                val dy = cy - baseCy
                if (hypot(dx, dy) >= config.swipeDp) {
                    moved = true
                    val swipes = if (touches.size >= 4) Gesture.SWIPES4 else Gesture.SWIPES3
                    val swipe = if (abs(dy) >= abs(dx)) {
                        if (dy < 0) swipes[0] else swipes[1]
                    } else {
                        if (dx < 0) swipes[2] else swipes[3]
                    }
                    state = State.DONE
                    classify(now, swipe)
                }
            }
            State.IDLE, State.LIFTING, State.DONE, State.RELEASED -> Unit
        }
        lastCx = cx
        lastCy = cy
        lastSpread = spread
        lastAngle = angle
        lastMoveAt = now
        checkRelease(now)
    }

    fun up(now: Long, id: Int) {
        tick(now)
        if (ignored.remove(id)) return
        if (touches.remove(id) == null) return
        if (touches.isEmpty()) allUp(now) else shrink(now)
    }

    /** The system took the touches away: nothing in progress counts. */
    fun cancel(now: Long) {
        endActive(now)
        endHold()
        touches.clear()
        ignored.clear()
        pendingTapAt = NEVER
        second = false
        state = State.IDLE
    }

    /** Forgets everything, for when the screen is left or the PC is gone. */
    fun reset() = cancel(0L)

    /** Runs what depends on time alone. Safe to call at any time. */
    fun tick(now: Long) {
        if (pendingTapAt != NEVER && touches.isEmpty() && now - pendingTapAt >= config.doubleTapMs) {
            pendingTapAt = NEVER
            classify(now, Gesture.TAP)
        }
        if (state == State.ONE && !moved && holdClaimed() && now - seqStart >= config.longPressMs) {
            state = State.ARMED
            spendSecond(now)
            out.holdArmed(now)
        }
        if (state == State.MULTI && threeHoldPossible() && now - multiSince >= config.longPressMs) {
            endHold()
            state = State.DONE
            out.gesture(now, Gesture.THREE_HOLD)
        }
        checkRelease(now)
    }

    // endregion

    // region sequence

    private fun begin(now: Long, x: Float, y: Float) {
        seqStart = now
        lastLanding = now
        maxFingers = 1
        moved = false
        edge = null
        state = State.ONE
        rebase(now)
        second = false
        if (pendingTapAt != NEVER) {
            val near = hypot(x - pendingTapX, y - pendingTapY) <= config.tapSlopDp * 2f
            if (near && now - pendingTapAt <= config.doubleTapMs) {
                second = true
            } else {
                // Somewhere else: the first tap stands on its own.
                pendingTapAt = NEVER
                classify(now, Gesture.TAP)
                // In Pointer mode nothing is released, so the new touch carries on.
                if (state != State.ONE) return
            }
        }
        if (holdClaimed()) showHold(x, y, now)
    }

    /** Another finger landed. */
    private fun grow(now: Long) {
        endHold()
        maxFingers = maxOf(maxFingers, touches.size)
        when (state) {
            State.ONE, State.ARMED, State.POINTER, State.TWO, State.MULTI -> {
                spendSecond(now)
                if (state == State.RELEASED) return
                rebase(now)
                when (touches.size) {
                    2 -> state = State.TWO
                    3, 4 -> {
                        state = State.MULTI
                        multiSince = now
                        if (threeHoldPossible()) showHold(baseCx, baseCy, now)
                    }
                    else -> if (config.pointer) state = State.DONE else release()
                }
            }
            else -> {
                // A finger joining a gesture in progress, or a tap already lifting, ends it.
                endActive(now)
                state = State.DONE
            }
        }
    }

    /** A finger lifted and others are still down. */
    private fun shrink(now: Long) {
        endHold()
        when (state) {
            State.TWO, State.MULTI, State.LIFTING -> state = State.LIFTING
            State.DONE, State.RELEASED -> Unit
            else -> {
                endActive(now)
                state = State.DONE
            }
        }
    }

    private fun allUp(now: Long) {
        val was = state
        endActive(now)
        endHold()
        state = State.IDLE
        val quick = !moved && now - seqStart <= config.tapMs
        when (was) {
            State.ONE -> if (quick) tap(now) else {
                spendSecond(now)
                // Too slow for a tap and too short for a long press: Windows gets it as it was.
                if (!config.pointer) release()
            }
            State.EDGE -> if (!config.pointer) release()
            State.ARMED -> classify(now, Gesture.LONG_PRESS)
            State.TWO, State.MULTI, State.LIFTING -> if (quick) {
                when (maxFingers) {
                    2 -> classify(now, Gesture.TWO_TAP, handBack = false)
                    3 -> classify(now, Gesture.THREE_TAP, handBack = false)
                }
            }
            else -> Unit
        }
        state = State.IDLE
    }

    private fun tap(now: Long) {
        val touchX = lastCx
        val touchY = lastCy
        when {
            second -> {
                second = false
                pendingTapAt = NEVER
                classify(now, Gesture.DOUBLE_TAP)
            }
            Gesture.DOUBLE_TAP in config.claimed -> {
                pendingTapAt = now
                pendingTapX = touchX
                pendingTapY = touchY
            }
            else -> classify(now, Gesture.TAP)
        }
    }

    /**
     * The touch that might have been a second tap became something else: the first tap is
     * delivered now.
     */
    private fun spendSecond(now: Long) {
        if (!second) return
        second = false
        pendingTapAt = NEVER
        val keep = state
        classify(now, Gesture.TAP)
        if (state != State.RELEASED) state = keep
    }

    /**
     * The sequence turned out to be [gesture]: reported when the device acts on it. Otherwise,
     * in Direct touch, the contacts are handed over, unless [handBack] is false because some
     * of them have already lifted and what is left would arrive as a different touch.
     */
    private fun classify(now: Long, gesture: Gesture, handBack: Boolean = true) {
        if (gesture in config.claimed) {
            out.gesture(now, gesture)
        } else if (!config.pointer && handBack) {
            release()
        }
    }

    private fun release() {
        endHold()
        state = State.RELEASED
        out.release()
    }

    private fun startPointer(now: Long) {
        if (config.pointer) {
            state = State.POINTER
            rebase(now)
        } else {
            release()
        }
    }

    private fun endActive(now: Long) {
        val gesture = when (state) {
            State.LONG_DRAG -> Gesture.LONG_PRESS_DRAG
            State.TWO_DRAG -> Gesture.TWO_DRAG
            State.PINCH -> Gesture.PINCH
            State.ROTATE -> Gesture.ROTATE
            else -> return
        }
        state = State.DONE
        out.end(now, gesture)
    }

    private fun showHold(x: Float, y: Float, now: Long) {
        holdShown = true
        out.hold(x, y, now, now + config.longPressMs)
    }

    private fun endHold() {
        if (!holdShown) return
        holdShown = false
        out.holdEnd()
    }

    private fun rebase(now: Long) {
        for (touch in touches.values) {
            touch.startX = touch.x
            touch.startY = touch.y
        }
        baseCx = centroidX()
        baseCy = centroidY()
        baseSpread = spread()
        baseAngle = angle()
        lastCx = baseCx
        lastCy = baseCy
        lastSpread = baseSpread
        lastAngle = baseAngle
        lastMoveAt = now
    }

    // endregion

    // region two fingers

    /**
     * Two fingers that travel together drag, two that move apart or together pinch, two that
     * turn about their middle rotate. The largest of the three measures decides, once it is
     * past its own threshold. In Pointer mode only the kinds that have an action compete; in
     * Direct touch all three do, and one the device does not act on is handed to Windows.
     */
    private fun decideTwo(now: Long, cx: Float, cy: Float, spread: Float, angle: Float) {
        val shift = hypot(cx - baseCx, cy - baseCy)
        val change = abs(spread - baseSpread)
        val degrees = abs(turn(angle, baseAngle))
        // How far each finger travelled around the middle.
        val arc = Math.toRadians(degrees.toDouble()).toFloat() * spread / 2f
        val pinchOn = competes(Gesture.PINCH)
        val rotateOn = competes(Gesture.ROTATE)
        val dragOn = competes(Gesture.TWO_DRAG)

        val gesture = when {
            pinchOn && change >= config.pinchSlopDp && change > shift * DOMINANT && (!rotateOn || change >= arc) ->
                Gesture.PINCH
            rotateOn && degrees >= config.rotateSlopDeg && arc > shift * DOMINANT && (!pinchOn || arc > change) ->
                Gesture.ROTATE
            dragOn && shift >= config.scrollSlopDp -> {
                val rival = maxOf(if (pinchOn) change else 0f, if (rotateOn) arc else 0f)
                if (shift >= rival || shift >= config.scrollSlopDp * 3f) Gesture.TWO_DRAG else null
            }
            else -> null
        } ?: return

        moved = true
        endHold()
        spendSecond(now)
        if (state == State.RELEASED) return
        if (gesture in config.claimed) {
            state = when (gesture) {
                Gesture.PINCH -> State.PINCH
                Gesture.ROTATE -> State.ROTATE
                else -> State.TWO_DRAG
            }
            out.begin(now, gesture)
        } else {
            release()
        }
    }

    private fun competes(gesture: Gesture): Boolean = !config.pointer || gesture in config.claimed

    // endregion

    // region edges

    private fun edgesAt(x: Float, y: Float): List<Gesture> {
        if (width <= 0f || height <= 0f) return emptyList()
        val zone = config.edgeDp
        val out = ArrayList<Gesture>(2)
        if (x < zone && Gesture.EDGE_LEFT in config.claimed) out.add(Gesture.EDGE_LEFT)
        if (x >= width - zone && Gesture.EDGE_RIGHT in config.claimed) out.add(Gesture.EDGE_RIGHT)
        if (y < zone && Gesture.EDGE_TOP in config.claimed) out.add(Gesture.EDGE_TOP)
        if (y >= height - zone && Gesture.EDGE_BOTTOM in config.claimed) out.add(Gesture.EDGE_BOTTOM)
        return out
    }

    /** The edge this finger started at and is travelling away from, if any. */
    private fun inwardEdge(touch: Touch): Gesture? {
        val dx = touch.x - touch.startX
        val dy = touch.y - touch.startY
        for (candidate in edgesAt(touch.startX, touch.startY)) {
            val inward = when (candidate) {
                Gesture.EDGE_LEFT -> dx > 0 && abs(dx) >= abs(dy)
                Gesture.EDGE_RIGHT -> dx < 0 && abs(dx) >= abs(dy)
                Gesture.EDGE_TOP -> dy > 0 && abs(dy) > abs(dx)
                else -> dy < 0 && abs(dy) > abs(dx)
            }
            if (inward) return candidate
        }
        return null
    }

    private fun edgeTravel(now: Long, touch: Touch) {
        val from = edge ?: return
        val travel = when (from) {
            Gesture.EDGE_LEFT -> touch.x - edgeX
            Gesture.EDGE_RIGHT -> edgeX - touch.x
            Gesture.EDGE_TOP -> touch.y - edgeY
            else -> edgeY - touch.y
        }
        if (travel >= config.swipeDp) {
            state = State.DONE
            out.gesture(now, from)
        }
    }

    // endregion

    // region Direct touch: when to stop holding contacts back

    private fun undecided(): Boolean = state == State.ONE || state == State.TWO || state == State.MULTI

    private fun checkRelease(now: Long) {
        if (config.pointer || !undecided()) return
        if (now > possibleUntil()) release()
    }

    /**
     * Until when the fingers that are down can still turn into a gesture the device acts on:
     * [Long.MAX_VALUE] for as long as they stay as they are, [Long.MIN_VALUE] for not at all.
     */
    private fun possibleUntil(): Long {
        val claimed = config.claimed
        var until = Long.MIN_VALUE
        val gatherBy = lastLanding + config.gatherMs
        val tapBy = seqStart + config.tapMs
        when (state) {
            State.ONE -> {
                if (holdClaimed()) until = Long.MAX_VALUE
                val touch = touches.values.firstOrNull()
                if (touch != null && edgesAt(touch.startX, touch.startY).isNotEmpty()) until = Long.MAX_VALUE
                if (claimed.any { it in TWO_FINGER || it in THREE_FINGER || it in Gesture.SWIPES4 }) {
                    until = maxOf(until, gatherBy)
                }
            }
            State.TWO -> {
                if (!moved && Gesture.TWO_TAP in claimed) until = maxOf(until, tapBy)
                if (claimed.any { it in TWO_MOVING }) until = Long.MAX_VALUE
                if (!moved && claimed.any { it in THREE_FINGER || it in Gesture.SWIPES4 }) {
                    until = maxOf(until, gatherBy)
                }
            }
            State.MULTI -> {
                val four = touches.size >= 4
                if (!four && !moved && Gesture.THREE_TAP in claimed) until = maxOf(until, tapBy)
                if (threeHoldPossible()) until = Long.MAX_VALUE
                val swipes = if (four) Gesture.SWIPES4 else Gesture.SWIPES3
                if (claimed.any { it in swipes }) until = Long.MAX_VALUE
                if (!four && !moved && claimed.any { it in Gesture.SWIPES4 }) until = maxOf(until, gatherBy)
            }
            else -> until = Long.MAX_VALUE
        }
        return until
    }

    // endregion

    private fun holdClaimed(): Boolean =
        Gesture.LONG_PRESS in config.claimed || Gesture.LONG_PRESS_DRAG in config.claimed

    private fun threeHoldPossible(): Boolean =
        state == State.MULTI && touches.size == 3 && !moved && Gesture.THREE_HOLD in config.claimed

    private fun isPalm(major: Float): Boolean = config.palm && major > config.palmMajorDp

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

    /** Direction from the first finger to the second, in degrees; 0 with fewer. */
    private fun angle(): Float {
        if (touches.size < 2) return 0f
        val iterator = touches.values.iterator()
        val a = iterator.next()
        val b = iterator.next()
        return Math.toDegrees(atan2((b.y - a.y).toDouble(), (b.x - a.x).toDouble())).toFloat()
    }

    companion object {
        /** A pinch or a turn moves the fingers at least this much more than they travel together. */
        private const val DOMINANT = 1.5f

        private const val NEVER = Long.MIN_VALUE

        private val TWO_MOVING = setOf(Gesture.TWO_DRAG, Gesture.PINCH, Gesture.ROTATE)
        private val TWO_FINGER = TWO_MOVING + Gesture.TWO_TAP
        private val THREE_FINGER = Gesture.SWIPES3 + Gesture.THREE_TAP + Gesture.THREE_HOLD

        /** The turn from [from] to [to] in degrees, the short way round. */
        fun turn(to: Float, from: Float): Float {
            var delta = (to - from) % 360f
            if (delta > 180f) delta -= 360f
            if (delta < -180f) delta += 360f
            return delta
        }
    }
}
