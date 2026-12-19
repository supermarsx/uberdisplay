package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.HostActionTracker
import com.supermarsx.uberdisplay.input.HostActionTracker.Due
import com.supermarsx.uberdisplay.input.HostActionTracker.Gate
import com.supermarsx.uberdisplay.input.HostActionTracker.Outcome
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.protocol.SimplePacketReader
import com.supermarsx.uberdisplay.protocol.SimplePacketWriter
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Packets 28 `HostAction` and 29 `HostActionResult`, and the press/answer state machine. */
class HostActionTest {
    private val reader = SimplePacketReader()
    private val writer = SimplePacketWriter()

    private fun result(
        id: String,
        status: Int = 0,
        message: ByteArray? = ByteArray(0),
        version: Int = 1,
        tail: ByteArray = ByteArray(0)
    ): ByteArray {
        var out = byteArrayOf(29, version.toByte(), status.toByte(), id.toByteArray().size.toByte()) + id.toByteArray()
        if (message != null) out = out + byteArrayOf(message.size.toByte()) + message
        return out + tail
    }

    // --- packet 28 ---

    @Test
    fun aPressIsTypeVersionPhaseAndTheId() {
        val press = writer.write(Packet.HostAction(phase = DeviceProtocol.HOST_ACTION_PRESS, id = "build-1"))
        assertArrayEquals(byteArrayOf(28, 1, 0, 7) + "build-1".toByteArray(), press)
        val repeat = writer.write(Packet.HostAction(phase = DeviceProtocol.HOST_ACTION_REPEAT, id = "vol_up"))
        assertArrayEquals(byteArrayOf(28, 1, 2, 6) + "vol_up".toByteArray(), repeat)
        assertEquals(1, writer.write(Packet.HostAction(phase = DeviceProtocol.HOST_ACTION_RELEASE, id = "a"))[2].toInt())
        assertEquals(4 + 64, writer.write(Packet.HostAction(id = "x".repeat(64))).size)
    }

    @Test
    fun anIdThatNamesNoButtonIsNeverWritten() {
        for (bad in listOf("", "a b", "a/b", "a.b", "\u00e4", "..\\x", "a;b", "\$(x)", "x".repeat(65))) {
            assertEquals(bad, 0, writer.write(Packet.HostAction(id = bad)).size)
            assertFalse(bad, DeviceProtocol.isActionId(bad))
        }
        assertTrue(DeviceProtocol.isActionId("Build_2-fast"))
    }

    @Test
    fun hostActionsAreBitFourOfTheHostsFlags() {
        assertEquals(0x10, DeviceProtocol.CAP_FLAG_HOST_ACTIONS)
        // The device's own flags are a separate set and do not claim the bit.
        assertEquals(0, DeviceProtocol.CLIENT_CAP_FLAGS and DeviceProtocol.CAP_FLAG_HOST_ACTIONS)
        assertEquals(28, com.supermarsx.uberdisplay.protocol.ProtocolDataTypes.HOST_ACTION)
        assertEquals(29, com.supermarsx.uberdisplay.protocol.ProtocolDataTypes.HOST_ACTION_RESULT)
    }

    // --- packet 29 ---

    @Test
    fun readsStatusIdAndMessage() {
        val packet = reader.read(result("build-1", 3, "exit code 2".toByteArray())) as Packet.HostActionResult
        assertEquals(1, packet.version)
        assertEquals(DeviceProtocol.HOST_RESULT_FAILED, packet.status)
        assertEquals("build-1", packet.id)
        assertEquals("exit code 2", packet.message)
        assertEquals(0, packet.state)
        assertEquals("", packet.page)
        val ok = reader.read(result("a")) as Packet.HostActionResult
        assertEquals(Packet.HostActionResult(1, 0, "a", ""), ok)
    }

