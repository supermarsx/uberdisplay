package com.supermarsx.uberdisplay

import android.graphics.ImageFormat
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.supermarsx.uberdisplay.protocol.ProtocolDataTypes
import com.supermarsx.uberdisplay.protocol.StreamChunkParser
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
        val parser = StreamChunkParser()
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
            val config = ByteBuffer.allocate(25).order(ByteOrder.LITTLE_ENDIAN)
                .put(ProtocolDataTypes.CONFIGURE.toByte()).putInt(128).putInt(96)
                .putInt(128).putInt(96).putInt(7).put(CodecConstants.CODEC_ID_H265.toByte())
                .put(0.toByte()).put(0.toByte()).put(0.toByte()).array()
            sendFragmented(parser, config)
            assertTrue("HEVC decoder failed to start", controller.getStatus().decoderStarted)
            for (i in 0 until 90) {
                val au = if (i % 2 == 0) dark else light
                val frame = ByteBuffer.allocate(10 + au.size).order(ByteOrder.LITTLE_ENDIAN)
                    .put(ProtocolDataTypes.FRAME.toByte()).put(0x80.toByte())
                    .putLong(i * 333_333L).put(au).array()
                sendFragmented(parser, frame)
                if (gotDark.get() && gotLight.get()) break
                SystemClock.sleep(15)
            }
            assertTrue("No decoded dark pixels arrived", gotDark.get())
            assertTrue("No decoded light pixels arrived", gotLight.get())
            assertTrue("No FrameDone was queued", replies.size() > 0)
        } finally {
            controller.setSurface(null)
            replies.drain()
            thread.quitSafely()
            thread.join(2000)
            reader.close()
        }
    }
    private fun sendFragmented(parser: StreamChunkParser, payload: ByteArray) {
        val framed = ByteBuffer.allocate(4 + payload.size).order(ByteOrder.LITTLE_ENDIAN)
            .putInt(payload.size).put(payload).array()
        // Split both the length prefix and the payload.
        parser.appendChunk(0, framed.copyOfRange(0, 2))
        parser.appendChunk(0, framed.copyOfRange(2, 8))
        parser.appendChunk(0, framed.copyOfRange(8, framed.size))
    }
}
