package com.supermarsx.uberdisplay.input

import android.view.KeyEvent

enum class KeyKind {
    NORMAL, SPECIAL, MODIFIER, FN, GAP,

    /** The language key: it sends nothing and changes the keyboard language. */
    LANG
}

/** One key of an on-screen keyboard layout; no drawing state, so layouts are plain data. */
class KeySpec(
    val code: Int,
    val label: String,
    val shifted: String? = null,
    /** Width in key units; every row of a layout adds up to the same number. */
    val width: Float = 1f,
    val kind: KeyKind = KeyKind.NORMAL,
    val fnCode: Int = 0,
    val fnLabel: String? = null,
    /** How many rows tall the key is (numpad + and Enter are two). */
    val rows: Int = 1,
    /** The legends of the keyboard language in use, per level; null for keys it does not label. */
    val legends: KeyLegends? = null,
    /** The same for the key's Fn meaning. */
    val fnLegends: KeyLegends? = null
)

/** The key arrangements [PcKeyboardView] can draw. */
object KeyboardLayouts {
    val NAMES = listOf("full", "tkl", "75", "60", "numpad", "phone")

    /** Picks a layout for the width available when the setting is "auto". */
    fun forWidth(widthDp: Float): String = when {
        widthDp >= 1100f -> "full"
        widthDp >= 840f -> "tkl"
        widthDp >= 600f -> "75"
        else -> "phone"
    }

    fun build(name: String): List<List<KeySpec>> = when (name) {
        "full" -> desktopLayout(numpad = true)
        "tkl" -> desktopLayout(numpad = false)
        "60" -> sixtyLayout()
        "numpad" -> numpadLayout()
        "phone" -> compactLayout()
        else -> KeyboardBoards.build(name) ?: fullLayout()
    }

    fun hasFunctionRow(name: String): Boolean =
        name == "full" || name == "tkl" || name == "75" || KeyboardBoards.hasFunctionRow(name)

    private fun k(code: Int, label: String, shifted: String? = null) = KeySpec(code, label, shifted)

    private fun sp(code: Int, label: String, width: Float = 1f) =
        KeySpec(code, label, width = width, kind = KeyKind.SPECIAL)

    private fun mod(code: Int, label: String, width: Float) =
        KeySpec(code, label, width = width, kind = KeyKind.MODIFIER)

    private fun letters(chars: String): List<KeySpec> = chars.map { c ->
        KeySpec(KeyEvent.KEYCODE_A + (c - 'a'), c.toString())
    }

    private fun gap(width: Float) = KeySpec(0, "", width = width, kind = KeyKind.GAP)

    private fun pad(code: Int, label: String, width: Float = 1f, rows: Int = 1) =
        KeySpec(code, label, width = width, kind = KeyKind.SPECIAL, rows = rows)

