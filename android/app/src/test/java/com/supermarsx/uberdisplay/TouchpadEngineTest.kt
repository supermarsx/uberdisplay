package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.Macro
import com.supermarsx.uberdisplay.input.touchpad.PadLayout
import com.supermarsx.uberdisplay.input.touchpad.PointerAccel
import com.supermarsx.uberdisplay.input.touchpad.PointerCurve
import com.supermarsx.uberdisplay.input.touchpad.TouchpadActions
import com.supermarsx.uberdisplay.input.touchpad.TouchpadConfig
import com.supermarsx.uberdisplay.input.touchpad.TouchpadEngine
import com.supermarsx.uberdisplay.input.touchpad.TouchpadEngine.Direction
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The Touchpad gesture rules: taps, drags, scrolling, zoom, swipes, palms, pen and layout. */
class TouchpadEngineTest {
    private class Recorder : TouchpadEngine.Output {
        var dx = 0f
        var dy = 0f
        var moves = 0
        var wheelV = 0f
        var wheelH = 0f
        var preciseScrolls = 0
        var notches = ArrayList<Float>()
        val buttons = ArrayList<Int>()
        var clicks = 0
        val zooms = ArrayList<Boolean>()
        val swipes = ArrayList<Pair<Int, Direction>>()

        override fun move(dx: Float, dy: Float) {
            this.dx += dx
            this.dy += dy
            moves++
        }

        override fun scroll(v: Float, h: Float, precise: Boolean) {
            if (precise) {
                wheelV += v
                wheelH += h
                preciseScrolls++
            } else {
                notches.add(v)
            }
        }

        override fun buttons(mask: Int) {
            buttons.add(mask)
        }

        override fun click() {
            clicks++
        }

        override fun zoom(active: Boolean) {
            zooms.add(active)
        }

        override fun swipe(fingers: Int, direction: Direction) {
            swipes.add(fingers to direction)
        }
    }

    private val out = Recorder()
    private val engine = TouchpadEngine(out).apply {
        // Flat, so distances in the tests are exact; the curve has its own tests.
        config = TouchpadConfig(accel = PointerAccel.OFF)
        layout = PadLayout(width = 400f, height = 300f)
    }

    private fun configure(change: TouchpadConfig.() -> TouchpadConfig) {
        engine.config = engine.config.change()
    }

    private fun point(id: Int, x: Float, y: Float, major: Float = 12f) = TouchpadEngine.Point(id, x, y, major)

    private fun down(t: Long, id: Int, x: Float, y: Float, major: Float = 12f) = engine.down(t, id, x, y, major)

    private fun move(t: Long, vararg points: TouchpadEngine.Point) = engine.move(t, points.toList())

    private fun tap(t: Long, x: Float = 100f, y: Float = 100f): Long {
        down(t, 0, x, y)
        engine.up(t + 50, 0)
        return t + 50
    }

    /** Moves the given fingers by ([stepX], [stepY]) every 10 ms; returns the time of the last sample. */
    private fun glide(
        start: Long,
        from: List<Triple<Int, Float, Float>>,
        stepX: Float,
        stepY: Float,
        steps: Int
    ): Long {
        var t = start
        for (step in 1..steps) {
            t += 10
            engine.move(t, from.map { (id, x, y) -> point(id, x + stepX * step, y + stepY * step) })
        }
        return t
    }

    private val two = listOf(Triple(0, 100f, 100f), Triple(1, 160f, 100f))

    private fun twoDown() {
        down(0, 0, 100f, 100f)
        down(5, 1, 160f, 100f)
    }

    // Taps and movement

    @Test
    fun aShortTouchIsALeftClickHeldForTheDragWindow() {
        val up = tap(0)
        assertEquals(listOf(1), out.buttons)
        assertEquals(1, out.clicks)
        assertTrue(engine.busy)
        engine.tick(up + 179)
        assertEquals(listOf(1), out.buttons)
        engine.tick(up + 180)
        assertEquals(listOf(1, 0), out.buttons)
        assertFalse(engine.busy)
        assertEquals(0, out.moves)
    }

    @Test
    fun withoutTapAndDragTheClickIsLetGoAtOnce() {
        configure { copy(tapDrag = false) }
        val up = tap(0)
        engine.tick(up + TouchpadEngine.CLICK_MS)
        assertEquals(listOf(1, 0), out.buttons)
    }

    @Test
    fun tapToClickCanBeSwitchedOff() {
        configure { copy(tapClick = false) }
        tap(0)
        assertTrue(out.buttons.isEmpty())
        assertEquals(0, out.clicks)
    }

    @Test
    fun aTouchLongerThanTheTapTimeIsNotAClick() {
        down(0, 0, 100f, 100f)
        engine.up(231, 0)
        assertTrue(out.buttons.isEmpty())
        // Exactly the tap time still counts.
        down(1000, 0, 100f, 100f)
        engine.up(1230, 0)
        assertEquals(listOf(1), out.buttons)
    }

