package com.supermarsx.uberdisplay.input

import android.view.KeyEvent

/**
 * Turns a US key arrangement of any size into the board of a keyboard language: the legends
 * of that language on every key, the extra keys of ISO, ABNT and JIS boards, the tall Enter,
 * and the input-method keys of Japanese and Korean. Key positions never move or mirror, also
 * for right-to-left scripts: a key keeps the code of its position, only its legend changes.
 *
 * [BoardOptions] add the rest: a physical form other than the layout's own, the modifiers of
 * an Apple or Linux board, and the language key beside Space.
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
     * Without a layout, and for the number pads, the rows come back unchanged.
     */
    fun localize(
        rows: List<List<KeySpec>>,
        size: String,
        layout: KeyboardLocale?,
        options: BoardOptions = BoardOptions()
    ): List<List<KeySpec>> {
        if (layout == null || KeyboardBoards.isNumpad(size)) return rows
        val physical = options.physical ?: layout.physical
        val shaped = rows.map { it.toMutableList() }
        if (size != "phone") reshape(shaped, layout, physical, options)
        if (shaped.any { row -> row.any { it.kind == KeyKind.FN } }) fnExtras(shaped, physical)
        applyStyle(shaped, options.style)
        languageKey(shaped, options.langKey, layout.code)
        return shaped.map { row -> row.map { relabel(it, layout, physical, options.style) } }
    }

    private fun reshape(
        rows: List<MutableList<KeySpec>>,
        layout: KeyboardLocale,
        physical: KeyboardPhysical,
        options: BoardOptions
    ) {
        val apple = options.style == KeyboardStyle.APPLE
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
            val grave = numbers?.indexOfFirst { it.code == KeyEvent.KEYCODE_GRAVE && it.kind == KeyKind.NORMAL } ?: -1
            if (numbers != null && at >= 0 && numbers[at].width >= 2f) {
                numbers[at] = resized(numbers[at], numbers[at].width - 1f)
                numbers.add(at, KeySpec(KeyEvent.KEYCODE_YEN, ""))
            } else if (numbers != null && at >= 0 && apple && grave >= 0) {
                // An Apple JIS board has no key left of 1; the yen key takes its room.
                numbers.add(at, KeySpec(KeyEvent.KEYCODE_YEN, "", width = numbers[grave].width))
                numbers.removeAt(grave)
            }
        }
        if (layout.apple && (physical == KeyboardPhysical.ISO || physical == KeyboardPhysical.ABNT)) {
            appleIsoSwap(rows)
        }
        val space = rows.firstOrNull { row -> row.any { it.code == KeyEvent.KEYCODE_SPACE } }
        val at = space?.let { widestSpace(it) } ?: -1
        if (space != null && at >= 0) {
            fun special(code: Int, label: String) = KeySpec(code, label, kind = KeyKind.SPECIAL)
            val ime = if (options.korean) "ko" else layout.ime
            when {
                // Apple's Japanese board has one key each side of Space: alphanumeric and kana.
                ime == "ja" && apple -> if (space[at].width >= 4f) {
                    space[at] = resized(space[at], space[at].width - 2f)
                    space.add(at + 1, special(KeyEvent.KEYCODE_KANA, "\u304B\u306A"))
                    space.add(at, special(KeyEvent.KEYCODE_EISU, "\u82F1\u6570"))
                }
                // Apple's Korean board has no keys of its own: Caps Lock switches the script.
                ime == "ko" && apple && !options.korean -> Unit
                ime == "ja" -> if (space[at].width >= 5f) {
                    space[at] = resized(space[at], space[at].width - 3f)
                    space.add(at + 1, special(KeyEvent.KEYCODE_KATAKANA_HIRAGANA, "\u304B\u306A"))
                    space.add(at + 1, special(KeyEvent.KEYCODE_HENKAN, "\u5909\u63DB"))
                    space.add(at, special(KeyEvent.KEYCODE_MUHENKAN, "\u7121\u5909\u63DB"))
                }
                ime == "ko" -> if (space[at].width >= 4f) {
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

    /**
     * A board with an Fn key that has no room for an extra key of the form (the phone size,
     * the ortholinear boards) gets it behind Fn: the ISO key on Z, the ABNT and JIS key on X,
     * the yen key on W or C.
     */
    private fun fnExtras(rows: List<MutableList<KeySpec>>, physical: KeyboardPhysical) {
        fun behind(code: Int, vararg hosts: Int) {
            if (rows.any { row -> row.any { it.code == code || it.fnCode == code } }) return
            for (host in hosts) {
                for (row in rows) {
                    val at = row.indexOfFirst { it.code == host && it.fnCode == 0 && it.kind == KeyKind.NORMAL }
                    if (at >= 0) {
                        val key = row[at]
                        row[at] = KeySpec(
                            key.code, key.label, key.shifted, key.width, key.kind, code, "", key.rows
                        )
                        return
                    }
                }
            }
        }
        when (physical) {
            KeyboardPhysical.ANSI -> Unit
            KeyboardPhysical.ISO -> behind(KEY_ISO_EXTRA, KeyEvent.KEYCODE_Z)
            KeyboardPhysical.ABNT -> {
                behind(KEY_ISO_EXTRA, KeyEvent.KEYCODE_Z)
                behind(KeyEvent.KEYCODE_RO, KeyEvent.KEYCODE_X)
            }
            KeyboardPhysical.JIS -> {
                behind(KeyEvent.KEYCODE_YEN, KeyEvent.KEYCODE_W, KeyEvent.KEYCODE_C)
                behind(KeyEvent.KEYCODE_RO, KeyEvent.KEYCODE_X)
            }
        }
    }

    private fun widestSpace(row: List<KeySpec>): Int {
        var best = -1
        for (i in row.indices) {
            if (row[i].code == KeyEvent.KEYCODE_SPACE && (best < 0 || row[i].width > row[best].width)) best = i
        }
        return best
    }

    /**
     * On Apple's ISO boards the key left of 1 and the key beside the left Shift send each
     * other's codes, and the macOS charts are written that way. Swapping the two codes here
     * puts each legend on the key Apple prints it on.
     */
    private fun appleIsoSwap(rows: List<MutableList<KeySpec>>) {
        var grave: Pair<MutableList<KeySpec>, Int>? = null
        var extra: Pair<MutableList<KeySpec>, Int>? = null
        for (row in rows) {
            for (i in row.indices) {
                if (row[i].kind != KeyKind.NORMAL) continue
                if (row[i].code == KeyEvent.KEYCODE_GRAVE) grave = row to i
                if (row[i].code == KEY_ISO_EXTRA) extra = row to i
            }
        }
        val g = grave ?: return
        val e = extra ?: return
        g.first[g.second] = KeySpec(KEY_ISO_EXTRA, "", width = g.first[g.second].width)
        e.first[e.second] = KeySpec(KeyEvent.KEYCODE_GRAVE, "", width = e.first[e.second].width)
    }

    private val APPLE_LEFT = listOf(KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_ALT_LEFT, KeyEvent.KEYCODE_META_LEFT)
    private val APPLE_RIGHT =
        listOf(KeyEvent.KEYCODE_META_RIGHT, KeyEvent.KEYCODE_ALT_RIGHT, KeyEvent.KEYCODE_CTRL_RIGHT)

    /** Apple's signs for the keys that have one; text glyphs, drawn in the label font. */
    private val APPLE_LABELS = mapOf(
        KeyEvent.KEYCODE_CTRL_LEFT to "\u2303", KeyEvent.KEYCODE_CTRL_RIGHT to "\u2303",
        KeyEvent.KEYCODE_ALT_LEFT to "\u2325", KeyEvent.KEYCODE_ALT_RIGHT to "\u2325",
        KeyEvent.KEYCODE_META_LEFT to "\u2318", KeyEvent.KEYCODE_META_RIGHT to "\u2318",
        KeyEvent.KEYCODE_SHIFT_LEFT to "\u21E7", KeyEvent.KEYCODE_SHIFT_RIGHT to "\u21E7",
        KeyEvent.KEYCODE_CAPS_LOCK to "\u21EA", KeyEvent.KEYCODE_ENTER to "\u23CE",
        KeyEvent.KEYCODE_ESCAPE to "\u238B", KeyEvent.KEYCODE_TAB to "\u21E5",
        KeyEvent.KEYCODE_DEL to "\u232B", KeyEvent.KEYCODE_FORWARD_DEL to "\u2326",
        // What these PC keys are on a Mac.
        KeyEvent.KEYCODE_SYSRQ to "F13", KeyEvent.KEYCODE_SCROLL_LOCK to "F14", KeyEvent.KEYCODE_BREAK to "F15",
        KeyEvent.KEYCODE_NUM_LOCK to "Clear", KeyEvent.KEYCODE_INSERT to "Help"
    )

    /** The label a style gives [code], or null where the style keeps the PC label. */
    fun styleLabel(code: Int, style: KeyboardStyle): String? = when (style) {
        KeyboardStyle.PC -> null
        KeyboardStyle.APPLE -> APPLE_LABELS[code]
        KeyboardStyle.LINUX ->
            if (code == KeyEvent.KEYCODE_META_LEFT || code == KeyEvent.KEYCODE_META_RIGHT) "Super" else null
    }

    /**
     * The modifiers of a style. Apple: control, option, command left of Space and command,
     * option, control right of it, as many as the row has, with Apple's signs; the Menu key
     * goes and Space takes its room. Linux: the Windows key reads Super.
     */
    private fun applyStyle(rows: List<MutableList<KeySpec>>, style: KeyboardStyle) {
        if (style == KeyboardStyle.PC) return
        for (row in rows) {
            if (style == KeyboardStyle.APPLE && row.any { it.code == KeyEvent.KEYCODE_SPACE }) {
                reorder(row, 0 until row.indexOfFirst { it.code == KeyEvent.KEYCODE_SPACE }, APPLE_LEFT)
                reorder(row, row.indexOfLast { it.code == KeyEvent.KEYCODE_SPACE } + 1 until row.size, APPLE_RIGHT)
                val menu = row.indexOfFirst { it.code == KeyEvent.KEYCODE_MENU && it.kind == KeyKind.SPECIAL }
                if (menu >= 0) {
                    val freed = row.removeAt(menu).width
                    val space = widestSpace(row)
                    row[space] = resized(row[space], row[space].width + freed)
                }
            }
            for (i in row.indices) {
                val key = row[i]
                if (key.kind == KeyKind.GAP || key.kind == KeyKind.NORMAL) continue
                val label = styleLabel(key.code, style) ?: continue
                row[i] = KeySpec(
                    key.code, label, key.shifted, key.width, key.kind, key.fnCode, key.fnLabel, key.rows
                )
            }
        }
    }

    /** Puts the modifiers among [order] that sit in [range] into that order; the slots keep their widths. */
    private fun reorder(row: MutableList<KeySpec>, range: IntRange, order: List<Int>) {
        val slots = range.filter { row[it].kind == KeyKind.MODIFIER && row[it].code in order }
        val present = order.filter { code -> slots.any { row[it].code == code } }
        val keys = present.map { code -> row[slots.first { row[it].code == code }] }
        slots.forEachIndexed { n, slot -> row[slot] = resized(keys[n], row[slot].width) }
    }

    /**
     * The language key: one key unit taken from Space, on the side asked for. A Space bar
     * under three units keeps its width and the board gets no language key.
     */
    private fun languageKey(rows: List<MutableList<KeySpec>>, where: String, code: String) {
        if (where != BoardOptions.LANG_LEFT && where != BoardOptions.LANG_RIGHT) return
        val row = rows.firstOrNull { row -> row.any { it.code == KeyEvent.KEYCODE_SPACE } } ?: return
        val at = widestSpace(row)
        if (row[at].width < 3f) return
        row[at] = resized(row[at], row[at].width - 1f)
        row.add(if (where == BoardOptions.LANG_LEFT) at else at + 1, KeySpec(0, code, kind = KeyKind.LANG))
    }

    private fun resized(key: KeySpec, width: Float) = KeySpec(
        key.code, key.label, key.shifted, width, key.kind, key.fnCode, key.fnLabel, key.rows,
        key.legends, key.fnLegends
    )

    private const val JIS_E00 = "\u534A/\u5168"

    private fun relabel(
        key: KeySpec,
        layout: KeyboardLocale,
        physical: KeyboardPhysical,
        style: KeyboardStyle
    ): KeySpec {
        if (key.kind == KeyKind.GAP || key.kind == KeyKind.FN || key.kind == KeyKind.LANG) return key
        val jis = physical == KeyboardPhysical.JIS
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
            key.code == KeyEvent.KEYCODE_ALT_RIGHT ->
                if (style != KeyboardStyle.APPLE) label = if (layout.hasAltGr) "AltGr" else "Alt"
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
