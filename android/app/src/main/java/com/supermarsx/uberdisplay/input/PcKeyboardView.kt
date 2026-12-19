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

    private class Held(val key: Key, val sentCode: Int) {
        var usedAsChord = false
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

    /** auto, full, tkl, 75, 60, numpad or phone. Auto picks by the width available. */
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

    /** "Type the characters shown": decides per key press between a character and a position. */
    private val typing = KeyTyping(RemoteText)
    private var repeatText: String? = null

    private var rows: List<List<Key>> = emptyList()
    private var rowWeights: FloatArray = FloatArray(0)
    private var compact = false

    private val held = HashMap<Int, Held>()
    private val latched = HashMap<Int, Key>()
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
                held.values.firstOrNull { it.sentCode == repeatCode }?.key,
                if (repeating) FeedbackEvent.REPEAT else FeedbackEvent.REPEAT_START
            )
            repeating = true
            listener?.onKey(repeatCode, true)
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
        rows = KeyboardLocalizer.localize(KeyboardLayouts.build(wanted), wanted, keyboardLocale)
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
                val isLatched = latched.containsKey(key.code) || (key.kind == KeyKind.FN && fnLatched) ||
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

                val fnActive = fnLatched && key.fnLabel != null
                val legends = if (fnActive) key.fnLegends else key.legends
                val label = when {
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
                val index = event.actionIndex
                val key = keyAt(event.getX(index), event.getY(index)) ?: return true
                pointerDown(event.getPointerId(index), key)
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_POINTER_UP ->
                pointerUp(event.getPointerId(event.actionIndex))
            MotionEvent.ACTION_CANCEL -> {
                // A cancelled touch is not a tap, so it must not latch a modifier.
                stopRepeat()
                for (entry in held.values) {
                    if (entry.sentCode != 0) emit(entry.sentCode, false)
                }
                held.clear()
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
        when (key.kind) {
            KeyKind.FN -> {
                fnLatched = !fnLatched
            }
            KeyKind.MODIFIER -> {
                if (latched.remove(key.code) != null) {
                    // Second tap on a latched modifier lets go of it.
                    emit(key.code, false)
                    held[pointerId] = Held(key, 0)
                } else {
                    emit(key.code, true)
                    held[pointerId] = Held(key, key.code)
                }
            }
            else -> {
                val code = if (fnLatched && key.fnCode != 0) key.fnCode else key.code
                for (other in held.values) {
                    if (other.key.kind == KeyKind.MODIFIER) other.usedAsChord = true
                }
                val typed = typing.type(
                    if (code == key.code) key.legends else key.fnLegends,
                    isShiftActive(), isAltGrActive(), commandModifierActive()
                )
                if (typed != null) {
                    // The character itself goes out; no key is held on the PC for it.
                    typeText(typed)
                    if (code != key.code) fnLatched = false
                    held[pointerId] = Held(key, 0)
                } else {
                    emit(code, true)
                    held[pointerId] = Held(key, code)
                    startRepeat(code)
                }
            }
        }
        invalidate()
    }

    private fun pointerUp(pointerId: Int) {
        val entry = held.remove(pointerId) ?: return
        keyFeedback(entry.key, FeedbackEvent.KEY_UP)
        when (entry.key.kind) {
            KeyKind.FN -> Unit
            KeyKind.MODIFIER -> {
                if (entry.sentCode != 0) {
                    if (stickyModifiers && !entry.usedAsChord) {
                        latched[entry.key.code] = entry.key
                    } else {
                        emit(entry.sentCode, false)
                    }
                }
            }
            else -> {
                if (repeatCode == entry.sentCode) stopRepeat()
                if (entry.sentCode != 0) emit(entry.sentCode, false)
                // A latched modifier applies to exactly one key press.
                for (key in latched.values.toList()) emit(key.code, false)
                latched.clear()
                // Fn is used up only by a key that actually sent its Fn meaning.
                if (fnLatched && entry.key.fnCode != 0 && entry.sentCode == entry.key.fnCode) {
                    fnLatched = false
                }
            }
        }
        invalidate()
    }

    /** Lets go of every key the host still believes is held. */
    fun releaseAll() {
        stopRepeat()
        typing.clear()
        for (entry in held.values) {
            if (entry.sentCode != 0) emit(entry.sentCode, false)
        }
        held.clear()
        for (key in latched.values) emit(key.code, false)
        latched.clear()
        fnLatched = false
        afterglow.clear()
        invalidate()
    }

    /**
     * Lets go of latched (sticky) modifiers, as the next key press would. Keyboard and
     * touchpad calls this when a click on the pad has used them.
     */
    fun releaseLatched() {
        if (latched.isEmpty()) return
        for (key in latched.values.toList()) emit(key.code, false)
        latched.clear()
        invalidate()
    }

    override fun onDetachedFromWindow() {
        releaseAll()
        super.onDetachedFromWindow()
    }

    private fun isShiftActive(): Boolean {
        val shiftHeld = held.values.any {
            it.sentCode == KeyEvent.KEYCODE_SHIFT_LEFT || it.sentCode == KeyEvent.KEYCODE_SHIFT_RIGHT
        }
        return shiftHeld || latched.containsKey(KeyEvent.KEYCODE_SHIFT_LEFT) ||
            latched.containsKey(KeyEvent.KEYCODE_SHIFT_RIGHT)
    }

    private fun isAltGrActive(): Boolean =
        held.values.any { it.sentCode == KeyEvent.KEYCODE_ALT_RIGHT } || latched.containsKey(KeyEvent.KEYCODE_ALT_RIGHT)

    private fun isLevelModifier(code: Int): Boolean = code == KeyEvent.KEYCODE_SHIFT_LEFT ||
        code == KeyEvent.KEYCODE_SHIFT_RIGHT || code == KeyEvent.KEYCODE_ALT_RIGHT

    /** Ctrl, the left Alt or Win is down: the key is part of a shortcut and goes out by position. */
    private fun commandModifierActive(): Boolean =
        held.values.any { it.key.kind == KeyKind.MODIFIER && it.sentCode != 0 && !isLevelModifier(it.sentCode) } ||
            latched.keys.any { !isLevelModifier(it) }

    /**
     * Sends a character itself. Shift and AltGr only chose the character, so they are let go
     * on the PC around it and pressed again after, as they are still down here.
     */
    private fun sendTyped(text: String) {
        val down = held.values.filter { it.key.kind == KeyKind.MODIFIER && isLevelModifier(it.sentCode) }
            .map { it.sentCode } + latched.keys.filter { isLevelModifier(it) }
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
        listener?.onKey(code, down)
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
        (held.values.any { it.key === key } || afterglow.lit(key, SystemClock.uptimeMillis()))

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
    }

    /** Reads every on-screen keyboard setting; both keyboard screens call this on resume. */
    fun applyPrefs(prefs: android.content.SharedPreferences) {
        feedbackSettings = KeyFeedback.settings(prefs)
        if (!isInEditMode) KeyFeedback.prepare(context, feedbackSettings)
        stickyModifiers = prefs.getBoolean("kbd_sticky_mods", true)
        repeatEnabled = prefs.getBoolean("kbd_repeat", true)
        repeatDelayMs = prefs.getInt("kbd_repeat_delay", 420).toLong()
        repeatIntervalMs = prefs.getInt("kbd_repeat_interval", 45).toLong()
        labelScale = prefs.getInt("kbd_label_scale", 100) / 100f
        layoutMode = prefs.getString("kbd_layout", "auto") ?: "auto"
        keyboardLocale = if (isInEditMode) null else KeyboardLocaleSet.current(context, prefs)?.layout
        typing.characters = prefs.getBoolean(KeyboardLocaleSet.PREF_TYPE_CHARS, false)
    }
}