    @Test
    fun movementInsideTheSlopNeitherMovesThePointerNorSpoilsTheTap() {
        down(0, 0, 100f, 100f)
        move(20, point(0, 106f, 100f))
        move(40, point(0, 100f, 108f))
        engine.up(60, 0)
        assertEquals(0, out.moves)
        assertEquals(listOf(1), out.buttons)
    }

    @Test
    fun movementBeyondTheSlopMovesThePointerAndIsNoTap() {
        down(0, 0, 100f, 100f)
        // The sample that crosses the slop only starts the movement.
        move(16, point(0, 111f, 100f))
        assertEquals(0, out.moves)
        move(32, point(0, 121f, 104f))
        assertEquals(10f * PointerCurve.COUNTS_PER_DP, out.dx, 0.001f)
        assertEquals(4f * PointerCurve.COUNTS_PER_DP, out.dy, 0.001f)
        engine.up(60, 0)
        assertTrue(out.buttons.isEmpty())
    }

    @Test
    fun aRestingFingerMovesThePointerByLessThanTheSlop() {
        down(0, 0, 100f, 100f)
        move(300, point(0, 101f, 100f))
        move(316, point(0, 103f, 100f))
        assertEquals(2f * PointerCurve.COUNTS_PER_DP, out.dx, 0.001f)
    }

    @Test
    fun pointerSpeedScalesTheCounts() {
        configure { copy(speed = 2.5f) }
        down(0, 0, 100f, 100f)
        move(16, point(0, 120f, 100f))
        move(32, point(0, 124f, 100f))
        assertEquals(4f * PointerCurve.COUNTS_PER_DP * 2.5f, out.dx, 0.001f)
    }

    @Test
    fun theAccelerationCurveIsFlatWhenOffOrLeftToThePc() {
        for (speed in listOf(0f, 50f, 800f, 5000f)) {
            assertEquals(1f, PointerCurve.gain(PointerAccel.OFF, speed), 0f)
            assertEquals(1f, PointerCurve.gain(PointerAccel.HOST, speed), 0f)
        }
    }

    @Test
    fun theAccelerationCurveRisesWithSpeedAndStopsAtItsMaximum() {
        for (accel in listOf(PointerAccel.LOW, PointerAccel.MEDIUM, PointerAccel.HIGH)) {
            assertEquals(PointerCurve.SLOW_GAIN, PointerCurve.gain(accel, 0f), 0f)
            var last = 0f
            for (speed in 0..6000 step 100) {
                val gain = PointerCurve.gain(accel, speed.toFloat())
                assertTrue("$accel at $speed", gain >= last)
                last = gain
            }
            assertEquals(accel.max, PointerCurve.gain(accel, 100_000f), 0f)
            assertEquals(PointerCurve.SLOW_GAIN, PointerCurve.gain(accel, Float.NaN), 0f)
        }
        // A stronger curve is never slower at the same speed.
        assertTrue(PointerCurve.gain(PointerAccel.HIGH, 1500f) > PointerCurve.gain(PointerAccel.MEDIUM, 1500f))
        assertTrue(PointerCurve.gain(PointerAccel.MEDIUM, 1500f) > PointerCurve.gain(PointerAccel.LOW, 1500f))
        assertEquals(PointerAccel.MEDIUM, PointerAccel.of("nonsense"))
        assertEquals(PointerAccel.HOST, PointerAccel.of("host"))
    }

    @Test
    fun aFasterFingerTravelsFurtherForTheSameDistanceWithAcceleration() {
        fun travel(stepMs: Long): Float {
            val recorder = Recorder()
            val accelerated = TouchpadEngine(recorder).apply { layout = PadLayout(400f, 300f) }
            accelerated.down(0, 0, 50f, 100f, 12f)
            accelerated.move(stepMs, listOf(point(0, 70f, 100f)))
            for (step in 1..10) {
                accelerated.move(stepMs * (step + 1), listOf(point(0, 70f + step * 10f, 100f)))
            }
            return recorder.dx
        }
        val slow = travel(100)
        val fast = travel(8)
        assertTrue("slow $slow fast $fast", fast > slow * 1.5f)
        // Slow movement is finer than one to one.
        assertTrue(slow < 100f * PointerCurve.COUNTS_PER_DP)
    }

    @Test
    fun twoFingerTapIsARightClick() {
        twoDown()
        engine.up(60, 0)
        engine.up(70, 1)
        assertEquals(listOf(2), out.buttons)
        engine.tick(70 + TouchpadEngine.CLICK_MS)
        assertEquals(listOf(2, 0), out.buttons)
        assertEquals(1, out.clicks)
    }

    @Test
    fun threeFingerTapIsAMiddleClick() {
        twoDown()
        down(10, 2, 220f, 100f)
        engine.up(60, 2)
        engine.up(65, 0)
        engine.up(70, 1)
        assertEquals(listOf(4), out.buttons)
        engine.tick(200)
        assertEquals(listOf(4, 0), out.buttons)
    }

    @Test
    fun multiFingerTapsCanBeSwitchedOff() {
        configure { copy(twoFingerTap = false, threeFingerTap = false) }
        twoDown()
        engine.up(60, 0)
        engine.up(70, 1)
        twoDown()
        down(10, 2, 220f, 100f)
        engine.up(60, 2)
        engine.up(65, 0)
        engine.up(70, 1)
        assertTrue(out.buttons.isEmpty())
    }

