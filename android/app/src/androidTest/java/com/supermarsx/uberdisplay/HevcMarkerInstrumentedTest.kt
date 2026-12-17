package com.supermarsx.uberdisplay

import android.graphics.ImageFormat
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.supermarsx.uberdisplay.protocol.ProtocolDataTypes
import com.supermarsx.uberdisplay.transport.TcpListenerStub
import java.io.DataInputStream
import java.io.OutputStream
import java.net.ServerSocket
import java.net.Socket
import com.supermarsx.uberdisplay.transport.TransportOutbox
import java.nio.ByteBuffer
import java.nio.ByteOrder
import com.supermarsx.uberdisplay.protocol.CodecConstants
import java.util.concurrent.atomic.AtomicBoolean
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class HevcMarkerInstrumentedTest {
    @Test
    fun productionDecoderRendersBothHevcMarkers() {
        val assets = InstrumentationRegistry.getInstrumentation().context.assets
        val dark = assets.open("black.hevc").use { it.readBytes() }
        val light = assets.open("white.hevc").use { it.readBytes() }
        val gotDark = AtomicBoolean(false)
        val gotLight = AtomicBoolean(false)
        val thread = HandlerThread("uberdisplay-test-images").apply { start() }
        val controller = AppServices.decoderController
        val port = ServerSocket(0).use { it.localPort }
        val listener = TcpListenerStub(port)
        var peer: Socket? = null
        val replies = TransportOutbox.tcpQueue
        replies.drain()
        val reader = ImageReader.newInstance(128, 96, ImageFormat.YUV_420_888, 4)
        try {
            reader.setOnImageAvailableListener({ source ->
                source.acquireNextImage()?.use { image ->
                    val plane = image.planes[0]
                    val offset = 48 * plane.rowStride + 64 * plane.pixelStride
                    val y = plane.buffer.get(offset).toInt() and 0xff
                    if (y < 40) gotDark.set(true)
                    if (y > 200) gotLight.set(true)
                }
            }, Handler(thread.looper))
            controller.setSurface(reader.surface)
            listener.start()
            val connection = connectLoopback(port)
            peer = connection
            connection.soTimeout = 2_000
            connection.tcpNoDelay = true
            val out = connection.getOutputStream()
            out.write("KELOCUBE_MIRR_004".toByteArray(Charsets.UTF_8))
            out.write(0)
            out.flush()
            val config = ByteBuffer.allocate(25).order(ByteOrder.LITTLE_ENDIAN)
                .put(ProtocolDataTypes.CONFIGURE.toByte()).putInt(128).putInt(96)
                .putInt(128).putInt(96).putInt(7).put(CodecConstants.CODEC_ID_H265.toByte())
                .put(0.toByte()).put(0.toByte()).put(0.toByte()).array()
            sendFragmented(out, config)
            val deadline = SystemClock.elapsedRealtime() + 2_000
            while (!controller.getStatus().decoderStarted && SystemClock.elapsedRealtime() < deadline) {
                SystemClock.sleep(10)
            }
            assertTrue("HEVC decoder failed to start", controller.getStatus().decoderStarted)
            for (i in 0 until 90) {
                val au = if (i % 2 == 0) dark else light
                val frame = ByteBuffer.allocate(10 + au.size).order(ByteOrder.LITTLE_ENDIAN)
                    .put(ProtocolDataTypes.FRAME.toByte()).put(0x80.toByte())
                    .putLong(i * 333_333L).put(au).array()
                sendFragmented(out, frame)
                if (gotDark.get() && gotLight.get()) break
                SystemClock.sleep(15)
            }
            assertTrue("No decoded dark pixels arrived", gotDark.get())
            assertTrue("No decoded light pixels arrived", gotLight.get())
            val input = DataInputStream(connection.getInputStream())
            var sawFrameDone = false
            for (i in 0 until 8) {
                val stream = input.readUnsignedByte()
                val chunkSize = input.readUnsignedByte() or (input.readUnsignedByte() shl 8)
                val bytes = ByteArray(chunkSize).also { input.readFully(it) }
                if (stream == 0 && bytes.size == 9) {
                    val packet = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
                    if (packet.int == 5 && packet.get().toInt() == ProtocolDataTypes.FRAME_DONE &&
                        packet.int == 7) {
                        sawFrameDone = true
                        break
                    }
                }
            }
            assertTrue("No FrameDone for encoder 7 returned over TCP", sawFrameDone)
        } finally {
            peer?.close()
            listener.stop()
            controller.setSurface(null)
            replies.drain()
            thread.quitSafely()
            thread.join(2000)
            reader.close()
        }
    }
    private fun connectLoopback(port: Int): Socket {
        val deadline = SystemClock.elapsedRealtime() + 3_000
        while (true) {
            try {
                return Socket("127.0.0.1", port)
            } catch (e: java.net.ConnectException) {
                if (SystemClock.elapsedRealtime() >= deadline) throw e
                SystemClock.sleep(15)
            }
        }
    }

    private fun sendFragmented(out: OutputStream, payload: ByteArray) {
        val framed = ByteBuffer.allocate(4 + payload.size).order(ByteOrder.LITTLE_ENDIAN)
            .putInt(payload.size).put(payload).array()
        for ((start, end) in listOf(0 to 2, 2 to 8, 8 to framed.size)) {
            val size = end - start
            out.write(0)
            out.write(size and 0xff)
            out.write(size ushr 8)
            out.write(framed, start, size)
            out.flush()
        }
    }
}
