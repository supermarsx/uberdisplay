package com.supermarsx.uberdisplay.ui

import android.annotation.SuppressLint
import android.content.Context
import android.content.SharedPreferences
import android.graphics.Canvas
import android.graphics.Paint
import android.os.SystemClock
import android.provider.Settings
import android.util.AttributeSet
import android.view.MotionEvent
import android.view.View
import com.supermarsx.uberdisplay.input.TouchFeedbackTracker
import com.supermarsx.uberdisplay.transport.TransportStatus

/**
 * Marks where fingers and the pen touch a session screen, so it is clear that a touch was
 * registered and whether it went to the PC. Drawn on the device only; nothing here is sent.
 *
 * The view only watches: the screen hands it the events it already has through [observe],
 * after they were forwarded. It takes no touches itself, and nothing is allocated per event.
 */
class TouchFeedbackView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : View(context, attrs), com.supermarsx.uberdisplay.input.gestures.GestureController.HoldUi {
    /** Answers whether input at a point of this view is being sent to the PC. */
    fun interface SentTest {
        /**
         * [kind] is one of the TouchFeedbackTracker.KIND_ values. For a finger or the pen tip
         * the point is where it touched the glass, which is what decides a whole stroke; for
         * a hovering pen it is where the pen is now.
         */
        fun isSent(x: Float, y: Float, kind: Int): Boolean
    }

    /** Set by the screen that owns the view. The default is [defaultSent]. */
    var isSent: SentTest = SentTest { x, y, kind -> defaultSent(x, y, kind) }

