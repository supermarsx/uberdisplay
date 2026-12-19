package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.ui.RefreshMode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RefreshModeTest {
    private val fast = listOf(60f, 90f, 120f, 144f, 165f, 240f)

    @Test
    fun automaticPicksTheFastestRateWhateverItIs() {
        assertEquals(240f, RefreshMode.pick(fast, RefreshMode.AUTO, null))
        assertEquals(240f, RefreshMode.pick(fast, null, null))
        assertEquals(240f, RefreshMode.pick(fast.reversed(), "nonsense", null))
        assertEquals(120f, RefreshMode.pick(listOf(60f, 120f), RefreshMode.AUTO, null))
        assertEquals(60f, RefreshMode.pick(listOf(60f), RefreshMode.AUTO, null))
        // Nothing stops at 240.
        assertEquals(480f, RefreshMode.pick(fast + listOf(360f, 480f), RefreshMode.AUTO, null))
        assertNull(RefreshMode.pick(emptyList(), RefreshMode.AUTO, null))
    }

    @Test
    fun aChosenRateIsUsedWhenTheDisplayHasIt() {
        for (hz in listOf(60, 90, 120, 144, 165, 240)) {
            assertEquals(hz.toFloat(), RefreshMode.pick(fast, hz.toString(), null))
        }
        // 59.94 counts as 60, and the exact 60.0 wins when both exist.
        assertEquals(59.94f, RefreshMode.pick(listOf(59.94f, 119.88f), "60", null))
        assertEquals(60f, RefreshMode.pick(listOf(59.94f, 60f, 120f), "60", null))
        assertEquals(239.76f, RefreshMode.pick(listOf(60f, 239.76f), "240", null))
    }

    @Test
    fun aChosenRateThatIsMissingFallsToTheNextSlowerOne() {
        assertTrue(RefreshMode.missing(listOf(60f, 90f, 120f), "240"))
        assertFalse(RefreshMode.missing(fast, "240"))
        assertFalse(RefreshMode.missing(fast, RefreshMode.AUTO))
        // Chosen on a 240 Hz device, applied on a 120 Hz one.
        assertEquals(120f, RefreshMode.pick(listOf(60f, 90f, 120f), "240", null))
        assertEquals(144f, RefreshMode.pick(fast, "150", null))
        // Nothing at or under the chosen rate: the slowest the display has.
        assertEquals(90f, RefreshMode.pick(listOf(90f, 120f), "60", null))
        assertNull(RefreshMode.pick(emptyList(), "240", null))
    }

    @Test
    fun theSaverCapLimitsAutomaticAndChosenRates() {
        assertEquals(60f, RefreshMode.pick(fast, RefreshMode.AUTO, 60))
        assertEquals(60f, RefreshMode.pick(fast, "240", 60))
        assertEquals(60f, RefreshMode.pick(fast, "60", 60))
        assertEquals(120f, RefreshMode.pick(fast, RefreshMode.AUTO, 120))
        // A choice under the cap is left alone.
        assertEquals(90f, RefreshMode.pick(fast, "90", 120))
        assertEquals(60f, RefreshMode.pick(listOf(59.94f, 60f, 240f), RefreshMode.AUTO, 60))
        // Every rate is above the cap: the slowest one.
        assertEquals(90f, RefreshMode.pick(listOf(90f, 120f, 240f), RefreshMode.AUTO, 60))
        assertEquals(90f, RefreshMode.pick(listOf(90f, 120f, 240f), "240", 60))
    }

    @Test
    fun theListOfferedIsTheDisplaysOwnRates() {
        assertEquals(listOf(60, 90, 120, 144, 165, 240), RefreshMode.rates(fast.shuffled(java.util.Random(1))))
        assertEquals(listOf(60, 120), RefreshMode.rates(listOf(59.94f, 60f, 119.88f, 120f, 0f, Float.NaN)))
        assertEquals(
            listOf("auto", "60", "90", "120", "144", "165", "240"),
            RefreshMode.values(fast)
        )
        assertEquals(listOf("auto"), RefreshMode.values(emptyList()))
        assertEquals(listOf("auto", "48", "360", "480"), RefreshMode.values(listOf(480f, 48f, 360f)))
    }

    @Test
    fun storedValuesReadAsARateOrAutomatic() {
        assertNull(RefreshMode.chosenHz(RefreshMode.AUTO))
        assertNull(RefreshMode.chosenHz(null))
        assertNull(RefreshMode.chosenHz(""))
        assertNull(RefreshMode.chosenHz("0"))
        assertNull(RefreshMode.chosenHz("-60"))
        assertEquals(240, RefreshMode.chosenHz("240"))
        assertEquals(144, RefreshMode.chosenHz(" 144 "))
    }

    @Test
    fun theOldSwitchMovesOverOnce() {
        // On was "the fastest rate"; off becomes 60, or the slowest rate where there is no 60.
        assertEquals(RefreshMode.AUTO, RefreshMode.migrate(current = null, legacy = true))
        assertEquals("60", RefreshMode.migrate(current = null, legacy = false))
        assertEquals(60f, RefreshMode.pick(fast, RefreshMode.migrate(null, false), null))
        assertEquals(90f, RefreshMode.pick(listOf(90f, 120f), RefreshMode.migrate(null, false), null))
        assertEquals(240f, RefreshMode.pick(fast, RefreshMode.migrate(null, true), null))
        // A switch never touched stores nothing (automatic is the default), and a choice
        // already made is kept.
        assertNull(RefreshMode.migrate(current = null, legacy = null))
        assertNull(RefreshMode.migrate(current = "144", legacy = false))
        assertNull(RefreshMode.migrate(current = RefreshMode.AUTO, legacy = false))
    }
}
