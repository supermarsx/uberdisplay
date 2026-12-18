package com.supermarsx.uberdisplay.media

import android.media.MediaCodec
import android.media.MediaFormat
import android.view.Surface
import java.nio.ByteBuffer
import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.protocol.CodecConstants
import com.supermarsx.uberdisplay.protocol.Packet

data class DecoderStatus(
    val codecId: Int,
    val mimeType: String,
    val width: Int,
    val height: Int,
    val surfaceBound: Boolean,
    val decoderStarted: Boolean = false
)

class DecoderController {
    @Volatile
    private var surface: Surface? = null
    @Volatile
    private var status = DecoderStatus(
        codecId = CodecConstants.CODEC_ID_H264,
        mimeType = "video/avc",
        width = 0,
        height = 0,
        surfaceBound = false
    )

    private var decoder: MediaCodec? = null
    private val lock = Any()
    private val clock = DecoderTimestamps()

    fun setSurface(surface: Surface?) {
        synchronized(lock) {
            this.surface = surface
            status = status.copy(surfaceBound = surface != null)
            if (surface != null && status.width > 0 && status.height > 0) {
                initDecoder()
            } else if (surface == null) {
                releaseDecoder()
            }
        }
    }

    fun onConfigure(packet: Packet.Configure) {
        synchronized(lock) {
            val codecId = packet.codecId ?: CodecConstants.CODEC_ID_H264
            val mime = codecIdToMime(codecId)
            val changed = codecId != status.codecId ||
                packet.width != status.width ||
                packet.height != status.height
            status = status.copy(
                codecId = codecId,
                mimeType = mime,
                width = packet.width,
                height = packet.height
            )
            Diagnostics.logInfo("decoder_config codec=$codecId mime=$mime ${packet.width}x${packet.height}")
            if (changed && surface != null && packet.width > 0 && packet.height > 0) {
                initDecoder()
            }
        }
    }

    fun onFrame(data: ByteArray, timestamp100ns: Long? = null) {
        if (data.isEmpty()) return
        synchronized(lock) {
            feedDecoder(data, timestamp100ns)
        }
    }

    fun release() {
        synchronized(lock) {
            releaseDecoder()
        }
    }

    fun getStatus(): DecoderStatus = status

    /** Display setting "Low-latency decoding"; applies the next time the decoder starts. */
    @Volatile
    var lowLatency: Boolean = true

    private fun initDecoder() {
        releaseDecoder()
        val currentSurface = surface ?: return
        val mime = status.mimeType
        val format = MediaFormat.createVideoFormat(mime, status.width, status.height)
        // A display stream wants the newest frame now, not smooth playback later.
        if (lowLatency && android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.R) {
            format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
        }
        if (lowLatency && android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.M) {
            format.setInteger(MediaFormat.KEY_OPERATING_RATE, Short.MAX_VALUE.toInt())
            format.setInteger(MediaFormat.KEY_PRIORITY, 0)
        }
        try {
            val codec = MediaCodec.createDecoderByType(mime)
            codec.configure(format, currentSurface, null, 0)
            codec.start()
            decoder = codec
            clock.reset()
            status = status.copy(decoderStarted = true)
            Diagnostics.logInfo("decoder_init mime=$mime ${status.width}x${status.height}")
        } catch (e: Exception) {
            Diagnostics.logError("decoder_init_failed ${e.message}", e)
            status = status.copy(decoderStarted = false)
        }
    }

    private fun feedDecoder(data: ByteArray, timestamp100ns: Long?) {
        val codec = decoder ?: return
        try {
            val inputIndex = codec.dequeueInputBuffer(INPUT_TIMEOUT_US)
            if (inputIndex >= 0) {
                val inputBuffer = codec.getInputBuffer(inputIndex)
                if (inputBuffer == null || !putCompleteAccessUnit(inputBuffer, data)) {
                    // Recreating the decoder returns the borrowed slot without
                    // ever queuing a partial compressed picture.
                    Diagnostics.logError("decoder_rejected_access_unit size=${data.size}")
                    initDecoder()
                    return
                }
                codec.queueInputBuffer(inputIndex, 0, data.size, clock.next(timestamp100ns), 0)
            }
            drainOutput(codec)
        } catch (e: MediaCodec.CodecException) {
            Diagnostics.logError("decoder_feed_error ${e.diagnosticInfo}", e)
            if (!e.isRecoverable) {
                initDecoder()
            }
        } catch (e: IllegalStateException) {
            Diagnostics.logError("decoder_feed_illegal_state ${e.message}", e)
        }
    }

    private fun drainOutput(codec: MediaCodec) {
        val info = MediaCodec.BufferInfo()
        while (true) {
            val outputIndex = codec.dequeueOutputBuffer(info, OUTPUT_TIMEOUT_US)
            when {
                outputIndex >= 0 -> {
                    codec.releaseOutputBuffer(outputIndex, info.size > 0)
                    if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) {
                        return
                    }
                }
                outputIndex == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                    val newFormat = codec.outputFormat
                    Diagnostics.logInfo("decoder_format_changed $newFormat")
                }
                else -> return
            }
        }
    }

    private fun releaseDecoder() {
        try {
            decoder?.stop()
        } catch (_: Exception) {}
        try {
            decoder?.release()
        } catch (_: Exception) {}
        decoder = null
        status = status.copy(decoderStarted = false)
    }

    companion object {
        private const val INPUT_TIMEOUT_US = 5_000L
        private const val OUTPUT_TIMEOUT_US = 0L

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
            wireUs?.coerceAtLeast(prior + 1) ?: (prior + 16_667L)
        }
        previousUs = next
        return next
    }
}
