package com.supermarsx.uberdisplay.input.touchpad

import android.annotation.SuppressLint
import android.content.Context
import android.content.SharedPreferences
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.os.SystemClock
import android.util.AttributeSet
import android.view.Choreographer
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import androidx.preference.PreferenceManager
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.Macro
import com.supermarsx.uberdisplay.input.MacroRepository
import com.supermarsx.uberdisplay.input.gestures.GestureAction
import com.supermarsx.uberdisplay.input.gestures.GestureDispatcher
import com.supermarsx.uberdisplay.input.gestures.GestureSettings
import com.supermarsx.uberdisplay.input.gestures.PrefsGestureReader
import com.supermarsx.uberdisplay.input.PenButtonBits
import com.supermarsx.uberdisplay.input.PenButtonMap
import com.supermarsx.uberdisplay.input.PenHold
import com.supermarsx.uberdisplay.input.RemoteKeys
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.transport.HostLink
import com.supermarsx.uberdisplay.transport.HostSession
import com.supermarsx.uberdisplay.transport.TransportOutbox
import com.supermarsx.uberdisplay.transport.TransportStatus

/** Whether the connected PC takes `MouseEvent`, and the way packets go out to it. */
object TouchpadLink {
    /** True once the PC has said what it supports. */
    fun known(): Boolean = HostSession.hostCapFlags != null

    fun supported(): Boolean = ((HostSession.hostCapFlags ?: 0) and DeviceProtocol.CAP_FLAG_MOUSE) != 0

    /** True while a PC that accepts `MouseEvent` is connected. */
    fun ready(): Boolean = TransportStatus.tcpActive && supported()

    /** True while packets wait to be written: motion is held back instead of piling up. */
    fun backedUp(): Boolean = TransportOutbox.tcpQueue.size() > MAX_WAITING

    fun send(packet: Packet.MouseEvent) = HostLink.send(packet)

    private const val MAX_WAITING = 8
}

/**
 * The Touchpad surface: a dark, mostly empty view that feeds touches and the pen to
 * [TouchpadEngine] and sends what comes out. Motion and wheel go out once per display frame
 * through [MouseCoalescer]; nothing runs while the surface is not in use.
 */
class TouchpadView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : View(context, attrs), TouchpadEngine.Output, Choreographer.FrameCallback {
    private val density = resources.displayMetrics.density
    private val prefs: SharedPreferences = PreferenceManager.getDefaultSharedPreferences(context)
    private val engine = TouchpadEngine(this)
    private val coalescer = MouseCoalescer()
    private val points = ArrayList<TouchpadEngine.Point>(10)

    // Fingers on the pad itself go to the shared gesture recogniser; the strips and the pen stay
    // with the engine. The two hold buttons of their own, sent together.
    private val gestures = TouchpadGestures(object : TouchpadGestures.Output {
        override fun move(dx: Float, dy: Float) = this@TouchpadView.move(dx, dy)

        override fun scroll(v: Float, h: Float, precise: Boolean) = this@TouchpadView.scroll(v, h, precise)

        override fun buttons(mask: Int) {
            gestureButtons = mask
            sendButtons()
        }

        override fun zoom(active: Boolean) = this@TouchpadView.zoom(active)

        override fun keys(text: String) {
            Macro.run(text)
        }

        override fun macro(label: String) {
            MacroRepository(context).load().firstOrNull { it.label == label }?.let { Macro.run(it.keys) }
        }

        override fun local(action: GestureAction) {
            onLocalAction?.invoke(action)
        }

        override fun click() = this@TouchpadView.click()

        override fun drag(state: GestureDispatcher.Drag) = invalidate()
    })
    private val padPoints = ArrayList<TouchpadEngine.Point>(10)

    /** Pointers on the pad that the gesture recogniser has. */
    private val padFingers = HashSet<Int>()
    private var gestureSettings: GestureSettings? = null
    private var engineButtons = 0
    private var gestureButtons = 0
    private val gestureTimer = Runnable {
        gestures.tick(SystemClock.uptimeMillis())
        scheduleGestures()
        schedule()
    }

