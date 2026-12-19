package com.supermarsx.uberdisplay.picture

import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/** How the PC's picture is placed on the device's screen (Display settings, "Picture mode"). */
enum class PictureMode(val value: String) {
    /** Whole picture visible, proportions kept, bars where the shapes differ. */
    FIT("fit"),

    /** Proportions kept, scaled to cover the screen, the overflow cropped evenly. */
    FILL("fill"),

    /** Fit, enlarged by a zoom factor and moved by a pan. */
    ZOOM("zoom"),

    /** Fills the screen exactly; the only mode that changes the proportions. */
    STRETCH("stretch");

    companion object {
        fun of(value: String?): PictureMode = values().firstOrNull { it.value == value } ?: FIT
    }
}

/** Where the picture sits when it is smaller than the screen along one direction. */
enum class PictureAnchor(val value: String) {
    CENTER("center"), TOP("top"), BOTTOM("bottom"), LEFT("left"), RIGHT("right");

    companion object {
        fun of(value: String?): PictureAnchor = values().firstOrNull { it.value == value } ?: CENTER
    }
}

/** A position on the picture in wire units, 0..32767 from its left/top to its right/bottom edge. */
data class PicturePoint(val x: Int, val y: Int)

/**
 * The rectangle the picture occupies, in the pixels of the view that shows it. It may be
 * larger than the view and start at a negative position (Fill, Zoom).
 */
data class PictureRect(val left: Int, val top: Int, val width: Int, val height: Int) {
    val right: Int get() = left + width
    val bottom: Int get() = top + height
    val isEmpty: Boolean get() = width <= 0 || height <= 0

    /** True for a view position that is on the picture, its edges included. */
    fun contains(x: Float, y: Float): Boolean =
        !isEmpty && x >= left && x <= right && y >= top && y <= bottom

    /**
     * A view x as 0..32767 across the picture, clamped at its edges. [margin] (0..0.5) leaves
     * that share of the picture unused on both sides, as the pen margin settings do.
     */
    fun wireX(x: Float, margin: Float = 0f): Int = wire(x - left, width, margin)

    fun wireY(y: Float, margin: Float = 0f): Int = wire(y - top, height, margin)

    /** The picture position of a view point, or null when the point is outside the picture. */
    fun normalized(x: Float, y: Float): PicturePoint? = if (contains(x, y)) clamped(x, y) else null

    /** The picture position nearest to a view point: a point outside lands on the edge. */
    fun clamped(x: Float, y: Float): PicturePoint = PicturePoint(wireX(x), wireY(y))

    /** The rectangle part of the way ([t] 0..1) from this one to [to]. */
    fun lerp(to: PictureRect, t: Float): PictureRect {
        val f = t.coerceIn(0f, 1f)
        fun mix(a: Int, b: Int) = (a + (b - a) * f).roundToInt()
        return PictureRect(mix(left, to.left), mix(top, to.top), mix(width, to.width), mix(height, to.height))
    }

    companion object {
        const val WIRE_MAX = 32767

        /** Same arithmetic as the whole-view mapping used before the picture rectangle. */
        fun wire(value: Float, size: Int, margin: Float): Int {
            if (size <= 0) return 0
            val start = size * margin
            val span = (size - 2 * start).coerceAtLeast(1f)
            return (((value - start) / span).coerceIn(0f, 1f) * WIRE_MAX).toInt()
        }
    }
}

/**
 * Where a picture of [pictureWidth] x [pictureHeight] is shown in a view of [viewWidth] x
 * [viewHeight]. No Android types: everything the screen and the input path need to agree on
 * comes from here.
 *
 * [zoom] (1 = Fit) and the pan only apply in [PictureMode.ZOOM]. The pan is in view pixels,
 * measured from the centred position, positive to the right and down. It is limited so the
 * picture always covers the view along a direction in which it is larger than the view, and
 * is not used along a direction in which it is smaller (there [anchor] decides).
 */