    /** Full-size (with number pad) and tenkeyless boards. */
    private fun desktopLayout(numpad: Boolean): List<List<KeySpec>> {
        val f = mutableListOf(sp(KeyEvent.KEYCODE_ESCAPE, "Esc"), gap(1f))
        for (i in 1..12) {
            f.add(sp(KeyEvent.KEYCODE_F1 + i - 1, "F$i"))
            if (i == 4 || i == 8) f.add(gap(0.5f))
        }
        f.add(gap(0.5f))
        f.add(sp(KeyEvent.KEYCODE_SYSRQ, "PrtSc"))
        f.add(sp(KeyEvent.KEYCODE_SCROLL_LOCK, "ScrLk"))
        f.add(sp(KeyEvent.KEYCODE_BREAK, "Pause"))

        val numbers = mutableListOf(k(KeyEvent.KEYCODE_GRAVE, "`", "~"))
        numbers.addAll(digitKeys(withFn = false))
        numbers.add(k(KeyEvent.KEYCODE_MINUS, "-", "_"))
        numbers.add(k(KeyEvent.KEYCODE_EQUALS, "=", "+"))
        numbers.add(sp(KeyEvent.KEYCODE_DEL, "⌫", 2f))
        numbers.add(gap(0.5f))
        numbers.add(sp(KeyEvent.KEYCODE_INSERT, "Ins"))
        numbers.add(sp(KeyEvent.KEYCODE_MOVE_HOME, "Home"))
        numbers.add(sp(KeyEvent.KEYCODE_PAGE_UP, "PgUp"))

        val top = mutableListOf(sp(KeyEvent.KEYCODE_TAB, "Tab", 1.5f))
        top.addAll(letters("qwertyuiop"))
        top.add(k(KeyEvent.KEYCODE_LEFT_BRACKET, "[", "{"))
        top.add(k(KeyEvent.KEYCODE_RIGHT_BRACKET, "]", "}"))
        top.add(KeySpec(KeyEvent.KEYCODE_BACKSLASH, "\\", "|", 1.5f))
        top.add(gap(0.5f))
        top.add(sp(KeyEvent.KEYCODE_FORWARD_DEL, "Del"))
        top.add(sp(KeyEvent.KEYCODE_MOVE_END, "End"))
        top.add(sp(KeyEvent.KEYCODE_PAGE_DOWN, "PgDn"))

        val home = mutableListOf(sp(KeyEvent.KEYCODE_CAPS_LOCK, "Caps", 1.75f))
        home.addAll(letters("asdfghjkl"))
        home.add(k(KeyEvent.KEYCODE_SEMICOLON, ";", ":"))
        home.add(k(KeyEvent.KEYCODE_APOSTROPHE, "'", "\""))
        home.add(sp(KeyEvent.KEYCODE_ENTER, "Enter", 2.25f))
        home.add(gap(3.5f))

        val bottom = mutableListOf(mod(KeyEvent.KEYCODE_SHIFT_LEFT, "Shift", 2.25f))
        bottom.addAll(letters("zxcvbnm"))
        bottom.add(k(KeyEvent.KEYCODE_COMMA, ",", "<"))
        bottom.add(k(KeyEvent.KEYCODE_PERIOD, ".", ">"))
        bottom.add(k(KeyEvent.KEYCODE_SLASH, "/", "?"))
        bottom.add(mod(KeyEvent.KEYCODE_SHIFT_RIGHT, "Shift", 2.75f))
        bottom.add(gap(1.5f))
        bottom.add(sp(KeyEvent.KEYCODE_DPAD_UP, "↑"))
        bottom.add(gap(1f))

        val space = mutableListOf(
            mod(KeyEvent.KEYCODE_CTRL_LEFT, "Ctrl", 1.25f),
            mod(KeyEvent.KEYCODE_META_LEFT, "Win", 1.25f),
            mod(KeyEvent.KEYCODE_ALT_LEFT, "Alt", 1.25f),
            KeySpec(KeyEvent.KEYCODE_SPACE, "", width = 6.25f),
            mod(KeyEvent.KEYCODE_ALT_RIGHT, "AltGr", 1.25f),
            mod(KeyEvent.KEYCODE_META_RIGHT, "Win", 1.25f),
            sp(KeyEvent.KEYCODE_MENU, "Menu", 1.25f),
            mod(KeyEvent.KEYCODE_CTRL_RIGHT, "Ctrl", 1.25f),
            gap(0.5f),
            sp(KeyEvent.KEYCODE_DPAD_LEFT, "←"),
            sp(KeyEvent.KEYCODE_DPAD_DOWN, "↓"),
            sp(KeyEvent.KEYCODE_DPAD_RIGHT, "→")
        )

        if (numpad) {
            f.add(gap(0.5f))
            f.add(sp(KeyEvent.KEYCODE_VOLUME_MUTE, "Mute"))
            f.add(sp(KeyEvent.KEYCODE_VOLUME_DOWN, "Vol−"))
            f.add(sp(KeyEvent.KEYCODE_VOLUME_UP, "Vol+"))
            f.add(sp(KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE, "Play"))
            val blocks = numpadBlock()
            listOf(numbers, top, home, bottom, space).forEachIndexed { index, row ->
                row.add(gap(0.5f))
                row.addAll(blocks[index])
            }
        }
        return listOf(f, numbers, top, home, bottom, space)
    }

    /** The five rows of a number pad, four units wide. */
    private fun numpadBlock(): List<List<KeySpec>> = listOf(
        listOf(
            pad(KeyEvent.KEYCODE_NUM_LOCK, "Num"),
            pad(KeyEvent.KEYCODE_NUMPAD_DIVIDE, "/"),
            pad(KeyEvent.KEYCODE_NUMPAD_MULTIPLY, "*"),
            pad(KeyEvent.KEYCODE_NUMPAD_SUBTRACT, "−")
        ),
        listOf(
            k(KeyEvent.KEYCODE_NUMPAD_7, "7"),
            k(KeyEvent.KEYCODE_NUMPAD_8, "8"),
            k(KeyEvent.KEYCODE_NUMPAD_9, "9"),
            pad(KeyEvent.KEYCODE_NUMPAD_ADD, "+", rows = 2)
        ),
        listOf(
            k(KeyEvent.KEYCODE_NUMPAD_4, "4"),
            k(KeyEvent.KEYCODE_NUMPAD_5, "5"),
            k(KeyEvent.KEYCODE_NUMPAD_6, "6"),
            gap(1f)
        ),
        listOf(
            k(KeyEvent.KEYCODE_NUMPAD_1, "1"),
            k(KeyEvent.KEYCODE_NUMPAD_2, "2"),
            k(KeyEvent.KEYCODE_NUMPAD_3, "3"),
            pad(KeyEvent.KEYCODE_NUMPAD_ENTER, "⏎", rows = 2)
        ),
        listOf(
            KeySpec(KeyEvent.KEYCODE_NUMPAD_0, "0", width = 2f),
            k(KeyEvent.KEYCODE_NUMPAD_DOT, "."),
            gap(1f)
        )
    )

