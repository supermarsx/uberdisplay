package com.supermarsx.uberdisplay.media

import android.content.Context
import android.hardware.display.DisplayManager
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.os.Build
import android.util.DisplayMetrics
import android.view.Display
import android.view.Surface
import com.supermarsx.uberdisplay.Diagnostics
import com.supermarsx.uberdisplay.protocol.CodecConstants
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.transport.ClientDisplay

/**
 * What this tablet's screen and video decoders can do: the mode it runs in, every mode it
 * supports, the largest and the fastest of them, density, HDR formats, and per codec the
 * best decoder's limits. Shown in Settings and sent to a host that asks for it
 * (`DisplayCaps`, data type 25).
 *
 * Widths and heights are in the device's natural orientation throughout.
 */
object DeviceDisplay {
    data class Mode(val width: Int, val height: Int, val refresh: Float)

    data class Snapshot(
        val current: Mode,
        /** Every supported mode, largest first. Never empty: at least [current]. */
        val modes: List<Mode>,
        val densityDpi: Int,
        /** `DeviceProtocol.HDR_*` bits. */
        val hdrMask: Int,
        val codecs: List<Packet.DisplayCodec>,
        /** Per codec, the frame rate its decoder supports at the size of [current]. */
        val codecRates: List<CodecRate> = emptyList()
    ) {
        /** The mode with the most pixels; among equals, the fastest. */
        val maxResolution: Mode
            get() = modes.maxWithOrNull(compareBy<Mode>({ it.width.toLong() * it.height }, { it.refresh }))
                ?: current

        /** The highest refresh rate of any mode, whatever its size. */
        val maxRefresh: Float
            get() = maxOf(current.refresh, modes.maxOfOrNull { it.refresh } ?: 0f)
    }

    /**
     * What the decoder reported for [codecId] supports at one picture size: [fps] whole
     * frames per second at [width]x[height] (the display's current mode, long side first).
     */
    data class CodecRate(val codecId: Int, val width: Int, val height: Int, val fps: Int)

    /** The codecs reported, in wire order, with the name MediaCodec knows them by. */
    val CODECS: List<Pair<Int, String>> = listOf(
        CodecConstants.CODEC_ID_H264 to "video/avc",
        CodecConstants.CODEC_ID_H265 to "video/hevc",
        CodecConstants.CODEC_ID_AV1 to "video/av01",
        CodecConstants.CODEC_ID_VP9 to "video/x-vnd.on2.vp9"
    )

    // region pure

    /** [modes] without duplicates, largest picture first and fastest first within a size. */
    fun sortModes(modes: List<Mode>): List<Mode> = modes
        .filter { it.width > 0 && it.height > 0 }
        .distinct()
        .sortedWith(
            compareByDescending<Mode> { it.width.toLong() * it.height }
                .thenByDescending { it.width }
                .thenByDescending { it.refresh }
        )

    /**
     * The mode list as it goes on the wire: whole Hz, no duplicates after rounding, at most
     * [DeviceProtocol.MAX_DISPLAY_MODES] entries (the smallest pictures are the ones left out).
     */
    fun wireModes(modes: List<Mode>): List<Packet.DisplayMode> = sortModes(modes)
        .map { Packet.DisplayMode(u16(it.width), u16(it.height), ClientDisplay.roundHz(it.refresh)) }
        .distinct()
        .take(DeviceProtocol.MAX_DISPLAY_MODES)

    /** `Display.HdrCapabilities.HDR_TYPE_*` values as the wire's HDR bits. */
    fun hdrMask(types: IntArray): Int {
        var mask = 0
        for (type in types) {
            mask = mask or when (type) {
                HDR_TYPE_DOLBY_VISION -> DeviceProtocol.HDR_DOLBY_VISION
                HDR_TYPE_HDR10 -> DeviceProtocol.HDR_HDR10
                HDR_TYPE_HLG -> DeviceProtocol.HDR_HLG
                HDR_TYPE_HDR10_PLUS -> DeviceProtocol.HDR_HDR10_PLUS
                else -> 0
            }
        }
        return mask
    }

    fun toCaps(snapshot: Snapshot): Packet.DisplayCaps {
        val max = snapshot.maxResolution
        return Packet.DisplayCaps(
            version = DeviceProtocol.DISPLAY_CAPS_VERSION,
            currentWidth = u16(snapshot.current.width),
            currentHeight = u16(snapshot.current.height),
            currentHz = ClientDisplay.roundHz(snapshot.current.refresh),
            maxWidth = u16(max.width),
            maxHeight = u16(max.height),
            maxHz = ClientDisplay.roundHz(snapshot.maxRefresh),
            densityDpi = u16(snapshot.densityDpi),
            hdrMask = snapshot.hdrMask and 0xFF,
            codecs = snapshot.codecs,
            modes = wireModes(snapshot.modes)
        )
    }

