package com.supermarsx.uberdisplay.input

import android.view.KeyEvent

/**
 * Turns a US key arrangement of any size into the board of a keyboard language: the legends
 * of that language on every key, the extra keys of ISO, ABNT and JIS boards, the tall Enter,
 * and the input-method keys of Japanese and Korean. Key positions never move or mirror, also
 * for right-to-left scripts: a key keeps the code of its position, only its legend changes.
 */
object KeyboardLocalizer {
    /**
     * The extra ISO key between the left Shift and Z. Android has no keycode for it (its own
     * key maps give it the code of the backslash key), so it goes out as a PC scan code:
     * `Keyboard.keyIndex` values `0x1000..0x10FF` are `0x1000 | set-1 scan code` (spec.md §7.5).
     */
    const val KEY_ISO_EXTRA = 0x1000 or 0x56

    /** The Android keycode sent for each ISO 9995 position. */
    val POSITION_CODES: Map<String, Int> = LinkedHashMap<String, Int>().apply {
        put("E00", KeyEvent.KEYCODE_GRAVE)
        for (n in 1..9) put("E0$n", KeyEvent.KEYCODE_0 + n)
        put("E10", KeyEvent.KEYCODE_0)
        put("E11", KeyEvent.KEYCODE_MINUS)
        put("E12", KeyEvent.KEYCODE_EQUALS)
        put("E13", KeyEvent.KEYCODE_YEN)
        "qwertyuiop".forEachIndexed { i, c -> put(position('D', i + 1), letter(c)) }
        put("D11", KeyEvent.KEYCODE_LEFT_BRACKET)
        put("D12", KeyEvent.KEYCODE_RIGHT_BRACKET)
        "asdfghjkl".forEachIndexed { i, c -> put(position('C', i + 1), letter(c)) }
        put("C10", KeyEvent.KEYCODE_SEMICOLON)
        put("C11", KeyEvent.KEYCODE_APOSTROPHE)
        put("C12", KeyEvent.KEYCODE_BACKSLASH)
        put("B00", KEY_ISO_EXTRA)
        "zxcvbnm".forEachIndexed { i, c -> put(position('B', i + 1), letter(c)) }
        put("B08", KeyEvent.KEYCODE_COMMA)
        put("B09", KeyEvent.KEYCODE_PERIOD)
        put("B10", KeyEvent.KEYCODE_SLASH)
        put("B11", KeyEvent.KEYCODE_RO)
    }

    private val CODE_POSITIONS: Map<Int, String> = POSITION_CODES.entries.associate { it.value to it.key }

    private val SPACE = KeyLegends(listOf(" ", " ", "", ""))

    private fun position(row: Char, n: Int) = row + n.toString().padStart(2, '0')

    private fun letter(c: Char) = KeyEvent.KEYCODE_A + (c - 'a')

    /** The position a keycode sits at, or null for keys a keyboard language does not label. */
    fun positionOf(code: Int): String? = CODE_POSITIONS[code]

    /**
     * [rows] as built by [KeyboardLayouts.build] for the size [size], localized for [layout].
     * Without a layout, and for the number pad, the rows come back unchanged.
     */
    fun localize(rows: List<List<KeySpec>>, size: String, layout: KeyboardLocale?): List<List<KeySpec>> {
        if (layout == null || size == "numpad") return rows
        val shaped = rows.map { it.toMutableList() }
        if (shaped.any { row -> row.any { it.kind == KeyKind.FN } } && size == "phone") {
            phoneExtras(shaped, layout)
        } else {
            reshape(shaped, layout)
        }
        return shaped.map { row -> row.map { relabel(it, layout) } }
    }

