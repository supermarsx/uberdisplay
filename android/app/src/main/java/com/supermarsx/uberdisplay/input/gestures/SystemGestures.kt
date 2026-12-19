package com.supermarsx.uberdisplay.input.gestures

import android.graphics.Rect
import android.os.Build
import android.view.View

/**
 * Keeps Android's own edge swipes (the back gesture) off a surface that takes touch gestures.
 * Android 10 and later let an app exclude parts of the left and right edges, at most
 * [MAX_DP] of height per edge; the bottom navigation swipe and the gestures of the device
 * maker (three-finger screenshot, palm swipe) cannot be excluded by an app at all, which the
 * settings say in their help text. Full screen (the session's immersive mode) does the rest.
 */
object SystemGestures {
    /** The most of each side edge Android lets an app keep for itself. */
    const val MAX_DP = 200

    /** How far in from each side edge the band reaches; wider than the system's back-gesture zone. */
    const val EDGE_DP = 48

    /**
     * The bands to exclude on a surface of [width] by [height] pixels: one per side edge,
     * centred vertically and no taller than Android honours. Left, top, right, bottom each.
     */
    fun bands(width: Int, height: Int, density: Float): List<IntArray> {
        if (width <= 0 || height <= 0) return emptyList()
        val band = minOf(height, (MAX_DP * density).toInt())
        val reach = minOf(width / 2, (EDGE_DP * density).toInt())
        val top = (height - band) / 2
        return listOf(
            intArrayOf(0, top, reach, top + band),
            intArrayOf(width - reach, top, width, top + band)
        )
    }

    /** Applies [bands] to [view]; nothing before Android 10. */
    fun exclude(view: View) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return
        val rects = bands(view.width, view.height, view.resources.displayMetrics.density)
            .map { Rect(it[0], it[1], it[2], it[3]) }
        view.systemGestureExclusionRects = rects
    }
}
