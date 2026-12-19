package com.supermarsx.uberdisplay.input.touchpad

import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.roundToInt

/*
 * Where the touchpad sits on the screen and what the area around it does. Nothing here uses
 * Android types: lengths are plain numbers in one unit of the caller's choosing (the views
 * pass pixels for the frame and dp for the zones), so all of it is unit-tested on the JVM.
 */

/**
 * One saved touchpad layout, in the way the keyboard frame is stored: a size, a 3x3 anchor
 * and an opacity. [width] and [height] are thousandths of the usable area; [x] and [y] move
 * the pad away from its anchor, in thousandths of the usable width and height.
 */
data class PadFrameSpec(
    val width: Int = FULL,
    val height: Int = FULL,
    val opacity: Int = 100,
    /** 0..8, row-major over a 3x3 grid: 0 is top-left, 4 centre, 7 bottom-centre. */
    val anchor: Int = 4,
    val x: Int = 0,
    val y: Int = 0
) {
    /** True when the pad covers the whole usable area. */
    val isFull: Boolean get() = width >= FULL && height >= FULL

    /** The same layout with every value inside its range. */
    fun sanitized(): PadFrameSpec = PadFrameSpec(
        width.coerceIn(MIN_SIZE, FULL), height.coerceIn(MIN_SIZE, FULL),
        opacity.coerceIn(MIN_OPACITY, 100), anchor.coerceIn(0, 8),
        x.coerceIn(-FULL, FULL), y.coerceIn(-FULL, FULL)
    )

    companion object {
        const val FULL = 1000
        const val MIN_SIZE = 50
        const val MIN_OPACITY = 20
    }
}

/** The setting keys of a saved layout: one set per screen ([prefix]) and per orientation. */
object PadFrameKeys {
    const val FULL_SCREEN = "touchpad_full"
    const val OVERLAY = "touchpad_overlay"

    val FIELDS = listOf("width", "height", "opacity", "anchor", "x", "y")

    fun key(prefix: String, landscape: Boolean, field: String): String =
        "${prefix}_${if (landscape) "land" else "port"}_$field"

    /** Every key of one orientation's layout. */
    fun keys(prefix: String, landscape: Boolean): List<String> = FIELDS.map { key(prefix, landscape, it) }

    /** Reads a layout through [get], which returns null for a key that is not stored. */
    fun read(prefix: String, landscape: Boolean, default: PadFrameSpec, get: (String) -> Int?): PadFrameSpec =
        PadFrameSpec(
            get(key(prefix, landscape, "width")) ?: default.width,
            get(key(prefix, landscape, "height")) ?: default.height,
            get(key(prefix, landscape, "opacity")) ?: default.opacity,
            get(key(prefix, landscape, "anchor")) ?: default.anchor,
            get(key(prefix, landscape, "x")) ?: default.x,
            get(key(prefix, landscape, "y")) ?: default.y
        ).sanitized()

    /** The key and value pairs that store [spec]. */
    fun write(prefix: String, landscape: Boolean, spec: PadFrameSpec): Map<String, Int> {
        val s = spec.sanitized()
        return linkedMapOf(
            key(prefix, landscape, "width") to s.width,
            key(prefix, landscape, "height") to s.height,
            key(prefix, landscape, "opacity") to s.opacity,
            key(prefix, landscape, "anchor") to s.anchor,
            key(prefix, landscape, "x") to s.x,
            key(prefix, landscape, "y") to s.y
        )
    }
}

/** The shapes offered while editing the layout. */
enum class PadAspect(val ratio: Float) {
    /** Any shape. */
    FREE(0f),
    R16_10(16f / 10f),
    R16_9(16f / 9f),
    R4_3(4f / 3f),

    /** The shape of the PC screen, when its size is known. */
    PC(0f),

    /** The whole usable area. */
    FULL(0f);

    /** Width over height to keep, or null when the shape is free (or the PC size is unknown). */
    fun ratio(pcWidth: Int, pcHeight: Int): Float? = when (this) {
        FREE, FULL -> null
        PC -> if (pcWidth > 0 && pcHeight > 0) pcWidth.toFloat() / pcHeight else null
        else -> ratio
    }
}

