package com.supermarsx.uberdisplay.screentest

/**
 * Where the pieces of the screen test's pictures go, in whole pixels. Nothing here touches
 * Android, so it runs in plain JVM tests; [ScreenTestView] only paints what these return.
 */
object PatternGeometry {
    /** A rectangle in pixels; [right] and [bottom] are exclusive. */
    data class Box(val left: Int, val top: Int, val right: Int, val bottom: Int) {
        val width: Int get() = right - left
        val height: Int get() = bottom - top
        val empty: Boolean get() = width <= 0 || height <= 0
    }

    /** How far each side of the screen is covered by bars, a cutout or a gesture area. */
    data class Insets(val left: Int = 0, val top: Int = 0, val right: Int = 0, val bottom: Int = 0) {
        val none: Boolean get() = left <= 0 && top <= 0 && right <= 0 && bottom <= 0
    }

    /** One band of a ramp: pixels [start] until [end], painted at grey [level] (0..255). */
    data class Step(val start: Int, val end: Int, val level: Int)

    /**
     * A ramp from black to white in [steps] equal bands across [length] pixels. The bands
     * cover every pixel exactly once; the first is 0 and the last 255.
     */
    fun rampSteps(steps: Int, length: Int): List<Step> {
        if (length <= 0) return emptyList()
        val count = steps.coerceIn(1, length)
        return List(count) { index ->
            val start = (index.toLong() * length / count).toInt()
            val end = ((index + 1).toLong() * length / count).toInt()
            val level = if (count == 1) 255 else Math.round(index * 255f / (count - 1))
            Step(start, end, level)
        }
    }

    /**
     * Positions of one-pixel grid lines along [length] pixels: every [spacing] pixels from 0,
     * and always the last pixel, so the outermost lines sit on the edge of the panel.
     */
    fun gridLines(length: Int, spacing: Int): IntArray {
        if (length <= 0) return IntArray(0)
        val step = spacing.coerceAtLeast(2)
        val lines = ArrayList<Int>()
        var at = 0
        while (at < length) {
            lines.add(at)
            at += step
        }
        if (lines.last() != length - 1) lines.add(length - 1)
        return lines.toIntArray()
    }

    /** Whether the pixel at ([x], [y]) is lit in a checkerboard of [cell] pixel squares. */
    fun checkerLit(x: Int, y: Int, cell: Int): Boolean {
        val size = cell.coerceAtLeast(1)
        return (floorDiv(x, size) + floorDiv(y, size)) and 1 == 0
    }

    /**
     * Whether pixel [position] is lit in stripes that are [width] pixels on, [width] off,
     * starting lit.
     */
    fun stripeLit(position: Int, width: Int): Boolean =
        floorDiv(position, width.coerceAtLeast(1)) and 1 == 0

    // The library's floorDiv and floorMod only exist on Android from API 24.
    private fun floorDiv(value: Int, by: Int): Int {
        val quotient = value / by
        return if (value % by != 0 && (value < 0) != (by < 0)) quotient - 1 else quotient
    }

    /** The part of a [width] x [height] screen that [insets] leave free. Never inverted. */
    fun safeArea(width: Int, height: Int, insets: Insets): Box {
        val left = insets.left.coerceIn(0, maxOf(width, 0))
        val top = insets.top.coerceIn(0, maxOf(height, 0))
        val right = (width - insets.right.coerceAtLeast(0)).coerceIn(left, maxOf(width, left))
        val bottom = (height - insets.bottom.coerceAtLeast(0)).coerceIn(top, maxOf(height, top))
        return Box(left, top, right, bottom)
    }

    /**
     * [columns] x [rows] equal patches inside [area], row by row, separated and surrounded
     * by [gap] pixels. Empty when they do not fit.
     */
    fun patchGrid(area: Box, columns: Int, rows: Int, gap: Int): List<Box> {
        if (columns <= 0 || rows <= 0 || area.empty) return emptyList()
        val space = gap.coerceAtLeast(0)
        val patchWidth = (area.width - space * (columns + 1)) / columns
        val patchHeight = (area.height - space * (rows + 1)) / rows
        if (patchWidth <= 0 || patchHeight <= 0) return emptyList()
        val patches = ArrayList<Box>(columns * rows)
        for (row in 0 until rows) {
            for (column in 0 until columns) {
                val left = area.left + space + column * (patchWidth + space)
                val top = area.top + space + row * (patchHeight + space)
                patches.add(Box(left, top, left + patchWidth, top + patchHeight))
            }
        }
        return patches
    }

    /** [area] cut into [count] equal horizontal bands, top to bottom, with no gaps. */
    fun bands(area: Box, count: Int): List<Box> {
        if (count <= 0 || area.empty) return emptyList()
        return List(count) { index ->
            val top = area.top + (index.toLong() * area.height / count).toInt()
            val bottom = area.top + ((index + 1).toLong() * area.height / count).toInt()
            Box(area.left, top, area.right, bottom)
        }
    }

    /** Which of [count] colours the dead-pixel sweep shows [elapsedMs] after it started. */
    fun sweepIndex(elapsedMs: Long, dwellMs: Long, count: Int): Int {
        if (count <= 0) return 0
        val dwell = dwellMs.coerceAtLeast(1)
        return ((elapsedMs.coerceAtLeast(0) / dwell) % count).toInt()
    }

    /**
     * The left edge of the moving bar [elapsedNs] after the test started. It crosses
     * [width] pixels in [crossingMs] and comes back in from the left, so its place depends
     * only on time: a frame that is not delivered shows as a jump, not as a slower bar.
     */
    fun barLeft(elapsedNs: Long, width: Int, barWidth: Int, crossingMs: Long): Int {
        val travel = width + barWidth
        if (travel <= 0) return 0
        val crossingNs = crossingMs.coerceAtLeast(1) * 1_000_000L
        val phase = ((elapsedNs % crossingNs) + crossingNs) % crossingNs
        return (phase.toDouble() / crossingNs * travel).toInt() - barWidth
    }

    /** Grey levels just above black, for the black-level patches. */
    val NEAR_BLACK: List<Int> = listOf(1, 2, 3, 4, 6, 8, 12, 16)

    /** Grey levels just below white, for the white-clipping patches. */
    val NEAR_WHITE: List<Int> = NEAR_BLACK.map { 255 - it }

    /** Band counts of the banding ramps, coarse to fine; the last is every 8-bit level. */
    val RAMP_STEPS: List<Int> = listOf(8, 16, 32, 64, 256)

    /** Line widths in pixels of the sharpness blocks. */
    val LINE_WIDTHS: List<Int> = listOf(1, 2, 3)
}
