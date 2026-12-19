package com.supermarsx.uberdisplay.input

import android.content.SharedPreferences
import kotlin.math.PI
import kotlin.math.pow
import kotlin.math.roundToInt

/** The Pen settings that shape a stylus sample, as plain values. */
data class PenSettings(
    val pressureMin: Float = 0f,
    val pressureMax: Float = 1f,
    val pressureGamma: Float = 1f,
    val pressureSmoothing: Float = 0f,
    val positionSmoothing: Float = 0f,
    val offsetXPx: Float = 0f,
    val offsetYPx: Float = 0f,
    val marginX: Float = 0f,
    val marginY: Float = 0f
) {
    companion object {
        fun load(prefs: SharedPreferences, density: Float): PenSettings =
            read(prefs::getInt, prefs::getString, density)

        /** The same reading from any source of values (the pen test screen's compare mode). */
        fun read(int: (String, Int) -> Int, text: (String, String?) -> String?, density: Float): PenSettings {
            val min = int("pen_pressure_min", 0) / 100f
            return PenSettings(
                pressureMin = min,
                pressureMax = (int("pen_pressure_max", 100) / 100f)
                    .coerceAtLeast(min + 0.05f),
                pressureGamma = PenMath.gammaFor(text("pen_pressure_curve", "linear")),
                pressureSmoothing = int("pen_pressure_smoothing", 0) / 100f,
                positionSmoothing = int("pen_position_smoothing", 0) / 100f,
                offsetXPx = PenMath.offsetToPx(int("pen_offset_x", 0), density),
                offsetYPx = PenMath.offsetToPx(int("pen_offset_y", 0), density),
                marginX = int("pen_margin_x", 0) / 100f,
                marginY = int("pen_margin_y", 0) / 100f
            )
        }
    }
}

/** Pure pen arithmetic shared by the session ([PointerRouter]) and the pen test screen. */
object PenMath {
    const val WIRE_MAX = 32767

    /** The offset settings count in half density-independent pixels. */
    const val OFFSET_UNITS_PER_DP = 2f
    const val OFFSET_LIMIT = 40

    fun gammaFor(curve: String?): Float = when (curve) {
        "soft" -> 0.6f
        "softer" -> 0.4f
        "firm" -> 1.6f
        "firmer" -> 2.4f
        else -> 1f
    }

    fun offsetToPx(units: Int, density: Float): Float = units * density / OFFSET_UNITS_PER_DP

    fun pxToOffset(px: Float, density: Float): Int {
        if (density <= 0f || px.isNaN()) return 0
        return (px * OFFSET_UNITS_PER_DP / density).roundToInt().coerceIn(-OFFSET_LIMIT, OFFSET_LIMIT)
    }

    /**
     * The offset setting that moves where the pen was reported ([tapped]) onto where it was
     * aimed ([targets]): the mean error, in setting units. Both lists hold x, y pairs.
     */
    fun offsetFromTaps(targets: List<FloatArray>, tapped: List<FloatArray>, density: Float): Pair<Int, Int> {
        val count = minOf(targets.size, tapped.size)
        if (count == 0) return 0 to 0
        var dx = 0f
        var dy = 0f
        for (i in 0 until count) {
            dx += targets[i][0] - tapped[i][0]
            dy += targets[i][1] - tapped[i][1]
        }
        return pxToOffset(dx / count, density) to pxToOffset(dy / count, density)
    }

    /** Raw 0..1 pressure through the min/max range and the feel curve. */
    fun shapePressure(raw: Float, settings: PenSettings): Float {
        val ranged = ((raw - settings.pressureMin) / (settings.pressureMax - settings.pressureMin))
            .coerceIn(0f, 1f)
        return ranged.pow(settings.pressureGamma)
    }

    /** Maps a view coordinate to 0..32767, optionally using only the centre of the surface. */
    fun normalize(value: Float, size: Int, margin: Float): Int {
        if (size <= 0) return 0
        val start = size * margin
        val span = (size - 2 * start).coerceAtLeast(1f)
        return (((value - start) / span).coerceIn(0f, 1f) * WIRE_MAX).toInt()
    }

    fun pressureToWire(pressure: Float): Int = (pressure * WIRE_MAX).toInt()

    /** Tilt in radians (0 upright, pi/2 flat) to 0..32767. */
    fun tiltToWire(radians: Float): Int = ((radians / (PI / 2)).coerceIn(0.0, 1.0) * WIRE_MAX).toInt()

    /** Orientation in radians (-pi..pi) to -32767..32767. */
    fun rotationToWire(radians: Float): Int = ((radians / PI).coerceIn(-1.0, 1.0) * WIRE_MAX).toInt()
}

/**
 * Applies offset, smoothing and the pressure settings to a stream of stylus samples. After
 * [process] the result is in [x], [y] and [pressure].
 */
class PenProcessor(var settings: PenSettings = PenSettings()) {
    var x = 0f
        private set
    var y = 0f
        private set
    var pressure = 0f
        private set

    private var smoothX = Float.NaN
    private var smoothY = Float.NaN
    private var smoothPressure = 0f

    fun process(rawX: Float, rawY: Float, rawPressure: Float, contact: Boolean) {
        val s = settings
        var px = rawX + s.offsetXPx
        var py = rawY + s.offsetYPx
        if (s.positionSmoothing > 0f && !smoothX.isNaN()) {
            px = smoothX + (px - smoothX) * (1f - s.positionSmoothing)
            py = smoothY + (py - smoothY) * (1f - s.positionSmoothing)
        }
        smoothX = px
        smoothY = py
        x = px
        y = py

        var p = 0f
        if (contact) {
            p = PenMath.shapePressure(rawPressure, s)
            if (s.pressureSmoothing > 0f) {
                p = smoothPressure + (p - smoothPressure) * (1f - s.pressureSmoothing)
            }
            smoothPressure = p
            // Contact with zero pressure reads as a lift on the host.
            p = p.coerceAtLeast(MIN_CONTACT_PRESSURE)
        }
        pressure = p
    }

    /** The tip lifted: the next stroke starts its pressure smoothing from nothing. */
    fun liftPressure() {
        smoothPressure = 0f
    }

    /** The pen left: forget position and pressure history. */
    fun reset() {
        smoothX = Float.NaN
        smoothY = Float.NaN
        smoothPressure = 0f
    }

    companion object {
        const val MIN_CONTACT_PRESSURE = 1f / 1024f
    }
}