/** The eight drag handles: which edges each one moves ([hx], [hy] are -1, 0 or 1). */
enum class PadHandle(val hx: Int, val hy: Int) {
    TOP_LEFT(-1, -1), TOP(0, -1), TOP_RIGHT(1, -1),
    LEFT(-1, 0), RIGHT(1, 0),
    BOTTOM_LEFT(-1, 1), BOTTOM(0, 1), BOTTOM_RIGHT(1, 1);

    /** Where the handle is drawn on [rect]. */
    fun x(rect: PadLayout.Rect): Float = rect.left + rect.width * (hx + 1) / 2f

    fun y(rect: PadLayout.Rect): Float = rect.top + rect.height * (hy + 1) / 2f

    companion object {
        /** The handle within [reach] of ([x], [y]), nearest first; null when none is. */
        fun at(rect: PadLayout.Rect, x: Float, y: Float, reach: Float): PadHandle? =
            values().map { it to hypot(it.x(rect) - x, it.y(rect) - y) }
                .filter { it.second <= reach }
                .minByOrNull { it.second }?.first
    }
}

object PadGeometry {
    /** Space kept free along each edge: system bars, a display cutout, rounded corners. */
    data class Insets(val left: Float = 0f, val top: Float = 0f, val right: Float = 0f, val bottom: Float = 0f)

    /** The part of a [width] x [height] container the pad may use. Never empty. */
    fun usable(width: Float, height: Float, insets: Insets = Insets()): PadLayout.Rect {
        val w = width.coerceAtLeast(1f)
        val h = height.coerceAtLeast(1f)
        var left = insets.left.coerceIn(0f, w)
        var right = w - insets.right.coerceIn(0f, w)
        var top = insets.top.coerceIn(0f, h)
        var bottom = h - insets.bottom.coerceIn(0f, h)
        // Insets that leave nothing are not believable: use the whole container.
        if (right - left < 1f) {
            left = 0f
            right = w
        }
        if (bottom - top < 1f) {
            top = 0f
            bottom = h
        }
        return PadLayout.Rect(left, top, right, bottom)
    }

    /** The rectangle [spec] describes inside [usable], no smaller than the minimum size. */
    fun frame(spec: PadFrameSpec, usable: PadLayout.Rect, minWidth: Float, minHeight: Float): PadLayout.Rect {
        val s = spec.sanitized()
        val w = (usable.width * s.width / PadFrameSpec.FULL)
            .coerceIn(minOf(minWidth, usable.width), usable.width)
        val h = (usable.height * s.height / PadFrameSpec.FULL)
            .coerceIn(minOf(minHeight, usable.height), usable.height)
        val freeX = usable.width - w
        val freeY = usable.height - h
        val left = (freeX * (s.anchor % 3) / 2f + usable.width * s.x / PadFrameSpec.FULL).coerceIn(0f, freeX)
        val top = (freeY * (s.anchor / 3) / 2f + usable.height * s.y / PadFrameSpec.FULL).coerceIn(0f, freeY)
        return PadLayout.Rect(usable.left + left, usable.top + top, usable.left + left + w, usable.top + top + h)
    }

    /** [rect] moved, if it must be, to lie inside [usable] (and shrunk when it is larger). */
    fun clamp(rect: PadLayout.Rect, usable: PadLayout.Rect): PadLayout.Rect {
        val w = minOf(rect.width, usable.width)
        val h = minOf(rect.height, usable.height)
        val left = rect.left.coerceIn(usable.left, usable.right - w)
        val top = rect.top.coerceIn(usable.top, usable.bottom - h)
        return PadLayout.Rect(left, top, left + w, top + h)
    }

    /** [rect] dragged by ([dx], [dy]) without leaving [usable]. */
    fun move(rect: PadLayout.Rect, dx: Float, dy: Float, usable: PadLayout.Rect): PadLayout.Rect =
        clamp(PadLayout.Rect(rect.left + dx, rect.top + dy, rect.right + dx, rect.bottom + dy), usable)

