package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.protocol.CodecConstants
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.protocol.ProtocolDataTypes
import com.supermarsx.uberdisplay.protocol.SimplePacketReader
import com.supermarsx.uberdisplay.protocol.SimplePacketWriter
import java.io.ByteArrayOutputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.CopyOnWriteArrayList

/** A decoder and device that only remember what they were asked. */
class FakeEnv(private val caps: Packet.DisplayCaps? = SAMPLE_CAPS) : HostSession.Env {
    val events = CopyOnWriteArrayList<String>()
    val frames = CopyOnWriteArrayList<Packet.Frame>()

    override fun codecMask(): Int = CodecConstants.CODEC_MASK_H264 or CodecConstants.CODEC_MASK_H265

    override fun displayCaps(): Packet.DisplayCaps? = caps

    override fun onSessionStarted() {
        events.add("started")
    }

    override fun onSessionEnded() {
        events.add("ended")
    }

    override fun onConfigure(packet: Packet.Configure) {
        events.add("configure ${packet.width}x${packet.height}")
    }

    override fun onFrame(packet: Packet.Frame) {
        frames.add(packet)
    }

    companion object {
        val SAMPLE_CAPS = Packet.DisplayCaps(
            currentWidth = 2560, currentHeight = 1600, currentHz = 120,
            maxWidth = 2560, maxHeight = 1600, maxHz = 120, densityDpi = 340, hdrMask = 0,
            codecs = listOf(Packet.DisplayCodec(CodecConstants.CODEC_ID_H264, true, 4096, 2304, 60)),
            modes = listOf(Packet.DisplayMode(2560, 1600, 120))
        )
    }
}

/** What [HostLink] told the app, in order. */
class RecordingListener : HostLink.Listener {
    val events = CopyOnWriteArrayList<String>()

    override fun onConnected(address: String) {
        events.add("connected $address")
        // What DeviceSync does: DeviceInfo right after Capabilities.
        HostLink.send(
            Packet.DeviceInfo(1, ByteArray(16), 0, 2560, 1600, 120, "Desk", "model", "0.0.0")
        )
    }

    override fun onPacket(packet: Packet) {
        events.add("packet ${packet.javaClass.simpleName}")
    }

    override fun onDisconnected() {
        events.add("disconnected")
    }
}

/** An output the test can read while another thread still writes to it. */
class SharedOutput : OutputStream() {
    private val buffer = ByteArrayOutputStream()

    @Synchronized
    override fun write(value: Int) = buffer.write(value)

    @Synchronized
    override fun write(bytes: ByteArray, offset: Int, length: Int) = buffer.write(bytes, offset, length)

    @Synchronized
    fun bytes(): ByteArray = buffer.toByteArray()
}

object Wire {
    const val HELLO = "KELOCUBE_MIRR_004\u0000"

    /** One packet as the host sends it: length prefix inside stream-0 chunks. */
    fun framed(packet: ByteArray, chunk: Int = 0xFFFF): ByteArray {
        val inner = ByteBuffer.allocate(4 + packet.size).order(ByteOrder.LITTLE_ENDIAN)
            .putInt(packet.size).put(packet).array()
        val out = ByteArrayOutputStream()
        var offset = 0
        while (offset < inner.size) {
            val count = minOf(chunk, inner.size - offset)
            out.write(0)
            out.write(count and 0xFF)
            out.write(count shr 8)
            out.write(inner, offset, count)
            offset += count
        }
        return out.toByteArray()
    }

    fun capabilities(flags: Int): ByteArray =
        framed(SimplePacketWriter().write(Packet.Capabilities(codecMask = 1, flags = flags)))

    fun configure(encoderId: Int = 7): ByteArray {
        val buffer = ByteBuffer.allocate(1 + 24).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.CONFIGURE.toByte())
        buffer.putInt(1280).putInt(800).putInt(1280).putInt(800).putInt(encoderId)
        buffer.put(1).put(0).put(0).put(0)
        return framed(buffer.array())
    }

    fun frame(data: ByteArray, chunk: Int = 0xFFFF): ByteArray =
        framed(byteArrayOf(ProtocolDataTypes.FRAME.toByte(), 1) + data, chunk)

    /**
     * The packets in what the tablet wrote, skipping accessory control chunks; their codes
     * are added to [controls] when given.
     */
    fun sent(bytes: ByteArray, controls: MutableList<Int>? = null): List<Packet> {
        val stream = ByteArrayOutputStream()
        var at = 0
        while (at + 3 <= bytes.size) {
            val id = bytes[at].toInt() and 0xFF
            val length = (bytes[at + 1].toInt() and 0xFF) or ((bytes[at + 2].toInt() and 0xFF) shl 8)
            if (at + 3 + length > bytes.size) break
            if (id == AccessoryCodec.CONTROL_STREAM) {
                controls?.add(bytes[at + 3].toInt() and 0xFF)
            } else {
                stream.write(bytes, at + 3, length)
            }
            at += 3 + length
        }
        val inner = ByteBuffer.wrap(stream.toByteArray()).order(ByteOrder.LITTLE_ENDIAN)
        val reader = SimplePacketReader()
        val packets = ArrayList<Packet>()
        while (inner.remaining() >= 4) {
            val length = inner.int
            if (length > inner.remaining()) break
            val body = ByteArray(length)
            inner.get(body)
            reader.read(body)?.let { packets.add(it) }
        }
        return packets
    }

    fun waitFor(timeoutMs: Long = 5_000, condition: () -> Boolean): Boolean {
        val deadline = System.currentTimeMillis() + timeoutMs
        while (System.currentTimeMillis() < deadline) {
            if (condition()) return true
            Thread.sleep(5)
        }
        return condition()
    }
}