    @Test
    fun aHigherVersionAndTrailingBytesAreAccepted() {
        val tail = byteArrayOf(2, 7) + "Editing".toByteArray() + byteArrayOf(7) + "Brushes".toByteArray() +
            byteArrayOf(9, 9, 9)
        val packet = reader.read(result("mute", 0, "on".toByteArray(), version = 4, tail = tail)) as Packet.HostActionResult
        assertEquals(4, packet.version)
        assertEquals("mute", packet.id)
        assertEquals("on", packet.message)
        assertEquals(2, packet.state)
        assertEquals("Editing", packet.group)
        assertEquals("Brushes", packet.page)
        // A tail cut short is read as far as it is whole.
        val cut = reader.read(result("mute", tail = byteArrayOf(1, 9, 'E'.code.toByte()))) as Packet.HostActionResult
        assertEquals(1, cut.state)
        assertEquals("", cut.group)
    }

    @Test
    fun truncatedPacketsAreDropped() {
        assertNull(reader.read(byteArrayOf(29)))
        assertNull(reader.read(byteArrayOf(29, 1, 0)))
        // Announces 9 id bytes, carries 3.
        assertNull(reader.read(byteArrayOf(29, 1, 0, 9) + "abc".toByteArray()))
        // The message length is missing.
        assertNull(reader.read(result("abc", message = null)))
        // Announces 20 message bytes, carries 2.
        assertNull(reader.read(byteArrayOf(29, 1, 0, 1, 'a'.code.toByte(), 20, 'o'.code.toByte(), 'k'.code.toByte())))
        assertNull(reader.read(result("abc", version = 0)))
    }

    @Test
    fun overLongFieldsAndBadIdsAreDropped() {
        assertNull(reader.read(result("x".repeat(65))))
        assertNull(reader.read(result("a", message = ByteArray(97) { 'm'.code.toByte() })))
        assertTrue(reader.read(result("a", message = ByteArray(96) { 'm'.code.toByte() })) is Packet.HostActionResult)
        for (bad in listOf("a b", "a/b", "..", "\u00e4", "a\u0000")) assertNull(bad, reader.read(result(bad)))
        // The message is shown, so it is cleaned like a name.
        val packet = reader.read(result("a", 3, "line\none\u0007".toByteArray())) as Packet.HostActionResult
        assertEquals("line one", packet.message)
    }

    @Test
    fun anEmptyIdIsThePageSwitch() {
        val tail = byteArrayOf(0, 0, 4) + "Main".toByteArray()
        val packet = reader.read(result("", tail = tail)) as Packet.HostActionResult
        assertEquals("", packet.id)
        assertEquals("Main", packet.page)
        // It answers no press.
        assertNull(HostActionTracker().result(packet))
    }

    // --- the state machine ---

    private val flag = DeviceProtocol.CAP_FLAG_HOST_ACTIONS

    @Test
    fun onlyAHostThatSetTheFlagIsSentAnything() {
        assertEquals(Gate.NOT_CONNECTED, HostActionTracker.gate(false, flag))
        assertEquals(Gate.NEEDS_HOST, HostActionTracker.gate(true, null))
        assertEquals(Gate.NEEDS_HOST, HostActionTracker.gate(true, 0x0F))
        assertEquals(Gate.READY, HostActionTracker.gate(true, 0x1F))
        val tracker = HostActionTracker()
        assertNull(tracker.press("a", false, 0, Gate.NEEDS_HOST))
        assertNull(tracker.press("a", false, 0, Gate.NOT_CONNECTED))
        assertNull(tracker.release("a"))
        assertNull(tracker.nextDue())
        assertNull(tracker.press("not an id", false, 0, Gate.READY))
    }

    @Test
    fun pressThenReleaseAndTheAnswerFlashesTheButton() {
        val tracker = HostActionTracker()
        assertEquals(Packet.HostAction(1, 0, "build"), tracker.press("build", false, 1000, Gate.READY))
        // Down once: a second finger on the same button sends nothing.
        assertNull(tracker.press("build", false, 1001, Gate.READY))
        assertTrue(tracker.isPending("build"))
        assertEquals(Packet.HostAction(1, 1, "build"), tracker.release("build"))
        assertNull(tracker.release("build"))
        val flash = tracker.result(Packet.HostActionResult(1, 3, "build", "exit code 2"))
        assertEquals(HostActionTracker.Flash("build", Outcome.FAILED, "exit code 2", 0), flash)
        assertFalse(tracker.isPending("build"))
        // The same answer again belongs to nothing.
        assertNull(tracker.result(Packet.HostActionResult(1, 0, "build", "")))
        assertNull(tracker.result(Packet.HostActionResult(1, 0, "other", "")))
    }

