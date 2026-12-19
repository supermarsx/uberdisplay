package com.supermarsx.uberdisplay.screentest

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapShader
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ColorSpace
import android.graphics.LinearGradient
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.Shader
import android.os.Build
import android.os.SystemClock
import android.util.AttributeSet
import android.view.Choreographer
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.screentest.PatternGeometry.Box
import com.supermarsx.uberdisplay.screentest.PatternGeometry.Insets
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * Paints the screen test's pictures edge to edge and takes its touches. Where things go
 * comes from [PatternGeometry]; what is measured is kept by [FramePacing], [TouchStats],
 * [TraceGrid] and [EdgeZones.Counts], which the activity reads for its readout.
 *
 * Test pictures use absolute colours (pure black, white, red and so on), not the app's.
 */
class ScreenTestView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : View(context, attrs) {
    private val density = resources.displayMetrics.density
    private val touchSlop = ViewConfiguration.get(context).scaledTouchSlop

    /** Whether the text drawn inside the picture is shown. Hidden so nothing covers the pixels being checked. */
    var showLabels: Boolean = true
        set(value) {
            if (field != value) {
                field = value
                invalidate()
            }
        }

    private fun drawLabel(canvas: Canvas, label: String, x: Float, y: Float, paint: Paint) {
        if (showLabels) canvas.drawText(label, x, y, paint)
    }

    var pattern: ScreenTestPattern = ScreenTestPattern.BLACK
        set(value) {
            if (field == value) return
            field = value
            patternChanged()
        }

    /** A tap on a picture that steps on a tap. */
    var onTap: (() -> Unit)? = null

    /** Any touch at all, before it is used; brings the controls back. */
    var onTouched: ((MotionEvent) -> Unit)? = null

    val pacing = FramePacing(GRAPH_FRAMES)
    val touch = TouchStats()
    val edges = EdgeZones.Counts()

    /** The gesture page: the Second screen's gesture recogniser, run on this view's touches. */
    val gestures = com.supermarsx.uberdisplay.input.gestures.GestureProbe(context)

    /** The trace grid for the current size; null before the first layout. */
    var trace: TraceGrid? = null
        private set

    /** Bars and cutouts, whether or not the bars are showing. */
    var safeInsets = Insets()
        set(value) {
            field = value
            invalidate()
        }

    /** Where the system keeps edge gestures for itself. */
    var gestureInsets = Insets()
        set(value) {
            field = value
            invalidate()
        }

    var cutouts: List<Rect> = emptyList()
        set(value) {
            field = value
            invalidate()
        }

    /** Frames drawn by the moving-bar test since it last started over. */
    var frameCount = 0L
        private set

    private var running = false
    private var scheduled = false
    private var motionStartNs = 0L
    private var motionNowNs = 0L
    private var sweepStartMs = 0L

