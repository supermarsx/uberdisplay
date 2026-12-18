package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.media.AnnexB
import com.supermarsx.uberdisplay.media.DecoderController
import com.supermarsx.uberdisplay.media.DecoderStatus
import com.supermarsx.uberdisplay.media.FpsMeter
import com.supermarsx.uberdisplay.media.HostCommands
import com.supermarsx.uberdisplay.media.KeyframeGate
import com.supermarsx.uberdisplay.media.RateLimiter
import com.supermarsx.uberdisplay.media.VideoPhase
import com.supermarsx.uberdisplay.media.isSoftwareDecoderName
import com.supermarsx.uberdisplay.media.lowLatencyVendorKeys
import com.supermarsx.uberdisplay.protocol.ByteQueue
import com.supermarsx.uberdisplay.protocol.CodecConstants
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.protocol.SimplePacketReader
import com.supermarsx.uberdisplay.protocol.SimplePacketWriter
import com.supermarsx.uberdisplay.protocol.StreamBuffer
import com.supermarsx.uberdisplay.transport.ClientDisplay
import com.supermarsx.uberdisplay.transport.TransportOutbox
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class VideoSupportTest {
    // --- buffering ---

    @Test
    fun byteQueueKeepsOrderThroughGrowthAndCompaction() {
        val queue = ByteQueue(16)
        val expected = java.io.ByteArrayOutputStream()
        val actual = java.io.ByteArrayOutputStream()
        var next = 0
        val random = java.util.Random(7)
        repeat(2000) {
            val add = ByteArray(random.nextInt(300)) { (next++).toByte() }
            queue.append(add)
            expected.write(add)
            val take = random.nextInt(queue.size + 1)
            actual.write(queue.copyOut(0, take))
            queue.skip(take)
        }
        actual.write(queue.copyOut(0, queue.size))
        assertArrayEquals(expected.toByteArray(), actual.toByteArray())
    }

    @Test
    fun byteQueueReadsLittleEndianAndFindsBytes() {
        val queue = ByteQueue()
        queue.append(byteArrayOf(9, 0x34, 0x12, 0x78, 0x56, 0x34, 0xF2.toByte(), 0))
        queue.skip(1)
        assertEquals(0x1234, queue.peekU16le(0))
        assertEquals(0xF2345678.toInt(), queue.peekI32le(2))
        assertEquals(6, queue.indexOf(0))
        assertEquals(-1, queue.indexOf(77))
    }

    @Test
    fun streamBufferReassemblesAPacketFedByteByByte() {
        val payload = ByteArray(5000) { (it * 7).toByte() }
        val stream = StreamBuffer()
        val framed = byteArrayOf(0x88.toByte(), 0x13, 0, 0) + payload
        for (i in framed.indices) {
            if (i < framed.size - 1) assertNull(stream.readPacket())
            stream.append(framed, i, 1)
        }
        assertArrayEquals(payload, stream.readPacket())
        assertEquals(0, stream.size())
    }

    @Test
    fun streamBufferRefusesAnAbsurdLength() {
        val stream = StreamBuffer(maxPacketSize = 1000)
        stream.append(byteArrayOf(0xE9.toByte(), 0x03, 0, 0))
        assertThrows(java.net.ProtocolException::class.java) { stream.readPacket() }
    }

    // --- rate limiter ---

    @Test
    fun rateLimiterAllowsOncePerInterval() {
        val limiter = RateLimiter(250)
        assertTrue(limiter.tryAcquire(1_000))
        assertFalse(limiter.tryAcquire(1_000))
        assertFalse(limiter.tryAcquire(1_249))
        assertTrue(limiter.tryAcquire(1_250))
        assertFalse(limiter.tryAcquire(1_300))
        limiter.reset()
        assertTrue(limiter.tryAcquire(1_301))
    }

    @Test
    fun rateLimiterWorksFromAnyClockOrigin() {
        assertTrue(RateLimiter(250).tryAcquire(0))
        assertTrue(RateLimiter(250).tryAcquire(-5_000_000))
    }

    // --- stats ---

    @Test
    fun fpsMeterCountsOnlyTheLastSecond() {
        val meter = FpsMeter()
        assertEquals(0f, meter.fps(0), 0f)
        // 120 pictures a second for three seconds.
        for (i in 0 until 360) meter.mark(i * 1000L / 120)
        assertEquals(120f, meter.fps(2_999), 1f)
        // Half a second of silence leaves half the window; 1.5 s leaves nothing.
        assertEquals(60f, meter.fps(3_490), 2f)
        assertEquals(0f, meter.fps(4_500), 0f)
        meter.reset()
        assertEquals(0f, meter.fps(2_999), 0f)
    }

    @Test
    fun statusCountsFramesThatArriveWithoutADecoder() {
        var now = 1_000_000_000L
        val controller = DecoderController(requestKeyframe = {}, nowNs = { now })
        assertNull(controller.getStatus().msSinceLastFrame)
        controller.onFrame(byteArrayOf(0, 0, 0, 1, 0x65))
        controller.onFrame(byteArrayOf(0, 0, 0, 1, 0x41))
        now += 3_000_000_000L
        val status = controller.getStatus()
        assertEquals(2, status.framesReceived)
        assertEquals(2, status.framesDropped)
        assertEquals(0, status.framesDecoded)
        assertEquals(3_000L, status.msSinceLastFrame)
        assertFalse(status.decoderStarted)
        assertEquals("", status.decoderName)
        assertNull(status.hardware)

        controller.onSessionStarted()
        assertEquals(0, controller.getStatus().framesReceived)
        assertEquals(0, controller.getStatus().framesDropped)
    }

    @Test
    fun softwareDecodersAreRecognisedByName() {
        assertTrue(isSoftwareDecoderName("OMX.google.h264.decoder"))
        assertTrue(isSoftwareDecoderName("c2.android.avc.decoder"))
        assertTrue(isSoftwareDecoderName("OMX.SEC.avc.sw.dec"))
        assertFalse(isSoftwareDecoderName("c2.qti.avc.decoder"))
        assertFalse(isSoftwareDecoderName("OMX.Exynos.avc.dec"))
        assertFalse(isSoftwareDecoderName("c2.mtk.hevc.decoder"))
    }

    @Test
    fun vendorLowLatencyKeysFollowTheDecoderVendor() {
        assertEquals(setOf("vendor.qti-ext-dec-low-latency.enable"), lowLatencyVendorKeys("c2.qti.avc.decoder").keys)
        assertEquals(setOf("vendor.qti-ext-dec-low-latency.enable"), lowLatencyVendorKeys("OMX.qcom.video.decoder.avc").keys)
        assertEquals(setOf("vdec-lowlatency"), lowLatencyVendorKeys("c2.mtk.avc.decoder").keys)
        assertTrue(lowLatencyVendorKeys("c2.android.avc.decoder").isEmpty())
    }

    // --- keyframe detection ---

    private fun nal(vararg bytes: Int, longStartCode: Boolean = true): ByteArray {
        val start = if (longStartCode) byteArrayOf(0, 0, 0, 1) else byteArrayOf(0, 0, 1)
        return start + bytes.map { it.toByte() }.toByteArray()
    }

    @Test
    fun h264KeyframesAreRecognised() {
        val h264 = CodecConstants.CODEC_ID_H264
        val sps = nal(0x67, 0x64, 0, 0x33)
        val pps = nal(0x68, 0xEE, 0x3C)
        val idr = nal(0x65, 0x88, 0x84)
        val slice = nal(0x41, 0x9A, 0x24)
        val aud = nal(0x09, 0xF0)
        val sei = nal(0x06, 0x05, 0x10, 0x80)

        assertEquals(true, AnnexB.isKeyframe(sps + pps + idr, h264))
        assertEquals(true, AnnexB.isKeyframe(aud + sei + idr, h264))
        assertEquals(true, AnnexB.isKeyframe(nal(0x65, 0x88, longStartCode = false), h264))
        assertEquals(false, AnnexB.isKeyframe(slice, h264))
        assertEquals(false, AnnexB.isKeyframe(aud + sei + slice, h264))
        // nal_ref_idc differs between encoders; only the low five bits are the type.
        assertEquals(true, AnnexB.isKeyframe(nal(0x25, 0x88), h264))
        assertEquals(false, AnnexB.isKeyframe(nal(0x01, 0x9A), h264))
    }

    @Test
    fun h265KeyframesAreRecognised() {
        val h265 = CodecConstants.CODEC_ID_H265
        val vps = nal(0x40, 0x01, 0x0C)
        val idr = nal(0x26, 0x01, 0xAF) // IDR_W_RADL (19)
        val cra = nal(0x2A, 0x01, 0xAF) // CRA (21)
        val trail = nal(0x02, 0x01, 0xD0) // TRAIL_R (1)
        val aud = nal(0x46, 0x01, 0x50) // AUD (35)

        assertEquals(true, AnnexB.isKeyframe(vps + idr, h265))
        assertEquals(true, AnnexB.isKeyframe(aud + idr, h265))
        assertEquals(true, AnnexB.isKeyframe(cra, h265))
        assertEquals(false, AnnexB.isKeyframe(aud + trail, h265))
    }

    @Test
    fun keyframeDetectionSaysWhenItCannotTell() {
        assertNull(AnnexB.isKeyframe(byteArrayOf(1, 2, 3, 4, 5, 6), CodecConstants.CODEC_ID_H264))
        assertNull(AnnexB.isKeyframe(byteArrayOf(), CodecConstants.CODEC_ID_H264))
        assertNull(AnnexB.isKeyframe(nal(0x65, 0x88), CodecConstants.CODEC_ID_AV1))
        // A start code with nothing decisive after it is not a keyframe.
        assertEquals(false, AnnexB.isKeyframe(nal(0x09, 0xF0), CodecConstants.CODEC_ID_H264))
    }

    // --- keyframe gate ---

    @Test
    fun gateSkipsUntilAKeyframeAndAsksAtMostEvery250Ms() {
        var asked = 0
        val gate = KeyframeGate(request = { asked++ })
        assertTrue("nothing lost yet", gate.admit(keyframe = false, nowMs = 0))
        assertEquals(0, asked)

        gate.needKeyframe(1_000)
        assertEquals(1, asked)
        assertTrue(gate.awaiting)
        // 120 fps of ordinary pictures for half a second: all skipped, two more requests.
        var skipped = 0
        for (i in 1..60) {
            if (!gate.admit(keyframe = false, nowMs = 1_000 + i * 1000L / 120)) skipped++
        }
        assertEquals(60, skipped)
        assertEquals(3, asked)
        assertEquals(3L, gate.requests)

        assertTrue(gate.admit(keyframe = true, nowMs = 1_600))
        assertTrue("still waiting until the decoder took it", gate.awaiting)
        gate.keyframeQueued()
        assertFalse(gate.awaiting)
        assertTrue(gate.admit(keyframe = false, nowMs = 1_610))
        assertEquals(3, asked)
    }

    @Test
    fun repeatedLossesDoNotFloodTheHost() {
        var asked = 0
        val gate = KeyframeGate(request = { asked++ })
        for (i in 0 until 100) gate.needKeyframe(i.toLong())
        assertEquals(1, asked)
        gate.needKeyframe(250)
        assertEquals(2, asked)
    }

    @Test
    fun keyframeRequestIsCommandOneFramedForTheHost() {
        val queue = TransportOutbox.tcpQueue
        queue.drain()
        HostCommands.requestKeyframe()
        // u32le length 5, data type 16 (Command), i32le command id 1.
        assertArrayEquals(byteArrayOf(5, 0, 0, 0, 16, 1, 0, 0, 0), queue.drain().single())
    }

    // --- first picture / stall ---

    private fun status(
        width: Int = 2560,
        started: Boolean = true,
        shown: Boolean = true,
        sinceStart: Long? = 10_000,
        sinceFrame: Long? = 100,
        sincePicture: Long? = 100,
        surface: Boolean = true,
        error: String? = null
    ) = DecoderStatus(
        codecId = 1, mimeType = "video/avc", width = width, height = 1600, surfaceBound = surface,
        decoderStarted = started, pictureShown = shown, msSinceDecoderStart = sinceStart,
        msSinceLastFrame = sinceFrame, msSinceLastPicture = sincePicture, lastError = error
    )

    @Test
    fun overlayFollowsTheRealPicture() {
        assertEquals(VideoPhase.IDLE, VideoPhase.of(status(width = 0)))
        // Connected and configured is not yet a picture.
        assertEquals(VideoPhase.STARTING, VideoPhase.of(status(shown = false, sinceStart = 300, sincePicture = null)))
        assertEquals(VideoPhase.STARTING, VideoPhase.of(status(started = false, shown = false, surface = false)))
        assertEquals(VideoPhase.PLAYING, VideoPhase.of(status()))
        // The host repeats a still picture every 200 ms, so this is not a stall.
        assertEquals(VideoPhase.PLAYING, VideoPhase.of(status(sinceFrame = 220, sincePicture = 230)))
    }

    @Test
    fun overlayReturnsWithTheReasonWhenVideoStops() {
        assertEquals(VideoPhase.STALLED, VideoPhase.of(status(sinceFrame = 2_600, sincePicture = 2_600)))
        assertEquals(VideoPhase.DECODER_STUCK, VideoPhase.of(status(sinceFrame = 5, sincePicture = 2_600)))
        assertEquals(
            VideoPhase.DECODER_STUCK,
            VideoPhase.of(status(shown = false, sinceStart = 3_000, sinceFrame = 5, sincePicture = null))
        )
        // No frames at all after the decoder started: still waiting for the host, not stuck.
        assertEquals(
            VideoPhase.STARTING,
            VideoPhase.of(status(shown = false, sinceStart = 9_000, sinceFrame = null, sincePicture = null))
        )
        assertEquals(
            VideoPhase.DECODER_FAILED,
            VideoPhase.of(status(started = false, shown = false, error = "decoder_init video/hevc"))
        )
    }

    // --- capabilities / frame header ---

    @Test
    fun capabilitiesCarryRefreshRateAfterTheFirstEightBytes() {
        val bytes = SimplePacketWriter().write(Packet.Capabilities(codecMask = 3, flags = 0, refreshHz = 120))
        assertArrayEquals(byteArrayOf(17, 3, 0, 0, 0, 0, 0, 0, 0, 120, 0), bytes)
        val high = SimplePacketWriter().write(Packet.Capabilities(codecMask = 1, flags = 0, refreshHz = 360))
        assertArrayEquals(byteArrayOf(17, 1, 0, 0, 0, 0, 0, 0, 0, 0x68, 0x01), high)
        assertEquals(Packet.Capabilities(3, 0, 120), SimplePacketReader().read(bytes))
        // The original nine-byte form still reads and writes as before.
        assertEquals(Packet.Capabilities(3, 0, null), SimplePacketReader().read(bytes.copyOf(9)))
        assertEquals(9, SimplePacketWriter().write(Packet.Capabilities(3, 0)).size)
    }

    @Test
    fun refreshRateIsRoundedToWholeHz() {
        assertEquals(60, ClientDisplay.roundHz(59.94f))
        assertEquals(120, ClientDisplay.roundHz(119.88f))
        assertEquals(144, ClientDisplay.roundHz(144f))
        assertEquals(0, ClientDisplay.roundHz(0f))
        assertEquals(0, ClientDisplay.roundHz(Float.NaN))
    }

    @Test
    fun frameHeaderKeyframeBitIsRead() {
        val reader = SimplePacketReader()
        assertTrue((reader.read(byteArrayOf(3, 0x01, 9)) as Packet.Frame).keyframe)
        assertFalse((reader.read(byteArrayOf(3, 0x00, 9)) as Packet.Frame).keyframe)
        val stamped = reader.read(byteArrayOf(3, 0x81.toByte(), 1, 0, 0, 0, 0, 0, 0, 0, 9)) as Packet.Frame
        assertTrue(stamped.keyframe)
        assertEquals(1L, stamped.timestamp100ns)
        assertArrayEquals(byteArrayOf(9), stamped.data)
    }
}
