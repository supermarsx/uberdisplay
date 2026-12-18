package com.supermarsx.uberdisplay.ui

import android.content.Context
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.GridLayout
import android.widget.LinearLayout
import android.widget.TextView
import androidx.core.content.ContextCompat
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import com.google.android.material.slider.Slider
import com.supermarsx.uberdisplay.R

/**
 * Where the on-screen keyboard sits inside its container: how wide and tall it is, which
 * edge or corner it is anchored to, and how see-through it is. Each screen keeps its own
 * frame under [prefix], and [showEditor] lets the user adjust it live.
 */
class KeyboardFrame(
    private val container: FrameLayout,
    private val keyboard: View,
    private val prefix: String,
    private val defaultHeight: Int,
    /** Pixels at the top of the container the editor must stay below (floating controls). */
    private val topInset: () -> Int = { 0 }
) {
    private val context: Context = container.context
    private val prefs = SessionUi.prefs(context)
    private var editor: View? = null

    init {
        // Sizes are fractions of the container, so follow it when rotation resizes it.
        container.addOnLayoutChangeListener { _, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
            if (right - left != oldRight - oldLeft || bottom - top != oldBottom - oldTop) {
                container.post {
                    apply()
                    placeEditor()
                }
            }
        }
    }

    private var widthPercent: Int
        get() = prefs.getInt("${prefix}_width", 100)
        set(value) = prefs.edit().putInt("${prefix}_width", value).apply()
    private var heightPercent: Int
        get() = prefs.getInt("${prefix}_height", defaultHeight)
        set(value) = prefs.edit().putInt("${prefix}_height", value).apply()
    private var opacityPercent: Int
        get() = prefs.getInt("${prefix}_opacity", 100)
        set(value) = prefs.edit().putInt("${prefix}_opacity", value).apply()

    /** 0..8, row-major over a 3x3 grid: 0 is top-left, 4 centre, 7 bottom-centre. */
    private var anchor: Int
        get() = prefs.getInt("${prefix}_anchor", 7)
        set(value) = prefs.edit().putInt("${prefix}_anchor", value).apply()

    fun apply() {
        // Measure against the container once it has a size.
        if (container.width == 0 || container.height == 0) {
            container.post { if (container.width > 0) apply() }
            return
        }
        val params = keyboard.layoutParams as FrameLayout.LayoutParams
        params.width = if (widthPercent >= 100) {
            ViewGroup.LayoutParams.MATCH_PARENT
        } else {
            container.width * widthPercent / 100
        }
        params.height = if (heightPercent >= 100) {
            ViewGroup.LayoutParams.MATCH_PARENT
        } else {
            container.height * heightPercent / 100
        }
        params.gravity = gravityFor(anchor)
        keyboard.layoutParams = params
        keyboard.alpha = opacityPercent / 100f
    }

    val isEditing: Boolean get() = editor != null

    fun toggleEditor() {
        if (editor != null) hideEditor() else showEditor()
    }

    fun hideEditor() {
        editor?.let { container.removeView(it) }
        editor = null
    }

    private fun showEditor() {
        val density = context.resources.displayMetrics.density
        fun dp(value: Int) = (value * density).toInt()

        val column = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(12), dp(16), dp(12))
        }

        fun label(text: Int): TextView = TextView(context).apply {
            setText(text)
            androidx.core.widget.TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Label)
        }

        fun slider(text: Int, from: Int, value: Int, onChange: (Int) -> Unit) {
            column.addView(label(text))
            column.addView(
                Slider(context).apply {
                    valueFrom = from.toFloat()
                    valueTo = 100f
                    stepSize = 1f
                    this.value = value.coerceIn(from, 100).toFloat()
                    addOnChangeListener { _, v, fromUser ->
                        if (fromUser) {
                            onChange(v.toInt())
                            apply()
                        }
                    }
                }
            )
        }

        slider(R.string.frame_width, 30, widthPercent) { widthPercent = it }
        slider(R.string.frame_height, 20, heightPercent) { heightPercent = it }
        slider(R.string.frame_opacity, 30, opacityPercent) { opacityPercent = it }

        column.addView(label(R.string.frame_anchor))
        val row = LinearLayout(context).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val grid = GridLayout(context).apply {
            columnCount = 3
            rowCount = 3
        }
        val cells = mutableListOf<View>()
        fun paintCells() {
            cells.forEachIndexed { index, cell ->
                cell.setBackgroundColor(
                    ContextCompat.getColor(
                        context, if (index == anchor) R.color.ud_accent else R.color.ud_raised_high
                    )
                )
            }
        }
        for (index in 0 until 9) {
            val cell = View(context).apply {
                contentDescription = context.getString(R.string.frame_anchor)
                setOnClickListener {
                    anchor = index
                    paintCells()
                    apply()
                    placeEditor()
                }
            }
            cells.add(cell)
            grid.addView(
                cell,
                GridLayout.LayoutParams().apply {
                    width = dp(44)
                    height = dp(32)
                    setMargins(dp(2), dp(2), dp(2), dp(2))
                }
            )
        }
        paintCells()
        row.addView(grid)

        val buttons = LinearLayout(context).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), 0, 0, 0)
        }
        buttons.addView(
            MaterialButton(context, null, com.google.android.material.R.attr.materialButtonOutlinedStyle).apply {
                setText(R.string.frame_reset)
                setOnClickListener {
                    widthPercent = 100
                    heightPercent = defaultHeight
                    opacityPercent = 100
                    anchor = 7
                    apply()
                    hideEditor()
                    showEditor()
                }
            }
        )
        buttons.addView(
            MaterialButton(context).apply {
                setText(R.string.frame_done)
                setOnClickListener { hideEditor() }
            }
        )
        row.addView(buttons)
        column.addView(row)

        val card = MaterialCardView(context).apply {
            isClickable = true
            setCardBackgroundColor(ContextCompat.getColor(context, R.color.ud_surface))
            // Scrolls when the screen is too short to show every control.
            addView(android.widget.ScrollView(context).apply { addView(column) })
        }
        editor = card
        container.addView(
            card,
            FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT
            )
        )
        placeEditor()
    }

    /**
     * Keeps the editor clear of the floating controls and, where it can, of the keyboard it
     * is editing: opposite the keyboard vertically, and beside it when the keyboard does
     * not span the full width.
     */
    private fun placeEditor() {
        val card = editor ?: return
        val density = context.resources.displayMetrics.density
        val margin = (12 * density).toInt()
        val params = card.layoutParams as FrameLayout.LayoutParams
        val keyboardAtTop = anchor / 3 == 0
        val vertical = if (keyboardAtTop) Gravity.BOTTOM else Gravity.TOP
        val horizontal = when {
            widthPercent >= 100 -> Gravity.CENTER_HORIZONTAL
            anchor % 3 == 0 -> Gravity.END
            anchor % 3 == 2 -> Gravity.START
            else -> Gravity.CENTER_HORIZONTAL
        }
        val top = if (keyboardAtTop) margin else margin + topInset()
        params.width = minOf((380 * density).toInt(), container.width - 2 * margin)
        params.gravity = vertical or horizontal
        params.setMargins(margin, top, margin, margin)
        card.layoutParams = params
    }

    private fun gravityFor(index: Int): Int {
        val vertical = when (index / 3) {
            0 -> Gravity.TOP
            1 -> Gravity.CENTER_VERTICAL
            else -> Gravity.BOTTOM
        }
        val horizontal = when (index % 3) {
            0 -> Gravity.START
            1 -> Gravity.CENTER_HORIZONTAL
            else -> Gravity.END
        }
        return vertical or horizontal
    }
}