    private fun numpadLayout(): List<List<KeySpec>> {
        val utility = listOf(
            sp(KeyEvent.KEYCODE_ESCAPE, "Esc"),
            sp(KeyEvent.KEYCODE_TAB, "Tab"),
            sp(KeyEvent.KEYCODE_NUMPAD_EQUALS, "="),
            sp(KeyEvent.KEYCODE_DEL, "⌫")
        )
        return listOf(utility) + numpadBlock()
    }

    /** 60%: no function row or arrows cluster; they sit behind Fn. */
    private fun sixtyLayout(): List<List<KeySpec>> {
        val numbers = mutableListOf(
            KeySpec(
                KeyEvent.KEYCODE_ESCAPE, "Esc", kind = KeyKind.SPECIAL,
                fnCode = KeyEvent.KEYCODE_GRAVE, fnLabel = "`"
            )
        )
        numbers.addAll(digitKeys(withFn = true))
        numbers.add(KeySpec(KeyEvent.KEYCODE_MINUS, "-", "_", fnCode = KeyEvent.KEYCODE_F11, fnLabel = "F11"))
        numbers.add(KeySpec(KeyEvent.KEYCODE_EQUALS, "=", "+", fnCode = KeyEvent.KEYCODE_F12, fnLabel = "F12"))
        numbers.add(
            KeySpec(
                KeyEvent.KEYCODE_DEL, "⌫", width = 2f, kind = KeyKind.SPECIAL,
                fnCode = KeyEvent.KEYCODE_FORWARD_DEL, fnLabel = "Del"
            )
        )

        val top = mutableListOf(sp(KeyEvent.KEYCODE_TAB, "Tab", 1.5f))
        top.addAll(letters("qwertyuiop"))
        top.add(k(KeyEvent.KEYCODE_LEFT_BRACKET, "[", "{"))
        top.add(k(KeyEvent.KEYCODE_RIGHT_BRACKET, "]", "}"))
        top.add(KeySpec(KeyEvent.KEYCODE_BACKSLASH, "\\", "|", 1.5f))

        val home = mutableListOf(sp(KeyEvent.KEYCODE_CAPS_LOCK, "Caps", 1.75f))
        home.addAll(letters("asdfghjkl"))
        home.add(k(KeyEvent.KEYCODE_SEMICOLON, ";", ":"))
        home.add(k(KeyEvent.KEYCODE_APOSTROPHE, "'", "\""))
        home.add(sp(KeyEvent.KEYCODE_ENTER, "Enter", 2.25f))

        val bottom = mutableListOf(mod(KeyEvent.KEYCODE_SHIFT_LEFT, "Shift", 2.25f))
        bottom.addAll(letters("zxcvbnm"))
        bottom.add(k(KeyEvent.KEYCODE_COMMA, ",", "<"))
        bottom.add(k(KeyEvent.KEYCODE_PERIOD, ".", ">"))
        bottom.add(k(KeyEvent.KEYCODE_SLASH, "/", "?"))
        bottom.add(
            KeySpec(
                KeyEvent.KEYCODE_DPAD_UP, "↑", kind = KeyKind.SPECIAL,
                fnCode = KeyEvent.KEYCODE_PAGE_UP, fnLabel = "PgUp"
            )
        )
        bottom.add(mod(KeyEvent.KEYCODE_SHIFT_RIGHT, "Shift", 1.75f))

        val space = listOf(
            mod(KeyEvent.KEYCODE_CTRL_LEFT, "Ctrl", 1.25f),
            mod(KeyEvent.KEYCODE_META_LEFT, "Win", 1.25f),
            mod(KeyEvent.KEYCODE_ALT_LEFT, "Alt", 1.25f),
            KeySpec(KeyEvent.KEYCODE_SPACE, "", width = 5.75f),
            mod(KeyEvent.KEYCODE_ALT_RIGHT, "AltGr", 1.25f),
            KeySpec(0, "Fn", width = 1.25f, kind = KeyKind.FN),
            KeySpec(
                KeyEvent.KEYCODE_DPAD_LEFT, "←", kind = KeyKind.SPECIAL,
                fnCode = KeyEvent.KEYCODE_MOVE_HOME, fnLabel = "Home"
            ),
            KeySpec(
                KeyEvent.KEYCODE_DPAD_DOWN, "↓", kind = KeyKind.SPECIAL,
                fnCode = KeyEvent.KEYCODE_PAGE_DOWN, fnLabel = "PgDn"
            ),
            KeySpec(
                KeyEvent.KEYCODE_DPAD_RIGHT, "→", kind = KeyKind.SPECIAL,
                fnCode = KeyEvent.KEYCODE_MOVE_END, fnLabel = "End"
            )
        )
        return listOf(numbers, top, home, bottom, space)
    }

