package com.supermarsx.uberdisplay.input.deck

import com.supermarsx.uberdisplay.input.touchpad.PadFrameSpec
import com.supermarsx.uberdisplay.input.touchpad.PadGeometry
import com.supermarsx.uberdisplay.input.touchpad.PadLayout
import kotlin.math.abs
import kotlin.math.roundToInt

/*
 * Where the keyboard, the touchpad and the optional third region sit in the Keyboard and
 * touchpad mode. Nothing here uses Android types: lengths are plain numbers in one unit of
 * the caller's choosing (the screen passes pixels), so all of it is unit-tested on the JVM.
 */

/** The arrangements on offer (`deck_preset`). */
enum class DeckPreset(val value: String) {
    /** Touchpad below the keyboard, like a laptop. */
    BELOW("below"),
    RIGHT("right"),
    LEFT("left"),

    /** Keyboard with a small pad centred below it. */
    CENTRE("centre"),

    /** The keyboard in two halves with the pad between them. */
    SPLIT("split"),

    /** Both frames placed freely. */
    CUSTOM("custom");

    /** True when the divider moves left and right. */
    val sideBySide: Boolean get() = this == RIGHT || this == LEFT || this == SPLIT

    companion object {
        fun of(value: String?): DeckPreset = values().firstOrNull { it.value == value } ?: BELOW
    }
}

/** What the third region holds (`deck_extra`). */
enum class DeckExtra(val value: String) {
    NONE("none"), MACROS("macros"), NUMPAD("numpad");

    companion object {
        fun of(value: String?): DeckExtra = values().firstOrNull { it.value == value } ?: NONE
    }
}

/** The edge the third region lies along (`deck_extra_side`). */
enum class DeckSide(val value: String) {
    AUTO("auto"), TOP("top"), BOTTOM("bottom"), LEFT("left"), RIGHT("right");

    companion object {
        fun of(value: String?): DeckSide = values().firstOrNull { it.value == value } ?: AUTO
    }
}

/** The smallest each half may get, and the space kept between regions. */
data class DeckLimits(
    val minKeyboardWidth: Float = 0f,
    val minKeyboardHeight: Float = 0f,
    val minPadWidth: Float = 0f,
    val minPadHeight: Float = 0f,
    val gap: Float = 0f
)

/** One computed arrangement. Every rectangle lies inside the container it was made for. */
data class DeckRegions(
    val keyboard: PadLayout.Rect,
    val pad: PadLayout.Rect,
    val extra: PadLayout.Rect? = null,
    /** The band between the two halves that is dragged to trade space; null in Custom. */
    val divider: PadLayout.Rect? = null,
    /** True when [divider] is an upright line that moves left and right. */
    val dividerVertical: Boolean = false,
    /** Split keyboard: the share of the keyboard's width left empty in its middle, 0..1. */
    val splitGap: Float = 0f,
    /** The area the two halves share, after the third region was taken off. */
    val main: PadLayout.Rect = keyboard
)

object DeckGeometry {
    /** Limits of the pad's share of the space, in thousandths. */
    const val MIN_SHARE = 150
    const val MAX_SHARE = 700
    const val DEFAULT_SHARE = 350

    /** Limits of the third region's share of the container, in thousandths. */
    const val MIN_EXTRA = 100
    const val MAX_EXTRA = 400
    const val DEFAULT_EXTRA = 200

    /** Width over height of the small centred pad. */
    const val CENTRE_ASPECT = 1.6f

    /** The Custom layout before anything is moved: keyboard across the top, pad centred below. */
    val DEFAULT_KEYBOARD = PadFrameSpec(width = 1000, height = 600, anchor = 1)
    val DEFAULT_PAD = PadFrameSpec(width = 500, height = 380, anchor = 7)

