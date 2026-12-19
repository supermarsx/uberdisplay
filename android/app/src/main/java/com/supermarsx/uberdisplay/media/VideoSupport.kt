package com.supermarsx.uberdisplay.media

import com.supermarsx.uberdisplay.protocol.CodecConstants
import com.supermarsx.uberdisplay.protocol.FramedPacketWriter
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.transport.TransportOutbox

/** Lets an action through at most once per [minIntervalMs]. Times are any monotonic clock. */
class RateLimiter(private val minIntervalMs: Long) {
    private var armed = false
    private var lastMs = 0L

    @Synchronized
    fun tryAcquire(nowMs: Long): Boolean {
        if (armed && nowMs - lastMs < minIntervalMs) return false
        armed = true
        lastMs = nowMs
        return true
    }

    @Synchronized
    fun reset() {
        armed = false
    }
}

/**
 * Events per second over a sliding window, for the measured frame rate. [capacity] is the
 * most events the window can hold, so it is also the highest rate that reads true.
 */
class FpsMeter(private val windowMs: Long = 1_000L, capacity: Int = 2_048) {
    private val times = LongArray(capacity)
    private var next = 0
    private var count = 0

    @Synchronized
    fun mark(nowMs: Long) {
        times[next] = nowMs
        next = (next + 1) % times.size
        if (count < times.size) count++
    }

    @Synchronized
    fun fps(nowMs: Long): Float {
        var recent = 0
        for (i in 0 until count) {
            val age = nowMs - times[i]
            if (age in 0 until windowMs) recent++
        }
        return recent * 1000f / windowMs
    }

    @Synchronized
    fun reset() {
        next = 0
        count = 0
    }
}

/** Keyframe detection for Annex B (start code delimited) H.264 and H.265 access units. */
object AnnexB {
    /**
     * True when the access unit can start a decoder (IDR/IRAP picture, or it carries
     * parameter sets), false when it is an ordinary picture, null when it cannot be told:
     * another codec, or no NAL start code in the data.
     */
    fun isKeyframe(data: ByteArray, codecId: Int, offset: Int = 0, length: Int = data.size - offset): Boolean? {
        val hevc = when (codecId) {
            CodecConstants.CODEC_ID_H264 -> false
            CodecConstants.CODEC_ID_H265 -> true
            else -> return null
        }
        val end = offset + length
        var i = offset
        var sawNal = false
        // Stops at the first picture slice, which is the first or second NAL in practice.
        while (i + 3 < end) {
            if (data[i].toInt() != 0 || data[i + 1].toInt() != 0 || data[i + 2].toInt() != 1) {
                i++
                continue
            }
            sawNal = true
            val header = data[i + 3].toInt() and 0xFF
            if (hevc) {
                val type = (header shr 1) and 0x3F
                when (type) {
                    in 16..23 -> return true // IRAP pictures
                    in 32..34 -> return true // VPS, SPS, PPS
                    in 0..31 -> return false // any other picture slice
                }
            } else {
                when (header and 0x1F) {
                    5, 7, 8 -> return true // IDR slice, SPS, PPS
                    in 1..4 -> return false // non-IDR slice or slice partition
                }
            }
            i += 4
        }
        return if (sawNal) false else null
    }
}

/**
 * Decides which access units may go to the decoder. After the decoder starts, or after an
 * access unit had to be dropped, everything up to the next keyframe would decode to garbage,
 * so it is skipped while the host is asked (rate-limited) for a keyframe.
 */
class KeyframeGate(
    private val limiter: RateLimiter = RateLimiter(REQUEST_INTERVAL_MS),
    private val request: () -> Unit
) {
    @Volatile
    var awaiting = false
        private set

    @Volatile
    var requests = 0L
        private set

    /** A decoder was (re)started or lost an access unit: nothing decodes until a keyframe. */
    fun needKeyframe(nowMs: Long) {
        awaiting = true
        ask(nowMs)
    }

    /** Whether this access unit should be decoded. Skipped ones repeat the request. */
    fun admit(keyframe: Boolean, nowMs: Long): Boolean {
        if (!awaiting) return true
        if (keyframe) return true
        ask(nowMs)
        return false
    }

    /** The keyframe was accepted by the decoder. */
    fun keyframeQueued() {
        awaiting = false
    }

    fun reset() {
        awaiting = false
        requests = 0
        limiter.reset()
    }

    private fun ask(nowMs: Long) {
        if (!limiter.tryAcquire(nowMs)) return
        requests++
        request()
    }

    companion object {
        const val REQUEST_INTERVAL_MS = 250L
    }
}

/** Client -> host commands the decoder path sends. */
object HostCommands {
    /** `Command` id the host answers with a keyframe on the next frame it sends. */
    const val REQUEST_KEYFRAME = 1

