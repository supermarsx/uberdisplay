package com.supermarsx.uberdisplay.input

import android.content.SharedPreferences
import android.view.KeyEvent

/** Whose modifier keys the board shows. */
enum class KeyboardStyle {
    /** Ctrl, Win, Alt. */
    PC,

    /** Control, Option, Command, in Apple's order and with Apple's signs. */
    APPLE,

    /** A PC board whose Windows key is labelled Super (Search on a Chromebook). */
    LINUX;

    companion object {
        fun of(value: String?): KeyboardStyle? = values().firstOrNull { it.name.equals(value, ignoreCase = true) }
    }
}

/**
 * How a board is drawn beyond its size and language: the physical form when it is not the
 * layout's own, Korean keys, the style of the modifiers and where the language key sits.
 */
data class BoardOptions(
    /** Null takes the form of the layout. */
    val physical: KeyboardPhysical? = null,
    /** The Hangul and Hanja keys of a Korean 103/106 board, whatever the layout. */
    val korean: Boolean = false,
    val style: KeyboardStyle = KeyboardStyle.PC,
    /** `left` or `right` of Space, or `hidden`. */
    val langKey: String = LANG_HIDDEN
) {
    companion object {
        const val LANG_LEFT = "left"
        const val LANG_RIGHT = "right"
        const val LANG_HIDDEN = "hidden"

        const val PREF_PHYSICAL = "kbd_physical"
        const val PREF_STYLE = "kbd_style"
        const val PREF_HOST_OS = "kbd_host_os"
        const val PREF_COMMAND_AS = "kbd_cmd_as"
        const val AUTO = "auto"

        /** The Korean 103/106 choice of "Physical form": an ANSI board with the two Korean keys. */
        const val PHYSICAL_KOREAN = "ks"

        /**
         * The style in effect. Automatic is Apple for a macOS layout and for the Apple sizes,
         * else PC. The Apple sizes are Apple's whatever the setting.
         */
        fun style(setting: String?, layout: KeyboardLocale?, size: String): KeyboardStyle = when {
            KeyboardBoards.isApple(size) -> KeyboardStyle.APPLE
            else -> KeyboardStyle.of(setting)
                ?: if (layout?.apple == true) KeyboardStyle.APPLE else KeyboardStyle.PC
        }

        /** True when the PC is a Mac: the setting, or with Automatic what the PC reported. */
        fun hostIsMac(setting: String?, reportedOs: Int): Boolean = when (setting) {
            "macos" -> true
            "windows", "linux" -> false
            else -> reportedOs == 2
        }

        fun from(prefs: SharedPreferences, layout: KeyboardLocale?, size: String): BoardOptions {
            val physical = prefs.getString(PREF_PHYSICAL, AUTO)
            return BoardOptions(
                physical = when (physical) {
                    PHYSICAL_KOREAN -> KeyboardPhysical.ANSI
                    else -> KeyboardPhysical.values().firstOrNull { it.name.equals(physical, ignoreCase = true) }
                },
                korean = physical == PHYSICAL_KOREAN,
                style = style(prefs.getString(PREF_STYLE, AUTO), layout, size),
                langKey = prefs.getString(KeyboardSwitcher.PREF_LANG_KEY, LANG_RIGHT) ?: LANG_RIGHT
            )
        }
    }
}

/**
 * The sizes beyond those of [KeyboardLayouts]: 65% and 96% boards, ortholinear boards, a
 * split board, a number pad for the left hand and the two Apple keyboards. All are US
 * arrangements; [KeyboardLocalizer] turns them into the board of a language and style.
 */
object KeyboardBoards {
    val EXTRA = listOf("65", "96", "ortho", "ortho40", "split", "numpad-left", "apple", "apple-full")

    /** Every size the keyboard can draw. */
    val NAMES: List<String> = KeyboardLayouts.NAMES + EXTRA

    fun hasFunctionRow(name: String): Boolean = name == "96" || name == "apple" || name == "apple-full"

    /** The compact Magic Keyboard and the one with a number pad. */
    fun isApple(name: String): Boolean = name == "apple" || name == "apple-full"

    fun isNumpad(name: String): Boolean = name == "numpad" || name == "numpad-left"

    fun build(name: String): List<List<KeySpec>>? = when (name) {
        "65" -> sixtyFive()
        "96" -> ninetySix()
        "ortho" -> ortho()
        "ortho40" -> orthoForty()
        "split" -> split()
        "numpad-left" -> numpadLeft()
        "apple" -> appleCompact()
        // The keys of a full-size board; the Apple style gives them Apple's legends.
        "apple-full" -> KeyboardLayouts.build("full")
        else -> null
    }