class PictureGeometry(
    val pictureWidth: Int,
    val pictureHeight: Int,
    val viewWidth: Int,
    val viewHeight: Int,
    val mode: PictureMode = PictureMode.FIT,
    val anchor: PictureAnchor = PictureAnchor.CENTER,
    zoom: Float = 1f,
    panX: Float = 0f,
    panY: Float = 0f
) {
    /** False while a size is unknown (0): the rectangle is then the whole view. */
    val valid: Boolean = pictureWidth > 0 && pictureHeight > 0 && viewWidth > 0 && viewHeight > 0

    /** The zoom in effect: within [MIN_ZOOM]..[MAX_ZOOM], and 1 outside Zoom mode. */
    val zoom: Float = if (mode == PictureMode.ZOOM && !zoom.isNaN()) zoom.coerceIn(MIN_ZOOM, MAX_ZOOM) else 1f

    /** The displayed rectangle, in view pixels. */
    val rect: PictureRect

    /** The pan in effect, after limiting. */
    val panX: Float
    val panY: Float

    /** The pan may go from minus to plus this value; 0 when the picture cannot be moved. */
    val maxPanX: Float
    val maxPanY: Float

    init {
        if (!valid) {
            rect = PictureRect(0, 0, max(viewWidth, 0), max(viewHeight, 0))
            this.panX = 0f
            this.panY = 0f
            maxPanX = 0f
            maxPanY = 0f
        } else {
            val ratioX = viewWidth.toDouble() / pictureWidth
            val ratioY = viewHeight.toDouble() / pictureHeight
            val width: Int
            val height: Int
            when (mode) {
                PictureMode.STRETCH -> {
                    width = viewWidth
                    height = viewHeight
                }
                PictureMode.FILL -> {
                    val scale = max(ratioX, ratioY)
                    width = max((pictureWidth * scale).roundToInt(), viewWidth)
                    height = max((pictureHeight * scale).roundToInt(), viewHeight)
                }
                PictureMode.FIT, PictureMode.ZOOM -> {
                    val scale = min(ratioX, ratioY)
                    val fitWidth = (pictureWidth * scale).roundToInt().coerceIn(1, viewWidth)
                    val fitHeight = (pictureHeight * scale).roundToInt().coerceIn(1, viewHeight)
                    width = max((pictureWidth * scale * this.zoom).roundToInt(), fitWidth)
                    height = max((pictureHeight * scale * this.zoom).roundToInt(), fitHeight)
                }
            }
            val movable = mode == PictureMode.ZOOM
            val x = place(
                width, viewWidth, if (movable && !panX.isNaN()) panX else 0f, movable,
                anchor == PictureAnchor.LEFT, anchor == PictureAnchor.RIGHT
            )
            val y = place(
                height, viewHeight, if (movable && !panY.isNaN()) panY else 0f, movable,
                anchor == PictureAnchor.TOP, anchor == PictureAnchor.BOTTOM
            )
            rect = PictureRect(x.start, y.start, width, height)
            this.panX = x.pan
            this.panY = y.pan
            maxPanX = x.maxPan
            maxPanY = y.maxPan
        }
    }

    private class Placement(val start: Int, val pan: Float, val maxPan: Float)

    /** One direction: a smaller picture is anchored, a larger one is centred and then panned. */
    private fun place(size: Int, view: Int, pan: Float, movable: Boolean, atStart: Boolean, atEnd: Boolean): Placement {
        if (size <= view) {
            val free = view - size
            val start = when {
                // Stretch and an exact fit have no free space, so the anchor changes nothing.
                mode == PictureMode.FILL -> free / 2
                atStart -> 0
                atEnd -> free
                else -> free / 2
            }
            return Placement(start, 0f, 0f)
        }
        val over = size - view
        val limit = if (movable) over / 2f else 0f
        val used = pan.coerceIn(-limit, limit)
        // Never past an edge: the view stays covered along this direction.
        val start = (-over / 2f + used).roundToInt().coerceIn(-over, 0)
        return Placement(start, used, limit)
    }

    fun contains(x: Float, y: Float): Boolean = rect.contains(x, y)

    /** The picture position of a view point, or null when it is outside the picture. */
    fun normalized(x: Float, y: Float): PicturePoint? = rect.normalized(x, y)

    /** The picture position nearest to a view point. */
    fun clamped(x: Float, y: Float): PicturePoint = rect.clamped(x, y)

    /** The same picture and view with another zoom and pan. */
    fun with(zoom: Float, panX: Float, panY: Float): PictureGeometry =
        PictureGeometry(pictureWidth, pictureHeight, viewWidth, viewHeight, mode, anchor, zoom, panX, panY)

    /** Moved by a drag of [dx], [dy] view pixels, as far as the limits allow. */
    fun pannedBy(dx: Float, dy: Float): PictureGeometry = with(zoom, panX + dx, panY + dy)

    /**
     * Zoomed to [newZoom] so that the part of the picture under the view point [focusX],
     * [focusY] stays there, as far as the pan limits allow.
     */
    fun zoomedAbout(newZoom: Float, focusX: Float, focusY: Float): PictureGeometry {
        if (!valid || mode != PictureMode.ZOOM) return with(newZoom, panX, panY)
        val target = with(newZoom, 0f, 0f).rect
        val u = ((focusX - rect.left) / rect.width).coerceIn(0f, 1f)
        val v = ((focusY - rect.top) / rect.height).coerceIn(0f, 1f)
        val wantLeft = focusX - u * target.width
        val wantTop = focusY - v * target.height
        return with(newZoom, wantLeft - (viewWidth - target.width) / 2f, wantTop - (viewHeight - target.height) / 2f)
    }

    companion object {
        const val MIN_ZOOM = 1f

        /** The furthest a pinch goes; the preset steps stop at 200 %. */
        const val MAX_ZOOM = 4f

        /** The preset zoom steps, in percent. */
        val ZOOM_STEPS = intArrayOf(100, 125, 150, 200)

        /** The preset after [percent], going back to the first after the last. */
        fun nextStep(percent: Int): Int = ZOOM_STEPS.firstOrNull { it > percent } ?: ZOOM_STEPS[0]

        /** A stored zoom setting ("125") as a factor; anything unreadable is 1. */
        fun zoomOf(value: String?): Float =
            ((value?.trim()?.toIntOrNull() ?: 100) / 100f).coerceIn(MIN_ZOOM, MAX_ZOOM)
    }
}
