package com.supermarsx.uberdisplay.input

import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.RectF
import java.text.Normalizer

/** Dead keys: what a dead key followed by another key types when the device composes it. */
object DeadKeys {
    /** What a dead key shows, and the combining mark it stands for. */
    private val COMBINING = mapOf(
        "`" to "\u0300", "\u00B4" to "\u0301", "'" to "\u0301", "^" to "\u0302", "\u02C6" to "\u0302",
        "~" to "\u0303", "\u02DC" to "\u0303", "\u00AF" to "\u0304", "\u02D8" to "\u0306",
        "\u02D9" to "\u0307", "\u00A8" to "\u0308", "\"" to "\u0308", "\u02DA" to "\u030A",
        "\u00B0" to "\u030A", "\u02DD" to "\u030B", "\u02C7" to "\u030C", "\u00B8" to "\u0327",
        "\u02DB" to "\u0328", "\u0384" to "\u0301", "\u0385" to "\u0308\u0301"
    )

    /** The stroke has no Unicode composition, so its letters are listed. */
    private val STROKE = mapOf(
        "o" to "\u00F8", "O" to "\u00D8", "l" to "\u0142", "L" to "\u0141", "d" to "\u0111",
        "D" to "\u0110", "h" to "\u0127", "H" to "\u0126", "t" to "\u0167", "T" to "\u0166",
        "b" to "\u0180", "g" to "\u01E5", "G" to "\u01E4", "z" to "\u01B6", "Z" to "\u01B5",
        "i" to "\u0268", "u" to "\u0289"
    )

    /**
     * [dead] followed by [next]. A combination the layout lists ([exceptions]) wins; a space
     * or the dead key again gives the mark on its own; otherwise the two are composed the
     * Unicode way, and when no single character results both are typed, as Windows does.
     */
    fun compose(dead: String, next: String, exceptions: Map<String, String> = emptyMap()): String {
        exceptions[dead + next]?.let { return it }
        if (next == " " || next == dead) return dead
        if (dead == "\u0338") STROKE[next]?.let { return it }
        val mark = COMBINING[dead] ?: dead.takeIf { isMark(it) }
        if (mark != null) {
            val composed = Normalizer.normalize(next + mark, Normalizer.Form.NFC)
            if (composed.codePointCount(0, composed.length) == 1) return composed
        }
        return dead + next
    }

    private fun isMark(text: String): Boolean = text.isNotEmpty() &&
        when (Character.getType(text.codePointAt(0)).toByte()) {
            Character.NON_SPACING_MARK, Character.COMBINING_SPACING_MARK, Character.ENCLOSING_MARK -> true
            else -> false
        }
}

/** Where typed characters go. */
interface TextSender {
    /** True while a host that accepts typed characters is connected. */
    fun acceptsText(): Boolean

    fun sendText(text: String): Boolean
}

/**
 * "Type the characters shown": decides, for each key press, whether the character on the key
 * is sent itself or the key goes out by position as usual, and composes dead keys on the
 * device. No Android types, so it runs in plain JVM tests.
 */
class KeyTyping(private val sender: TextSender) {
    var layout: KeyboardLocale? = null
        set(value) {
            if (field !== value) clear()
            field = value
        }

    /** The "Type the characters shown" setting. It only takes effect with a host that accepts text. */
    var characters = false
        set(value) {
            if (!value) clear()
            field = value
        }

    private var pendingDead: String? = null

    /** The key whose dead key is waiting for the next key, for drawing. */
    var pendingKey: KeyLegends? = null
        private set

    fun active(): Boolean = characters && layout != null && sender.acceptsText()

    fun clear() {
        pendingDead = null
        pendingKey = null
    }

    /**
     * What a key press types. Null: send the key by position (the mode is off, the key has no
     * character, or a command modifier such as Ctrl, Alt or Win is down, so shortcuts stay
     * shortcuts). Empty: a dead key now waits for the next key. Otherwise the text to send.
     */
    fun type(legends: KeyLegends?, shift: Boolean, altGr: Boolean, command: Boolean): String? {
        val current = layout
        if (!active() || current == null) {
            clear()
            return null
        }
        if (legends == null || command || (altGr && !current.hasAltGr)) {
            clear()
            return null
        }
        val level = legends.level(shift, altGr)
        val text = legends.text(level)
        if (text.isEmpty()) {
            clear()
            return null
        }
        val dead = pendingDead
        if (dead != null) {
            clear()
            return DeadKeys.compose(dead, text, current.deadExceptions)
        }
        if (legends.isDead(level)) {
            pendingDead = text
            pendingKey = legends
            return ""
        }
        // A plain space stays a key: it also scrolls, pauses and confirms.
        if (text == " ") return null
        return text
    }

    fun send(text: String): Boolean = text.isEmpty() || sender.sendText(text)
}

/** Draws the small corner legends of a key: Shift at the top left, AltGr at the bottom right. */
object KeyLegendPainter {
    fun hints(
        canvas: Canvas,
        rect: RectF,
        legends: KeyLegends,
        shift: Boolean,
        altGr: Boolean,
        paint: Paint,
        color: Int,
        deadColor: Int,
        density: Float
    ) {
        val size = rect.height() * 0.19f
        if (size < 6f * density) return
        val align = paint.textAlign
        paint.textSize = size
        val inset = 4 * density
        // What Shift turns the key into, unless it is just the capital letter.
        if (!shift && !altGr && !legends.isLetterPair && legends.text(1).isNotEmpty() &&
            legends.text(1) != legends.text(0)
        ) {
            paint.textAlign = Paint.Align.LEFT
            paint.color = if (legends.isDead(1)) deadColor else color
            canvas.drawText(KeyLegends.display(legends.text(1)), rect.left + inset, rect.top + size + 2 * density, paint)
        }
        // What AltGr adds at the current Shift state.
        val third = legends.level(shift, true)
        if (!altGr && legends.text(third).isNotEmpty()) {
            paint.textAlign = Paint.Align.RIGHT
            paint.color = if (legends.isDead(third)) deadColor else color
            canvas.drawText(KeyLegends.display(legends.text(third)), rect.right - inset, rect.bottom - inset, paint)
        }
        paint.textAlign = align
    }

    private val oval = RectF()

    /**
     * The language key: a globe drawn in lines above the short code of the layout, such as
     * `DE`. [text] is a centred text paint, [line] a stroke paint; both are left changed.
     */
    fun languageKey(canvas: Canvas, rect: RectF, code: String, text: Paint, line: Paint, color: Int, density: Float) {
        val r = minOf(rect.height() * 0.17f, rect.width() * 0.22f)
        val cx = rect.centerX()
        val cy = rect.top + rect.height() * 0.36f
        line.strokeWidth = maxOf(1f, density)
        line.color = color
        line.alpha = 255
        canvas.drawCircle(cx, cy, r, line)
        oval.set(cx - r * 0.45f, cy - r, cx + r * 0.45f, cy + r)
        canvas.drawOval(oval, line)
        canvas.drawLine(cx - r, cy, cx + r, cy, line)
        if (code.isEmpty()) return
        text.color = color
        text.textSize = minOf(rect.height() * 0.24f, rect.width() / (code.length * 0.8f))
        canvas.drawText(code, cx, rect.top + rect.height() * 0.84f, text)
    }
}
