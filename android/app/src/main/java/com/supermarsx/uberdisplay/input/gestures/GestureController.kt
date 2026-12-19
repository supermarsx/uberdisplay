package com.supermarsx.uberdisplay.input.gestures

import android.content.Context
import android.content.SharedPreferences
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Choreographer
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.InputSenderStub
import com.supermarsx.uberdisplay.input.Macro
import com.supermarsx.uberdisplay.input.MacroRepository
import com.supermarsx.uberdisplay.input.PenButtonController
import com.supermarsx.uberdisplay.input.PenMath
import com.supermarsx.uberdisplay.input.RemoteKeys
import com.supermarsx.uberdisplay.input.touchpad.MouseCoalescer
import com.supermarsx.uberdisplay.input.touchpad.TouchpadLink
import com.supermarsx.uberdisplay.picture.PictureInput
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.transport.TransportStatus

/** Reads the gesture settings from the stored preferences. */
class PrefsGestureReader(private val prefs: SharedPreferences) : GestureSettings.Reader {
    // A value stored with another type (an old export, a hand-edited profile) reads as unset.
    override fun string(key: String): String? = try {
        prefs.getString(key, null)
    } catch (_: ClassCastException) {
        null
    }

    override fun int(key: String, default: Int): Int = try {
        prefs.getInt(key, default)
    } catch (_: ClassCastException) {
        default
    }

    override fun bool(key: String, default: Boolean): Boolean = try {
        prefs.getBoolean(key, default)
    } catch (_: ClassCastException) {
        default
    }
}

/**
 * Touch gestures on the Second screen: feeds the fingers to [GestureRecognizer], lets
 * [GestureDispatcher] turn what it names into actions, and sends the result. The decisions
 * are made by those two and by [GestureSettings]; this class only connects them to the touch
 * events, the timers, the link to the PC and the session screen.
 *
 * In Direct touch the contacts of a sequence are held back here until the recogniser either
 * names a gesture the device acts on or releases them, at which point they are sent as touch
 * and the caller forwards the rest of the sequence itself ([forwarding]).
 */