    /** The rate of [codecId]'s decoder at the display's own size, if the device told. */
    fun rateFor(snapshot: Snapshot, codecId: Int): CodecRate? =
        snapshot.codecRates.firstOrNull { it.codecId == codecId && it.fps > 0 }

    /** "240" for 240.0, "59.94" for 59.94. */
    fun formatHz(refresh: Float): String {
        val whole = Math.round(refresh)
        return if (Math.abs(refresh - whole) < 0.05f) {
            whole.toString()
        } else {
            String.format(java.util.Locale.US, "%.2f", refresh)
        }
    }

    fun codecName(codecId: Int): String = when (codecId) {
        CodecConstants.CODEC_ID_H264 -> "H.264"
        CodecConstants.CODEC_ID_H265 -> "H.265"
        CodecConstants.CODEC_ID_AV1 -> "AV1"
        CodecConstants.CODEC_ID_VP9 -> "VP9"
        else -> "codec $codecId"
    }

    fun hdrNames(mask: Int): List<String> = listOfNotNull(
        "HDR10".takeIf { mask and DeviceProtocol.HDR_HDR10 != 0 },
        "HLG".takeIf { mask and DeviceProtocol.HDR_HLG != 0 },
        "HDR10+".takeIf { mask and DeviceProtocol.HDR_HDR10_PLUS != 0 },
        "Dolby Vision".takeIf { mask and DeviceProtocol.HDR_DOLBY_VISION != 0 }
    )

    private fun u16(value: Int): Int = value.coerceIn(0, 0xFFFF)

    // Display.HdrCapabilities constants, spelled out so the mapping runs in plain JVM tests.
    private const val HDR_TYPE_DOLBY_VISION = 1
    private const val HDR_TYPE_HDR10 = 2
    private const val HDR_TYPE_HLG = 3
    private const val HDR_TYPE_HDR10_PLUS = 4

    // endregion

    // region device

    @Volatile
    private var app: Context? = null

    /** The decoder reported for one codec, with its limits kept for questions about other sizes. */
    private class Decoder(val entry: Packet.DisplayCodec, val video: MediaCodecInfo.VideoCapabilities)

    @Volatile
    private var cachedDecoders: List<Decoder>? = null

    fun install(context: Context) {
        app = context.applicationContext
    }

    /** The report for the host, or null before [install]. May take a moment the first time. */
    fun capsForHost(): Packet.DisplayCaps? {
        val context = app ?: return null
        val snapshot = probe(context)
        Diagnostics.logInfo("display_caps " + summary(snapshot))
        return toCaps(snapshot)
    }

    /** One line for the log: everything in the report except the mode list. */
    fun summary(snapshot: Snapshot): String {
        val max = snapshot.maxResolution
        val codecs = snapshot.codecs.joinToString(",") {
            "${codecName(it.codecId)}:${if (it.hardware) "hw" else "sw"}:" +
                "${it.maxWidth}x${it.maxHeight}@${it.maxFpsAtMax}" +
                (rateFor(snapshot, it.codecId)?.let { rate -> "/${rate.width}x${rate.height}@${rate.fps}" } ?: "")
        }
        return "now=${snapshot.current.width}x${snapshot.current.height}@${formatHz(snapshot.current.refresh)} " +
            "max=${max.width}x${max.height} maxHz=${formatHz(snapshot.maxRefresh)} " +
            "modes=${snapshot.modes.size} dpi=${snapshot.densityDpi} " +
            "hdr=${hdrNames(snapshot.hdrMask).joinToString("+").ifEmpty { "none" }} codecs=[$codecs]"
    }

