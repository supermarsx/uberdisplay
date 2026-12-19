package com.supermarsx.uberdisplay.input.gestures

import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.hypot

/**
 * Names what the fingers on the Second screen or the Touchpad are doing: single, double and
 * triple taps, long presses, drags, pinches, turns, swipes, edge swipes and holds. No Android types: positions are in dp on the touch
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

        /** A drag, pinch or rotate began. */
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

        /**
         * A touch landed so soon after a tap that it may carry on as a drag (tap-and-a-half):
         * [active] until it either does, which [begin] says first, or turns out not to.
         */
        fun follow(now: Long, active: Boolean) = Unit
    }

    /** One finger contact in a move sample. [major] is the larger axis of the contact. */
    open class Point(val id: Int, val x: Float, val y: Float, val major: Float)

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

        /** Tap-and-a-half, with one finger and with two. */
        TAP_DRAG,
        TWO_TAP_DRAG,
        THREE_DRAG,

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

    /** When the two fingers that are down landed as a pair. */
    private var pairSince = 0L

    // The taps so far that the next one may add to: how many fingers, how many taps, when and where.
    private var chainFingers = 0
    private var chainCount = 0
    private var chainAt = 0L
    private var chainX = 0f
    private var chainY = 0f

    /** The taps of the chain have not been reported yet: they wait for the next one. */
    private var chainPending = false

    /** This sequence began soon enough after the chain to add to it. */
    private var cont = false

    /** ...and soon enough to carry on as a drag. */
    private var canDrag = false
    private var following = false

    /** True while the contacts of this sequence have been handed over as touch. */
    val released: Boolean get() = state == State.RELEASED

    /** True while fingers are down in a sequence the device still holds or owns. */
    val holding: Boolean get() = state != State.IDLE && state != State.RELEASED

    /** How many fingers are down, palms not counted. */
    val fingers: Int get() = touches.size

    /** True while one finger moves the pointer or fingers drag: the pointer follows [x], [y]. */
    val moving: Boolean get() = state == State.POINTER || state in DRAGS

    /** The middle of the fingers at the last sample. */
    val x: Float get() = lastCx
    val y: Float get() = lastCy

    /** True for a contact left out as a palm. */
    fun ignores(id: Int): Boolean = id in ignored

    /** True where a touch would start an edge swipe that has an action. */
    fun edgeCandidate(x: Float, y: Float): Boolean = edgesAt(x, y).isNotEmpty()

    /** When [tick] has to be called next, on the clock of the times passed in; null for never. */
    val deadline: Long?
        get() {
            var at = Long.MAX_VALUE
            if (chainFingers != 0 && chainPending && touches.isEmpty()) at = minOf(at, chainAt + config.doubleTapMs)
            if (dragDue()) {
                at = minOf(at, seqStart + config.tapMs + 1)
            } else if (state == State.ONE && !moved && holdClaimed()) {
                at = minOf(at, seqStart + config.longPressMs)
            }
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
        checkFollow(now)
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
            checkFollow(now)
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
            State.ONE -> {
                val touch = touches.values.first()
                val travel = hypot(touch.x - touch.startX, touch.y - touch.startY)
                // A resting finger with nothing to wait for moves the pointer by any amount.
                val rested = config.pointer && !holdClaimed() && !oneDrag() && now - seqStart > config.tapMs &&
                    travel > 0f
                if (travel > config.moveSlopDp || rested) {
                    moved = true
                    endHold()
                    if (oneDrag()) {
                        startDrag(now, Gesture.TAP_DRAG)
                    } else {
                        breakChain(now)
                        edge = if (state == State.ONE) inwardEdge(touch) else null
                        if (state != State.ONE) {
                            // Handed over as touch while the waiting tap was delivered.
                        } else if (edge != null) {
                            state = State.EDGE
                            edgeX = touch.startX
                            edgeY = touch.startY
                            edgeTravel(now, touch)
                        } else {
                            startPointer(now)
                        }
                    }
                }
            }
            State.EDGE -> edgeTravel(now, touches.values.first())
            State.ARMED -> if (moved) {
                endHold()
                if (Gesture.LONG_PRESS_DRAG in config.claimed) {
                    startDrag(now, Gesture.LONG_PRESS_DRAG)
                } else {
                    startPointer(now)
                }
            }
            State.LONG_DRAG, State.TAP_DRAG, State.TWO_TAP_DRAG, State.THREE_DRAG -> {
                val dx = cx - lastCx
                val dy = cy - lastCy
                if (dx != 0f || dy != 0f) out.change(now, active() ?: return, dx, dy, 0f, dt)
            }
            State.POINTER -> {
                val dx = cx - lastCx
                val dy = cy - lastCy
                if (dx != 0f || dy != 0f) out.pointer(now, dx, dy, dt)
            }
            State.TWO -> {
                if (moved && !wasMoved) endHold()
                if (twoDrag()) {
                    if (moved || hypot(cx - baseCx, cy - baseCy) >= config.scrollSlopDp) {
                        startDrag(now, Gesture.TWO_TAP_DRAG)
                    }
                } else {
                    decideTwo(now, cx, cy, spread, angle)
                }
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
                if (touches.size == 3 && Gesture.THREE_DRAG in config.claimed) {
                    if (hypot(dx, dy) >= config.scrollSlopDp) {
                        breakChain(now)
                        startDrag(now, Gesture.THREE_DRAG)
                    }
                } else if (hypot(dx, dy) >= config.swipeDp) {
                    moved = true
                    endHold()
                    breakChain(now)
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
            State.LIFTING -> if (config.pointer && touches.size == 1 && (moved || now - seqStart > config.tapMs)) {
                // No tap any more: the finger that is left moves the pointer.
                breakChain(now)
                moved = true
                state = State.POINTER
            }
            State.IDLE, State.DONE, State.RELEASED -> Unit
        }
        lastCx = cx
        lastCy = cy
        lastSpread = spread
        lastAngle = angle
        lastMoveAt = now
        checkRelease(now)
        checkFollow(now)
    }

    fun up(now: Long, id: Int) {
        tick(now)
        if (ignored.remove(id)) return
        if (touches.remove(id) == null) return
        if (touches.isEmpty()) allUp(now) else shrink(now)
        checkFollow(now)
    }

    /** The system took the touches away: nothing in progress counts. */
    fun cancel(now: Long) {
        endActive(now)
        endHold()
        touches.clear()
        ignored.clear()
        chainFingers = 0
        chainPending = false
        cont = false
        canDrag = false
        state = State.IDLE
        checkFollow(now)
    }

    /** Forgets everything, for when the screen is left or the PC is gone. */
    fun reset() = cancel(0L)

    /** Runs what depends on time alone. Safe to call at any time. */
    fun tick(now: Long) {
        if (chainFingers != 0 && touches.isEmpty() && now - chainAt >= config.doubleTapMs) flushChain(now)
        if (dragDue() && now - seqStart > config.tapMs) {
            // Still down when a tap would have lifted: the drag of a tap-and-a-half.
            startDrag(now, if (state == State.ONE) Gesture.TAP_DRAG else Gesture.TWO_TAP_DRAG)
        }
        if (state == State.ONE && !moved && holdClaimed() && !oneDrag() && now - seqStart >= config.longPressMs) {
            state = State.ARMED
            breakChain(now)
            if (state == State.ARMED) out.holdArmed(now)
        }
        if (state == State.MULTI && threeHoldPossible() && now - multiSince >= config.longPressMs) {
            endHold()
            breakChain(now)
            state = State.DONE
            out.gesture(now, Gesture.THREE_HOLD)
        }
        checkRelease(now)
        checkFollow(now)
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
        cont = false
        canDrag = false
        if (chainFingers != 0) {
            val near = chainFingers != 1 || hypot(x - chainX, y - chainY) <= config.tapSlopDp * 2f
            if (near && now - chainAt <= config.doubleTapMs) {
                cont = true
                val drag = if (chainFingers == 1) Gesture.TAP_DRAG else Gesture.TWO_TAP_DRAG
                canDrag = chainFingers <= 2 && drag in config.claimed && now - chainAt <= config.tapDragMs
                if (canDrag) {
                    following = true
                    out.follow(now, true)
                }
            } else {
                // Somewhere else: the taps before stand on their own.
                flushChain(now)
                // In Pointer mode nothing is released, so the new touch carries on.
                if (state != State.ONE) return
            }
        }
        if (holdClaimed() && !oneDrag()) showHold(x, y, now)
    }

    /** Another finger landed. */
    private fun grow(now: Long) {
        endHold()
        maxFingers = maxOf(maxFingers, touches.size)
        // More fingers than the taps before had: not another of them.
        if (cont && touches.size > chainFingers) breakChain(now)
        if (state == State.RELEASED) return
        when (state) {
            State.ONE, State.ARMED, State.POINTER, State.TWO, State.MULTI -> regroup(now)
            // A drag carries on with however many fingers are down.
            State.LONG_DRAG, State.TAP_DRAG, State.TWO_TAP_DRAG, State.THREE_DRAG -> relast(now)
            State.TWO_DRAG, State.PINCH, State.ROTATE -> {
                val late = now - pairSince > config.gatherMs
                endActive(now)
                // Three fingers that landed a moment apart are three fingers, whatever two of
                // them seemed to begin meanwhile.
                if (!late && touches.size <= 4) regroup(now)
            }
            else -> {
                // A finger joining a tap that is already lifting ends it.
                state = State.DONE
            }
        }
    }

    private fun regroup(now: Long) {
        rebase(now)
        when (touches.size) {
            2 -> {
                state = State.TWO
                pairSince = now
            }
            3, 4 -> {
                state = State.MULTI
                multiSince = now
                if (threeHoldPossible()) showHold(baseCx, baseCy, now)
            }
            else -> if (config.pointer) state = State.DONE else release()
        }
    }

    /** A finger lifted and others are still down. */
    private fun shrink(now: Long) {
        endHold()
        when (state) {
            State.TWO, State.MULTI, State.LIFTING -> {
                state = State.LIFTING
                relast(now)
            }
            State.LONG_DRAG, State.TAP_DRAG, State.TWO_TAP_DRAG, State.THREE_DRAG -> relast(now)
            State.DONE, State.RELEASED -> Unit
            else -> {
                endActive(now)
                breakChain(now)
                if (state == State.RELEASED) return
                if (config.pointer && touches.size == 1) {
                    // The finger that is left moves the pointer; it is no tap any more.
                    moved = true
                    state = State.POINTER
                    rebase(now)
                } else {
                    state = State.DONE
                }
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
            State.ONE -> if (quick) tapped(now, 1) else {
                breakChain(now)
                // Too slow for a tap and too short for a long press: Windows gets it as it was.
                if (!config.pointer && state != State.RELEASED) release()
            }
            State.EDGE -> if (!config.pointer) release()
            State.ARMED -> classify(now, Gesture.LONG_PRESS)
            State.TWO, State.MULTI, State.LIFTING -> if (quick) tapped(now, maxFingers)
            else -> Unit
        }
        // Whatever this was, it was not another tap of the chain.
        breakChain(now)
        state = State.IDLE
    }

    /**
     * [fingers] fingers tapped. Taps of the same number of fingers that follow each other
     * within the multi-tap interval count up: tap, double-tap, triple-tap with one finger,
     * tap and double-tap with three.
     */
    private fun tapped(now: Long, fingers: Int) {
        if (cont && chainFingers != fingers) breakChain(now)
        val count = if (cont) chainCount + 1 else 1
        cont = false
        canDrag = false
        chainFingers = 0
        chainPending = false
        val claimed = config.claimed
        when (fingers) {
            1 -> {
                val most = when {
                    Gesture.TRIPLE_TAP in claimed -> 3
                    Gesture.DOUBLE_TAP in claimed -> 2
                    else -> 1
                }
                val wait = most > 1 && !config.eager
                if (!wait || count >= most) {
                    classify(now, oneTap(count))
                    // The next tap adds to these, or starts again after the last of a row; a
                    // touch that stays down drags either way.
                    if (state != State.RELEASED && (count < most || Gesture.TAP_DRAG in claimed)) {
                        chain(now, 1, if (count >= most) 0 else count, pending = false)
                    }
                } else {
                    chain(now, 1, count, pending = true)
                }
            }
            2 -> {
                classify(now, Gesture.TWO_TAP, handBack = false)
                if (Gesture.TWO_TAP_DRAG in claimed) chain(now, 2, 1, pending = false)
            }
            3 -> when {
                Gesture.THREE_DOUBLE_TAP !in claimed -> classify(now, Gesture.THREE_TAP, handBack = false)
                count >= 2 -> classify(now, Gesture.THREE_DOUBLE_TAP, handBack = false)
                else -> chain(now, 3, 1, pending = true)
            }
            4 -> classify(now, Gesture.FOUR_TAP, handBack = false)
        }
    }

    /** The gesture of the [count]th one-finger tap in a row; one without an action is a tap. */
    private fun oneTap(count: Int): Gesture = when {
        count == 2 && Gesture.DOUBLE_TAP in config.claimed -> Gesture.DOUBLE_TAP
        count == 3 && Gesture.TRIPLE_TAP in config.claimed -> Gesture.TRIPLE_TAP
        else -> Gesture.TAP
    }

    private fun chain(now: Long, fingers: Int, count: Int, pending: Boolean) {
        chainFingers = fingers
        chainCount = count
        chainAt = now
        chainX = lastCx
        chainY = lastCy
        chainPending = pending
    }

    /** No tap follows the ones that waited: they are reported now. */
    private fun flushChain(now: Long) {
        val fingers = chainFingers
        val count = chainCount
        val pending = chainPending
        chainFingers = 0
        chainPending = false
        if (!pending) return
        when (fingers) {
            1 -> if (count == 2 && Gesture.DOUBLE_TAP !in config.claimed) {
                classify(now, Gesture.TAP)
                classify(now, Gesture.TAP)
            } else {
                classify(now, oneTap(count))
            }
            3 -> classify(now, Gesture.THREE_TAP, handBack = false)
        }
    }

    /** The touch that might have been another tap became something else. */
    private fun breakChain(now: Long) {
        if (!cont) return
        cont = false
        canDrag = false
        val keep = state
        flushChain(now)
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

    /** The gesture in progress that began and has to end, or null. */
    private fun active(): Gesture? = when (state) {
        State.LONG_DRAG -> Gesture.LONG_PRESS_DRAG
        State.TAP_DRAG -> Gesture.TAP_DRAG
        State.TWO_TAP_DRAG -> Gesture.TWO_TAP_DRAG
        State.THREE_DRAG -> Gesture.THREE_DRAG
        State.TWO_DRAG -> Gesture.TWO_DRAG
        State.PINCH -> Gesture.PINCH
        State.ROTATE -> Gesture.ROTATE
        else -> null
    }

    private fun endActive(now: Long) {
        val gesture = active() ?: return
        state = State.DONE
        out.end(now, gesture)
    }

    /** A drag begins: it lasts, with however many fingers, until the last one lifts. */
    private fun startDrag(now: Long, gesture: Gesture) {
        endHold()
        if (gesture == Gesture.TAP_DRAG || gesture == Gesture.TWO_TAP_DRAG) {
            // The taps before were the start of this drag, not taps of their own.
            chainFingers = 0
            chainPending = false
            cont = false
            canDrag = false
        }
        moved = true
        state = when (gesture) {
            Gesture.TAP_DRAG -> State.TAP_DRAG
            Gesture.TWO_TAP_DRAG -> State.TWO_TAP_DRAG
            Gesture.THREE_DRAG -> State.THREE_DRAG
            else -> State.LONG_DRAG
        }
        relast(now)
        out.begin(now, gesture)
    }

    /** One finger after a tap, soon enough to drag. */
    private fun oneDrag(): Boolean = state == State.ONE && canDrag && chainFingers == 1

    /** Two fingers after a two-finger tap, soon enough to drag. */
    private fun twoDrag(): Boolean = state == State.TWO && canDrag && chainFingers == 2

    /** The touch after a tap becomes a drag by itself when it is still down after the tap time. */
    private fun dragDue(): Boolean = (oneDrag() || twoDrag()) && !moved

    private fun checkFollow(now: Long) {
        if (!following) return
        val alive = canDrag && (state == State.ONE || (state == State.TWO && chainFingers == 2))
        if (alive) return
        following = false
        out.follow(now, false)
    }

    /** The number of fingers changed during a drag: carry on from where they are now. */
    private fun relast(now: Long) {
        lastCx = centroidX()
        lastCy = centroidY()
        lastSpread = spread()
        lastAngle = angle()
        lastMoveAt = now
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
        breakChain(now)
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
            breakChain(now)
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
                if (claimed.any { it in TWO_FINGER || it in THREE_FINGER || it in FOUR_FINGER }) {
                    until = maxOf(until, gatherBy)
                }
            }
            State.TWO -> {
                if (!moved && Gesture.TWO_TAP in claimed) until = maxOf(until, tapBy)
                if (claimed.any { it in TWO_MOVING } || twoDrag()) until = Long.MAX_VALUE
                if (!moved && claimed.any { it in THREE_FINGER || it in FOUR_FINGER }) {
                    until = maxOf(until, gatherBy)
                }
            }
            State.MULTI -> {
                val four = touches.size >= 4
                val taps = if (four) FOUR_TAPS else THREE_TAPS
                if (!moved && claimed.any { it in taps }) until = maxOf(until, tapBy)
                if (threeHoldPossible()) until = Long.MAX_VALUE
                val moving = if (four) Gesture.SWIPES4 else THREE_MOVING
                if (claimed.any { it in moving }) until = Long.MAX_VALUE
                if (!four && !moved && claimed.any { it in FOUR_FINGER }) until = maxOf(until, gatherBy)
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

        private val DRAGS = setOf(State.LONG_DRAG, State.TAP_DRAG, State.TWO_TAP_DRAG, State.THREE_DRAG)
        private val TWO_MOVING = setOf(Gesture.TWO_DRAG, Gesture.PINCH, Gesture.ROTATE)
        private val TWO_FINGER = TWO_MOVING + Gesture.TWO_TAP + Gesture.TWO_TAP_DRAG
        private val THREE_TAPS = setOf(Gesture.THREE_TAP, Gesture.THREE_DOUBLE_TAP)
        private val THREE_MOVING = Gesture.SWIPES3 + Gesture.THREE_DRAG
        private val THREE_FINGER = THREE_MOVING + THREE_TAPS + Gesture.THREE_HOLD
        private val FOUR_TAPS = setOf(Gesture.FOUR_TAP)
        private val FOUR_FINGER = Gesture.SWIPES4 + Gesture.FOUR_TAP

        /** The turn from [from] to [to] in degrees, the short way round. */
        fun turn(to: Float, from: Float): Float {
            var delta = (to - from) % 360f
            if (delta > 180f) delta -= 360f
            if (delta < -180f) delta += 360f
            return delta
        }
    }
}
