package com.supermarsx.uberdisplay.input.touchpad

/*
 * Settings and geometry of the Touchpad screen. Nothing in this package's engine, curve,
 * layout and coalescer uses Android types, so all of it is unit-tested on the JVM; lengths
 * are in dp and times in milliseconds, passed in by the view.
 */

/** How pointer speed grows with finger speed (`touchpad_accel`). */
enum class PointerAccel(val value: String, val slope: Float, val max: Float) {
    /** The same distance for the same finger travel, however fast. */
    OFF("off", 0f, 1f),
    LOW("low", 0.6f, 2f),
    MEDIUM("medium", 1.2f, 3f),
    HIGH("high", 2f, 4.5f),

    /** Linear on the device; the PC applies its own pointer acceleration. */
    HOST("host", 0f, 1f);

    companion object {
        fun of(value: String?): PointerAccel = values().firstOrNull { it.value == value } ?: MEDIUM
    }
}

object PointerCurve {
    /** Counts sent for one dp of finger travel at speed 100 % and a gain of 1. */
    const val COUNTS_PER_DP = 1.5f

    /** Gain at rest for the accelerating curves: below 1 so slow movement is precise. */
    const val SLOW_GAIN = 0.6f

    /**
     * The factor applied to finger travel at [speedDpPerSec]. Flat for [PointerAccel.OFF] and
     * [PointerAccel.HOST]; otherwise it rises in a straight line from [SLOW_GAIN] and stops at
     * the curve's maximum.
     */
    fun gain(accel: PointerAccel, speedDpPerSec: Float): Float {
        if (accel.slope == 0f) return 1f
        val speed = if (speedDpPerSec.isNaN()) 0f else speedDpPerSec.coerceAtLeast(0f)
        return (SLOW_GAIN + accel.slope * speed / 1000f).coerceAtMost(accel.max)
    }
}

/** Everything the gesture engine reads from the settings, plus its fixed tuning. */
data class TouchpadConfig(
    /** Pointer speed, 1 = 100 %. */
    val speed: Float = 1f,
    val accel: PointerAccel = PointerAccel.MEDIUM,
    val tapClick: Boolean = true,
    val twoFingerTap: Boolean = true,
    val threeFingerTap: Boolean = true,
    val tapDrag: Boolean = true,
    val dragLock: Boolean = false,
    /** Two-finger scrolling. */
    val scroll: Boolean = true,
    val scrollHorizontal: Boolean = true,
    /** Natural: the content follows the fingers. */
    val naturalScroll: Boolean = true,
    /** Scroll speed, 1 = 100 %. */
    val scrollSpeed: Float = 1f,
    /** Time constant of the glide after the fingers lift; 0 for none. */
    val inertiaMs: Float = 325f,
    val pinchZoom: Boolean = true,
    /** Ignore contacts larger than [palmMajorDp]. */
    val palmSize: Boolean = true,
    /** Ignore fingers while the pen is near and for [palmPenMs] after it left. */
    val palmPen: Boolean = true,

    // Fixed tuning.
    /** Longest touch that still counts as a tap. */
    val tapMs: Long = 230,
    /** A finger that travels further than this is moving, not tapping. */
    val tapSlopDp: Float = 10f,
    /** After a tap, how long a second touch may take to start a drag or a double-click. */
    val dragWindowMs: Long = 180,
    val scrollSlopDp: Float = 6f,
    val pinchSlopDp: Float = 14f,
    /** Travel of three or four fingers that makes a swipe. */
    val swipeDp: Float = 48f,
    val palmMajorDp: Float = 80f,
    val palmPenMs: Long = 400
) {
    companion object {
        /** `touchpad_scroll_inertia` values to time constants. */
        fun inertiaMs(value: String?): Float = when (value) {
            "off" -> 0f
            "short" -> 200f
            "long" -> 500f
            else -> 325f
        }
    }
}

/**
 * Where the pad, the button strip and the scroll strip are on the surface. The strip holds
 * left, middle and right in that order (40 %, 20 %, 40 %); [leftHanded] reverses the order
 * and moves the scroll strip to the left edge.
 */
