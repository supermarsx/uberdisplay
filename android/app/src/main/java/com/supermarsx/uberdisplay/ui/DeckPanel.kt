package com.supermarsx.uberdisplay.ui

import android.annotation.SuppressLint
import android.content.Context
import android.content.SharedPreferences
import android.graphics.Canvas
import android.graphics.Paint
import android.os.SystemClock
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.ScrollView
import androidx.core.content.ContextCompat
import com.google.android.material.button.MaterialButton
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.input.Macro
import com.supermarsx.uberdisplay.input.MacroRepository
import com.supermarsx.uberdisplay.input.PcKeyboardView
import com.supermarsx.uberdisplay.input.RemoteKeys
import com.supermarsx.uberdisplay.input.deck.DeckClicks
import com.supermarsx.uberdisplay.input.deck.DeckExtra
import com.supermarsx.uberdisplay.input.deck.DeckGeometry
import com.supermarsx.uberdisplay.input.deck.DeckKeyboardFit
import com.supermarsx.uberdisplay.input.deck.DeckLimits
import com.supermarsx.uberdisplay.input.deck.DeckPreset
import com.supermarsx.uberdisplay.input.deck.DeckRegions
import com.supermarsx.uberdisplay.input.deck.DeckSide
import com.supermarsx.uberdisplay.input.deck.DeckTyping
import com.supermarsx.uberdisplay.input.touchpad.PadFrameKeys
import com.supermarsx.uberdisplay.input.touchpad.PadFrameSpec
import com.supermarsx.uberdisplay.input.touchpad.PadLayout
import com.supermarsx.uberdisplay.input.touchpad.TouchpadLink
import com.supermarsx.uberdisplay.input.touchpad.TouchpadView
import kotlin.math.roundToInt

/**
 * Keyboard and touchpad together: the on-screen keyboard and the touchpad surface, each in
 * its own frame inside [container], with the rules that make them one input deck (palm
 * rejection while typing, modifiers that apply to the pad). The Keyboard and touchpad screen
 * fills its whole area with one; over the Second screen ([overlay]) the two frames float on
 * the picture and are always placed freely.
 *
 * Where things go is decided by [DeckGeometry]; the Custom frames are edited with the
 * touchpad's layout editor ([TouchpadFrame]), one per frame.
 */
