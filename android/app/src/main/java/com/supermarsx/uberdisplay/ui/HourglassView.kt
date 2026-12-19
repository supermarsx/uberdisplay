package com.supermarsx.uberdisplay.ui

import android.animation.ValueAnimator
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.provider.Settings
import android.util.AttributeSet
import android.view.View
import android.view.animation.LinearInterpolator
import androidx.core.content.ContextCompat
import com.supermarsx.uberdisplay.R
import kotlin.math.max
import kotlin.math.min

/**
 * The app's indeterminate progress indicator: a gold sand timer. Use it wherever something
 * is in progress and there is no real amount to show; bars that show an amount stay bars.
 *
 * ```xml
 * <com.supermarsx.uberdisplay.ui.HourglassView
 *     android:layout_width="48dp"
 *     android:layout_height="48dp" />
 * ```
 *
 * - Size: any square; 24dp when the layout says `wrap_content`. Drawn as vectors, so it is
 *   sharp at 16, 24, 48 and 96dp.
 * - Colour: `app:hourglassColor`, by default the theme's gold (`@color/ud_gold`), which has
 *   a dark and a light value. Defaults for every instance come from the theme attribute
 *   `hourglassStyle` (`Widget.UD.Hourglass`).
 * - It animates only while attached and visible, and stands still when the system
 *   "remove animations" setting is on.
 * - It announces itself as "In progress" unless a content description is set.
 *
 * The motion itself lives in [HourglassMotion]. A stock `ProgressBar` gets a matching
 * drawable (`@drawable/ud_hourglass_spinner`) from the theme, so prefer this view but
 * nothing falls back to the platform spinner.
 */
