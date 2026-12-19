package com.supermarsx.uberdisplay.input

import android.content.Context
import android.content.SharedPreferences
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.transport.TransportStatus

/**
 * The pen side button in a session: applies the "held while drawing" assignment and runs
 * the action assigned to each click, double-click, long-press and flick. The decisions are
 * made by [PenButtonTracker] and [PenButtonMap]; this class only connects them to the pen
 * events, the link to the PC and the session screen.
 */
class PenButtonController(
    private val context: Context,
    private val prefs: SharedPreferences,
    private val sender: InputSenderStub
) {
    /** The session screen, for the actions that happen on this device. */
    interface Host {
        fun toggleSessionMenu()
        fun toggleKeyboardOverlay()
        fun rotate()

        /** A setting was changed by a pen action; reload what depends on it. */
        fun penSettingsChanged()

        /** A short message about what a pen action just did. */
        fun penNotice(text: CharSequence)
    }

    var host: Host? = null

    /** The picture as displayed; positions are relative to it once the session screen sets it. */
    var picture: com.supermarsx.uberdisplay.picture.PictureInput? = null

    private val density = context.resources.displayMetrics.density
    private val handler = Handler(Looper.getMainLooper())
    private val tracker = PenButtonTracker()
    private var profile = PenButtonProfile()
    private var settings = PenSettings()
    private var penEnabled = true
    private var hoverEnabled = true

    private var motionPressed = false
    private var keyPressed = false
    private var touching = false
    private var inRange = false
    private var x = 0f
    private var y = 0f
    private var wireX = 0
    private var wireY = 0

    /** The modifier key held on the PC for the "held while drawing" assignment, or 0. */
    private var heldKey = 0
    private var panning = false
    private var panX = 0
    private var panY = 0

    /** True while "switch between pen and eraser" has the pen acting as an eraser. */
    var eraserLatched = false
        private set

    private val tick = Runnable {
        run(tracker.poll(SystemClock.uptimeMillis()))
        schedule()
    }

    init {
        reload()
    }

    fun reload() {
        profile = PenButtonMap.profile { prefs.getString(it, null) }
        tracker.config = PenButtonConfig(
            clickMs = prefs.getInt("pen_click_ms", 450).toLong(),
            doubleClickMs = prefs.getInt("pen_double_click_ms", 450).toLong(),
            flickPx = prefs.getInt("pen_flick_dp", 48) * density,
            doubleAssigned = profile.doubleClick != PenAction.None,
            longAssigned = profile.longPress != PenAction.None
        )
        settings = PenSettings.load(prefs, density)
        penEnabled = prefs.getBoolean("input_pen", true)
        hoverEnabled = prefs.getBoolean("pen_hover", true)
        updateHeldKey()
        schedule()
    }

    private fun linked(): Boolean = TransportStatus.tcpActive

    private fun pressed(): Boolean = motionPressed || keyPressed

    /** Every stylus event of the session passes through here, hover and contact alike. */
    fun track(view: View, event: MotionEvent, index: Int, inContact: Boolean) {
        val action = event.actionMasked
        touching = inContact && action != MotionEvent.ACTION_UP && action != MotionEvent.ACTION_CANCEL &&
            !(action == MotionEvent.ACTION_POINTER_UP && event.actionIndex == index)
        inRange = action != MotionEvent.ACTION_HOVER_EXIT && action != MotionEvent.ACTION_CANCEL
        motionPressed = PenButtonBits.side(event.buttonState)
        x = event.getX(index)
        y = event.getY(index)
        val picture = picture
        if (picture == null) {
            wireX = PenMath.normalize(x + settings.offsetXPx, view.width, settings.marginX)
            wireY = PenMath.normalize(y + settings.offsetYPx, view.height, settings.marginY)
            panX = PenMath.normalize(x, view.width, 0f)
            panY = PenMath.normalize(y, view.height, 0f)
        } else {
            wireX = picture.wireX(x + settings.offsetXPx, view.width, settings.marginX)
            wireY = picture.wireY(y + settings.offsetYPx, view.height, settings.marginY)
            panX = picture.wireX(x, view.width, 0f)
            panY = picture.wireY(y, view.height, 0f)
        }
        update(event.eventTime)
    }

    /**
     * A stylus button that the system reports as a key (Android 14 and later, some Bluetooth
     * pens) counts as the side button. Returns true when the event was used.
     */
    fun onKey(event: KeyEvent): Boolean {
        if (event.keyCode != KEYCODE_STYLUS_BUTTON_PRIMARY) return false
        when (event.action) {
            KeyEvent.ACTION_DOWN -> if (event.repeatCount == 0) keyPressed = true else return true
            KeyEvent.ACTION_UP -> keyPressed = false
            else -> return true
        }
        update(event.eventTime)
        return true
    }

    private fun update(now: Long) {
        updateHeldKey()
        run(tracker.sample(now, pressed(), touching, x, y))
        schedule()
    }

    /** The Pen packet flag bits the side button adds to a sample with this button state. */
    fun heldFlags(buttonState: Int): Int {
        var flags = if (eraserLatched) PointerRouter.FLAG_ERASER else 0
        if (PenButtonBits.side(buttonState) || keyPressed) {
            when (profile.hold) {
                PenHold.BARREL -> flags = flags or PointerRouter.FLAG_BARREL
                PenHold.ERASER -> flags = flags or PointerRouter.FLAG_ERASER
                else -> Unit
            }
        }
        return flags
    }

    /**
     * "Pan or scroll": a stroke that starts with the button held is sent as one finger
     * instead of the pen. Call after [track] for every contact event; returns true when the
     * event was used and must not be sent as a pen sample.
     */
    fun pan(event: MotionEvent, index: Int): Boolean {
        val action = event.actionMasked
        if (!panning) {
            val penDown = action == MotionEvent.ACTION_DOWN ||
                (action == MotionEvent.ACTION_POINTER_DOWN && event.actionIndex == index)
            if (profile.hold != PenHold.PAN || !penDown || !pressed()) return false
            panning = true
            // The pen leaves so the PC does not see a pen and a finger at the same spot.
            sender.sendPenRaw(0, wireX, wireY, 0, 0, 0)
        }
        val lifted = action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL ||
            (action == MotionEvent.ACTION_POINTER_UP && event.actionIndex == index)
        sendPanPoint(!lifted)
        if (lifted) panning = false
        return true
    }

    private fun sendPanPoint(down: Boolean) {
        sender.sendTouchPoints(listOf(Packet.TouchPoint(PAN_POINTER_ID, down, panX, panY, 0)))
    }

    /** Lets go of everything held on the PC; call when the session screen stops. */
    fun reset() {
        handler.removeCallbacksAndMessages(null)
        tracker.reset()
        motionPressed = false
        keyPressed = false
        touching = false
        inRange = false
        eraserLatched = false
        if (heldKey != 0) {
            RemoteKeys.send(heldKey, false)
            heldKey = 0
        }
        if (panning) {
            panning = false
            if (linked()) sendPanPoint(false)
        }
    }

    private fun schedule() {
        handler.removeCallbacks(tick)
        // Event times and this handler share the uptime clock.
        tracker.deadline?.let { handler.postAtTime(tick, it) }
    }

    /** Holds the assigned modifier key on the PC while the button is down and the pen draws. */
    private fun updateHeldKey() {
        val want = if (pressed() && touching && profile.hold.isKey) profile.hold.keyCode else 0
        if (want == heldKey) return
        if (heldKey != 0) {
            val code = heldKey
            // After this event's pen sample, so the stroke ends before the key is released.
            handler.post { RemoteKeys.send(code, false) }
        }
        heldKey = if (want != 0 && RemoteKeys.send(want, true)) want else 0
    }

    private fun run(gestures: List<PenGesture>) {
        for (gesture in gestures) run(profile.actionFor(gesture))
    }

    private fun run(action: PenAction) {
        when (action) {
            PenAction.None -> Unit
            PenAction.RightClick -> rightClick()
            PenAction.EraserToggle -> {
                eraserLatched = !eraserLatched
                // Windows only takes the eraser end from a pen that newly comes into range.
                if (penEnabled && linked() && !touching) sender.sendPenRaw(0, wireX, wireY, 0, 0, 0)
                notice(if (eraserLatched) R.string.pen_button_eraser_on else R.string.pen_button_eraser_off)
            }
            PenAction.SessionMenu -> host?.toggleSessionMenu()
            PenAction.KeyboardOverlay -> host?.toggleKeyboardOverlay()
            PenAction.Rotate -> host?.rotate()
            PenAction.ToggleTouch -> {
                val on = !prefs.getBoolean("input_touch", true)
                prefs.edit().putBoolean("input_touch", on).apply()
                host?.penSettingsChanged()
                notice(if (on) R.string.pen_button_touch_on else R.string.pen_button_touch_off)
            }
            PenAction.Undo -> Macro.run(PenButtonMap.UNDO_KEYS)
            PenAction.Redo -> Macro.run(PenButtonMap.REDO_KEYS)
            is PenAction.Keys -> Macro.run(action.text)
            is PenAction.MacroButton -> {
                val button = MacroRepository(context).load().firstOrNull { it.label == action.label }
                if (button == null) {
                    host?.penNotice(context.getString(R.string.pen_button_macro_gone, action.label))
                } else {
                    Macro.run(button.keys)
                }
            }
        }
    }

    private fun notice(text: Int) {
        host?.penNotice(context.getString(text))
    }

    /** A tap with the barrel button held, where the pen is: Windows makes it a right-click. */
    private fun rightClick() {
        if (!penEnabled || !linked() || touching || panning) return
        val barrel = PointerRouter.FLAG_IN_RANGE or PointerRouter.FLAG_BARREL
        val atX = wireX
        val atY = wireY
        sender.sendPenRaw(barrel, atX, atY, 0, 0, 0)
        sender.sendPenRaw(barrel or PointerRouter.FLAG_CONTACT, atX, atY, PenMath.WIRE_MAX / 2, 0, 0)
        handler.postDelayed({
            // Not if a real stroke began meanwhile: that would cut it short.
            if (linked() && !touching && !panning) {
                sender.sendPenRaw(barrel, atX, atY, 0, 0, 0)
                val after = if (inRange && hoverEnabled) PointerRouter.FLAG_IN_RANGE else 0
                sender.sendPenRaw(after, atX, atY, 0, 0, 0)
            }
        }, RIGHT_CLICK_MS)
    }

    companion object {
        /** `KeyEvent.KEYCODE_STYLUS_BUTTON_PRIMARY`, added in Android 14. */
        const val KEYCODE_STYLUS_BUTTON_PRIMARY = 308

        /** Well clear of the pointer ids Android gives real fingers. */
        private const val PAN_POINTER_ID = 31
        private const val RIGHT_CLICK_MS = 40L
    }
}
