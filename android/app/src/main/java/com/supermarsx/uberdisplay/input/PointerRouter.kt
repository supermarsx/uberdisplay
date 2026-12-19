package com.supermarsx.uberdisplay.input

import android.content.Context
import android.content.SharedPreferences
import android.view.MotionEvent
import android.view.View
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.transport.TransportStatus

/**
 * Turns raw touch, stylus and hover events from the second-screen surface into the Touch and
 * Pen packets the host injects. Works for any Android stylus (S Pen, USI, Wacom) and for a
 * SonarPen once its SDK has rewritten the event as a stylus event.
 *
 * Everything here is driven by the Pen and Input settings; call [reload] after they change.
 */
class PointerRouter(
    context: Context,
    private val prefs: SharedPreferences,
    private val sender: InputSenderStub = InputSenderStub()
) {
    private val density = context.resources.displayMetrics.density

    // Settings
    private var touchEnabled = true
    private var penEnabled = true
    private var hoverEnabled = true
    private var tiltEnabled = true
    private var eraserEnabled = true
    private var palmRejection = true
    private var palmWindowMs = 400L
    private var touchSize = true
    private var clickMs = 450L
    private var doubleClickMs = 450L
    private var flickDp = 48f
    private val pen = PenProcessor()

    /** The side button: its assignments, click recogniser and actions. */
    val buttons = PenButtonController(context, prefs, sender)

    /**
     * The picture as displayed. Positions go to the PC relative to its rectangle, not to
     * the whole view; the session screen keeps the rectangle up to date.
     */
    val picture = com.supermarsx.uberdisplay.picture.PictureInput().also { buttons.picture = it }

    /** A pen stroke that began beside the picture is ignored until it lifts. */
    private var penStrokeOutside = false

    /** The pen hovers beside the picture and the PC has been told it left. */
    private var penHoverOutside = false
    private var sideButton = "barrel"
    private var macroClick = ""
    private var macroDoubleClick = ""
    private var macroSwipe = arrayOf("", "", "", "")

    /**
     * Touch gestures (Settings, Input, Touch gestures): the touch input mode, the gestures
     * the device acts on and what each one does. Fingers go through it whenever there is
     * something to recognise; otherwise they are forwarded as touch exactly as before.
     */
    val gestures = com.supermarsx.uberdisplay.input.gestures.GestureController(context, prefs, sender) {
        buttons.host
    }

    // Pen state
    private var penInRange = false
    private var leaveView: View? = null
    private val leaveRunnable = Runnable {
        // No hover followed the lift, so this pen cannot hover: take it out of range.
        leaveView = null
        penInRange = false
        pen.reset()
        if (penEnabled && linked()) sender.sendPenRaw(0, lastX, lastY, 0, 0, 0)
    }
    private var lastPenAt = 0L
    private var buttonDown = false
    private var buttonDownAt = 0L
    private var buttonStartX = 0f
    private var buttonStartY = 0f
    private var buttonUsedInContact = false
    private var lastClickAt = 0L
    private var swipeFired = false

    /** True while the host has been told about the finger contacts of this gesture. */
    private var fingersForwarded = false

    /** True while this gesture's fingers go through the gesture recogniser. */
    private var gestureOwned = false

    /** Touch input is off and this gesture is only watched for the one that turns it on. */
    private var gestureWake = false

    /** The lift of a tap that was held back, sent a moment after its press. */
    private var pendingUp: Runnable? = null
    private var pendingUpView: View? = null

    /**
     * Read-only, for the touch feedback marks: are this gesture's fingers going to the PC,
     * as touch or as what the gesture settings make of them.
     */
    val fingersSent: Boolean get() = fingersForwarded || (gestureOwned && gestures.sending)

    init {
        reload()
    }

    fun reload() {
        touchEnabled = prefs.getBoolean("input_touch", true)
        penEnabled = prefs.getBoolean("input_pen", true)
        hoverEnabled = prefs.getBoolean("pen_hover", true)
        tiltEnabled = prefs.getBoolean("pen_tilt", true)
        eraserEnabled = prefs.getBoolean("pen_eraser", true)
        palmRejection = prefs.getBoolean("pen_palm_rejection", true)
        palmWindowMs = prefs.getInt("pen_palm_window", 400).toLong()
        touchSize = prefs.getBoolean("input_touch_size", true)
        clickMs = prefs.getInt("pen_click_ms", 450).toLong()
        doubleClickMs = prefs.getInt("pen_double_click_ms", 450).toLong()
        flickDp = prefs.getInt("pen_flick_dp", 48).toFloat()
        pen.settings = PenSettings.load(prefs, density)
        sideButton = prefs.getString("pen_side_button", "barrel") ?: "barrel"
        macroClick = prefs.getString("pen_macro_click", "") ?: ""
        macroDoubleClick = prefs.getString("pen_macro_double_click", "") ?: ""
        macroSwipe = arrayOf(
            prefs.getString("pen_macro_swipe_up", "") ?: "",
            prefs.getString("pen_macro_swipe_down", "") ?: "",
            prefs.getString("pen_macro_swipe_left", "") ?: "",
            prefs.getString("pen_macro_swipe_right", "") ?: ""
        )
        gestures.reload()
        buttons.reload()
    }

    private fun linked(): Boolean = TransportStatus.tcpActive

    /** Handles touch-screen contact events, from fingers or a stylus tip. */
    fun onTouch(view: View, event: MotionEvent): Boolean {
        for (i in 0 until event.pointerCount) InputStats.sawTool(event.getToolType(i))
        val penIndex = stylusIndex(event)
        if (penIndex >= 0) {
            // A pen joined fingers that were already forwarded (a resting palm): lift them.
            if (gestureOwned) dropGesture()
            if (fingersForwarded) liftFingers(event, view.width, view.height)
            if (penEnabled && linked()) handlePenContact(view, event, penIndex)
            return true
        }
        // Decides, as each finger lands, whether it is on the picture and is sent at all.
        picture.track(event)
        val action = event.actionMasked
        val palm = palmRejection && (penInRange || event.eventTime - lastPenAt < palmWindowMs)
        val allowed = touchEnabled && !palm && linked()
        if (action == MotionEvent.ACTION_DOWN) {
            flushPendingUp()
            // With nothing to recognise the fingers are forwarded as touch at once. Otherwise
            // the recogniser has them, and in Direct touch hands them back as soon as they
            // are not a gesture the device acts on.
            gestureWake = !allowed && !touchEnabled && !palm && linked() && gestures.wakes()
            gestureOwned = (allowed && gestures.takes()) || gestureWake
            // Decided once per gesture, so the host never sees a move without its down.
            fingersForwarded = allowed && !gestureOwned
            if (gestureOwned) gestures.start(touchOn = !gestureWake)
        } else if (gestureOwned && !gestureWake && !allowed) {
            // The pen arrived (or touch was turned off) mid-gesture.
            dropGesture()
            if (fingersForwarded) liftFingers(event, view.width, view.height)
            return true
        } else if (fingersForwarded && !allowed) {
            // The pen arrived (or touch was turned off) mid-gesture: do not leave the
            // host holding contacts that will never be released.
            liftFingers(event, view.width, view.height)
            return true
        }
        var deferUp = false
        if (gestureOwned) {
            gestures.onTouch(view, event, picture, touchSize)
            // Released as touch, now or by its timer since the last event: forwarded from here.
            if (gestures.forwarding) fingersForwarded = true
            deferUp = gestures.takeDeferredUp()
            if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) gestureOwned = false
        }
        if (fingersForwarded) {
            // Every sample the digitiser took since the last event, oldest first, so a
            // fast panel is not thinned to one position per screen refresh.
            for (points in TouchHistory.batches(event, view.width, view.height, touchSize, picture)) {
                sender.sendTouchPoints(points)
            }
            val points = buildTouchPoints(event, view.width, view.height)
            if (deferUp && action == MotionEvent.ACTION_UP) {
                // A tap that was held back: its press went out just now, so the lift follows
                // a moment later instead of in the same instant.
                val later = Runnable {
                    pendingUp = null
                    pendingUpView = null
                    if (linked()) sender.sendTouchPoints(points)
                }
                pendingUp = later
                pendingUpView = view
                view.postDelayed(later, TAP_LIFT_MS)
            } else {
                sender.sendTouchPoints(points)
            }
            if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
                fingersForwarded = false
            }
        }
        return true
    }

    /** Ends what the gesture recogniser was doing with the fingers that are down. */
    private fun dropGesture() {
        // Contacts it had already handed over are on the PC and still have to be lifted.
        if (gestures.forwarding) fingersForwarded = true
        gestures.cancel()
        gestureOwned = false
        gestureWake = false
    }

    /** Sends a held-back tap's lift now, before anything newer. */
    private fun flushPendingUp() {
        val later = pendingUp ?: return
        pendingUpView?.removeCallbacks(later)
        later.run()
    }

    private fun liftFingers(event: MotionEvent, width: Int, height: Int) {
        fingersForwarded = false
        if (!linked()) return
        val points = ArrayList<Packet.TouchPoint>(event.pointerCount)
        for (i in 0 until event.pointerCount) {
            val tool = event.getToolType(i)
            if (tool == MotionEvent.TOOL_TYPE_STYLUS || tool == MotionEvent.TOOL_TYPE_ERASER) continue
            if (!picture.accepts(event.getPointerId(i))) continue
            points.add(
                Packet.TouchPoint(
                    pointerId = event.getPointerId(i),
                    down = false,
                    x = picture.wireX(event.getX(i), width, 0f),
                    y = picture.wireY(event.getY(i), height, 0f),
                    size = 0
                )
            )
        }
        sender.sendTouchPoints(points)
    }

    /** Handles hover events, which only a stylus (or mouse) produces. */
    fun onHover(view: View, event: MotionEvent): Boolean {
        InputStats.sawTool(event.getToolType(0))
        val index = stylusIndex(event)
        if (index < 0) return false
        cancelLeave()
        lastPenAt = event.eventTime
        trackSideButton(view, event, index, inContact = false)
        when (event.actionMasked) {
            MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_MOVE -> {
                penInRange = true
                if (!picture.contains(event.getX(index), event.getY(index))) {
                    // Beside the picture: the pen leaves the PC's screen once and is not sent.
                    if (!penHoverOutside) {
                        penHoverOutside = true
                        pen.reset()
                        if (penEnabled && linked()) sender.sendPenRaw(0, lastX, lastY, 0, 0, 0)
                    }
                    return true
                }
                penHoverOutside = false
                if (penEnabled && hoverEnabled && linked()) {
                    // Batched hover samples too, as for a pen in contact.
                    for (h in 0 until event.historySize) {
                        sendPen(
                            view, event, index, event.getHistoricalX(index, h), event.getHistoricalY(index, h),
                            0f, contact = false, inRange = true
                        )
                    }
                    sendPen(view, event, index, event.getX(index), event.getY(index), 0f, contact = false, inRange = true)
                }
            }
            MotionEvent.ACTION_HOVER_EXIT -> {
                penInRange = false
                pen.reset()
                if (penEnabled && linked()) sender.sendPenRaw(0, lastX, lastY, 0, 0, 0)
            }
        }
        return true
    }

    /** Lifts everything; call when the session screen stops. */
    fun reset() {
        cancelLeave()
        penInRange = false
        buttonDown = false
        fingersForwarded = false
        gestureOwned = false
        gestureWake = false
        flushPendingUp()
        gestures.reset()
        penStrokeOutside = false
        penHoverOutside = false
        picture.reset()
        pen.reset()
        buttons.reset()
    }

    private fun cancelLeave() {
        leaveView?.removeCallbacks(leaveRunnable)
        leaveView = null
    }

    private fun stylusIndex(event: MotionEvent): Int {
        for (i in 0 until event.pointerCount) {
            val tool = event.getToolType(i)
            if (tool == MotionEvent.TOOL_TYPE_STYLUS || tool == MotionEvent.TOOL_TYPE_ERASER) return i
        }
        return -1
    }

    private fun handlePenContact(view: View, event: MotionEvent, index: Int) {
        cancelLeave()
        lastPenAt = event.eventTime
        penInRange = true
        trackSideButton(view, event, index, inContact = true)
        if (penBesidePicture(event, index)) return
        // "Pan or scroll": the stroke goes to the PC as a finger, not as the pen.
        if (buttons.pan(event, index)) return
        var action = event.actionMasked
        // Another pointer (a palm) going up while the pen stays down is not a pen lift.
        if (action == MotionEvent.ACTION_POINTER_UP && event.actionIndex != index) {
            action = MotionEvent.ACTION_MOVE
        }
        when (action) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN, MotionEvent.ACTION_MOVE -> {
                // Replay batched samples so fast strokes stay smooth.
                for (h in 0 until event.historySize) {
                    sendPen(
                        view, event, index,
                        event.getHistoricalX(index, h), event.getHistoricalY(index, h),
                        event.getHistoricalPressure(index, h), contact = true, inRange = true
                    )
                }
                sendPen(
                    view, event, index, event.getX(index), event.getY(index),
                    event.getPressure(index), contact = true, inRange = true
                )
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> {
                pen.liftPressure()
                // With hover off the pen leaves range as it lifts, otherwise the host would
                // keep it hovering at this spot.
                sendPen(
                    view, event, index, event.getX(index), event.getY(index), 0f,
                    contact = false, inRange = hoverEnabled
                )
                // A pen that hovers reports it straight away and sets this again. One that
                // cannot (SonarPen, passive pens) must not block touch or stay in range.
                penInRange = false
                if (hoverEnabled) {
                    leaveView = view
                    view.postDelayed(leaveRunnable, LEAVE_MS)
                } else {
                    pen.reset()
                }
            }
            MotionEvent.ACTION_CANCEL -> {
                penInRange = false
                pen.reset()
                sender.sendPenRaw(0, lastX, lastY, 0, 0, 0)
            }
        }
    }

    private var lastX = 0
    private var lastY = 0

    /**
     * True for the events of a pen stroke that began beside the picture: none of it is sent.
     * A stroke that began on the picture carries on and is clamped at the picture's edge.
     */
    private fun penBesidePicture(event: MotionEvent, index: Int): Boolean {
        val action = event.actionMasked
        val own = event.actionIndex == index
        if (action == MotionEvent.ACTION_DOWN || (action == MotionEvent.ACTION_POINTER_DOWN && own)) {
            penStrokeOutside = !picture.contains(event.getX(index), event.getY(index))
            // The PC may still show the pen hovering where it last was on the picture.
            if (penStrokeOutside && !penHoverOutside) sender.sendPenRaw(0, lastX, lastY, 0, 0, 0)
            penHoverOutside = penStrokeOutside
        }
        if (!penStrokeOutside) return false
        if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL ||
            (action == MotionEvent.ACTION_POINTER_UP && own)
        ) {
            penStrokeOutside = false
            // As after any lift: a pen that cannot hover must not keep blocking touch.
            penInRange = false
            pen.reset()
        }
        return true
    }

    private fun sendPen(
        view: View,
        event: MotionEvent,
        index: Int,
        rawX: Float,
        rawY: Float,
        rawPressure: Float,
        contact: Boolean,
        inRange: Boolean
    ) {
        pen.process(rawX, rawY, rawPressure, contact)
        val x = pen.x
        val y = pen.y
        val pressure = pen.pressure

        var flags = 0
        if (contact) flags = flags or FLAG_CONTACT
        if (inRange) flags = flags or FLAG_IN_RANGE
        val buttons = event.buttonState
        // What the side button adds depends on its "held while drawing" assignment.
        flags = flags or this.buttons.heldFlags(buttons)
        if (buttons and MotionEvent.BUTTON_STYLUS_SECONDARY != 0) flags = flags or FLAG_SECONDARY
        if (eraserEnabled && event.getToolType(index) == MotionEvent.TOOL_TYPE_ERASER) {
            flags = flags or FLAG_ERASER
        }

        var tilt = 0
        var rotation = 0
        if (tiltEnabled) {
            tilt = PenMath.tiltToWire(event.getAxisValue(MotionEvent.AXIS_TILT, index))
            rotation = PenMath.rotationToWire(event.getOrientation(index))
        }

        val margins = pen.settings
        lastX = picture.wireX(x, view.width, margins.marginX)
        lastY = picture.wireY(y, view.height, margins.marginY)
        sender.sendPenRaw(flags, lastX, lastY, PenMath.pressureToWire(pressure), rotation, tilt)
    }

    // region side-button gestures

    private fun trackSideButton(view: View, event: MotionEvent, index: Int, inContact: Boolean) {
        buttons.track(view, event, index, inContact)
    }

    // endregion

    private fun buildTouchPoints(event: MotionEvent, width: Int, height: Int): List<Packet.TouchPoint> {
        val action = event.actionMasked
        val actionIndex = event.actionIndex
        val all = action == MotionEvent.ACTION_MOVE || action == MotionEvent.ACTION_CANCEL
        val indices = if (all) (0 until event.pointerCount).toList() else listOf(actionIndex)
        return indices.filter { picture.accepts(event.getPointerId(it)) }.map { i ->
            val down = when (action) {
                MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> i != actionIndex
                MotionEvent.ACTION_CANCEL -> false
                else -> true
            }
            Packet.TouchPoint(
                pointerId = event.getPointerId(i),
                down = down,
                x = picture.wireX(event.getX(i), width, 0f),
                y = picture.wireY(event.getY(i), height, 0f),
                size = if (touchSize) (event.getSize(i).coerceIn(0f, 1f) * PenMath.WIRE_MAX).toInt() else 0
            )
        }
    }

    companion object {
        const val FLAG_CONTACT = 0x01
        const val FLAG_IN_RANGE = 0x02
        const val FLAG_BARREL = 0x04
        const val FLAG_ERASER = 0x08
        const val FLAG_SECONDARY = 0x10
        private const val LEAVE_MS = 250L

        /** Between the press and the lift of a tap that was held back for the recogniser. */
        private const val TAP_LIFT_MS = 20L
    }
}
