package com.supermarsx.uberdisplay

import android.view.KeyEvent
import com.supermarsx.uberdisplay.input.KeyKind
import com.supermarsx.uberdisplay.input.KeyboardLayouts
import com.supermarsx.uberdisplay.input.Macro
import com.supermarsx.uberdisplay.input.PenMath
import com.supermarsx.uberdisplay.input.PenProcessor
import com.supermarsx.uberdisplay.input.PenSettings
import com.supermarsx.uberdisplay.ui.SessionUi
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MacroParseTest {
    @Test
    fun parsesChordsAndSteps() {
        assertEquals(
            listOf(listOf(KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_C)),
            Macro.parse("Ctrl+C")
        )
        assertEquals(
            listOf(
                listOf(KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_K),
                listOf(KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_S)
            ),
            Macro.parse(" ctrl + k , CTRL+S ")
        )
    }

    @Test
    fun namesAreCaseInsensitiveAndCoverFunctionKeys() {
        assertEquals(listOf(listOf(KeyEvent.KEYCODE_F12)), Macro.parse("F12"))
        assertEquals(listOf(listOf(KeyEvent.KEYCODE_META_LEFT, KeyEvent.KEYCODE_D)), Macro.parse("Win+d"))
        assertEquals(listOf(listOf(KeyEvent.KEYCODE_0 + 7)), Macro.parse("7"))
    }

    @Test
    fun blankIsNoStepsAndUnknownIsInvalid() {
        assertEquals(emptyList<List<Int>>(), Macro.parse("  "))
        assertNull(Macro.parse("Ctrl+Banana"))
        assertNull(Macro.parse("Ctrl+"))
        assertNull(Macro.parse("Ctrl++"))
        assertFalse(Macro.isValid("hyper+x"))
        assertTrue(Macro.isValid("Ctrl+plus"))
    }
}

class PenMathTest {
    @Test
    fun pressureRangeAndCurve() {
        val ranged = PenSettings(pressureMin = 0.2f, pressureMax = 0.8f)
        assertEquals(0f, PenMath.shapePressure(0.1f, ranged), 1e-6f)
        assertEquals(0.5f, PenMath.shapePressure(0.5f, ranged), 1e-6f)
        assertEquals(1f, PenMath.shapePressure(0.95f, ranged), 1e-6f)

        val soft = PenSettings(pressureGamma = PenMath.gammaFor("soft"))
        val firm = PenSettings(pressureGamma = PenMath.gammaFor("firm"))
        assertTrue(PenMath.shapePressure(0.5f, soft) > 0.5f)
        assertTrue(PenMath.shapePressure(0.5f, firm) < 0.5f)
        assertEquals(1f, PenMath.gammaFor("nonsense"), 0f)
    }

    @Test
    fun wireConversionsStayInRange() {
        assertEquals(0, PenMath.pressureToWire(0f))
        assertEquals(PenMath.WIRE_MAX, PenMath.pressureToWire(1f))
        assertEquals(PenMath.WIRE_MAX, PenMath.tiltToWire(3f))
        assertEquals(0, PenMath.tiltToWire(-1f))
        assertEquals(-PenMath.WIRE_MAX, PenMath.rotationToWire(-Math.PI.toFloat() * 2))
        assertEquals(0, PenMath.rotationToWire(0f))
    }

    @Test
    fun normalizeCoversTheSurfaceAndHonoursMargins() {
        assertEquals(0, PenMath.normalize(0f, 1000, 0f))
        assertEquals(PenMath.WIRE_MAX, PenMath.normalize(1000f, 1000, 0f))
        assertEquals((PenMath.WIRE_MAX / 2).toFloat(), PenMath.normalize(500f, 1000, 0f).toFloat(), 1f)
        // With a 10 % margin the active area is 100..900.
        assertEquals(0, PenMath.normalize(50f, 1000, 0.1f))
        assertEquals(0, PenMath.normalize(100f, 1000, 0.1f))
        assertEquals(PenMath.WIRE_MAX, PenMath.normalize(900f, 1000, 0.1f))
        assertEquals(PenMath.WIRE_MAX, PenMath.normalize(5000f, 1000, 0.1f))
        assertEquals(0, PenMath.normalize(10f, 0, 0f))
    }

    @Test
    fun offsetUnitsAreHalfDp() {
        assertEquals(6f, PenMath.offsetToPx(4, 3f), 1e-6f)
        assertEquals(4, PenMath.pxToOffset(6f, 3f))
        assertEquals(PenMath.OFFSET_LIMIT, PenMath.pxToOffset(10_000f, 2f))
        assertEquals(-PenMath.OFFSET_LIMIT, PenMath.pxToOffset(-10_000f, 2f))
        assertEquals(0, PenMath.pxToOffset(5f, 0f))
    }

    @Test
    fun calibrationTakesTheMeanErrorTowardsTheTarget() {
        val targets = listOf(floatArrayOf(100f, 100f), floatArrayOf(300f, 200f))
        // The pen reports 4 px right of and 2 px above where it was aimed.
        val tapped = listOf(floatArrayOf(104f, 98f), floatArrayOf(304f, 198f))
        assertEquals(-4 to 2, PenMath.offsetFromTaps(targets, tapped, 2f))
        assertEquals(0 to 0, PenMath.offsetFromTaps(emptyList(), emptyList(), 2f))
    }