    /**
     * How long the pad is along the divided axis of [length]. [share] is clamped to
     * [MIN_SHARE]..[MAX_SHARE], then both minimum sizes are kept; when the two minimums do
     * not fit together the space is divided in their proportion.
     */
    fun padLength(share: Int, length: Float, minPad: Float, minKeyboard: Float, gap: Float): Float {
        val room = (length - gap).coerceAtLeast(0f)
        if (room <= 0f) return 0f
        val needed = minPad + minKeyboard
        if (needed >= room) return if (needed > 0f) room * minPad / needed else room / 2f
        val wanted = room * share.coerceIn(MIN_SHARE, MAX_SHARE) / 1000f
        return wanted.coerceIn(minPad, room - minKeyboard)
    }

    /** The edge the third region takes when the setting is Automatic. */
    fun side(extra: DeckExtra, side: DeckSide, landscape: Boolean): DeckSide = when {
        side != DeckSide.AUTO -> side
        // A row of macros reads like a function row; a numpad belongs at the right hand.
        extra == DeckExtra.NUMPAD -> if (landscape) DeckSide.RIGHT else DeckSide.BOTTOM
        else -> DeckSide.TOP
    }

    /**
     * Takes the third region off [container]: the rest, and the region (null for none).
     * [size] is its share of the container along that axis, [MIN_EXTRA]..[MAX_EXTRA].
     */
    fun carve(
        container: PadLayout.Rect,
        extra: DeckExtra,
        side: DeckSide,
        size: Int,
        gap: Float
    ): Pair<PadLayout.Rect, PadLayout.Rect?> {
        if (extra == DeckExtra.NONE || side == DeckSide.AUTO) return container to null
        val c = container
        val share = size.coerceIn(MIN_EXTRA, MAX_EXTRA) / 1000f
        val upright = side == DeckSide.LEFT || side == DeckSide.RIGHT
        val length = if (upright) c.width else c.height
        val t = (length * share).coerceAtMost((length - gap).coerceAtLeast(0f))
        if (t <= 0f) return container to null
        return when (side) {
            DeckSide.TOP ->
                PadLayout.Rect(c.left, c.top + t + gap, c.right, c.bottom) to
                    PadLayout.Rect(c.left, c.top, c.right, c.top + t)
            DeckSide.LEFT ->
                PadLayout.Rect(c.left + t + gap, c.top, c.right, c.bottom) to
                    PadLayout.Rect(c.left, c.top, c.left + t, c.bottom)
            DeckSide.RIGHT ->
                PadLayout.Rect(c.left, c.top, c.right - t - gap, c.bottom) to
                    PadLayout.Rect(c.right - t, c.top, c.right, c.bottom)
            else ->
                PadLayout.Rect(c.left, c.top, c.right, c.bottom - t - gap) to
                    PadLayout.Rect(c.left, c.bottom - t, c.right, c.bottom)
        }
    }