    private fun sp(code: Int, label: String, width: Float = 1f, fnCode: Int = 0, fnLabel: String? = null) =
        KeySpec(code, label, width = width, kind = KeyKind.SPECIAL, fnCode = fnCode, fnLabel = fnLabel)

    private fun mod(code: Int, label: String, width: Float = 1f) =
        KeySpec(code, label, width = width, kind = KeyKind.MODIFIER)

    private fun gap(width: Float) = KeySpec(0, "", width = width, kind = KeyKind.GAP)

    private fun fn(width: Float = 1f) = KeySpec(0, "Fn", width = width, kind = KeyKind.FN)

    private fun letter(c: Char, fnCode: Int = 0, fnLabel: String? = null) =
        KeySpec(KeyEvent.KEYCODE_A + (c - 'a'), c.toString(), fnCode = fnCode, fnLabel = fnLabel)

    private fun resized(key: KeySpec, width: Float) = KeySpec(
        key.code, key.label, key.shifted, width, key.kind, key.fnCode, key.fnLabel, key.rows,
        key.legends, key.fnLegends
    )

    /** 65%: the 60% board with a column for Del, PgUp, PgDn and End. */
    private fun sixtyFive(): List<List<KeySpec>> {
        val rows = KeyboardLayouts.build("60").map { it.toMutableList() }
        rows[0].add(sp(KeyEvent.KEYCODE_FORWARD_DEL, "Del"))
        rows[1].add(sp(KeyEvent.KEYCODE_PAGE_UP, "PgUp"))
        rows[2].add(sp(KeyEvent.KEYCODE_PAGE_DOWN, "PgDn"))
        rows[3].add(sp(KeyEvent.KEYCODE_MOVE_END, "End"))
        val space = rows[4].indexOfFirst { it.code == KeyEvent.KEYCODE_SPACE }
        rows[4][space] = resized(rows[4][space], rows[4][space].width + 1f)
        return rows
    }

    /** 96%: the 75% board with the number pad set against it. */
    private fun ninetySix(): List<List<KeySpec>> {
        val rows = KeyboardLayouts.build("75").map { it.toMutableList() }
        val pad = KeyboardLayouts.build("numpad").drop(1)
        rows[0].addAll(
            listOf(
                sp(KeyEvent.KEYCODE_MOVE_HOME, "Home"), sp(KeyEvent.KEYCODE_MOVE_END, "End"),
                sp(KeyEvent.KEYCODE_PAGE_UP, "PgUp"), sp(KeyEvent.KEYCODE_PAGE_DOWN, "PgDn")
            )
        )
        for (i in pad.indices) rows[i + 1].addAll(pad[i])
        return rows
    }

    /** Ortholinear 60%: the keys of the 60% board on a grid 14 keys wide. */
    private fun ortho(): List<List<KeySpec>> {
        val rows = KeyboardLayouts.build("60")
        val widths = mapOf(
            KeyEvent.KEYCODE_ENTER to 2f, KeyEvent.KEYCODE_SHIFT_LEFT to 2f, KeyEvent.KEYCODE_SPACE to 6f
        )
        return rows.map { row -> row.map { resized(it, widths[it.code] ?: 1f) } }
    }

