package com.supermarsx.uberdisplay.ui

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.text.InputType
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.GridLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.widget.TextViewCompat
import com.google.android.material.button.MaterialButton
import com.google.android.material.card.MaterialCardView
import com.google.android.material.slider.Slider
import com.supermarsx.uberdisplay.AppServices
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.Macro
import com.supermarsx.uberdisplay.input.MacroRepository
import com.supermarsx.uberdisplay.input.PcKeyboardView
import com.supermarsx.uberdisplay.input.RemoteKeys
import com.supermarsx.uberdisplay.input.touchpad.PadAspect
import com.supermarsx.uberdisplay.input.touchpad.PadFrameKeys
import com.supermarsx.uberdisplay.input.touchpad.PadFrameSpec
import com.supermarsx.uberdisplay.input.touchpad.PadGeometry
import com.supermarsx.uberdisplay.input.touchpad.PadHandle
import com.supermarsx.uberdisplay.input.touchpad.PadLayout
import com.supermarsx.uberdisplay.input.touchpad.PadZones
import com.supermarsx.uberdisplay.input.touchpad.TouchpadView
import kotlin.math.roundToInt

/**
 * Where the touchpad sits inside its container, in the way [KeyboardFrame] places the
 * keyboard: a size, a 3x3 anchor and an opacity, kept under [prefix] with one saved layout
 * for landscape and one for portrait. The pad view fills the container and is told which
 * part of itself is the pad; [toggleEditor] lets the user move and resize that part.
 *
 * On the Touchpad screen the free area beside the pad can hold a row of macro buttons or a
 * keyboard (`touchpad_outside`); those views are created and placed here.
 */
