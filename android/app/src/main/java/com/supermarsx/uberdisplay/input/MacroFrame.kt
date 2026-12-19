package com.supermarsx.uberdisplay.input

import com.supermarsx.uberdisplay.input.touchpad.PadFrameKeys
import com.supermarsx.uberdisplay.input.touchpad.PadFrameSpec
import com.supermarsx.uberdisplay.input.touchpad.PadLayout
import kotlin.math.abs

/**
 * Where the macro pad sits on the screen. The layout is stored and computed exactly as the
 * touchpad's is ([PadFrameSpec], [PadFrameKeys], `PadGeometry`): a size in thousandths of
 * the usable area, a 3x3 anchor, an offset and an opacity, one saved layout per screen and
 * per orientation. Only what the macro pad adds is here; no Android types.
 */
object MacroFrame {
    /** The Macro pad screen: `macro_full_port_width`, `macro_full_land_anchor` and so on. */
    const val FULL_SCREEN = "macro_full"

    /** The panel over the Second screen. */
    const val OVERLAY = "macro_overlay"

    /** The Macro pad screen until it is changed: the whole area. */
    val FULL_DEFAULT = PadFrameSpec()

    /** The panel over the Second screen until it is moved: along the right edge. */
    val OVERLAY_DEFAULT = PadFrameSpec(width = 360, height = 620, opacity = 92, anchor = 5)

    fun default(prefix: String): PadFrameSpec = if (prefix == OVERLAY) OVERLAY_DEFAULT else FULL_DEFAULT

    /** Every key a saved layout can use, for both screens and both orientations. */
    fun allKeys(): List<String> = listOf(FULL_SCREEN, OVERLAY).flatMap { prefix ->
        PadFrameKeys.keys(prefix, false) + PadFrameKeys.keys(prefix, true)
    }

    /** True for the keys of a saved layout. They describe this device's screen and stay on it. */
    fun isKey(key: String): Boolean = key.startsWith("${FULL_SCREEN}_") || key.startsWith("${OVERLAY}_")

    /**
     * [rect] with an exact size: [width] and [height] are thousandths of [usable]. The centre
     * stays where it can; the result is no smaller than the minimum and lies inside [usable].
     */
    fun withSize(
        rect: PadLayout.Rect,
        usable: PadLayout.Rect,
        width: Int,
        height: Int,
        minWidth: Float,
        minHeight: Float
    ): PadLayout.Rect {
        val w = (usable.width * width.coerceIn(PadFrameSpec.MIN_SIZE, PadFrameSpec.FULL) / PadFrameSpec.FULL)
            .coerceIn(minOf(minWidth, usable.width), usable.width)
        val h = (usable.height * height.coerceIn(PadFrameSpec.MIN_SIZE, PadFrameSpec.FULL) / PadFrameSpec.FULL)
            .coerceIn(minOf(minHeight, usable.height), usable.height)
        val left = ((rect.left + rect.right) / 2f - w / 2f).coerceIn(usable.left, usable.right - w)
        val top = ((rect.top + rect.bottom) / 2f - h / 2f).coerceIn(usable.top, usable.bottom - h)
        return PadLayout.Rect(left, top, left + w, top + h)
    }

    /**
     * After a resize: an edge that ends within [snap] of the same edge of [usable], or of its
     * centre line, is put exactly on it. The opposite edge does not move.
     */
    fun snapEdges(rect: PadLayout.Rect, usable: PadLayout.Rect, snap: Float): PadLayout.Rect {
        fun near(value: Float, vararg targets: Float): Float =
            targets.firstOrNull { abs(value - it) <= snap } ?: value
        val cx = (usable.left + usable.right) / 2f
        val cy = (usable.top + usable.bottom) / 2f
        val left = near(rect.left, usable.left, cx)
        val right = near(rect.right, usable.right, cx)
        val top = near(rect.top, usable.top, cy)
        val bottom = near(rect.bottom, usable.bottom, cy)
        // Never snapped shut.
        if (right - left < 1f || bottom - top < 1f) return rect
        return PadLayout.Rect(left, top, right, bottom)
    }

    /** The size of [rect] as whole percent of [usable], for the editor's number fields. */
    fun percent(rect: PadLayout.Rect, usable: PadLayout.Rect): Pair<Int, Int> =
        Math.round(rect.width / usable.width * 100f).coerceIn(1, 100) to
            Math.round(rect.height / usable.height * 100f).coerceIn(1, 100)
}