    /** Ortholinear 40%: four rows of twelve; digits and signs are behind Fn. */
    private fun orthoForty(): List<List<KeySpec>> {
        val top = mutableListOf(sp(KeyEvent.KEYCODE_TAB, "Tab", fnCode = KeyEvent.KEYCODE_ESCAPE, fnLabel = "Esc"))
        "qwertyuiop".forEachIndexed { i, c ->
            val digit = (i + 1) % 10
            top.add(letter(c, KeyEvent.KEYCODE_0 + digit, digit.toString()))
        }
        top.add(sp(KeyEvent.KEYCODE_DEL, "\u232B", fnCode = KeyEvent.KEYCODE_FORWARD_DEL, fnLabel = "Del"))

        val signs = mapOf(
            'a' to (KeyEvent.KEYCODE_GRAVE to "`"), 's' to (KeyEvent.KEYCODE_MINUS to "-"),
            'd' to (KeyEvent.KEYCODE_EQUALS to "="), 'f' to (KeyEvent.KEYCODE_LEFT_BRACKET to "["),
            'g' to (KeyEvent.KEYCODE_RIGHT_BRACKET to "]"), 'h' to (KeyEvent.KEYCODE_BACKSLASH to "\\")
        )
        val home = mutableListOf(sp(KeyEvent.KEYCODE_ESCAPE, "Esc"))
        for (c in "asdfghjkl") home.add(letter(c, signs[c]?.first ?: 0, signs[c]?.second))
        home.add(KeySpec(KeyEvent.KEYCODE_SEMICOLON, ";", ":"))
        home.add(KeySpec(KeyEvent.KEYCODE_APOSTROPHE, "'", "\""))

        val bottom = mutableListOf(mod(KeyEvent.KEYCODE_SHIFT_LEFT, "Shift"))
        for (c in "zxcvbnm") bottom.add(letter(c))
        bottom.add(KeySpec(KeyEvent.KEYCODE_COMMA, ",", "<"))
        bottom.add(KeySpec(KeyEvent.KEYCODE_PERIOD, ".", ">"))
        bottom.add(KeySpec(KeyEvent.KEYCODE_SLASH, "/", "?"))
        bottom.add(sp(KeyEvent.KEYCODE_ENTER, "\u23CE"))

        val space = listOf(
            mod(KeyEvent.KEYCODE_CTRL_LEFT, "Ctrl"), mod(KeyEvent.KEYCODE_META_LEFT, "Win"),
            mod(KeyEvent.KEYCODE_ALT_LEFT, "Alt"), fn(),
            KeySpec(KeyEvent.KEYCODE_SPACE, "", width = 3f),
            mod(KeyEvent.KEYCODE_ALT_RIGHT, "AltGr"),
            sp(KeyEvent.KEYCODE_DPAD_LEFT, "\u2190", fnCode = KeyEvent.KEYCODE_MOVE_HOME, fnLabel = "Home"),
            sp(KeyEvent.KEYCODE_DPAD_DOWN, "\u2193", fnCode = KeyEvent.KEYCODE_PAGE_DOWN, fnLabel = "PgDn"),
            sp(KeyEvent.KEYCODE_DPAD_UP, "\u2191", fnCode = KeyEvent.KEYCODE_PAGE_UP, fnLabel = "PgUp"),
            sp(KeyEvent.KEYCODE_DPAD_RIGHT, "\u2192", fnCode = KeyEvent.KEYCODE_MOVE_END, fnLabel = "End")
        )
        return listOf(top, home, bottom, space)
    }

    /** Split: the 60% board parted between 6 and 7, T and Y, G and H, B and N, with two Space keys. */
    private fun split(): List<List<KeySpec>> {
        val after = setOf(KeyEvent.KEYCODE_6, KeyEvent.KEYCODE_T, KeyEvent.KEYCODE_G, KeyEvent.KEYCODE_B)
        return KeyboardLayouts.build("60").map { row ->
            val out = ArrayList<KeySpec>()
            for (key in row) {
                if (key.code == KeyEvent.KEYCODE_SPACE) {
                    val half = Math.round(key.width * 2f) / 4f
                    out.add(resized(key, half))
                    out.add(gap(SPLIT_GAP))
                    out.add(resized(key, key.width - half))
                } else {
                    out.add(key)
                    if (key.code in after && key.kind == KeyKind.NORMAL) out.add(gap(SPLIT_GAP))
                }
            }
            out
        }
    }

    private const val SPLIT_GAP = 1.5f

    /** The number pad with its column of operators on the left, for the left hand. */
    private fun numpadLeft(): List<List<KeySpec>> {
        val rows = KeyboardLayouts.build("numpad")
        return rows.mapIndexed { index, row -> if (index == 0) row else listOf(row.last()) + row.dropLast(1) }
    }

