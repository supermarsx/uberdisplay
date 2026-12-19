package com.supermarsx.uberdisplay.input.touchpad

import com.supermarsx.uberdisplay.input.gestures.Gesture
import com.supermarsx.uberdisplay.input.gestures.GestureAction
import com.supermarsx.uberdisplay.input.gestures.GestureDispatcher
import com.supermarsx.uberdisplay.input.gestures.GestureRecognizer
import com.supermarsx.uberdisplay.input.gestures.GestureSettings

/**
 * The fingers on the Touchpad's pad (also in Keyboard and touchpad and the touchpad over the
 * Second screen) go through the same recogniser and dispatcher as the Second screen, with the
 * Touch gestures settings in Pointer mode: one finger moves the pointer and every gesture
 * runs the action chosen for it. The button and scroll strips and the pen stay with
 * [TouchpadEngine]. No Android types: positions are in dp on the view, times in
 * milliseconds, and results go to [Output].
 *
 * Call [tick] at [deadline] and, while [busy], every frame.
 */
class TouchpadGestures(private val out: Output) : GestureRecognizer.Output, GestureDispatcher.Effects {
    interface Output {
        /** Pointer motion in counts. */
        fun move(dx: Float, dy: Float)

        /** Wheel movement, 120 per notch. */
        fun scroll(v: Float, h: Float, precise: Boolean)

        /** The mouse buttons the gestures hold (`MouseEvent.buttons` bits). */
        fun buttons(mask: Int)

        /** A zoom began or ended: Ctrl is held on the PC in between. */
        fun zoom(active: Boolean)

        /** Plays a key combination in the macro syntax. */
        fun keys(text: String)

        /** Plays the macro pad button with this label. */
        fun macro(label: String)

        /** Keyboard overlay, session menu, toggle touch, toggle pen: for the screen to do. */
        fun local(action: GestureAction)

        /** A gesture ran its action or a long press is ready: the moment for a haptic tick. */
        fun click()

        /** A drag holds a button, has it locked with no finger down, or neither any more. */
        fun drag(state: GestureDispatcher.Drag)
    }

    private val recognizer = GestureRecognizer(this)
    private val dispatcher = GestureDispatcher(this)
    private val points = ArrayList<GestureRecognizer.Point>(10)

    /** The pad on the view, in dp: positions are taken relative to it, and its edges are the edges. */
    var pad = PadLayout.Rect(0f, 0f, 0f, 0f)
        set(value) {
            field = value
            recognizer.width = value.width
            recognizer.height = value.height
        }

    /** A tick when a gesture runs. */
    var haptics = true

    /** How many fingers the recogniser has. */
    val fingers: Int get() = recognizer.fingers

    /** The buttons the gestures hold right now. */
    val buttons: Int get() = dispatcher.buttons

    /** True while a drag's button is locked with no finger down. */
    val dragLatched: Boolean get() = dispatcher.dragLatched

    /** True while [tick] has to run every frame (a scroll glides, a drag is pushed at the edge). */
    val busy: Boolean get() = dispatcher.busy

    /** When [tick] has to run next, on the clock of the times passed in; null for never. */
    val deadline: Long?
        get() {
            val a = recognizer.deadline
            val b = dispatcher.deadline
            return if (a != null && b != null) minOf(a, b) else a ?: b
        }

    /**
     * Takes the settings: [settings] from [GestureSettings.loadPointer]; the pad's own palm
     * rejection ([palm], [palmMajorDp]) and pointer [speed], which follows the pad's size.
     */
    fun apply(settings: GestureSettings, palm: Boolean, palmMajorDp: Float, speed: Float) {
        recognizer.config = settings.config.copy(palm = palm, palmMajorDp = palmMajorDp, pointer = true)
        // Motion is collected whether or not the PC takes it; the view decides what is sent.
        dispatcher.bindings = settings.bindings.copy(speed = speed, mouse = true)
    }

    /** Only the pointer speed, when the pad's size changes it. */
    fun speed(speed: Float) {
        dispatcher.bindings = dispatcher.bindings.copy(speed = speed)
    }

    fun down(now: Long, id: Int, x: Float, y: Float, major: Float) {
        dispatcher.touch()
        recognizer.down(now, id, x - pad.left, y - pad.top, major)
    }

    fun move(now: Long, moved: List<TouchpadEngine.Point>) {
        points.clear()
        for (point in moved) points.add(GestureRecognizer.Point(point.id, point.x - pad.left, point.y - pad.top, point.major))
        if (points.isEmpty()) return
        recognizer.move(now, points)
        // A finger that holds a button at the edge of the pad keeps the pointer moving.
        if (dispatcher.holding && recognizer.moving) {
            dispatcher.edgeAt(now, recognizer.x, recognizer.y, pad.width, pad.height)
        } else {
            dispatcher.edge(0f, 0f)
        }
    }

    fun up(now: Long, id: Int) {
        recognizer.up(now, id)
        if (recognizer.fingers == 0) dispatcher.edge(0f, 0f)
    }

    /** True for a contact the recogniser left out as a palm. */
    fun ignores(id: Int): Boolean = recognizer.ignores(id)

    /** The system took the touches away, or the pen arrived: what was in progress is let go. */
    fun cancel(now: Long) {
        recognizer.cancel(now)
        dispatcher.reset()
    }

    fun tick(now: Long) {
        recognizer.tick(now)
        dispatcher.tick(now)
    }

    /** Lets go of everything; call when the screen stops. */
    fun reset() {
        recognizer.reset()
        dispatcher.reset()
    }

    /** The PC went away and let go of everything itself: only forget. */
    fun forget() {
        recognizer.reset()
        dispatcher.forget()
    }

    // region what the recogniser names

    override fun gesture(now: Long, gesture: Gesture) = dispatcher.gesture(now, gesture)

    override fun begin(now: Long, gesture: Gesture) = dispatcher.begin(now, gesture)

    override fun change(now: Long, gesture: Gesture, dx: Float, dy: Float, amount: Float, dtMs: Float) =
        dispatcher.change(now, gesture, dx, dy, amount, dtMs)

    override fun end(now: Long, gesture: Gesture) = dispatcher.end(now, gesture)

    override fun pointer(now: Long, dx: Float, dy: Float, dtMs: Float) = dispatcher.pointer(now, dx, dy, dtMs)

    override fun hold(x: Float, y: Float, startAt: Long, fireAt: Long) = Unit

    override fun holdArmed(now: Long) {
        if (haptics) out.click()
    }

    override fun holdEnd() = Unit

    /** Never called: Pointer mode hands nothing over as touch. */
    override fun release() = Unit

    override fun follow(now: Long, active: Boolean) = dispatcher.follow(now, active)

    // endregion

    // region what the actions do

    override fun buttons(mask: Int) = out.buttons(mask)

    override fun move(dx: Float, dy: Float) = out.move(dx, dy)

    override fun scroll(v: Float, h: Float, precise: Boolean) = out.scroll(v, h, precise)

    override fun zoom(active: Boolean) = out.zoom(active)

    override fun keys(text: String) = out.keys(text)

    override fun macro(label: String) = out.macro(label)

    override fun local(action: GestureAction) = out.local(action)

    override fun fired(gesture: Gesture, action: GestureAction) {
        if (haptics) out.click()
    }

    /** The bindings always allow mouse actions here; the view says when the PC takes none. */
    override fun unavailable(gesture: Gesture, action: GestureAction) = Unit

    override fun drag(state: GestureDispatcher.Drag) = out.drag(state)

    // endregion
}
