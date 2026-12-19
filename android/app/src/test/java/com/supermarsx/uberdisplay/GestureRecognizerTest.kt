package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.gestures.Gesture
import com.supermarsx.uberdisplay.input.gestures.GestureConfig
import com.supermarsx.uberdisplay.input.gestures.GestureRecognizer
import com.supermarsx.uberdisplay.input.gestures.GestureRecognizer.Point
import com.supermarsx.uberdisplay.input.gestures.HoldRing
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.cos
import kotlin.math.sin

/**
 * The Second screen's gesture rules: tap, double-tap, long press and drag; two-finger drag,
 * pinch and rotate; multi-finger taps, swipes and holds; edge swipes; cancellation; palms;
 * and, in Direct touch, when held-back contacts are handed over as touch.
 */
class GestureRecognizerTest {
    private class Recorder : GestureRecognizer.Output {
        val events = ArrayList<String>()
        var dx = 0f
        var dy = 0f
        var amount = 0f
        var pointerX = 0f
        var pointerY = 0f
        var pointerMoves = 0
        var releases = 0
        var holds = 0
        var holdEnds = 0
        var armed = 0
        var holdFireAt = 0L

        override fun gesture(now: Long, gesture: Gesture) {
            events.add(gesture.name)
        }

        override fun begin(now: Long, gesture: Gesture) {
            events.add("begin ${gesture.name}")
        }

        override fun change(now: Long, gesture: Gesture, dx: Float, dy: Float, amount: Float, dtMs: Float) {
            this.dx += dx
            this.dy += dy
            this.amount += amount
        }

        override fun end(now: Long, gesture: Gesture) {
            events.add("end ${gesture.name}")
        }

        override fun pointer(now: Long, dx: Float, dy: Float, dtMs: Float) {
            pointerX += dx
            pointerY += dy
            pointerMoves++
        }

        override fun hold(x: Float, y: Float, startAt: Long, fireAt: Long) {
            holds++
            holdFireAt = fireAt
        }

        override fun holdArmed(now: Long) {
            armed++
        }

        override fun holdEnd() {
            holdEnds++
        }

        override fun release() {
            releases++
        }
    }

    /**
     * Every gesture with an action, as [com.supermarsx.uberdisplay.input.gestures.GestureSettings.claims]
     * can hand them over: three fingers either drag or swipe, never both, so the three-finger
     * drag is left out here and tested on its own.
     */
    private val all = Gesture.values().toSet() - Gesture.THREE_DRAG

    /** Pointer mode with [claimed] as the gestures that have an action. */
    private fun pointer(claimed: Set<Gesture>, palm: Boolean = false): Pair<GestureRecognizer, Recorder> =
        build(GestureConfig(claimed = claimed, pointer = true, palm = palm))

    /** Direct touch with [claimed] as the gestures the device acts on. */
    private fun direct(vararg claimed: Gesture): Pair<GestureRecognizer, Recorder> =
        build(GestureConfig(claimed = claimed.toSet(), pointer = false))

    private fun build(config: GestureConfig): Pair<GestureRecognizer, Recorder> {
        val recorder = Recorder()
        val recognizer = GestureRecognizer(recorder)
        recognizer.config = config
        recognizer.width = 800f
        recognizer.height = 600f
        return recognizer to recorder
    }

    private fun GestureRecognizer.down(now: Long, id: Int, x: Float, y: Float) = down(now, id, x, y, 10f)

    private fun GestureRecognizer.move(now: Long, vararg at: Triple<Int, Float, Float>) =
        move(now, at.map { Point(it.first, it.second, it.third, 10f) })

    private fun p(id: Int, x: Float, y: Float) = Triple(id, x, y)

    // region one finger

    @Test
    fun aQuickTouchIsATap() {
        val (r, out) = pointer(setOf(Gesture.TAP))
        r.down(0, 1, 100f, 100f)
        r.up(60, 1)
        assertEquals(listOf("TAP"), out.events)
        assertNull(r.deadline)
    }

    @Test
    fun aTapWaitsForASecondOnlyWhenDoubleTapHasAnAction() {
        val (r, out) = pointer(setOf(Gesture.TAP, Gesture.DOUBLE_TAP))
        r.down(0, 1, 100f, 100f)
        r.up(50, 1)
        assertTrue(out.events.isEmpty())
        assertEquals(350L, r.deadline)
        r.tick(349)
        assertTrue(out.events.isEmpty())
        r.tick(350)
        assertEquals(listOf("TAP"), out.events)
        assertNull(r.deadline)
    }

    @Test
    fun twoQuickTapsMakeADoubleTapAndNoTap() {
        val (r, out) = pointer(setOf(Gesture.TAP, Gesture.DOUBLE_TAP))
        r.down(0, 1, 100f, 100f)
        r.up(50, 1)
        r.down(150, 1, 104f, 98f)
        r.up(200, 1)
        r.tick(2000)
        assertEquals(listOf("DOUBLE_TAP"), out.events)
    }

    @Test
    fun aSecondTapSomewhereElseIsTwoTaps() {
        val (r, out) = pointer(setOf(Gesture.TAP, Gesture.DOUBLE_TAP))
        r.down(0, 1, 100f, 100f)
        r.up(50, 1)
        r.down(150, 1, 400f, 300f)
        assertEquals(listOf("TAP"), out.events)
        r.up(200, 1)
        r.tick(600)
        assertEquals(listOf("TAP", "TAP"), out.events)
    }

