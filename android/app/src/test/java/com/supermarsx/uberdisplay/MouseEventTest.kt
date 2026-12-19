package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.touchpad.MouseCoalescer
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.FramedPacketWriter
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.protocol.SimplePacketReader
import com.supermarsx.uberdisplay.protocol.SimplePacketWriter
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Wire layout of data type 27 and how motion is collected into packets. */
class MouseEventTest {
    private val writer = SimplePacketWriter()
    private val reader = SimplePacketReader()

    private fun bytes(vararg values: Int) = ByteArray(values.size) { values[it].toByte() }

    private val sample = Packet.MouseEvent(
        version = 1,
        buttons = DeviceProtocol.MOUSE_LEFT or DeviceProtocol.MOUSE_MIDDLE,
        dx = 300,
        dy = -2,
        wheelV = 120,
        wheelH = -45,
        flags = DeviceProtocol.MOUSE_FLAG_PRECISE
    )

    private val sampleBytes = bytes(
        27, 1,
        0x05, // left + middle
        0x2C, 0x01, // dx 300
        0xFE, 0xFF, // dy -2
        0x78, 0x00, // one notch up
        0xD3, 0xFF, // 45 units left
        0x01 // precise
    )

    @Test
    fun writesTheDocumentedLayout() {
        assertArrayEquals(sampleBytes, writer.write(sample))
    }

    @Test
    fun readsBackWhatItWrote() {
        assertEquals(sample, reader.read(sampleBytes))
        // Bytes of a later version after the known fields are ignored.
        assertEquals(sample.copy(version = 2), reader.read(sampleBytes.also { it[1] = 2 } + bytes(9, 9)))
    }

    @Test
    fun dropsAPacketCutShort() {
        for (length in 1 until sampleBytes.size) {
            assertNull("length $length", reader.read(sampleBytes.copyOf(length)))
        }
    }

    @Test
    fun everyButtonBitAndTheExtremesSurviveTheRoundTrip() {
        val all = Packet.MouseEvent(
            buttons = 0x1F, dx = 32767, dy = -32768, wheelV = -32768, wheelH = 32767, flags = 0
        )
        assertEquals(all, reader.read(writer.write(all)))
        assertEquals(Packet.MouseEvent(), reader.read(writer.write(Packet.MouseEvent())))
    }

    @Test
    fun valuesBeyondSixteenBitsAreClampedWhenWritten() {
        val back = reader.read(writer.write(Packet.MouseEvent(dx = 100_000, dy = -100_000))) as Packet.MouseEvent
        assertEquals(32767, back.dx)
        assertEquals(-32768, back.dy)
    }

    @Test
    fun goesThroughTheFramedWriter() {
        // Whatever the framing adds, the packet bytes are at its end.
        val framed = FramedPacketWriter().write(sample)
        assertTrue(framed.size >= sampleBytes.size)
        assertArrayEquals(sampleBytes, framed.copyOfRange(framed.size - sampleBytes.size, framed.size))
    }

    @Test
    fun theButtonBitsAreTheDocumentedOnes() {
        assertEquals(1, DeviceProtocol.MOUSE_LEFT)
        assertEquals(2, DeviceProtocol.MOUSE_RIGHT)
        assertEquals(4, DeviceProtocol.MOUSE_MIDDLE)
        assertEquals(8, DeviceProtocol.MOUSE_BACK)
        assertEquals(16, DeviceProtocol.MOUSE_FORWARD)
        assertEquals(0x8, DeviceProtocol.CAP_FLAG_MOUSE)
    }

    // Coalescing

    private val frameNs = 8_333_333L

    @Test
    fun manyMovesInOneFrameBecomeOnePacket() {
        val c = MouseCoalescer()
        repeat(7) { c.addMotion(3f, -1f) }
        assertEquals(Packet.MouseEvent(dx = 21, dy = -7), c.frame(0))
        assertFalse(c.pending)
        assertNull(c.frame(frameNs))
    }

    @Test
    fun nothingIsSentForLessThanOneCountAndTheRestIsCarried() {
        val c = MouseCoalescer()
        c.addMotion(0.375f, 0f)
        assertNull(c.frame(0))
        c.addMotion(0.375f, 0f)
        assertNull(c.frame(frameNs))
        c.addMotion(0.375f, 0f)
        // 1.125 collected: one count goes out, 0.125 stays.
        assertEquals(1, c.frame(2 * frameNs)!!.dx)
        c.addMotion(0.875f, 0f)
        assertEquals(1, c.frame(3 * frameNs)!!.dx)
        assertFalse(c.pending)
    }

