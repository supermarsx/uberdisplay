package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.HostActionTracker
import com.supermarsx.uberdisplay.input.MacroHistory
import com.supermarsx.uberdisplay.input.MacroResult
import com.supermarsx.uberdisplay.input.MacroTileFeedback
import com.supermarsx.uberdisplay.input.TilePhase
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** What a tile shows through a press: pressed, sent, running, and how it ended. */
class MacroTileFeedbackTest {
    private fun feedback() = MacroTileFeedback(sentMs = 200, okMs = 1000, failedMs = 4000, busyMs = 1500)

    @Test
    fun aTileNobodyTouchedIsIdle() {
        val look = feedback().look("a", 5000)
        assertEquals(TilePhase.IDLE, look.phase)
        assertFalse(look.pressed)
        assertNull(look.toggle)
        assertNull(look.pulse)
        assertNull(look.result)
    }

    @Test
    fun pressedShowsAtOnceAndEndsWithTheFinger() {
        val f = feedback()
        f.down("a")
        assertTrue(f.look("a", 0).pressed)
        assertEquals(TilePhase.IDLE, f.look("a", 0).phase)
        f.up("a")
        assertFalse(f.look("a", 1).pressed)
        // Another tile is not affected.
        assertFalse(f.look("b", 0).pressed)
    }

    @Test
    fun aShortcutIsSentAndThenIdleAgain() {
        val f = feedback()
        f.down("a")
        f.sent("a", 1000, awaiting = false)
        f.up("a")
        assertEquals(TilePhase.SENT, f.look("a", 1000).phase)
        assertEquals(0.5f, f.look("a", 1100).progress, 0.001f)
        assertEquals(MacroResult.SENT, f.look("a", 1100).result)
        assertTrue(f.animating(1100))
        assertEquals(TilePhase.IDLE, f.look("a", 1200).phase)
        assertFalse(f.animating(1200))
    }

    @Test
    fun aHostActionRunsUntilThePcAnswers() {
        val f = feedback()
        f.sent("h", 1000, awaiting = true)
        assertEquals(TilePhase.SENT, f.look("h", 1100).phase)
        assertEquals(TilePhase.RUNNING, f.look("h", 1200).phase)
        assertNull(f.look("h", 2999).elapsedSeconds)
        // From two seconds on the tile says how long it has been.
        assertEquals(2, f.look("h", 3000).elapsedSeconds)
        assertEquals(17, f.look("h", 18_900).elapsedSeconds)
        assertEquals(TilePhase.RUNNING, f.look("h", 25_000).phase)
        assertTrue(f.animating(25_000))

        f.result("h", MacroResult.OK, "", 0, 26_000)
        assertEquals(TilePhase.OK, f.look("h", 26_000).phase)
        assertEquals(0.5f, f.look("h", 26_500).progress, 0.001f)
        assertEquals(TilePhase.IDLE, f.look("h", 27_000).phase)
        assertEquals(MacroResult.OK to "", f.lastResult("h"))
    }

    @Test
    fun aFailureStaysWithThePcsMessage() {
        val f = feedback()
        f.sent("h", 0, awaiting = true)
        f.result("h", MacroResult.FAILED, "exit code 2", 0, 500)
        val look = f.look("h", 2000)
        assertEquals(TilePhase.FAILED, look.phase)
        assertEquals("exit code 2", look.message)
        assertEquals(MacroResult.FAILED, look.result)
        assertEquals(TilePhase.IDLE, f.look("h", 4500).phase)
        assertEquals("", f.look("h", 4500).message)
        // What happened can still be asked for.
        assertEquals(MacroResult.FAILED to "exit code 2", f.lastResult("h"))
        for (result in listOf(MacroResult.NOT_ALLOWED, MacroResult.UNKNOWN_ID)) {
            f.result("h", result, "", 0, 10_000)
            assertEquals(TilePhase.FAILED, f.look("h", 10_100).phase)
            assertTrue(result.isFailure)
        }
        assertFalse(MacroResult.BUSY.isFailure)
    }

    @Test
    fun busyIsAShortCooldown() {
        val f = feedback()
        f.sent("h", 0, awaiting = true)
        f.result("h", MacroResult.BUSY, "", 0, 300)
        assertEquals(TilePhase.BUSY, f.look("h", 300).phase)
        assertEquals(0.5f, f.look("h", 1050).progress, 0.001f)
        assertEquals(TilePhase.IDLE, f.look("h", 1800).phase)
    }