    /**
     * The compact Apple keyboard: fn, control, option and command left of Space, command and
     * option right of it, then the arrows. The function keys send F1 to F12; with fn they are
     * the brightness, media and volume keys printed on them.
     */
    private fun appleCompact(): List<List<KeySpec>> {
        val media = listOf(
            KeyEvent.KEYCODE_BRIGHTNESS_DOWN to "Dim", KeyEvent.KEYCODE_BRIGHTNESS_UP to "Bright",
            0 to null, 0 to null, 0 to null, 0 to null,
            KeyEvent.KEYCODE_MEDIA_PREVIOUS to "Prev", KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE to "Play",
            KeyEvent.KEYCODE_MEDIA_NEXT to "Next", KeyEvent.KEYCODE_VOLUME_MUTE to "Mute",
            KeyEvent.KEYCODE_VOLUME_DOWN to "Vol\u2212", KeyEvent.KEYCODE_VOLUME_UP to "Vol+"
        )
        val f = mutableListOf(sp(KeyEvent.KEYCODE_ESCAPE, "Esc", 1.5f))
        for (i in 0 until 12) {
            f.add(sp(KeyEvent.KEYCODE_F1 + i, "F${i + 1}", fnCode = media[i].first, fnLabel = media[i].second))
        }
        f.add(sp(KeyEvent.KEYCODE_FORWARD_DEL, "Del"))

        val numbers = mutableListOf(KeySpec(KeyEvent.KEYCODE_GRAVE, "`", "~"))
        val shifted = "!@#$%^&*()"
        for (i in 0 until 10) {
            val digit = (i + 1) % 10
            numbers.add(KeySpec(KeyEvent.KEYCODE_0 + digit, digit.toString(), shifted[i].toString()))
        }
        numbers.add(KeySpec(KeyEvent.KEYCODE_MINUS, "-", "_"))
        numbers.add(KeySpec(KeyEvent.KEYCODE_EQUALS, "=", "+"))
        numbers.add(sp(KeyEvent.KEYCODE_DEL, "\u232B", 1.5f, KeyEvent.KEYCODE_FORWARD_DEL, "Del"))

        val top = mutableListOf(sp(KeyEvent.KEYCODE_TAB, "Tab", 1.5f))
        for (c in "qwertyuiop") top.add(letter(c))
        top.add(KeySpec(KeyEvent.KEYCODE_LEFT_BRACKET, "[", "{"))
        top.add(KeySpec(KeyEvent.KEYCODE_RIGHT_BRACKET, "]", "}"))
        top.add(KeySpec(KeyEvent.KEYCODE_BACKSLASH, "\\", "|"))

        val home = mutableListOf(sp(KeyEvent.KEYCODE_CAPS_LOCK, "Caps", 1.75f))
        for (c in "asdfghjkl") home.add(letter(c))
        home.add(KeySpec(KeyEvent.KEYCODE_SEMICOLON, ";", ":"))
        home.add(KeySpec(KeyEvent.KEYCODE_APOSTROPHE, "'", "\""))
        home.add(sp(KeyEvent.KEYCODE_ENTER, "Enter", 1.75f))

        val bottom = mutableListOf(mod(KeyEvent.KEYCODE_SHIFT_LEFT, "Shift", 2.25f))
        for (c in "zxcvbnm") bottom.add(letter(c))
        bottom.add(KeySpec(KeyEvent.KEYCODE_COMMA, ",", "<"))
        bottom.add(KeySpec(KeyEvent.KEYCODE_PERIOD, ".", ">"))
        bottom.add(KeySpec(KeyEvent.KEYCODE_SLASH, "/", "?"))
        bottom.add(mod(KeyEvent.KEYCODE_SHIFT_RIGHT, "Shift", 2.25f))

        val space = listOf(
            fn(),
            mod(KeyEvent.KEYCODE_CTRL_LEFT, "Ctrl"), mod(KeyEvent.KEYCODE_ALT_LEFT, "Alt"),
            mod(KeyEvent.KEYCODE_META_LEFT, "Win", 1.25f),
            KeySpec(KeyEvent.KEYCODE_SPACE, "", width = 4f),
            mod(KeyEvent.KEYCODE_META_RIGHT, "Win", 1.25f), mod(KeyEvent.KEYCODE_ALT_RIGHT, "AltGr"),
            sp(KeyEvent.KEYCODE_DPAD_LEFT, "\u2190", fnCode = KeyEvent.KEYCODE_MOVE_HOME, fnLabel = "Home"),
            sp(KeyEvent.KEYCODE_DPAD_UP, "\u2191", fnCode = KeyEvent.KEYCODE_PAGE_UP, fnLabel = "PgUp"),
            sp(KeyEvent.KEYCODE_DPAD_DOWN, "\u2193", fnCode = KeyEvent.KEYCODE_PAGE_DOWN, fnLabel = "PgDn"),
            sp(KeyEvent.KEYCODE_DPAD_RIGHT, "\u2192", fnCode = KeyEvent.KEYCODE_MOVE_END, fnLabel = "End")
        )
        return listOf(f, numbers, top, home, bottom, space)
    }
}
