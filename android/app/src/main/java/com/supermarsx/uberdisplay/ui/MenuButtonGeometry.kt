package com.supermarsx.uberdisplay.ui

import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.roundToInt
import kotlin.math.sqrt

/**
 * Where the movable Menu button of a session screen sits, where it may be dropped and which
 * way its menu opens. Plain numbers in pixels with the origin at the top-left of the screen
 * area; no Android types, so all of it is unit-tested.
 */
object MenuButtonGeometry {
    /** The eight places the button snaps to: [fx] and [fy] are 0 (left/top) to 1 (right/bottom). */
    enum class Anchor(val fx: Float, val fy: Float) {
        TOP_LEFT(0f, 0f),
        TOP(0.5f, 0f),
        TOP_RIGHT(1f, 0f),
        LEFT(0f, 0.5f),
        RIGHT(1f, 0.5f),
        BOTTOM_LEFT(0f, 1f),
        BOTTOM(0.5f, 1f),
        BOTTOM_RIGHT(1f, 1f)
    }

    enum class Edge { LEFT, TOP, RIGHT, BOTTOM }

    /** The side of the button its menu appears on. */
    enum class Opens { BELOW, ABOVE, RIGHT_OF, LEFT_OF }

    /** Space to keep clear along each edge: cutouts, system bars and system gesture areas. */
    data class Insets(val left: Int = 0, val top: Int = 0, val right: Int = 0, val bottom: Int = 0)

    /** Radius of each rounded display corner, 0 for a square one. */
    data class Corners(
        val topLeft: Int = 0,
        val topRight: Int = 0,
        val bottomRight: Int = 0,
        val bottomLeft: Int = 0
    )

    /** The area the button lives in. [margin] is extra space kept from every edge. */
    data class Screen(
        val width: Int,
        val height: Int,
        val insets: Insets = Insets(),
        val corners: Corners = Corners(),
        val margin: Int = 0
    )

    data class Size(val width: Int, val height: Int)

    data class Point(val x: Int, val y: Int)

    data class Box(val x: Int, val y: Int, val width: Int, val height: Int)

    /**
     * A stored position. [fx] and [fy] are fractions of the room the button has to travel,
     * so the same placement fits any screen size. [anchor] is set when it was snapped.
     */
    data class Placement(val anchor: Anchor?, val fx: Float, val fy: Float) {
        constructor(anchor: Anchor) : this(anchor, anchor.fx, anchor.fy)

        /** The text kept in the settings store. */
        fun encode(): String =
            anchor?.name ?: "free:${(fx * 10000).roundToInt()},${(fy * 10000).roundToInt()}"

        companion object {
            val DEFAULT = Placement(Anchor.TOP)

            /** Reads [encode]'s text; anything unreadable is the default place. */
            fun decode(text: String?): Placement {
                if (text.isNullOrBlank()) return DEFAULT
                Anchor.values().firstOrNull { it.name == text }?.let { return Placement(it) }
                if (text.startsWith("free:")) {
                    val parts = text.substring(5).split(',')
                    val fx = parts.getOrNull(0)?.trim()?.toIntOrNull()
                    val fy = parts.getOrNull(1)?.trim()?.toIntOrNull()
                    if (parts.size == 2 && fx != null && fy != null) {
                        return Placement(null, (fx / 10000f).coerceIn(0f, 1f), (fy / 10000f).coerceIn(0f, 1f))
                    }
                }
                return DEFAULT
            }
        }
    }

    private class Range(val min: Int, val max: Int) {
        val span: Int get() = max - min

        fun at(fraction: Float): Int = min + (span * fraction).roundToInt()

        fun fraction(value: Int): Float = if (span <= 0) 0.5f else (value - min).toFloat() / span

        fun clamp(value: Int): Int = value.coerceIn(min, max)
    }

    /** The left (or top) positions a thing of [size] can take between the insets and margin. */
    private fun range(total: Int, before: Int, after: Int, margin: Int, size: Int): Range {
        val min = before + margin
        val max = total - after - margin - size
        // Too big to fit: centre it in what room there is.
        if (max < min) ((min + max) / 2).let { return Range(it, it) }
        return Range(min, max)
    }