    private fun reshape(rows: List<MutableList<KeySpec>>, layout: KeyboardLocale) {
        val physical = layout.physical
        if (physical != KeyboardPhysical.ANSI) tallEnter(rows)
        val bottom = rows.firstOrNull { row -> row.any { it.code == KeyEvent.KEYCODE_SHIFT_LEFT } }
        if (bottom != null) {
            if (physical == KeyboardPhysical.ISO || physical == KeyboardPhysical.ABNT) {
                val at = bottom.indexOfFirst { it.code == KeyEvent.KEYCODE_SHIFT_LEFT }
                if (bottom[at].width >= 2f) {
                    bottom[at] = resized(bottom[at], bottom[at].width - 1f)
                    bottom.add(at + 1, KeySpec(KEY_ISO_EXTRA, ""))
                }
            }
            if (physical == KeyboardPhysical.ABNT || physical == KeyboardPhysical.JIS) {
                val slash = bottom.indexOfFirst { it.code == KeyEvent.KEYCODE_SLASH }
                if (slash >= 0 && takeFromShifts(bottom, 1f)) {
                    bottom.add(slash + 1, KeySpec(KeyEvent.KEYCODE_RO, ""))
                }
            }
        }
        if (physical == KeyboardPhysical.JIS) {
            val numbers = rows.firstOrNull { row -> row.any { it.code == KeyEvent.KEYCODE_EQUALS } }
            val at = numbers?.indexOfFirst { it.code == KeyEvent.KEYCODE_DEL } ?: -1
            if (numbers != null && at >= 0 && numbers[at].width >= 2f) {
                numbers[at] = resized(numbers[at], numbers[at].width - 1f)
                numbers.add(at, KeySpec(KeyEvent.KEYCODE_YEN, ""))
            }
        }
        val space = rows.firstOrNull { row -> row.any { it.code == KeyEvent.KEYCODE_SPACE } }
        val at = space?.indexOfFirst { it.code == KeyEvent.KEYCODE_SPACE } ?: -1
        if (space != null && at >= 0) {
            fun special(code: Int, label: String) = KeySpec(code, label, kind = KeyKind.SPECIAL)
            when (layout.ime) {
                "ja" -> if (space[at].width >= 5f) {
                    space[at] = resized(space[at], space[at].width - 3f)
                    space.add(at + 1, special(KeyEvent.KEYCODE_KATAKANA_HIRAGANA, "\u304B\u306A"))
                    space.add(at + 1, special(KeyEvent.KEYCODE_HENKAN, "\u5909\u63DB"))
                    space.add(at, special(KeyEvent.KEYCODE_MUHENKAN, "\u7121\u5909\u63DB"))
                }
                "ko" -> if (space[at].width >= 4f) {
                    space[at] = resized(space[at], space[at].width - 2f)
                    space.add(at + 1, special(KEY_HANGUL, "\uD55C/\uC601"))
                    space.add(at, special(KEY_HANJA, "\uD55C\uC790"))
                }
            }
        }
    }

    /** Android's key maps give the Korean Han/Eng key the code KANA and the Hanja key EISU. */
    const val KEY_HANGUL = KeyEvent.KEYCODE_KANA
    const val KEY_HANJA = KeyEvent.KEYCODE_EISU

    /**
     * The tall Enter of ISO, ABNT and JIS boards: it takes the place of the backslash key in
     * the row above and reaches down; the 0x2B key moves to the left of its lower half.
     */
    private fun tallEnter(rows: List<MutableList<KeySpec>>) {
        for (r in 0 until rows.size - 1) {
            val upper = rows[r]
            val lower = rows[r + 1]
            val slash = upper.indexOfFirst { it.code == KeyEvent.KEYCODE_BACKSLASH && it.kind == KeyKind.NORMAL }
            val enter = lower.indexOfFirst { it.code == KeyEvent.KEYCODE_ENTER }
            if (slash < 0 || enter < 0) continue
            val top = upper[slash]
            val wide = lower[enter]
            if (wide.width - top.width < 0.5f) return
            upper[slash] = KeySpec(
                KeyEvent.KEYCODE_ENTER, wide.label, width = top.width, kind = KeyKind.SPECIAL, rows = 2
            )
            lower[enter] = KeySpec(KeyEvent.KEYCODE_BACKSLASH, "", width = wide.width - top.width)
            lower.add(enter + 1, KeySpec(0, "", width = top.width, kind = KeyKind.GAP))
            return
        }
    }