    @Test
    fun fourFingersTappingDoNothing() {
        twoDown()
        down(10, 2, 220f, 100f)
        down(12, 3, 280f, 100f)
        for (id in 0..3) engine.up(60L + id, id)
        assertTrue(out.buttons.isEmpty())
    }

    // Tap and drag, drag lock

    @Test
    fun tapThenTouchAndMoveDragsUntilTheFingerLifts() {
        tap(0)
        down(100, 0, 100f, 100f)
        move(116, point(0, 115f, 100f))
        move(132, point(0, 135f, 100f))
        assertEquals(listOf(1), out.buttons)
        assertEquals(20f * PointerCurve.COUNTS_PER_DP, out.dx, 0.001f)
        // The window that would have ended the click no longer applies.
        engine.tick(600)
        assertEquals(listOf(1), out.buttons)
        engine.up(700, 0)
        assertEquals(listOf(1, 0), out.buttons)
        assertEquals(1, out.clicks)
    }

    @Test
    fun aTouchAfterTheDragWindowIsAnOrdinaryMove() {
        val up = tap(0)
        down(up + 181, 0, 100f, 100f)
        assertEquals(listOf(1, 0), out.buttons)
        move(up + 200, point(0, 120f, 100f))
        move(up + 216, point(0, 130f, 100f))
        engine.up(up + 400, 0)
        assertEquals(listOf(1, 0), out.buttons)
        assertTrue(out.moves > 0)
    }

    @Test
    fun twoTapsAreTwoClicks() {
        tap(0)
        tap(120)
        assertEquals(listOf(1, 0, 1), out.buttons)
        assertEquals(2, out.clicks)
        engine.tick(170 + 180)
        assertEquals(listOf(1, 0, 1, 0), out.buttons)
    }

    @Test
    fun aSecondFingerAfterATapEndsTheClickInsteadOfDragging() {
        tap(0)
        down(100, 0, 100f, 100f)
        down(110, 1, 160f, 100f)
        assertEquals(listOf(1, 0), out.buttons)
        engine.up(150, 0)
        engine.up(155, 1)
        // And the two fingers still make their right click.
        assertEquals(listOf(1, 0, 2), out.buttons)
    }

    @Test
    fun withoutTapAndDragASecondTouchDoesNotDrag() {
        configure { copy(tapDrag = false) }
        tap(0)
        down(55, 0, 100f, 100f)
        move(70, point(0, 120f, 100f))
        move(86, point(0, 130f, 100f))
        assertEquals(listOf(1, 0), out.buttons)
    }

    @Test
    fun dragLockKeepsTheButtonDownUntilTheNextTap() {
        configure { copy(dragLock = true) }
        tap(0)
        down(100, 0, 100f, 100f)
        move(116, point(0, 115f, 100f))
        move(132, point(0, 135f, 100f))
        engine.up(300, 0)
        assertEquals(listOf(1), out.buttons)
        assertTrue(engine.dragLocked)
        engine.tick(5000)
        assertEquals(listOf(1), out.buttons)

        // The finger comes back and carries the drag on.
        val before = out.dx
        down(6000, 0, 300f, 200f)
        move(6016, point(0, 320f, 200f))
        move(6032, point(0, 330f, 200f))
        engine.up(6300, 0)
        assertTrue(out.dx > before)
        assertEquals(listOf(1), out.buttons)

        // A tap lets go, and is not a click of its own.
        tap(7000)
        assertEquals(listOf(1, 0), out.buttons)
        assertFalse(engine.dragLocked)
        assertEquals(1, out.clicks)
        engine.tick(9000)
        assertEquals(listOf(1, 0), out.buttons)
    }

    @Test
    fun resetLetsGoOfALockedDrag() {
        configure { copy(dragLock = true) }
        tap(0)
        down(100, 0, 100f, 100f)
        move(116, point(0, 115f, 100f))
        engine.up(300, 0)
        engine.reset()
        assertEquals(listOf(1, 0), out.buttons)
        assertFalse(engine.dragLocked)
    }

    // Two fingers: scroll or pinch

    @Test
    fun twoFingersMovingTogetherScrollAndNeverZoom() {
        twoDown()
        glide(5, two, 0f, 4f, 10)
        // Two samples reach the slop; the other eight scroll 4 dp each, 3 units per dp.
        assertEquals(8 * 4 * 3f, out.wheelV, 0.01f)
        assertEquals(0f, out.wheelH, 0f)
        assertTrue(out.zooms.isEmpty())
        assertTrue(out.notches.isEmpty())
        assertEquals(0, out.moves)
        engine.up(200, 0)
        engine.up(205, 1)
        assertTrue(out.buttons.isEmpty())
    }

    @Test
    fun scrollDirectionFollowsTheNaturalSetting() {
        configure { copy(naturalScroll = false) }
        twoDown()
        glide(5, two, 0f, 4f, 10)
        assertEquals(-8 * 4 * 3f, out.wheelV, 0.01f)
    }