    /** One of the fixed presets inside [c]. Custom has no preset of its own and gives Below. */
    fun preset(preset: DeckPreset, c: PadLayout.Rect, share: Int, limits: DeckLimits): DeckRegions {
        val gap = limits.gap.coerceAtLeast(0f)
        return when (preset) {
            DeckPreset.RIGHT, DeckPreset.LEFT -> {
                val w = padLength(share, c.width, limits.minPadWidth, limits.minKeyboardWidth, gap)
                if (preset == DeckPreset.RIGHT) {
                    DeckRegions(
                        keyboard = PadLayout.Rect(c.left, c.top, c.right - w - gap, c.bottom),
                        pad = PadLayout.Rect(c.right - w, c.top, c.right, c.bottom),
                        divider = PadLayout.Rect(c.right - w - gap, c.top, c.right - w, c.bottom),
                        dividerVertical = true, main = c
                    )
                } else {
                    DeckRegions(
                        keyboard = PadLayout.Rect(c.left + w + gap, c.top, c.right, c.bottom),
                        pad = PadLayout.Rect(c.left, c.top, c.left + w, c.bottom),
                        divider = PadLayout.Rect(c.left + w, c.top, c.left + w + gap, c.bottom),
                        dividerVertical = true, main = c
                    )
                }
            }
            DeckPreset.SPLIT -> {
                // The keyboard keeps the whole area; its two halves stand beside the pad.
                val w = padLength(share, c.width, limits.minPadWidth, limits.minKeyboardWidth, gap * 2f)
                val left = c.left + (c.width - w) / 2f
                DeckRegions(
                    keyboard = c,
                    pad = PadLayout.Rect(left, c.top, left + w, c.bottom),
                    divider = PadLayout.Rect(left + w, c.top, left + w + gap, c.bottom),
                    dividerVertical = true,
                    splitGap = if (c.width > 0f) ((w + gap * 2f) / c.width).coerceIn(0f, 1f) else 0f,
                    main = c
                )
            }
            else -> {
                val h = padLength(share, c.height, limits.minPadHeight, limits.minKeyboardHeight, gap)
                var pad = PadLayout.Rect(c.left, c.bottom - h, c.right, c.bottom)
                if (preset == DeckPreset.CENTRE) {
                    val w = (h * CENTRE_ASPECT).coerceIn(minOf(limits.minPadWidth, c.width), c.width)
                    val left = c.left + (c.width - w) / 2f
                    pad = PadLayout.Rect(left, pad.top, left + w, pad.bottom)
                }
                DeckRegions(
                    keyboard = PadLayout.Rect(c.left, c.top, c.right, c.bottom - h - gap),
                    pad = pad,
                    divider = PadLayout.Rect(c.left, c.bottom - h - gap, c.right, c.bottom - h),
                    dividerVertical = false, main = c
                )
            }
        }
    }

    /**
     * The pad's share, in thousandths, that puts the divider of [preset] under a finger at
     * ([x], [y]) inside [c]. Always within [MIN_SHARE]..[MAX_SHARE].
     */
    fun shareAt(preset: DeckPreset, c: PadLayout.Rect, x: Float, y: Float, gap: Float): Int {
        val g = gap.coerceAtLeast(0f)
        val raw = when (preset) {
            DeckPreset.RIGHT -> (c.right - x - g / 2f) / (c.width - g)
            DeckPreset.LEFT -> (x - c.left - g / 2f) / (c.width - g)
            DeckPreset.SPLIT -> 2f * (x - g / 2f - (c.left + c.right) / 2f) / (c.width - g * 2f)
            else -> (c.bottom - y - g / 2f) / (c.height - g)
        }
        if (raw.isNaN() || raw.isInfinite()) return DEFAULT_SHARE
        return (raw * 1000f).roundToInt().coerceIn(MIN_SHARE, MAX_SHARE)
    }

    /** True when the two rectangles cover some of the same area; touching edges do not count. */
    fun overlaps(a: PadLayout.Rect, b: PadLayout.Rect): Boolean =
        a.left < b.right - EPS && b.left < a.right - EPS && a.top < b.bottom - EPS && b.top < a.bottom - EPS

    private fun inside(r: PadLayout.Rect, c: PadLayout.Rect): Boolean =
        r.left >= c.left - EPS && r.top >= c.top - EPS && r.right <= c.right + EPS && r.bottom <= c.bottom + EPS

    /**
     * The no-overlap rule of Custom. [moving] is kept inside [container]; when it then lies
     * over [fixed] it is pushed off it by the shortest way that stays inside the container.
     * Null when there is no such way: the change is refused and the caller keeps what it had.
     */
    fun resolve(moving: PadLayout.Rect, fixed: PadLayout.Rect, container: PadLayout.Rect): PadLayout.Rect? {
        val m = PadGeometry.clamp(moving, container)
        if (!overlaps(m, fixed)) return m
        val shifts = listOf(
            fixed.left - m.right to 0f, fixed.right - m.left to 0f,
            0f to fixed.top - m.bottom, 0f to fixed.bottom - m.top
        )
        return shifts
            .map { (dx, dy) -> PadLayout.Rect(m.left + dx, m.top + dy, m.right + dx, m.bottom + dy) to abs(dx) + abs(dy) }
            .filter { inside(it.first, container) }
            .minByOrNull { it.second }?.first
    }

