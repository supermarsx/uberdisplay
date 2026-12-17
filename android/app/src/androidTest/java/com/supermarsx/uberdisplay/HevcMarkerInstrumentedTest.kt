package com.supermarsx.uberdisplay

import android.graphics.ImageFormat
import android.media.ImageReader
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import com.supermarsx.uberdisplay.media.DecoderController
import com.supermarsx.uberdisplay.protocol.CodecConstants
import com.supermarsx.uberdisplay.protocol.Packet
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
        val controller = DecoderController()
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
            controller.onConfigure(Packet.Configure(
                width = 128, height = 96, hostWidth = 128, hostHeight = 96,
                encoderId = 1, codecId = CodecConstants.CODEC_ID_H265
            ))
            assertTrue("HEVC decoder failed to start", controller.getStatus().decoderStarted)
            for (i in 0 until 90) {
                controller.onFrame(if (i % 2 == 0) dark else light, i * 333_333L)
                if (gotDark.get() && gotLight.get()) break
                SystemClock.sleep(15)
            }
            assertTrue("No decoded dark pixels arrived", gotDark.get())
            assertTrue("No decoded light pixels arrived", gotLight.get())
        } finally {
            controller.release()
            thread.quitSafely()
            thread.join(2000)
            reader.close()
        }
    }
}