    @Test
    fun sidewaysScrollingHasItsOwnSwitch() {
        twoDown()
        glide(5, two, 4f, 0f, 10)
        // Natural: fingers to the right bring content from the left, wheel left.
        assertEquals(-8 * 4 * 3f, out.wheelH, 0.01f)
        assertEquals(0f, out.wheelV, 0f)

        val quiet = Recorder()
        val vertical = TouchpadEngine(quiet).apply {
            config = TouchpadConfig(scrollHorizontal = false)
            layout = PadLayout(400f, 300f)
        }
        vertical.down(0, 0, 100f, 100f, 12f)
        vertical.down(5, 1, 160f, 100f, 12f)
        for (step in 1..10) {
            vertical.move(5L + step * 10, two.map { (id, x, y) -> point(id, x + 4f * step, y) })
        }
        assertEquals(0f, quiet.wheelH, 0f)
        assertEquals(0, quiet.preciseScrolls)
    }

    @Test
    fun scrollSpeedScalesTheWheel() {
        configure { copy(scrollSpeed = 0.5f) }
        twoDown()
        glide(5, two, 0f, 4f, 10)
        assertEquals(8 * 4 * 1.5f, out.wheelV, 0.01f)
    }

    @Test
    fun twoFingerScrollingCanBeSwitchedOff() {
        configure { copy(scroll = false) }
        twoDown()
        glide(5, two, 0f, 4f, 10)
        assertEquals(0, out.preciseScrolls)
        assertEquals(0, out.moves)
    }

    @Test
    fun fingersMovingApartZoomInWholeNotchesWithoutScrolling() {
        twoDown()
        var t = 5L
        // Each finger moves 5 dp outwards per sample: the spread grows by 10.
        for (step in 1..10) {
            t += 10
            move(t, point(0, 100f - 5f * step, 100f), point(1, 160f + 5f * step, 100f))
        }
        assertEquals(listOf(true), out.zooms)
        // Decided at a spread change of 20; the remaining 80 dp are two steps of 36.
        assertEquals(listOf(120f, 120f), out.notches)
        assertEquals(0, out.preciseScrolls)
        assertEquals(0, out.moves)
        engine.up(200, 0)
        assertEquals(listOf(true, false), out.zooms)
        engine.up(210, 1)
        assertTrue(out.buttons.isEmpty())
    }

    @Test
    fun fingersMovingTogetherZoomOut() {
        down(0, 0, 50f, 100f)
        down(5, 1, 250f, 100f)
        var t = 5L
        for (step in 1..10) {
            t += 10
            move(t, point(0, 50f + 5f * step, 100f), point(1, 250f - 5f * step, 100f))
        }
        assertEquals(listOf(-120f, -120f), out.notches)
    }

    @Test
    fun oneFingerStillAndOneMovingAwayIsAPinchNotAScroll() {
        twoDown()
        var t = 5L
        for (step in 1..12) {
            t += 10
            move(t, point(0, 100f, 100f), point(1, 160f + 5f * step, 100f))
        }
        assertEquals(listOf(true), out.zooms)
        assertEquals(0, out.preciseScrolls)
        assertEquals(listOf(120f), out.notches)
    }

    @Test
    fun aScrollWithFingersDriftingApartStaysAScroll() {
        twoDown()
        var t = 5L
        for (step in 1..10) {
            t += 10
            // Both go down 5 dp per sample while the gap opens by 1.
            move(t, point(0, 100f - 0.5f * step, 100f + 5f * step), point(1, 160f + 0.5f * step, 100f + 5f * step))
        }
        assertTrue(out.zooms.isEmpty())
        assertTrue(out.wheelV > 0f)
    }

    @Test
    fun withPinchOffSpreadingFingersDoNothingAndMovingOnesScroll() {
        configure { copy(pinchZoom = false) }
        twoDown()
        var t = 5L
        for (step in 1..10) {
            t += 10
            move(t, point(0, 100f - 5f * step, 100f), point(1, 160f + 5f * step, 100f))
        }
        assertTrue(out.zooms.isEmpty())
        assertTrue(out.notches.isEmpty())
        assertEquals(0, out.preciseScrolls)
    }

    @Test
    fun aPinchEndsWhenAFingerLiftsAndTheOtherDoesNotJumpThePointer() {
        twoDown()
        var t = 5L
        for (step in 1..6) {
            t += 10
            move(t, point(0, 100f - 5f * step, 100f), point(1, 160f + 5f * step, 100f))
        }
        engine.up(t + 5, 1)
        assertEquals(listOf(true, false), out.zooms)
        move(t + 15, point(0, 73f, 100f))
        assertEquals(0, out.moves)
    }

    // Inertia

    private fun scrollAndLift(): Long {
        twoDown()
        val last = glide(5, two, 0f, 4f, 14)
        engine.up(last + 2, 0)
        engine.up(last + 4, 1)
        return last + 4
    }