    /**
     * The layout that stores [rect]. Along each axis the pad snaps to the nearest of start,
     * centre and end when it is within [snap] of it; otherwise the distance from that anchor
     * is kept as an offset.
     */
    fun spec(rect: PadLayout.Rect, usable: PadLayout.Rect, opacity: Int, snap: Float): PadFrameSpec {
        val r = clamp(rect, usable)
        fun axis(pos: Float, free: Float, full: Float): Pair<Int, Int> {
            val anchors = floatArrayOf(0f, free / 2f, free)
            var index = 0
            for (i in 1..2) if (abs(pos - anchors[i]) < abs(pos - anchors[index])) index = i
            val off = pos - anchors[index]
            val offset = if (abs(off) <= snap) 0 else (off / full * PadFrameSpec.FULL).roundToInt()
            return index to offset
        }
        val (col, x) = axis(r.left - usable.left, usable.width - r.width, usable.width)
        val (row, y) = axis(r.top - usable.top, usable.height - r.height, usable.height)
        return PadFrameSpec(
            (r.width / usable.width * PadFrameSpec.FULL).roundToInt(),
            (r.height / usable.height * PadFrameSpec.FULL).roundToInt(),
            opacity, row * 3 + col, x, y
        ).sanitized()
    }

    /**
     * [rect] after [handle] was dragged by ([dx], [dy]). The opposite edge or corner stays
     * where it is, the pad stays inside [usable] and never gets smaller than the minimum.
     * With [aspect] (width over height) the shape is kept; an edge handle then grows the pad
     * evenly to both sides of the other axis.
     */
    fun resize(
        rect: PadLayout.Rect,
        handle: PadHandle,
        dx: Float,
        dy: Float,
        usable: PadLayout.Rect,
        minWidth: Float,
        minHeight: Float,
        aspect: Float? = null
    ): PadLayout.Rect {
        val minW = minOf(minWidth, usable.width)
        val minH = minOf(minHeight, usable.height)
        var left = rect.left
        var top = rect.top
        var right = rect.right
        var bottom = rect.bottom
        if (handle.hx < 0) left = (left + dx).coerceIn(usable.left, maxOf(usable.left, right - minW))
        if (handle.hx > 0) right = (right + dx).coerceIn(minOf(usable.right, left + minW), usable.right)
        if (handle.hy < 0) top = (top + dy).coerceIn(usable.top, maxOf(usable.top, bottom - minH))
        if (handle.hy > 0) bottom = (bottom + dy).coerceIn(minOf(usable.bottom, top + minH), usable.bottom)
        if (aspect == null || aspect <= 0f) return PadLayout.Rect(left, top, right, bottom)

        // The point that does not move, and how far the pad may reach from it.
        val fixedX = when {
            handle.hx < 0 -> rect.right
            handle.hx > 0 -> rect.left
            else -> (rect.left + rect.right) / 2f
        }
        val fixedY = when {
            handle.hy < 0 -> rect.bottom
            handle.hy > 0 -> rect.top
            else -> (rect.top + rect.bottom) / 2f
        }
        val roomW = when {
            handle.hx < 0 -> fixedX - usable.left
            handle.hx > 0 -> usable.right - fixedX
            else -> 2f * minOf(fixedX - usable.left, usable.right - fixedX)
        }
        val roomH = when {
            handle.hy < 0 -> fixedY - usable.top
            handle.hy > 0 -> usable.bottom - fixedY
            else -> 2f * minOf(fixedY - usable.top, usable.bottom - fixedY)
        }
        // A top or bottom handle sets the height; every other handle sets the width.
        var w = if (handle.hx == 0) (bottom - top) * aspect else right - left
        w = maxOf(w, minW, minH * aspect)
        w = minOf(w, roomW, roomH * aspect)
        val h = w / aspect
        val l = when {
            handle.hx < 0 -> fixedX - w
            handle.hx > 0 -> fixedX
            else -> fixedX - w / 2f
        }
        val t = when {
            handle.hy < 0 -> fixedY - h
            handle.hy > 0 -> fixedY
            else -> fixedY - h / 2f
        }
        return PadLayout.Rect(l, t, l + w, t + h)
    }

    /**
     * [rect] reshaped to [aspect] (width over height): the width is kept where the height
     * then still fits, the centre stays where it can, and the result lies inside [usable].
     */
    fun withAspect(rect: PadLayout.Rect, aspect: Float, usable: PadLayout.Rect): PadLayout.Rect {
        if (aspect <= 0f) return clamp(rect, usable)
        var w = minOf(rect.width, usable.width)
        var h = w / aspect
        if (h > usable.height) {
            h = usable.height
            w = h * aspect
        }
        val cx = (rect.left + rect.right) / 2f
        val cy = (rect.top + rect.bottom) / 2f
        return clamp(PadLayout.Rect(cx - w / 2f, cy - h / 2f, cx + w / 2f, cy + h / 2f), usable)
    }

