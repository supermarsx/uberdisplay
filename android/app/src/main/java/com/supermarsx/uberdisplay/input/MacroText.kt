package com.supermarsx.uberdisplay.input

import android.view.KeyEvent

/**
 * Text typed by a macro pad button. A host that takes `TextInput` gets the characters as
 * they are. For any other host the text is turned into key presses, which can only say what
 * a US keyboard can: the letters a to z, digits, space, Enter, Tab and the ASCII
 * punctuation. Everything else (accented letters, other scripts, emoji) cannot be typed that
 * way, and what the keys produce follows the keyboard layout chosen on the PC.
 */
object MacroText {
    /** The key presses for [text], and the characters that have no key. */
    class Plan(val steps: List<List<Int>>, val untyped: String)

    private const val SHIFT = KeyEvent.KEYCODE_SHIFT_LEFT

    private val plain: Map<Char, Int> = buildMap {
        for (c in 'a'..'z') put(c, KeyEvent.KEYCODE_A + (c - 'a'))
        for (d in '0'..'9') put(d, KeyEvent.KEYCODE_0 + (d - '0'))
        put(' ', KeyEvent.KEYCODE_SPACE)
        put('\n', KeyEvent.KEYCODE_ENTER)
        put('\t', KeyEvent.KEYCODE_TAB)
        put('-', KeyEvent.KEYCODE_MINUS)
        put('=', KeyEvent.KEYCODE_EQUALS)
        put('[', KeyEvent.KEYCODE_LEFT_BRACKET)
        put(']', KeyEvent.KEYCODE_RIGHT_BRACKET)
        put('\\', KeyEvent.KEYCODE_BACKSLASH)
        put(';', KeyEvent.KEYCODE_SEMICOLON)
        put('\'', KeyEvent.KEYCODE_APOSTROPHE)
        put(',', KeyEvent.KEYCODE_COMMA)
        put('.', KeyEvent.KEYCODE_PERIOD)
        put('/', KeyEvent.KEYCODE_SLASH)
        put('`', KeyEvent.KEYCODE_GRAVE)
    }

    /** The character Shift makes of each key on a US keyboard. */
    private val shifted: Map<Char, Char> = mapOf(
        '!' to '1', '@' to '2', '#' to '3', '$' to '4', '%' to '5', '^' to '6', '&' to '7', '*' to '8',
        '(' to '9', ')' to '0', '_' to '-', '+' to '=', '{' to '[', '}' to ']', '|' to '\\', ':' to ';',
        '"' to '\'', '<' to ',', '>' to '.', '?' to '/', '~' to '`'
    )

    fun plan(text: String): Plan {
        val steps = ArrayList<List<Int>>()
        val untyped = StringBuilder()
        var index = 0
        while (index < text.length) {
            val c = text[index]
            index += 1
            // Windows line ends are one Enter.
            if (c == '\r') continue
            val direct = plain[c]
            val upper = if (c in 'A'..'Z') plain[c.lowercaseChar()] else shifted[c]?.let { plain[it] }
            when {
                direct != null -> steps.add(listOf(direct))
                upper != null -> steps.add(listOf(SHIFT, upper))
                else -> {
                    untyped.append(c)
                    // Both halves of a character outside the basic plane stay together.
                    if (c.isHighSurrogate() && index < text.length && text[index].isLowSurrogate()) {
                        untyped.append(text[index])
                        index += 1
                    }
                }
            }
        }
        return Plan(steps, untyped.toString())
    }

    /** [text] cut into pieces of at most [maxBytes] of UTF-8, never inside a character. */
    fun chunks(text: String, maxBytes: Int): List<String> {
        val out = ArrayList<String>()
        val piece = StringBuilder()
        var bytes = 0
        var index = 0
        while (index < text.length) {
            val cp = text.codePointAt(index)
            val size = when {
                cp < 0x80 -> 1
                cp < 0x800 -> 2
                cp < 0x10000 -> 3
                else -> 4
            }
            if (bytes + size > maxBytes && piece.isNotEmpty()) {
                out.add(piece.toString())
                piece.setLength(0)
                bytes = 0
            }
            piece.appendCodePoint(cp)
            bytes += size
            index += Character.charCount(cp)
        }
        if (piece.isNotEmpty()) out.add(piece.toString())
        return out
    }
}