    @Test
    fun aScrollGlidesOnAfterTheFingersLiftAndDiesAway() {
        val lifted = scrollAndLift()
        assertTrue(engine.busy)
        val scrolled = out.wheelV
        var t = lifted
        var previous = Float.MAX_VALUE
        var frames = 0
        while (engine.busy && frames < 1000) {
            val before = out.wheelV
            t += 16
            engine.tick(t)
            val step = out.wheelV - before
            assertTrue("frame $frames", step > 0f && step < previous)
            previous = step
            frames++
        }
        assertFalse(engine.busy)
        // 4 dp every 10 ms is 1.2 units per ms; a glide covers speed times the time constant.
        val glide = out.wheelV - scrolled
        assertTrue("glide $glide", glide > 300f && glide < 1.2f * 325f)
        assertTrue(t - lifted in 500..1500)
        // Nothing more once it has stopped.
        engine.tick(t + 1000)
        assertEquals(scrolled + glide, out.wheelV, 0f)
    }

    @Test
    fun aLongerSettingGlidesFurtherAndOffDoesNotGlide() {
        fun glideOf(inertiaMs: Float): Float {
            val recorder = Recorder()
            val e = TouchpadEngine(recorder).apply {
                config = TouchpadConfig(inertiaMs = inertiaMs)
                layout = PadLayout(400f, 300f)
            }
            e.down(0, 0, 100f, 100f, 12f)
            e.down(5, 1, 160f, 100f, 12f)
            var t = 5L
            for (step in 1..14) {
                t += 10
                e.move(t, two.map { (id, x, y) -> point(id, x, y + 4f * step) })
            }
            e.up(t + 2, 0)
            e.up(t + 4, 1)
            val before = recorder.wheelV
            repeat(400) {
                t += 16
                e.tick(t)
            }
            assertFalse(e.busy)
            return recorder.wheelV - before
        }
        assertEquals(0f, glideOf(0f), 0f)
        val short = glideOf(TouchpadConfig.inertiaMs("short"))
        val normal = glideOf(TouchpadConfig.inertiaMs("normal"))
        val long = glideOf(TouchpadConfig.inertiaMs("long"))
        assertTrue(short > 0f && normal > short && long > normal)
        assertEquals(0f, TouchpadConfig.inertiaMs("off"), 0f)
        assertEquals(TouchpadConfig.inertiaMs("normal"), TouchpadConfig.inertiaMs(null), 0f)
    }

    @Test
    fun aTouchStopsTheGlide() {
        val lifted = scrollAndLift()
        engine.tick(lifted + 16)
        down(lifted + 30, 0, 100f, 100f)
        assertFalse(engine.busy)
        val at = out.wheelV
        engine.tick(lifted + 200)
        assertEquals(at, out.wheelV, 0f)
    }

    @Test
    fun fingersThatRestBeforeLiftingDoNotGlide() {
        twoDown()
        val last = glide(5, two, 0f, 4f, 14)
        engine.up(last + 150, 0)
        engine.up(last + 155, 1)
        assertFalse(engine.busy)
    }

    @Test
    fun aSlowScrollDoesNotGlide() {
        twoDown()
        var t = 5L
        for (step in 1..30) {
            t += 20
            move(t, point(0, 100f, 100f + step), point(1, 160f, 100f + step))
        }
        engine.up(t + 2, 0)
        engine.up(t + 4, 1)
        assertTrue(out.wheelV > 0f)
        assertFalse(engine.busy)
    }

    @Test
    fun theGlideIsNotCountedBackwardsWhenTimeRunsBack() {
        val lifted = scrollAndLift()
        engine.tick(lifted + 32)
        val at = out.wheelV
        engine.tick(lifted + 10)
        assertEquals(at, out.wheelV, 0f)
    }

    // Swipes

    private fun fingers(count: Int): List<Triple<Int, Float, Float>> =
        List(count) { Triple(it, 100f + 50f * it, 200f) }

    private fun swipe(count: Int, stepX: Float, stepY: Float, steps: Int) {
        val group = fingers(count)
        group.forEachIndexed { index, (id, x, y) -> down(index * 3L, id, x, y) }
        val last = glide(20, group, stepX, stepY, steps)
        group.forEachIndexed { index, (id, _, _) -> engine.up(last + 5 + index, id) }
    }

    @Test
    fun threeFingersUpIsOneSwipe() {
        swipe(3, 0f, -10f, 9)
        assertEquals(listOf(3 to Direction.UP), out.swipes)
        assertTrue(out.buttons.isEmpty())
        assertEquals(0, out.moves)
        assertEquals(0, out.preciseScrolls)
    }

    @Test
    fun fourFingerSwipesReportEveryDirection() {
        swipe(4, -10f, 2f, 6)
        swipe(4, 10f, -2f, 6)
        swipe(4, 1f, 10f, 6)
        assertEquals(listOf(4 to Direction.LEFT, 4 to Direction.RIGHT, 4 to Direction.DOWN), out.swipes)
    }

    @Test
    fun aShortThreeFingerMovementIsNeitherASwipeNorATap() {
        swipe(3, 0f, -5f, 4)
        assertTrue(out.swipes.isEmpty())
        assertTrue(out.buttons.isEmpty())
    }