    /**
     * Gestures set to show the keyboard, open the session menu or switch touch or pen input:
     * for the screen that shows the pad to do. Nothing happens without one.
     */
    var onLocalAction: ((GestureAction) -> Unit)? = null

    private var haptics = true
    private var strip = PadLayout.Strip.HIDDEN
    private var scrollStrip = false
    private var edgeScroll = false
    private var leftHanded = false
    private var penHold = PenHold.BARREL

    // The pad's region and look (Touchpad layout and appearance settings).
    private var stripSize = STRIP_DP
    private var scrollWidth = SCROLL_STRIP_DP
    private var scrollSide = PadZones.ScrollSide.AUTO
    private var scrollShown = false
    private var outside = PadZones.Outside.NONE
    private var style = STYLE_MOTIF
    private var border = true
    private var cornerRadius = 18f
    private var scaleWithSize = false
    private var baseSpeed = 1f
    private var zones: PadZones? = null
    private var region: RectF? = null
    private val regionBox = RectF()

    /** Pointers that went down outside the pad and its strips: they do nothing. */
    private val ignored = HashSet<Int>()

    /** How solid the pad's ground is drawn, 0..1. Lines and labels stay as they are. */
    var surfaceOpacity = 1f
        set(value) {
            field = value.coerceIn(0f, 1f)
            invalidate()
        }

    /**
     * Over the Second screen: a touch that starts outside the pad is not taken, so it reaches
     * what lies underneath. On the Touchpad screen such a touch is taken and ignored.
     */
    var passThrough = false

    /**
     * Keyboard and touchpad: asked when a finger goes down on the pad, with the event time
     * and the contact size in dp. False ignores that finger until it lifts. A finger already
     * on the pad is never asked about again.
     */
    var touchGate: ((Long, Float) -> Boolean)? = null

    /** True for a key the keyboard beside the pad holds on the PC: the pad leaves it alone. */
    var keyHeldElsewhere: ((Int) -> Boolean)? = null

    /** Told the button mask each time the pad changes it. */
    var onButtons: ((Int) -> Unit)? = null

    /** False where the area around the pad is not the touchpad's to use (the overlay). */
    var usesOutside = true
        set(value) {
            field = value
            updateLayout()
            invalidate()
        }

    /** What the area around the pad is set to hold. */
    val outsideUse: PadZones.Outside get() = if (usesOutside) outside else PadZones.Outside.NONE

    /**
     * The part of this view that is the touchpad, in pixels; null for all of it. The button
     * and scroll strips are cut from it, or stand beside it when the settings say so.
     */
    fun setRegion(rect: RectF?) {
        region = rect?.let { RectF(it) }
        updateLayout()
        invalidate()
    }

    /** True when a touch that starts at ([x], [y]) (pixels) is for the pad or one of its strips. */
    fun accepts(x: Float, y: Float): Boolean {
        if (region == null) return true
        return zones?.zoneAt(x / density, y / density) != null
    }

    private var frameScheduled = false
    private var ctrlHeld = false
    private var penKey = 0

    /** Shown in the middle of the pad, for example when the PC cannot take touchpad input. */
    var notice: String? = null
        set(value) {
            if (field == value) return
            field = value
            invalidate()
        }

    // A pen that cannot hover never says that it left; assume so shortly after it lifts.
    private val penLeave = Runnable {
        engine.pen(SystemClock.uptimeMillis(), 0f, 0f, near = false, tip = false, side = false)
        setPenKey(0)
    }

