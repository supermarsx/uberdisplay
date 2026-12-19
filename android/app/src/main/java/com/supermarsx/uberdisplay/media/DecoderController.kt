package com.supermarsx.uberdisplay.media

import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Build
import android.view.Surface
import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.protocol.CodecConstants
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.transport.ClientDisplay
import java.nio.ByteBuffer
import java.util.concurrent.atomic.AtomicLong

/**
 * A snapshot of the video path. Counters cover the current host connection.
 *
 * - [framesReceived]: access units that arrived from the host.
 * - [framesDecoded]: pictures the decoder produced.
 * - [framesRendered]: pictures released to the surface ([fps] is their measured rate).
 * - [framesDropped]: access units discarded before decoding (no decoder, no input buffer,
 *   waiting for a keyframe, decoder error).
 * - [framesSkipped]: decoded pictures superseded by a newer one before they were shown.
 */
data class DecoderStatus(
    val codecId: Int,
    val mimeType: String,
    val width: Int,
    val height: Int,
    val surfaceBound: Boolean,
    val decoderStarted: Boolean = false,
    val decoderName: String = "",
    /** Null while no decoder is running. */
    val hardware: Boolean? = null,
    /** Picture size reported by the decoder, 0 until it reports one. */
    val outputWidth: Int = 0,
    val outputHeight: Int = 0,
    val framesReceived: Long = 0,
    val framesDecoded: Long = 0,
    val framesRendered: Long = 0,
    val framesDropped: Long = 0,
    val framesSkipped: Long = 0,
    val fps: Float = 0f,
    val keyframeRequests: Long = 0,
    val awaitingKeyframe: Boolean = false,
    /** True once the running decoder has released a picture to the surface. */
    val pictureShown: Boolean = false,
    val msSinceDecoderStart: Long? = null,
    val msSinceLastFrame: Long? = null,
    val msSinceLastPicture: Long? = null,
    val lastError: String? = null,
    /** From the running decoder's start to its first picture on the surface; null until then. */
    val firstPictureMs: Long? = null,
    /** Measured rate of access units arriving from the host: the stream's real frame rate. */
    val streamFps: Float = 0f,
    /**
     * Frames per second the running decoder says it supports at the stream's size; null
     * while no decoder runs or when it does not say.
     */
    val decoderMaxFps: Int? = null,
    /** How the running decoder was set up, see [DecoderTuning]; null while none runs. */
    val tuning: DecoderTuning? = null
)

/**
 * Owns the MediaCodec decoder for one video surface.
 *
 * Threads: the network thread calls [onConfigure] and [onFrame]; the main thread calls
 * [setSurface]; one drain thread per decoder instance takes pictures out and shows them the
 * moment they exist. Everything that creates, feeds or releases the codec holds [lock]; the
 * drain thread never does, so releasing can wait for it.
 */