    @Test
    fun swipeActionsMapToKeyCombinationsThePcSideCanPlay() {
        val stored = mapOf("touchpad_custom_a" to " Ctrl+Shift+Esc ", "touchpad_custom_b" to "")
        val read: (String) -> String? = { stored[it] }
        assertEquals("Win+Tab", TouchpadActions.keys(TouchpadActions.TASK_VIEW, read))
        assertEquals("Win+D", TouchpadActions.keys(TouchpadActions.SHOW_DESKTOP, read))
        assertEquals("Alt+Tab", TouchpadActions.keys(TouchpadActions.SWITCH_APP, read))
        assertEquals("Ctrl+Win+Right", TouchpadActions.keys(TouchpadActions.DESKTOP_NEXT, read))
        assertEquals("Ctrl+Win+Left", TouchpadActions.keys(TouchpadActions.DESKTOP_PREV, read))
        assertEquals("Ctrl+Shift+Esc", TouchpadActions.keys(TouchpadActions.CUSTOM_A, read))
        assertEquals("", TouchpadActions.keys(TouchpadActions.CUSTOM_B, read))
        assertEquals("", TouchpadActions.keys(TouchpadActions.CUSTOM_C, read))
        assertEquals("", TouchpadActions.keys(TouchpadActions.NONE, read))
        assertEquals("", TouchpadActions.keys(null, read))
        for (action in listOf("task_view", "show_desktop", "switch_app", "desktop_next", "desktop_prev")) {
            val keys = TouchpadActions.keys(action, read)
            assertTrue(action, Macro.parse(keys)?.size == 1)
        }
        assertEquals("touchpad_swipe3_up", TouchpadActions.prefKey(3, Direction.UP))
        assertEquals("touchpad_swipe4_right", TouchpadActions.prefKey(4, Direction.RIGHT))
        assertEquals(TouchpadActions.TASK_VIEW, TouchpadActions.default(3, Direction.UP))
        assertEquals(TouchpadActions.SWITCH_APP, TouchpadActions.default(3, Direction.LEFT))
        assertEquals(TouchpadActions.DESKTOP_NEXT, TouchpadActions.default(4, Direction.LEFT))
        assertEquals(TouchpadActions.DESKTOP_PREV, TouchpadActions.default(4, Direction.RIGHT))
    }

    // Palm rejection

    @Test
    fun aLargeContactIsIgnored() {
        down(0, 0, 100f, 100f, major = 120f)
        move(16, point(0, 130f, 100f, 120f))
        move(32, point(0, 160f, 100f, 120f))
        engine.up(50, 0)
        assertEquals(0, out.moves)
        assertTrue(out.buttons.isEmpty())
    }

    @Test
    fun aContactThatGrowsIntoAPalmStopsCounting() {
        down(0, 0, 100f, 100f)
        move(16, point(0, 115f, 100f))
        move(32, point(0, 125f, 100f))
        val before = out.dx
        move(48, point(0, 135f, 100f, 120f))
        move(64, point(0, 145f, 100f, 12f))
        engine.up(80, 0)
        assertEquals(before, out.dx, 0f)
        assertTrue(out.buttons.isEmpty())
    }

    @Test
    fun aPalmNextToATappingFingerSpoilsTheTap() {
        down(0, 0, 100f, 100f)
        down(10, 1, 300f, 250f, major = 150f)
        engine.up(60, 0)
        engine.up(70, 1)
        assertTrue(out.buttons.isEmpty())
    }

    @Test
    fun withTheSizeCheckOffALargeContactIsAFinger() {
        configure { copy(palmSize = false) }
        down(0, 0, 100f, 100f, major = 120f)
        engine.up(50, 0)
        assertEquals(listOf(1), out.buttons)
    }

    // Pen

    @Test
    fun thePenMovesThePointerWithoutAccelerationAndItsTipAndSideButtonAreButtons() {
        engine.config = TouchpadConfig(accel = PointerAccel.HIGH)
        engine.pen(0, 100f, 100f, near = true, tip = false, side = false)
        engine.pen(8, 104f, 97f, near = true, tip = false, side = false)
        assertEquals(4f * PointerCurve.COUNTS_PER_DP, out.dx, 0.001f)
        assertEquals(-3f * PointerCurve.COUNTS_PER_DP, out.dy, 0.001f)

        engine.pen(16, 104f, 97f, near = true, tip = true, side = false)
        assertEquals(listOf(1), out.buttons)
        engine.pen(24, 110f, 97f, near = true, tip = true, side = false)
        engine.pen(32, 110f, 97f, near = true, tip = false, side = false)
        assertEquals(listOf(1, 0), out.buttons)
        engine.pen(40, 110f, 97f, near = true, tip = false, side = true)
        assertEquals(listOf(1, 0, 2), out.buttons)
        // Leaving lets go of whatever was held.
        engine.pen(48, 0f, 0f, near = false, tip = false, side = false)
        assertEquals(listOf(1, 0, 2, 0), out.buttons)
        assertEquals(2, out.clicks)
        assertEquals(10f * PointerCurve.COUNTS_PER_DP, out.dx, 0.001f)
    }

