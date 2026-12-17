package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.protocol.CodecConstants.CODEC_ID_H264
import com.supermarsx.uberdisplay.protocol.CodecConstants.CODEC_ID_H265
import com.supermarsx.uberdisplay.protocol.Packet
import org.junit.Assert.*
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder

class AoapVideoSessionTest {
    private class Fixture(packets: List<ByteArray>, allowed: Set<Int>, dispatch: Boolean = true) {
        val output = ByteArrayOutputStream()
        val configs = mutableListOf<Packet.Configure>()
        val frames = mutableListOf<Packet.Frame>()
        val wire = BoundedHostWire(
            ByteArrayInputStream(packets.fold("KELOCUBE_MIRR_004\u0000".toByteArray()) { acc, packet ->
                val body = ByteBuffer.allocate(packet.size + 4).order(ByteOrder.LITTLE_ENDIAN)
                    .putInt(packet.size).put(packet).array()
                acc + byteArrayOf(0, body.size.toByte(), (body.size shr 8).toByte()) + body
            }), output
        )
        val session = AoapVideoSession(wire, allowed, { configs.add(it) }) { frame ->
            frames.add(frame)
            dispatch
        }
    }

    @Test fun dispatchesConfiguredH264AndUsesOnlyItsSessionReply() {
        val instance = Fixture(listOf(config(640, 480, 17), frame(54321)), setOf(CODEC_ID_H264))
        val other = Fixture(listOf(config(640, 480, 99)), setOf(CODEC_ID_H264))
        instance.session.receive()
        other.session.receive()
        assertEquals(17, instance.configs.single().encoderId)
        assertEquals(54321L, instance.frames.single().timestamp100ns)
        assertArrayEquals(byteArrayOf(0, 0, 1, 0x65), instance.frames.single().data)
        assertArrayEquals(byteArrayOf(0, 9, 0, 5, 0, 0, 0, 4, 17, 0, 0, 0), instance.output.toByteArray())
        assertEquals(0, other.output.size())
    }

    @Test fun hevcRequiresCallerApprovalAndDoesNotAdvertiseIt() {
        val packets = listOf(config(640, 480, -500, CODEC_ID_H265), frame(null))
        val blocked = Fixture(packets, setOf(CODEC_ID_H264))
        assertThrows(IOException::class.java) { blocked.session.receive() }
        assertTrue(blocked.configs.isEmpty())
        assertEquals(0, blocked.output.size())
        val allowed = Fixture(packets, setOf(CODEC_ID_H264, CODEC_ID_H265))
        allowed.session.receive()
        assertEquals(CODEC_ID_H265, allowed.configs.single().codecId)
        assertNull(allowed.frames.single().timestamp100ns)
        assertArrayEquals(byteArrayOf(0, 9, 0, 5, 0, 0, 0, 4, 12, -2, -1, -1), allowed.output.toByteArray())
    }

    @Test fun noAckWithoutConfiguredFrameDispatchedToDecoder() {
        val before = Fixture(listOf(frame(null)), setOf(CODEC_ID_H264))
        assertThrows(IOException::class.java) { before.session.receive() }
        assertTrue(before.frames.isEmpty())
        assertEquals(0, before.output.size())
        val notReady = Fixture(listOf(config(640, 480, 77), frame(null), byteArrayOf(2)), setOf(CODEC_ID_H264), false)
        notReady.session.receive()
        assertEquals(1, notReady.frames.size)
        assertEquals(0, notReady.output.size())
    }

    @Test fun rejectsInvalidConfigurationOrFrameShapeBeforeAck() {
        val configs = listOf(config(0, 480, 17), config(8192, 8192, 17), config(640, 480, 17) + byteArrayOf(0))
        for (invalid in configs) {
            val instance = Fixture(listOf(invalid), setOf(CODEC_ID_H264))
            assertThrows(IOException::class.java) { instance.session.receive() }
            assertTrue(instance.configs.isEmpty())
            assertEquals(0, instance.output.size())
        }
        for (invalid in listOf(frame(-1), byteArrayOf(3, 0), byteArrayOf(3, -128, 1))) {
            val instance = Fixture(listOf(config(640, 480, 17), invalid), setOf(CODEC_ID_H264))
            assertThrows(IOException::class.java) { instance.session.receive() }
            assertTrue(instance.frames.isEmpty())
            assertEquals(0, instance.output.size())
        }
    }

    private fun config(w: Int, h: Int, encoder: Int, codec: Int = CODEC_ID_H264): ByteArray =
        ByteBuffer.allocate(25).order(ByteOrder.LITTLE_ENDIAN)
            .put(1).putInt(w).putInt(h).putInt(w).putInt(h).putInt(encoder)
            .put(codec.toByte()).put(0).put(0).put(0).array()

    private fun frame(timestamp: Long?): ByteArray {
        val marker = byteArrayOf(0, 0, 1, 0x65)
        val out = ByteBuffer.allocate(2 + (if (timestamp != null) 8 else 0) + marker.size)
            .order(ByteOrder.LITTLE_ENDIAN).put(3).put(if (timestamp != null) -128 else 0)
        if (timestamp != null) out.putLong(timestamp)
        return out.put(marker).array()
    }
}
