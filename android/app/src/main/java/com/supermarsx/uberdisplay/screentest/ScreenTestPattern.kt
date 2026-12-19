package com.supermarsx.uberdisplay.screentest

/** The parts of the screen test, in the order its menu lists them. */
enum class ScreenTestGroup { DISPLAY, MOTION, TOUCH, DECODER, RESULTS }

/**
 * Every picture and test of the screen tester, in the order a tap steps through them.
 *
 * [tapSteps] is false where touches are what is being tested: there only the Menu button
 * (or a key) moves on. [solid] is the colour of a plain full-screen colour, as ARGB.
 */
enum class ScreenTestPattern(
    val group: ScreenTestGroup,
    val tapSteps: Boolean = true,
    val solid: Int? = null
) {
    BLACK(ScreenTestGroup.DISPLAY, solid = 0xFF000000.toInt()),
    WHITE(ScreenTestGroup.DISPLAY, solid = 0xFFFFFFFF.toInt()),
    RED(ScreenTestGroup.DISPLAY, solid = 0xFFFF0000.toInt()),
    GREEN(ScreenTestGroup.DISPLAY, solid = 0xFF00FF00.toInt()),
    BLUE(ScreenTestGroup.DISPLAY, solid = 0xFF0000FF.toInt()),
    GREY_25(ScreenTestGroup.DISPLAY, solid = 0xFF404040.toInt()),
    GREY_50(ScreenTestGroup.DISPLAY, solid = 0xFF808080.toInt()),
    GREY_75(ScreenTestGroup.DISPLAY, solid = 0xFFBFBFBF.toInt()),
    GRADIENT(ScreenTestGroup.DISPLAY),
    BANDING(ScreenTestGroup.DISPLAY),
    PIXEL_GRID(ScreenTestGroup.DISPLAY),
    CHECKERBOARD(ScreenTestGroup.DISPLAY),
    SHARPNESS(ScreenTestGroup.DISPLAY),
    GEOMETRY(ScreenTestGroup.DISPLAY),
    DEAD_PIXEL_SWEEP(ScreenTestGroup.DISPLAY),
    UNIFORMITY(ScreenTestGroup.DISPLAY, solid = 0xFF141414.toInt()),
    CONTRAST(ScreenTestGroup.DISPLAY),
    HDR(ScreenTestGroup.DISPLAY),
    MOTION(ScreenTestGroup.MOTION),
    TOUCH_POINTS(ScreenTestGroup.TOUCH, tapSteps = false),
    TOUCH_TRACE(ScreenTestGroup.TOUCH, tapSteps = false),
    TOUCH_EDGES(ScreenTestGroup.TOUCH, tapSteps = false),

    /** Names the touch gestures the Second screen would recognise (Touch gestures settings). */
    TOUCH_GESTURES(ScreenTestGroup.TOUCH, tapSteps = false),
    DECODER(ScreenTestGroup.DECODER),
    RESULTS(ScreenTestGroup.RESULTS);

    companion object {
        /**
         * The patterns this device gets. The HDR patches are only offered where the display
         * reports an HDR format, the decode test only where the device can run it.
         */
        fun available(hdr: Boolean, decoder: Boolean): List<ScreenTestPattern> = values().filter {
            when (it) {
                HDR -> hdr
                DECODER -> decoder
                else -> true
            }
        }

        /** The pattern [delta] steps after [current] in [list], wrapping round at both ends. */
        fun step(list: List<ScreenTestPattern>, current: ScreenTestPattern, delta: Int): ScreenTestPattern {
            if (list.isEmpty()) return current
            val at = list.indexOf(current)
            // A pattern that left the list (HDR on a display that stopped reporting it).
            if (at < 0) return list.first()
            return list[(((at + delta) % list.size) + list.size) % list.size]
        }
    }
}

/**
 * The picture of the local decode test clip: a grey ramp with a white bar that crosses it
 * once over the clip, and a darker strip along the bottom. Values are 8-bit video samples.
 */
object TestClipPicture {
    const val WIDTH = 320
    const val HEIGHT = 240
    const val FRAMES = 30
    const val FPS = 30
    private const val BAR_WIDTH = 24

    /** The left edge of the bar in [frame]. */
    fun barLeft(frame: Int): Int = frame.coerceIn(0, FRAMES - 1) * (WIDTH - BAR_WIDTH) / (FRAMES - 1)

    /** Luma of the pixel at ([x], [y]) in [frame]. */
    fun luma(x: Int, y: Int, frame: Int): Int {
        val left = barLeft(frame)
        if (x >= left && x < left + BAR_WIDTH && y < HEIGHT * 3 / 4) return 235
        if (y >= HEIGHT * 3 / 4) return 48
        return 64 + x * 96 / WIDTH
    }

    /** Both chroma planes are neutral: the clip is grey. */
    const val CHROMA = 128
}