    @Test
    fun aSecondTouchThatMovesDeliversTheFirstTapThenMovesThePointer() {
        val (r, out) = pointer(setOf(Gesture.TAP, Gesture.DOUBLE_TAP))
        r.down(0, 1, 100f, 100f)
        r.up(50, 1)
        r.down(150, 1, 100f, 100f)
        r.move(170, p(1, 140f, 100f))
        assertEquals(listOf("TAP"), out.events)
        r.move(190, p(1, 150f, 100f))
        assertEquals(10f, out.pointerX, 0.001f)
        r.up(200, 1)
        r.tick(2000)
        assertEquals(listOf("TAP"), out.events)
    }

    @Test
    fun aRestingFingerBecomesALongPressWhenItLifts() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        assertEquals(1, out.holds)
        assertEquals(500L, out.holdFireAt)
        assertEquals(500L, r.deadline)
        r.tick(499)
        assertEquals(0, out.armed)
        r.tick(500)
        assertEquals(1, out.armed)
        assertTrue(out.events.isEmpty())
        r.up(650, 1)
        assertEquals(listOf("LONG_PRESS"), out.events)
        assertEquals(1, out.holdEnds)
    }

    @Test
    fun aLongPressFiresEvenWhenItsTimerWasLate() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        // No tick at all before the lift.
        r.up(700, 1)
        assertEquals(listOf("LONG_PRESS"), out.events)
    }

    @Test
    fun aLongPressThenMovingIsADragNotALongPress() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.tick(500)
        r.move(600, p(1, 140f, 100f))
        assertEquals(listOf("begin LONG_PRESS_DRAG"), out.events)
        // The jump that started the drag is not movement of the drag.
        assertEquals(0f, out.dx, 0.001f)
        r.move(620, p(1, 150f, 120f))
        assertEquals(10f, out.dx, 0.001f)
        assertEquals(20f, out.dy, 0.001f)
        r.up(700, 1)
        assertEquals(listOf("begin LONG_PRESS_DRAG", "end LONG_PRESS_DRAG"), out.events)
        assertEquals(0, out.pointerMoves)
    }

    @Test
    fun movingBeforeTheLongPressTimeMovesThePointer() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.move(100, p(1, 130f, 100f))
        assertEquals(1, out.holdEnds)
        r.tick(600)
        assertEquals(0, out.armed)
        r.move(620, p(1, 145f, 110f))
        assertEquals(15f, out.pointerX, 0.001f)
        assertEquals(10f, out.pointerY, 0.001f)
        r.up(700, 1)
        assertTrue(out.events.isEmpty())
    }

    @Test
    fun aSmallMovementInsideTheSlopIsStillATap() {
        val (r, out) = pointer(setOf(Gesture.TAP))
        r.down(0, 1, 100f, 100f)
        r.move(30, p(1, 110f, 108f))
        r.up(60, 1)
        assertEquals(listOf("TAP"), out.events)
        assertEquals(0, out.pointerMoves)
    }

    @Test
    fun aSlowTouchWithoutALongPressActionIsNothing() {
        val (r, out) = pointer(setOf(Gesture.TAP))
        r.down(0, 1, 100f, 100f)
        assertEquals(0, out.holds)
        r.up(400, 1)
        assertTrue(out.events.isEmpty())
    }

    @Test
    fun aLongPressWithOnlyTheDragAssignedDoesNothingOnLift() {
        val (r, out) = pointer(setOf(Gesture.LONG_PRESS_DRAG))
        r.down(0, 1, 100f, 100f)
        r.tick(500)
        assertEquals(1, out.armed)
        r.up(600, 1)
        assertTrue(out.events.isEmpty())
    }

    // endregion

    // region taps in a row, and drags that follow a tap

    private val taps = setOf(Gesture.TAP, Gesture.DOUBLE_TAP, Gesture.TRIPLE_TAP)

    private fun GestureRecognizer.tap(at: Long, x: Float = 100f, y: Float = 100f) {
        down(at, 1, x, y)
        up(at + 40, 1)
    }

    @Test
    fun tapDoubleAndTripleTapWaitForTheNextWhenTheyHaveActionsOfTheirOwn() {
        val (one, oneOut) = pointer(taps)
        one.tap(0)
        assertTrue(oneOut.events.isEmpty())
        one.tick(2000)
        assertEquals(listOf("TAP"), oneOut.events)

        val (two, twoOut) = pointer(taps)
        two.tap(0)
        two.tap(150)
        // A third may still follow.
        assertTrue(twoOut.events.isEmpty())
        assertEquals(490L, two.deadline)
        two.tick(490)
        assertEquals(listOf("DOUBLE_TAP"), twoOut.events)

        val (three, threeOut) = pointer(taps)
        three.tap(0)
        three.tap(150)
        three.tap(300)
        // The last of a row needs no waiting.
        assertEquals(listOf("TRIPLE_TAP"), threeOut.events)
        assertNull(three.deadline)
        // The next tap starts a new row.
        three.tap(1000)
        three.tick(3000)
        assertEquals(listOf("TRIPLE_TAP", "TAP"), threeOut.events)
    }

    @Test
    fun eagerTapsAreReportedAsTheyHappen() {
        val (r, out) = build(GestureConfig(claimed = taps, pointer = true, eager = true))
        r.tap(0)
        assertEquals(listOf("TAP"), out.events)
        r.tap(150)
        assertEquals(listOf("TAP", "DOUBLE_TAP"), out.events)
        r.tap(300)
        assertEquals(listOf("TAP", "DOUBLE_TAP", "TRIPLE_TAP"), out.events)
        r.tap(450)
        assertEquals(listOf("TAP", "DOUBLE_TAP", "TRIPLE_TAP", "TAP"), out.events)
    }

    @Test
    fun tapsTooFarApartInTimeOrPlaceAreSingleTaps() {
        val (r, out) = pointer(taps)
        r.tap(0)
        r.tap(500)
        r.tap(1000, 400f, 400f)
        r.tap(1150, 100f, 100f)
        r.tick(5000)
        assertEquals(listOf("TAP", "TAP", "TAP", "TAP"), out.events)
    }

    @Test
    fun aTapThenATouchThatStaysDownAndMovesIsATapAndAHalfDrag() {
        val (r, out) = pointer(setOf(Gesture.TAP, Gesture.DOUBLE_TAP, Gesture.TAP_DRAG, Gesture.LONG_PRESS))
        r.tap(0)
        val rings = out.holds
        r.down(120, 1, 102f, 100f)
        // No long-press ring while the touch may be a drag.
        assertEquals(rings, out.holds)
        r.move(150, p(1, 140f, 100f))
        // The tap was the start of the drag, not a tap of its own.
        assertEquals(listOf("begin TAP_DRAG"), out.events)
        r.move(170, p(1, 160f, 110f))
        assertEquals(20f, out.dx, 0.001f)
        assertEquals(10f, out.dy, 0.001f)
        r.up(200, 1)
        r.tick(2000)
        assertEquals(listOf("begin TAP_DRAG", "end TAP_DRAG"), out.events)
        assertEquals(0, out.pointerMoves)
    }

    @Test
    fun aTapThenATouchThatStaysDownDragsOnceATapWouldHaveLifted() {
        val (r, out) = pointer(setOf(Gesture.TAP, Gesture.DOUBLE_TAP, Gesture.TAP_DRAG))
        r.tap(0)
        r.down(120, 1, 100f, 100f)
        assertEquals(421L, r.deadline)
        r.tick(420)
        assertTrue(out.events.isEmpty())
        r.tick(421)
        assertEquals(listOf("begin TAP_DRAG"), out.events)
        r.up(600, 1)
        assertEquals(listOf("begin TAP_DRAG", "end TAP_DRAG"), out.events)
    }

    @Test
    fun aTapThenAQuickTapIsADoubleTapNotADrag() {
        val (r, out) = pointer(setOf(Gesture.TAP, Gesture.DOUBLE_TAP, Gesture.TAP_DRAG))
        r.tap(0)
        r.tap(120)
        r.tick(2000)
        assertEquals(listOf("DOUBLE_TAP"), out.events)
    }

    @Test
    fun aTouchTooLongAfterTheTapDoesNotDrag() {
        val (r, out) = pointer(setOf(Gesture.TAP, Gesture.DOUBLE_TAP, Gesture.TAP_DRAG))
        r.tap(0)
        // Past the drag window (180 ms) but inside the double-tap interval: moving it moves the pointer.
        r.down(250, 1, 100f, 100f)
        r.move(280, p(1, 140f, 100f))
        r.move(300, p(1, 150f, 100f))
        assertEquals(listOf("TAP"), out.events)
        assertEquals(10f, out.pointerX, 0.001f)
    }

    @Test
    fun aTwoFingerTapThenTwoFingersThatMoveIsATwoFingerDrag() {
        val (r, out) = pointer(setOf(Gesture.TWO_TAP, Gesture.TWO_TAP_DRAG, Gesture.TWO_DRAG))
        r.down(0, 1, 100f, 100f)
        r.down(10, 2, 200f, 100f)
        r.up(60, 1)
        r.up(70, 2)
        assertEquals(listOf("TWO_TAP"), out.events)
        r.down(150, 1, 100f, 100f)
        r.down(158, 2, 200f, 100f)
        r.move(180, p(1, 100f, 130f), p(2, 200f, 130f))
        // Not the two-finger scroll: the drag after the tap.
        assertEquals(listOf("TWO_TAP", "begin TWO_TAP_DRAG"), out.events)
        r.move(200, p(1, 100f, 150f), p(2, 200f, 150f))
        assertEquals(20f, out.dy, 0.001f)
        r.up(220, 1)
        r.up(230, 2)
        assertEquals(listOf("TWO_TAP", "begin TWO_TAP_DRAG", "end TWO_TAP_DRAG"), out.events)

        // Without the tap before, two fingers that move scroll.
        r.down(2000, 1, 100f, 100f)
        r.down(2008, 2, 200f, 100f)
        r.move(2030, p(1, 100f, 130f), p(2, 200f, 130f))
        assertEquals("begin TWO_DRAG", out.events.last())
    }

    @Test
    fun fourFingersTappingIsAFourFingerTap() {
        val (r, out) = pointer(all)
        three(r)
        r.down(30, 4, 400f, 300f)
        r.up(90, 1)
        r.up(92, 2)
        r.up(94, 3)
        r.up(96, 4)
        assertEquals(listOf("FOUR_TAP"), out.events)
    }

    // endregion

    // region two fingers

    @Test
    fun twoFingersTappingIsATwoFingerTapOnly() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.down(20, 2, 200f, 100f)
        r.up(80, 1)
        r.up(95, 2)
        r.tick(2000)
        assertEquals(listOf("TWO_TAP"), out.events)
    }

    @Test
    fun twoFingersTravellingTogetherDrag() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.down(10, 2, 200f, 100f)
        r.move(30, p(1, 100f, 120f), p(2, 200f, 120f))
        assertEquals(listOf("begin TWO_DRAG"), out.events)
        r.move(50, p(1, 104f, 150f), p(2, 204f, 150f))
        assertEquals(4f, out.dx, 0.001f)
        assertEquals(30f, out.dy, 0.001f)
        r.up(60, 1)
        r.up(70, 2)
        assertEquals(listOf("begin TWO_DRAG", "end TWO_DRAG"), out.events)
    }

    @Test
    fun twoFingersMovingApartPinch() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.down(10, 2, 200f, 100f)
        r.move(30, p(1, 80f, 100f), p(2, 220f, 100f))
        assertEquals(listOf("begin PINCH"), out.events)
        r.move(50, p(1, 70f, 100f), p(2, 230f, 100f))
        assertEquals(20f, out.amount, 0.001f)
        r.move(70, p(1, 90f, 100f), p(2, 210f, 100f))
        assertEquals(-20f, out.amount, 0.001f)
        r.up(80, 2)
        assertEquals(listOf("begin PINCH", "end PINCH"), out.events)
    }

    /** Two fingers 100 dp apart about (150, 100), turned by [degrees] clockwise on screen. */
    private fun turned(degrees: Double): Array<Triple<Int, Float, Float>> {
        val a = Math.toRadians(degrees)
        return arrayOf(
            p(1, (150 - 50 * cos(a)).toFloat(), (100 - 50 * sin(a)).toFloat()),
            p(2, (150 + 50 * cos(a)).toFloat(), (100 + 50 * sin(a)).toFloat())
        )
    }

    @Test
    fun twoFingersTurningRotate() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.down(10, 2, 200f, 100f)
        r.move(30, *turned(30.0))
        assertEquals(listOf("begin ROTATE"), out.events)
        r.move(50, *turned(40.0))
        assertEquals(10f, out.amount, 0.01f)
        r.move(70, *turned(25.0))
        assertEquals(-5f, out.amount, 0.01f)
        r.up(80, 1)
        assertEquals(listOf("begin ROTATE", "end ROTATE"), out.events)
    }

    @Test
    fun aTurnIsNothingWhileRotateHasNoAction() {
        val (r, out) = pointer(all - Gesture.ROTATE)
        r.down(0, 1, 100f, 100f)
        r.down(10, 2, 200f, 100f)
        r.move(30, *turned(30.0))
        r.move(50, *turned(60.0))
        r.up(80, 1)
        r.up(90, 2)
        assertTrue(out.events.toString(), out.events.isEmpty())
    }

    @Test
    fun aDragWithALittleSpreadChangeIsStillADrag() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.down(10, 2, 200f, 100f)
        r.move(30, p(1, 130f, 100f), p(2, 236f, 100f))
        assertEquals(listOf("begin TWO_DRAG"), out.events)
    }

    @Test
    fun aPinchWithALittleTravelIsStillAPinch() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.down(10, 2, 200f, 100f)
        // The middle moves 5 dp while the fingers open by 50.
        r.move(30, p(1, 80f, 100f), p(2, 230f, 100f))
        assertEquals(listOf("begin PINCH"), out.events)
    }

    @Test
    fun withoutPinchTheSameFingersDrag() {
        val (r, out) = pointer(setOf(Gesture.TWO_DRAG))
        r.down(0, 1, 100f, 100f)
        r.down(10, 2, 200f, 100f)
        // Opening fingers whose middle also travels: only the drag is on offer.
        r.move(30, p(1, 90f, 110f), p(2, 240f, 110f))
        assertEquals(listOf("begin TWO_DRAG"), out.events)
    }

    @Test
    fun aGestureKeepsItsKindOnceDecided() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.down(10, 2, 200f, 100f)
        r.move(30, p(1, 100f, 120f), p(2, 200f, 120f))
        // The fingers now open wide: still the drag.
        r.move(50, p(1, 60f, 130f), p(2, 240f, 130f))
        r.up(60, 1)
        r.up(70, 2)
        assertEquals(listOf("begin TWO_DRAG", "end TWO_DRAG"), out.events)
    }

    @Test
    fun aThirdFingerEndsATwoFingerDragAndIsNotASwipe() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.down(10, 2, 200f, 100f)
        r.move(30, p(1, 100f, 120f), p(2, 200f, 120f))
        r.down(40, 3, 300f, 120f)
        r.move(60, p(1, 100f, 20f), p(2, 200f, 20f), p(3, 300f, 20f))
        r.up(70, 1)
        r.up(80, 2)
        r.up(90, 3)
        assertEquals(listOf("begin TWO_DRAG", "end TWO_DRAG"), out.events)
    }

    @Test
    fun aFingerThatWasMovingThePointerCanBeJoinedForAScroll() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.move(20, p(1, 140f, 100f))
        r.move(40, p(1, 150f, 100f))
        r.down(60, 2, 250f, 100f)
        r.move(80, p(1, 150f, 130f), p(2, 250f, 130f))
        assertEquals(listOf("begin TWO_DRAG"), out.events)
        r.up(100, 1)
        r.up(110, 2)
        // It had moved, so the lift is not a two-finger tap.
        assertEquals(listOf("begin TWO_DRAG", "end TWO_DRAG"), out.events)
    }

    // endregion

    // region three and four fingers

    private fun three(r: GestureRecognizer, at: Long = 0) {
        r.down(at, 1, 100f, 300f)
        r.down(at + 10, 2, 200f, 300f)
        r.down(at + 20, 3, 300f, 300f)
    }

    @Test
    fun threeFingersTappingIsAThreeFingerTap() {
        val (r, out) = pointer(all)
        three(r)
        r.up(80, 1)
        r.up(90, 2)
        r.up(100, 3)
        // The three-finger double tap has an action: the tap waits to see whether another follows.
        assertTrue(out.events.isEmpty())
        assertEquals(400L, r.deadline)
        r.tick(2000)
        assertEquals(listOf("THREE_TAP"), out.events)
    }

    @Test
    fun aThreeFingerTapIsAtOnceWhileTheDoubleTapHasNoAction() {
        val (r, out) = pointer(all - Gesture.THREE_DOUBLE_TAP)
        three(r)
        r.up(80, 1)
        r.up(90, 2)
        r.up(100, 3)
        assertEquals(listOf("THREE_TAP"), out.events)
        assertNull(r.deadline)
    }

    @Test
    fun twoThreeFingerTapsAreAThreeFingerDoubleTap() {
        val (r, out) = pointer(all)
        three(r)
        r.up(80, 1)
        r.up(90, 2)
        r.up(100, 3)
        three(r, 250)
        r.up(320, 1)
        r.up(330, 2)
        r.up(340, 3)
        r.tick(2000)
        assertEquals(listOf("THREE_DOUBLE_TAP"), out.events)
    }

    @Test
    fun threeFingersLandingAFewMsApartAreThreeNotTwo() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 300f)
        r.down(8, 2, 200f, 300f)
        r.down(16, 3, 300f, 300f)
        r.up(90, 2)
        r.up(95, 1)
        r.up(99, 3)
        r.tick(2000)
        assertEquals(listOf("THREE_TAP"), out.events)

        // Direct touch: the first two are held back until the third has had time to land.
        val (d, dout) = direct(Gesture.TWO_TAP, Gesture.THREE_TAP)
        d.down(0, 1, 100f, 300f)
        d.down(8, 2, 200f, 300f)
        d.tick(20)
        d.down(24, 3, 300f, 300f)
        d.up(90, 1)
        d.up(95, 2)
        d.up(99, 3)
        assertEquals(listOf("THREE_TAP"), dout.events)
        assertEquals(0, dout.releases)
    }

    @Test
    fun threeFingersDragWhenTheThreeFingerDragHasAnAction() {
        // The swipes are left out while the drag has an action (GestureSettings.claims).
        val (r, out) = pointer(all - Gesture.SWIPES3 + Gesture.THREE_DRAG)
        three(r)
        r.move(40, p(1, 100f, 290f), p(2, 200f, 290f), p(3, 300f, 290f))
        assertEquals(listOf("begin THREE_DRAG"), out.events)
        r.move(60, p(1, 120f, 230f), p(2, 220f, 230f), p(3, 320f, 230f))
        assertEquals(20f, out.dx, 0.001f)
        assertEquals(-60f, out.dy, 0.001f)
        // A finger lifting does not end it; the last one does.
        r.up(70, 1)
        r.move(80, p(2, 230f, 230f), p(3, 330f, 230f))
        assertEquals(30f, out.dx, 0.001f)
        r.up(90, 2)
        r.up(95, 3)
        assertEquals(listOf("begin THREE_DRAG", "end THREE_DRAG"), out.events)
    }

    @Test
    fun threeFingersSwipeOnceInTheDirectionTheyTravel() {
        for ((dx, dy, name) in listOf(
            Triple(0f, -60f, "SWIPE3_UP"), Triple(0f, 60f, "SWIPE3_DOWN"),
            Triple(-60f, 10f, "SWIPE3_LEFT"), Triple(60f, -10f, "SWIPE3_RIGHT")
        )) {
            val (r, out) = pointer(all)
            three(r)
            r.move(40, p(1, 100f + dx / 2, 300f + dy / 2), p(2, 200f + dx / 2, 300f + dy / 2), p(3, 300f + dx / 2, 300f + dy / 2))
            assertTrue(out.events.isEmpty())
            r.move(60, p(1, 100f + dx, 300f + dy), p(2, 200f + dx, 300f + dy), p(3, 300f + dx, 300f + dy))
            r.move(80, p(1, 100f + dx * 3, 300f + dy * 3), p(2, 200f + dx * 3, 300f + dy * 3), p(3, 300f + dx * 3, 300f + dy * 3))
            r.up(90, 1)
            r.up(95, 2)
            r.up(99, 3)
            assertEquals(listOf(name), out.events)
        }
    }

    @Test
    fun fourFingersSwipeAsFour() {
        val (r, out) = pointer(all)
        three(r)
        r.down(30, 4, 400f, 300f)
        r.move(60, p(1, 30f, 300f), p(2, 130f, 300f), p(3, 230f, 300f), p(4, 330f, 300f))
        assertEquals(listOf("SWIPE4_LEFT"), out.events)
    }

    @Test
    fun threeRestingFingersAreAHoldAndNotATap() {
        val (r, out) = pointer(all)
        three(r)
        // The ring runs from the moment the third finger landed.
        assertEquals(520L, out.holdFireAt)
        assertEquals(520L, r.deadline)
        r.tick(519)
        assertTrue(out.events.isEmpty())
        r.tick(520)
        assertEquals(listOf("THREE_HOLD"), out.events)
        r.up(600, 1)
        r.up(610, 2)
        r.up(620, 3)
        assertEquals(listOf("THREE_HOLD"), out.events)
    }

    @Test
    fun threeFingersThatMoveAreNotAHold() {
        val (r, out) = pointer(setOf(Gesture.THREE_HOLD))
        three(r)
        r.move(100, p(1, 100f, 330f), p(2, 200f, 330f), p(3, 300f, 330f))
        r.tick(900)
        assertTrue(out.events.isEmpty())
    }

    @Test
    fun fiveFingersAreNothing() {
        val (r, out) = pointer(all)
        three(r)
        r.down(30, 4, 400f, 300f)
        r.down(40, 5, 500f, 300f)
        r.move(60, p(1, 100f, 200f), p(2, 200f, 200f), p(3, 300f, 200f), p(4, 400f, 200f), p(5, 500f, 200f))
        for (id in 1..5) r.up(70L + id, id)
        assertTrue(out.events.isEmpty())
    }

    // endregion

    // region edges

    @Test
    fun aFingerComingInFromAnEdgeIsAnEdgeSwipe() {
        val cases = listOf(
            Triple(Gesture.EDGE_LEFT, p(1, 5f, 300f), p(1, 70f, 300f)),
            Triple(Gesture.EDGE_RIGHT, p(1, 795f, 300f), p(1, 730f, 310f)),
            Triple(Gesture.EDGE_TOP, p(1, 400f, 4f), p(1, 400f, 70f)),
            Triple(Gesture.EDGE_BOTTOM, p(1, 400f, 596f), p(1, 395f, 530f))
        )
        for ((edge, from, to) in cases) {
            val (r, out) = pointer(all)
            r.down(0, 1, from.second, from.third)
            r.move(20, p(1, (from.second + to.second) / 2, (from.third + to.third) / 2))
            assertTrue(out.events.isEmpty())
            r.move(40, to)
            r.up(60, 1)
            assertEquals(listOf(edge.name), out.events)
            assertEquals(0, out.pointerMoves)
        }
    }

    @Test
    fun theSameMovementAwayFromTheEdgeMovesThePointer() {
        val (r, out) = pointer(all)
        r.down(0, 1, 400f, 300f)
        r.move(20, p(1, 440f, 300f))
        r.move(40, p(1, 470f, 300f))
        r.up(60, 1)
        assertTrue(out.events.isEmpty())
        assertEquals(30f, out.pointerX, 0.001f)
    }

    @Test
    fun movingAlongAnEdgeIsNotAnEdgeSwipe() {
        val (r, out) = pointer(all)
        r.down(0, 1, 5f, 300f)
        r.move(20, p(1, 8f, 340f))
        r.move(40, p(1, 8f, 400f))
        r.up(60, 1)
        assertTrue(out.events.isEmpty())
        assertEquals(60f, out.pointerY, 0.001f)
    }

    @Test
    fun anEdgeWithoutAnActionIsNoEdge() {
        val (r, out) = pointer(all - Gesture.EDGE_LEFT)
        assertFalse(r.edgeCandidate(5f, 300f))
        assertTrue(r.edgeCandidate(795f, 300f))
        r.down(0, 1, 5f, 300f)
        r.move(20, p(1, 40f, 300f))
        r.move(40, p(1, 70f, 300f))
        assertTrue(out.events.isEmpty())
        assertEquals(30f, out.pointerX, 0.001f)
    }

    // endregion

    // region cancellation and palms

    @Test
    fun cancelEndsWhatWasInProgressAndDropsAWaitingTap() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.up(40, 1)
        r.down(100, 1, 100f, 100f)
        r.down(110, 2, 200f, 100f)
        // The tap that was waiting is delivered once the next touch is clearly not its second.
        assertEquals(listOf("TAP"), out.events)
        r.move(130, p(1, 100f, 130f), p(2, 200f, 130f))
        r.cancel(140)
        assertEquals(listOf("TAP", "begin TWO_DRAG", "end TWO_DRAG"), out.events)
        r.tick(5000)
        assertEquals(3, out.events.size)
        assertNull(r.deadline)
        assertEquals(0, r.fingers)
    }

    @Test
    fun cancelForgetsATapThatWaitedForItsSecond() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.up(40, 1)
        r.cancel(50)
        r.tick(5000)
        assertTrue(out.events.isEmpty())
    }

    @Test
    fun cancelEndsALongPressWait() {
        val (r, out) = pointer(all)
        r.down(0, 1, 100f, 100f)
        r.cancel(100)
        assertEquals(1, out.holdEnds)
        r.tick(900)
        assertEquals(0, out.armed)
        assertTrue(out.events.isEmpty())
    }

    @Test
    fun aLargeContactIsIgnored() {
        val (r, out) = pointer(all, palm = true)
        r.down(0, 1, 100f, 100f, 150f)
        assertTrue(r.ignores(1))
        assertEquals(0, r.fingers)
        r.move(20, listOf(Point(1, 180f, 100f, 150f)))
        r.up(40, 1)
        assertFalse(r.ignores(1))
        assertTrue(out.events.isEmpty())
        assertEquals(0, out.pointerMoves)
    }

    @Test
    fun largeContactsAreFingersWhileRejectionIsOff() {
        val (r, out) = pointer(setOf(Gesture.TAP), palm = false)
        r.down(0, 1, 100f, 100f, 150f)
        r.up(40, 1)
        assertEquals(listOf("TAP"), out.events)
    }

    @Test
    fun aPalmLandingDuringATapSpoilsIt() {
        val (r, out) = pointer(all, palm = true)
        r.down(0, 1, 100f, 100f)
        r.down(20, 2, 300f, 300f, 150f)
        r.up(60, 1)
        r.up(80, 2)
        r.tick(2000)
        assertTrue(out.events.isEmpty())
    }

    @Test
    fun aContactThatGrowsIntoAPalmIsTakenOut() {
        val (r, out) = pointer(all, palm = true)
        r.down(0, 1, 100f, 100f)
        r.move(20, listOf(Point(1, 101f, 100f, 150f)))
        assertTrue(r.ignores(1))
        assertEquals(0, r.fingers)
        r.up(60, 1)
        r.tick(2000)
        assertTrue(out.events.isEmpty())
    }

    @Test
    fun aPalmBesideTwoFingersDoesNotMakeThemThree() {
        val (r, out) = pointer(all, palm = true)
        r.down(0, 1, 100f, 100f)
        r.down(10, 2, 200f, 100f)
        r.down(15, 3, 500f, 500f, 150f)
        r.move(30, listOf(Point(1, 100f, 130f, 10f), Point(2, 200f, 130f, 10f), Point(3, 500f, 500f, 150f)))
        assertEquals(listOf("begin TWO_DRAG"), out.events)
    }

    // endregion

    // region Direct touch: holding back and handing over

    @Test
    fun directOneFingerIsHandedOverOnceNoMoreFingersCanFollow() {
        val (r, out) = direct(Gesture.TWO_TAP)
        r.down(0, 1, 100f, 100f)
        assertEquals(0, out.releases)
        assertTrue(r.holding)
        assertEquals(81L, r.deadline)
        r.tick(80)
        assertEquals(0, out.releases)
        r.tick(81)
        assertEquals(1, out.releases)
        assertTrue(r.released)
        // The rest of the sequence is touch: nothing more is reported.
        r.move(100, p(1, 300f, 300f))
        r.down(120, 2, 400f, 100f)
        r.up(150, 2)
        r.up(160, 1)
        assertEquals(1, out.releases)
        assertTrue(out.events.isEmpty())
        assertFalse(r.released)
    }

    @Test
    fun directAFingerThatMovesIsHandedOverAtOnce() {
        val (r, out) = direct(Gesture.TWO_TAP, Gesture.SWIPE3_UP)
        r.down(0, 1, 100f, 100f)
        r.move(15, p(1, 130f, 100f))
        assertEquals(1, out.releases)
        assertEquals(0, out.pointerMoves)
    }

    @Test
    fun directAQuickTapIsHandedOverWhenItLifts() {
        val (r, out) = direct(Gesture.TWO_TAP)
        r.down(0, 1, 100f, 100f)
        r.up(40, 1)
        assertEquals(1, out.releases)
        assertTrue(out.events.isEmpty())
        assertFalse(r.holding)
    }

    @Test
    fun directWithNothingToWaitForHandsOverAtTheTouch() {
        val (r, out) = direct(Gesture.EDGE_LEFT)
        r.down(0, 1, 400f, 300f)
        assertEquals(1, out.releases)
    }

    @Test
    fun directATwoFingerTapIsTheDevices() {
        val (r, out) = direct(Gesture.TWO_TAP)
        r.down(0, 1, 100f, 100f)
        r.down(30, 2, 200f, 100f)
        r.up(90, 1)
        r.up(100, 2)
        r.tick(1000)
        assertEquals(listOf("TWO_TAP"), out.events)
        assertEquals(0, out.releases)
    }

    @Test
    fun directTwoFingersThatMoveGoToWindows() {
        val (r, out) = direct(Gesture.TWO_TAP)
        r.down(0, 1, 100f, 100f)
        r.down(30, 2, 200f, 100f)
        r.move(60, p(1, 100f, 130f), p(2, 200f, 130f))
        assertEquals(1, out.releases)
        r.move(80, p(1, 100f, 160f), p(2, 200f, 160f))
        r.up(90, 1)
        r.up(100, 2)
        assertEquals(1, out.releases)
        assertTrue(out.events.isEmpty())
    }

    @Test
    fun directTwoRestingFingersAreHandedOverWhenTheyCanNoLongerBeATap() {
        val (r, out) = direct(Gesture.TWO_TAP)
        r.down(0, 1, 100f, 100f)
        r.down(30, 2, 200f, 100f)
        assertEquals(301L, r.deadline)
        r.tick(301)
        assertEquals(1, out.releases)
    }

    @Test
    fun directATwoFingerTapThatLiftsOneFingerTooSlowlySendsNothing() {
        val (r, out) = direct(Gesture.TWO_TAP)
        r.down(0, 1, 100f, 100f)
        r.down(30, 2, 200f, 100f)
        r.up(200, 1)
        // One finger is gone: what is left must not arrive as a touch of its own.
        r.tick(900)
        r.up(950, 2)
        assertEquals(0, out.releases)
        assertTrue(out.events.isEmpty())
    }

    @Test
    fun directWithoutATwoFingerGestureTheSecondFingerWaitsOnlyForAThird() {
        val (r, out) = direct(Gesture.SWIPE3_UP)
        r.down(0, 1, 100f, 100f)
        r.down(30, 2, 200f, 100f)
        assertEquals(0, out.releases)
        assertEquals(111L, r.deadline)
        r.tick(111)
        assertEquals(1, out.releases)
    }

    @Test
    fun directAThreeFingerSwipeIsTheDevices() {
        val (r, out) = direct(Gesture.SWIPE3_UP, Gesture.SWIPE3_DOWN)
        three(r)
        r.tick(400)
        r.move(420, p(1, 100f, 230f), p(2, 200f, 230f), p(3, 300f, 230f))
        r.up(450, 1)
        r.up(460, 2)
        r.up(470, 3)
        assertEquals(listOf("SWIPE3_UP"), out.events)
        assertEquals(0, out.releases)
    }

    @Test
    fun directASwipeWithoutAnActionGoesToWindows() {
        val (r, out) = direct(Gesture.SWIPE3_UP)
        three(r)
        r.move(60, p(1, 170f, 300f), p(2, 270f, 300f), p(3, 370f, 300f))
        assertTrue(out.events.isEmpty())
        assertEquals(1, out.releases)
    }

    @Test
    fun directThreeFingersLiftedWithoutAGestureSendNothing() {
        val (r, out) = direct(Gesture.SWIPE3_UP)
        three(r)
        r.up(600, 1)
        r.up(610, 2)
        r.up(620, 3)
        assertEquals(0, out.releases)
        assertTrue(out.events.isEmpty())
    }

    @Test
    fun directLongPressIsWindowsUnlessOverridden() {
        // Not overridden: the finger is handed over as soon as no more fingers can follow.
        val (plain, plainOut) = direct(Gesture.TWO_TAP)
        plain.down(0, 1, 100f, 100f)
        assertEquals(0, plainOut.holds)
        plain.tick(600)
        plain.up(700, 1)
        assertEquals(1, plainOut.releases)
        assertTrue(plainOut.events.isEmpty())

        // Overridden: held back until it is a long press, a drag or a tap.
        val (r, out) = direct(Gesture.TWO_TAP, Gesture.LONG_PRESS, Gesture.LONG_PRESS_DRAG)
        r.down(0, 1, 100f, 100f)
        assertEquals(1, out.holds)
        r.tick(200)
        assertEquals(0, out.releases)
        r.tick(500)
        r.up(700, 1)
        assertEquals(listOf("LONG_PRESS"), out.events)
        assertEquals(0, out.releases)
    }

    @Test
    fun directOverriddenLongPressStillLetsTapsAndDragsThrough() {
        val (r, out) = direct(Gesture.LONG_PRESS, Gesture.LONG_PRESS_DRAG)
        r.down(0, 1, 100f, 100f)
        r.up(60, 1)
        assertEquals(1, out.releases)

        r.down(1000, 1, 100f, 100f)
        r.move(1100, p(1, 140f, 100f))
        assertEquals(2, out.releases)
        r.up(1200, 1)

        // Lifted after the tap time but before the long press: Windows gets it as it was.
        r.down(2000, 1, 100f, 100f)
        r.up(2400, 1)
        assertEquals(3, out.releases)
        assertTrue(out.events.isEmpty())
    }

    @Test
    fun directOverriddenTwoFingerGesturesAreTheDevicesAndTheRestIsWindows() {
        val (r, out) = direct(Gesture.TWO_DRAG, Gesture.PINCH)
        r.down(0, 1, 100f, 100f)
        r.down(10, 2, 200f, 100f)
        r.tick(2000)
        assertEquals(0, out.releases)
        r.move(2010, p(1, 100f, 130f), p(2, 200f, 130f))
        assertEquals(listOf("begin TWO_DRAG"), out.events)
        r.up(2020, 1)
        r.up(2030, 2)
        assertEquals(0, out.releases)

        // A turn has no action here: it is left to Windows.
        r.down(3000, 1, 100f, 100f)
        r.down(3010, 2, 200f, 100f)
        r.move(3030, *turned(30.0))
        assertEquals(1, out.releases)
        assertEquals(listOf("begin TWO_DRAG", "end TWO_DRAG"), out.events)
    }

    @Test
    fun directAnEdgeSwipeIsHeldBackAtTheEdgeOnly() {
        val (r, out) = direct(Gesture.EDGE_LEFT)
        r.down(0, 1, 5f, 300f)
        r.tick(400)
        assertEquals(0, out.releases)
        r.move(420, p(1, 40f, 300f))
        r.move(440, p(1, 70f, 300f))
        r.up(460, 1)
        assertEquals(listOf("EDGE_LEFT"), out.events)
        assertEquals(0, out.releases)

        // From the same edge but along it: touch.
        r.down(1000, 1, 5f, 300f)
        r.move(1020, p(1, 8f, 340f))
        assertEquals(1, out.releases)
    }

    @Test
    fun directFiveFingersAreTouch() {
        val (r, out) = direct(Gesture.SWIPE3_UP, Gesture.SWIPE4_UP)
        three(r)
        r.down(30, 4, 400f, 300f)
        assertEquals(0, out.releases)
        r.down(40, 5, 500f, 300f)
        assertEquals(1, out.releases)
    }

    // endregion

    @Test
    fun theHoldRingFillsAfterAQuietStart() {
        assertEquals(0f, HoldRing.fraction(0, 0, 500), 0f)
        assertEquals(0f, HoldRing.fraction(HoldRing.QUIET_MS, 0, 500), 0f)
        assertEquals(0.5f, HoldRing.fraction(310, 0, 500), 0.001f)
        assertEquals(1f, HoldRing.fraction(500, 0, 500), 0f)
        assertEquals(1f, HoldRing.fraction(9000, 0, 500), 0f)
        // A hold time shorter than the quiet start never divides by nothing.
        assertEquals(1f, HoldRing.fraction(110, 0, 100), 0f)
    }

    @Test
    fun theSideEdgesAreKeptFromAndroidWithinItsLimit() {
        // 2000 x 1200 px at density 2: 200 dp is 400 px, 48 dp is 96 px.
        val bands = com.supermarsx.uberdisplay.input.gestures.SystemGestures.bands(2000, 1200, 2f)
        assertEquals(2, bands.size)
        assertEquals(listOf(0, 400, 96, 800), bands[0].toList())
        assertEquals(listOf(1904, 400, 2000, 800), bands[1].toList())
        // A short surface: the whole height.
        val short = com.supermarsx.uberdisplay.input.gestures.SystemGestures.bands(600, 300, 2f)
        assertEquals(listOf(0, 0, 96, 300), short[0].toList())
        assertTrue(com.supermarsx.uberdisplay.input.gestures.SystemGestures.bands(0, 300, 2f).isEmpty())
    }

    @Test
    fun aTurnIsMeasuredTheShortWayRound() {
        assertEquals(20f, GestureRecognizer.turn(10f, -10f), 0.001f)
        assertEquals(20f, GestureRecognizer.turn(-170f, 170f), 0.001f)
        assertEquals(-20f, GestureRecognizer.turn(170f, -170f), 0.001f)
    }
}