    @Test
    fun thePenComingBackDoesNotJumpThePointer() {
        engine.pen(0, 100f, 100f, near = true, tip = false, side = false)
        engine.pen(10, 0f, 0f, near = false, tip = false, side = false)
        engine.pen(2000, 300f, 250f, near = true, tip = false, side = false)
        assertEquals(0, out.moves)
    }

    @Test
    fun fingersAreIgnoredWhileThePenIsNearAndShortlyAfter() {
        engine.pen(0, 100f, 100f, near = true, tip = false, side = false)
        down(10, 0, 200f, 200f)
        engine.up(60, 0)
        engine.pen(100, 0f, 0f, near = false, tip = false, side = false)
        down(300, 0, 200f, 200f)
        engine.up(350, 0)
        assertTrue(out.buttons.isEmpty())
        // 400 ms after it left, fingers count again.
        down(500, 0, 200f, 200f)
        engine.up(550, 0)
        assertEquals(listOf(1), out.buttons)
    }

    @Test
    fun thePenArrivingEndsWhatTheFingersWereDoing() {
        tap(0)
        down(100, 0, 100f, 100f)
        move(116, point(0, 115f, 100f))
        move(132, point(0, 135f, 100f))
        val before = out.dx
        engine.pen(140, 300f, 200f, near = true, tip = false, side = false)
        assertEquals(listOf(1, 0), out.buttons)
        move(150, point(0, 160f, 100f))
        engine.up(160, 0)
        assertEquals(before, out.dx, 0f)
    }

    @Test
    fun withThePenCheckOffFingersWorkNextToThePen() {
        configure { copy(palmPen = false) }
        engine.pen(0, 100f, 100f, near = true, tip = false, side = false)
        down(10, 0, 200f, 200f)
        engine.up(60, 0)
        assertEquals(listOf(1), out.buttons)
    }

    // Layout: button strip, scroll strip, left-handed

    @Test
    fun theButtonStripHoldsLeftMiddleRight() {
        val layout = PadLayout(400f, 300f, PadLayout.Strip.BOTTOM, stripSize = 72f)
        assertEquals(PadLayout.Zone.LEFT, layout.zoneAt(50f, 280f))
        assertEquals(PadLayout.Zone.MIDDLE, layout.zoneAt(200f, 280f))
        assertEquals(PadLayout.Zone.RIGHT, layout.zoneAt(350f, 280f))
        assertEquals(PadLayout.Zone.PAD, layout.zoneAt(50f, 227f))
        assertEquals(PadLayout.Rect(0f, 0f, 400f, 228f), layout.pad)
        assertEquals(listOf(PadLayout.Zone.LEFT, PadLayout.Zone.MIDDLE, PadLayout.Zone.RIGHT), layout.buttons.map { it.first })
        assertEquals(PadLayout.Rect(0f, 228f, 160f, 300f), layout.buttons[0].second)
    }

    @Test
    fun theStripCanSitOnAnyEdgeOrBeHidden() {
        val top = PadLayout(400f, 300f, PadLayout.Strip.TOP, stripSize = 72f)
        assertEquals(PadLayout.Zone.LEFT, top.zoneAt(50f, 10f))
        assertEquals(PadLayout.Zone.PAD, top.zoneAt(50f, 100f))
        val left = PadLayout(400f, 300f, PadLayout.Strip.LEFT, stripSize = 72f)
        assertEquals(PadLayout.Zone.LEFT, left.zoneAt(10f, 50f))
        assertEquals(PadLayout.Zone.MIDDLE, left.zoneAt(10f, 150f))
        assertEquals(PadLayout.Zone.RIGHT, left.zoneAt(10f, 250f))
        assertEquals(PadLayout.Zone.PAD, left.zoneAt(100f, 250f))
        val right = PadLayout(400f, 300f, PadLayout.Strip.RIGHT, stripSize = 72f)
        assertEquals(PadLayout.Zone.RIGHT, right.zoneAt(390f, 250f))
        val hidden = PadLayout(400f, 300f)
        assertEquals(PadLayout.Zone.PAD, hidden.zoneAt(390f, 290f))
        assertTrue(hidden.buttons.isEmpty())
        assertEquals(PadLayout.Strip.HIDDEN, PadLayout.Strip.of("nonsense"))
        assertEquals(PadLayout.Strip.TOP, PadLayout.Strip.of("top"))
        // A strip never takes more than 40 % of a small surface.
        assertEquals(60f, PadLayout(400f, 100f, PadLayout.Strip.BOTTOM, stripSize = 72f).pad.bottom, 0f)
    }