    @Test
    fun noAnswerEndsQuietly() {
        val f = feedback()
        f.sent("h", 0, awaiting = true)
        assertEquals(TilePhase.RUNNING, f.look("h", 20_000).phase)
        f.timeout("h")
        val look = f.look("h", 30_000)
        assertEquals(TilePhase.IDLE, look.phase)
        assertEquals("", look.message)
        assertEquals(MacroResult.NO_ANSWER, look.result)
        // A timeout for a tile that waits for nothing changes nothing.
        f.sent("k", 0, awaiting = false)
        f.timeout("k")
        assertEquals(MacroResult.SENT, f.look("k", 100).result)
    }

    @Test
    fun aToggleKeepsTheStateThePcReported() {
        val f = feedback()
        f.sent("mute", 0, awaiting = true)
        f.result("mute", MacroResult.OK, "", 2, 100)
        assertEquals(true, f.look("mute", 100).toggle)
        // Long after the flash is over.
        assertEquals(true, f.look("mute", 60_000).toggle)
        assertEquals(TilePhase.IDLE, f.look("mute", 60_000).phase)
        f.result("mute", MacroResult.OK, "", 1, 61_000)
        assertEquals(false, f.look("mute", 61_000).toggle)
        // State 0: not a toggle, or unchanged.
        f.result("mute", MacroResult.OK, "", 0, 62_000)
        assertEquals(false, f.look("mute", 62_000).toggle)
        // Without the link nobody knows the state any more.
        f.linkLost()
        assertNull(f.look("mute", 63_000).toggle)
    }

    @Test
    fun everyRepeatIsOnePulse() {
        val f = feedback()
        f.down("vol")
        f.sent("vol", 0, awaiting = false)
        assertNull(f.look("vol", 300).pulse)
        f.repeat("vol", 400)
        assertEquals(0f, f.look("vol", 400).pulse!!, 0.001f)
        assertEquals(0.5f, f.look("vol", 510).pulse!!, 0.001f)
        assertTrue(f.animating(510))
        assertNull(f.look("vol", 620).pulse)
        f.repeat("vol", 700)
        assertEquals(0f, f.look("vol", 700).pulse!!, 0.001f)
        assertTrue(f.look("vol", 700).pressed)
    }

    @Test
    fun aLostLinkEndsWhatWasRunning() {
        val f = feedback()
        f.down("h")
        f.sent("h", 0, awaiting = true)
        f.linkLost()
        val look = f.look("h", 1000)
        assertEquals(TilePhase.IDLE, look.phase)
        assertFalse(look.pressed)
        assertEquals(MacroResult.NO_ANSWER, look.result)
        f.sent("gone", 0, awaiting = true)
        f.keep(setOf("h"))
        assertNull(f.lastResult("gone"))
    }

    @Test
    fun outcomesBecomeResults() {
        assertEquals(MacroResult.OK, MacroResult.of(HostActionTracker.Outcome.OK))
        assertEquals(MacroResult.FAILED, MacroResult.of(HostActionTracker.Outcome.FAILED))
        assertEquals(MacroResult.NOT_ALLOWED, MacroResult.of(HostActionTracker.Outcome.NOT_ALLOWED))
        assertEquals(MacroResult.UNKNOWN_ID, MacroResult.of(HostActionTracker.Outcome.UNKNOWN_ID))
        assertEquals(MacroResult.BUSY, MacroResult.of(HostActionTracker.Outcome.BUSY))
    }

    @Test
    fun theHistoryKeepsTheLastTwentyNewestFirst() {
        val history = MacroHistory()
        val ids = (1..25).map { history.add(it * 1000L, "Tile $it", MacroResult.WAITING) }
        val list = history.list()
        assertEquals(20, list.size)
        assertEquals("Tile 25", list.first().label)
        assertEquals("Tile 6", list.last().label)
        history.update(ids[24], MacroResult.FAILED, "exit code 2")
        assertEquals(MacroResult.FAILED, history.list().first().result)
        assertEquals("exit code 2", history.list().first().message)
        assertEquals(25_000L, history.list().first().timeMs)
        // An answer for a press that has left the list changes nothing.
        history.update(ids[0], MacroResult.OK)
        assertEquals(20, history.list().size)
        assertTrue(history.list().drop(1).all { it.result == MacroResult.WAITING })
        history.clear()
        assertTrue(history.list().isEmpty())
    }
}