    private val tracker = TouchFeedbackTracker()
    private val density = resources.displayMetrics.density

    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
    }
    private val shadowPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        color = COLOR_SHADOW
    }
    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }

    // The ring that fills while fingers rest towards a long press (Touch gestures).
    private var holdActive = false
    private var holdX = 0f
    private var holdY = 0f
    private var holdStartAt = 0L
    private var holdFireAt = 0L
    private val holdBox = android.graphics.RectF()

    // A drag holding a mouse button: the finger marks change colour and carry a dot; with drag
    // lock and no finger down, a lock stands where the last finger was.
    private var dragHeld = false
    private var dragLocked = false
    private var lastFingerX = 0f
    private var lastFingerY = 0f
    private var lockX = 0f
    private var lockY = 0f

    // Settings, read once in applyPrefs so no event has to look anything up.
    private var showTouch = true
    private var showPen = true
    private var unsentOnly = false
    private var style = STYLE_RING
    private var scale = 1f
    private var opacity = 0.8f
    private var color = COLOR_GOLD
    private var shadowStrength = SHADOW_NORMAL
    private var animations = true
    private var inputTouch = true
    private var inputPen = true
    private var penHover = true

    init {
        isClickable = false
        isLongClickable = false
        isFocusable = false
        isFocusableInTouchMode = false
        importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_NO
        isSaveEnabled = false
    }

    /** Reads the Touch feedback settings and the Input switches the default [isSent] uses. */
    fun applyPrefs(prefs: SharedPreferences) {
        showTouch = prefs.getBoolean(KEY_ENABLED, true)
        showPen = prefs.getBoolean(KEY_PEN, true)
        unsentOnly = prefs.getBoolean(KEY_UNSENT_ONLY, false)
        style = when (prefs.getString(KEY_STYLE, "ring")) {
            "dot" -> STYLE_DOT
            "ripple" -> STYLE_RIPPLE
            else -> STYLE_RING
        }
        scale = when (prefs.getString(KEY_SIZE, "medium")) {
            "small" -> 0.7f
            "large" -> 1.4f
            else -> 1f
        }
        opacity = prefs.getInt(KEY_OPACITY, 80).coerceIn(10, 100) / 100f
        when (prefs.getString(KEY_COLOR, "gold")) {
            "white" -> {
                color = COLOR_WHITE
                shadowStrength = SHADOW_NORMAL
            }
            "contrast" -> {
                // White on a solid black outline: readable on any picture.
                color = COLOR_WHITE
                shadowStrength = SHADOW_CONTRAST
            }
            else -> {
                color = COLOR_GOLD
                shadowStrength = SHADOW_NORMAL
            }
        }
        inputTouch = prefs.getBoolean("input_touch", true)
        inputPen = prefs.getBoolean("input_pen", true)
        penHover = prefs.getBoolean("pen_hover", true)
        // "Remove animations" in the system settings: static marks, no ripple.
        val animatorScale = try {
            Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f)
        } catch (_: RuntimeException) {
            1f
        }
        animations = TouchFeedbackTracker.animationsEnabled(animatorScale)
        tracker.releaseMs = if (animations) RIPPLE_MS else STATIC_HOLD_MS
        if (!showTouch && !showPen) tracker.clear()
        invalidate()
    }

    /** True for a point inside this view. */
    fun inside(x: Float, y: Float): Boolean = x >= 0f && y >= 0f && x < width && y < height

    /** Inside the view, a PC is connected, and that kind of input is on in the Input settings. */
    fun defaultSent(x: Float, y: Float, kind: Int): Boolean {
        if (!inside(x, y) || !TransportStatus.tcpActive) return false
        return when (kind) {
            TouchFeedbackTracker.KIND_TOUCH -> inputTouch
            TouchFeedbackTracker.KIND_PEN -> inputPen
            else -> inputPen && penHover
        }
    }

    /** Forgets every mark, for when the screen stops. */
    fun clear() {
        tracker.clear()
        holdActive = false
        dragHeld = false
        dragLocked = false
        invalidate()
    }

    override fun showDrag(held: Boolean, locked: Boolean) {
        if (locked && !dragLocked) {
            lockX = lastFingerX
            lockY = lastFingerY
        }
        if (held == dragHeld && locked == dragLocked) return
        dragHeld = held
        dragLocked = locked
        invalidate()
    }

    override fun showHold(x: Float, y: Float, startAt: Long, fireAt: Long) {
        holdActive = true
        holdX = x
        holdY = y
        holdStartAt = startAt
        holdFireAt = fireAt
        invalidate()
    }

    override fun clearHold() {
        if (!holdActive) return
        holdActive = false
        invalidate()
    }

    /**
     * Shows a touch or hover event the screen received. Coordinates are taken as they are, so
     * the view has to cover the surface the event was delivered to. The event is only read.
     */
    fun observe(event: MotionEvent) {
        if (!showTouch && !showPen) return
        val now = event.eventTime
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                // A new gesture: nothing from an earlier one can still be down.
                tracker.cancel(now)
                down(event, event.actionIndex, now)
            }
            MotionEvent.ACTION_POINTER_DOWN -> down(event, event.actionIndex, now)
            MotionEvent.ACTION_MOVE -> {
                for (i in 0 until event.pointerCount) {
                    val id = event.getPointerId(i)
                    val slot = tracker.slotOf(id)
                    if (slot < 0) continue
                    val tool = toolOf(event, i)
                    if (tool == TouchFeedbackTracker.TOOL_FINGER) {
                        lastFingerX = event.getX(i)
                        lastFingerY = event.getY(i)
                    }
                    // Asked again on every move, as the link or the settings can change.
                    val sent = isSent.isSent(
                        tracker.startX(slot), tracker.startY(slot), TouchFeedbackTracker.kindOf(tool, false)
                    )
                    tracker.move(
                        id, tool, event.getX(i), event.getY(i), event.getPressure(i), sideButton(event, tool), sent
                    )
                }
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP ->
                tracker.up(event.getPointerId(event.actionIndex), now)
            MotionEvent.ACTION_CANCEL -> tracker.cancel(now)
            MotionEvent.ACTION_HOVER_ENTER, MotionEvent.ACTION_HOVER_MOVE -> {
                val tool = toolOf(event, 0)
                // Only a pen hovers; a mouse pointer has its own cursor.
                if (showPen && tool != TouchFeedbackTracker.TOOL_FINGER) {
                    val x = event.getX(0)
                    val y = event.getY(0)
                    tracker.hover(
                        event.getPointerId(0), tool, x, y, sideButton(event, tool),
                        isSent.isSent(x, y, TouchFeedbackTracker.KIND_PEN_HOVER)
                    )
                }
            }
            MotionEvent.ACTION_HOVER_EXIT -> tracker.hoverExit(event.getPointerId(0))
            else -> return
        }
        invalidate()
    }

    /**
     * Watches the touch and hover events of [target], a view this one covers exactly, for
     * screens whose input view cannot call [observe] itself. The listeners never consume.
     */
    @SuppressLint("ClickableViewAccessibility")
    fun watch(target: View) {
        target.setOnTouchListener { _, event ->
            observe(event)
            false
        }
        target.setOnHoverListener { _, event ->
            observe(event)
            false
        }
    }

    private fun down(event: MotionEvent, index: Int, now: Long) {
        val tool = toolOf(event, index)
        val pen = tool != TouchFeedbackTracker.TOOL_FINGER
        if (if (pen) !showPen else !showTouch) return
        val x = event.getX(index)
        val y = event.getY(index)
        if (!pen) {
            lastFingerX = x
            lastFingerY = y
        }
        tracker.down(
            event.getPointerId(index), tool, x, y, event.getPressure(index), sideButton(event, tool),
            isSent.isSent(x, y, TouchFeedbackTracker.kindOf(tool, false)), now
        )
    }

    private fun toolOf(event: MotionEvent, index: Int): Int = when (event.getToolType(index)) {
        MotionEvent.TOOL_TYPE_STYLUS -> TouchFeedbackTracker.TOOL_STYLUS
        MotionEvent.TOOL_TYPE_ERASER -> TouchFeedbackTracker.TOOL_ERASER
        else -> TouchFeedbackTracker.TOOL_FINGER
    }

    private fun sideButton(event: MotionEvent, tool: Int): Boolean =
        tool != TouchFeedbackTracker.TOOL_FINGER && (event.buttonState and SIDE_BUTTONS) != 0

    // region drawing

    override fun onDraw(canvas: Canvas) {
        val now = SystemClock.uptimeMillis()
        var again = tracker.prune(now)
        for (slot in 0 until tracker.capacity) {
            val phase = tracker.phase(slot)
            if (phase == TouchFeedbackTracker.PHASE_FREE) continue
            if (unsentOnly && tracker.sent(slot)) continue
            if (tracker.tool(slot) == TouchFeedbackTracker.TOOL_FINGER) {
                if (drawFinger(canvas, slot, phase, now)) again = true
            } else {
                drawPen(canvas, slot, phase, now)
            }
        }
        if (holdActive && showTouch && drawHold(canvas, now)) again = true
        if (dragLocked && showTouch) drawLock(canvas, lockX, lockY)
        // Frames are only requested while something is fading or the hold ring is filling.
        if (again) postInvalidateOnAnimation()
    }

    /**
     * The long-press ring: an arc around the touch that closes as the hold time runs, and
     * stays closed while the long press is ready. Returns true while it is still filling.
     */
    private fun drawHold(canvas: Canvas, now: Long): Boolean {
        val fraction = com.supermarsx.uberdisplay.input.gestures.HoldRing.fraction(now, holdStartAt, holdFireAt)
        val filling = fraction < 1f
        // Without animations nothing moves: the ring appears whole when the long press is ready.
        if (fraction <= 0f || (!animations && filling)) return filling
        val radius = FINGER_RADIUS_DP * density * scale * HOLD_RADIUS
        val width = STROKE_DP * density * 1.4f
        holdBox.set(holdX - radius, holdY - radius, holdX + radius, holdY + radius)
        val sweep = 360f * fraction
        shadowPaint.strokeWidth = width + SHADOW_EXTRA_DP * density
        shadowPaint.alpha = to255(opacity * shadowStrength)
        canvas.drawArc(holdBox, -90f, sweep, false, shadowPaint)
        strokePaint.color = color
        strokePaint.alpha = to255(opacity)
        strokePaint.strokeWidth = width
        canvas.drawArc(holdBox, -90f, sweep, false, strokePaint)
        return filling
    }

    /**
     * Drag lock: a padlock where the last finger lifted, while the button stays held with no
     * finger down. A tap lets go of it.
     */
    private fun drawLock(canvas: Canvas, x: Float, y: Float) {
        val unit = density * scale
        val alpha = opacity
        val bodyW = LOCK_BODY_W_DP * unit
        val bodyH = LOCK_BODY_H_DP * unit
        val shackle = LOCK_SHACKLE_DP * unit
        // The body sits just below the point, the shackle above it.
        holdBox.set(x - bodyW / 2f, y, x + bodyW / 2f, y + bodyH)
        shadowPaint.strokeWidth = SHADOW_EXTRA_DP * density * 2f
        shadowPaint.alpha = to255(alpha * shadowStrength)
        canvas.drawRoundRect(holdBox, 2f * unit, 2f * unit, shadowPaint)
        fillPaint.color = COLOR_BUTTON
        fillPaint.alpha = to255(alpha)
        canvas.drawRoundRect(holdBox, 2f * unit, 2f * unit, fillPaint)
        holdBox.set(x - shackle, y - shackle * 1.2f, x + shackle, y + shackle * 0.8f)
        val width = STROKE_DP * density
        shadowPaint.strokeWidth = width + SHADOW_EXTRA_DP * density
        canvas.drawArc(holdBox, 180f, 180f, false, shadowPaint)
        strokePaint.color = COLOR_BUTTON
        strokePaint.alpha = to255(alpha)
        strokePaint.strokeWidth = width
        canvas.drawArc(holdBox, 180f, 180f, false, strokePaint)
    }

    /** Returns true while this contact needs another frame beyond its release fade. */
    private fun drawFinger(canvas: Canvas, slot: Int, phase: Int, now: Long): Boolean {
        val x = tracker.x(slot)
        val y = tracker.y(slot)
        val sent = tracker.sent(slot)
        // A finger that holds a mouse button in a drag is drawn in the button colour.
        val held = sent && dragHeld && phase != TouchFeedbackTracker.PHASE_RELEASED
        val tint = if (!sent) COLOR_MUTED else if (held) COLOR_BUTTON else color
        val alpha = if (sent) opacity else opacity * MUTED_ALPHA
        val radius = FINGER_RADIUS_DP * density * scale
        if (held) dot(canvas, x, y, radius * HELD_DOT_RATIO, tint, alpha)
        var again = false
        if (phase == TouchFeedbackTracker.PHASE_RELEASED) {
            val p = tracker.releaseProgress(slot, now)
            when {
                // Static: the mark stays as it was for a moment, then goes.
                !animations -> mark(canvas, x, y, radius, tint, alpha)
                // A touch that was sent ends in a ripple; one that was not only fades.
                sent -> ring(canvas, x, y, radius * (1f + RIPPLE_GROW * p), tint, alpha * (1f - p))
                else -> mark(canvas, x, y, radius, tint, alpha * (1f - p))
            }
            if (!sent) slash(canvas, x, y, radius, tint, if (animations) alpha * (1f - p) else alpha)
            return false
        }
        if (style == STYLE_RIPPLE) {
            // Nothing follows the finger: only a ripple where the touch begins.
            val since = tracker.sinceDown(slot, now)
            val length = tracker.releaseMs
            if (since < length) {
                again = true
                if (animations) {
                    val p = since.toFloat() / length
                    ring(canvas, x, y, radius * (RIPPLE_START + RIPPLE_GROW * p), tint, alpha * (1f - p))
                } else {
                    ring(canvas, x, y, radius, tint, alpha)
                }
            }
            return again
        }
        mark(canvas, x, y, radius, tint, alpha)
        if (!sent) slash(canvas, x, y, radius, tint, alpha)
        return false
    }

    private fun drawPen(canvas: Canvas, slot: Int, phase: Int, now: Long) {
        val x = tracker.x(slot)
        val y = tracker.y(slot)
        val sent = tracker.sent(slot)
        val tint = when {
            !sent -> COLOR_MUTED
            tracker.tool(slot) == TouchFeedbackTracker.TOOL_ERASER -> COLOR_ERASER
            tracker.button(slot) -> COLOR_BUTTON
            else -> color
        }
        val base = if (sent) opacity else opacity * MUTED_ALPHA
        val unit = density * scale
        if (phase == TouchFeedbackTracker.PHASE_HOVER) {
            // Near the glass, not touching: a faint dot.
            dot(canvas, x, y, PEN_HOVER_DP * unit, tint, base * HOVER_ALPHA)
            return
        }
        val pressure = tracker.pressure(slot)
        // The ring grows and firms up with pressure.
        var radius = (PEN_RING_MIN_DP + PEN_RING_RANGE_DP * pressure) * unit
        var ringAlpha = base * (PEN_ALPHA_MIN + (1f - PEN_ALPHA_MIN) * pressure)
        var markAlpha = base
        if (phase == TouchFeedbackTracker.PHASE_RELEASED && animations) {
            val p = tracker.releaseProgress(slot, now)
            if (sent) radius *= 1f + RIPPLE_GROW * p
            ringAlpha *= 1f - p
            markAlpha *= 1f - p
        }
        ring(canvas, x, y, radius, tint, ringAlpha)
        crosshair(canvas, x, y, unit, tint, markAlpha)
        if (!sent) slash(canvas, x, y, PEN_CROSS_END_DP * unit * 1.4f, tint, markAlpha)
    }

    /** The mark of a finger in the chosen style. */
    private fun mark(canvas: Canvas, x: Float, y: Float, radius: Float, tint: Int, alpha: Float) {
        if (style == STYLE_DOT) dot(canvas, x, y, radius * DOT_RATIO, tint, alpha) else ring(canvas, x, y, radius, tint, alpha)
    }

    private fun ring(canvas: Canvas, x: Float, y: Float, radius: Float, tint: Int, alpha: Float) {
        if (alpha <= 0f) return
        val width = STROKE_DP * density
        shadowPaint.strokeWidth = width + SHADOW_EXTRA_DP * density
        shadowPaint.alpha = to255(alpha * shadowStrength)
        canvas.drawCircle(x, y, radius, shadowPaint)
        strokePaint.color = tint
        strokePaint.alpha = to255(alpha)
        strokePaint.strokeWidth = width
        canvas.drawCircle(x, y, radius, strokePaint)
    }

    private fun dot(canvas: Canvas, x: Float, y: Float, radius: Float, tint: Int, alpha: Float) {
        if (alpha <= 0f) return
        shadowPaint.strokeWidth = SHADOW_EXTRA_DP * density
        shadowPaint.alpha = to255(alpha * shadowStrength)
        canvas.drawCircle(x, y, radius, shadowPaint)
        fillPaint.color = tint
        fillPaint.alpha = to255(alpha)
        canvas.drawCircle(x, y, radius, fillPaint)
    }

    private fun line(canvas: Canvas, x1: Float, y1: Float, x2: Float, y2: Float, tint: Int, alpha: Float) {
        if (alpha <= 0f) return
        val width = STROKE_DP * density * 0.8f
        shadowPaint.strokeWidth = width + SHADOW_EXTRA_DP * density
        shadowPaint.alpha = to255(alpha * shadowStrength)
        canvas.drawLine(x1, y1, x2, y2, shadowPaint)
        strokePaint.color = tint
        strokePaint.alpha = to255(alpha)
        strokePaint.strokeWidth = width
        canvas.drawLine(x1, y1, x2, y2, strokePaint)
    }

    /** Four short arms around the tip and a dot on it. */
    private fun crosshair(canvas: Canvas, x: Float, y: Float, unit: Float, tint: Int, alpha: Float) {
        val start = PEN_CROSS_START_DP * unit
        val end = PEN_CROSS_END_DP * unit
        line(canvas, x - end, y, x - start, y, tint, alpha)
        line(canvas, x + start, y, x + end, y, tint, alpha)
        line(canvas, x, y - end, x, y - start, tint, alpha)
        line(canvas, x, y + start, x, y + end, tint, alpha)
        dot(canvas, x, y, PEN_TIP_DP * unit, tint, alpha)
    }

    /** A stroke through the mark: this input is not going to the PC. */
    private fun slash(canvas: Canvas, x: Float, y: Float, radius: Float, tint: Int, alpha: Float) {
        val reach = radius * SLASH_REACH
        line(canvas, x - reach, y + reach, x + reach, y - reach, tint, alpha)
    }

    private fun to255(alpha: Float): Int = (alpha * 255f).toInt().coerceIn(0, 255)

    // endregion

    // region never an input target

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean = false

    override fun onHoverEvent(event: MotionEvent): Boolean = false

    override fun onGenericMotionEvent(event: MotionEvent): Boolean = false

    // endregion

    companion object {
        const val KEY_ENABLED = "touch_feedback"
        const val KEY_STYLE = "touch_feedback_style"
        const val KEY_SIZE = "touch_feedback_size"
        const val KEY_OPACITY = "touch_feedback_opacity"
        const val KEY_COLOR = "touch_feedback_color"
        const val KEY_PEN = "touch_feedback_pen"
        const val KEY_UNSENT_ONLY = "touch_feedback_unsent_only"

        private const val STYLE_RING = 0
        private const val STYLE_DOT = 1
        private const val STYLE_RIPPLE = 2

        // Fixed colours rather than theme colours: the marks sit on the PC's picture.
        private const val COLOR_GOLD = 0xFFE0B354.toInt()
        private const val COLOR_WHITE = 0xFFFFFFFF.toInt()
        private const val COLOR_MUTED = 0xFFA6A6A6.toInt()
        private const val COLOR_BUTTON = 0xFF5C9DFF.toInt()
        private const val COLOR_ERASER = 0xFFFF7A66.toInt()
        private const val COLOR_SHADOW = 0xFF000000.toInt()

        private const val SHADOW_NORMAL = 0.35f
        private const val SHADOW_CONTRAST = 1f
        private const val MUTED_ALPHA = 0.7f
        private const val HOVER_ALPHA = 0.45f

        private const val RIPPLE_MS = TouchFeedbackTracker.DEFAULT_RELEASE_MS
        private const val STATIC_HOLD_MS = 150L
        private const val RIPPLE_START = 0.6f
        private const val RIPPLE_GROW = 0.6f

        private const val FINGER_RADIUS_DP = 22f

        /** The long-press ring sits outside the finger mark. */
        private const val HOLD_RADIUS = 1.45f
        private const val DOT_RATIO = 0.45f

        /** The dot in a finger mark that holds a mouse button, and the drag lock's padlock. */
        private const val HELD_DOT_RATIO = 0.3f
        private const val LOCK_BODY_W_DP = 16f
        private const val LOCK_BODY_H_DP = 12f
        private const val LOCK_SHACKLE_DP = 5f
        private const val STROKE_DP = 2.5f
        private const val SHADOW_EXTRA_DP = 2f
        private const val SLASH_REACH = 0.7f
        private const val PEN_RING_MIN_DP = 7f
        private const val PEN_RING_RANGE_DP = 15f
        private const val PEN_ALPHA_MIN = 0.4f
        private const val PEN_CROSS_START_DP = 3f
        private const val PEN_CROSS_END_DP = 9f
        private const val PEN_TIP_DP = 1.5f
        private const val PEN_HOVER_DP = 3f

        private const val SIDE_BUTTONS =
            MotionEvent.BUTTON_STYLUS_PRIMARY or MotionEvent.BUTTON_STYLUS_SECONDARY or MotionEvent.BUTTON_SECONDARY
    }
}