    private val fill = Paint().apply { style = Paint.Style.FILL }
    private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.STROKE }
    private val text = Paint(Paint.ANTI_ALIAS_FLAG).apply { textSize = 14f * density }
    private val shaderPaint = Paint().apply { isFilterBitmap = false }

    private var gradients: List<Shader> = emptyList()
    private var ramps: List<List<PatternGeometry.Step>> = emptyList()
    private var checkerFine: Shader? = null
    private var checkerCoarse: Shader? = null
    private var stripesVertical: List<Shader> = emptyList()
    private var stripesHorizontal: List<Shader> = emptyList()
    private val intervals = LongArray(GRAPH_FRAMES)

    // Touch state for drawing.
    private var pointerCount = 0
    private val pointerIds = IntArray(MAX_POINTERS)
    private val pointerX = FloatArray(MAX_POINTERS)
    private val pointerY = FloatArray(MAX_POINTERS)
    private val trail = FloatArray(TRAIL_POINTS * 2)
    private var trailCount = 0
    private var edgeStart: EdgeZones.Edge? = null
    private var downX = 0f
    private var downY = 0f
    private var moved = false

    private val frameCallback = object : Choreographer.FrameCallback {
        override fun doFrame(frameTimeNanos: Long) {
            scheduled = false
            if (!animating()) return
            if (motionStartNs == 0L) motionStartNs = frameTimeNanos
            motionNowNs = frameTimeNanos
            pacing.frame(frameTimeNanos)
            frameCount++
            invalidate()
            schedule()
        }
    }

    // region lifecycle

    /** The screen is in front: animated tests run. */
    fun start() {
        running = true
        restartMotion(pacing.nominalHz)
        invalidate()
    }

    /** The screen left the front: nothing is animated or measured. */
    fun stop() {
        running = false
        Choreographer.getInstance().removeFrameCallback(frameCallback)
        scheduled = false
    }

    /**
     * Starts the moving-bar measurement over, counting missed refreshes against [nominalHz],
     * the rate the display reports now. Called when the display mode changes.
     */
    fun restartMotion(nominalHz: Double) {
        pacing.reset(nominalHz)
        frameCount = 0
        motionStartNs = 0
        motionNowNs = 0
        schedule()
    }

    fun clearTouch() {
        gestures.clear()
        touch.reset()
        trace?.clear()
        edges.clear()
        trailCount = 0
        pointerCount = 0
        invalidate()
    }

    private fun animating(): Boolean = running && pattern == ScreenTestPattern.MOTION

    private fun schedule() {
        if (scheduled || !animating()) return
        scheduled = true
        Choreographer.getInstance().postFrameCallback(frameCallback)
    }

    private fun patternChanged() {
        pointerCount = 0
        trailCount = 0
        edgeStart = null
        touch.contacts(0)
        touch.gestureEnded()
        gestures.clear()
        when (pattern) {
            ScreenTestPattern.MOTION -> restartMotion(pacing.nominalHz)
            ScreenTestPattern.DEAD_PIXEL_SWEEP -> sweepStartMs = SystemClock.uptimeMillis()
            ScreenTestPattern.TOUCH_GESTURES ->
                gestures.reload(androidx.preference.PreferenceManager.getDefaultSharedPreferences(context))
            else -> Unit
        }
        invalidate()
    }

    override fun onDetachedFromWindow() {
        stop()
        super.onDetachedFromWindow()
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        if (w <= 0 || h <= 0) return
        gradients = listOf(Color.WHITE, Color.RED, Color.GREEN, Color.BLUE).map {
            LinearGradient(0f, 0f, w.toFloat(), 0f, Color.BLACK, it, Shader.TileMode.CLAMP)
        }
        ramps = PatternGeometry.RAMP_STEPS.map { PatternGeometry.rampSteps(it, w) }
        checkerFine = checkerShader(1)
        checkerCoarse = checkerShader(2)
        stripesVertical = PatternGeometry.LINE_WIDTHS.map { stripeShader(it, vertical = true) }
        stripesHorizontal = PatternGeometry.LINE_WIDTHS.map { stripeShader(it, vertical = false) }
        trace = TraceGrid(w, h, (TRACE_CELL_DP * density).roundToInt())
    }

    private fun checkerShader(cell: Int): Shader {
        val size = cell * 2
        val bitmap = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888)
        for (y in 0 until size) {
            for (x in 0 until size) {
                bitmap.setPixel(x, y, if (PatternGeometry.checkerLit(x, y, cell)) Color.WHITE else Color.BLACK)
            }
        }
        return BitmapShader(bitmap, Shader.TileMode.REPEAT, Shader.TileMode.REPEAT)
    }

    private fun stripeShader(width: Int, vertical: Boolean): Shader {
        val length = width * 2
        val bitmap = Bitmap.createBitmap(if (vertical) length else 1, if (vertical) 1 else length, Bitmap.Config.ARGB_8888)
        for (at in 0 until length) {
            val colour = if (PatternGeometry.stripeLit(at, width)) Color.WHITE else Color.BLACK
            if (vertical) bitmap.setPixel(at, 0, colour) else bitmap.setPixel(0, at, colour)
        }
        return BitmapShader(bitmap, Shader.TileMode.REPEAT, Shader.TileMode.REPEAT)
    }

    // endregion

    // region drawing

    override fun onDraw(canvas: Canvas) {
        val w = width
        val h = height
        if (w <= 0 || h <= 0) return
        val solid = pattern.solid
        if (solid != null) {
            canvas.drawColor(solid)
            return
        }
        when (pattern) {
            ScreenTestPattern.GRADIENT -> drawGradient(canvas, w, h)
            ScreenTestPattern.BANDING -> drawBanding(canvas, w, h)
            ScreenTestPattern.PIXEL_GRID -> drawPixelGrid(canvas, w, h)
            ScreenTestPattern.CHECKERBOARD -> drawCheckerboard(canvas, w, h)
            ScreenTestPattern.SHARPNESS -> drawSharpness(canvas, w, h)
            ScreenTestPattern.GEOMETRY -> drawGeometry(canvas, w, h)
            ScreenTestPattern.DEAD_PIXEL_SWEEP -> drawSweep(canvas)
            ScreenTestPattern.CONTRAST -> drawContrast(canvas, w, h)
            ScreenTestPattern.HDR -> drawHdr(canvas, w, h)
            ScreenTestPattern.MOTION -> drawMotion(canvas, w, h)
            ScreenTestPattern.TOUCH_POINTS -> drawTouchPoints(canvas, w, h)
            ScreenTestPattern.TOUCH_TRACE -> drawTrace(canvas)
            ScreenTestPattern.TOUCH_EDGES -> drawEdges(canvas, w, h)
            ScreenTestPattern.TOUCH_GESTURES -> drawTouchPoints(canvas, w, h)
            // The decode test's video and the results text sit above a plain black field.
            else -> canvas.drawColor(Color.BLACK)
        }
    }

    private fun rect(canvas: Canvas, box: Box, colour: Int) {
        fill.color = colour
        canvas.drawRect(box.left.toFloat(), box.top.toFloat(), box.right.toFloat(), box.bottom.toFloat(), fill)
    }

    private fun grey(level: Int): Int = Color.rgb(level, level, level)

    private fun safe(w: Int, h: Int): Box = PatternGeometry.safeArea(w, h, safeInsets)

    private fun drawGradient(canvas: Canvas, w: Int, h: Int) {
        val bands = PatternGeometry.bands(Box(0, 0, w, h), gradients.size)
        for ((index, band) in bands.withIndex()) {
            shaderPaint.shader = gradients[index]
            canvas.drawRect(0f, band.top.toFloat(), w.toFloat(), band.bottom.toFloat(), shaderPaint)
        }
        shaderPaint.shader = null
    }

    private fun drawBanding(canvas: Canvas, w: Int, h: Int) {
        val bands = PatternGeometry.bands(Box(0, 0, w, h), ramps.size)
        for ((index, band) in bands.withIndex()) {
            for (step in ramps[index]) {
                rect(canvas, Box(step.start, band.top, step.end, band.bottom), grey(step.level))
            }
        }
    }

    private fun drawPixelGrid(canvas: Canvas, w: Int, h: Int) {
        canvas.drawColor(Color.BLACK)
        val spacing = max(8, (GRID_DP * density).roundToInt())
        fill.color = Color.WHITE
        for (x in PatternGeometry.gridLines(w, spacing)) {
            canvas.drawRect(x.toFloat(), 0f, x + 1f, h.toFloat(), fill)
        }
        for (y in PatternGeometry.gridLines(h, spacing)) {
            canvas.drawRect(0f, y.toFloat(), w.toFloat(), y + 1f, fill)
        }
    }

    private fun drawCheckerboard(canvas: Canvas, w: Int, h: Int) {
        // An even split keeps both halves on the same pixel phase.
        val middle = (w / 2) and 1.inv()
        shaderPaint.shader = checkerFine
        canvas.drawRect(0f, 0f, middle.toFloat(), h.toFloat(), shaderPaint)
        shaderPaint.shader = checkerCoarse
        canvas.drawRect(middle.toFloat(), 0f, w.toFloat(), h.toFloat(), shaderPaint)
        shaderPaint.shader = null
    }

    private fun drawSharpness(canvas: Canvas, w: Int, h: Int) {
        canvas.drawColor(Color.BLACK)
        val gap = (40 * density).roundToInt()
        val patches = PatternGeometry.patchGrid(safe(w, h), PatternGeometry.LINE_WIDTHS.size, 2, gap)
        if (patches.isEmpty()) return
        text.color = Color.WHITE
        text.textSize = 14f * density
        for ((index, patch) in patches.withIndex()) {
            val column = index % PatternGeometry.LINE_WIDTHS.size
            val vertical = index < PatternGeometry.LINE_WIDTHS.size
            shaderPaint.shader = (if (vertical) stripesVertical else stripesHorizontal)[column]
            canvas.drawRect(
                patch.left.toFloat(), patch.top.toFloat(), patch.right.toFloat(), patch.bottom.toFloat(), shaderPaint
            )
            drawLabel(canvas, 
                context.getString(R.string.screen_test_line_width, PatternGeometry.LINE_WIDTHS[column]),
                patch.left.toFloat(), patch.bottom + text.textSize * 1.4f, text
            )
        }
        shaderPaint.shader = null
    }

    private fun outline(canvas: Canvas, box: Box, colour: Int, thickness: Int) {
        if (box.empty) return
        rect(canvas, Box(box.left, box.top, box.right, box.top + thickness), colour)
        rect(canvas, Box(box.left, box.bottom - thickness, box.right, box.bottom), colour)
        rect(canvas, Box(box.left, box.top, box.left + thickness, box.bottom), colour)
        rect(canvas, Box(box.right - thickness, box.top, box.right, box.bottom), colour)
    }

    private fun drawGeometry(canvas: Canvas, w: Int, h: Int) {
        canvas.drawColor(Color.BLACK)
        val cx = w / 2
        val cy = h / 2
        val square = max(8, min(w, h) / 10)
        // Squares counted out from the centre: on an undistorted picture they are square.
        fill.color = grey(96)
        var offset = 0
        while (offset <= max(cx, cy)) {
            for (x in intArrayOf(cx - offset, cx + offset)) {
                if (x in 0 until w) canvas.drawRect(x.toFloat(), 0f, x + 1f, h.toFloat(), fill)
            }
            for (y in intArrayOf(cy - offset, cy + offset)) {
                if (y in 0 until h) canvas.drawRect(0f, y.toFloat(), w.toFloat(), y + 1f, fill)
            }
            offset += square
        }
        stroke.color = Color.WHITE
        stroke.strokeWidth = max(2f, density)
        canvas.drawCircle(cx.toFloat(), cy.toFloat(), min(w, h) * 0.45f, stroke)
        val corner = square.toFloat()
        for (x in floatArrayOf(corner, w - corner)) {
            for (y in floatArrayOf(corner, h - corner)) canvas.drawCircle(x, y, corner - stroke.strokeWidth, stroke)
        }
        // The outermost pixels of the panel.
        outline(canvas, Box(0, 0, w, h), Color.WHITE, 1)
        val thickness = max(2, density.roundToInt())
        if (!safeInsets.none) outline(canvas, safe(w, h), COLOUR_SAFE, thickness)
        if (!gestureInsets.none) outline(canvas, PatternGeometry.safeArea(w, h, gestureInsets), COLOUR_GESTURE, thickness)
        for (cutout in cutouts) {
            outline(canvas, Box(cutout.left, cutout.top, cutout.right, cutout.bottom), COLOUR_CUTOUT, thickness)
        }
    }

    private fun drawSweep(canvas: Canvas) {
        val elapsed = SystemClock.uptimeMillis() - sweepStartMs
        canvas.drawColor(SWEEP[PatternGeometry.sweepIndex(elapsed, SWEEP_DWELL_MS, SWEEP.size)])
        if (running) postInvalidateDelayed(SWEEP_DWELL_MS - elapsed % SWEEP_DWELL_MS + 1)
    }

    private fun drawContrast(canvas: Canvas, w: Int, h: Int) {
        val area = safe(w, h)
        val middle = area.left + area.width / 2
        rect(canvas, Box(0, 0, middle, h), Color.BLACK)
        rect(canvas, Box(middle, 0, w, h), Color.WHITE)
        val gap = (32 * density).roundToInt()
        text.textSize = 12f * density
        text.color = grey(128)
        val halves = listOf(
            Box(area.left, area.top, middle, area.bottom) to PatternGeometry.NEAR_BLACK,
            Box(middle, area.top, area.right, area.bottom) to PatternGeometry.NEAR_WHITE
        )
        for ((half, levels) in halves) {
            val patches = PatternGeometry.patchGrid(half, 4, 2, gap)
            for ((index, patch) in patches.withIndex()) {
                val level = levels.getOrNull(index) ?: continue
                rect(canvas, patch, grey(level))
                drawLabel(canvas, level.toString(), patch.left.toFloat(), patch.bottom + text.textSize * 1.3f, text)
            }
        }
    }

    private fun drawHdr(canvas: Canvas, w: Int, h: Int) {
        canvas.drawColor(Color.BLACK)
        // Colours brighter than white can only be asked for from Android 10.
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return
        val area = safe(w, h)
        val row = Box(area.left, area.top + area.height / 4, area.right, area.bottom - area.height / 4)
        val patches = PatternGeometry.patchGrid(row, HDR_TIMES.size, 1, (24 * density).roundToInt())
        val space = ColorSpace.get(ColorSpace.Named.LINEAR_EXTENDED_SRGB)
        text.textSize = 14f * density
        for ((index, patch) in patches.withIndex()) {
            val times = HDR_TIMES[index]
            // Linear light: 2 is twice the light of white, on a display that can show it.
            fill.setColor(Color.pack(times, times, times, 1f, space))
            canvas.drawRect(patch.left.toFloat(), patch.top.toFloat(), patch.right.toFloat(), patch.bottom.toFloat(), fill)
            text.color = Color.WHITE
            drawLabel(canvas, 
                context.getString(R.string.screen_test_hdr_patch, formatTimes(times)),
                patch.left.toFloat(), patch.bottom + text.textSize * 1.4f, text
            )
        }
        fill.color = Color.BLACK
    }

    private fun formatTimes(times: Float): String =
        if (times == times.toInt().toFloat()) times.toInt().toString() else times.toString()

    private fun drawMotion(canvas: Canvas, w: Int, h: Int) {
        canvas.drawColor(Color.BLACK)
        val area = safe(w, h)
        // The bar: full width of the panel, in the upper third.
        val barWidth = max(8, w / 40)
        val barTop = area.top + area.height / 12
        val barBottom = area.top + area.height / 3
        val left = PatternGeometry.barLeft(motionNowNs - motionStartNs, w, barWidth, BAR_CROSSING_MS)
        rect(canvas, Box(left, barTop, left + barWidth, barBottom), Color.WHITE)

        text.color = Color.WHITE
        text.textSize = 40f * density
        val counterBase = barBottom + text.textSize * 1.3f
        drawLabel(canvas, context.getString(R.string.screen_test_frame, frameCount), area.left + 16 * density, counterBase, text)

        // The graph: one column per frame, as tall as the frame took.
        val graphTop = (counterBase + 24 * density).toInt()
        val graphBottom = area.bottom - (72 * density).toInt()
        val graphLeft = area.left + (16 * density).toInt()
        val graphRight = area.right - (16 * density).toInt()
        val graphHeight = graphBottom - graphTop
        if (graphHeight < 24 * density || graphRight <= graphLeft) return
        val periodNs = if (pacing.nominalHz > 0) 1e9 / pacing.nominalHz else 0.0
        val fullNs = if (periodNs > 0) periodNs * GRAPH_PERIODS else 50e6
        fill.color = grey(64)
        if (periodNs > 0) {
            for (line in 1 until GRAPH_PERIODS) {
                val y = graphBottom - (graphHeight * line / GRAPH_PERIODS.toFloat())
                canvas.drawRect(graphLeft.toFloat(), y, graphRight.toFloat(), y + 1f, fill)
            }
        }
        canvas.drawRect(graphLeft.toFloat(), graphBottom.toFloat(), graphRight.toFloat(), graphBottom + 1f, fill)
        val count = pacing.recent(intervals)
        val column = (graphRight - graphLeft) / GRAPH_FRAMES.toFloat()
        val periodLong = periodNs.toLong()
        for (index in 0 until count) {
            val interval = intervals[index]
            val height = (min(1.0, interval / fullNs) * graphHeight).toFloat()
            fill.color = if (FramePacing.missed(interval, periodLong) > 0) COLOUR_CUTOUT else COLOUR_SAFE
            val x = graphLeft + index * column
            canvas.drawRect(x, graphBottom - height, x + max(1f, column), graphBottom.toFloat(), fill)
        }
    }

    private fun drawTouchPoints(canvas: Canvas, w: Int, h: Int) {
        canvas.drawColor(Color.BLACK)
        text.textSize = 16f * density
        stroke.strokeWidth = max(2f, 2 * density)
        val radius = 30 * density
        for (index in 0 until pointerCount) {
            val colour = POINTER_COLOURS[pointerIds[index] % POINTER_COLOURS.size]
            val x = pointerX[index]
            val y = pointerY[index]
            fill.color = grey(72)
            canvas.drawRect(x, 0f, x + 1f, h.toFloat(), fill)
            canvas.drawRect(0f, y, w.toFloat(), y + 1f, fill)
            stroke.color = colour
            canvas.drawCircle(x, y, radius, stroke)
            text.color = colour
            drawLabel(canvas, 
                context.getString(R.string.screen_test_contact, pointerIds[index]),
                x + radius, y - radius, text
            )
        }
    }

    private fun drawTrace(canvas: Canvas) {
        canvas.drawColor(Color.BLACK)
        val grid = trace ?: return
        val cell = grid.cell
        for (row in 0 until grid.rows) {
            for (column in 0 until grid.columns) {
                if (!grid.isMarked(column, row)) continue
                rect(canvas, Box(column * cell, row * cell, (column + 1) * cell, (row + 1) * cell), COLOUR_TRACE)
            }
        }
        fill.color = grey(56)
        for (column in 0..grid.columns) {
            val x = (column * cell).toFloat()
            canvas.drawRect(x, 0f, x + 1f, height.toFloat(), fill)
        }
        for (row in 0..grid.rows) {
            val y = (row * cell).toFloat()
            canvas.drawRect(0f, y, width.toFloat(), y + 1f, fill)
        }
    }

    private fun edgeBand(): Int = (EDGE_BAND_DP * density).roundToInt()

    private fun drawEdges(canvas: Canvas, w: Int, h: Int) {
        canvas.drawColor(Color.BLACK)
        val band = edgeBand()
        // The band a touch must start in to count as an edge touch.
        outline(canvas, Box(0, 0, w, h), grey(48), band)
        val thickness = max(2, density.roundToInt())
        if (!gestureInsets.none) outline(canvas, PatternGeometry.safeArea(w, h, gestureInsets), COLOUR_GESTURE, thickness)
        text.textSize = 14f * density
        text.color = Color.WHITE
        val inset = band + 12 * density
        for (edge in EdgeZones.Edge.values()) {
            val label = context.getString(
                R.string.screen_test_edge_counts, edges.startedAt(edge), edges.takenAt(edge)
            )
            val labelWidth = text.measureText(label)
            when (edge) {
                EdgeZones.Edge.LEFT -> drawLabel(canvas, label, inset, h / 2f, text)
                EdgeZones.Edge.RIGHT -> drawLabel(canvas, label, w - inset - labelWidth, h / 2f + text.textSize * 2, text)
                EdgeZones.Edge.TOP -> drawLabel(canvas, label, (w - labelWidth) / 2f, inset + text.textSize, text)
                EdgeZones.Edge.BOTTOM -> drawLabel(canvas, label, (w - labelWidth) / 2f, h - inset, text)
            }
        }
        stroke.color = Color.WHITE
        stroke.strokeWidth = max(2f, 2 * density)
        for (index in 1 until trailCount) {
            canvas.drawLine(
                trail[(index - 1) * 2], trail[(index - 1) * 2 + 1], trail[index * 2], trail[index * 2 + 1], stroke
            )
        }
    }

    // endregion

    // region touch

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        onTouched?.invoke(event)
        if (pattern.tapSteps) {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    downX = event.x
                    downY = event.y
                    moved = false
                }
                MotionEvent.ACTION_MOVE ->
                    if (abs(event.x - downX) > touchSlop || abs(event.y - downY) > touchSlop) moved = true
                MotionEvent.ACTION_POINTER_DOWN, MotionEvent.ACTION_CANCEL -> moved = true
                MotionEvent.ACTION_UP -> if (!moved) performClick()
            }
            return true
        }
        track(event)
        return true
    }

    override fun performClick(): Boolean {
        super.performClick()
        onTap?.invoke()
        return true
    }

    private fun track(event: MotionEvent) {
        if (pattern == ScreenTestPattern.TOUCH_GESTURES) gestures.feed(event, width, height)
        val grid = if (pattern == ScreenTestPattern.TOUCH_TRACE) trace else null
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                // Samples as the touch panel reports them, not gathered up once per frame.
                requestUnbufferedDispatch(event)
                touch.contacts(1)
                trailCount = 0
                addTrail(event.x, event.y)
                edgeStart = if (pattern == ScreenTestPattern.TOUCH_EDGES) {
                    EdgeZones.edgeAt(event.x, event.y, width, height, edgeBand())?.also { edges.started(it) }
                } else {
                    null
                }
                grid?.mark(event.x, event.y)
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                touch.contacts(event.pointerCount)
                grid?.mark(event.getX(event.actionIndex), event.getY(event.actionIndex))
            }
            MotionEvent.ACTION_MOVE -> {
                for (past in 0 until event.historySize) {
                    touch.sample(event.getHistoricalEventTime(past))
                    if (grid != null) {
                        for (pointer in 0 until event.pointerCount) {
                            grid.mark(event.getHistoricalX(pointer, past), event.getHistoricalY(pointer, past))
                        }
                    }
                }
                touch.sample(event.eventTime)
                if (grid != null) {
                    for (pointer in 0 until event.pointerCount) grid.mark(event.getX(pointer), event.getY(pointer))
                }
                addTrail(event.x, event.y)
            }
            MotionEvent.ACTION_POINTER_UP -> touch.contacts(event.pointerCount - 1)
            MotionEvent.ACTION_UP -> {
                touch.contacts(0)
                touch.gestureEnded()
                edgeStart = null
            }
            MotionEvent.ACTION_CANCEL -> {
                // The system took the touch for a gesture of its own.
                edgeStart?.let { edges.taken(it) }
                edgeStart = null
                touch.contacts(0)
                touch.gestureEnded()
            }
        }
        copyPointers(event)
        invalidate()
    }

    private fun copyPointers(event: MotionEvent) {
        val action = event.actionMasked
        if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) {
            pointerCount = 0
            return
        }
        val lifted = if (action == MotionEvent.ACTION_POINTER_UP) event.actionIndex else -1
        var count = 0
        for (pointer in 0 until event.pointerCount) {
            if (pointer == lifted || count >= MAX_POINTERS) continue
            pointerIds[count] = event.getPointerId(pointer)
            pointerX[count] = event.getX(pointer)
            pointerY[count] = event.getY(pointer)
            count++
        }
        pointerCount = count
    }

    private fun addTrail(x: Float, y: Float) {
        if (trailCount >= TRAIL_POINTS) {
            // Full: drop the older half and carry on.
            val keep = TRAIL_POINTS / 2
            System.arraycopy(trail, (trailCount - keep) * 2, trail, 0, keep * 2)
            trailCount = keep
        }
        trail[trailCount * 2] = x
        trail[trailCount * 2 + 1] = y
        trailCount++
    }

    // endregion

    companion object {
        /** Frames the pacing graph and the percentiles cover. */
        const val GRAPH_FRAMES = 600

        /** The graph is this many refresh periods tall. */
        private const val GRAPH_PERIODS = 4
        private const val BAR_CROSSING_MS = 2_000L
        private const val SWEEP_DWELL_MS = 2_000L
        private const val GRID_DP = 16
        private const val TRACE_CELL_DP = 40
        private const val EDGE_BAND_DP = 24
        private const val MAX_POINTERS = 20
        private const val TRAIL_POINTS = 512

        private val SWEEP = intArrayOf(Color.BLACK, Color.WHITE, Color.RED, Color.GREEN, Color.BLUE)

        /** Light relative to white of the HDR patches, as linear factors. */
        private val HDR_TIMES = floatArrayOf(1f, 1.5f, 2f, 4f, 8f)

        private val COLOUR_SAFE = 0xFF00E676.toInt()
        private val COLOUR_CUTOUT = 0xFFFF5252.toInt()
        private val COLOUR_GESTURE = 0xFF448AFF.toInt()
        private val COLOUR_TRACE = 0xFF2E7D32.toInt()
        private val POINTER_COLOURS = intArrayOf(
            0xFFFFFFFF.toInt(), 0xFFFF5252.toInt(), 0xFF69F0AE.toInt(), 0xFF448AFF.toInt(), 0xFFFFD740.toInt(),
            0xFFE040FB.toInt(), 0xFF18FFFF.toInt(), 0xFFFF6E40.toInt(), 0xFFB2FF59.toInt(), 0xFFFF80AB.toInt()
        )
    }
}