    fun requestKeyframe() {
        val bytes = FramedPacketWriter().write(Packet.Command(commandId = REQUEST_KEYFRAME))
        if (bytes.isNotEmpty()) TransportOutbox.tcpQueue.enqueue(bytes)
    }
}

/** What the session screen should say about the picture. */
enum class VideoPhase {
    /** The host has not configured a stream. */
    IDLE,

    /** A stream is configured but no picture has been shown yet. */
    STARTING,

    /** Pictures are being shown. */
    PLAYING,

    /** Nothing has arrived from the host for a while. */
    STALLED,

    /** Video arrives but no picture comes out of the decoder. */
    DECODER_STUCK,

    /** No decoder could be started for the configured stream. */
    DECODER_FAILED;

    companion object {
        /** How long without a frame (the host repeats an unchanged picture every 200 ms). */
        const val STALL_MS = 2_500L

        fun of(status: DecoderStatus): VideoPhase {
            if (status.width <= 0 || status.height <= 0) return IDLE
            if (!status.decoderStarted) {
                return if (status.surfaceBound && status.lastError != null) DECODER_FAILED else STARTING
            }
            val sinceFrame = status.msSinceLastFrame
            val receiving = sinceFrame != null && sinceFrame <= STALL_MS
            if (!status.pictureShown) {
                val starting = status.msSinceDecoderStart
                return if (receiving && starting != null && starting > STALL_MS) DECODER_STUCK else STARTING
            }
            if (!receiving) return STALLED
            val sincePicture = status.msSinceLastPicture
            return if (sincePicture != null && sincePicture > STALL_MS) DECODER_STUCK else PLAYING
        }
    }
}

/** How a decoder is set up for a display stream, most eager first. */
enum class DecoderTuning {
    /** Low latency, realtime priority, and told to run as fast as it can. */
    FASTEST,

    /** The same, but told to run at the stream's rate, for decoders that refuse "as fast as it can". */
    STREAM_RATE,

    /** Nothing but the picture size: what every decoder accepts. */
    PLAIN
}

/**
 * The frame rate a decoder is told to be ready for: the measured rate of the stream when
 * that is higher, else the display's refresh rate, and never under 60. A rate the decoder
 * says it cannot reach at this size ([decoderMaxFps]) is not asked for. No upper limit of
 * its own: 240, 360 and 480 pass through.
 */
fun decoderTargetRate(streamFps: Float, displayHz: Int, decoderMaxFps: Int?): Int {
    val stream = if (streamFps.isNaN() || streamFps < 0f) 0 else Math.ceil(streamFps.toDouble()).toInt()
    val wanted = maxOf(stream, displayHz, MIN_DECODER_RATE)
    return if (decoderMaxFps != null && decoderMaxFps >= MIN_DECODER_RATE) wanted.coerceAtMost(decoderMaxFps) else wanted
}

/**
 * `KEY_OPERATING_RATE` for [tuning]: the largest value the key takes, which decoders read
 * as "as fast as possible", or the stream's [rate].
 */
fun decoderOperatingRate(tuning: DecoderTuning, rate: Int): Int =
    if (tuning == DecoderTuning.FASTEST) Short.MAX_VALUE.toInt() else rate

private const val MIN_DECODER_RATE = 60

/** Decoder names Android ships as software implementations. */
fun isSoftwareDecoderName(name: String): Boolean {
    val lower = name.lowercase()
    return lower.startsWith("omx.google.") || lower.startsWith("c2.android.") ||
        lower.startsWith("omx.ffmpeg.") || lower.contains(".sw.") || lower.endsWith(".sw")
}

/**
 * Vendor low-latency switches for decoders that predate `KEY_LOW_LATENCY` or ignore it.
 * Chosen by decoder name so a key is only ever given to the vendor that defines it.
 */
fun lowLatencyVendorKeys(decoderName: String): Map<String, Int> {
    val lower = decoderName.lowercase()
    return when {
        lower.contains("qcom") || lower.contains("qti") ->
            mapOf("vendor.qti-ext-dec-low-latency.enable" to 1)
        lower.contains("hisi") -> mapOf(
            "vendor.hisi-ext-low-latency-video-dec.video-scene-for-low-latency-req" to 1,
            "vendor.hisi-ext-low-latency-video-dec.video-scene-for-low-latency-rdy" to -1
        )
        lower.contains("exynos") -> mapOf("vendor.rtc-ext-dec-low-latency.enable" to 1)
        lower.contains("amlogic") -> mapOf("vendor.low-latency.enable" to 1)
        lower.contains("mtk") -> mapOf("vdec-lowlatency" to 1)
        else -> emptyMap()
    }
}