    /** 75%: a function row and arrows, no navigation cluster or number pad. */
    private fun fullLayout(): List<List<KeySpec>> {
        val fRow = mutableListOf(sp(KeyEvent.KEYCODE_ESCAPE, "Esc"))
        for (i in 1..12) fRow.add(sp(KeyEvent.KEYCODE_F1 + i - 1, "F$i"))
        fRow.add(sp(KeyEvent.KEYCODE_SYSRQ, "PrtSc"))
        fRow.add(sp(KeyEvent.KEYCODE_FORWARD_DEL, "Del"))

        val numbers = mutableListOf(k(KeyEvent.KEYCODE_GRAVE, "`", "~"))
        numbers.addAll(digitKeys(withFn = false))
        numbers.add(k(KeyEvent.KEYCODE_MINUS, "-", "_"))
        numbers.add(k(KeyEvent.KEYCODE_EQUALS, "=", "+"))
        numbers.add(sp(KeyEvent.KEYCODE_DEL, "⌫", 2f))

        val top = mutableListOf(sp(KeyEvent.KEYCODE_TAB, "Tab", 1.5f))
        top.addAll(letters("qwertyuiop"))
        top.add(k(KeyEvent.KEYCODE_LEFT_BRACKET, "[", "{"))
        top.add(k(KeyEvent.KEYCODE_RIGHT_BRACKET, "]", "}"))
        top.add(KeySpec(KeyEvent.KEYCODE_BACKSLASH, "\\", "|", 1.5f))

        val home = mutableListOf(sp(KeyEvent.KEYCODE_CAPS_LOCK, "Caps", 1.75f))
        home.addAll(letters("asdfghjkl"))
        home.add(k(KeyEvent.KEYCODE_SEMICOLON, ";", ":"))
        home.add(k(KeyEvent.KEYCODE_APOSTROPHE, "'", "\""))
        home.add(sp(KeyEvent.KEYCODE_ENTER, "Enter", 2.25f))

        val bottom = mutableListOf(mod(KeyEvent.KEYCODE_SHIFT_LEFT, "Shift", 2.25f))
        bottom.addAll(letters("zxcvbnm"))
        bottom.add(k(KeyEvent.KEYCODE_COMMA, ",", "<"))
        bottom.add(k(KeyEvent.KEYCODE_PERIOD, ".", ">"))
        bottom.add(k(KeyEvent.KEYCODE_SLASH, "/", "?"))
        bottom.add(sp(KeyEvent.KEYCODE_DPAD_UP, "↑"))
        bottom.add(mod(KeyEvent.KEYCODE_SHIFT_RIGHT, "Shift", 1.75f))

        val space = listOf(
            mod(KeyEvent.KEYCODE_CTRL_LEFT, "Ctrl", 1.5f),
            mod(KeyEvent.KEYCODE_META_LEFT, "Win", 1.25f),
            mod(KeyEvent.KEYCODE_ALT_LEFT, "Alt", 1.25f),
            KeySpec(KeyEvent.KEYCODE_SPACE, "", width = 5.75f),
            mod(KeyEvent.KEYCODE_ALT_RIGHT, "AltGr", 1.25f),
            sp(KeyEvent.KEYCODE_MENU, "Menu"),
            sp(KeyEvent.KEYCODE_DPAD_LEFT, "←"),
            sp(KeyEvent.KEYCODE_DPAD_DOWN, "↓"),
            sp(KeyEvent.KEYCODE_DPAD_RIGHT, "→")
        )
        return listOf(fRow, numbers, top, home, bottom, space)
    }

