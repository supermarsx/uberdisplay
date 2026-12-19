package com.supermarsx.uberdisplay.screentest

import android.media.Image
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.view.Surface
import com.supermarsx.uberdisplay.media.DecoderController
import com.supermarsx.uberdisplay.media.DecoderStatus
import com.supermarsx.uberdisplay.protocol.CodecConstants
import com.supermarsx.uberdisplay.protocol.Packet

/**
 * Decodes video on this device with no PC: a one-second H.264 clip is made here with the
 * device's own encoder, then played in a loop through a [DecoderController] of its own, the
 * same class that decodes the PC's picture. The app's shared decoder is not touched, and
 * nothing is sent to a PC (keyframe requests go nowhere).
 */
class LocalDecodeTest {
    /** The clip as H.264 access units with start codes; the first is a keyframe with its parameter sets. */
    class Clip(val frames: List<ByteArray>, val encoderName: String)

    private val controller = DecoderController(requestKeyframe = {})
    private val lock = Any()
    private var thread: HandlerThread? = null
    private var handler: Handler? = null
    private var active = false
    private var next = 0

    /** Why the clip could not be made; null while there is no such problem. */
    @Volatile
    var failure: String? = null
        private set

    /** True once the clip exists and frames are being fed. */
    @Volatile
    var playing = false
        private set

    /** The name of the encoder that made the clip; empty before it exists. */
    val encoderName: String get() = clip?.encoderName.orEmpty()

    fun status(): DecoderStatus = controller.getStatus()

    /** Starts playing onto [surface]. The clip is made first, off the caller's thread. */
    fun start(surface: Surface) {
        synchronized(lock) {
            if (active) return
            active = true
            failure = null
            val worker = HandlerThread("screen-test-decode").also { it.start() }
            thread = worker
            val work = Handler(worker.looper)
            handler = work
            work.post { begin(surface, work) }
        }
    }

    /** Stops and frees the decoder. Returns once the surface is no longer in use. */
    fun stop() {
        synchronized(lock) {
            if (!active) return
            active = false
            playing = false
            handler?.removeCallbacksAndMessages(null)
            thread?.quitSafely()
            thread = null
            handler = null
        }
        // Outside the lock: this waits for the decoder's own threads.
        controller.setSurface(null)
    }

    private fun begin(surface: Surface, work: Handler) {
        val made = clip ?: try {
            encode().also { clip = it }
        } catch (e: Exception) {
            failure = e.message ?: e.javaClass.simpleName
            return
        }
        synchronized(lock) {
            if (!active || handler !== work) return
            controller.onSessionStarted()
            controller.setSurface(surface)
            controller.onConfigure(
                Packet.Configure(
                    width = TestClipPicture.WIDTH,
                    height = TestClipPicture.HEIGHT,
                    hostWidth = TestClipPicture.WIDTH,
                    hostHeight = TestClipPicture.HEIGHT,
                    encoderId = 0,
                    codecId = CodecConstants.CODEC_ID_H264
                )
            )
            next = 0
            playing = true
        }
        feed(made, work)
    }

    private fun feed(made: Clip, work: Handler) {
        synchronized(lock) {
            if (!active || handler !== work) return
        }
        val index = next % made.frames.size
        // Each pass starts with the keyframe, so the loop joins up cleanly.
        controller.onFrame(made.frames[index], null, keyframe = index == 0)
        next = index + 1
        work.postDelayed({ feed(made, work) }, 1000L / TestClipPicture.FPS)
    }

    companion object {
        private const val MIME = "video/avc"
        private const val TIMEOUT_US = 10_000L
        private const val ENCODE_LIMIT_MS = 10_000L

        // Made once per run of the app; about 30 small frames.
        @Volatile
        private var clip: Clip? = null

        /**
         * Encodes the frames of [TestClipPicture] with the device's H.264 encoder. Blocks for
         * as long as that takes (well under a second on most devices); throws when the
         * device has no usable encoder.
         */
        fun encode(): Clip {
            val width = TestClipPicture.WIDTH
            val height = TestClipPicture.HEIGHT
            val codec = MediaCodec.createEncoderByType(MIME)
            try {
                val format = MediaFormat.createVideoFormat(MIME, width, height)
                format.setInteger(
                    MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible
                )
                format.setInteger(MediaFormat.KEY_BIT_RATE, 800_000)
                format.setInteger(MediaFormat.KEY_FRAME_RATE, TestClipPicture.FPS)
                // Longer than the clip: only its first frame is a keyframe.
                format.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 10)
                codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                codec.start()

                val info = MediaCodec.BufferInfo()
                val frames = ArrayList<ByteArray>()
                var parameterSets = ByteArray(0)
                var sent = 0
                var inputDone = false
                val deadline = SystemClock.elapsedRealtime() + ENCODE_LIMIT_MS
                while (true) {
                    check(SystemClock.elapsedRealtime() < deadline) { "the encoder did not finish in time" }
                    if (!inputDone) {
                        val input = codec.dequeueInputBuffer(TIMEOUT_US)
                        if (input >= 0) {
                            val timeUs = sent * 1_000_000L / TestClipPicture.FPS
                            if (sent == TestClipPicture.FRAMES) {
                                codec.queueInputBuffer(input, 0, 0, timeUs, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                                inputDone = true
                            } else {
                                val image = checkNotNull(codec.getInputImage(input)) { "the encoder gave no input image" }
                                paint(image, sent)
                                codec.queueInputBuffer(input, 0, width * height * 3 / 2, timeUs, 0)
                                sent++
                            }
                        }
                    }
                    val output = codec.dequeueOutputBuffer(info, TIMEOUT_US)
                    if (output < 0) continue
                    val bytes = ByteArray(info.size)
                    codec.getOutputBuffer(output)?.let { buffer ->
                        buffer.position(info.offset)
                        buffer.limit(info.offset + info.size)
                        buffer.get(bytes)
                    }
                    val flags = info.flags
                    codec.releaseOutputBuffer(output, false)
                    if (flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) {
                        parameterSets = bytes
                    } else if (bytes.isNotEmpty()) {
                        // A decoder that starts here needs the parameter sets with the keyframe.
                        frames += if (flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0) parameterSets + bytes else bytes
                    }
                    if (flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) break
                }
                check(frames.isNotEmpty()) { "the encoder produced no frames" }
                return Clip(frames, codec.name)
            } finally {
                try {
                    codec.stop()
                } catch (_: Exception) {
                }
                codec.release()
            }
        }

        /** Writes frame [frame] of the test picture into an encoder input [image] (YUV 4:2:0). */
        private fun paint(image: Image, frame: Int) {
            val planes = image.planes
            for ((index, plane) in planes.withIndex()) {
                val buffer = plane.buffer
                val luma = index == 0
                val planeWidth = if (luma) image.width else image.width / 2
                val planeHeight = if (luma) image.height else image.height / 2
                for (y in 0 until planeHeight) {
                    var at = y * plane.rowStride
                    for (x in 0 until planeWidth) {
                        if (at >= buffer.limit()) break
                        val value = if (luma) TestClipPicture.luma(x, y, frame) else TestClipPicture.CHROMA
                        buffer.put(at, value.toByte())
                        at += plane.pixelStride
                    }
                }
            }
        }
    }
}
