package com.supermarsx.uberdisplay.ui

import android.annotation.SuppressLint
import android.content.Context
import android.content.SharedPreferences
import android.graphics.Canvas
import android.graphics.Paint
import android.text.InputType
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.widget.TextViewCompat
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.MacroFrame
import com.supermarsx.uberdisplay.input.touchpad.PadFrameKeys
import com.supermarsx.uberdisplay.input.touchpad.PadFrameSpec
import com.supermarsx.uberdisplay.input.touchpad.PadGeometry
import com.supermarsx.uberdisplay.input.touchpad.PadHandle
import com.supermarsx.uberdisplay.input.touchpad.PadLayout

/**
 * Where the macro pad sits inside its container, stored and computed like the touchpad's
 * frame (the same pure geometry, under the pad's own keys): one saved layout per screen
 * ([prefix]) and per orientation. [toggleEditor] opens "Edit layout": drag the pad to move
 * it, drag a handle to resize it, type an exact size, or put the layout back.
 */
class MacroPadFrame(
    private val container: FrameLayout,
    private val pad: View,
    private val prefix: String,
    /** Pixels at the top of the container the editor's controls must stay below. */
    private val topInset: () -> Int = { 0 },
    /** Called when the editor closes. */
    private val onClosed: () -> Unit = {}
) {
    private val context: Context = container.context
    private val prefs = SessionUi.prefs(context)
    private val density = context.resources.displayMetrics.density
    private val default = MacroFrame.default(prefix)
    private var editor: Editor? = null

    private val landscape: Boolean get() = container.width >= container.height
    private val minWidth: Float get() = MIN_WIDTH_DP * density
    private val minHeight: Float get() = MIN_HEIGHT_DP * density

    init {
        // Sizes are fractions of the container, and each orientation has its own layout.
        container.addOnLayoutChangeListener { _, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
            if (right - left != oldRight - oldLeft || bottom - top != oldBottom - oldTop) {
                container.post {
                    apply()
                    editor?.reload()
                }
            }
        }
    }

    val isEditing: Boolean get() = editor != null

    private fun stored(): PadFrameSpec = PadFrameKeys.read(prefix, landscape, default) { key ->
        if (!prefs.contains(key)) null else try {
            prefs.getInt(key, 0)
        } catch (_: ClassCastException) {
            null
        }
    }

    private fun save(spec: PadFrameSpec) {
        val edit = prefs.edit()
        for ((key, value) in PadFrameKeys.write(prefix, landscape, spec)) edit.putInt(key, value)
        edit.apply()
    }

    /** The part of the container the pad may use: clear of system bars and a display cutout. */
    private fun usable(): PadLayout.Rect {
        var insets = PadGeometry.Insets()
        val root = ViewCompat.getRootWindowInsets(container)
        if (root != null) {
            val bars = root.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
            )
            val at = IntArray(2)
            container.getLocationInWindow(at)
            val window = container.rootView
            insets = PadGeometry.Insets(
                left = (bars.left - at[0]).coerceAtLeast(0).toFloat(),
                top = (bars.top - at[1]).coerceAtLeast(0).toFloat(),
                right = (at[0] + container.width - (window.width - bars.right)).coerceAtLeast(0).toFloat(),
                bottom = (at[1] + container.height - (window.height - bars.bottom)).coerceAtLeast(0).toFloat()
            )
        }
        return PadGeometry.usable(container.width.toFloat(), container.height.toFloat(), insets)
    }

    /** Places the pad from the stored layout of the current orientation. */
    fun apply() {
        if (container.width == 0 || container.height == 0) {
            container.post { if (container.width > 0) apply() }
            return
        }
        val spec = stored()
        show(PadGeometry.frame(spec, usable(), minWidth, minHeight), spec.opacity)
    }

    private fun show(rect: PadLayout.Rect, opacity: Int) {
        val params = pad.layoutParams as FrameLayout.LayoutParams
        params.gravity = Gravity.TOP or Gravity.START
        params.width = Math.round(rect.width)
        params.height = Math.round(rect.height)
        params.leftMargin = Math.round(rect.left)
        params.topMargin = Math.round(rect.top)
        params.rightMargin = 0
        params.bottomMargin = 0
        pad.layoutParams = params
        pad.alpha = opacity / 100f
    }

    fun toggleEditor() {
        if (editor != null) hideEditor() else showEditor()
    }

    fun hideEditor() {
        val open = editor ?: return
        container.removeView(open.handles)
        container.removeView(open.card)
        editor = null
        apply()
        onClosed()
    }

    private fun showEditor() {
        if (container.width == 0 || container.height == 0) return
        editor = Editor().also { it.reload() }
    }

    /** The drag handles over the pad and the card of exact controls. */
    private inner class Editor {
        val handles = HandlesView(context)
        val card: MaterialCardView
        private var spec = stored()
        private val widthField: EditText
        private val heightField: EditText
        private val opacityLabel: TextView

        private fun dp(value: Int) = (value * density).toInt()

        init {
            val row = LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(dp(12), dp(6), dp(12), dp(6))
            }
            fun label(text: Int): TextView = TextView(context).apply {
                setText(text)
                TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Label)
                setPadding(dp(8), 0, dp(4), 0)
            }
            fun field(description: Int): EditText = EditText(context).apply {
                inputType = InputType.TYPE_CLASS_NUMBER
                setSingleLine()
                minWidth = dp(56)
                gravity = Gravity.CENTER
                contentDescription = context.getString(description)
                setSelectAllOnFocus(true)
                setOnEditorActionListener { _, _, _ ->
                    applySize()
                    false
                }
            }
            fun button(text: Int, outlined: Boolean = true, action: () -> Unit): MaterialButton = MaterialButton(
                context, null,
                if (outlined) com.google.android.material.R.attr.materialButtonOutlinedStyle
                else com.google.android.material.R.attr.materialButtonStyle
            ).apply {
                setText(text)
                setOnClickListener { action() }
            }
            fun margin() = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT
            ).apply { marginStart = dp(8) }

            row.addView(label(R.string.macro_layout_width))
            widthField = field(R.string.macro_layout_width)
            row.addView(widthField)
            row.addView(label(R.string.macro_layout_height))
            heightField = field(R.string.macro_layout_height)
            row.addView(heightField)
            row.addView(button(R.string.macro_layout_set) { applySize() }, margin())

            opacityLabel = label(R.string.frame_opacity)
            // The whole-screen pad has nothing behind it worth seeing through to.
            if (prefix == MacroFrame.OVERLAY) {
                row.addView(opacityLabel)
                row.addView(button(R.string.macro_layout_less) { changeOpacity(-10) }, margin())
                row.addView(button(R.string.macro_layout_more) { changeOpacity(10) }, margin())
            }
            row.addView(
                button(R.string.macro_layout_reset) {
                    val edit = prefs.edit()
                    for (key in PadFrameKeys.keys(prefix, landscape)) edit.remove(key)
                    edit.apply()
                    apply()
                    reload()
                },
                margin()
            )
            row.addView(button(R.string.frame_done, outlined = false) { hideEditor() }, margin())

            card = MaterialCardView(context).apply {
                isClickable = true
                setCardBackgroundColor(ContextCompat.getColor(context, R.color.ud_surface))
                addView(HorizontalScrollView(context).apply {
                    isHorizontalScrollBarEnabled = false
                    addView(row)
                })
            }
            handles.onChange = { rect ->
                show(rect, spec.opacity)
                showSize(rect)
            }
            handles.onCommit = { rect, resized -> commit(rect, resized) }
            container.addView(
                handles,
                FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
            )
            container.addView(
                card,
                FrameLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT)
            )
        }

        /** Shows the stored layout of the orientation the container is in now. */
        fun reload() {
            spec = stored()
            val usable = usable()
            val rect = PadGeometry.frame(spec, usable, minWidth, minHeight)
            handles.usable = usable
            handles.rect = rect
            handles.minWidth = minWidth
            handles.minHeight = minHeight
            handles.invalidate()
            showSize(rect)
            showOpacity()
            placeCard(rect)
        }

        private fun showSize(rect: PadLayout.Rect) {
            val (w, h) = MacroFrame.percent(rect, handles.usable)
            if (!widthField.hasFocus()) widthField.setText(w.toString())
            if (!heightField.hasFocus()) heightField.setText(h.toString())
        }

        private fun showOpacity() {
            opacityLabel.text = context.getString(R.string.macro_layout_opacity, spec.opacity)
        }

        /** Stores the rectangle the user left the pad in, snapped where it is close to something. */
        private fun commit(rect: PadLayout.Rect, resized: Boolean) {
            val snap = SNAP_DP * density
            val settled = if (resized) MacroFrame.snapEdges(rect, handles.usable, snap) else rect
            spec = PadGeometry.spec(settled, handles.usable, spec.opacity, snap)
            save(spec)
            apply()
            reload()
        }

        private fun changeOpacity(by: Int) {
            spec = spec.copy(opacity = (spec.opacity + by).coerceIn(PadFrameSpec.MIN_OPACITY, 100)).sanitized()
            save(spec)
            apply()
            showOpacity()
        }

        /** The numbers typed into the size fields: percent of the usable area. */
        private fun applySize() {
            val w = widthField.text.toString().toIntOrNull()
            val h = heightField.text.toString().toIntOrNull()
            widthField.clearFocus()
            heightField.clearFocus()
            if (w == null || h == null) {
                showSize(handles.rect)
                return
            }
            val rect = MacroFrame.withSize(handles.rect, handles.usable, w * 10, h * 10, minWidth, minHeight)
            commit(rect, false)
        }

        /** Keeps the card clear of the pad where it can: at the end the pad is further from. */
        private fun placeCard(rect: PadLayout.Rect) {
            val margin = dp(10)
            val params = card.layoutParams as FrameLayout.LayoutParams
            val padInUpperHalf = (rect.top + rect.bottom) / 2f < container.height / 2f
            params.gravity = (if (padInUpperHalf) Gravity.BOTTOM else Gravity.TOP) or Gravity.CENTER_HORIZONTAL
            params.setMargins(margin, margin + if (padInUpperHalf) 0 else topInset(), margin, margin)
            card.layoutParams = params
        }
    }

    /**
     * The pad's outline with eight handles. Dragging a handle resizes, dragging inside moves;
     * every touch is taken, so nothing reaches the pad (or the picture) while editing.
     */
    @SuppressLint("ViewConstructor")
    private class HandlesView(context: Context) : View(context) {
        var rect = PadLayout.Rect(0f, 0f, 0f, 0f)
        var usable = PadLayout.Rect(0f, 0f, 0f, 0f)
        var minWidth = 0f
        var minHeight = 0f
        var onChange: (PadLayout.Rect) -> Unit = {}

        /** The second argument is true after a resize, false after a move. */
        var onCommit: (PadLayout.Rect, Boolean) -> Unit = { _, _ -> }

        private val density = resources.displayMetrics.density
        private var handle: PadHandle? = null
        private var moving = false
        private var startX = 0f
        private var startY = 0f
        private var startRect = rect

        private val accent = ContextCompat.getColor(context, R.color.ud_gold)
        private val outline = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = 2f * density
            color = accent
        }
        private val guide = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = density
            color = accent
            alpha = 70
        }
        private val knob = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = accent }
        private val knobEdge = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = 1.5f * density
            color = ContextCompat.getColor(context, R.color.ud_ink)
        }

        @SuppressLint("ClickableViewAccessibility")
        override fun onTouchEvent(event: MotionEvent): Boolean {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    handle = PadHandle.at(rect, event.x, event.y, REACH_DP * density)
                    moving = handle == null && rect.contains(event.x, event.y)
                    startX = event.x
                    startY = event.y
                    startRect = rect
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = event.x - startX
                    val dy = event.y - startY
                    val grabbed = handle
                    val next = when {
                        grabbed != null -> PadGeometry.resize(startRect, grabbed, dx, dy, usable, minWidth, minHeight)
                        moving -> PadGeometry.move(startRect, dx, dy, usable)
                        else -> return true
                    }
                    rect = next
                    onChange(next)
                    invalidate()
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    val resized = handle != null
                    if (resized || moving) onCommit(rect, resized)
                    handle = null
                    moving = false
                }
            }
            return true
        }

        override fun onDraw(canvas: Canvas) {
            // Where the pad snaps to: the usable area's edges and its centre lines.
            canvas.drawRect(usable.left, usable.top, usable.right, usable.bottom, guide)
            val cx = (usable.left + usable.right) / 2f
            val cy = (usable.top + usable.bottom) / 2f
            canvas.drawLine(cx, usable.top, cx, usable.bottom, guide)
            canvas.drawLine(usable.left, cy, usable.right, cy, guide)

            canvas.drawRect(rect.left, rect.top, rect.right, rect.bottom, outline)
            val half = KNOB_DP * density / 2f
            for (h in PadHandle.values()) {
                // Drawn fully inside the pad so a handle on the screen's edge stays visible.
                val x = h.x(rect).coerceIn(rect.left + half, rect.right - half)
                val y = h.y(rect).coerceIn(rect.top + half, rect.bottom - half)
                canvas.drawRect(x - half, y - half, x + half, y + half, knob)
                canvas.drawRect(x - half, y - half, x + half, y + half, knobEdge)
            }
        }

        private companion object {
            const val REACH_DP = 30f
            const val KNOB_DP = 16f
        }
    }

    companion object {
        /** The smallest pad the editor allows. */
        const val MIN_WIDTH_DP = 120f
        const val MIN_HEIGHT_DP = 90f

        /** Closer than this to an edge, a corner or the centre, the pad snaps onto it. */
        const val SNAP_DP = 14f

        /** "Reset pad layout": every saved layout, both screens and both orientations. */
        fun resetAll(prefs: SharedPreferences) {
            val edit = prefs.edit()
            for (key in MacroFrame.allKeys()) edit.remove(key)
            edit.apply()
        }
    }
}