    /**
     * Reads the display and the decoders. The display part is quick and always fresh; the
     * decoder list is slow the first time and kept afterwards, so call this off the main
     * thread when it might be the first.
     */
    fun probe(context: Context): Snapshot {
        val display = (context.applicationContext.getSystemService(Context.DISPLAY_SERVICE) as? DisplayManager)
            ?.getDisplay(Display.DEFAULT_DISPLAY)
        var current = Mode(0, 0, 0f)
        var modes = emptyList<Mode>()
        var density = context.resources.displayMetrics.densityDpi
        var hdr = 0
        if (display != null) {
            val metrics = DisplayMetrics()
            @Suppress("DEPRECATION")
            display.getRealMetrics(metrics)
            if (metrics.densityDpi > 0) density = metrics.densityDpi
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                val mode = display.mode
                // The rate the panel runs at now, which can differ from the mode's nominal one.
                current = Mode(mode.physicalWidth, mode.physicalHeight, display.refreshRate)
                modes = display.supportedModes.map { Mode(it.physicalWidth, it.physicalHeight, it.refreshRate) }
            } else {
                // No modes before Android 6: the real size, turned back to natural orientation.
                var width = metrics.widthPixels
                var height = metrics.heightPixels
                @Suppress("DEPRECATION")
                val rotation = display.rotation
                if (rotation == Surface.ROTATION_90 || rotation == Surface.ROTATION_270) {
                    width = height.also { height = width }
                }
                current = Mode(width, height, display.refreshRate)
                @Suppress("DEPRECATION")
                modes = display.supportedRefreshRates.map { Mode(width, height, it) }
            }
            hdr = hdrMask(hdrTypes(display))
        }
        val sorted = sortModes(modes).ifEmpty { listOf(current) }
        val decoders = decoders()
        return Snapshot(
            current, sorted, density, hdr, decoders.map { it.entry },
            decoders.mapNotNull { rateAt(it, current.width, current.height) }
        )
    }

    /** What [decoder] supports at a [width]x[height] picture, held either way up. */
    private fun rateAt(decoder: Decoder, width: Int, height: Int): CodecRate? {
        if (width <= 0 || height <= 0) return null
        val long = maxOf(width, height)
        val short = minOf(width, height)
        val fps = supportedFps(decoder.video, long, short) ?: return null
        return CodecRate(decoder.entry.codecId, long, short, fps)
    }

    /**
     * Whole frames per second [video] promises at [width]x[height], never rounded up; null
     * when it does not take that size. There is no ceiling here: a decoder that says 240,
     * 480 or 960 is reported as saying so.
     */
    internal fun supportedFps(video: MediaCodecInfo.VideoCapabilities, width: Int, height: Int): Int? {
        // Decoders want sizes on their block alignment; a panel's 1080 or 1600 may be off it.
        fun aligned(value: Int, alignment: Int): Int =
            if (alignment <= 1) value else (value + alignment - 1) / alignment * alignment
        return try {
            val w = aligned(width, video.widthAlignment)
            val h = aligned(height, video.heightAlignment)
            u16(Math.floor(video.getSupportedFrameRatesFor(w, h).upper + 0.01).toInt())
        } catch (_: RuntimeException) {
            null
        }
    }

    private fun hdrTypes(display: Display): IntArray {
        val found = LinkedHashSet<Int>()
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                display.mode.supportedHdrTypes.forEach { found.add(it) }
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                @Suppress("DEPRECATION")
                display.hdrCapabilities?.supportedHdrTypes?.forEach { found.add(it) }
            }
        } catch (_: RuntimeException) {
        }
        return found.toIntArray()
    }

    private fun decoders(): List<Decoder> {
        cachedDecoders?.let { return it }
        synchronized(this) {
            cachedDecoders?.let { return it }
            val found = try {
                val infos = MediaCodecList(MediaCodecList.ALL_CODECS).codecInfos
                CODECS.mapNotNull { (id, mime) -> bestDecoder(infos, id, mime) }
            } catch (e: RuntimeException) {
                Diagnostics.logError("display_caps_codecs_failed", e)
                return emptyList()
            }
            cachedDecoders = found
            return found
        }
    }

    /** The decoder for [mime] to report: a hardware one if there is any, then the largest. */
    private fun bestDecoder(infos: Array<MediaCodecInfo>, codecId: Int, mime: String): Decoder? {
        var best: Decoder? = null
        for (info in infos) {
            if (info.isEncoder) continue
            val type = info.supportedTypes.firstOrNull { it.equals(mime, ignoreCase = true) } ?: continue
            val video: MediaCodecInfo.VideoCapabilities
            val candidate = try {
                video = info.getCapabilitiesForType(type).videoCapabilities ?: continue
                val width = video.supportedWidths.upper
                // The tallest picture at full width, not the tallest picture of any width.
                val height = try {
                    video.getSupportedHeightsFor(width).upper
                } catch (_: IllegalArgumentException) {
                    video.supportedHeights.upper
                }
                val fps = try {
                    video.getSupportedFrameRatesFor(width, height).upper
                } catch (_: IllegalArgumentException) {
                    video.supportedFrameRates.upper.toDouble()
                }
                Packet.DisplayCodec(
                    codecId = codecId,
                    hardware = isHardware(info),
                    maxWidth = u16(width),
                    maxHeight = u16(height),
                    // Whole frames per second the decoder promises; never rounded up.
                    maxFpsAtMax = u16(Math.floor(fps + 0.01).toInt())
                )
            } catch (_: RuntimeException) {
                continue
            }
            val current = best?.entry
            val better = current == null ||
                (candidate.hardware && !current.hardware) ||
                (candidate.hardware == current.hardware &&
                    candidate.maxWidth.toLong() * candidate.maxHeight >
                    current.maxWidth.toLong() * current.maxHeight)
            if (better) best = Decoder(candidate, video)
        }
        return best
    }

    private fun isHardware(info: MediaCodecInfo): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) return info.isHardwareAccelerated
        val name = info.name.lowercase()
        return !(name.startsWith("omx.google.") || name.startsWith("c2.android.") || name.contains(".sw."))
    }

    // endregion
}
