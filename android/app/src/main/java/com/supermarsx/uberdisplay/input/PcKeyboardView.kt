package com.supermarsx.uberdisplay.input

import android.content.Context
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import android.graphics.Typeface
import android.media.AudioManager
import android.os.Handler
import android.os.Looper
import android.util.AttributeSet
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import androidx.core.content.ContextCompat
import com.supermarsx.uberdisplay.R

/**
 * A full PC keyboard drawn on a canvas. Keys are positional (US ANSI labels); the host turns
 * each Android keycode into a scan code, so the characters typed follow the PC's own layout.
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
        val rect = RectF()
    }

    private class Held(val key: Key, val sentCode: Int) {
        var usedAsChord = false
    }

    var listener: Listener? = null
    var hapticsEnabled = true
    var soundEnabled = false
    var stickyModifiers = true
    var repeatEnabled = true
    var repeatDelayMs = 420L
    var repeatIntervalMs = 45L

    /** light, normal or strong. */
    var hapticStrength = "normal"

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

    private var rows: List<List<Key>> = emptyList()
    private var rowWeights: FloatArray = FloatArray(0)
    private var compact = false

    private val held = HashMap<Int, Held>()
    private val latched = HashMap<Int, Key>()
    private var fnLatched = false

    private val handler = Handler(Looper.getMainLooper())
    private var repeatCode = 0
    private val repeatRunnable = object : Runnable {
        override fun run() {
            if (repeatCode == 0) return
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

    private val audio by lazy {
        context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager
    }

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
        rows = KeyboardLayouts.build(wanted).map { row -> row.map { Key(it) } }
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
        for (row in rows) {
            for (key in row) {
                if (key.kind == KeyKind.GAP) continue
                val pressed = held.values.any { it.key === key }
                val isLatched = latched.containsKey(key.code) || (key.kind == KeyKind.FN && fnLatched)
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
                val label = when {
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
                    key.kind == KeyKind.NORMAL || isLatched -> colorText
                    else -> colorMuted
                }
                val cy = key.rect.centerY() - (text.descent() + text.ascent()) / 2
                canvas.drawText(label, key.rect.centerX(), cy, text)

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
            }
        }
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
        feedback()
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
                emit(code, true)
                held[pointerId] = Held(key, code)
                startRepeat(code)
            }
        }
        invalidate()
    }

    private fun pointerUp(pointerId: Int) {
        val entry = held.remove(pointerId) ?: return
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
                emit(entry.sentCode, false)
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
        for (entry in held.values) {
            if (entry.sentCode != 0) emit(entry.sentCode, false)
        }
        held.clear()
        for (key in latched.values) emit(key.code, false)
        latched.clear()
        fnLatched = false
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
        handler.removeCallbacks(repeatRunnable)
    }

    private fun feedback() {
        if (hapticsEnabled) {
            performHapticFeedback(
                hapticConstant(hapticStrength),
                HapticFeedbackConstants.FLAG_IGNORE_VIEW_SETTING
            )
        }
        if (soundEnabled) {
            audio?.playSoundEffect(AudioManager.FX_KEYPRESS_STANDARD, 0.5f)
        }
    }

    companion object {
        const val MAX_KEY_ASPECT = 1.5f

        /** The vibration Android plays for each strength of the "Vibration strength" setting. */
        fun hapticConstant(strength: String?): Int = when (strength) {
            "light" -> HapticFeedbackConstants.CLOCK_TICK
            "strong" -> HapticFeedbackConstants.LONG_PRESS
            else -> HapticFeedbackConstants.KEYBOARD_TAP
        }
    }

    /** Reads every on-screen keyboard setting; both keyboard screens call this on resume. */
    fun applyPrefs(prefs: android.content.SharedPreferences) {
        hapticsEnabled = prefs.getBoolean("kbd_haptics", true)
        hapticStrength = prefs.getString("kbd_haptic_strength", "normal") ?: "normal"
        soundEnabled = prefs.getBoolean("kbd_sound", false)
        stickyModifiers = prefs.getBoolean("kbd_sticky_mods", true)
        repeatEnabled = prefs.getBoolean("kbd_repeat", true)
        repeatDelayMs = prefs.getInt("kbd_repeat_delay", 420).toLong()
        repeatIntervalMs = prefs.getInt("kbd_repeat_interval", 45).toLong()
        labelScale = prefs.getInt("kbd_label_scale", 100) / 100f
        layoutMode = prefs.getString("kbd_layout", "auto") ?: "auto"
    }
}