    private fun rangeX(screen: Screen, size: Size) =
        range(screen.width, screen.insets.left, screen.insets.right, screen.margin, size.width)

    private fun rangeY(screen: Screen, size: Size) =
        range(screen.height, screen.insets.top, screen.insets.bottom, screen.margin, size.height)

    /** The top-left of the button for [placement], clear of insets and rounded corners. */
    fun place(screen: Screen, button: Size, placement: Placement): Point {
        val xs = rangeX(screen, button)
        val ys = rangeY(screen, button)
        return avoidCorners(screen, button, xs.at(placement.fx.coerceIn(0f, 1f)), ys.at(placement.fy.coerceIn(0f, 1f)))
    }

    /** The nearest allowed top-left to ([x], [y]); used while the button is dragged. */
    fun clamp(screen: Screen, button: Size, x: Int, y: Int): Point =
        avoidCorners(screen, button, rangeX(screen, button).clamp(x), rangeY(screen, button).clamp(y))

    /** The anchor whose place is closest to a button with its top-left at ([x], [y]). */
    fun nearestAnchor(screen: Screen, button: Size, x: Int, y: Int): Anchor {
        var best = Anchor.TOP
        var bestDistance = Long.MAX_VALUE
        for (anchor in Anchor.values()) {
            val at = place(screen, button, Placement(anchor))
            val dx = (at.x - x).toLong()
            val dy = (at.y - y).toLong()
            val distance = dx * dx + dy * dy
            if (distance < bestDistance) {
                bestDistance = distance
                best = anchor
            }
        }
        return best
    }

    /**
     * The placement to store when the button is released with its top-left at ([x], [y]):
     * the nearest anchor with [snap], otherwise the spot itself.
     */
    fun drop(screen: Screen, button: Size, x: Int, y: Int, snap: Boolean): Placement {
        val at = clamp(screen, button, x, y)
        if (snap) return Placement(nearestAnchor(screen, button, at.x, at.y))
        return Placement(null, rangeX(screen, button).fraction(at.x), rangeY(screen, button).fraction(at.y))
    }

    /**
     * The edges the button counts as attached to: the edges of its anchor, or for a free
     * placement the single edge it is closest to.
     */
    fun edges(screen: Screen, button: Size, placement: Placement): Set<Edge> {
        placement.anchor?.let { anchor ->
            val out = LinkedHashSet<Edge>()
            if (anchor.fx == 0f) out.add(Edge.LEFT)
            if (anchor.fx == 1f) out.add(Edge.RIGHT)
            if (anchor.fy == 0f) out.add(Edge.TOP)
            if (anchor.fy == 1f) out.add(Edge.BOTTOM)
            return out
        }
        val at = place(screen, button, placement)
        val distances = listOf(
            Edge.LEFT to at.x,
            Edge.TOP to at.y,
            Edge.RIGHT to screen.width - (at.x + button.width),
            Edge.BOTTOM to screen.height - (at.y + button.height)
        )
        return setOf(distances.minByOrNull { it.second }!!.first)
    }

    /**
     * True when a stroke from ([startX], [startY]) to ([endX], [endY]) came in from one of
     * [edges]: it began within [zone] of the usable edge, travelled at least [travel] into
     * the screen and more inward than sideways.
     */
    fun isSwipeIn(
        screen: Screen,
        edges: Set<Edge>,
        startX: Float,
        startY: Float,
        endX: Float,
        endY: Float,
        zone: Int,
        travel: Int
    ): Boolean {
        val dx = endX - startX
        val dy = endY - startY
        for (edge in edges) {
            val fromEdge: Float
            val inward: Float
            val sideways: Float
            when (edge) {
                Edge.LEFT -> {
                    fromEdge = startX - screen.insets.left
                    inward = dx
                    sideways = dy
                }
                Edge.RIGHT -> {
                    fromEdge = screen.width - screen.insets.right - startX
                    inward = -dx
                    sideways = dy
                }
                Edge.TOP -> {
                    fromEdge = startY - screen.insets.top
                    inward = dy
                    sideways = dx
                }
                Edge.BOTTOM -> {
                    fromEdge = screen.height - screen.insets.bottom - startY
                    inward = -dy
                    sideways = dx
                }
            }
            if (fromEdge <= zone && inward >= travel && inward > abs(sideways)) return true
        }
        return false
    }