class GestureController(
    private val context: Context,
    private val prefs: SharedPreferences,
    private val sender: InputSenderStub,
    /** The session screen, for the actions that happen on this device. */
    private val host: () -> PenButtonController.Host?
) : GestureRecognizer.Output, GestureDispatcher.Effects, Choreographer.FrameCallback {
    /** Draws the ring that fills towards a long press; the touch feedback overlay. */
    interface HoldUi {
        /** Positions in the pixels of the touch surface, times on the uptime clock. */
        fun showHold(x: Float, y: Float, startAt: Long, fireAt: Long)

        fun clearHold()

        /** A drag holds a mouse button ([held]) or has it locked with no finger down ([locked]). */
        fun showDrag(held: Boolean, locked: Boolean) = Unit
    }

    var holdUi: HoldUi? = null

    private class Held(var x: Int, var y: Int, var size: Int)

    private val density = context.resources.displayMetrics.density
    private val handler = Handler(Looper.getMainLooper())
    private val recognizer = GestureRecognizer(this)
    private val dispatcher = GestureDispatcher(this)
    private val coalescer = MouseCoalescer()
    private val points = ArrayList<GestureRecognizer.Point>(10)

    /** Contacts on the picture that have not been sent yet, or are being forwarded. */
    private val held = LinkedHashMap<Int, Held>()
    private val fed = HashSet<Int>()

    private var settings = load()
    private var view: View? = null
    private var frameScheduled = false
    private var ctrlHeld = false
    private var lifting = false
    private var deferUp = false
    private var touchOn = true
    private var lastNoticeAt = 0L

    /** True once this sequence's contacts go to the PC as touch; the caller forwards them. */
    var forwarding = false
        private set

    private val timer = Runnable {
        val now = SystemClock.uptimeMillis()
        recognizer.tick(now)
        dispatcher.tick(now)
        schedule()
    }

    private fun load(): GestureSettings = GestureSettings.load(
        PrefsGestureReader(prefs),
        // The PC does not say whether it injects touch; see TouchMode.effective.
        hostTouchInjection = null,
        mouse = TouchpadLink.supported()
    )

    /** Reads the gesture settings again, also after a profile from the PC was applied. */
    fun reload() {
        // The two key combinations from before gestures had actions: shown as what they do.
        com.supermarsx.uberdisplay.settings.GesturePrefs.migrate(prefs)
        settings = load()
        if (!recognizer.holding) apply(touchOn = true)
    }

    private fun apply(touchOn: Boolean) {
        this.touchOn = touchOn
        val bindings = settings.bindings.copy(mouse = TouchpadLink.supported())
        if (touchOn) {
            recognizer.config = settings.config
            dispatcher.bindings = bindings
        } else {
            // Touch input is off: only the gesture that turns it back on is looked for.
            val wake = wakeGestures()
            recognizer.config = settings.config.copy(claimed = wake, pointer = true)
            dispatcher.bindings = bindings.copy(actions = bindings.actions.filterKeys { it in wake })
        }
    }

    private fun wakeGestures(): Set<Gesture> =
        GestureSettings.wakeGestures(settings.effective, settings.directOverride, settings.bindings.actions)

    /** True when fingers go through the recogniser; false is plain forwarding as touch. */
    fun takes(): Boolean = settings.recognises

    /** True when a gesture can turn touch input back on while it is off. */
    fun wakes(): Boolean = wakeGestures().isNotEmpty()

    /** True in Pointer mode: nothing is ever sent as touch. */
    val pointerMode: Boolean get() = settings.effective == TouchMode.POINTER

    /** Whether what the fingers do right now reaches the PC, for the touch feedback marks. */
    val sending: Boolean
        get() = touchOn && TransportStatus.tcpActive && (forwarding || !pointerMode || TouchpadLink.supported())

    /** True once: the lift that ended this sequence is to be sent a moment after its press. */
    fun takeDeferredUp(): Boolean {
        val defer = deferUp
        deferUp = false
        return defer
    }

    // region touch

    /** A new sequence begins. [touchOn] is false when only the wake gesture is looked for. */
    fun start(touchOn: Boolean) {
        // Fingers left over from a sequence that never ended; a tap waiting for its second is kept.
        if (recognizer.fingers > 0) recognizer.cancel(SystemClock.uptimeMillis())
        held.clear()
        fed.clear()
        forwarding = false
        deferUp = false
        apply(touchOn)
    }

    /** One finger event of a sequence that [start] began. */
    fun onTouch(view: View, event: MotionEvent, picture: PictureInput, touchSize: Boolean) {
        this.view = view
        val now = event.eventTime
        recognizer.width = view.width / density
        recognizer.height = view.height / density
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                val i = event.actionIndex
                val id = event.getPointerId(i)
                if (isPen(event, i)) return
                val x = event.getX(i)
                val y = event.getY(i)
                val onPicture = picture.accepts(id)
                // A finger beside the picture only counts when it may be coming in from an edge.
                if (onPicture || recognizer.edgeCandidate(x / density, y / density)) {
                    fed.add(id)
                    if (onPicture) note(id, event, i, view, picture, touchSize)
                    recognizer.down(now, id, x / density, y / density, event.getTouchMajor(i) / density)
                    dropPalm(id, picture)
                }
            }
            MotionEvent.ACTION_MOVE -> {
                points.clear()
                for (i in 0 until event.pointerCount) {
                    val id = event.getPointerId(i)
                    if (id !in fed) continue
                    if (held.containsKey(id)) note(id, event, i, view, picture, touchSize)
                    points.add(
                        GestureRecognizer.Point(
                            id, event.getX(i) / density, event.getY(i) / density, event.getTouchMajor(i) / density
                        )
                    )
                }
                if (points.isNotEmpty()) {
                    recognizer.move(now, points)
                    for (point in points) dropPalm(point.id, picture)
                    pushAtEdge(now)
                }
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> {
                val id = event.getPointerId(event.actionIndex)
                if (fed.remove(id)) {
                    lifting = true
                    recognizer.up(now, id)
                    lifting = false
                    held.remove(id)
                    if (recognizer.fingers == 0) dispatcher.edge(0f, 0f)
                }
            }
            MotionEvent.ACTION_CANCEL -> cancel()
        }
        schedule()
    }

    /** A finger that holds a button at the edge of the screen keeps the pointer moving. */
    private fun pushAtEdge(now: Long) {
        if (dispatcher.holding && recognizer.moving) {
            dispatcher.edgeAt(now, recognizer.x, recognizer.y, recognizer.width, recognizer.height)
        } else {
            dispatcher.edge(0f, 0f)
        }
    }

    private fun isPen(event: MotionEvent, index: Int): Boolean {
        val tool = event.getToolType(index)
        return tool == MotionEvent.TOOL_TYPE_STYLUS || tool == MotionEvent.TOOL_TYPE_ERASER
    }

    private fun note(id: Int, event: MotionEvent, i: Int, view: View, picture: PictureInput, touchSize: Boolean) {
        val x = picture.wireX(event.getX(i), view.width, 0f)
        val y = picture.wireY(event.getY(i), view.height, 0f)
        val size = if (touchSize) (event.getSize(i).coerceIn(0f, 1f) * PenMath.WIRE_MAX).toInt() else 0
        val entry = held[id]
        if (entry == null) {
            held[id] = Held(x, y, size)
        } else {
            entry.x = x
            entry.y = y
            entry.size = size
        }
    }

    /** A contact the recogniser ruled out as a palm is not sent, and lifted if it was. */
    private fun dropPalm(id: Int, picture: PictureInput) {
        if (!recognizer.ignores(id)) return
        val entry = held.remove(id) ?: return
        if (forwarding && TransportStatus.tcpActive) {
            sender.sendTouchPoints(listOf(Packet.TouchPoint(id, false, entry.x, entry.y, 0)))
        }
        picture.reject(id)
    }

    /** The touches were taken away, or the pen arrived: nothing in progress counts. */
    fun cancel() {
        recognizer.cancel(SystemClock.uptimeMillis())
        dispatcher.reset()
        releaseCtrl()
        held.clear()
        fed.clear()
        deferUp = false
        schedule()
    }

    /** Lets go of everything held on the PC; call when the session screen stops. */
    fun reset() {
        handler.removeCallbacks(timer)
        Choreographer.getInstance().removeFrameCallback(this)
        frameScheduled = false
        recognizer.reset()
        if (TransportStatus.tcpActive) dispatcher.reset() else dispatcher.forget()
        releaseCtrl()
        coalescer.reset()
        held.clear()
        fed.clear()
        forwarding = false
        deferUp = false
        holdUi?.clearHold()
        holdUi?.showDrag(held = false, locked = false)
    }

    // endregion

    // region what the recogniser names

    override fun gesture(now: Long, gesture: Gesture) = dispatcher.gesture(now, gesture)

    override fun begin(now: Long, gesture: Gesture) = dispatcher.begin(now, gesture)

    override fun change(now: Long, gesture: Gesture, dx: Float, dy: Float, amount: Float, dtMs: Float) =
        dispatcher.change(now, gesture, dx, dy, amount, dtMs)

    override fun end(now: Long, gesture: Gesture) = dispatcher.end(now, gesture)

    override fun pointer(now: Long, dx: Float, dy: Float, dtMs: Float) {
        // With touch input off only the gesture that turns it on is wanted, not the pointer.
        if (touchOn) dispatcher.pointer(now, dx, dy, dtMs)
    }

    override fun hold(x: Float, y: Float, startAt: Long, fireAt: Long) {
        holdUi?.showHold(x * density, y * density, startAt, fireAt)
    }

    override fun holdArmed(now: Long) = tick()

    override fun holdEnd() {
        holdUi?.clearHold()
    }

    override fun follow(now: Long, active: Boolean) = dispatcher.follow(now, active)

    override fun release() {
        forwarding = true
        if (held.isNotEmpty() && TransportStatus.tcpActive) {
            // The contacts as they are now: within the tap movement of where they landed.
            sender.sendTouchPoints(held.map { (id, entry) -> Packet.TouchPoint(id, true, entry.x, entry.y, entry.size) })
        }
        // A tap: press and lift would otherwise leave in the same instant.
        if (lifting && recognizer.fingers == 0) deferUp = true
    }

    // endregion

    // region what the actions do

    override fun buttons(mask: Int) {
        val packet = coalescer.setButtons(mask)
        if (packet != null && TouchpadLink.ready()) TouchpadLink.send(packet)
    }

    override fun move(dx: Float, dy: Float) {
        coalescer.addMotion(dx, dy)
        scheduleFrame()
    }

    override fun scroll(v: Float, h: Float, precise: Boolean) {
        coalescer.addScroll(v, h, precise)
        scheduleFrame()
    }

    override fun zoom(active: Boolean) {
        // What was collected before belongs on the other side of the Ctrl key.
        if (TouchpadLink.ready()) coalescer.flush()?.let(TouchpadLink::send) else coalescer.clear()
        if (active) {
            ctrlHeld = TouchpadLink.ready() && RemoteKeys.send(KeyEvent.KEYCODE_CTRL_LEFT, true)
        } else {
            releaseCtrl()
        }
    }

    private fun releaseCtrl() {
        if (!ctrlHeld) return
        ctrlHeld = false
        RemoteKeys.send(KeyEvent.KEYCODE_CTRL_LEFT, false)
    }

    override fun keys(text: String) {
        Macro.run(text)
    }

    override fun macro(label: String) {
        val button = MacroRepository(context).load().firstOrNull { it.label == label }
        if (button == null) {
            host()?.penNotice(context.getString(R.string.gesture_notice_macro_gone, label))
        } else {
            Macro.run(button.keys)
        }
    }

    override fun local(action: GestureAction) {
        val host = host()
        when (action) {
            GestureAction.Keyboard -> host?.toggleKeyboardOverlay()
            GestureAction.Menu -> host?.toggleSessionMenu()
            GestureAction.ToggleTouch -> toggle("input_touch", R.string.gesture_notice_touch_on, R.string.gesture_notice_touch_off)
            GestureAction.TogglePen -> toggle("input_pen", R.string.gesture_notice_pen_on, R.string.gesture_notice_pen_off)
            else -> Unit
        }
    }

    private fun toggle(key: String, onText: Int, offText: Int) {
        val on = !prefs.getBoolean(key, true)
        prefs.edit().putBoolean(key, on).apply()
        host()?.penSettingsChanged()
        host()?.penNotice(context.getString(if (on) onText else offText))
    }

    override fun fired(gesture: Gesture, action: GestureAction) = tick()

    override fun drag(state: GestureDispatcher.Drag) {
        holdUi?.showDrag(
            held = state != GestureDispatcher.Drag.NONE, locked = state == GestureDispatcher.Drag.LOCKED
        )
    }

    override fun unavailable(gesture: Gesture, action: GestureAction) {
        // Said once in a while, not at every touch.
        val now = SystemClock.uptimeMillis()
        if (now - lastNoticeAt < NOTICE_EVERY_MS && lastNoticeAt != 0L) return
        lastNoticeAt = now
        host()?.penNotice(context.getString(R.string.gesture_notice_no_mouse))
    }

    private fun tick() {
        if (!settings.haptics) return
        view?.performHapticFeedback(
            HapticFeedbackConstants.CLOCK_TICK, HapticFeedbackConstants.FLAG_IGNORE_VIEW_SETTING
        )
    }

    // endregion

    // region timers and frames

    private fun schedule() {
        handler.removeCallbacks(timer)
        val a = recognizer.deadline
        val b = dispatcher.deadline
        val at = if (a != null && b != null) minOf(a, b) else a ?: b
        // Event times and this handler share the uptime clock.
        if (at != null) handler.postAtTime(timer, at)
        if (dispatcher.busy || coalescer.pending) scheduleFrame()
    }

    private fun scheduleFrame() {
        if (frameScheduled) return
        frameScheduled = true
        Choreographer.getInstance().postFrameCallback(this)
    }

    override fun doFrame(frameTimeNanos: Long) {
        frameScheduled = false
        dispatcher.tick(SystemClock.uptimeMillis())
        if (!TouchpadLink.ready()) {
            // Nothing is kept for a PC that is not there or cannot take it.
            coalescer.clear()
        } else if (!TouchpadLink.backedUp()) {
            coalescer.frame(frameTimeNanos)?.let(TouchpadLink::send)
        }
        if (dispatcher.busy || coalescer.pending) scheduleFrame()
    }

    // endregion

    private companion object {
        const val NOTICE_EVERY_MS = 10_000L
    }
}