class HourglassView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
    defStyleAttr: Int = R.attr.hourglassStyle
) : View(context, attrs, defStyleAttr) {

    private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeCap = Paint.Cap.ROUND
        strokeJoin = Paint.Join.ROUND
    }
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG).apply { style = Paint.Style.FILL }

    private val topBulb = Path()
    private val bottomBulb = Path()

    private var animator: ValueAnimator? = null
    private var phase = 0f

    /** Colour of the frame, the glass and the sand. */
    var color: Int = ContextCompat.getColor(context, R.color.ud_gold)
        set(value) {
            field = value
            invalidate()
        }

    init {
        val a = context.obtainStyledAttributes(attrs, R.styleable.HourglassView, defStyleAttr, R.style.Widget_UD_Hourglass)
        color = a.getColor(R.styleable.HourglassView_hourglassColor, color)
        a.recycle()
        if (contentDescription == null) {
            contentDescription = context.getString(R.string.hourglass_in_progress)
        }
        if (importantForAccessibility == IMPORTANT_FOR_ACCESSIBILITY_AUTO) {
            importantForAccessibility = IMPORTANT_FOR_ACCESSIBILITY_YES
        }
        buildGlass()
    }

    private fun buildGlass() {
        val c = HourglassMotion.CENTER
        val half = HourglassMotion.NECK_WIDTH / 2f
        val top = HourglassMotion.GLASS_TOP_Y
        val bottom = HourglassMotion.GLASS_BOTTOM_Y
        val wide = 5f
        topBulb.apply {
            moveTo(c - wide, top)
            cubicTo(c - wide, 8f, c - half, 9.5f, c - half, c)
            lineTo(c + half, c)
            cubicTo(c + half, 9.5f, c + wide, 8f, c + wide, top)
            close()
        }
        bottomBulb.apply {
            moveTo(c - half, c)
            cubicTo(c - half, 14.5f, c - wide, 16f, c - wide, bottom)
            lineTo(c + wide, bottom)
            cubicTo(c + wide, 16f, c + half, 14.5f, c + half, c)
            close()
        }
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val wanted = (DEFAULT_SIZE_DP * resources.displayMetrics.density).toInt()
        setMeasuredDimension(
            resolveSize(max(wanted + paddingLeft + paddingRight, suggestedMinimumWidth), widthMeasureSpec),
            resolveSize(max(wanted + paddingTop + paddingBottom, suggestedMinimumHeight), heightMeasureSpec)
        )
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val availableWidth = width - paddingLeft - paddingRight
        val availableHeight = height - paddingTop - paddingBottom
        val size = min(availableWidth, availableHeight)
        if (size <= 0) return
        val scale = size / HourglassMotion.VIEWPORT
        val frame = if (animator != null) HourglassMotion.frameAt(phase) else HourglassMotion.staticFrame()
        val c = HourglassMotion.CENTER
        // Never thinner than one pixel, so the 16dp size keeps its outline.
        val hairline = 1f / scale

        canvas.save()
        canvas.translate(
            paddingLeft + (availableWidth - size) / 2f,
            paddingTop + (availableHeight - size) / 2f
        )
        canvas.scale(scale, scale)
        canvas.rotate(frame.rotationDegrees, c, c)

        // A faint wash so the glass reads as glass on both dark and light surfaces.
        fill.color = color
        fill.alpha = 28
        canvas.drawPath(topBulb, fill)
        canvas.drawPath(bottomBulb, fill)
        fill.alpha = 255

        // Sand: flat bands cut to the shape of each bulb.
        if (frame.topLevel > 0f) {
            canvas.save()
            canvas.clipPath(topBulb)
            canvas.drawRect(0f, HourglassMotion.topSurfaceY(frame), HourglassMotion.VIEWPORT, c, fill)
            canvas.restore()
        }
        canvas.save()
        canvas.clipPath(bottomBulb)
        val near = HourglassMotion.bottomNearY(frame)
        val far = HourglassMotion.bottomFarY(frame)
        if (far > near) canvas.drawRect(0f, near, HourglassMotion.VIEWPORT, far, fill)
        if (frame.streamOn) {
            stroke.color = color
            stroke.strokeWidth = max(0.7f, hairline)
            canvas.drawLine(c, c, c, HourglassMotion.GLASS_BOTTOM_Y, stroke)
        }
        canvas.restore()

        // Glass outline.
        stroke.color = color
        stroke.strokeWidth = max(1f, hairline)
        canvas.drawPath(topBulb, stroke)
        canvas.drawPath(bottomBulb, stroke)

        // Frame bars with a small finial at each end.
        stroke.strokeWidth = max(HourglassMotion.BAR_THICKNESS, hairline)
        canvas.drawLine(6f, HourglassMotion.BAR_TOP_Y, 18f, HourglassMotion.BAR_TOP_Y, stroke)
        canvas.drawLine(6f, HourglassMotion.BAR_BOTTOM_Y, 18f, HourglassMotion.BAR_BOTTOM_Y, stroke)
        for (x in FINIAL_X) {
            canvas.drawCircle(x, HourglassMotion.BAR_TOP_Y, FINIAL_RADIUS, fill)
            canvas.drawCircle(x, HourglassMotion.BAR_BOTTOM_Y, FINIAL_RADIUS, fill)
        }
        canvas.restore()
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        syncAnimation()
    }

    override fun onDetachedFromWindow() {
        stopAnimation()
        super.onDetachedFromWindow()
    }

    override fun onVisibilityChanged(changedView: View, visibility: Int) {
        super.onVisibilityChanged(changedView, visibility)
        syncAnimation()
    }

    override fun onWindowVisibilityChanged(visibility: Int) {
        super.onWindowVisibilityChanged(visibility)
        syncAnimation()
    }

    override fun getAccessibilityClassName(): CharSequence = android.widget.ProgressBar::class.java.name

    /** Runs the animation only while the view is attached, shown and animations are allowed. */
    private fun syncAnimation() {
        val shouldRun = isAttachedToWindow && windowVisibility == VISIBLE && isShown && animationsAllowed()
        if (shouldRun) startAnimation() else stopAnimation()
    }

    private fun animationsAllowed(): Boolean {
        val scale = try {
            Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f)
        } catch (_: RuntimeException) {
            1f
        }
        return HourglassMotion.animationsEnabled(scale)
    }

    private fun startAnimation() {
        if (animator != null) return
        animator = ValueAnimator.ofFloat(0f, 1f).apply {
            duration = HourglassMotion.CYCLE_MS
            interpolator = LinearInterpolator()
            repeatCount = ValueAnimator.INFINITE
            repeatMode = ValueAnimator.RESTART
            addUpdateListener {
                phase = it.animatedValue as Float
                invalidate()
            }
            start()
        }
    }

    private fun stopAnimation() {
        val running = animator ?: return
        animator = null
        running.removeAllUpdateListeners()
        running.cancel()
        phase = 0f
        invalidate()
    }

    private companion object {
        const val DEFAULT_SIZE_DP = 24
        const val FINIAL_RADIUS = 1.1f
        val FINIAL_X = floatArrayOf(6f, 18f)
    }
}
