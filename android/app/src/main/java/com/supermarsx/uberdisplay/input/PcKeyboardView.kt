package com.supermarsx.uberdisplay.input

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.AttributeSet
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import androidx.core.content.ContextCompat
import com.supermarsx.uberdisplay.R
import com.supermarsx.uberdisplay.feedback.FeedbackEvent
import com.supermarsx.uberdisplay.feedback.FeedbackSettings
import com.supermarsx.uberdisplay.feedback.KeyAfterglow
import com.supermarsx.uberdisplay.feedback.KeyClass
import com.supermarsx.uberdisplay.feedback.KeyFeedback
import com.supermarsx.uberdisplay.feedback.VisualKind

/**
 * A full PC keyboard drawn on a canvas. Keys are positional: the host turns each Android
 * keycode into a scan code, so the characters typed follow the PC's own layout. The legends
 * are those of the keyboard language chosen in settings ([keyboardLocale]), which has to be
 * the layout the PC uses. With "Type the characters shown" and a host that accepts it, a
 * character key sends its character instead (see [KeyTyping]).
 *
 * The layout adapts to the view width: wide views get a function row, narrow views fold the
 * function keys and navigation keys behind an Fn layer.
 */
class PcKeyboardView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null
) : View(context, attrs) {

    fun interface Listener {
        fun onKey(keyCode: Int, down: Boolean)
    }

    private class Key(spec: KeySpec) {
        val code = spec.code
        val label = spec.label
        val shifted = spec.shifted
        val width = spec.width
        val kind = spec.kind
        val fnCode = spec.fnCode
        val fnLabel = spec.fnLabel
        val rows = spec.rows
        val legends = spec.legends
        val fnLegends = spec.fnLegends
        val rect = RectF()
    }

    var listener: Listener? = null

    /** The Keyboard feedback settings: vibration, sound and the key press visual. */
    var feedbackSettings = FeedbackSettings()
        set(value) {
            field = value
            invalidate()
        }
    var stickyModifiers = true
    var repeatEnabled = true
    var repeatDelayMs = 420L
    var repeatIntervalMs = 45L

    /** Multiplies the size of key labels; 1 is the default. */
    var labelScale = 1f
        set(value) {
            field = value
            invalidate()
        }

    /** auto or one of [KeyboardBoards.NAMES]. Auto picks by the width available. */
    var layoutMode: String = "auto"
        set(value) {
            if (field == value) return
            field = value
            activeLayout = ""
            if (width > 0 && height > 0) {
                rebuild(width)
                layoutKeys(width.toFloat(), height.toFloat())
                invalidate()
            }
        }

    private var activeLayout = ""

    /**
     * Split keyboard (Keyboard and touchpad): the share of the key area left empty in the
     * middle, 0 for none. Each row parts at its middle; a key that lies across the middle
     * goes to the side its centre is on.
     */
    var splitGap = 0f
        set(value) {
            val next = value.coerceIn(0f, 0.8f)
            if (field == next) return
            field = next
            if (width > 0 && height > 0) {
                layoutKeys(width.toFloat(), height.toFloat())
                invalidate()
            }
        }

    /** The keyboard language whose legends and extra keys are shown; null leaves US labels. */
    var keyboardLocale: KeyboardLocale? = null
        set(value) {
            if (field === value) return
            field = value
            typing.layout = value
            activeLayout = ""
            if (width > 0 && height > 0) {
                rebuild(width)
                layoutKeys(width.toFloat(), height.toFloat())
                invalidate()
            }
        }

    /** Physical form, modifier style and the language key; see [BoardOptions]. */
    var boardOptions = BoardOptions()
        set(value) {
            if (field == value) return
            field = value
            activeLayout = ""
            if (width > 0 && height > 0) {
                rebuild(width)
                layoutKeys(width.toFloat(), height.toFloat())
                invalidate()
            }
        }

    /** Which screen the keyboard is on, for "A layout for each mode"; see [KeyboardSwitcher]. */
    var localeMode = KeyboardSwitcher.MODE_KEYBOARD

    /** Swaps Control and Command where the board and the PC differ; see [KeyOutput]. */
    private val output = KeyOutput()
    private var spaceSwipe = false
    private var spaceNote = ""
    private var spaceNoteUntil = 0L
    private var langLong = false
    private val langLongPress = Runnable {
        langLong = true
        showLayoutPicker()
    }

    /** "Type the characters shown": decides per key press between a character and a position. */
    private val typing = KeyTyping(RemoteText)
    private var repeatText: String? = null

    private var rows: List<List<Key>> = emptyList()
    private var rowWeights: FloatArray = FloatArray(0)
    private var compact = false

    /**
     * Which finger holds which key on the PC, and the latched modifiers: every key-down is
     * matched by one key-up whatever the fingers do (see [KeyPresses]).
     */
    private val presses = KeyPresses<Key>(object : KeyPresses.Out {
        override fun key(code: Int, down: Boolean) = emit(code, down)

        override fun repeat(code: Int) {
            if (code == 0) stopRepeat() else startRepeat(code)
        }
    })
    private var fnLatched = false

    private val handler = Handler(Looper.getMainLooper())
    private var repeatCode = 0
    private var repeating = false
    private val repeatRunnable = object : Runnable {
        override fun run() {
            val typed = repeatText
            if (typed != null) {
                sendTyped(typed)
                handler.postDelayed(this, repeatIntervalMs.coerceAtLeast(10L))
                return
            }
            if (repeatCode == 0) return
            keyFeedback(
                presses.entries().firstOrNull { it.code == repeatCode }?.key,
                if (repeating) FeedbackEvent.REPEAT else FeedbackEvent.REPEAT_START
            )
            repeating = true
            // Through the same mapping as the first press, so the PC sees the same key.
            emit(repeatCode, true)
            handler.postDelayed(this, repeatIntervalMs.coerceAtLeast(10L))
        }
    }

    private val density = resources.displayMetrics.density
    private val gap = 3f * density
    private val radius = 8f * density
    private val fill = Paint(Paint.ANTI_ALIAS_FLAG)
    private val stroke = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
        strokeWidth = 2f * density
    }
    // Loaded once here, never while drawing. Inter is the app's text face.
    private val labelFace: Typeface = if (isInEditMode) {
        Typeface.create("sans-serif-medium", Typeface.NORMAL)
    } else {
        com.supermarsx.uberdisplay.ui.Fonts.text(context)
    }
    private val text = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.CENTER
        typeface = labelFace
    }
    private val hint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        textAlign = Paint.Align.RIGHT
        typeface = labelFace
    }

    private val colorKey = ContextCompat.getColor(context, R.color.ud_key)
    private val colorSpecial = ContextCompat.getColor(context, R.color.ud_key_special)
    private val colorBorder = ContextCompat.getColor(context, R.color.ud_border)
    private val colorAccent = ContextCompat.getColor(context, R.color.ud_primary)
    private val colorAccentDim = ContextCompat.getColor(context, R.color.ud_accent)
    private val colorText = ContextCompat.getColor(context, R.color.ud_text)
    private val colorMuted = ContextCompat.getColor(context, R.color.ud_muted)
    private val colorInk = ContextCompat.getColor(context, R.color.ud_ink)
    private val colorGold = ContextCompat.getColor(context, R.color.ud_gold)

    // Keys let go a moment ago that are still shown pressed, and the previews to draw last.
    private val afterglow = KeyAfterglow()
    private val popups = ArrayList<Pair<Key, String>>()
    private val popupRect = RectF()

    init {
        isHapticFeedbackEnabled = true
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        if (w <= 0 || h <= 0) return
        rebuild(w)
        layoutKeys(w.toFloat(), h.toFloat())
    }

    private fun rebuild(w: Int) {
        val widthDp = w / density
        val wanted = if (layoutMode != "auto") layoutMode else KeyboardLayouts.forWidth(widthDp)
        if (wanted == activeLayout && rows.isNotEmpty()) return
        releaseAll()
        activeLayout = wanted
        rows = KeyboardLocalizer.localize(KeyboardLayouts.build(wanted), wanted, keyboardLocale, boardOptions)
            .map { row -> row.map { Key(it) } }
        val hasFunctionRow = KeyboardLayouts.hasFunctionRow(wanted)
        rowWeights = FloatArray(rows.size) { if (it == 0 && hasFunctionRow) 0.78f else 1f }
        compact = rows.any { row -> row.any { it.kind == KeyKind.FN } }
    }

    private fun layoutKeys(w: Float, h: Float) {
        val left = paddingLeft.toFloat()
        val top = paddingTop.toFloat()
        val usableW = w - paddingLeft - paddingRight
        val usableH = h - paddingTop - paddingBottom
        val weightSum = rowWeights.sum()
        val rowHeights = FloatArray(rows.size) { usableH * rowWeights[it] / weightSum }
        val tallest = rowHeights.maxOrNull() ?: 0f
        var y = top
        if (splitGap > 0f) {
            // Two halves that end at the edges of the gap in the middle.
            val split = usableW * splitGap
            val half = (usableW - split) / 2
            rows.forEachIndexed { index, row ->
                val rowH = rowHeights[index]
                val units = row.sumOf { it.width.toDouble() }.toFloat()
                var leftUnits = 0f
                var passed = 0f
                for (key in row) {
                    if (passed + key.width / 2 < units / 2) leftUnits = passed + key.width
                    passed += key.width
                }
                val widest = maxOf(leftUnits, units - leftUnits, 0.01f)
                val unit = minOf(half / widest, tallest * MAX_KEY_ASPECT)
                var x = left + half - unit * leftUnits
                var right = false
                passed = 0f
                for (key in row) {
                    if (!right && passed >= leftUnits - 0.001f) {
                        x = left + half + split
                        right = true
                    }
                    val keyW = unit * key.width
                    var keyH = rowH
                    for (extra in 1 until key.rows) keyH += rowHeights.getOrElse(index + extra) { 0f }
                    key.rect.set(x + gap / 2, y + gap / 2, x + keyW - gap / 2, y + keyH - gap / 2)
                    x += keyW
                    passed += key.width
                }
                y += rowH
            }
            return
        }
        rows.forEachIndexed { index, row ->
            val rowH = rowHeights[index]
            val units = row.sumOf { it.width.toDouble() }.toFloat()
            // Keep keys from stretching into wide bars; centre the block instead.
            val unit = minOf(usableW / units, tallest * MAX_KEY_ASPECT)
            var x = left + (usableW - unit * units) / 2
            for (key in row) {
                val keyW = unit * key.width
                var keyH = rowH
                for (extra in 1 until key.rows) keyH += rowHeights.getOrElse(index + extra) { 0f }
                key.rect.set(x + gap / 2, y + gap / 2, x + keyW - gap / 2, y + keyH - gap / 2)
                x += keyW
            }
            y += rowH
        }
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val shift = isShiftActive()
        val altGr = isAltGrActive() && keyboardLocale?.hasAltGr == true
        for (row in rows) {
            for (key in row) {
                if (key.kind == KeyKind.GAP) continue
                val pressed = lit(key)
                val isLatched = presses.isLatched(key.code) || (key.kind == KeyKind.FN && fnLatched) ||
                    // A dead key waiting for the next key, when characters are composed here.
                    (key.legends != null && typing.pendingKey === key.legends)
                fill.color = when {
                    pressed -> colorAccent
                    isLatched -> colorAccentDim
                    key.kind == KeyKind.NORMAL -> colorKey
                    else -> colorSpecial
                }
                // Slightly see-through so the painting behind the keyboard shows.
                fill.alpha = if (pressed || isLatched) 255 else 222
                canvas.drawRoundRect(key.rect, radius, radius, fill)
                // Special and modifier keys carry a thin gold-leaf rule, like the buttons.
                val gilded = key.kind != KeyKind.NORMAL && !isLatched
                stroke.strokeWidth = (if (gilded) 1f else 2f) * density
                stroke.color = when {
                    isLatched -> colorAccent
                    gilded -> colorGold
                    else -> colorBorder
                }
                stroke.alpha = when {
                    isLatched -> 255
                    gilded -> 150
                    else -> 110
                }
                canvas.drawRoundRect(key.rect, radius, radius, stroke)

                if (key.kind == KeyKind.LANG) {
                    // A globe and the short code of the layout in use.
                    KeyLegendPainter.languageKey(
                        canvas, key.rect, key.label, text, stroke, if (pressed) colorInk else colorMuted, density
                    )
                    continue
                }
                val fnActive = fnLatched && key.fnLabel != null
                val legends = if (fnActive) key.fnLegends else key.legends
                val label = when {
                    // Space names the layout for a moment after a change.
                    key.code == KeyEvent.KEYCODE_SPACE && key.kind == KeyKind.NORMAL &&
                        SystemClock.uptimeMillis() < spaceNoteUntil -> spaceNote
                    legends != null -> legends.keycap(shift, altGr)
                    fnActive -> key.fnLabel!!
                    shift && key.shifted != null -> key.shifted
                    shift && key.label.length == 1 -> key.label.uppercase()
                    else -> key.label
                }
                val base = minOf(key.rect.height() * 0.36f, key.rect.width() * 0.55f) * labelScale
                text.textSize = if (label.length > 1) {
                    minOf(base * 0.62f, key.rect.width() / (label.length * 0.62f))
                } else {
                    base
                }
                text.color = when {
                    pressed -> colorInk
                    // Dead keys are gold: they type nothing until the next key.
                    legends != null && !isLatched && legends.isDead(legends.shownLevel(shift, altGr)) -> colorGold
                    key.kind == KeyKind.NORMAL || isLatched -> colorText
                    else -> colorMuted
                }
                val cy = key.rect.centerY() - (text.descent() + text.ascent()) / 2
                canvas.drawText(label, key.rect.centerX(), cy, text)
                if (pressed && previews(key)) popups.add(key to label)

                // Small corner hint for what the Fn layer turns this key into.
                if (compact && !fnActive && key.fnLabel != null && !pressed) {
                    hint.textSize = key.rect.height() * 0.19f
                    hint.color = colorMuted
                    canvas.drawText(
                        key.fnLabel,
                        key.rect.right - 4 * density,
                        key.rect.top + hint.textSize + 2 * density,
                        hint
                    )
                }
                // Corner legends: what Shift and AltGr turn the key into.
                if (legends != null && !pressed) {
                    KeyLegendPainter.hints(canvas, key.rect, legends, shift, altGr, hint, colorMuted, colorGold, density)
                }
            }
        }
        // Previews go on top of every key.
        for ((key, label) in popups) drawPopup(canvas, key.rect, label)
        popups.clear()
    }

    override fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                // A new gesture: whatever an earlier one left held (its lift was lost) goes up.
                if (event.actionMasked == MotionEvent.ACTION_DOWN) {
                    handler.removeCallbacks(langLongPress)
                    presses.gestureStarted()
                }
                val index = event.actionIndex
                val key = keyAt(event.getX(index), event.getY(index)) ?: return true
                pointerDown(event.getPointerId(index), key)
                presses.entry(event.getPointerId(index))?.startX = event.getX(index)
            }
            // A finger that slides keeps the key it landed on until it lifts.
            MotionEvent.ACTION_MOVE -> if (spaceSwipe) spaceSwiped(event)
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP ->
                pointerUp(event.getPointerId(event.actionIndex))
            MotionEvent.ACTION_CANCEL -> {
                // A cancelled touch is not a tap, so it must not latch a modifier.
                handler.removeCallbacks(langLongPress)
                presses.cancel()
                invalidate()
            }
        }
        return true
    }

    private fun keyAt(x: Float, y: Float): Key? {
        for (row in rows) {
            for (key in row) {
                if (key.kind == KeyKind.GAP) continue
                // Include the gap so there are no dead strips between keys.
                if (x >= key.rect.left - gap / 2 && x < key.rect.right + gap / 2 &&
                    y >= key.rect.top - gap / 2 && y < key.rect.bottom + gap / 2
                ) {
                    return key
                }
            }
        }
        return null
    }

    private fun pointerDown(pointerId: Int, key: Key) {
        keyFeedback(key, FeedbackEvent.KEY_DOWN)
        if (spaceSwipe && key.kind == KeyKind.NORMAL && key.code == KeyEvent.KEYCODE_SPACE) {
            // Sent when the finger lifts, so that a swipe along the bar changes the layout instead.
            presses.hold(pointerId, key, KeyPresses.Kind.KEY).deferred = true
            invalidate()
            return
        }
        when (key.kind) {
            KeyKind.FN -> {
                fnLatched = !fnLatched
            }
            KeyKind.LANG -> {
                // A tap steps to the next layout, a long press opens the picker.
                langLong = false
                handler.postDelayed(langLongPress, android.view.ViewConfiguration.getLongPressTimeout().toLong())
                presses.hold(pointerId, key)
            }
            // A second tap on a latched modifier lets go of it.
            KeyKind.MODIFIER -> presses.pressModifier(pointerId, key, key.code)
            else -> {
                val code = if (fnLatched && key.fnCode != 0) key.fnCode else key.code
                presses.chord()
                val typed = typing.type(
                    if (code == key.code) key.legends else key.fnLegends,
                    isShiftActive(), isAltGrActive(), commandModifierActive()
                )
                if (typed != null) {
                    // The character itself goes out; no key is held on the PC for it.
                    presses.pressTyped(pointerId, key)
                    typeText(typed)
                    if (code != key.code) fnLatched = false
                } else {
                    presses.pressKey(pointerId, key, code, repeatEnabled)
                }
            }
        }
        invalidate()
    }

    private fun pointerUp(pointerId: Int) {
        val entry = presses.entry(pointerId) ?: return
        keyFeedback(entry.key, FeedbackEvent.KEY_UP)
        if (entry.deferred) {
            presses.remove(pointerId)
            tapSpace(entry.key)
            invalidate()
            return
        }
        if (entry.key.kind == KeyKind.LANG) {
            presses.remove(pointerId)
            handler.removeCallbacks(langLongPress)
            // With a single layout to switch between there is nothing to step to.
            if (!langLong && !cycleLayout(1)) showLayoutPicker()
            invalidate()
            return
        }
        presses.lift(pointerId)
        // Fn is used up only by a key that actually sent its Fn meaning.
        if (fnLatched && entry.kind == KeyPresses.Kind.KEY && entry.key.fnCode != 0 && entry.code == entry.key.fnCode) {
            fnLatched = false
        }
        invalidate()
    }

    /** Lets go of every key the host still believes is held. */
    fun releaseAll() {
        handler.removeCallbacks(langLongPress)
        typing.clear()
        presses.releaseAll()
        stopRepeat()
        fnLatched = false
        afterglow.clear()
        invalidate()
    }

    /**
     * Lets go of latched (sticky) modifiers, as the next key press would. Keyboard and
     * touchpad calls this when a click on the pad has used them.
     */
    fun releaseLatched() {
        if (presses.latchedCodes().isEmpty()) return
        presses.releaseLatched()
        invalidate()
    }

    override fun onDetachedFromWindow() {
        HostKeyboardLayout.removeListener(hostLayoutChanged)
        releaseAll()
        super.onDetachedFromWindow()
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        if (!isInEditMode) HostKeyboardLayout.addListener(hostLayoutChanged)
    }

    // The screen went to the background or this view (or a parent) was hidden: nothing may
    // stay held on the PC while no finger can be on the key.
    override fun onWindowVisibilityChanged(visibility: Int) {
        super.onWindowVisibilityChanged(visibility)
        if (visibility != VISIBLE) releaseAll()
    }

    override fun onVisibilityAggregated(isVisible: Boolean) {
        super.onVisibilityAggregated(isVisible)
        if (!isVisible) releaseAll()
    }

    /** The PC switched its layout: with "Match the PC", the legends follow at once. */
    private val hostLayoutChanged: () -> Unit = { post { followHostLayout() } }

    private fun followHostLayout() {
        if (!isAttachedToWindow) return
        val prefs = androidx.preference.PreferenceManager.getDefaultSharedPreferences(context)
        val resolved = KeyboardLocaleSet.current(context, prefs, localeMode) ?: return
        val swap = KeyOutput.swaps(
            BoardOptions.from(prefs, resolved.layout, layoutMode).style == KeyboardStyle.APPLE,
            BoardOptions.hostIsMac(prefs.getString(BoardOptions.PREF_HOST_OS, BoardOptions.AUTO), HostKeyboardLayout.os),
            prefs.getString(BoardOptions.PREF_COMMAND_AS, KeyOutput.COMMAND_AS_CTRL)
        )
        if (resolved.layout === keyboardLocale && swap == output.swapCommand) return
        // Modifiers held for the old layout are let go before the legends change.
        releaseAll()
        val changed = resolved.layout !== keyboardLocale
        keyboardLocale = resolved.layout
        boardOptions = BoardOptions.from(prefs, resolved.layout, layoutMode)
        output.swapCommand = swap
        if (changed) {
            spaceNote = resolved.layout.name
            spaceNoteUntil = SystemClock.uptimeMillis() + SPACE_NOTE_MS
            postInvalidateDelayed(SPACE_NOTE_MS + 16L)
        }
        invalidate()
    }

    private fun isShiftActive(): Boolean {
        val shiftHeld = presses.entries().any {
            it.code == KeyEvent.KEYCODE_SHIFT_LEFT || it.code == KeyEvent.KEYCODE_SHIFT_RIGHT
        }
        return shiftHeld || presses.isLatched(KeyEvent.KEYCODE_SHIFT_LEFT) ||
            presses.isLatched(KeyEvent.KEYCODE_SHIFT_RIGHT)
    }

    /** The third-level key: the right Alt, and on a macOS layout either Option key. */
    private fun isLevel3(code: Int): Boolean = code == KeyEvent.KEYCODE_ALT_RIGHT ||
        (code == KeyEvent.KEYCODE_ALT_LEFT && keyboardLocale?.apple == true)

    private fun isAltGrActive(): Boolean =
        presses.entries().any { isLevel3(it.code) } || presses.latchedCodes().any { isLevel3(it) }

    private fun isLevelModifier(code: Int): Boolean = code == KeyEvent.KEYCODE_SHIFT_LEFT ||
        code == KeyEvent.KEYCODE_SHIFT_RIGHT || isLevel3(code)

    /** Ctrl, the left Alt or Win is down: the key is part of a shortcut and goes out by position. */
    private fun commandModifierActive(): Boolean =
        presses.entries().any { it.modifier && it.code != 0 && !isLevelModifier(it.code) } ||
            presses.latchedCodes().any { !isLevelModifier(it) }

    /**
     * Sends a character itself. Shift and AltGr only chose the character, so they are let go
     * on the PC around it and pressed again after, as they are still down here.
     */
    private fun sendTyped(text: String) {
        val down = presses.entries().filter { it.modifier && isLevelModifier(it.code) }
            .map { it.code } + presses.latchedCodes().filter { isLevelModifier(it) }
        for (code in down) emit(code, false)
        typing.send(text)
        for (code in down) emit(code, true)
    }

    private fun typeText(text: String) {
        stopRepeat()
        if (text.isEmpty()) return
        sendTyped(text)
        if (!repeatEnabled) return
        repeatText = text
        handler.postDelayed(repeatRunnable, repeatDelayMs)
    }

    private fun emit(code: Int, down: Boolean) {
        listener?.onKey(output.send(code, down), down)
    }

    /** Space let go without a swipe, with "Swipe on Space" on: the press and release go out now. */
    private fun tapSpace(key: Key) {
        presses.chord()
        val typed = typing.type(key.legends, isShiftActive(), isAltGrActive(), commandModifierActive())
        if (typed == null) {
            emit(key.code, true)
            emit(key.code, false)
        } else if (typed.isNotEmpty()) {
            sendTyped(typed)
        }
        presses.releaseLatched()
    }

    /** A swipe along Space: to the right for the next layout, to the left for the one before. */
    private fun spaceSwiped(event: MotionEvent) {
        for (i in 0 until event.pointerCount) {
            val id = event.getPointerId(i)
            val entry = presses.entry(id) ?: continue
            if (!entry.deferred) continue
            val dx = event.getX(i) - entry.startX
            if (kotlin.math.abs(dx) < SPACE_SWIPE_DP * density) continue
            presses.remove(id)
            if (!cycleLayout(if (dx > 0) 1 else -1)) invalidate()
            return
        }
    }

    /**
     * Changes the keyboard language at once, without a new session. Every key and modifier
     * still down is let go first, the choice is stored for this mode, the board is rebuilt to
     * fit the frame, and Space names the new layout for a moment.
     */
    fun switchLayout(id: String) {
        val prefs = androidx.preference.PreferenceManager.getDefaultSharedPreferences(context)
        releaseAll()
        KeyboardSwitcher.store(prefs, localeMode, id)
        applyPrefs(prefs)
        spaceNote = keyboardLocale?.name.orEmpty()
        spaceNoteUntil = SystemClock.uptimeMillis() + SPACE_NOTE_MS
        postInvalidateDelayed(SPACE_NOTE_MS + 16L)
        invalidate()
    }

    /**
     * Steps to the next (or, with -1, the previous) of the layouts chosen in "Layouts to
     * switch between". False when there is no other layout to step to.
     */
    fun cycleLayout(step: Int = 1): Boolean {
        val prefs = androidx.preference.PreferenceManager.getDefaultSharedPreferences(context)
        val set = KeyboardLocaleSet.get(context)
        val locale = resources.configuration.locales[0]
        val enabled = KeyboardSwitcher.enabled(
            prefs.getString(KeyboardSwitcher.PREF_ENABLED, ""), keyboardLocale?.id,
            set.forLocale(locale.language, locale.country, locale.script)?.id
        ) { set.byId(it) != null }
        val next = KeyboardSwitcher.next(enabled, keyboardLocale?.id, step) ?: return false
        if (next == keyboardLocale?.id) return false
        switchLayout(next)
        return true
    }

    /** The picker over the keyboard: layouts, physical form, style and size. */
    fun showLayoutPicker() {
        releaseAll()
        com.supermarsx.uberdisplay.settings.KeyboardLocaleUi.showSwitcher(this)
    }

    private fun startRepeat(code: Int) {
        stopRepeat()
        if (!repeatEnabled) return
        repeatCode = code
        handler.postDelayed(repeatRunnable, repeatDelayMs)
    }

    private fun stopRepeat() {
        repeatCode = 0
        repeatText = null
        repeating = false
        handler.removeCallbacks(repeatRunnable)
    }

    private fun classOf(key: Key): KeyClass =
        KeyClass.of(key.kind == KeyKind.MODIFIER || key.kind == KeyKind.FN, key.code)

    /** Vibration and sound for [event] on [key]; a key let go stays lit for the set time. */
    private fun keyFeedback(key: Key?, event: FeedbackEvent) {
        key ?: return
        val visual = KeyFeedback.perform(
            context, event, classOf(key), feedbackSettings, key.kind == KeyKind.NORMAL
        ).visual
        if (event == FeedbackEvent.KEY_UP && visual.durationMs > 0) {
            afterglow.released(key, SystemClock.uptimeMillis(), visual.durationMs)
            postInvalidateDelayed(visual.durationMs + 16L)
        }
    }

    /** True while [key] is drawn pressed: held, or let go a moment ago. Never with the visual off. */
    private fun lit(key: Key): Boolean = feedbackSettings.visual != VisualKind.NONE &&
        (presses.entries().any { it.key === key } || afterglow.lit(key, SystemClock.uptimeMillis()))

    /** Only character keys get a popup preview; the others are lit. */
    private fun previews(key: Key): Boolean = feedbackSettings.visual == VisualKind.POPUP &&
        key.kind == KeyKind.NORMAL && classOf(key) == KeyClass.NORMAL

    /** The enlarged copy of a pressed key, above it where there is room. */
    private fun drawPopup(canvas: Canvas, key: RectF, label: String) {
        if (label.isBlank()) return
        val w = maxOf(key.width() * 1.25f, 44f * density)
        val h = maxOf(key.height() * 1.05f, 44f * density)
        val left = (key.centerX() - w / 2).coerceIn(0f, maxOf(0f, width - w))
        val top = (key.top - h - gap).coerceAtLeast(0f)
        popupRect.set(left, top, left + w, top + h)
        fill.color = colorAccent
        fill.alpha = 255
        canvas.drawRoundRect(popupRect, radius, radius, fill)
        stroke.strokeWidth = density
        stroke.color = colorGold
        stroke.alpha = 255
        canvas.drawRoundRect(popupRect, radius, radius, stroke)
        text.color = colorInk
        text.textSize = minOf(h * 0.5f, w / (label.length * 0.62f)) * labelScale.coerceAtMost(1.2f)
        val cy = popupRect.centerY() - (text.descent() + text.ascent()) / 2
        canvas.drawText(label, popupRect.centerX(), cy, text)
    }

    companion object {
        const val MAX_KEY_ASPECT = 1.5f
        private const val SPACE_NOTE_MS = 1500L
        private const val SPACE_SWIPE_DP = 48f
    }

    /** Reads every on-screen keyboard setting; both keyboard screens call this on resume. */
    fun applyPrefs(prefs: android.content.SharedPreferences) {
        feedbackSettings = KeyFeedback.settings(prefs)
        if (!isInEditMode) KeyFeedback.prepare(context, feedbackSettings)
        stickyModifiers = prefs.getBoolean("kbd_sticky_mods", true)
        presses.sticky = stickyModifiers
        repeatEnabled = prefs.getBoolean("kbd_repeat", true)
        repeatDelayMs = prefs.getInt("kbd_repeat_delay", 420).toLong()
        repeatIntervalMs = prefs.getInt("kbd_repeat_interval", 45).toLong()
        labelScale = prefs.getInt("kbd_label_scale", 100) / 100f
        layoutMode = prefs.getString("kbd_layout", "auto") ?: "auto"
        val locale = if (isInEditMode) null else KeyboardLocaleSet.current(context, prefs, localeMode)?.layout
        keyboardLocale = locale
        boardOptions = BoardOptions.from(prefs, locale, layoutMode)
        output.swapCommand = KeyOutput.swaps(
            boardOptions.style == KeyboardStyle.APPLE,
            BoardOptions.hostIsMac(prefs.getString(BoardOptions.PREF_HOST_OS, BoardOptions.AUTO), HostKeyboardLayout.os),
            prefs.getString(BoardOptions.PREF_COMMAND_AS, KeyOutput.COMMAND_AS_CTRL)
        )
        spaceSwipe = prefs.getBoolean(KeyboardSwitcher.PREF_SPACE_SWIPE, false)
        typing.characters = prefs.getBoolean(KeyboardLocaleSet.PREF_TYPE_CHARS, false)
    }
}