class DeckPanel(
    private val container: FrameLayout,
    private val overlay: Boolean = false,
    /** Where in [container] the panel's views go; -1 for on top. */
    insertAt: Int = -1,
    topInset: () -> Int = { 0 }
) {
    private val context: Context = container.context
    private val prefs: SharedPreferences = SessionUi.prefs(context)
    private val density = context.resources.displayMetrics.density

    private val typing = DeckTyping { SystemClock.uptimeMillis() }
    private val clicks = DeckClicks()

    /** Holds the two frames; it covers what the third region leaves of the container. */
    private val main = FrameLayout(context)
    val keyboard = PcKeyboardView(context).apply {
        // The keyboard language can be kept apart for each screen the keyboard is on.
        localeMode = if (this@DeckPanel.overlay) {
            com.supermarsx.uberdisplay.input.KeyboardSwitcher.MODE_OVERLAY
        } else {
            com.supermarsx.uberdisplay.input.KeyboardSwitcher.MODE_DECK
        }
    }
    val pad = TouchpadView(context)

    // The layout editor is the touchpad's and expects a pad to hand its region to; the
    // keyboard's frame gives it this one, which is never shown.
    private val editorPad = TouchpadView(context).apply { usesOutside = false }
    private val keyboardFrame: TouchpadFrame
    private val padFrame: TouchpadFrame
    private val keyboardPrefix = if (overlay) OVERLAY_KEYBOARD else KEYBOARD
    private val padPrefix = if (overlay) OVERLAY_PAD else PAD
    private val keyboardDefault = if (overlay) OVERLAY_KEYBOARD_DEFAULT else DeckGeometry.DEFAULT_KEYBOARD
    private val padDefault = if (overlay) OVERLAY_PAD_DEFAULT else DeckGeometry.DEFAULT_PAD

    private var preset = DeckPreset.BELOW
    private var share = DeckGeometry.DEFAULT_SHARE / 10
    private var allowOverlap = false
    private var keyboardSize = DeckKeyboardFit.AUTO
    private var minKey = DeckKeyboardFit.DEFAULT_MIN_KEY
    private var extra = DeckExtra.NONE
    private var side = DeckSide.AUTO
    private var extraSize = DeckGeometry.DEFAULT_EXTRA / 10
    private var clickUsesLatch = true

    private var regions: DeckRegions? = null
    private var keyboardRect = PadLayout.Rect(0f, 0f, 0f, 0f)
    private var padRect = PadLayout.Rect(0f, 0f, 0f, 0f)
    private var extraView: View? = null
    private var extraKind = DeckExtra.NONE
    private var extraUpright = false
    private var extraDeck: String? = null
    private var divider: DividerView? = null
    private var relayoutPosted = false

    /** Called when a key could not be sent because no PC is connected. */
    var onKeyNotSent: (() -> Unit)? = null

    /** Called when editing the layout starts or ends. */
    var onEditingChanged: (() -> Unit)? = null

    private val keys = PcKeyboardView.Listener { code, down ->
        typing.key(code, down)
        if (!RemoteKeys.send(code, down) && down) onKeyNotSent?.invoke()
    }

    // Kept in a field: preferences hold their listeners weakly.
    private val prefsListener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
        // The opacity slider of the keyboard frame's editor.
        if (key != null && key.startsWith(keyboardPrefix) && key.endsWith("_opacity") && isCustom) {
            keyboard.alpha = storedSpec(keyboardPrefix, keyboardDefault, mainLandscape()).opacity / 100f
        }
    }

    private val isCustom: Boolean get() = overlay || preset == DeckPreset.CUSTOM

    val isShown: Boolean get() = main.visibility == View.VISIBLE
    val isEditing: Boolean get() = keyboardFrame.isEditing || padFrame.isEditing || divider != null

    init {
        val padding = (6 * density).toInt()
        keyboard.setPadding(padding, padding, padding, padding)
        keyboard.listener = keys
        if (overlay) {
            keyboard.setBackgroundColor(ContextCompat.getColor(context, R.color.ud_scrim))
            main.visibility = View.GONE
        }
        // Nothing stands beside this pad: the keyboard and the third region are placed here.
        pad.usesOutside = false
        pad.touchGate = { _, size -> typing.accepts(size) }
        pad.keyHeldElsewhere = { code -> typing.holds(code) }
        pad.onButtons = { mask ->
            if (clicks.buttons(mask) && clickUsesLatch) keyboard.releaseLatched()
        }

        val fill = FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)
        if (insertAt >= 0) container.addView(main, insertAt, fill) else container.addView(main, fill)
        main.addView(keyboard, FrameLayout.LayoutParams(0, 0))
        // The pad last, so it lies over the keyboard where the two share space (split, overlap).
        main.addView(pad, FrameLayout.LayoutParams(0, 0))

        keyboardFrame = TouchpadFrame(
            main, editorPad, keyboardPrefix, keyboardDefault, topInset,
            onPlace = { rect -> framePlaced(true, rect) },
            constrain = { rect -> constrain(rect, true) },
            titles = R.string.deck_frame_keyboard_land to R.string.deck_frame_keyboard_port
        )
        padFrame = TouchpadFrame(
            main, pad, padPrefix, padDefault, topInset,
            onPlace = { rect -> framePlaced(false, rect) },
            constrain = { rect -> constrain(rect, false) },
            titles = R.string.deck_frame_pad_land to R.string.deck_frame_pad_port
        )

        container.addOnLayoutChangeListener { _, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
            if (right - left != oldRight - oldLeft || bottom - top != oldBottom - oldTop) relayoutSoon()
        }
        prefs.registerOnSharedPreferenceChangeListener(prefsListener)
    }

    // region settings and state

    /** Reads the Keyboard, Touchpad and Keyboard and touchpad settings again and lays out. */
    fun applyPrefs() {
        keyboard.applyPrefs(prefs)
        pad.applyPrefs()
        preset = DeckPreset.of(prefs.getString("deck_preset", DeckPreset.BELOW.value))
        share = prefs.getInt("deck_pad_share", DeckGeometry.DEFAULT_SHARE / 10)
        allowOverlap = prefs.getBoolean("deck_allow_overlap", false)
        keyboardSize = prefs.getString("deck_kbd_size", DeckKeyboardFit.AUTO) ?: DeckKeyboardFit.AUTO
        minKey = prefs.getInt("deck_min_key", DeckKeyboardFit.DEFAULT_MIN_KEY.toInt()).toFloat()
        extra = DeckExtra.of(prefs.getString("deck_extra", DeckExtra.NONE.value))
        side = DeckSide.of(prefs.getString("deck_extra_side", DeckSide.AUTO.value))
        extraSize = prefs.getInt("deck_extra_size", DeckGeometry.DEFAULT_EXTRA / 10)
        typing.palmEnabled = prefs.getBoolean("deck_palm_typing", true)
        typing.windowMs = prefs.getInt("deck_palm_ms", DeckTyping.DEFAULT_WINDOW_MS.toInt()).toLong()
        typing.maxContact = if (prefs.getBoolean("deck_palm_large", true)) {
            prefs.getInt("deck_palm_large_dp", DEFAULT_LARGE_DP).toFloat()
        } else {
            0f
        }
        clickUsesLatch = prefs.getBoolean("deck_click_uses_latch", true)
        // A preset has no frames to edit and Custom no divider.
        if (isCustom) removeDivider() else hideFrameEditors()
        (extraView as? PcKeyboardView)?.let { applyNumpadPrefs(it) }
        relayout()
    }

    /** Over the Second screen: shows or hides both frames. */
    fun setShown(show: Boolean) {
        if (show == isShown) return
        if (show) {
            applyPrefs()
        } else {
            stopEditing()
            release()
        }
        main.visibility = if (show) View.VISIBLE else View.GONE
        if (show) relayoutSoon()
    }

    /** Lets go of every key and button held on the PC; call when the screen stops or pauses. */
    fun release() {
        keyboard.releaseAll()
        (extraView as? PcKeyboardView)?.releaseAll()
        pad.release()
        typing.reset()
        clicks.reset()
    }

    /** The PC went away: it has let go of everything itself. */
    fun linkLost() {
        keyboard.releaseAll()
        (extraView as? PcKeyboardView)?.releaseAll()
        pad.linkLost()
        typing.reset()
        clicks.reset()
    }

    /**
     * Shows the pad half as unavailable while a connected PC has said it does not take
     * touchpad input; the keyboard half keeps working. Returns true in that state.
     */
    fun renderAvailability(linked: Boolean): Boolean {
        val unsupported = linked && TouchpadLink.known() && !TouchpadLink.supported()
        pad.notice = if (unsupported) context.getString(R.string.touchpad_unsupported) else null
        pad.alpha = if (unsupported) UNAVAILABLE_ALPHA else 1f
        return unsupported
    }

    // endregion

    // region layout

    private fun storedSpec(prefix: String, default: PadFrameSpec, landscape: Boolean): PadFrameSpec =
        PadFrameKeys.read(prefix, landscape, default) { key ->
            if (!prefs.contains(key)) null else try {
                prefs.getInt(key, 0)
            } catch (_: ClassCastException) {
                null
            }
        }

    private fun mainLandscape(): Boolean = regions?.main?.let { it.width >= it.height } ?: (container.width >= container.height)

    private fun relayoutSoon() {
        if (relayoutPosted) return
        relayoutPosted = true
        container.post {
            relayoutPosted = false
            relayout()
        }
    }

    /** Places everything from the settings and the stored frames. */
    fun relayout() {
        val w = container.width.toFloat()
        val h = container.height.toFloat()
        if (w <= 0f || h <= 0f) return
        val box = PadLayout.Rect(0f, 0f, w, h)
        val landscape = w >= h
        val gap = GAP_DP * density
        val third = if (overlay) DeckExtra.NONE else extra
        // The frames are stored per orientation of the area they share.
        val shared = DeckGeometry.carve(box, third, DeckGeometry.side(third, side, landscape), extraSize * 10, gap).first
        val sharedLandscape = shared.width >= shared.height
        val limits = if (isCustom) {
            val minW = TouchpadFrame.MIN_WIDTH_DP * density
            val minH = TouchpadFrame.MIN_HEIGHT_DP * density
            DeckLimits(minW, minH, minW, minH, gap)
        } else {
            DeckLimits(
                MIN_KEYBOARD_WIDTH_DP * density, MIN_KEYBOARD_HEIGHT_DP * density,
                TouchpadFrame.MIN_WIDTH_DP * density, TouchpadFrame.MIN_HEIGHT_DP * density, gap
            )
        }
        val keyboardSpec = storedSpec(keyboardPrefix, keyboardDefault, sharedLandscape)
        val padSpec = storedSpec(padPrefix, padDefault, sharedLandscape)
        val made = DeckGeometry.layout(
            if (isCustom) DeckPreset.CUSTOM else preset, box, landscape, share * 10, limits,
            third, side, extraSize * 10, keyboardSpec, padSpec, allowOverlap
        )
        regions = made

        place(main, made.main)
        // Inside the shared area, where the frames' own coordinates start. A frame that is
        // being edited is placed by its editor and keeps its last rectangle to go back to.
        if (!keyboardFrame.isEditing) {
            keyboardRect = offset(made.keyboard, made.main)
            place(keyboard, keyboardRect)
        }
        if (!padFrame.isEditing) {
            padRect = offset(made.pad, made.main)
            place(pad, padRect)
        }
        keyboard.alpha = if (isCustom) keyboardSpec.opacity / 100f else 1f
        pad.surfaceOpacity = if (isCustom) padSpec.opacity / 100f else 1f

        val inner = (made.keyboard.width - keyboard.paddingLeft - keyboard.paddingRight).coerceAtLeast(1f)
        val splitGap = (made.splitGap * made.keyboard.width / inner).coerceIn(0f, 0.8f)
        keyboard.splitGap = splitGap
        fitKeyboard(inner * (1f - splitGap), made.keyboard.height - keyboard.paddingTop - keyboard.paddingBottom)

        placeExtra(made.extra)
        placeDivider()
    }

    private fun offset(rect: PadLayout.Rect, origin: PadLayout.Rect) =
        PadLayout.Rect(rect.left - origin.left, rect.top - origin.top, rect.right - origin.left, rect.bottom - origin.top)

    /** The largest keyboard size whose keys are still big enough, unless the size is fixed. */
    private fun fitKeyboard(widthPx: Float, heightPx: Float) {
        val size = DeckKeyboardFit.pick(widthPx / density, heightPx / density, minKey, keyboardSize)
        if (keyboard.layoutMode != size) keyboard.layoutMode = size
    }

    private fun place(view: View, rect: PadLayout.Rect) {
        val params = view.layoutParams as FrameLayout.LayoutParams
        val width = rect.width.roundToInt().coerceAtLeast(0)
        val height = rect.height.roundToInt().coerceAtLeast(0)
        val left = rect.left.roundToInt()
        val top = rect.top.roundToInt()
        if (params.width == width && params.height == height && params.leftMargin == left &&
            params.topMargin == top && params.gravity == (Gravity.TOP or Gravity.LEFT)
        ) {
            return
        }
        params.width = width
        params.height = height
        params.gravity = Gravity.TOP or Gravity.LEFT
        params.leftMargin = left
        params.topMargin = top
        view.layoutParams = params
    }

    // endregion

    // region the third region

    private fun placeExtra(rect: PadLayout.Rect?) {
        val kind = if (rect == null) DeckExtra.NONE else extra
        val upright = rect != null && rect.height > rect.width
        val deck = if (kind == DeckExtra.MACROS) prefs.getString("macro_deck", null) else null
        if (kind != extraKind || upright != extraUpright || deck != extraDeck) {
            extraView?.let {
                (it as? PcKeyboardView)?.releaseAll()
                container.removeView(it)
            }
            extraKind = kind
            extraUpright = upright
            extraDeck = deck
            extraView = when (kind) {
                DeckExtra.NUMPAD -> PcKeyboardView(context).also {
                    val padding = (6 * density).toInt()
                    it.setPadding(padding, padding, padding, padding)
                    it.listener = keys
                    applyNumpadPrefs(it)
                }
                DeckExtra.MACROS -> buildMacros(upright)
                else -> null
            }
            extraView?.let { container.addView(it, container.indexOfChild(main) + 1, FrameLayout.LayoutParams(0, 0)) }
        }
        val view = extraView ?: return
        if (rect != null) place(view, rect)
    }

    private fun applyNumpadPrefs(view: PcKeyboardView) {
        view.applyPrefs(prefs)
        view.layoutMode = "numpad"
    }

    /** The macro pad's buttons in one scrolling row, or one column in an upright strip. */
    private fun buildMacros(upright: Boolean): View {
        val gap = (6 * density).toInt()
        val row = LinearLayout(context).apply {
            orientation = if (upright) LinearLayout.VERTICAL else LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER
            setPadding(gap, gap, gap, gap)
        }
        val buttons = try {
            MacroRepository(context).load()
        } catch (_: RuntimeException) {
            emptyList()
        }
        for (button in buttons) {
            val view = MaterialButton(
                context, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
            ).apply {
                text = button.label
                isAllCaps = false
                setOnClickListener {
                    if (Macro.run(button.keys)) it.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                }
            }
            val params = LinearLayout.LayoutParams(
                if (upright) ViewGroup.LayoutParams.MATCH_PARENT else ViewGroup.LayoutParams.WRAP_CONTENT,
                if (upright) ViewGroup.LayoutParams.WRAP_CONTENT else ViewGroup.LayoutParams.MATCH_PARENT
            )
            if (upright) params.bottomMargin = gap else params.rightMargin = gap
            row.addView(view, params)
        }
        val scroll: FrameLayout = if (upright) {
            ScrollView(context).apply { isFillViewport = true }
        } else {
            HorizontalScrollView(context).apply { isFillViewport = true }
        }
        scroll.isVerticalScrollBarEnabled = false
        scroll.isHorizontalScrollBarEnabled = false
        scroll.addView(
            row,
            FrameLayout.LayoutParams(
                if (upright) ViewGroup.LayoutParams.MATCH_PARENT else ViewGroup.LayoutParams.WRAP_CONTENT,
                if (upright) ViewGroup.LayoutParams.WRAP_CONTENT else ViewGroup.LayoutParams.MATCH_PARENT
            )
        )
        return scroll
    }

    // endregion

    // region editing

    /**
     * Starts or ends editing the layout. A preset shows its divider to drag; Custom (and the
     * overlay) asks which frame to edit and opens the layout editor on it.
     */
    fun editLayout() {
        if (isEditing) {
            stopEditing()
            return
        }
        if (container.width == 0 || container.height == 0) return
        if (!isCustom) {
            showDivider()
            onEditingChanged?.invoke()
            return
        }
        val labels = arrayOf(
            context.getString(R.string.deck_edit_keyboard), context.getString(R.string.deck_edit_pad)
        )
        MaterialAlertDialogBuilder(context)
            .setTitle(R.string.deck_edit_layout)
            .setItems(labels) { _, which ->
                // Nothing stays held on the PC while a frame is dragged about.
                release()
                (if (which == 0) keyboardFrame else padFrame).toggleEditor()
                onEditingChanged?.invoke()
            }
            .show()
    }

    fun stopEditing() {
        val was = isEditing
        hideFrameEditors()
        removeDivider()
        if (was) onEditingChanged?.invoke()
    }

    private fun hideFrameEditors() {
        keyboardFrame.hideEditor()
        padFrame.hideEditor()
    }

    /** The editor shows a frame's rectangle: followed live while editing, laid out anew after. */
    private fun framePlaced(isKeyboard: Boolean, rect: PadLayout.Rect) {
        val frame = if (isKeyboard) keyboardFrame else padFrame
        if (frame.isEditing) {
            place(if (isKeyboard) keyboard else pad, rect)
        } else {
            // Also in a preset: the editor's frame code sets the pad's opacity on its own.
            relayoutSoon()
        }
    }

    /**
     * What the editor is about to store: snapped to the container and to the other frame,
     * then kept off the other frame. A place with no room beside the other frame is refused
     * and the frame goes back to where it was when editing began.
     */
    private fun constrain(rect: PadLayout.Rect, isKeyboard: Boolean): PadLayout.Rect {
        val box = PadLayout.Rect(0f, 0f, main.width.toFloat(), main.height.toFloat())
        val other = if (isKeyboard) padRect else keyboardRect
        val before = if (isKeyboard) keyboardRect else padRect
        val snapped = DeckGeometry.snap(rect, box, other, TouchpadFrame.SNAP_DP * density)
        if (allowOverlap) return snapped
        return DeckGeometry.resolve(snapped, other, box) ?: before
    }

    private fun showDivider() {
        if (divider != null) return
        val view = DividerView(context) { x, y -> dividerDragged(x, y) }
        container.addView(view, FrameLayout.LayoutParams(0, 0))
        divider = view
        placeDivider()
    }

    private fun removeDivider() {
        divider?.let { container.removeView(it) }
        divider = null
    }

    private fun placeDivider() {
        val view = divider ?: return
        val made = regions ?: return
        val line = made.divider
        if (line == null) {
            removeDivider()
            return
        }
        // A band wide enough for a finger, centred on the line between the two halves.
        val reach = DIVIDER_DP * density / 2f
        val cx = (line.left + line.right) / 2f
        val cy = (line.top + line.bottom) / 2f
        view.upright = made.dividerVertical
        place(
            view,
            if (made.dividerVertical) PadLayout.Rect(cx - reach, line.top, cx + reach, line.bottom)
            else PadLayout.Rect(line.left, cy - reach, line.right, cy + reach)
        )
        view.invalidate()
    }

    /** The divider follows the finger at ([x], [y]) in the container; the share is a setting. */
    private fun dividerDragged(x: Float, y: Float) {
        val made = regions ?: return
        val next = (DeckGeometry.shareAt(preset, made.main, x, y, GAP_DP * density) / 10f).roundToInt()
        if (next == share) return
        share = next
        prefs.edit().putInt("deck_pad_share", next).apply()
        relayout()
    }

    /** The bar between keyboard and pad that is dragged to give one of them more room. */
    @SuppressLint("ViewConstructor")
    private class DividerView(context: Context, private val onDrag: (Float, Float) -> Unit) : View(context) {
        var upright = false
        private val density = resources.displayMetrics.density
        private val band = Paint().apply {
            color = ACCENT
            alpha = 60
        }
        private val grip = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = ACCENT
            strokeWidth = 3f * density
            strokeCap = Paint.Cap.ROUND
        }

        init {
            contentDescription = context.getString(R.string.deck_divider)
        }

        @SuppressLint("ClickableViewAccessibility")
        override fun onTouchEvent(event: MotionEvent): Boolean {
            when (event.actionMasked) {
                MotionEvent.ACTION_DOWN -> parent?.requestDisallowInterceptTouchEvent(true)
                // Its own position changes while it is dragged, so measure in the container.
                MotionEvent.ACTION_MOVE -> onDrag(left + event.x, top + event.y)
            }
            return true
        }

        override fun onDraw(canvas: Canvas) {
            canvas.drawRect(0f, 0f, width.toFloat(), height.toFloat(), band)
            val cx = width / 2f
            val cy = height / 2f
            val half = 22f * density
            if (upright) canvas.drawLine(cx, cy - half, cx, cy + half, grip)
            else canvas.drawLine(cx - half, cy, cx + half, cy, grip)
        }

        private companion object {
            const val ACCENT = 0xFFC9A45C.toInt()
        }
    }

    // endregion

    companion object {
        /** Setting prefixes of the saved Custom frames, one layout per orientation each. */
        const val KEYBOARD = "deck_kbd"
        const val PAD = "deck_pad"
        const val OVERLAY_KEYBOARD = "deck_ov_kbd"
        const val OVERLAY_PAD = "deck_ov_pad"

        /** Over the Second screen until moved: keyboard lower left, pad lower right. */
        val OVERLAY_KEYBOARD_DEFAULT = PadFrameSpec(width = 600, height = 420, opacity = 90, anchor = 6)
        val OVERLAY_PAD_DEFAULT = PadFrameSpec(width = 380, height = 420, opacity = 90, anchor = 8)

        const val DEFAULT_LARGE_DP = 40

        private const val GAP_DP = 6f
        private const val DIVIDER_DP = 36f
        private const val MIN_KEYBOARD_WIDTH_DP = 200f
        private const val MIN_KEYBOARD_HEIGHT_DP = 120f
        private const val UNAVAILABLE_ALPHA = 0.45f
    }
}
