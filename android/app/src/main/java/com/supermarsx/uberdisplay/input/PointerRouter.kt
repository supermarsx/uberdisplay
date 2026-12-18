package com.supermarsx.uberdisplay.input

import android.content.Context
import android.content.SharedPreferences
import android.view.MotionEvent
import android.view.View
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.transport.TransportStatus
import kotlin.math.abs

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
    private var tapMs = 300L
    private var tapSlopDp = 24f
    private val pen = PenProcessor()
    private var sideButton = "barrel"
    private var macroClick = ""
    private var macroDoubleClick = ""
    private var macroSwipe = arrayOf("", "", "", "")
    private var macroTwoFinger = ""
    private var macroThreeFinger = ""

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

    // Finger-gesture state
    private var tapStartAt = 0L
    private var tapMaxPointers = 0
    private var tapMoved = false
    private var tapStartX = 0f
    private var tapStartY = 0f

    /** True while the host has been told about the finger contacts of this gesture. */
    private var fingersForwarded = false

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
        tapMs = prefs.getInt("gesture_tap_ms", 300).toLong()
        tapSlopDp = prefs.getInt("gesture_tap_slop", 24).toFloat()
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
        macroTwoFinger = prefs.getString("gesture_two_finger_tap", "") ?: ""
        macroThreeFinger = prefs.getString("gesture_three_finger_tap", "") ?: ""
    }

    private fun linked(): Boolean = TransportStatus.tcpActive

    /** Handles touch-screen contact events, from fingers or a stylus tip. */
    fun onTouch(view: View, event: MotionEvent): Boolean {
        val penIndex = stylusIndex(event)
        if (penIndex >= 0) {
            // A pen joined fingers that were already forwarded (a resting palm): lift them.
            if (fingersForwarded) liftFingers(event, view.width, view.height)
            if (penEnabled && linked()) handlePenContact(view, event, penIndex)
            return true
        }
        trackFingerGesture(event)
        val action = event.actionMasked
        val palm = palmRejection && (penInRange || event.eventTime - lastPenAt < palmWindowMs)
        val allowed = touchEnabled && !palm && linked()
        if (action == MotionEvent.ACTION_DOWN) {
            // Decided once per gesture, so the host never sees a move without its down.
            fingersForwarded = allowed
        } else if (fingersForwarded && !allowed) {
            // The pen arrived (or touch was turned off) mid-gesture: do not leave the
            // host holding contacts that will never be released.
            liftFingers(event, view.width, view.height)
            return true
        }
        if (fingersForwarded) {
            sender.sendTouchPoints(buildTouchPoints(event, view.width, view.height))
            if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
                fingersForwarded = false
            }
        }
        return true
    }

    private fun liftFingers(event: MotionEvent, width: Int, height: Int) {
        fingersForwarded = false
        if (!linked()) return
        val points = ArrayList<Packet.TouchPoint>(event.pointerCount)
        for (i in 0 until event.pointerCount) {
            val tool = event.getToolType(i)
            if (tool == MotionEvent.TOOL_TYPE_STYLUS || tool == MotionEvent.TOOL_TYPE_ERASER) continue
            points.add(
                Packet.TouchPoint(
                    pointerId = event.getPointerId(i),
                    down = false,
                    x = PenMath.normalize(event.getX(i), width, 0f),
                    y = PenMath.normalize(event.getY(i), height, 0f),
                    size = 0
                )
            )
        }
        sender.sendTouchPoints(points)
    }

    /** Handles hover events, which only a stylus (or mouse) produces. */
    fun onHover(view: View, event: MotionEvent): Boolean {
        val index = stylusIndex(event)
        if (index < 0) return false
        cancelLeave()
        lastPenAt = event.eventTime
        trackSideButton(event, index, inContact = false)
        when (event.actionMasked) {
            MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_MOVE -> {
                penInRange = true
                if (penEnabled && hoverEnabled && linked()) {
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
        pen.reset()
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
        trackSideButton(event, index, inContact = true)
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
        val primary = buttons and MotionEvent.BUTTON_STYLUS_PRIMARY != 0
        if (primary) {
            when (sideButton) {
                "barrel" -> flags = flags or FLAG_BARREL
                "eraser" -> flags = flags or FLAG_ERASER
            }
        }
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
        lastX = PenMath.normalize(x, view.width, margins.marginX)
        lastY = PenMath.normalize(y, view.height, margins.marginY)
        sender.sendPenRaw(flags, lastX, lastY, PenMath.pressureToWire(pressure), rotation, tilt)
    }

    // region side-button gestures

    private fun trackSideButton(event: MotionEvent, index: Int, inContact: Boolean) {
        val pressed = event.buttonState and MotionEvent.BUTTON_STYLUS_PRIMARY != 0
        val x = event.getX(index)
        val y = event.getY(index)
        if (pressed && !buttonDown) {
            buttonDown = true
            buttonDownAt = event.eventTime
            buttonStartX = x
            buttonStartY = y
            buttonUsedInContact = inContact
            swipeFired = false
        } else if (pressed && buttonDown) {
            if (inContact) buttonUsedInContact = true
            if (!buttonUsedInContact && !swipeFired) {
                val dx = x - buttonStartX
                val dy = y - buttonStartY
                val threshold = flickDp * density
                if (abs(dx) > threshold || abs(dy) > threshold) {
                    swipeFired = true
                    val direction = if (abs(dy) >= abs(dx)) {
                        if (dy < 0) 0 else 1
                    } else {
                        if (dx < 0) 2 else 3
                    }
                    Macro.run(macroSwipe[direction])
                }
            }
        } else if (!pressed && buttonDown) {
            buttonDown = false
            val quick = event.eventTime - buttonDownAt < clickMs
            if (quick && !buttonUsedInContact && !swipeFired) {
                if (macroDoubleClick.isNotBlank() && event.eventTime - lastClickAt < doubleClickMs) {
                    Macro.run(macroDoubleClick)
                    lastClickAt = 0
                } else {
                    Macro.run(macroClick)
                    lastClickAt = event.eventTime
                }
            }
        }
    }

    // endregion

    // region finger gestures

    private fun trackFingerGesture(event: MotionEvent) {
        if (macroTwoFinger.isBlank() && macroThreeFinger.isBlank()) return
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                tapStartAt = event.eventTime
                tapMaxPointers = 1
                tapMoved = false
                tapStartX = event.x
                tapStartY = event.y
            }
            MotionEvent.ACTION_POINTER_DOWN ->
                tapMaxPointers = maxOf(tapMaxPointers, event.pointerCount)
            MotionEvent.ACTION_MOVE -> {
                val slop = tapSlopDp * density
                if (abs(event.x - tapStartX) > slop || abs(event.y - tapStartY) > slop) tapMoved = true
            }
            MotionEvent.ACTION_UP -> {
                if (!tapMoved && event.eventTime - tapStartAt < tapMs) {
                    when (tapMaxPointers) {
                        2 -> Macro.run(macroTwoFinger)
                        3 -> Macro.run(macroThreeFinger)
                    }
                }
            }
        }
    }

    // endregion

    private fun buildTouchPoints(event: MotionEvent, width: Int, height: Int): List<Packet.TouchPoint> {
        val action = event.actionMasked
        val actionIndex = event.actionIndex
        val all = action == MotionEvent.ACTION_MOVE || action == MotionEvent.ACTION_CANCEL
        val indices = if (all) (0 until event.pointerCount).toList() else listOf(actionIndex)
        return indices.map { i ->
            val down = when (action) {
                MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> i != actionIndex
                MotionEvent.ACTION_CANCEL -> false
                else -> true
            }
            Packet.TouchPoint(
                pointerId = event.getPointerId(i),
                down = down,
                x = PenMath.normalize(event.getX(i), width, 0f),
                y = PenMath.normalize(event.getY(i), height, 0f),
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
    }
}