    @Test
    fun leftHandedSwapsTheStripButtonsAndMovesTheScrollEdge() {
        val layout = PadLayout(400f, 300f, PadLayout.Strip.BOTTOM, stripSize = 72f, scrollEdge = 24f, leftHanded = true)
        assertEquals(PadLayout.Zone.RIGHT, layout.zoneAt(50f, 280f))
        assertEquals(PadLayout.Zone.MIDDLE, layout.zoneAt(200f, 280f))
        assertEquals(PadLayout.Zone.LEFT, layout.zoneAt(350f, 280f))
        assertEquals(PadLayout.Zone.SCROLL, layout.zoneAt(10f, 100f))
        assertEquals(PadLayout.Zone.PAD, layout.zoneAt(390f, 100f))
        // The bits behind the zones are the wire's.
        assertEquals(1, PadLayout.Zone.LEFT.button)
        assertEquals(2, PadLayout.Zone.RIGHT.button)
        assertEquals(4, PadLayout.Zone.MIDDLE.button)

        val rightHanded = layout.copy(leftHanded = false)
        assertEquals(PadLayout.Zone.SCROLL, rightHanded.zoneAt(390f, 100f))
        assertEquals(PadLayout.Zone.PAD, rightHanded.zoneAt(10f, 100f))
        // The scroll edge ends where the button strip begins.
        assertEquals(PadLayout.Zone.RIGHT, rightHanded.zoneAt(390f, 280f))
    }

    @Test
    fun theScrollEdgeSitsInsideAStripOnTheSameSide() {
        val layout = PadLayout(400f, 300f, PadLayout.Strip.RIGHT, stripSize = 72f, scrollEdge = 24f)
        assertEquals(PadLayout.Zone.SCROLL, layout.zoneAt(310f, 100f))
        assertEquals(PadLayout.Zone.PAD, layout.zoneAt(300f, 100f))
        assertEquals(PadLayout.Zone.LEFT, layout.zoneAt(350f, 100f))
    }

    @Test
    fun aStripButtonIsHeldWhileAnotherFingerMoves() {
        engine.layout = PadLayout(400f, 300f, PadLayout.Strip.BOTTOM, stripSize = 72f)
        down(0, 5, 50f, 280f)
        assertEquals(listOf(1), out.buttons)
        assertEquals(1, out.clicks)
        down(100, 0, 100f, 100f)
        move(116, point(0, 115f, 100f), point(5, 52f, 281f))
        move(132, point(0, 135f, 100f), point(5, 52f, 281f))
        assertEquals(20f * PointerCurve.COUNTS_PER_DP, out.dx, 0.001f)
        engine.up(200, 0)
        assertEquals(listOf(1), out.buttons)
        engine.up(300, 5)
        assertEquals(listOf(1, 0), out.buttons)
    }

    @Test
    fun inTheLeftHandedLayoutTheSameSpotIsTheRightButtonAndATapStaysLeft() {
        engine.layout = PadLayout(400f, 300f, PadLayout.Strip.BOTTOM, stripSize = 72f, leftHanded = true)
        down(0, 5, 50f, 280f)
        engine.up(40, 5)
        assertEquals(listOf(2, 0), out.buttons)
        tap(1000)
        assertEquals(listOf(2, 0, 1), out.buttons)
    }

    @Test
    fun twoStripButtonsCanBeHeldTogether() {
        engine.layout = PadLayout(400f, 300f, PadLayout.Strip.BOTTOM, stripSize = 72f)
        down(0, 5, 50f, 280f)
        down(10, 6, 350f, 280f)
        engine.up(20, 5)
        engine.up(30, 6)
        assertEquals(listOf(1, 3, 2, 0), out.buttons)
    }

    @Test
    fun oneFingerInTheScrollEdgeScrollsAndATapThereDoesNothing() {
        engine.layout = PadLayout(400f, 300f, scrollEdge = 24f)
        down(0, 0, 390f, 100f)
        var t = 0L
        for (step in 1..10) {
            t += 10
            // Sideways movement in the strip is not horizontal scrolling.
            move(t, point(0, 390f - step, 100f + 4f * step))
        }
        // Two samples reach the 6 dp slop.
        assertEquals(8 * 4 * 3f, out.wheelV, 0.01f)
        assertEquals(0f, out.wheelH, 0f)
        assertEquals(0, out.moves)
        engine.up(t + 200, 0)

        down(5000, 0, 390f, 100f)
        engine.up(5050, 0)
        assertTrue(out.buttons.isEmpty())
    }

    // Losing the touches

    @Test
    fun cancelLetsGoOfEverythingWithoutAClick() {
        engine.layout = PadLayout(400f, 300f, PadLayout.Strip.BOTTOM, stripSize = 72f)
        down(0, 5, 50f, 280f)
        down(10, 0, 100f, 100f)
        engine.cancel(30)
        assertEquals(listOf(1, 0), out.buttons)
        // The pointers are gone; a new touch starts clean.
        val up = tap(1000)
        assertEquals(listOf(1, 0, 1), out.buttons)
        engine.tick(up + 180)
        assertEquals(listOf(1, 0, 1, 0), out.buttons)
    }

    @Test
    fun resetEndsAPinchAndReleasesThePenButtons() {
        twoDown()
        var t = 5L
        for (step in 1..4) {
            t += 10
            move(t, point(0, 100f - 5f * step, 100f), point(1, 160f + 5f * step, 100f))
        }
        engine.pen(t + 5, 10f, 10f, near = true, tip = true, side = false)
        engine.reset()
        assertEquals(listOf(true, false), out.zooms)
        assertEquals(listOf(1, 0), out.buttons)
        assertFalse(engine.busy)
    }
}