class DecoderController(
    private val requestKeyframe: () -> Unit = HostCommands::requestKeyframe,
    private val nowNs: () -> Long = System::nanoTime,
    /** The refresh rate of the display the picture is shown on, 0 while unknown. */
    private val displayHz: () -> Int = { ClientDisplay.refreshHz }
) {
    private data class Config(val codecId: Int, val mime: String, val width: Int, val height: Int) {
        val valid: Boolean get() = width > 0 && height > 0
    }

    private val lock = Any()

    @Volatile
    private var surface: Surface? = null

    @Volatile
    private var config = Config(CodecConstants.CODEC_ID_H264, "video/avc", 0, 0)

    @Volatile
    private var session: CodecSession? = null

    private val clock = DecoderTimestamps()
    private val gate = KeyframeGate(request = { requestKeyframe() })
    private val startLimiter = RateLimiter(RESTART_INTERVAL_MS)
    private val errorLogLimiter = RateLimiter(ERROR_LOG_INTERVAL_MS)
    private val fpsMeter = FpsMeter()
    private val streamMeter = FpsMeter()
    private val releasePolicy = FrameReleasePolicy()

    // Guarded by lock.
    private var maxInputSize = DEFAULT_MAX_INPUT_SIZE
    private var inputGrowthFailed = false

    private val received = AtomicLong()
    private val decoded = AtomicLong()
    private val rendered = AtomicLong()
    private val dropped = AtomicLong()
    private val skipped = AtomicLong()

    @Volatile
    private var lastFrameNs = 0L

    @Volatile
    private var lastPictureNs = 0L

    @Volatile
    private var lastError: String? = null

    /** Display setting "Low-latency decoding"; applies the next time the decoder starts. */
    @Volatile
    var lowLatency: Boolean = true

    /**
     * Called (on the drain thread) when a decoder shows its first picture, so the session
     * screen can drop its waiting overlay without waiting for its next poll.
     */
    @Volatile
    var onFirstPicture: (() -> Unit)? = null

    /** A host connected: counters and errors from the previous connection no longer apply. */
    fun onSessionStarted() {
        synchronized(lock) {
            resetStream()
            received.set(0)
            decoded.set(0)
            rendered.set(0)
            dropped.set(0)
            skipped.set(0)
            fpsMeter.reset()
            streamMeter.reset()
            gate.reset()
            lastFrameNs = 0
            lastPictureNs = 0
            lastError = null
            maxInputSize = DEFAULT_MAX_INPUT_SIZE
            inputGrowthFailed = false
        }
    }

    /** The host went away: free the codec; the next connection configures a new stream. */
    fun onSessionEnded() {
        synchronized(lock) { resetStream() }
    }

    fun setSurface(surface: Surface?) {
        synchronized(lock) {
            val previous = this.surface
            this.surface = surface
            if (surface == null) {
                // Must be gone before the caller lets the surface be destroyed.
                releaseDecoder()
                return
            }
            val current = session
            if (current != null && !current.failed) {
                // surfaceChanged repeats the surface the decoder already renders to.
                if (surface === previous) return
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    try {
                        current.codec.setOutputSurface(surface)
                        return
                    } catch (e: Exception) {
                        recordError("set_output_surface ${describe(e)}", e)
                    }
                }
            }
            if (config.valid) startDecoder()
        }
    }

    /** The size of the last stream the PC configured; it stays known after that stream ends. */
    @Volatile
    var lastStreamSize: Pair<Int, Int>? = null
        private set

    fun onConfigure(packet: Packet.Configure) {
        synchronized(lock) {
            val codecId = packet.codecId ?: CodecConstants.CODEC_ID_H264
            val mime = codecIdToMime(codecId)
            Diagnostics.logInfo("decoder_config codec=$codecId mime=$mime ${packet.width}x${packet.height}")
            if (packet.width <= 0 || packet.height <= 0) {
                // "No video": tear the output down until the host configures a stream again.
                config = Config(codecId, mime, 0, 0)
                releaseDecoder()
                return
            }
            if (packet.width > MAX_DIMENSION || packet.height > MAX_DIMENSION) {
                recordError("configure ${packet.width}x${packet.height} is not a usable picture size")
                return
            }
            val next = Config(codecId, mime, packet.width, packet.height)
            val changed = next != config
            config = next
            lastStreamSize = packet.width to packet.height
            // A new size or codec needs a new decoder; an unchanged Configure only announces
            // a new stream, which the running decoder picks up at its first keyframe.
            if (changed || session == null) startDecoder()
        }
    }

    fun onFrame(data: ByteArray, timestamp100ns: Long? = null, keyframe: Boolean = false) {
        if (data.isEmpty()) return
        received.incrementAndGet()
        val now = nowNs()
        lastFrameNs = now
        streamMeter.mark(now / 1_000_000)
        synchronized(lock) {
            feedDecoder(data, timestamp100ns, keyframe, retried = false)
        }
    }

    fun release() {
        synchronized(lock) {
            releaseDecoder()
        }
    }

    fun getStatus(): DecoderStatus {
        val cfg = config
        val current = session?.takeIf { !it.failed }
        val now = nowNs()
        fun since(ns: Long): Long? = if (ns == 0L) null else (now - ns) / 1_000_000
        return DecoderStatus(
            codecId = cfg.codecId,
            mimeType = cfg.mime,
            width = cfg.width,
            height = cfg.height,
            surfaceBound = surface != null,
            decoderStarted = current != null,
            decoderName = current?.name ?: "",
            hardware = current?.hardware,
            outputWidth = current?.outputWidth ?: 0,
            outputHeight = current?.outputHeight ?: 0,
            framesReceived = received.get(),
            framesDecoded = decoded.get(),
            framesRendered = rendered.get(),
            framesDropped = dropped.get(),
            framesSkipped = skipped.get(),
            fps = fpsMeter.fps(now / 1_000_000),
            keyframeRequests = gate.requests,
            awaitingKeyframe = gate.awaiting,
            pictureShown = current?.pictureShown ?: false,
            msSinceDecoderStart = current?.let { since(it.startedNs) },
            msSinceLastFrame = since(lastFrameNs),
            msSinceLastPicture = since(lastPictureNs),
            lastError = lastError,
            firstPictureMs = current?.firstPictureMs,
            streamFps = streamMeter.fps(now / 1_000_000),
            decoderMaxFps = current?.maxFps,
            tuning = current?.tuning
        )
    }

    private fun nowMs(): Long = nowNs() / 1_000_000

    private fun resetStream() {
        releaseDecoder()
        config = config.copy(width = 0, height = 0)
    }

    /** Replaces any running decoder with a fresh one for the current surface and stream. */
    private fun startDecoder() {
        releaseDecoder()
        val target = surface ?: return
        val cfg = config
        if (!cfg.valid || !target.isValid) return
        startLimiter.tryAcquire(nowMs())
        var codec: MediaCodec? = null
        try {
            codec = MediaCodec.createDecoderByType(cfg.mime)
            val name = codec.name
            val maxFps = supportedFps(codec, cfg)
            // The rate to be ready for: what arrives now, or what the display can show.
            val rate = decoderTargetRate(streamMeter.fps(nowMs()), displayHz(), maxFps)
            // Some decoders reject a tuning key outright; each step asks for less, and
            // plain settings still decode.
            val steps = if (lowLatency) DecoderTuning.values().toList() else listOf(DecoderTuning.PLAIN)
            var tuning = steps.first()
            for ((i, step) in steps.withIndex()) {
                tuning = step
                try {
                    codec.configure(buildFormat(cfg, name, step, rate), target, null, 0)
                    break
                } catch (e: Exception) {
                    if (i == steps.lastIndex) throw e
                    Diagnostics.logError("decoder_configure_failed $name tuning=$step ${describe(e)}", e)
                    codec.reset()
                }
            }
            codec.start()
            val started = CodecSession(codec, name, isHardware(codec, name), nowNs(), maxFps, tuning)
            session = started
            clock.reset()
            started.thread.start()
            Diagnostics.logInfo(
                "decoder_init $name hw=${started.hardware} mime=${cfg.mime} ${cfg.width}x${cfg.height} " +
                    "max_input=$maxInputSize low_latency=$lowLatency tuning=$tuning rate=$rate " +
                    "max_fps=${maxFps ?: "unknown"}"
            )
            if (maxFps != null && rate > maxFps) {
                Diagnostics.logInfo("decoder_rate_limit $name supports $maxFps fps at this size, display is $rate Hz")
            }
            // A new decoder has no reference pictures and no parameter sets.
            gate.needKeyframe(nowMs())
        } catch (e: Exception) {
            recordError("decoder_init ${cfg.mime} ${cfg.width}x${cfg.height}: ${describe(e)}", e)
            try {
                codec?.release()
            } catch (_: Exception) {
            }
            session = null
        }
    }

    private fun buildFormat(cfg: Config, decoderName: String, tuning: DecoderTuning, rate: Int): MediaFormat {
        val format = MediaFormat.createVideoFormat(cfg.mime, cfg.width, cfg.height)
        // The default input buffer of many decoders is smaller than a 2560x1600 keyframe.
        format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, maxInputSize)
        if (tuning == DecoderTuning.PLAIN) return format
        // A display stream wants the newest frame now, not smooth playback later.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
            // Without a rate a decoder plans for 30 or 60 pictures a second.
            format.setInteger(MediaFormat.KEY_FRAME_RATE, rate)
            format.setInteger(MediaFormat.KEY_OPERATING_RATE, decoderOperatingRate(tuning, rate))
            // 0 is realtime.
            format.setInteger(MediaFormat.KEY_PRIORITY, 0)
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            for ((key, value) in lowLatencyVendorKeys(decoderName)) format.setInteger(key, value)
        }
        return format
    }

    /** What this decoder says it supports at the stream's size, in whole frames per second. */
    private fun supportedFps(codec: MediaCodec, cfg: Config): Int? = try {
        codec.codecInfo.getCapabilitiesForType(cfg.mime).videoCapabilities
            ?.let { DeviceDisplay.supportedFps(it, cfg.width, cfg.height) }
    } catch (_: Exception) {
        null
    }

    private fun isHardware(codec: MediaCodec, name: String): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            try {
                return codec.codecInfo.isHardwareAccelerated
            } catch (_: Exception) {
            }
        }
        return !isSoftwareDecoderName(name)
    }

    private fun feedDecoder(data: ByteArray, timestamp100ns: Long?, keyframeFlag: Boolean, retried: Boolean) {
        var current = session
        if (current != null && current.failed) {
            // The drain thread hit a codec error and stopped; start over.
            recordError("decoder_output ${current.failure}")
            restartDecoder()
            current = session
        } else if (current == null && surface != null && config.valid && startLimiter.tryAcquire(nowMs())) {
            // An earlier start failed; keep trying at a gentle rate while frames arrive.
            startDecoder()
            current = session
        }
        if (current == null) {
            dropped.incrementAndGet()
            return
        }

        val codecId = config.codecId
        val gated = codecId == CodecConstants.CODEC_ID_H264 || codecId == CodecConstants.CODEC_ID_H265
        val keyframe = keyframeFlag || AnnexB.isKeyframe(data, codecId) == true
        // Codecs whose keyframes cannot be recognised are fed as they come.
        if (gated && !gate.admit(keyframe, nowMs())) {
            dropped.incrementAndGet()
            return
        }

        val codec = current.codec
        try {
            val index = current.takeInputBuffer(INPUT_WAIT_US)
            if (index < 0) {
                // The decoder is not keeping up. Dropping this access unit breaks every
                // picture that references it, so skip ahead to a fresh keyframe.
                dropUntilKeyframe("decoder_input_full after ${INPUT_WAIT_US / 1000} ms")
                return
            }
            val buffer = codec.getInputBuffer(index)
            if (buffer == null || !putCompleteAccessUnit(buffer, data)) {
                // The slot stays borrowed and is used for the next access unit.
                current.pendingInput = index
                handleOversized(data, timestamp100ns, keyframe, buffer?.capacity() ?: 0, retried)
                return
            }
            current.pendingInput = NO_INPUT
            codec.queueInputBuffer(index, 0, data.size, clock.next(timestamp100ns), 0)
            if (keyframe || !gated) gate.keyframeQueued()
        } catch (e: MediaCodec.CodecException) {
            dropped.incrementAndGet()
            recordError("decoder_feed ${describe(e)}", e)
            if (e.isTransient) {
                current.pendingInput = NO_INPUT
                gate.needKeyframe(nowMs())
            } else {
                restartDecoder()
            }
        } catch (e: IllegalStateException) {
            dropped.incrementAndGet()
            recordError("decoder_feed_illegal_state ${describe(e)}", e)
            restartDecoder()
        }
    }

    /**
     * An access unit does not fit the decoder's input buffer. An ordinary picture is dropped
     * and a keyframe requested, with the decoder left running. A keyframe would be just as
     * large next time, so for that the decoder is rebuilt once with a larger input buffer.
     */
    private fun handleOversized(
        data: ByteArray,
        timestamp100ns: Long?,
        keyframe: Boolean,
        capacity: Int,
        retried: Boolean
    ) {
        recordError("access unit of ${data.size} bytes exceeds the decoder input buffer of $capacity")
        val wanted = (data.size.toLong() * 3 / 2).coerceAtMost(MAX_INPUT_SIZE_LIMIT.toLong()).toInt()
        if (retried) {
            // A larger KEY_MAX_INPUT_SIZE made no difference; rebuilding again cannot help.
            inputGrowthFailed = true
        } else if (wanted > maxInputSize) {
            maxInputSize = wanted
        }
        if (keyframe && !retried && !inputGrowthFailed && data.size <= MAX_INPUT_SIZE_LIMIT) {
            startDecoder()
            if (session != null) {
                feedDecoder(data, timestamp100ns, keyframeFlag = true, retried = true)
                return
            }
        }
        dropUntilKeyframe(null)
    }

    private fun dropUntilKeyframe(reason: String?) {
        dropped.incrementAndGet()
        if (reason != null) recordError(reason)
        gate.needKeyframe(nowMs())
    }

    /** Rebuilds after a codec error, but not in a tight loop if the decoder keeps failing. */
    private fun restartDecoder() {
        if (startLimiter.tryAcquire(nowMs())) {
            startDecoder()
        } else {
            releaseDecoder()
        }
    }

    private fun releaseDecoder() {
        val current = session ?: return
        session = null
        current.running = false
        if (Thread.currentThread() !== current.thread) {
            try {
                // The drain thread wakes at least every OUTPUT_WAIT_US.
                current.thread.join(DRAIN_JOIN_MS)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
            }
        }
        try {
            current.codec.stop()
        } catch (_: Exception) {
        }
        try {
            current.codec.release()
        } catch (_: Exception) {
        }
        Diagnostics.logInfo("decoder_released ${current.name}")
    }

    private fun recordError(message: String, throwable: Throwable? = null) {
        lastError = message
        // Stored always; logged sparingly because this can run once per frame.
        if (errorLogLimiter.tryAcquire(nowMs())) Diagnostics.logError(message, throwable)
    }

    private fun describe(e: Throwable): String = when {
        e is MediaCodec.CodecException -> "${e.diagnosticInfo} (code ${e.errorCode})"
        else -> "${e.javaClass.simpleName}: ${e.message}"
    }

    /** One running codec and the thread that shows its pictures. */
    private inner class CodecSession(
        val codec: MediaCodec,
        val name: String,
        val hardware: Boolean,
        val startedNs: Long,
        val maxFps: Int?,
        val tuning: DecoderTuning
    ) : FrameReleasePolicy.Output {
        @Volatile
        var running = true

        @Volatile
        var failed = false

        @Volatile
        var failure: String? = null

        @Volatile
        var pictureShown = false

        @Volatile
        var firstPictureMs: Long? = null

        @Volatile
        var outputWidth = 0

        @Volatile
        var outputHeight = 0

        /** An input slot taken from the codec but not queued yet. Guarded by [lock]. */
        var pendingInput = NO_INPUT

        val thread = Thread({ drain() }, "decoder-drain")

        fun takeInputBuffer(timeoutUs: Long): Int {
            val pending = pendingInput
            return if (pending != NO_INPUT) pending else codec.dequeueInputBuffer(timeoutUs)
        }

        private val info = MediaCodec.BufferInfo()

        /**
         * Shows each picture as soon as the decoder has it, without waiting for the next
         * access unit and without holding it for a later refresh; see [FrameReleasePolicy]
         * for what is shown and what is dropped. Runs on the drain thread only.
         */
        private fun drain() {
            try {
                while (running) {
                    val pass = releasePolicy.drain(this, OUTPUT_WAIT_US, System::nanoTime)
                    if (pass.decoded > 0) decoded.addAndGet(pass.decoded.toLong())
                    if (pass.skipped > 0) skipped.addAndGet(pass.skipped.toLong())
                    if (pass.shown && running) pictureRendered()
                }
            } catch (e: Exception) {
                // Expected when the codec is stopped under us; a real error otherwise.
                if (running) {
                    failure = describe(e)
                    failed = true
                }
            }
        }

        override fun next(waitUs: Long): Int {
            var wait = waitUs
            while (running) {
                val index = codec.dequeueOutputBuffer(info, wait)
                if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    readOutputFormat()
                    // The picture the new format belongs to is usually right behind it.
                    wait = 0
                    continue
                }
                return if (index < 0) FrameReleasePolicy.NONE else index
            }
            return FrameReleasePolicy.NONE
        }

        override fun endOfStream(): Boolean = info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0

        override fun drop(index: Int) {
            codec.releaseOutputBuffer(index, false)
        }

        override fun show(index: Int, renderTimeNs: Long) {
            // With a render time the surface shows the picture at the next refresh at or
            // after it, and a later picture for the same refresh replaces this one.
            codec.releaseOutputBuffer(index, renderTimeNs)
        }

        private fun readOutputFormat() {
            val format = codec.outputFormat
            var width = if (format.containsKey(MediaFormat.KEY_WIDTH)) format.getInteger(MediaFormat.KEY_WIDTH) else 0
            var height = if (format.containsKey(MediaFormat.KEY_HEIGHT)) format.getInteger(MediaFormat.KEY_HEIGHT) else 0
            if (format.containsKey(KEY_CROP_LEFT) && format.containsKey(KEY_CROP_RIGHT)) {
                width = format.getInteger(KEY_CROP_RIGHT) - format.getInteger(KEY_CROP_LEFT) + 1
            }
            if (format.containsKey(KEY_CROP_TOP) && format.containsKey(KEY_CROP_BOTTOM)) {
                height = format.getInteger(KEY_CROP_BOTTOM) - format.getInteger(KEY_CROP_TOP) + 1
            }
            outputWidth = width
            outputHeight = height
            Diagnostics.logInfo("decoder_output_format $name ${width}x$height")
        }

        private fun pictureRendered() {
            val now = nowNs()
            rendered.incrementAndGet()
            fpsMeter.mark(now / 1_000_000)
            lastPictureNs = now
            if (!pictureShown) {
                firstPictureMs = (now - startedNs) / 1_000_000
                pictureShown = true
                Diagnostics.logInfo("decoder_first_picture $name after ${(now - startedNs) / 1_000_000} ms")
                try {
                    onFirstPicture?.invoke()
                } catch (_: Exception) {
                }
            }
        }
    }

    companion object {
        /** How long a frame waits for a free decoder input buffer before it is dropped. */
        private const val INPUT_WAIT_US = 100_000L
        private const val OUTPUT_WAIT_US = 10_000L
        private const val DRAIN_JOIN_MS = 500L
        private const val RESTART_INTERVAL_MS = 500L
        private const val ERROR_LOG_INTERVAL_MS = 1_000L
        private const val NO_INPUT = -1
        private const val MAX_DIMENSION = 8192

        /** Keyframes at 2560x1600 are around 230 KB; this leaves a wide margin. */
        private const val DEFAULT_MAX_INPUT_SIZE = 2 * 1024 * 1024
        private const val MAX_INPUT_SIZE_LIMIT = 16 * 1024 * 1024

        private const val KEY_CROP_LEFT = "crop-left"
        private const val KEY_CROP_RIGHT = "crop-right"
        private const val KEY_CROP_TOP = "crop-top"
        private const val KEY_CROP_BOTTOM = "crop-bottom"

        fun codecIdToMime(codecId: Int): String {
            return when (codecId) {
                CodecConstants.CODEC_ID_H265 -> "video/hevc"
                CodecConstants.CODEC_ID_AV1 -> "video/av01"
                CodecConstants.CODEC_ID_VP9 -> "video/x-vnd.on2.vp9"
                CodecConstants.CODEC_ID_EVC -> "video/evc"
                CodecConstants.CODEC_ID_LCEVC -> "video/lcevc"
                CodecConstants.CODEC_ID_H266 -> "video/vvc"
                else -> "video/avc"
            }
        }
    }
}

internal fun putCompleteAccessUnit(buffer: ByteBuffer, data: ByteArray): Boolean {
    if (data.size > buffer.capacity()) return false
    buffer.clear()
    buffer.put(data)
    return true
}

internal class DecoderTimestamps {
    private var previousUs: Long? = null

    fun reset() {
        previousUs = null
    }

    fun next(timestamp100ns: Long?): Long {
        val prior = previousUs
        val wireUs = timestamp100ns?.takeIf { it >= 0 }?.div(10)
        val next = if (prior == null) {
            wireUs ?: 0L
        } else {
            // Only the order matters to the decoder; the step is not the stream's frame period.
            wireUs?.coerceAtLeast(prior + 1) ?: (prior + 16_667L)
        }
        previousUs = next
        return next
    }
}