    /**
     * Which side of [button] the menu opens on, so it grows toward the middle of the screen:
     * below a button in the upper part, above one in the lower part, and beside a button
     * that sits at the middle of the left or right edge when [panel] fits there.
     */
    fun opens(screen: Screen, button: Box, panel: Size, gap: Int): Opens {
        val nx = (button.x + button.width / 2f - screen.width / 2f) / (screen.width / 2f).coerceAtLeast(1f)
        val ny = (button.y + button.height / 2f - screen.height / 2f) / (screen.height / 2f).coerceAtLeast(1f)
        if (abs(ny) < 1f / 3f && abs(nx) > abs(ny)) {
            if (nx < 0) {
                val room = screen.width - screen.insets.right - screen.margin - (button.x + button.width + gap)
                if (room >= panel.width) return Opens.RIGHT_OF
            } else {
                val room = button.x - gap - screen.insets.left - screen.margin
                if (room >= panel.width) return Opens.LEFT_OF
            }
        }
        return if (ny <= 0f) Opens.BELOW else Opens.ABOVE
    }

    /**
     * The top-left of the menu [panel] for a button at [button]: on the side [opens] gives,
     * [gap] away, lined up with the button on the side nearer the screen edge and kept inside
     * the insets.
     */
    fun menuPosition(screen: Screen, button: Box, panel: Size, gap: Int): Point {
        val xs = rangeX(screen, panel)
        val ys = rangeY(screen, panel)
        val centreX = button.x + button.width / 2f
        val centreY = button.y + button.height / 2f
        return when (val side = opens(screen, button, panel, gap)) {
            Opens.BELOW, Opens.ABOVE -> {
                val x = when {
                    centreX < screen.width / 3f -> button.x
                    centreX > screen.width * 2f / 3f -> button.x + button.width - panel.width
                    else -> (centreX - panel.width / 2f).roundToInt()
                }
                val y = if (side == Opens.BELOW) button.y + button.height + gap else button.y - gap - panel.height
                Point(xs.clamp(x), ys.clamp(y))
            }
            Opens.RIGHT_OF, Opens.LEFT_OF -> {
                val x = if (side == Opens.RIGHT_OF) button.x + button.width + gap else button.x - gap - panel.width
                Point(xs.clamp(x), ys.clamp((centreY - panel.height / 2f).roundToInt()))
            }
        }
    }

    /**
     * Moves a button at ([x], [y]) diagonally inward until its outer corner is inside the
     * arc of each rounded display corner it would otherwise poke out of.
     */
    private fun avoidCorners(screen: Screen, button: Size, x: Int, y: Int): Point {
        var px = x
        var py = y
        val c = screen.corners
        // Distance of the button's outer corner from the two edges that meet at the corner.
        var shift = cornerShift(c.topLeft, px, py)
        px += shift
        py += shift
        shift = cornerShift(c.topRight, screen.width - (px + button.width), py)
        px -= shift
        py += shift
        shift = cornerShift(c.bottomRight, screen.width - (px + button.width), screen.height - (py + button.height))
        px -= shift
        py -= shift
        shift = cornerShift(c.bottomLeft, px, screen.height - (py + button.height))
        px += shift
        py -= shift
        return Point(px, py)
    }

    /**
     * How far to move along both axes so a point [dx] and [dy] in from a display corner of
     * [radius] lies inside the corner's arc. 0 when it already does.
     */
    internal fun cornerShift(radius: Int, dx: Int, dy: Int): Int {
        if (radius <= 0 || dx >= radius || dy >= radius) return 0
        // Relative to the centre of the arc.
        val a = (radius - dx).toDouble()
        val b = (radius - dy).toDouble()
        val r = radius.toDouble()
        if (a * a + b * b <= r * r) return 0
        val root = 2 * r * r - (a - b) * (a - b)
        // The two distances differ by more than the radius only when one is far outside
        // the screen; move the whole radius then.
        if (root < 0) return radius
        return ceil(((a + b) - sqrt(root)) / 2).toInt().coerceAtLeast(0)
    }
}
