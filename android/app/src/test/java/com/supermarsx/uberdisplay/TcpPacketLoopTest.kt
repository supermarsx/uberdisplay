package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.protocol.Handshake
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.protocol.ProtocolDataTypes
import com.supermarsx.uberdisplay.protocol.StreamChunkParser
import com.supermarsx.uberdisplay.protocol.StreamChunkWriter
import com.supermarsx.uberdisplay.transport.TcpPacketLoop
import com.supermarsx.uberdisplay.transport.TransportOutbox
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.Random

/** The receive path against the bytes the Windows host puts on the socket. */
class TcpPacketLoopTest {
    @get:org.junit.Rule
    val androidLog = AndroidLogRule()

    private class Capture {
        val packets = mutableListOf<Packet>()
        val loop = TcpPacketLoop(
            StreamChunkParser(
                onConfigure = { packets.add(it) },
                onFrame = { packets.add(it) },
                onOther = { packets.add(it) }
            )
        )
    }

    private fun configurePacket(): ByteArray {
        val buffer = ByteBuffer.allocate(1 + 24).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.CONFIGURE.toByte())
        buffer.putInt(2560).putInt(1600).putInt(2560).putInt(1440).putInt(7)
        buffer.put(1).put(0).put(0).put(0)
        return buffer.array()
    }

    private fun framePacket(data: ByteArray, timestamp100ns: Long, keyframe: Boolean): ByteArray {
        val buffer = ByteBuffer.allocate(2 + 8 + data.size).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.FRAME.toByte())
        buffer.put((0x80 or (if (keyframe) 1 else 0)).toByte())
        buffer.putLong(timestamp100ns)
        buffer.put(data)
        return buffer.array()
    }

    /** What the host's `send_framed_packet` writes: length prefix, then stream-0 chunks. */
    private fun hostWire(vararg packets: ByteArray, handshake: Boolean = true): ByteArray {
        val out = ByteArrayOutputStream()
        if (handshake) out.write(Handshake.buildHello(4).toByteArray(Charsets.UTF_8))
        for (packet in packets) {
            val framed = ByteBuffer.allocate(4 + packet.size).order(ByteOrder.LITTLE_ENDIAN)
                .putInt(packet.size).put(packet).array()
            for (chunk in StreamChunkWriter().wrapChunks(0, framed)) out.write(chunk)
        }
        return out.toByteArray()
    }

    private fun pattern(size: Int): ByteArray = ByteArray(size) { (it % 251).toByte() }

    private fun assertSession(packets: List<Packet>, frame: ByteArray, label: String) {
        assertEquals(label, 2, packets.size)
        val configure = packets[0] as Packet.Configure
        assertEquals(label, 2560, configure.width)
        assertEquals(label, 1600, configure.height)
        assertEquals(label, 1440, configure.hostHeight)
        assertEquals(label, 7, configure.encoderId)
        assertEquals(label, 1, configure.codecId)
        val received = packets[1] as Packet.Frame
        assertEquals(label, 83_333L, received.timestamp100ns)
        assertTrue(label, received.keyframe)
        assertArrayEquals(label, frame, received.data)
    }

    @Test
    fun largeFrameSurvivesAnySocketSplit() {
        // Bigger than three 65535-byte chunks, with a pattern that would expose reordering.
        val frame = pattern(200_000)
        val wire = hostWire(configurePacket(), framePacket(frame, 83_333, keyframe = true))
        assertTrue("chunk headers are present", wire.size > frame.size + 3 * 3)

        for (step in intArrayOf(1 shl 20, 65_536, 4096, 1500, 7, 1)) {
            val capture = Capture()
            var offset = 0
            while (offset < wire.size) {
                val length = minOf(step, wire.size - offset)
                capture.loop.feed(wire, offset, length)
                offset += length
            }
            assertSession(capture.packets, frame, "socket reads of $step bytes")
        }
    }

    @Test
    fun largeFrameSurvivesRandomSocketSplits() {
        val frame = pattern(200_000)
        val wire = hostWire(configurePacket(), framePacket(frame, 83_333, keyframe = true))
        val random = Random(20261218)
        repeat(20) { round ->
            val capture = Capture()
            var offset = 0
            while (offset < wire.size) {
                val length = minOf(1 + random.nextInt(9000), wire.size - offset)
                capture.loop.feed(wire, offset, length)
                offset += length
            }
            assertSession(capture.packets, frame, "round $round")
        }
    }

    @Test
    fun runReadsWhatEverSizeTheStreamReturns() {
        val frame = pattern(200_000)
        val wire = hostWire(configurePacket(), framePacket(frame, 83_333, keyframe = true))
        // A stream that hands out an odd number of bytes per read, like a socket does.
        val dribble = object : InputStream() {
            private val source = ByteArrayInputStream(wire)
            override fun read(): Int = source.read()
            override fun read(b: ByteArray, off: Int, len: Int): Int = source.read(b, off, minOf(len, 1447))
        }
        val capture = Capture()
        capture.loop.run(dribble)
        assertSession(capture.packets, frame, "1447-byte reads")
    }

    @Test
    fun backToBackPacketsInOneReadAllArrive() {
        val frames = (0 until 50).map { i -> ByteArray(1 + i * 37) { (i + it).toByte() } }
        val packets = mutableListOf(configurePacket())
        frames.forEachIndexed { i, data -> packets.add(framePacket(data, 1000L * (i + 1), keyframe = i == 0)) }
        val capture = Capture()
        capture.loop.feed(hostWire(*packets.toTypedArray()))

        assertEquals(51, capture.packets.size)
        frames.forEachIndexed { i, data ->
            val frame = capture.packets[i + 1] as Packet.Frame
            assertArrayEquals(data, frame.data)
            assertEquals(1000L * (i + 1), frame.timestamp100ns)
            assertEquals(i == 0, frame.keyframe)
        }
    }

    @Test
    fun severalPacketsInOneChunkAndOnePacketOverSeveralChunks() {
        val a = framePacket(byteArrayOf(1, 2, 3), 10, keyframe = false)
        val b = framePacket(pattern(70_000), 20, keyframe = false)
        // Two length-prefixed packets concatenated, then cut into chunks at odd places.
        val stream = ByteArrayOutputStream()
        for (packet in listOf(a, b)) {
            stream.write(ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(packet.size).array())
            stream.write(packet)
        }
        val bytes = stream.toByteArray()
        val wire = ByteArrayOutputStream()
        wire.write(Handshake.buildHello(4).toByteArray(Charsets.UTF_8))
        var offset = 0
        for (size in intArrayOf(2, 5, 30, 65_535, bytes.size)) {
            val length = minOf(size, bytes.size - offset)
            if (length <= 0) break
            wire.write(StreamChunkWriter().wrap(0, bytes.copyOfRange(offset, offset + length)))
            offset += length
        }
        assertEquals(bytes.size, offset)

        val capture = Capture()
        capture.loop.feed(wire.toByteArray())
        assertEquals(2, capture.packets.size)
        assertArrayEquals(byteArrayOf(1, 2, 3), (capture.packets[0] as Packet.Frame).data)
        assertArrayEquals(pattern(70_000), (capture.packets[1] as Packet.Frame).data)
    }

    @Test
    fun streamsAreReassembledIndependently() {
        val first = framePacket(byteArrayOf(9, 9, 9, 9), 1, keyframe = false)
        val framed = ByteBuffer.allocate(4 + first.size).order(ByteOrder.LITTLE_ENDIAN)
            .putInt(first.size).put(first).array()
        val wire = ByteArrayOutputStream()
        wire.write(Handshake.buildHello(4).toByteArray(Charsets.UTF_8))
        // Half of a packet on stream 0, a whole State packet on stream 1, then the rest.
        wire.write(StreamChunkWriter().wrap(0, framed.copyOfRange(0, 6)))
        wire.write(StreamChunkWriter().wrap(1, byteArrayOf(2, 0, 0, 0, ProtocolDataTypes.STATE.toByte(), 5)))
        wire.write(StreamChunkWriter().wrap(0, framed.copyOfRange(6, framed.size)))

        val capture = Capture()
        capture.loop.feed(wire.toByteArray())
        assertEquals(Packet.State(5), capture.packets[0])
        assertArrayEquals(byteArrayOf(9, 9, 9, 9), (capture.packets[1] as Packet.Frame).data)
    }

    @Test
    fun badHandshakeBlocksEverythingAfterIt() {
        val wire = "HELLO_WORLD_004\u0000".toByteArray() +
            hostWire(framePacket(byteArrayOf(1, 2, 3), 1, keyframe = true), handshake = false)
        val capture = Capture()
        capture.loop.feed(wire)
        assertTrue(capture.packets.isEmpty())
    }

    @Test
    fun emptyFramePayloadIsStillAFrameAndIsAcknowledged() {
        val queue = TransportOutbox.tcpQueue
        queue.drain()
        val capture = Capture()
        capture.loop.feed(
            hostWire(configurePacket(), byteArrayOf(ProtocolDataTypes.FRAME.toByte(), 0))
        )
        assertEquals(0, (capture.packets[1] as Packet.Frame).data.size)
        // FrameDone: length 5, type 4, encoder id 7.
        assertArrayEquals(byteArrayOf(5, 0, 0, 0, 4, 7, 0, 0, 0), queue.drain().single())
    }
}