    /** Frees [amount] key units: from the right Shift down to one unit, then from the left. */
    private fun takeFromShifts(row: MutableList<KeySpec>, amount: Float): Boolean {
        val order = listOf(KeyEvent.KEYCODE_SHIFT_RIGHT, KeyEvent.KEYCODE_SHIFT_LEFT)
        val spare = order.sumOf { code ->
            (row.firstOrNull { it.code == code }?.width ?: 1f).minus(1f).coerceAtLeast(0f).toDouble()
        }
        if (spare + 1e-4 < amount) return false
        var left = amount
        for (code in order) {
            val at = row.indexOfFirst { it.code == code }
            if (at < 0 || left <= 0f) continue
            val take = minOf(left, row[at].width - 1f).coerceAtLeast(0f)
            row[at] = resized(row[at], row[at].width - take)
            left -= take
        }
        return true
    }

    /** The phone size has no room for more keys, so the extra keys go behind Fn. */
    private fun phoneExtras(rows: List<MutableList<KeySpec>>, layout: KeyboardLocale) {
        fun behind(host: Int, code: Int) {
            for (row in rows) {
                val at = row.indexOfFirst { it.code == host && it.fnCode == 0 }
                if (at >= 0) {
                    val key = row[at]
                    row[at] = KeySpec(
                        key.code, key.label, key.shifted, key.width, key.kind, code, "", key.rows
                    )
                    return
                }
            }
        }
        when (layout.physical) {
            KeyboardPhysical.ANSI -> Unit
            KeyboardPhysical.ISO -> behind(KeyEvent.KEYCODE_Z, KEY_ISO_EXTRA)
            KeyboardPhysical.ABNT -> {
                behind(KeyEvent.KEYCODE_Z, KEY_ISO_EXTRA)
                behind(KeyEvent.KEYCODE_X, KeyEvent.KEYCODE_RO)
            }
            KeyboardPhysical.JIS -> {
                behind(KeyEvent.KEYCODE_W, KeyEvent.KEYCODE_YEN)
                behind(KeyEvent.KEYCODE_X, KeyEvent.KEYCODE_RO)
            }
        }
    }

    private fun resized(key: KeySpec, width: Float) = KeySpec(
        key.code, key.label, key.shifted, width, key.kind, key.fnCode, key.fnLabel, key.rows,
        key.legends, key.fnLegends
    )

    private const val JIS_E00 = "\u534A/\u5168"

    private fun relabel(key: KeySpec, layout: KeyboardLocale): KeySpec {
        if (key.kind == KeyKind.GAP || key.kind == KeyKind.FN) return key
        val jis = layout.physical == KeyboardPhysical.JIS
        val legends = when {
            key.code == KeyEvent.KEYCODE_SPACE -> SPACE
            key.kind == KeyKind.NORMAL -> CODE_POSITIONS[key.code]?.let { layout.keys[it] }
            else -> null
        }
        val fnLegends = if (key.fnCode != 0) CODE_POSITIONS[key.fnCode]?.let { layout.keys[it] } else null
        var label = key.label
        var shifted = key.shifted
        var kind = key.kind
        var fnLabel = key.fnLabel
        when {
            // On a JIS board the key left of 1 switches the input method; it types nothing.
            jis && key.code == KeyEvent.KEYCODE_GRAVE -> {
                label = JIS_E00
                shifted = null
                kind = KeyKind.SPECIAL
            }
            key.code == KeyEvent.KEYCODE_ALT_RIGHT -> label = if (layout.hasAltGr) "AltGr" else "Alt"
            legends != null && legends !== SPACE -> {
                label = KeyLegends.display(legends.text(0))
                shifted = legends.text(1).takeIf { it.isNotEmpty() }?.let { KeyLegends.display(it) }
            }
        }
        if (jis && key.fnCode == KeyEvent.KEYCODE_GRAVE) {
            fnLabel = JIS_E00
        } else if (fnLegends != null) {
            fnLabel = KeyLegends.display(fnLegends.text(0))
        }
        return KeySpec(
            key.code, label, shifted, key.width, kind, key.fnCode, fnLabel, key.rows,
            if (kind == KeyKind.SPECIAL) null else legends, fnLegends
        )
    }
}