    private fun compactLayout(): List<List<KeySpec>> {
        val numbers = digitKeys(withFn = true).toMutableList()
        numbers.add(KeySpec(KeyEvent.KEYCODE_MINUS, "-", "_", fnCode = KeyEvent.KEYCODE_F11, fnLabel = "F11"))
        numbers.add(KeySpec(KeyEvent.KEYCODE_EQUALS, "=", "+", fnCode = KeyEvent.KEYCODE_F12, fnLabel = "F12"))

        // Brackets and the backtick have no key of their own at this size.
        val topFn = mapOf(
            'q' to (KeyEvent.KEYCODE_GRAVE to "`"),
            'o' to (KeyEvent.KEYCODE_LEFT_BRACKET to "["),
            'p' to (KeyEvent.KEYCODE_RIGHT_BRACKET to "]")
        )
        val top = "qwertyuiop".map { c ->
            val fn = topFn[c]
            KeySpec(
                KeyEvent.KEYCODE_A + (c - 'a'), c.toString(),
                fnCode = fn?.first ?: 0, fnLabel = fn?.second
            )
        }.toMutableList()
        top.add(
            KeySpec(
                KeyEvent.KEYCODE_DEL, "⌫", width = 2f, kind = KeyKind.SPECIAL,
                fnCode = KeyEvent.KEYCODE_FORWARD_DEL, fnLabel = "Del"
            )
        )

        val home = mutableListOf(
            KeySpec(
                KeyEvent.KEYCODE_TAB, "Tab", width = 1.5f, kind = KeyKind.SPECIAL,
                fnCode = KeyEvent.KEYCODE_ESCAPE, fnLabel = "Esc"
            )
        )
        home.addAll(letters("asdfghjkl"))
        home.add(sp(KeyEvent.KEYCODE_ENTER, "⏎", 1.5f))

        val bottom = mutableListOf(mod(KeyEvent.KEYCODE_SHIFT_LEFT, "⇧", 1.5f))
        bottom.addAll(letters("zxcvbnm"))
        bottom.add(KeySpec(KeyEvent.KEYCODE_COMMA, ",", "<", fnCode = KeyEvent.KEYCODE_SEMICOLON, fnLabel = ";"))
        bottom.add(KeySpec(KeyEvent.KEYCODE_PERIOD, ".", ">", fnCode = KeyEvent.KEYCODE_APOSTROPHE, fnLabel = "'"))
        bottom.add(
            KeySpec(
                KeyEvent.KEYCODE_DPAD_UP, "↑", width = 1.5f, kind = KeyKind.SPECIAL,
                fnCode = KeyEvent.KEYCODE_PAGE_UP, fnLabel = "PgUp"
            )
        )

        val space = listOf(
            KeySpec(0, "Fn", width = 1.25f, kind = KeyKind.FN),
            mod(KeyEvent.KEYCODE_CTRL_LEFT, "Ctrl", 1.25f),
            mod(KeyEvent.KEYCODE_META_LEFT, "Win", 1.25f),
            mod(KeyEvent.KEYCODE_ALT_LEFT, "Alt", 1.25f),
            KeySpec(KeyEvent.KEYCODE_SPACE, "", width = 3f),
            KeySpec(KeyEvent.KEYCODE_SLASH, "/", "?", fnCode = KeyEvent.KEYCODE_BACKSLASH, fnLabel = "\\"),
            KeySpec(
                KeyEvent.KEYCODE_DPAD_LEFT, "←", kind = KeyKind.SPECIAL,
                fnCode = KeyEvent.KEYCODE_MOVE_HOME, fnLabel = "Home"
            ),
            KeySpec(
                KeyEvent.KEYCODE_DPAD_DOWN, "↓", kind = KeyKind.SPECIAL,
                fnCode = KeyEvent.KEYCODE_PAGE_DOWN, fnLabel = "PgDn"
            ),
            KeySpec(
                KeyEvent.KEYCODE_DPAD_RIGHT, "→", kind = KeyKind.SPECIAL,
                fnCode = KeyEvent.KEYCODE_MOVE_END, fnLabel = "End"
            )
        )
        return listOf(numbers, top, home, bottom, space)
    }

    private fun digitKeys(withFn: Boolean): List<KeySpec> {
        val shifted = "!@#$%^&*()"
        return (0 until 10).map { i ->
            val digit = (i + 1) % 10
            KeySpec(
                code = KeyEvent.KEYCODE_0 + digit,
                label = digit.toString(),
                shifted = shifted[i].toString(),
                fnCode = if (withFn) KeyEvent.KEYCODE_F1 + i else 0,
                fnLabel = if (withFn) "F${i + 1}" else null
            )
        }
    }
}
