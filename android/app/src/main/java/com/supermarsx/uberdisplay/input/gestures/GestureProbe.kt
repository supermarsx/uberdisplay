package com.supermarsx.uberdisplay.input.gestures

import android.content.Context
import android.content.SharedPreferences
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.MacroRepository

/** The names of gestures and actions as the settings show them. */
object GestureLabels {
    fun title(gesture: Gesture): Int = when (gesture) {
        Gesture.TAP -> R.string.gesture_tap
        Gesture.DOUBLE_TAP -> R.string.gesture_double_tap
        Gesture.LONG_PRESS -> R.string.gesture_long_press
        Gesture.LONG_PRESS_DRAG -> R.string.gesture_long_press_drag
        Gesture.TWO_TAP -> R.string.gesture_two_tap
        Gesture.TWO_DRAG -> R.string.gesture_two_drag
        Gesture.PINCH -> R.string.gesture_pinch
        Gesture.ROTATE -> R.string.gesture_rotate
        Gesture.THREE_TAP -> R.string.gesture_three_tap
        Gesture.TRIPLE_TAP -> R.string.gesture_triple_tap
        Gesture.TAP_DRAG -> R.string.gesture_tap_drag
        Gesture.TWO_TAP_DRAG -> R.string.gesture_two_tap_drag
        Gesture.THREE_DOUBLE_TAP -> R.string.gesture_three_double_tap
        Gesture.THREE_DRAG -> R.string.gesture_three_drag
        Gesture.FOUR_TAP -> R.string.gesture_four_tap
        Gesture.THREE_HOLD -> R.string.gesture_three_hold
        Gesture.SWIPE3_UP -> R.string.gesture_swipe3_up
        Gesture.SWIPE3_DOWN -> R.string.gesture_swipe3_down
        Gesture.SWIPE3_LEFT -> R.string.gesture_swipe3_left
        Gesture.SWIPE3_RIGHT -> R.string.gesture_swipe3_right
        Gesture.SWIPE4_UP -> R.string.gesture_swipe4_up
        Gesture.SWIPE4_DOWN -> R.string.gesture_swipe4_down
        Gesture.SWIPE4_LEFT -> R.string.gesture_swipe4_left
        Gesture.SWIPE4_RIGHT -> R.string.gesture_swipe4_right
        Gesture.EDGE_LEFT -> R.string.gesture_edge_left
        Gesture.EDGE_RIGHT -> R.string.gesture_edge_right
        Gesture.EDGE_TOP -> R.string.gesture_edge_top
        Gesture.EDGE_BOTTOM -> R.string.gesture_edge_bottom
    }

    /** The entry and value arrays of the actions a gesture of this kind can have. */
    fun entries(kind: GestureKind): Int = when (kind) {
        GestureKind.DISCRETE -> R.array.gesture_action_entries
        GestureKind.MOTION -> R.array.gesture_motion_entries
        GestureKind.SCALAR -> R.array.gesture_scalar_entries
    }

    fun values(kind: GestureKind): Int = when (kind) {
        GestureKind.DISCRETE -> R.array.gesture_action_values
        GestureKind.MOTION -> R.array.gesture_motion_values
        GestureKind.SCALAR -> R.array.gesture_scalar_values
    }

    /** What the stored [value] of [gesture] is called: the list entry, the combination, the macro. */
    fun action(context: Context, gesture: Gesture, value: String): String {
        when (val action = GestureAction.parse(value)) {
            is GestureAction.Keys -> return context.getString(R.string.gesture_action_keys, action.text)
            is GestureAction.MacroButton -> {
                val exists = MacroRepository(context).load().any { it.label == action.label }
                return context.getString(
                    if (exists) R.string.gesture_action_macro else R.string.gesture_action_macro_missing,
                    action.label
                )
            }
            else -> {
                val values = context.resources.getStringArray(values(gesture.kind))
                val entries = context.resources.getStringArray(entries(gesture.kind))
                val index = values.indexOf(action.value)
                // A value this kind of gesture cannot have does nothing: "None".
                return entries.getOrNull(index) ?: entries[values.indexOf(GestureAction.None.value)]
            }
        }
    }
}

/**
 * The "Test gestures" page of the screen test: runs the recogniser on the touches of a view
 * with the thresholds from the settings and keeps the names of what it recognised. Every
 * gesture is looked for, whatever its action, and nothing is sent anywhere.
 */
class GestureProbe(private val context: Context) : GestureRecognizer.Output {
    private val density = context.resources.displayMetrics.density
    private val handler = Handler(Looper.getMainLooper())
    private val recognizer = GestureRecognizer(this)
    private val points = ArrayList<GestureRecognizer.Point>(10)
    private val recent = ArrayList<String>()
    private var settings: GestureSettings? = null
    private var prefs: SharedPreferences? = null
    private var active: Gesture? = null
    private var armed = false
    private var palms = 0

    /** Called when the lines changed without a touch event, from a timer. */
    var onChanged: (() -> Unit)? = null