    /**
     * The largest free band beside [pad] in a [width] x [height] container: above or below
     * it (full width) or left or right of it (full height). Null when none is at least
     * [minWidth] x [minHeight].
     */
    fun largestBand(
        width: Float,
        height: Float,
        pad: PadLayout.Rect,
        minWidth: Float,
        minHeight: Float
    ): PadLayout.Rect? = listOf(
        PadLayout.Rect(0f, pad.bottom, width, height),
        PadLayout.Rect(0f, 0f, width, pad.top),
        PadLayout.Rect(pad.right, 0f, width, height),
        PadLayout.Rect(0f, 0f, pad.left, height)
    ).filter { it.width >= minWidth && it.height >= minHeight }
        .maxByOrNull { it.width * it.height }

    /** Limits of [movementScale]. */
    const val MAX_MOVEMENT_SCALE = 4f

    /**
     * The factor on pointer movement for "Scale movement with pad size". Off, it is 1: the
     * same finger travel moves the pointer the same distance on a pad of any size. On, a
     * stroke across a small pad moves the pointer as far as a stroke across the whole
     * surface would: the surface's diagonal over the pad's, from 1 to [MAX_MOVEMENT_SCALE].
     */
    fun movementScale(
        enabled: Boolean,
        surfaceWidth: Float,
        surfaceHeight: Float,
        padWidth: Float,
        padHeight: Float
    ): Float {
        if (!enabled) return 1f
        val surface = hypot(surfaceWidth, surfaceHeight)
        val pad = hypot(padWidth, padHeight)
        if (surface.isNaN() || pad.isNaN() || surface <= 0f || pad <= 0f) return 1f
        return (surface / pad).coerceIn(1f, MAX_MOVEMENT_SCALE)
    }
}

/**
 * The zones of a touchpad surface whose pad covers only part of it. A touch outside every
 * zone is not for the touchpad: [zoneAt] returns null and the view leaves it alone.
 */