    private val fill = Paint().apply { color = SURFACE }
    private val line = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = density
        color = MOTIF
    }
    private val pressed = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.FILL
        color = MOTIF
        alpha = 70
    }
    private val text = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = MOTIF
        textAlign = Paint.Align.CENTER
        textSize = 13f * resources.displayMetrics.scaledDensity
    }
    private val box = RectF()
    private val path = Path()

    init {
        isHapticFeedbackEnabled = true
        contentDescription = context.getString(R.string.touchpad_surface)
        applyPrefs()
    }

    /** Reads the Touchpad settings again. */
    fun applyPrefs() {
        engine.config = TouchpadConfig(
            speed = prefs.getInt("touchpad_speed", 100) / 100f,
            accel = PointerAccel.of(prefs.getString("touchpad_accel", "medium")),
            tapClick = prefs.getBoolean("touchpad_tap_click", true),
            twoFingerTap = prefs.getBoolean("touchpad_tap_two", true),
            threeFingerTap = prefs.getBoolean("touchpad_tap_three", true),
            tapDrag = prefs.getBoolean("touchpad_tap_drag", true),
            dragLock = prefs.getBoolean("touchpad_drag_lock", false),
            scroll = prefs.getBoolean("touchpad_scroll", true),
            scrollHorizontal = prefs.getBoolean("touchpad_scroll_horizontal", true),
            pinchZoom = prefs.getBoolean("touchpad_pinch_zoom", true),
            palmSize = prefs.getBoolean("touchpad_palm_size", true),
            palmPen = prefs.getBoolean("touchpad_palm_pen", true)
        )
        // The pad's fingers follow the Touch gestures settings, always as in Pointer mode; the
        // scroll strip and edge scrolling scroll as the gestures do.
        val shared = GestureSettings.loadPointer(PrefsGestureReader(prefs), mouse = true)
        gestureSettings = shared
        engine.config = engine.config.copy(
            naturalScroll = shared.bindings.naturalScroll,
            scrollSpeed = shared.bindings.scrollSpeed,
            inertiaMs = shared.bindings.inertiaMs
        )
        haptics = prefs.getBoolean("touchpad_haptics", true)
        strip = PadLayout.Strip.of(prefs.getString("touchpad_buttons", "hidden"))
        scrollStrip = prefs.getBoolean("touchpad_scroll_strip", false)
        edgeScroll = prefs.getBoolean("touchpad_edge_scroll", false)
        leftHanded = prefs.getBoolean("touchpad_left_handed", false)
        // What the pen's side button does while held is one setting for the whole app.
        penHold = PenButtonMap.hold(prefs.getString(PenButtonMap.KEY_HOLD, null))
        // Layout and appearance. The pointer speed read above is kept to scale it by pad size.
        baseSpeed = engine.config.speed
        stripSize = prefs.getInt("touchpad_buttons_size", STRIP_DP.toInt()).toFloat()
        scrollWidth = prefs.getInt("touchpad_scroll_width", SCROLL_STRIP_DP.toInt()).toFloat()
        scrollSide = PadZones.ScrollSide.of(prefs.getString("touchpad_scroll_side", "auto"))
        outside = PadZones.Outside.of(prefs.getString("touchpad_outside", "none"))
        style = prefs.getString("touchpad_style", STYLE_MOTIF) ?: STYLE_MOTIF
        border = prefs.getBoolean("touchpad_border", true)
        cornerRadius = prefs.getInt("touchpad_corner_radius", 18).coerceIn(0, 64).toFloat()
        scaleWithSize = prefs.getBoolean("touchpad_scale_with_size", false)
        updateLayout()
        invalidate()
    }

    private fun updateLayout() {
        val w = width / density
        val h = height / density
        val use = outsideUse
        val rect = region?.let {
            PadLayout.Rect(it.left / density, it.top / density, it.right / density, it.bottom / density)
        } ?: PadLayout.Rect(0f, 0f, w, h)
        // Choosing the scroll strip for the area beside the pad shows it.
        scrollShown = scrollStrip || use == PadZones.Outside.SCROLL
        val scrollEdge = when {
            scrollShown -> scrollWidth
            edgeScroll -> EDGE_DP
            else -> 0f
        }
        val computed = PadZones.compute(
            w, h, rect, strip, stripSize, scrollEdge, scrollSide.isLeft(leftHanded), leftHanded, use
        )
        zones = computed
        engine.layout = PadLayout(
            width = w,
            height = h,
            strip = strip,
            stripSize = stripSize,
            scrollEdge = scrollEdge,
            leftHanded = leftHanded,
            zones = computed
        )
        // Only the pointer's speed follows the pad's size, and only when asked to.
        val factor = PadGeometry.movementScale(scaleWithSize, w, h, rect.width, rect.height)
        engine.config = engine.config.copy(speed = baseSpeed * factor)
        gestures.pad = computed.pad
        gestureSettings?.let { gestures.apply(it, engine.config.palmSize, engine.config.palmMajorDp, baseSpeed * factor) }
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        updateLayout()
        // Swipes from the side edges are the touchpad's, not Android's back gesture.
        com.supermarsx.uberdisplay.input.gestures.SystemGestures.exclude(this)
    }

    /** Lets go of every button and key held on the PC; call when the screen stops. */
    fun release() {
        removeCallbacks(penLeave)
        removeCallbacks(gestureTimer)
        padFingers.clear()
        gestures.reset()
        engine.reset()
        setPenKey(0)
        coalescer.reset()
    }

    /** The PC went away: it has let go of everything itself, so only forget. */
    fun linkLost() {
        ctrlHeld = false
        penKey = 0
        removeCallbacks(gestureTimer)
        padFingers.clear()
        gestures.forget()
        gestureButtons = 0
        engine.reset()
        coalescer.reset()
    }

    // region input

    private fun isPen(event: MotionEvent, index: Int): Boolean {
        val tool = event.getToolType(index)
        return tool == MotionEvent.TOOL_TYPE_STYLUS || tool == MotionEvent.TOOL_TYPE_ERASER
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        val now = event.eventTime
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                val i = event.actionIndex
                if (event.actionMasked == MotionEvent.ACTION_DOWN) {
                    ignored.clear()
                    padFingers.clear()
                }
                if (!accepts(event.getX(i), event.getY(i))) {
                    // Beside the pad: nothing happens. Over the Second screen a first touch
                    // there is left for the picture underneath.
                    if (event.actionMasked == MotionEvent.ACTION_DOWN && passThrough) return false
                    ignored.add(event.getPointerId(i))
                    return true
                }
                if (isPen(event, i)) pen(event, i, tip = true) else {
                    if (touchGate?.invoke(now, event.getTouchMajor(i) / density) == false) {
                        ignored.add(event.getPointerId(i))
                        return true
                    }
                    val id = event.getPointerId(i)
                    val x = event.getX(i) / density
                    val y = event.getY(i) / density
                    val major = event.getTouchMajor(i) / density
                    when {
                        // The strips and the scroll edge are the engine's.
                        engine.layout.zoneAt(x, y) != PadLayout.Zone.PAD -> engine.down(now, id, x, y, major)
                        // The hand holding the pen rests on the pad.
                        engine.fingersBlocked(now) -> ignored.add(id)
                        else -> {
                            padFingers.add(id)
                            gestures.down(now, id, x, y, major)
                        }
                    }
                }
            }
            MotionEvent.ACTION_MOVE -> {
                points.clear()
                padPoints.clear()
                for (i in 0 until event.pointerCount) {
                    val id = event.getPointerId(i)
                    if (id in ignored) continue
                    if (isPen(event, i)) pen(event, i, tip = true) else {
                        val point = TouchpadEngine.Point(
                            id, event.getX(i) / density, event.getY(i) / density, event.getTouchMajor(i) / density
                        )
                        if (id in padFingers) padPoints.add(point) else points.add(point)
                    }
                }
                if (points.isNotEmpty()) engine.move(now, points)
                if (padPoints.isNotEmpty()) gestures.move(now, padPoints)
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP -> {
                val i = event.actionIndex
                val id = event.getPointerId(i)
                if (ignored.remove(id)) return true
                if (isPen(event, i)) {
                    pen(event, i, tip = false)
                    postDelayed(penLeave, PEN_LEAVE_MS)
                } else if (padFingers.remove(id)) {
                    gestures.up(now, id)
                } else {
                    engine.up(now, id)
                }
            }
            MotionEvent.ACTION_CANCEL -> {
                ignored.clear()
                padFingers.clear()
                gestures.cancel(now)
                engine.cancel(now)
                removeCallbacks(penLeave)
                penLeave.run()
            }
        }
        scheduleGestures()
        schedule()
        return true
    }

    /** Runs the gesture timers when they are due: a tap waiting for the next, a long press, a click's release. */
    private fun scheduleGestures() {
        removeCallbacks(gestureTimer)
        val at = gestures.deadline ?: return
        postDelayed(gestureTimer, (at - SystemClock.uptimeMillis()).coerceAtLeast(0L))
    }

    override fun onHoverEvent(event: MotionEvent): Boolean {
        if (!isPen(event, 0)) return super.onHoverEvent(event)
        if (!accepts(event.x, event.y)) {
            // The pen hovers beside the pad: for the touchpad it is away.
            removeCallbacks(penLeave)
            penLeave.run()
            schedule()
            return !passThrough
        }
        if (event.actionMasked == MotionEvent.ACTION_HOVER_EXIT) {
            removeCallbacks(penLeave)
            engine.pen(event.eventTime, 0f, 0f, near = false, tip = false, side = false)
            // The key stays down when the pen only left hovering to touch the glass.
            if (!PenButtonBits.side(event.buttonState)) setPenKey(0)
        } else {
            pen(event, 0, tip = false)
        }
        schedule()
        return true
    }

    private fun pen(event: MotionEvent, index: Int, tip: Boolean) {
        removeCallbacks(penLeave)
        // The hand holding the pen is on the glass: what the fingers on the pad were doing ends.
        if (engine.config.palmPen && padFingers.isNotEmpty()) {
            ignored.addAll(padFingers)
            padFingers.clear()
            gestures.cancel(event.eventTime)
        }
        val side = PenButtonBits.side(event.buttonState)
        engine.pen(
            event.eventTime, event.getX(index) / density, event.getY(index) / density,
            near = true, tip = tip, side = side && penHold == PenHold.BARREL
        )
        setPenKey(if (side && penHold.isKey) penHold.keyCode else 0)
    }

    /** Holds the key assigned to the pen's side button on the PC while the button is down. */
    private fun setPenKey(code: Int) {
        if (code == penKey) return
        if (penKey != 0 && keyHeldElsewhere?.invoke(penKey) != true) RemoteKeys.send(penKey, false)
        penKey = if (code != 0 && keyHeldElsewhere?.invoke(code) != true && RemoteKeys.send(code, true)) code else 0
    }

    // endregion

    // region output

    override fun move(dx: Float, dy: Float) = coalescer.addMotion(dx, dy)

    override fun scroll(v: Float, h: Float, precise: Boolean) = coalescer.addScroll(v, h, precise)

    override fun buttons(mask: Int) {
        engineButtons = mask
        sendButtons()
    }

    /** The buttons of the strips and the pen and those of the gestures, as one state. */
    private fun sendButtons() {
        val mask = engineButtons or gestureButtons
        val packet = coalescer.setButtons(mask)
        if (packet != null && TouchpadLink.ready()) TouchpadLink.send(packet)
        onButtons?.invoke(mask)
        invalidate()
    }

    override fun click() {
        // The Vibrate on click setting is read there, with the shared strength and duration.
        com.supermarsx.uberdisplay.feedback.KeyFeedback.perform(
            context, com.supermarsx.uberdisplay.feedback.FeedbackEvent.TOUCHPAD_CLICK
        )
    }

    override fun zoom(active: Boolean) {
        // What was collected before belongs on the other side of the Ctrl key.
        if (TouchpadLink.ready()) coalescer.flush()?.let(TouchpadLink::send) else coalescer.clear()
        if (active) {
            // A Ctrl the keyboard already holds does the same; it is not pressed or let go here.
            ctrlHeld = TouchpadLink.ready() && keyHeldElsewhere?.invoke(KeyEvent.KEYCODE_CTRL_LEFT) != true &&
                RemoteKeys.send(KeyEvent.KEYCODE_CTRL_LEFT, true)
        } else if (ctrlHeld) {
            ctrlHeld = false
            if (keyHeldElsewhere?.invoke(KeyEvent.KEYCODE_CTRL_LEFT) != true) RemoteKeys.send(KeyEvent.KEYCODE_CTRL_LEFT, false)
        }
    }

    override fun swipe(fingers: Int, direction: TouchpadEngine.Direction) {
        val action = prefs.getString(
            TouchpadActions.prefKey(fingers, direction), TouchpadActions.default(fingers, direction)
        )
        val keys = TouchpadActions.keys(action) { prefs.getString(it, "") }
        if (keys.isNotEmpty() && Macro.run(keys)) click()
    }

    private fun schedule() {
        if (frameScheduled || !isAttachedToWindow) return
        frameScheduled = true
        Choreographer.getInstance().postFrameCallback(this)
    }

    override fun doFrame(frameTimeNanos: Long) {
        frameScheduled = false
        val now = SystemClock.uptimeMillis()
        engine.tick(now)
        gestures.tick(now)
        if (!TouchpadLink.ready()) {
            // Nothing is kept for a PC that is not there or cannot take it.
            coalescer.clear()
        } else if (!TouchpadLink.backedUp()) {
            coalescer.frame(frameTimeNanos)?.let(TouchpadLink::send)
        }
        if (engine.busy || gestures.busy || coalescer.pending) schedule()
    }

    override fun onDetachedFromWindow() {
        super.onDetachedFromWindow()
        removeCallbacks(gestureTimer)
        Choreographer.getInstance().removeFrameCallback(this)
        frameScheduled = false
        release()
    }

    // endregion

    // region drawing

    override fun onDraw(canvas: Canvas) {
        val layout = zones ?: return
        val pad = layout.pad
        val whole = region == null
        val inset = (if (whole) 10f else 2f) * density
        val radius = cornerRadius * density
        val outlineOnly = style == STYLE_OUTLINE

        // The ground: the whole view, or the pad's region and the strips standing beside it.
        if (!outlineOnly) {
            fill.alpha = (255f * surfaceOpacity).toInt()
            val area = region
            if (area == null) {
                canvas.drawRect(0f, 0f, width.toFloat(), height.toFloat(), fill)
            } else {
                canvas.drawRoundRect(area, radius, radius, fill)
                if (layout.buttonsOutside) {
                    for ((_, rect) in layout.buttons) {
                        box.set(rect.left * density, rect.top * density, rect.right * density, rect.bottom * density)
                        canvas.drawRoundRect(box, radius / 2f, radius / 2f, fill)
                    }
                }
                if (layout.scrollOutside) {
                    layout.scroll?.let { zone ->
                        box.set(zone.left * density, zone.top * density, zone.right * density, zone.bottom * density)
                        canvas.drawRoundRect(box, radius / 2f, radius / 2f, fill)
                    }
                }
            }
        }

        // The pad: one thin rounded outline, and the motif or grid the style asks for.
        regionBox.set(
            pad.left * density + inset, pad.top * density + inset, pad.right * density - inset, pad.bottom * density - inset
        )
        if (border || outlineOnly) {
            line.alpha = if (outlineOnly) 110 else 46
            canvas.drawRoundRect(regionBox, radius, radius, line)
        }
        val cx = regionBox.centerX()
        val cy = regionBox.centerY()
        val padWidth = regionBox.width()
        val unit = minOf(regionBox.width(), regionBox.height()) / 10f
        if (style == STYLE_MOTIF) {
            for ((index, alpha) in intArrayOf(40, 28, 16).withIndex()) {
                line.alpha = alpha
                canvas.drawCircle(cx, cy, unit * (index + 1), line)
            }
        } else if (style == STYLE_GRID) {
            val step = GRID_DP * density
            line.alpha = 22
            canvas.save()
            path.rewind()
            path.addRoundRect(regionBox, radius, radius, Path.Direction.CW)
            canvas.clipPath(path)
            var x = cx - step * kotlin.math.floor((cx - regionBox.left) / step)
            while (x < regionBox.right) {
                if (x > regionBox.left) canvas.drawLine(x, regionBox.top, x, regionBox.bottom, line)
                x += step
            }
            var y = cy - step * kotlin.math.floor((cy - regionBox.top) / step)
            while (y < regionBox.bottom) {
                if (y > regionBox.top) canvas.drawLine(regionBox.left, y, regionBox.right, y, line)
                y += step
            }
            canvas.restore()
        }

        if (scrollShown) {
            layout.scroll?.let { zone ->
                line.alpha = 46
                val x = (zone.left + zone.right) / 2f * density
                val top = zone.top * density + inset * 2.5f
                val bottom = zone.bottom * density - inset * 2.5f
                canvas.drawLine(x, top, x, bottom, line)
                val arrow = 6f * density
                path.rewind()
                path.moveTo(x - arrow, top + arrow)
                path.lineTo(x, top)
                path.lineTo(x + arrow, top + arrow)
                path.moveTo(x - arrow, bottom - arrow)
                path.lineTo(x, bottom)
                path.lineTo(x + arrow, bottom - arrow)
                canvas.drawPath(path, line)
            }
        }

        val held = engine.buttons or gestures.buttons
        // Drag lock: a padlock in the pad's top corner while the button stays held with no finger down.
        if (gestures.dragLatched) {
            val size = 8f * density
            val lx = regionBox.right - inset - size * 2f
            val ly = regionBox.top + inset + size * 2f
            box.set(lx - size, ly, lx + size, ly + size * 1.4f)
            canvas.drawRoundRect(box, size / 4f, size / 4f, pressed)
            line.alpha = 200
            canvas.drawRoundRect(box, size / 4f, size / 4f, line)
            box.set(lx - size * 0.6f, ly - size * 0.9f, lx + size * 0.6f, ly + size * 0.6f)
            canvas.drawArc(box, 180f, 180f, false, line)
        }
        val gap = 5f * density
        for ((zone, rect) in layout.buttons) {
            box.set(
                rect.left * density + gap, rect.top * density + gap,
                rect.right * density - gap, rect.bottom * density - gap
            )
            if (held and zone.button != 0) canvas.drawRoundRect(box, radius / 2f, radius / 2f, pressed)
            line.alpha = 70
            canvas.drawRoundRect(box, radius / 2f, radius / 2f, line)
            text.alpha = 130
            val label = when (zone) {
                PadLayout.Zone.LEFT -> R.string.touchpad_button_left
                PadLayout.Zone.MIDDLE -> R.string.touchpad_button_middle
                else -> R.string.touchpad_button_right
            }
            canvas.drawText(
                context.getString(label), box.centerX(), box.centerY() - (text.ascent() + text.descent()) / 2f, text
            )
        }

        notice?.let { message ->
            text.alpha = 200
            var baseline = cy + unit * 3f + text.textSize * 2f
            // Break long text so it stays inside the pad on a narrow screen.
            for (row in wrap(message, padWidth * 0.9f)) {
                canvas.drawText(row, cx, baseline, text)
                baseline += text.textSize * 1.4f
            }
        }
    }

    private fun wrap(message: String, width: Float): List<String> {
        val rows = ArrayList<String>()
        var row = ""
        for (word in message.split(' ')) {
            val next = if (row.isEmpty()) word else "$row $word"
            if (row.isNotEmpty() && text.measureText(next) > width) {
                rows.add(row)
                row = word
            } else {
                row = next
            }
        }
        if (row.isNotEmpty()) rows.add(row)
        return rows
    }

    // endregion

    private companion object {
        /** Near black whatever the theme, so an OLED panel stays almost dark. */
        const val SURFACE = 0xFF09090B.toInt()
        const val MOTIF = 0xFFC9A45C.toInt()

        const val STRIP_DP = 76f
        const val SCROLL_STRIP_DP = 48f
        const val EDGE_DP = 24f
        const val PEN_LEAVE_MS = 200L

        /** `touchpad_style` values; "dark" draws the ground and nothing on it. */
        const val STYLE_MOTIF = "motif"
        const val STYLE_GRID = "grid"
        const val STYLE_OUTLINE = "outline"
        const val GRID_DP = 32f
    }
}