class TouchpadFrame(
    private val container: FrameLayout,
    private val pad: TouchpadView,
    private val prefix: String,
    private val default: PadFrameSpec = PadFrameSpec(),
    /** Pixels at the top of the container the editor's controls must stay below. */
    private val topInset: () -> Int = { 0 },
    /**
     * Keyboard and touchpad places the framed view itself (it frames a keyboard this way
     * too): given every rectangle to show, and the pad's region is then left alone.
     */
    private val onPlace: ((PadLayout.Rect) -> Unit)? = null,
    /** Adjusts a rectangle before the editor stores it (snapping to and keeping off another frame). */
    private val constrain: ((PadLayout.Rect) -> PadLayout.Rect)? = null,
    /** The editor's heading for landscape and for portrait, when it is not the touchpad's. */
    private val titles: Pair<Int, Int>? = null
) {
    private val context: Context = container.context
    private val prefs = SessionUi.prefs(context)
    private val density = context.resources.displayMetrics.density
    private var editor: Editor? = null

    private var macroHost: View? = null
    private var macroDeck: String? = null
    private var macroVertical = false
    private var keyboardHost: PcKeyboardView? = null

    private val landscape: Boolean get() = container.width >= container.height
    private val minWidth: Float get() = MIN_WIDTH_DP * density
    private val minHeight: Float get() = MIN_HEIGHT_DP * density

    init {
        // Sizes are fractions of the container, and each orientation has its own layout.
        container.addOnLayoutChangeListener { _, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
            if (right - left != oldRight - oldLeft || bottom - top != oldBottom - oldTop) {
                container.post { apply() }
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
        // While editing, the editor shows the same layout and keeps its handles in step.
        editor?.let {
            it.reload()
            return
        }
        val spec = stored()
        val rect = PadGeometry.frame(spec, usable(), minWidth, minHeight)
        show(rect)
        pad.surfaceOpacity = spec.opacity / 100f
        placeHosts(rect)
    }

    private fun show(rect: PadLayout.Rect) {
        onPlace?.let {
            it(rect)
            return
        }
        val whole = rect.left <= 0f && rect.top <= 0f &&
            rect.right >= container.width.toFloat() && rect.bottom >= container.height.toFloat()
        pad.setRegion(if (whole) null else RectF(rect.left, rect.top, rect.right, rect.bottom))
    }

    /** Lets go of keys held on the keyboard beside the pad; call when the screen stops. */
    fun release() {
        keyboardHost?.releaseAll()
    }

    // region the area beside the pad

    private fun placeHosts(rect: PadLayout.Rect) {
        val use = pad.outsideUse
        val w = container.width.toFloat()
        val h = container.height.toFloat()

        val macroBand = if (use == PadZones.Outside.MACROS) {
            PadGeometry.largestBand(w, h, rect, MACRO_MIN_WIDTH_DP * density, MACRO_MIN_HEIGHT_DP * density)
        } else {
            null
        }
        if (macroBand == null) {
            macroHost?.let { container.removeView(it) }
            macroHost = null
        } else {
            val vertical = macroBand.height > macroBand.width
            val deck = prefs.getString("macro_deck", null)
            if (macroHost == null || vertical != macroVertical || deck != macroDeck) {
                macroHost?.let { container.removeView(it) }
                macroVertical = vertical
                macroDeck = deck
                macroHost = buildMacros(vertical).also {
                    container.addView(it, container.indexOfChild(pad) + 1)
                }
            }
            place(macroHost, macroBand)
        }

        var keyboardBand = if (use == PadZones.Outside.KEYBOARD) {
            PadGeometry.largestBand(w, h, rect, KEYS_MIN_WIDTH_DP * density, KEYS_MIN_HEIGHT_DP * density)
        } else {
            null
        }
        if (keyboardBand == null) {
            keyboardHost?.let {
                it.releaseAll()
                container.removeView(it)
            }
            keyboardHost = null
        } else {
            // No taller than a keyboard is useful, and against the band's lower edge.
            val tallest = keyboardBand.width * KEYS_MAX_HEIGHT_RATIO
            if (keyboardBand.height > tallest) {
                keyboardBand = PadLayout.Rect(
                    keyboardBand.left, keyboardBand.bottom - tallest, keyboardBand.right, keyboardBand.bottom
                )
            }
            val keys = keyboardHost ?: PcKeyboardView(context).also {
                val padding = (6 * density).toInt()
                it.setPadding(padding, padding, padding, padding)
                it.setBackgroundColor(ContextCompat.getColor(context, R.color.ud_scrim))
                it.listener = PcKeyboardView.Listener { code, down -> RemoteKeys.send(code, down) }
                container.addView(it, container.indexOfChild(pad) + 1)
                keyboardHost = it
            }
            keys.applyPrefs(prefs)
            place(keys, keyboardBand)
        }
    }

    private fun place(view: View?, band: PadLayout.Rect) {
        view ?: return
        val params = FrameLayout.LayoutParams(band.width.toInt(), band.height.toInt())
        params.gravity = Gravity.TOP or Gravity.LEFT
        params.leftMargin = band.left.toInt()
        params.topMargin = band.top.toInt()
        view.layoutParams = params
    }

    /** The macro pad's buttons in one scrolling row, or one column in a tall band. */
    private fun buildMacros(vertical: Boolean): View {
        val gap = (6 * density).toInt()
        val row = LinearLayout(context).apply {
            orientation = if (vertical) LinearLayout.VERTICAL else LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            setPadding(gap, gap, gap, gap)
        }
        for (button in MacroRepository(context).load()) {
            val view = MaterialButton(
                context, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
            ).apply {
                text = button.label
                isAllCaps = false
                setOnClickListener {
                    if (Macro.run(button.keys)) {
                        it.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                    }
                }
            }
            val params = LinearLayout.LayoutParams(
                if (vertical) ViewGroup.LayoutParams.MATCH_PARENT else ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT
            )
            if (vertical) params.bottomMargin = gap else params.rightMargin = gap
            row.addView(view, params)
        }
        val scroll: FrameLayout = if (vertical) {
            ScrollView(context).apply { isFillViewport = true }
        } else {
            HorizontalScrollView(context).apply { isFillViewport = true }
        }
        scroll.isVerticalScrollBarEnabled = false
        scroll.isHorizontalScrollBarEnabled = false
        scroll.addView(
            row,
            FrameLayout.LayoutParams(
                if (vertical) ViewGroup.LayoutParams.MATCH_PARENT else ViewGroup.LayoutParams.WRAP_CONTENT,
                if (vertical) ViewGroup.LayoutParams.WRAP_CONTENT else ViewGroup.LayoutParams.MATCH_PARENT
            )
        )
        return scroll
    }

    // endregion

    // region editing

    fun toggleEditor() {
        if (editor != null) hideEditor() else showEditor()
    }

    fun hideEditor() {
        val open = editor ?: return
        container.removeView(open.handles)
        container.removeView(open.card)
        editor = null
        apply()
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
        private var aspect = if (spec.isFull) PadAspect.FULL else PadAspect.FREE

        private val title: TextView
        private val body: LinearLayout
        private val collapse: MaterialButton
        private val widthField: EditText
        private val heightField: EditText
        private val opacity: Slider
        private val pcNote: TextView
        private val shapes = LinkedHashMap<PadAspect, MaterialButton>()
        private val cells = ArrayList<View>()

        private fun dp(value: Int) = (value * density).toInt()

        private fun label(text: Int): TextView = TextView(context).apply {
            setText(text)
            TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Label)
            setPadding(0, dp(8), 0, dp(2))
        }

        private fun pcSize(): Pair<Int, Int>? = AppServices.decoderController.lastStreamSize

        init {
            handles.onChange = { rect ->
                // Live while dragging: only the pad itself follows.
                show(rect)
                showSize(rect)
            }
            handles.onCommit = { rect, resized ->
                if (resized && aspect == PadAspect.FULL) aspect = PadAspect.FREE
                commit(rect)
            }
            container.addView(
                handles,
                FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
            )

            val column = LinearLayout(context).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(dp(16), dp(10), dp(16), dp(12))
            }

            body = LinearLayout(context).apply { orientation = LinearLayout.VERTICAL }

            // Heading with the orientation being edited, and a way to fold the controls away.
            val head = LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            title = TextView(context).apply {
                TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Subtitle)
            }
            head.addView(title, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
            collapse = MaterialButton(
                context, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
            ).apply {
                setText(R.string.tp_layout_controls_hide)
                setOnClickListener { setCollapsed(body.visibility == View.VISIBLE) }
            }
            head.addView(collapse)
            head.addView(
                MaterialButton(context).apply {
                    setText(R.string.frame_done)
                    setOnClickListener { hideEditor() }
                },
                LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { leftMargin = dp(8) }
            )
            column.addView(head)
            column.addView(body)

            body.addView(
                TextView(context).apply {
                    setText(R.string.tp_layout_hint)
                    TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Body)
                }
            )

            // Shape: free, three fixed proportions, the PC screen's, or the whole screen.
            body.addView(label(R.string.tp_layout_shape))
            val shapeGrid = GridLayout(context).apply { columnCount = 3 }
            val names = mapOf(
                PadAspect.FREE to R.string.tp_layout_aspect_free,
                PadAspect.R16_10 to R.string.tp_layout_aspect_16_10,
                PadAspect.R16_9 to R.string.tp_layout_aspect_16_9,
                PadAspect.R4_3 to R.string.tp_layout_aspect_4_3,
                PadAspect.PC to R.string.tp_layout_aspect_pc,
                PadAspect.FULL to R.string.tp_layout_aspect_full
            )
            for ((choice, name) in names) {
                val button = MaterialButton(
                    context, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
                ).apply {
                    setText(name)
                    isAllCaps = false
                    minWidth = 0
                    minimumWidth = 0
                    setPadding(dp(10), 0, dp(10), 0)
                    setOnClickListener { choose(choice) }
                }
                shapes[choice] = button
                shapeGrid.addView(
                    button,
                    GridLayout.LayoutParams().apply { setMargins(0, 0, dp(6), 0) }
                )
            }
            body.addView(shapeGrid)
            pcNote = TextView(context).apply {
                TextViewCompat.setTextAppearance(this, R.style.TextAppearance_UD_Label)
            }
            body.addView(pcNote)

            // Exact size.
            body.addView(label(R.string.tp_layout_size))
            val sizeRow = LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            fun field(hint: Int): EditText = EditText(context).apply {
                inputType = InputType.TYPE_CLASS_NUMBER
                setHint(hint)
                contentDescription = context.getString(hint)
                imeOptions = EditorInfo.IME_ACTION_DONE or EditorInfo.IME_FLAG_NO_FULLSCREEN
                setSelectAllOnFocus(true)
                maxLines = 1
                setOnEditorActionListener { _, action, _ ->
                    if (action == EditorInfo.IME_ACTION_DONE) applySize()
                    false
                }
            }
            widthField = field(R.string.frame_width)
            heightField = field(R.string.frame_height)
            sizeRow.addView(widthField, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
            sizeRow.addView(
                TextView(context).apply { text = "\u00D7" },
                LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { setMargins(dp(8), 0, dp(8), 0) }
            )
            sizeRow.addView(heightField, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
            sizeRow.addView(
                MaterialButton(
                    context, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
                ).apply {
                    setText(R.string.tp_layout_apply)
                    setOnClickListener { applySize() }
                },
                LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { leftMargin = dp(8) }
            )
            body.addView(sizeRow)

            body.addView(label(R.string.frame_opacity))
            opacity = Slider(context).apply {
                valueFrom = PadFrameSpec.MIN_OPACITY.toFloat()
                valueTo = 100f
                stepSize = 1f
                addOnChangeListener { _, value, fromUser ->
                    if (fromUser) {
                        spec = spec.copy(opacity = value.toInt())
                        save(spec)
                        pad.surfaceOpacity = spec.opacity / 100f
                    }
                }
            }
            body.addView(opacity)

            // Position: the nine anchors, and reset.
            body.addView(label(R.string.frame_anchor))
            val row = LinearLayout(context).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            val grid = GridLayout(context).apply {
                columnCount = 3
                rowCount = 3
            }
            for (index in 0 until 9) {
                val cell = View(context).apply {
                    contentDescription = context.getString(R.string.frame_anchor)
                    setOnClickListener {
                        spec = spec.copy(anchor = index, x = 0, y = 0)
                        save(spec)
                        reload()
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
            row.addView(grid)
            row.addView(
                MaterialButton(
                    context, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
                ).apply {
                    setText(R.string.tp_layout_reset)
                    setOnClickListener {
                        val edit = prefs.edit()
                        for (key in PadFrameKeys.keys(prefix, landscape)) edit.remove(key)
                        edit.apply()
                        aspect = if (default.isFull) PadAspect.FULL else PadAspect.FREE
                        reload()
                    }
                },
                LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT
                ).apply { leftMargin = dp(16) }
            )
            body.addView(row)

            card = MaterialCardView(context).apply {
                isClickable = true
                setCardBackgroundColor(ContextCompat.getColor(context, R.color.ud_surface))
                // Scrolls when the screen is too short to show every control.
                addView(ScrollView(context).apply { addView(column) })
            }
            container.addView(
                card,
                FrameLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT)
            )
        }

        private fun setCollapsed(collapsed: Boolean) {
            body.visibility = if (collapsed) View.GONE else View.VISIBLE
            collapse.setText(if (collapsed) R.string.tp_layout_controls_show else R.string.tp_layout_controls_hide)
        }

        /** Reads the stored layout of the current orientation into the handles and the card. */
        fun reload() {
            spec = stored()
            val area = usable()
            val rect = PadGeometry.frame(spec, area, minWidth, minHeight)
            handles.usable = area
            handles.rect = rect
            handles.minWidth = minWidth
            handles.minHeight = minHeight
            handles.aspect = aspect.ratio(pcSize()?.first ?: 0, pcSize()?.second ?: 0)
            handles.invalidate()
            show(rect)
            pad.surfaceOpacity = spec.opacity / 100f
            placeHosts(rect)

            title.setText(
                if (landscape) titles?.first ?: R.string.tp_layout_title_land
                else titles?.second ?: R.string.tp_layout_title_port
            )
            showSize(rect)
            opacity.value = spec.opacity.coerceIn(PadFrameSpec.MIN_OPACITY, 100).toFloat()
            cells.forEachIndexed { index, cell ->
                // An anchor is lit only while the pad sits exactly on it.
                val on = index == spec.anchor && spec.x == 0 && spec.y == 0
                cell.setBackgroundColor(
                    ContextCompat.getColor(context, if (on) R.color.ud_accent else R.color.ud_raised_high)
                )
            }
            val pc = pcSize()
            shapes[PadAspect.PC]?.isEnabled = pc != null
            pcNote.text = if (pc != null) {
                context.getString(R.string.tp_layout_pc_known, pc.first, pc.second)
            } else {
                context.getString(R.string.tp_layout_pc_unknown)
            }
            for ((choice, button) in shapes) {
                button.strokeWidth = dp(if (choice == aspect) 3 else 1)
            }
            placeCard(rect)
        }

        private fun showSize(rect: PadLayout.Rect) {
            if (!widthField.hasFocus()) widthField.setText((rect.width / density).roundToInt().toString())
            if (!heightField.hasFocus()) heightField.setText((rect.height / density).roundToInt().toString())
        }

        /** Stores [rect], snapping it to an edge, a corner or the centre when it is close. */
        private fun commit(rect: PadLayout.Rect) {
            spec = PadGeometry.spec(constrain?.invoke(rect) ?: rect, usable(), spec.opacity, SNAP_DP * density)
            save(spec)
            widthField.clearFocus()
            heightField.clearFocus()
            reload()
        }

        private fun choose(choice: PadAspect) {
            val area = usable()
            val pc = pcSize()
            val ratio = choice.ratio(pc?.first ?: 0, pc?.second ?: 0)
            if (choice == PadAspect.PC && ratio == null) return
            aspect = choice
            when {
                choice == PadAspect.FULL -> commit(area)
                ratio != null -> commit(PadGeometry.withAspect(handles.rect, ratio, area))
                else -> reload()
            }
        }

        private fun applySize() {
            val area = usable()
            val w = widthField.text.toString().toIntOrNull() ?: return
            val h = heightField.text.toString().toIntOrNull() ?: return
            val width = (w * density).coerceIn(minOf(minWidth, area.width), area.width)
            val height = (h * density).coerceIn(minOf(minHeight, area.height), area.height)
            val now = handles.rect
            val cx = (now.left + now.right) / 2f
            val cy = (now.top + now.bottom) / 2f
            // An exact size is a shape of its own.
            aspect = PadAspect.FREE
            commit(
                PadGeometry.clamp(
                    PadLayout.Rect(cx - width / 2f, cy - height / 2f, cx + width / 2f, cy + height / 2f), area
                )
            )
        }

        /** Keeps the card away from the pad where it can: in the half the pad is not in. */
        private fun placeCard(rect: PadLayout.Rect) {
            val margin = dp(12)
            val params = card.layoutParams as FrameLayout.LayoutParams
            val padInTopHalf = (rect.top + rect.bottom) / 2f < container.height / 2f
            val vertical = if (padInTopHalf) Gravity.BOTTOM else Gravity.TOP
            val horizontal = when {
                rect.width > container.width * 0.7f -> Gravity.CENTER_HORIZONTAL
                (rect.left + rect.right) / 2f < container.width / 2f -> Gravity.RIGHT
                else -> Gravity.LEFT
            }
            params.width = minOf(dp(380), container.width - 2 * margin)
            params.gravity = vertical or horizontal
            params.setMargins(margin, if (padInTopHalf) margin else margin + topInset(), margin, margin)
            card.layoutParams = params
        }
    }

    // endregion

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
        var aspect: Float? = null
        var onChange: (PadLayout.Rect) -> Unit = {}

        /** The second argument is true after a resize, false after a move. */
        var onCommit: (PadLayout.Rect, Boolean) -> Unit = { _, _ -> }

        private val density = resources.displayMetrics.density
        private var handle: PadHandle? = null
        private var moving = false
        private var startX = 0f
        private var startY = 0f
        private var startRect = rect

        private val outline = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = 2f * density
            color = ACCENT
        }
        private val guide = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = density
            color = ACCENT
            alpha = 70
        }
        private val knob = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = ACCENT }
        private val knobEdge = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            strokeWidth = 1.5f * density
            color = 0xFF14130F.toInt()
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
                        grabbed != null ->
                            PadGeometry.resize(startRect, grabbed, dx, dy, usable, minWidth, minHeight, aspect)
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
            const val ACCENT = 0xFFC9A45C.toInt()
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

        private const val MACRO_MIN_WIDTH_DP = 96f
        private const val MACRO_MIN_HEIGHT_DP = 48f
        private const val KEYS_MIN_WIDTH_DP = 280f
        private const val KEYS_MIN_HEIGHT_DP = 110f
        private const val KEYS_MAX_HEIGHT_RATIO = 0.45f

        /** The panel over the Second screen until it is moved: the lower right corner. */
        val OVERLAY_DEFAULT = PadFrameSpec(width = 420, height = 460, opacity = 90, anchor = 8)
    }
}