class PadZones(
    /** The pointer area. */
    val pad: PadLayout.Rect,
    val scroll: PadLayout.Rect?,
    val buttons: List<Pair<PadLayout.Zone, PadLayout.Rect>>,
    /** True when the button strip lies outside the pad region. */
    val buttonsOutside: Boolean = false,
    /** True when the scroll strip lies outside the pad region. */
    val scrollOutside: Boolean = false
) {
    /** What the area around the pad is used for (`touchpad_outside`). */
    enum class Outside(val value: String) {
        NONE("none"), BUTTONS("buttons"), SCROLL("scroll"), MACROS("macros"), KEYBOARD("keyboard");

        companion object {
            fun of(value: String?): Outside = values().firstOrNull { it.value == value } ?: NONE
        }
    }

    /** Where the scroll strip and the scrolling edge are (`touchpad_scroll_side`). */
    enum class ScrollSide(val value: String) {
        /** Right, or left with the left-handed layout. */
        AUTO("auto"), LEFT("left"), RIGHT("right");

        fun isLeft(leftHanded: Boolean): Boolean = this == LEFT || (this == AUTO && leftHanded)

        companion object {
            fun of(value: String?): ScrollSide = values().firstOrNull { it.value == value } ?: AUTO
        }
    }

    fun zoneAt(x: Float, y: Float): PadLayout.Zone? {
        for ((zone, rect) in buttons) if (rect.contains(x, y)) return zone
        if (scroll?.contains(x, y) == true) return PadLayout.Zone.SCROLL
        return if (pad.contains(x, y)) PadLayout.Zone.PAD else null
    }

    companion object {
        /** A strip moves outside the pad only when the free band there is at least this wide. */
        const val MIN_BAND = 32f

        /**
         * Lays out [region] (the pad region, inside a [surfaceWidth] x [surfaceHeight]
         * surface). The button strip and the scroll strip are cut from the region, as on a
         * full-size pad, unless [outside] asks for one of them beside it and there is room.
         */
        fun compute(
            surfaceWidth: Float,
            surfaceHeight: Float,
            region: PadLayout.Rect,
            strip: PadLayout.Strip,
            stripSize: Float,
            scrollEdge: Float,
            scrollLeft: Boolean,
            leftHanded: Boolean,
            outside: Outside = Outside.NONE
        ): PadZones {
            fun shifted(r: PadLayout.Rect) =
                PadLayout.Rect(r.left + region.left, r.top + region.top, r.right + region.left, r.bottom + region.top)

            // Beside the pad the strip is always shown; "hidden" then means along the bottom.
            val side = if (strip == PadLayout.Strip.HIDDEN) PadLayout.Strip.BOTTOM else strip
            val band = when (side) {
                PadLayout.Strip.TOP -> region.top
                PadLayout.Strip.LEFT -> region.left
                PadLayout.Strip.RIGHT -> surfaceWidth - region.right
                else -> surfaceHeight - region.bottom
            }
            val buttonsOutside = outside == Outside.BUTTONS && stripSize > 0f && band >= MIN_BAND

            val area: PadLayout.Rect
            val buttons: List<Pair<PadLayout.Zone, PadLayout.Rect>>
            if (buttonsOutside) {
                val t = minOf(stripSize, band)
                val whole = when (side) {
                    PadLayout.Strip.TOP -> PadLayout.Rect(region.left, region.top - t, region.right, region.top)
                    PadLayout.Strip.LEFT -> PadLayout.Rect(region.left - t, region.top, region.left, region.bottom)
                    PadLayout.Strip.RIGHT -> PadLayout.Rect(region.right, region.top, region.right + t, region.bottom)
                    else -> PadLayout.Rect(region.left, region.bottom, region.right, region.bottom + t)
                }
                val order = if (leftHanded) {
                    listOf(PadLayout.Zone.RIGHT, PadLayout.Zone.MIDDLE, PadLayout.Zone.LEFT)
                } else {
                    listOf(PadLayout.Zone.LEFT, PadLayout.Zone.MIDDLE, PadLayout.Zone.RIGHT)
                }
                val cuts = floatArrayOf(0f, 0.4f, 0.6f, 1f)
                val along = side == PadLayout.Strip.TOP || side == PadLayout.Strip.BOTTOM
                buttons = order.mapIndexed { i, zone ->
                    zone to if (along) {
                        PadLayout.Rect(
                            whole.left + whole.width * cuts[i], whole.top,
                            whole.left + whole.width * cuts[i + 1], whole.bottom
                        )
                    } else {
                        PadLayout.Rect(
                            whole.left, whole.top + whole.height * cuts[i],
                            whole.right, whole.top + whole.height * cuts[i + 1]
                        )
                    }
                }
                area = region
            } else {
                // The same cut as a full-size pad, moved to where the region is.
                val inner = PadLayout(
                    width = region.width, height = region.height,
                    strip = if (outside == Outside.BUTTONS) side else strip,
                    stripSize = stripSize, leftHanded = leftHanded
                )
                buttons = inner.buttons.map { (zone, rect) -> zone to shifted(rect) }
                area = shifted(inner.pad)
            }

            var scroll: PadLayout.Rect? = null
            var scrollOutside = false
            if (scrollEdge > 0f) {
                val room = if (scrollLeft) region.left else surfaceWidth - region.right
                // Not where the button strip already stands beside the pad.
                val taken = buttonsOutside &&
                    side == (if (scrollLeft) PadLayout.Strip.LEFT else PadLayout.Strip.RIGHT)
                if (outside == Outside.SCROLL && room >= MIN_BAND && !taken) {
                    val w = minOf(scrollEdge, room)
                    scroll = if (scrollLeft) {
                        PadLayout.Rect(region.left - w, area.top, region.left, area.bottom)
                    } else {
                        PadLayout.Rect(region.right, area.top, region.right + w, area.bottom)
                    }
                    scrollOutside = true
                } else {
                    val w = minOf(scrollEdge, area.width * 0.3f)
                    if (w > 0f) {
                        scroll = if (scrollLeft) {
                            PadLayout.Rect(area.left, area.top, area.left + w, area.bottom)
                        } else {
                            PadLayout.Rect(area.right - w, area.top, area.right, area.bottom)
                        }
                    }
                }
            }
            return PadZones(area, scroll, buttons, buttonsOutside, scrollOutside)
        }
    }
}
