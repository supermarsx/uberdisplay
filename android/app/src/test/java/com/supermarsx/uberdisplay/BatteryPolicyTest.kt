package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.power.BatteryPolicy
import com.supermarsx.uberdisplay.power.BatteryPolicy.Settings
import com.supermarsx.uberdisplay.power.BatteryPolicy.State
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class BatteryPolicyTest {
    private val full = State(levelPct = 90, charging = false, systemSaver = false)
    private val low = State(levelPct = 20, charging = false, systemSaver = false)

    @Test
    fun saverFollowsTheChosenMode() {
        assertFalse(BatteryPolicy.saverActive(Settings(mode = "off"), low.copy(systemSaver = true)))
        assertTrue(BatteryPolicy.saverActive(Settings(mode = "always"), full.copy(charging = true)))
        assertFalse(BatteryPolicy.saverActive(Settings(mode = "system"), low))
        assertTrue(BatteryPolicy.saverActive(Settings(mode = "system"), full.copy(systemSaver = true)))
        assertFalse(BatteryPolicy.saverActive(Settings(mode = "nonsense"), low.copy(systemSaver = true)))
    }

    @Test
    fun belowModeUsesTheLevelAndStopsWhileCharging() {
        val settings = Settings(mode = "below", belowPct = 30)
        assertTrue(BatteryPolicy.saverActive(settings, low))
        assertTrue(BatteryPolicy.saverActive(settings, low.copy(levelPct = 30)))
        assertFalse(BatteryPolicy.saverActive(settings, low.copy(levelPct = 31)))
        assertFalse(BatteryPolicy.saverActive(settings, low.copy(charging = true)))
        // An unknown level never switches it on.
        assertFalse(BatteryPolicy.saverActive(settings, low.copy(levelPct = -1)))
        // The system's saver is a different mode.
        assertFalse(BatteryPolicy.saverActive(settings, full.copy(systemSaver = true)))
    }

    @Test
    fun limitsApplyOnlyWhileSavingAndOnlyTheChosenOnes() {
        val saving = BatteryPolicy.limits(Settings(mode = "always"), full, keepAwakeSetting = true)
        assertTrue(saving.saverActive)
        assertEquals(60, saving.maxRefreshHz)
        assertTrue(saving.dimWhenIdle)

        val notSaving = BatteryPolicy.limits(Settings(mode = "off"), low, keepAwakeSetting = true)
        assertFalse(notSaving.saverActive)
        assertNull(notSaving.maxRefreshHz)
        assertFalse(notSaving.dimWhenIdle)

        val partial = BatteryPolicy.limits(
            Settings(mode = "always", capRefresh = false, dimWhenIdle = false), full, true
        )
        assertTrue(partial.saverActive)
        assertNull(partial.maxRefreshHz)
        assertFalse(partial.dimWhenIdle)
    }

    @Test
    fun keepAwakeOnlyWhileChargingDoesNotDependOnTheSaver() {
        val settings = Settings(mode = "off", awakeOnlyCharging = true)
        assertFalse(BatteryPolicy.limits(settings, full, keepAwakeSetting = true).keepAwake)
        assertTrue(BatteryPolicy.limits(settings, full.copy(charging = true), keepAwakeSetting = true).keepAwake)
        // The Display setting still decides first.
        assertFalse(BatteryPolicy.limits(settings, full.copy(charging = true), keepAwakeSetting = false).keepAwake)
        assertTrue(BatteryPolicy.limits(Settings(mode = "off"), full, keepAwakeSetting = true).keepAwake)
    }

    @Test
    fun warningNeedsALowKnownLevelAndNoCharger() {
        val settings = Settings(warnPct = 15)
        assertTrue(BatteryPolicy.limits(settings, low.copy(levelPct = 15), true).warn)
        assertFalse(BatteryPolicy.limits(settings, low.copy(levelPct = 16), true).warn)
        assertFalse(BatteryPolicy.limits(settings, low.copy(levelPct = 5, charging = true), true).warn)
        assertFalse(BatteryPolicy.limits(settings, low.copy(levelPct = -1), true).warn)
        assertFalse(BatteryPolicy.limits(Settings(warnPct = 0), low.copy(levelPct = 0), true).warn)
    }

    @Test
    fun idleStopNeedsTheLimitTheWaitAndNoPc() {
        val settings = Settings(idleStopMin = 15)
        assertFalse(BatteryPolicy.idleStopDue(settings, linked = false, waitedMs = 14 * 60_000L))
        assertTrue(BatteryPolicy.idleStopDue(settings, linked = false, waitedMs = 15 * 60_000L))
        assertFalse(BatteryPolicy.idleStopDue(settings, linked = true, waitedMs = 60 * 60_000L))
        assertFalse(BatteryPolicy.idleStopDue(Settings(idleStopMin = 0), linked = false, waitedMs = Long.MAX_VALUE))
    }

    @Test
    fun refreshRateIsCappedOrLeftToTheSetting() {
        val rates = listOf(60f, 90f, 120f)
        assertEquals(120f, BatteryPolicy.pickRefresh(rates, highRefresh = true, capHz = null))
        assertNull(BatteryPolicy.pickRefresh(rates, highRefresh = false, capHz = null))
        assertEquals(60f, BatteryPolicy.pickRefresh(rates, highRefresh = true, capHz = 60))
        // 59.94 and 60.0 both count as 60.
        assertEquals(60f, BatteryPolicy.pickRefresh(listOf(59.94f, 60f, 120f), true, 60))
        // A panel with nothing at or under the cap gets its slowest rate.
        assertEquals(90f, BatteryPolicy.pickRefresh(listOf(90f, 120f), true, 60))
        assertNull(BatteryPolicy.pickRefresh(emptyList(), true, 60))
    }
}