data class PadLayout(
    val width: Float = 0f,
    val height: Float = 0f,
    val strip: Strip = Strip.HIDDEN,
    val stripSize: Float = 72f,
    /** Width of the scrolling zone along the pad's edge; 0 for none. */
    val scrollEdge: Float = 0f,
    val leftHanded: Boolean = false,
    /** Set when the pad covers only part of the surface: these zones then decide [zoneAt]. */
    val zones: PadZones? = null
) {
    enum class Strip(val value: String) {
        HIDDEN("hidden"), BOTTOM("bottom"), TOP("top"), LEFT("left"), RIGHT("right");

        companion object {
            fun of(value: String?): Strip = values().firstOrNull { it.value == value } ?: HIDDEN
        }
    }

    /** [button] is the `MouseEvent.buttons` bit a strip button holds, 0 elsewhere. */
    enum class Zone(val button: Int) { PAD(0), SCROLL(0), LEFT(1), MIDDLE(4), RIGHT(2) }

    data class Rect(val left: Float, val top: Float, val right: Float, val bottom: Float) {
        val width: Float get() = right - left
        val height: Float get() = bottom - top

        fun contains(x: Float, y: Float): Boolean = x >= left && x < right && y >= top && y < bottom
    }

    private val horizontal: Boolean get() = strip == Strip.BOTTOM || strip == Strip.TOP

    /** The strip never takes more than 40 % of the surface. */
    private val thickness: Float
        get() = when (strip) {
            Strip.HIDDEN -> 0f
            Strip.BOTTOM, Strip.TOP -> minOf(stripSize, height * 0.4f)
            Strip.LEFT, Strip.RIGHT -> minOf(stripSize, width * 0.4f)
        }

    /** The surface without the button strip. */
    val pad: Rect
        get() = when (strip) {
            Strip.HIDDEN -> Rect(0f, 0f, width, height)
            Strip.BOTTOM -> Rect(0f, 0f, width, height - thickness)
            Strip.TOP -> Rect(0f, thickness, width, height)
            Strip.LEFT -> Rect(thickness, 0f, width, height)
            Strip.RIGHT -> Rect(0f, 0f, width - thickness, height)
        }

    /** The scrolling zone: a slice of the pad along its right edge, or its left one. */
    val scroll: Rect?
        get() {
            val area = pad
            val size = minOf(scrollEdge, area.width * 0.3f)
            if (size <= 0f) return null
            return if (leftHanded) {
                Rect(area.left, area.top, area.left + size, area.bottom)
            } else {
                Rect(area.right - size, area.top, area.right, area.bottom)
            }
        }

    /** The three buttons in the order they are laid out, left to right or top to bottom. */
    val buttons: List<Pair<Zone, Rect>>
        get() {
            if (strip == Strip.HIDDEN || thickness <= 0f) return emptyList()
            val order = if (leftHanded) {
                listOf(Zone.RIGHT, Zone.MIDDLE, Zone.LEFT)
            } else {
                listOf(Zone.LEFT, Zone.MIDDLE, Zone.RIGHT)
            }
            val cuts = floatArrayOf(0f, 0.4f, 0.6f, 1f)
            return order.mapIndexed { index, zone ->
                zone to when (strip) {
                    Strip.BOTTOM -> Rect(width * cuts[index], height - thickness, width * cuts[index + 1], height)
                    Strip.TOP -> Rect(width * cuts[index], 0f, width * cuts[index + 1], thickness)
                    Strip.LEFT -> Rect(0f, height * cuts[index], thickness, height * cuts[index + 1])
                    else -> Rect(width - thickness, height * cuts[index], width, height * cuts[index + 1])
                }
            }
        }

    /** What a touch that starts at ([x], [y]) is for. Anything off the strips is the pad. */
    fun zoneAt(x: Float, y: Float): Zone {
        // The view does not pass on a touch that is outside every zone.
        zones?.let { return it.zoneAt(x, y) ?: Zone.PAD }
        if (strip != Strip.HIDDEN) {
            val inStrip = when (strip) {
                Strip.BOTTOM -> y >= height - thickness
                Strip.TOP -> y < thickness
                Strip.LEFT -> x < thickness
                else -> x >= width - thickness
            }
            if (inStrip && thickness > 0f) {
                val along = if (horizontal) x / width else y / height
                val index = when {
                    along < 0.4f -> 0
                    along < 0.6f -> 1
                    else -> 2
                }
                return buttons[index].first
            }
        }
        if (scroll?.contains(x, y) == true) return Zone.SCROLL
        return Zone.PAD
    }
}

/** What a three- or four-finger swipe does (`touchpad_swipe3_up` and the like). */
object TouchpadActions {
    const val NONE = "none"
    const val TASK_VIEW = "task_view"
    const val SHOW_DESKTOP = "show_desktop"
    const val SWITCH_APP = "switch_app"
    const val DESKTOP_NEXT = "desktop_next"
    const val DESKTOP_PREV = "desktop_prev"
    const val CUSTOM_A = "custom_a"
    const val CUSTOM_B = "custom_b"
    const val CUSTOM_C = "custom_c"

    /** The setting holding the action of a swipe. */
    fun prefKey(fingers: Int, direction: TouchpadEngine.Direction): String =
        "touchpad_swipe${fingers}_${direction.name.lowercase()}"

    /** The setting holding the key combination of a custom action, or null for the others. */
    fun customKey(action: String?): String? = when (action) {
        CUSTOM_A, CUSTOM_B, CUSTOM_C -> "touchpad_$action"
        else -> null
    }

    /** Must match the `android:defaultValue` of each swipe setting in prefs_input.xml. */
    fun default(fingers: Int, direction: TouchpadEngine.Direction): String = when (direction) {
        TouchpadEngine.Direction.UP -> TASK_VIEW
        TouchpadEngine.Direction.DOWN -> SHOW_DESKTOP
        TouchpadEngine.Direction.LEFT -> if (fingers >= 4) DESKTOP_NEXT else SWITCH_APP
        TouchpadEngine.Direction.RIGHT -> if (fingers >= 4) DESKTOP_PREV else SWITCH_APP
    }

    /**
     * The key combination (in the macro syntax) that [action] plays on the PC; blank for
     * nothing. [custom] reads the stored combination of a custom action by its setting key.
     */
    fun keys(action: String?, custom: (String) -> String?): String = when (action) {
        TASK_VIEW -> "Win+Tab"
        SHOW_DESKTOP -> "Win+D"
        SWITCH_APP -> "Alt+Tab"
        DESKTOP_NEXT -> "Ctrl+Win+Right"
        DESKTOP_PREV -> "Ctrl+Win+Left"
        else -> customKey(action)?.let { custom(it) }.orEmpty().trim()
    }
}
