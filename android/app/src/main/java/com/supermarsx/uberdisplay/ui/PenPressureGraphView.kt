package com.supermarsx.uberdisplay.ui

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.util.AttributeSet
import android.view.View
import androidx.core.content.ContextCompat
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.PenPressureGraph
import com.supermarsx.uberdisplay.input.PenSettings

/**
 * The pressure graph of the pen test screen: pen pressure along the bottom, the pressure sent
 * to the PC up the side, and a dot for the sample being drawn. The points come from
 * [PenPressureGraph], which runs them through the pen pipeline's own pressure function.
 */
class PenPressureGraphView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : View(context, attrs) {
    private val density = resources.displayMetrics.density

    private var curve = PenPressureGraph.curve(PenSettings())
    private var other: FloatArray? = null
    private var dot: Pair<Float, Float>? = null

    private val frame = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = ContextCompat.getColor(context, R.color.ud_border)
        style = Paint.Style.STROKE
        strokeWidth = density
    }
    private val line = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = ContextCompat.getColor(context, R.color.ud_gold)
        style = Paint.Style.STROKE
        strokeWidth = 2.5f * density
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val faint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = ContextCompat.getColor(context, R.color.ud_muted)
        style = Paint.Style.STROKE
        strokeWidth = 1.5f * density
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val dotFill = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = ContextCompat.getColor(context, R.color.ud_text)
        style = Paint.Style.FILL
    }
    private val caption = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = ContextCompat.getColor(context, R.color.ud_muted)
        textSize = 11f * resources.displayMetrics.scaledDensity
        typeface = Fonts.text(context)
    }
    private val path = Path()
    private val inputLabel = context.getString(R.string.pen_test_graph_input)
    private val outputLabel = context.getString(R.string.pen_test_graph_output)

    /**
     * Plots [settings]. [compareWith], when given, is drawn behind it as a thin line: the
     * stored settings while the defaults are being tried.
     */
    fun show(settings: PenSettings, compareWith: PenSettings?) {
        curve = PenPressureGraph.curve(settings)
        other = compareWith?.let { PenPressureGraph.curve(it) }
        invalidate()
    }

    /** Moves the dot to a sample: the pen's own pressure against the pressure sent. */
    fun sample(rawPressure: Float, sentPressure: Float) {
        dot = PenPressureGraph.dot(rawPressure, sentPressure)
        invalidate()
    }

    /** The pen is not touching: no dot. */
    fun clearSample() {
        if (dot == null) return
        dot = null
        invalidate()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val textHeight = caption.textSize
        val pad = 6f * density
        // Room for the two captions: "output" above the plot, "input" below it.
        val left = paddingLeft + pad
        val top = paddingTop + textHeight + pad
        val plotWidth = width - paddingRight - pad - left
        val plotHeight = height - paddingBottom - textHeight - pad - top
        if (plotWidth <= 0f || plotHeight <= 0f) return

        canvas.drawRect(left, top, left + plotWidth, top + plotHeight, frame)
        caption.textAlign = Paint.Align.LEFT
        canvas.drawText(outputLabel, left, top - pad / 2, caption)
        caption.textAlign = Paint.Align.RIGHT
        canvas.drawText(inputLabel, left + plotWidth, top + plotHeight + textHeight, caption)

        other?.let { draw(canvas, it, left, top, plotWidth, plotHeight, faint) }
        draw(canvas, curve, left, top, plotWidth, plotHeight, line)

        dot?.let { (x, y) ->
            val cx = PenPressureGraph.toPixelX(x, left, plotWidth)
            val cy = PenPressureGraph.toPixelY(y, top, plotHeight)
            // A gold ring around a dark dot, so it stands apart from the line under it.
            canvas.drawCircle(cx, cy, 6f * density, line)
            canvas.drawCircle(cx, cy, 4f * density, dotFill)
        }
    }

    private fun draw(
        canvas: Canvas, points: FloatArray, left: Float, top: Float, w: Float, h: Float, paint: Paint
    ) {
        path.rewind()
        for (i in 0 until points.size / 2) {
            val x = PenPressureGraph.toPixelX(points[i * 2], left, w)
            val y = PenPressureGraph.toPixelY(points[i * 2 + 1], top, h)
            if (i == 0) path.moveTo(x, y) else path.lineTo(x, y)
        }
        canvas.drawPath(path, paint)
    }
}