    @Test
    fun negativeFractionsRoundTowardsZero() {
        val c = MouseCoalescer()
        c.addMotion(-1.5f, -0.75f)
        val packet = c.frame(0)!!
        assertEquals(-1, packet.dx)
        assertEquals(0, packet.dy)
        c.addMotion(-0.5f, -0.25f)
        val next = c.frame(frameNs)!!
        assertEquals(-1, next.dx)
        assertEquals(-1, next.dy)
    }

    @Test
    fun whatDoesNotFitSixteenBitsIsCarriedToTheNextFrames() {
        val c = MouseCoalescer()
        c.addMotion(70_000f, -40_000f)
        val first = c.frame(0)!!
        assertEquals(32767, first.dx)
        assertEquals(-32767, first.dy)
        assertTrue(c.pending)
        val second = c.frame(frameNs)!!
        assertEquals(32767, second.dx)
        assertEquals(-7233, second.dy)
        val third = c.frame(2 * frameNs)!!
        assertEquals(70_000 - 2 * 32767, third.dx)
        assertEquals(0, third.dy)
        assertFalse(c.pending)
    }

    @Test
    fun atMostOneMotionPacketPerFrameInterval() {
        val c = MouseCoalescer()
        c.addMotion(5f, 0f)
        assertNotNull(c.frame(0))
        c.addMotion(5f, 0f)
        // A second callback 2 ms later (a 480 Hz panel, or a stray call) sends nothing.
        assertNull(c.frame(2_000_000))
        c.addMotion(5f, 0f)
        assertEquals(10, c.frame(frameNs)!!.dx)
    }

    @Test
    fun aButtonChangeGoesOutAtOnceWithTheMotionBeforeIt() {
        val c = MouseCoalescer()
        c.addMotion(12f, 4f)
        assertEquals(Packet.MouseEvent(buttons = 1, dx = 12, dy = 4), c.setButtons(1))
        // The motion went with the press; the frame has nothing left.
        assertNull(c.frame(0))
        assertNull(c.setButtons(1))
        assertEquals(Packet.MouseEvent(buttons = 0), c.setButtons(0))
    }

    @Test
    fun motionPacketsCarryTheHeldButtons() {
        val c = MouseCoalescer()
        c.setButtons(DeviceProtocol.MOUSE_LEFT)
        c.addMotion(2f, 2f)
        assertEquals(DeviceProtocol.MOUSE_LEFT, c.frame(0)!!.buttons)
    }

    @Test
    fun wheelIsCoalescedAndMarkedPreciseOnlyWhenAllOfItIs() {
        val c = MouseCoalescer()
        c.addScroll(30.5f, -10f, true)
        c.addScroll(30.5f, -10f, true)
        val packet = c.frame(0)!!
        assertEquals(61, packet.wheelV)
        assertEquals(-20, packet.wheelH)
        assertEquals(DeviceProtocol.MOUSE_FLAG_PRECISE, packet.flags)

        c.addScroll(120f, 0f, false)
        assertEquals(0, c.frame(frameNs)!!.flags)

        c.addScroll(10f, 0f, true)
        c.addScroll(120f, 0f, false)
        assertEquals(0, c.frame(2 * frameNs)!!.flags)

        // Motion alone never carries the flag.
        c.addMotion(3f, 0f)
        assertEquals(0, c.frame(3 * frameNs)!!.flags)
    }

    @Test
    fun clearDropsStaleMotionButKeepsTheButtonState() {
        val c = MouseCoalescer()
        c.setButtons(2)
        c.addMotion(500f, 500f)
        c.addScroll(240f, 0f, true)
        c.clear()
        assertFalse(c.pending)
        assertNull(c.frame(0))
        assertNull(c.setButtons(2))
        c.reset()
        assertNotNull(c.setButtons(2))
    }

    @Test
    fun flushIgnoresTheFrameInterval() {
        val c = MouseCoalescer()
        c.addMotion(5f, 0f)
        assertNotNull(c.frame(0))
        c.addScroll(120f, 0f, false)
        assertEquals(120, c.flush()!!.wheelV)
        assertNull(c.flush())
    }
}