    /**
     * Both stored frames made to obey the no-overlap rule: the pad gives way first, then the
     * keyboard. Null when neither can: the caller falls back to a preset.
     */
    fun separate(
        keyboard: PadLayout.Rect,
        pad: PadLayout.Rect,
        container: PadLayout.Rect
    ): Pair<PadLayout.Rect, PadLayout.Rect>? {
        val k = PadGeometry.clamp(keyboard, container)
        val p = PadGeometry.clamp(pad, container)
        if (!overlaps(k, p)) return k to p
        resolve(p, k, container)?.let { return k to it }
        resolve(k, p, container)?.let { return it to p }
        return null
    }

    /**
     * [rect] moved, without changing its size, so that an edge or its centre line meets the
     * container's edges or centre, or an edge of [other], when one is within [threshold].
     * Each axis snaps on its own, to the nearest line.
     */
    fun snap(rect: PadLayout.Rect, container: PadLayout.Rect, other: PadLayout.Rect?, threshold: Float): PadLayout.Rect {
        fun nearest(deltas: List<Float>): Float =
            deltas.filter { abs(it) <= threshold }.minByOrNull { abs(it) } ?: 0f

        val xs = arrayListOf(
            container.left - rect.left, container.right - rect.right,
            (container.left + container.right) / 2f - (rect.left + rect.right) / 2f
        )
        val ys = arrayListOf(
            container.top - rect.top, container.bottom - rect.bottom,
            (container.top + container.bottom) / 2f - (rect.top + rect.bottom) / 2f
        )
        if (other != null) {
            xs += listOf(other.right - rect.left, other.left - rect.right, other.left - rect.left, other.right - rect.right)
            ys += listOf(other.bottom - rect.top, other.top - rect.bottom, other.top - rect.top, other.bottom - rect.bottom)
        }
        val dx = nearest(xs)
        val dy = nearest(ys)
        return PadGeometry.clamp(
            PadLayout.Rect(rect.left + dx, rect.top + dy, rect.right + dx, rect.bottom + dy), container
        )
    }

    /**
     * The whole arrangement inside [container]. The third region is taken off first; the
     * two halves share the rest. In Custom the halves come from [customKeyboard] and
     * [customPad] (fractions of that rest) and may not overlap unless [allowOverlap]; a
     * stored layout that cannot be separated falls back to Below.
     */
    fun layout(
        preset: DeckPreset,
        container: PadLayout.Rect,
        landscape: Boolean,
        share: Int,
        limits: DeckLimits,
        extra: DeckExtra = DeckExtra.NONE,
        side: DeckSide = DeckSide.AUTO,
        extraSize: Int = DEFAULT_EXTRA,
        customKeyboard: PadFrameSpec = DEFAULT_KEYBOARD,
        customPad: PadFrameSpec = DEFAULT_PAD,
        allowOverlap: Boolean = false
    ): DeckRegions {
        val (main, third) = carve(container, extra, side(extra, side, landscape), extraSize, limits.gap.coerceAtLeast(0f))
        if (preset != DeckPreset.CUSTOM) return preset(preset, main, share, limits).copy(extra = third)
        val k = PadGeometry.frame(customKeyboard, main, limits.minKeyboardWidth, limits.minKeyboardHeight)
        val p = PadGeometry.frame(customPad, main, limits.minPadWidth, limits.minPadHeight)
        if (allowOverlap) return DeckRegions(k, p, third, main = main)
        val apart = separate(k, p, main)
            ?: return preset(DeckPreset.BELOW, main, share, limits).copy(extra = third, divider = null)
        return DeckRegions(apart.first, apart.second, third, main = main)
    }

    private const val EPS = 0.01f
}