    @Test
    fun processorAppliesOffsetAndKeepsContactAboveZero() {
        val pen = PenProcessor(PenSettings(offsetXPx = 5f, offsetYPx = -3f, pressureMin = 0.5f))
        pen.process(10f, 10f, 0.1f, contact = true)
        assertEquals(15f, pen.x, 1e-6f)
        assertEquals(7f, pen.y, 1e-6f)
        // Below the minimum, but the tip is down: must not read as a lift.
        assertEquals(PenProcessor.MIN_CONTACT_PRESSURE, pen.pressure, 1e-9f)
        pen.process(10f, 10f, 0.9f, contact = false)
        assertEquals(0f, pen.pressure, 0f)
    }

    @Test
    fun processorSmoothsPositionAndForgetsOnReset() {
        val pen = PenProcessor(PenSettings(positionSmoothing = 0.5f, pressureSmoothing = 0.5f))
        pen.process(0f, 0f, 1f, contact = true)
        assertEquals(0.5f, pen.pressure, 1e-6f)
        pen.process(100f, 0f, 1f, contact = true)
        assertEquals(50f, pen.x, 1e-4f)
        assertEquals(0.75f, pen.pressure, 1e-6f)
        pen.liftPressure()
        pen.process(100f, 0f, 1f, contact = true)
        assertEquals(0.5f, pen.pressure, 1e-6f)
        pen.reset()
        pen.process(400f, 0f, 1f, contact = true)
        assertEquals(400f, pen.x, 1e-4f)
    }
}

class KeyboardLayoutsTest {
    private fun rowWidths(name: String): List<Float> =
        KeyboardLayouts.build(name).map { row -> row.sumOf { it.width.toDouble() }.toFloat() }

    @Test
    fun everyRowOfALayoutHasTheSameWidth() {
        val expected = mapOf("full" to 23f, "tkl" to 18.5f, "75" to 15f, "60" to 15f, "phone" to 12f)
        for ((name, width) in expected) {
            rowWidths(name).forEachIndexed { index, sum ->
                assertEquals("$name row $index", width, sum, 1e-3f)
            }
        }
    }

    @Test
    fun numpadRowsAreFourWideWithAGapUnderEachTallKey() {
        val rows = KeyboardLayouts.build("numpad")
        rowWidths("numpad").forEachIndexed { index, sum -> assertEquals("numpad row $index", 4f, sum, 1e-3f) }
        var tall = 0
        rows.forEachIndexed { index, row ->
            var x = 0f
            for (key in row) {
                if (key.rows > 1) {
                    tall++
                    assertEquals(2, key.rows)
                    // The row below must leave the same cell empty for the key to grow into.
                    var belowX = 0f
                    val below = rows[index + 1].first { candidate ->
                        val here = belowX
                        belowX += candidate.width
                        here == x
                    }
                    assertEquals(KeyKind.GAP, below.kind)
                    assertEquals(key.width, below.width, 0f)
                }
                x += key.width
            }
        }
        assertEquals("numpad + and Enter", 2, tall)
    }

    @Test
    fun layoutsWithoutAFunctionRowReachF1ToF12ThroughFn() {
        for (name in listOf("60", "phone")) {
            assertFalse(KeyboardLayouts.hasFunctionRow(name))
            val keys = KeyboardLayouts.build(name).flatten()
            assertTrue("$name has Fn", keys.any { it.kind == KeyKind.FN })
            val reachable = keys.map { it.fnCode }.toSet()
            for (f in 0 until 12) {
                assertTrue("$name F${f + 1}", (KeyEvent.KEYCODE_F1 + f) in reachable)
            }
        }
    }

    @Test
    fun phoneLayoutCanTypeBracketsAndBacktick() {
        val keys = KeyboardLayouts.build("phone").flatten()
        val reachable = keys.flatMap { listOf(it.code, it.fnCode) }.toSet()
        for (code in listOf(
            KeyEvent.KEYCODE_LEFT_BRACKET, KeyEvent.KEYCODE_RIGHT_BRACKET, KeyEvent.KEYCODE_GRAVE
        )) {
            assertTrue("code $code", code in reachable)
        }
    }

    @Test
    fun everyNamedLayoutBuildsAndAutoPicksByWidth() {
        for (name in KeyboardLayouts.NAMES) assertTrue(name, KeyboardLayouts.build(name).isNotEmpty())
        assertEquals("phone", KeyboardLayouts.forWidth(360f))
        assertEquals("75", KeyboardLayouts.forWidth(700f))
        assertEquals("tkl", KeyboardLayouts.forWidth(900f))
        assertEquals("full", KeyboardLayouts.forWidth(1280f))
        assertNotNull(KeyboardLayouts.build("unknown"))
    }
}

class RotateOrderTest {
    @Test
    fun firstTapFromAutoAlwaysTurnsTheScreen() {
        assertEquals("portrait", SessionUi.nextOrientation("auto", landscapeNow = true))
        assertEquals("landscape", SessionUi.nextOrientation("auto", landscapeNow = false))
        assertEquals("landscape", SessionUi.nextOrientation(null, landscapeNow = false))
    }

    @Test
    fun cyclesThroughFixedOrientationsBackToAuto() {
        assertEquals("portrait", SessionUi.nextOrientation("landscape", true))
        assertEquals("landscape_reverse", SessionUi.nextOrientation("portrait", false))
        assertEquals("portrait_reverse", SessionUi.nextOrientation("landscape_reverse", true))
        assertEquals("auto", SessionUi.nextOrientation("portrait_reverse", false))
    }
}