    @Test
    fun statusesMapToOutcomes() {
        assertEquals(Outcome.OK, HostActionTracker.outcome(0))
        assertEquals(Outcome.UNKNOWN_ID, HostActionTracker.outcome(1))
        assertEquals(Outcome.NOT_ALLOWED, HostActionTracker.outcome(2))
        assertEquals(Outcome.FAILED, HostActionTracker.outcome(3))
        assertEquals(Outcome.BUSY, HostActionTracker.outcome(4))
        assertEquals(Outcome.FAILED, HostActionTracker.outcome(77))
    }

    @Test
    fun noAnswerInTimeIsForgottenQuietly() {
        assertEquals(30_000L, HostActionTracker.RESULT_TIMEOUT_MS)
        val tracker = HostActionTracker(timeoutMs = 3000)
        tracker.press("slow", false, 1000, Gate.READY)
        tracker.release("slow")
        assertEquals(4000L, tracker.nextDue())
        assertTrue(tracker.poll(3999).isEmpty())
        assertEquals(listOf<Due>(Due.TimedOut("slow")), tracker.poll(4000))
        assertNull(tracker.nextDue())
        // An answer after that is not shown.
        assertNull(tracker.result(Packet.HostActionResult(1, 3, "slow", "late")))
    }

    @Test
    fun aHeldButtonRepeatsOnlyWhenItSaysSo() {
        val tracker = HostActionTracker(repeatDelayMs = 400, repeatIntervalMs = 100)
        tracker.press("plain", false, 0, Gate.READY)
        tracker.press("vol", true, 0, Gate.READY)
        assertEquals(400L, tracker.nextDue())
        assertTrue(tracker.poll(399).isEmpty())
        assertEquals(listOf<Due>(Due.Repeat(Packet.HostAction(1, 2, "vol"))), tracker.poll(400))
        assertEquals(500L, tracker.nextDue())
        // A poll that comes late sends one repeat, not three.
        assertEquals(1, tracker.poll(800).size)
        assertEquals(900L, tracker.nextDue())
        assertEquals(Packet.HostAction(1, 1, "vol"), tracker.release("vol"))
        assertTrue(tracker.poll(1000).filterIsInstance<Due.Repeat>().isEmpty())
    }

    @Test
    fun leavingReleasesWhatIsHeldAndALostLinkSendsNothing() {
        val tracker = HostActionTracker()
        tracker.press("a", true, 0, Gate.READY)
        tracker.press("b", false, 0, Gate.READY)
        assertEquals(
            listOf(Packet.HostAction(1, 1, "a"), Packet.HostAction(1, 1, "b")), tracker.releaseAll()
        )
        assertFalse(tracker.isHeld("a"))
        tracker.press("c", true, 0, Gate.READY)
        tracker.reset()
        assertTrue(tracker.releaseAll().isEmpty())
        assertNull(tracker.nextDue())
        assertFalse(tracker.isPending("c"))
    }

    @Test
    fun aButtonMayBringItsOwnRepeatInterval() {
        val tracker = HostActionTracker(timeoutMs = 60_000, repeatDelayMs = 400, repeatIntervalMs = 100)
        tracker.press("slow", true, 0, Gate.READY, intervalMs = 1000)
        tracker.press("usual", true, 0, Gate.READY)
        assertEquals(2, tracker.poll(400).size)
        // The pad's interval for one, the button's own for the other.
        assertEquals(listOf("usual"), tracker.poll(500).map { (it as Due.Repeat).packet.id })
        assertEquals(listOf("usual"), tracker.poll(1000).map { (it as Due.Repeat).packet.id })
        assertEquals(setOf("slow", "usual"), tracker.poll(1400).map { (it as Due.Repeat).packet.id }.toSet())
    }
}
