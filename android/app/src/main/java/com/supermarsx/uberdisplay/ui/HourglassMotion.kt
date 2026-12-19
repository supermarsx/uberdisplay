package com.supermarsx.uberdisplay.ui

/**
 * The timing and geometry of the hourglass progress indicator, with no Android types so it
 * can be unit-tested and matched by the PC app.
 *
 * One cycle lasts [CYCLE_MS]. For the first [DRAIN_END] of it the sand drains from the top
 * bulb into the bottom one in a thin stream; for the rest the glass turns over with an eased
 * half-rotation while the sand slides to the neck, so the end of a cycle looks exactly like
 * the start of the next.
 *
 * Shared proportions: a 24x24 viewport, frame bars at y=3 and y=21, two bulbs meeting at a
 * 2-unit-wide neck at the centre. Sand positions are given in bulb-local units: 0 is the
 * neck and 1 is the bar end of the bulb.
 */
object HourglassMotion {
    const val CYCLE_MS = 2400L

    const val VIEWPORT = 24f
    const val CENTER = 12f
    const val BAR_TOP_Y = 3f
    const val BAR_BOTTOM_Y = 21f
    const val BAR_THICKNESS = 1.5f
    const val NECK_WIDTH = 2f

    /** Where the glass meets the inside edge of each bar. */
    const val GLASS_TOP_Y = BAR_TOP_Y + BAR_THICKNESS / 2f
    const val GLASS_BOTTOM_Y = BAR_BOTTOM_Y - BAR_THICKNESS / 2f
    const val BULB_HEIGHT = CENTER - GLASS_TOP_Y

    /** Share of the cycle spent draining; the rest is the turn. */
    const val DRAIN_END = 0.7f

    /** Height of the sand in a full top bulb, measured from the neck. */
    const val TOP_FULL = 7f / BULB_HEIGHT

    /** Height of the settled pile in the bottom bulb, measured from its base. */
    const val BOTTOM_FULL = 4.75f / BULB_HEIGHT

    /**
     * One drawn moment.
     *
     * @property topLevel sand in the top bulb fills from the neck (0) up to this level.
     * @property bottomNear neck-side edge of the sand band in the bottom bulb.
     * @property bottomFar bar-side edge of the sand band in the bottom bulb.
     * @property streamOn whether the falling stream is drawn.
     * @property rotationDegrees rotation of the whole glass about the centre, 0 to 180.
     */
    data class Frame(
        val topLevel: Float,
        val bottomNear: Float,
        val bottomFar: Float,
        val streamOn: Boolean,
        val rotationDegrees: Float
    )

    /** Position in the cycle, 0 inclusive to 1 exclusive, after [elapsedMs]. */
    fun phaseAt(elapsedMs: Long, cycleMs: Long = CYCLE_MS): Float {
        if (cycleMs <= 0L) return 0f
        val within = ((elapsedMs % cycleMs) + cycleMs) % cycleMs
        return within.toFloat() / cycleMs.toFloat()
    }

    /** The frame at [phase]; values outside 0..1 are clamped. */
    fun frameAt(phase: Float): Frame {
        val p = if (phase.isNaN()) 0f else phase.coerceIn(0f, 1f)
        if (p < DRAIN_END) {
            val drained = p / DRAIN_END
            return Frame(
                topLevel = TOP_FULL * (1f - drained),
                bottomNear = 1f - BOTTOM_FULL * drained,
                bottomFar = 1f,
                streamOn = true,
                rotationDegrees = 0f
            )
        }
        val turned = easeInOut((p - DRAIN_END) / (1f - DRAIN_END))
        val near = (1f - BOTTOM_FULL) * (1f - turned)
        return Frame(
            topLevel = 0f,
            bottomNear = near,
            bottomFar = minOf(1f, near + TOP_FULL),
            streamOn = false,
            rotationDegrees = 180f * turned
        )
    }

    /** What is drawn when animations are switched off: a glass half run, standing still. */
    fun staticFrame(): Frame = frameAt(DRAIN_END / 2f)

    /** False when the system "remove animations" setting (animator duration scale 0) is on. */
    fun animationsEnabled(animatorDurationScale: Float): Boolean =
        !animatorDurationScale.isNaN() && animatorDurationScale > 0f

    /** Cubic ease in and out over 0..1. */
    fun easeInOut(t: Float): Float {
        val x = t.coerceIn(0f, 1f)
        return if (x < 0.5f) {
            4f * x * x * x
        } else {
            val k = -2f * x + 2f
            1f - k * k * k / 2f
        }
    }

    /** Viewport y of the sand surface in the top bulb. */
    fun topSurfaceY(frame: Frame): Float = CENTER - frame.topLevel * BULB_HEIGHT

    /** Viewport y of the neck-side edge of the sand in the bottom bulb. */
    fun bottomNearY(frame: Frame): Float = CENTER + frame.bottomNear * BULB_HEIGHT

    /** Viewport y of the bar-side edge of the sand in the bottom bulb. */
    fun bottomFarY(frame: Frame): Float = CENTER + frame.bottomFar * BULB_HEIGHT
}