    private val timer = Runnable {
        recognizer.tick(SystemClock.uptimeMillis())
        schedule()
        onChanged?.invoke()
    }

    /** Reads the thresholds and assignments again. */
    fun reload(prefs: SharedPreferences) {
        this.prefs = prefs
        val loaded = GestureSettings.load(PrefsGestureReader(prefs), hostTouchInjection = null, mouse = true)
        settings = loaded
        // Three fingers either drag or swipe (GestureSettings.claims): the drag while it has
        // an action, otherwise the swipes. Every other gesture is looked for.
        val three = if (loaded.bindings.actionFor(Gesture.THREE_DRAG) == GestureAction.None) {
            setOf(Gesture.THREE_DRAG)
        } else {
            Gesture.SWIPES3.toSet()
        }
        recognizer.config = loaded.config.copy(claimed = Gesture.values().toSet() - three, pointer = true)
    }

    fun clear() {
        handler.removeCallbacks(timer)
        recognizer.reset()
        recent.clear()
        active = null
        armed = false
        palms = 0
    }

    /** One touch event of the view under test. */
    fun feed(event: MotionEvent, width: Int, height: Int) {
        val now = event.eventTime
        recognizer.width = width / density
        recognizer.height = height / density
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                val i = event.actionIndex
                val id = event.getPointerId(i)
                recognizer.down(now, id, event.getX(i) / density, event.getY(i) / density, event.getTouchMajor(i) / density)
                if (recognizer.ignores(id)) palms++
            }
            MotionEvent.ACTION_MOVE -> {
                points.clear()
                for (i in 0 until event.pointerCount) {
                    points.add(
                        GestureRecognizer.Point(
                            event.getPointerId(i), event.getX(i) / density, event.getY(i) / density,
                            event.getTouchMajor(i) / density
                        )
                    )
                }
                recognizer.move(now, points)
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> {
                recognizer.up(now, event.getPointerId(event.actionIndex))
                if (event.actionMasked == MotionEvent.ACTION_UP) {
                    armed = false
                    palms = 0
                }
            }
            MotionEvent.ACTION_CANCEL -> {
                recognizer.cancel(now)
                active = null
                armed = false
                palms = 0
            }
        }
        schedule()
    }

    /** What to show: the gesture in progress first, then the most recent ones, newest first. */
    fun lines(): List<String> {
        val out = ArrayList<String>()
        active?.let { out.add(context.getString(R.string.gesture_test_progress, name(it), describe(it))) }
        if (armed) out.add(context.getString(R.string.gesture_test_holding))
        if (palms > 0) out.add(context.getString(R.string.gesture_test_palm))
        out.addAll(recent)
        if (out.isEmpty()) out.add(context.getString(R.string.gesture_test_none))
        return out
    }

    private fun name(gesture: Gesture): String = context.getString(GestureLabels.title(gesture))

    /** The action the gesture has in the settings, and whether Direct touch leaves it to the PC. */
    private fun describe(gesture: Gesture): String {
        val loaded = settings ?: return ""
        val prefs = prefs ?: return ""
        val value = GestureSettings.actionValue(gesture) { PrefsGestureReader(prefs).string(it) }
        val action = GestureLabels.action(context, gesture, value)
        val asTouch = loaded.effective == TouchMode.DIRECT && gesture !in loaded.config.claimed &&
            (gesture in Gesture.ALWAYS_TOUCH || gesture in Gesture.WINDOWS_NATIVE)
        return if (asTouch) context.getString(R.string.gesture_test_as_touch, action) else action
    }

    private fun add(line: String) {
        // The same line again (a pointer that keeps moving) is not repeated.
        if (recent.firstOrNull() == line) return
        recent.add(0, line)
        while (recent.size > KEEP) recent.removeAt(recent.size - 1)
    }

    private fun schedule() {
        handler.removeCallbacks(timer)
        recognizer.deadline?.let { handler.postAtTime(timer, it) }
    }

    override fun gesture(now: Long, gesture: Gesture) {
        armed = false
        add(context.getString(R.string.gesture_test_line, name(gesture), describe(gesture)))
    }

    override fun begin(now: Long, gesture: Gesture) {
        armed = false
        active = gesture
    }

    override fun change(now: Long, gesture: Gesture, dx: Float, dy: Float, amount: Float, dtMs: Float) = Unit

    override fun end(now: Long, gesture: Gesture) {
        active = null
        add(context.getString(R.string.gesture_test_line, name(gesture), describe(gesture)))
    }

    override fun pointer(now: Long, dx: Float, dy: Float, dtMs: Float) {
        add(
            context.getString(
                R.string.gesture_test_line, context.getString(R.string.gesture_test_pointer),
                context.getString(R.string.gesture_test_pointer_action)
            )
        )
    }

    override fun hold(x: Float, y: Float, startAt: Long, fireAt: Long) = Unit

    override fun holdArmed(now: Long) {
        armed = true
    }

    override fun holdEnd() = Unit

    override fun release() = Unit

    private companion object {
        const val KEEP = 5
    }
}
