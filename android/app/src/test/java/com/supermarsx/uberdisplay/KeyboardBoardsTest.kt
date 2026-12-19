package com.supermarsx.uberdisplay

import android.view.KeyEvent
import com.supermarsx.uberdisplay.input.BoardOptions
import com.supermarsx.uberdisplay.input.KeyKind
import com.supermarsx.uberdisplay.input.KeyOutput
import com.supermarsx.uberdisplay.input.KeySpec
import com.supermarsx.uberdisplay.input.KeyboardBoards
import com.supermarsx.uberdisplay.input.KeyboardLayouts
import com.supermarsx.uberdisplay.input.KeyboardLocale
import com.supermarsx.uberdisplay.input.KeyboardLocaleSet
import com.supermarsx.uberdisplay.input.KeyboardLocalizer
import com.supermarsx.uberdisplay.input.KeyboardPhysical
import com.supermarsx.uberdisplay.input.KeyboardStyle
import com.supermarsx.uberdisplay.input.KeyboardSwitcher
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.protocol.SimplePacketReader
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The wider set of layouts and boards: Apple boards and styles, the extra sizes, the picker's
 * groups, and changing the layout from the keyboard (order, what is stored, keys let go).
 */
class KeyboardBoardsTest {
    private val set: KeyboardLocaleSet get() = KeyboardLocalesTest.set

    private fun layout(id: String): KeyboardLocale = set.byId(id) ?: error("no layout $id")

    private fun board(id: String, size: String, options: BoardOptions = BoardOptions()): List<List<KeySpec>> =
        KeyboardLocalizer.localize(KeyboardLayouts.build(size), size, layout(id), options)

    private val apple = BoardOptions(style = KeyboardStyle.APPLE)

    // region data

    @Test
    fun theWiderSetOfLayoutsIsThere() {
        val wanted = listOf(
            "gb-ext", "gd", "be-comma", "pt-br-abnt", "se-no", "se-fi", "bs", "bs-cyrl", "me", "mk", "sq", "mt",
            "fo", "kk", "uz", "ky", "mn", "ka", "hy", "az", "tg", "tk", "ps", "ur", "ckb", "bn", "ta", "te", "kn",
            "ml", "gu", "pa", "mr", "si", "ne", "km", "lo", "my", "bo", "ha", "yo", "ig", "mi", "haw",
            "us-dvp", "us-norman", "mac-us", "mac-gb", "mac-de", "mac-fr", "mac-es", "mac-it", "mac-pt",
            "mac-sv", "mac-no", "mac-da", "mac-fi", "mac-de-ch", "mac-fr-ch", "mac-jp", "mac-kr", "mac-zh",
            "mac-ru", "mac-ar", "mac-he", "mac-el", "mac-tr", "mac-dvorak", "mac-colemak"
        )
        assertEquals(emptyList<String>(), wanted.filter { set.byId(it) == null })
        assertTrue("at least 150 layouts ship", set.layouts.size >= 150)
    }

    @Test
    fun everyLayoutHasAGroupAndAShortCode() {
        assertTrue(set.groups.isNotEmpty())
        for (layout in set.layouts) {
            assertTrue("${layout.id} group", layout.group in set.groups)
            assertTrue("${layout.id} code ${layout.code}", Regex("[A-Z]{2,3}").matches(layout.code))
        }
        val listed = set.grouped().flatMap { it.second }
        assertEquals(set.layouts.size, listed.size)
        assertEquals(set.layouts.map { it.id }.toSet(), listed.map { it.id }.toSet())
        assertEquals("DE", layout("de").code)
        assertEquals("Apple", layout("mac-de").group)
        // The group is searched, so "apple german" finds the macOS layout.
        assertEquals("mac-de", set.search("apple german").first().id)
    }

    @Test
    fun macLayoutsTakeTheirThirdLevelFromOption() {
        for (layout in set.layouts.filter { it.id.startsWith("mac-") }) assertTrue(layout.id, layout.apple)
        assertFalse(layout("de").apple)
        val e = layout("mac-us").keys["D03"]!!
        assertEquals("\u00B4", e.text(2))
        assertTrue("Option+E is a dead acute", e.isDead(2))
        assertEquals("\u20AC", layout("mac-de").keys["D03"]!!.text(2))
    }

    // endregion

    // region boards

    @Test
    fun theExtraSizesHaveEvenRows() {
        val widths = mapOf(
            "65" to 16.0, "96" to 19.0, "ortho" to 14.0, "ortho40" to 12.0, "split" to 16.5,
            "numpad-left" to 4.0, "apple" to 14.5, "apple-full" to 23.0
        )
        assertEquals(KeyboardBoards.EXTRA.toSet(), widths.keys)
        for ((size, width) in widths) {
            for (row in KeyboardLayouts.build(size)) {
                assertEquals("$size row", width, row.sumOf { it.width.toDouble() }, 1e-3)
            }
        }
        assertEquals(KeyboardLayouts.NAMES + KeyboardBoards.EXTRA, KeyboardBoards.NAMES)
        // The left-hand pad has the operators first.
        val left = KeyboardLayouts.build("numpad-left")
        assertEquals(KeyEvent.KEYCODE_NUMPAD_SUBTRACT, left[1][0].code)
        assertEquals(KeyEvent.KEYCODE_NUMPAD_ADD, left[2][0].code)
        assertEquals(2, left[2][0].rows)
    }

    @Test
    fun everyLayoutBuildsOnEverySizeInEveryStyle() {
        val variants = listOf(
            BoardOptions(),
            BoardOptions(style = KeyboardStyle.APPLE, langKey = BoardOptions.LANG_RIGHT),
            BoardOptions(style = KeyboardStyle.LINUX, langKey = BoardOptions.LANG_LEFT)
        )
        for (size in KeyboardBoards.NAMES) {
            val expected = KeyboardLayouts.build(size).map { row -> row.sumOf { it.width.toDouble() } }
            for (layout in set.layouts) {
                for (options in variants) {
                    val tag = "${layout.id} $size ${options.style}"
                    val rows = KeyboardLocalizer.localize(KeyboardLayouts.build(size), size, layout, options)
                    assertEquals(tag, expected.size, rows.size)
                    rows.forEachIndexed { index, row ->
                        assertEquals("$tag row $index", expected[index], row.sumOf { it.width.toDouble() }, 1e-3)
                        for (key in row) assertTrue("$tag: no key under 0.75", key.kind == KeyKind.GAP || key.width >= 0.75f)
                    }
                    val keys = rows.flatten()
                    assertTrue("$tag: one language key at most", keys.count { it.kind == KeyKind.LANG } <= 1)
                    if (KeyboardBoards.isNumpad(size)) continue
                    val codes = keys.filter { it.code != 0 && it.code != KeyEvent.KEYCODE_SPACE }.map { it.code }
                    assertEquals("$tag: no key twice", codes.size, codes.toSet().size)
                    for ((position, legends) in layout.keys) {
                        val code = KeyboardLocalizer.POSITION_CODES[position]!!
                        val direct = keys.filter { it.code == code }
                        val behindFn = keys.filter { it.fnCode == code }
                        assertEquals("$tag $position", 1, direct.size + behindFn.size)
                        if (direct.isNotEmpty()) {
                            assertTrue("$tag $position legend", direct[0].legends === legends)
                        } else {
                            assertTrue("$tag $position Fn legend", behindFn[0].fnLegends === legends)
                        }
                    }
                }
            }
        }
    }

    private fun spaceRow(rows: List<List<KeySpec>>) = rows.first { row -> row.any { it.code == KeyEvent.KEYCODE_SPACE } }

    @Test
    fun theAppleStylePutsControlOptionAndCommandInApplesOrder() {
        val row = spaceRow(board("us", "tkl", apple))
        val space = row.indexOfFirst { it.code == KeyEvent.KEYCODE_SPACE }
        val left = row.take(space).filter { it.kind == KeyKind.MODIFIER }
        assertEquals(
            listOf(KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_ALT_LEFT, KeyEvent.KEYCODE_META_LEFT),
            left.map { it.code }
        )
        assertEquals(listOf("\u2303", "\u2325", "\u2318"), left.map { it.label })
        val right = row.drop(space + 1).filter { it.kind == KeyKind.MODIFIER }
        assertEquals(
            listOf(KeyEvent.KEYCODE_META_RIGHT, KeyEvent.KEYCODE_ALT_RIGHT, KeyEvent.KEYCODE_CTRL_RIGHT),
            right.map { it.code }
        )
        assertEquals(listOf("\u2318", "\u2325", "\u2303"), right.map { it.label })
        assertTrue("an Apple board has no Menu key", row.none { it.code == KeyEvent.KEYCODE_MENU })

        val keys = board("us", "tkl", apple).flatten()
        assertEquals("\u21E7", keys.first { it.code == KeyEvent.KEYCODE_SHIFT_LEFT }.label)
        assertEquals("\u21EA", keys.first { it.code == KeyEvent.KEYCODE_CAPS_LOCK }.label)
        assertEquals("\u238B", keys.first { it.code == KeyEvent.KEYCODE_ESCAPE }.label)
        assertEquals("\u23CE", keys.first { it.code == KeyEvent.KEYCODE_ENTER }.label)
        assertEquals("F13", keys.first { it.code == KeyEvent.KEYCODE_SYSRQ }.label)

        // A row with one modifier right of Space keeps it as Option: it selects the third level.
        val small = spaceRow(board("mac-us", "75", apple))
        val smallRight = small.drop(small.indexOfFirst { it.code == KeyEvent.KEYCODE_SPACE } + 1)
            .filter { it.kind == KeyKind.MODIFIER }
        assertEquals(listOf(KeyEvent.KEYCODE_ALT_RIGHT), smallRight.map { it.code })
        assertEquals("\u2325", smallRight[0].label)

        // The compact Apple keyboard is already in that order and stays so.
        val compact = spaceRow(board("mac-us", "apple", apple))
        assertEquals(KeyKind.FN, compact[0].kind)
        assertEquals(
            listOf(
                KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_ALT_LEFT, KeyEvent.KEYCODE_META_LEFT,
                KeyEvent.KEYCODE_META_RIGHT, KeyEvent.KEYCODE_ALT_RIGHT
            ),
            compact.filter { it.kind == KeyKind.MODIFIER }.map { it.code }
        )
    }

    @Test
    fun theLinuxStyleNamesTheWindowsKeySuperAndThePcStyleChangesNothing() {
        val linux = board("us", "tkl", BoardOptions(style = KeyboardStyle.LINUX)).flatten()
        assertEquals("Super", linux.first { it.code == KeyEvent.KEYCODE_META_LEFT }.label)
        assertEquals("Ctrl", linux.first { it.code == KeyEvent.KEYCODE_CTRL_LEFT }.label)
        val pc = board("us", "tkl").flatten()
        assertEquals("Win", pc.first { it.code == KeyEvent.KEYCODE_META_LEFT }.label)
        assertTrue(pc.any { it.code == KeyEvent.KEYCODE_MENU })
        assertTrue("no language key unless asked for", pc.none { it.kind == KeyKind.LANG })
    }

    @Test
    fun appleIsoBoardsHaveTheirTwoKeysWhereApplePrintsThem() {
        val rows = board("mac-de", "apple", apple)
        // Left of 1 is the circumflex, beside the left Shift the angle brackets.
        val leftOfOne = rows[1][0]
        assertEquals(KeyboardLocalizer.KEY_ISO_EXTRA, leftOfOne.code)
        assertEquals("^", leftOfOne.label)
        val bottom = rows.first { row -> row.any { it.code == KeyEvent.KEYCODE_SHIFT_LEFT } }
        val besideShift = bottom[bottom.indexOfFirst { it.code == KeyEvent.KEYCODE_SHIFT_LEFT } + 1]
        assertEquals(KeyEvent.KEYCODE_GRAVE, besideShift.code)
        assertEquals("<", besideShift.label)
        // A PC layout on the same board is not swapped.
        assertEquals(KeyEvent.KEYCODE_GRAVE, board("de", "apple", apple)[1][0].code)
    }

    @Test
    fun theAppleJapaneseBoardHasItsOwnKeys() {
        val rows = board("mac-jp", "apple", apple)
        val keys = rows.flatten()
        assertTrue("no key left of 1", keys.none { it.code == KeyEvent.KEYCODE_GRAVE })
        assertEquals(KeyEvent.KEYCODE_1, rows[1][0].code)
        assertTrue(keys.any { it.code == KeyEvent.KEYCODE_YEN })
        val row = spaceRow(rows)
        val space = row.indexOfFirst { it.code == KeyEvent.KEYCODE_SPACE }
        assertEquals(KeyEvent.KEYCODE_EISU, row[space - 1].code)
        assertEquals("\u82F1\u6570", row[space - 1].label)
        assertEquals(KeyEvent.KEYCODE_KANA, row[space + 1].code)
        assertEquals("\u304B\u306A", row[space + 1].label)
        // The Korean Apple board has no keys of its own.
        assertTrue(board("mac-kr", "apple", apple).flatten().none { it.code == KeyboardLocalizer.KEY_HANGUL })
    }

    @Test
    fun thePhysicalFormCanBeSetApartFromTheLayout() {
        val iso = board("us", "tkl", BoardOptions(physical = KeyboardPhysical.ISO)).flatten()
        val extra = iso.single { it.code == KeyboardLocalizer.KEY_ISO_EXTRA }
        assertEquals("the US layout has no legend for it", "", extra.label)
        assertEquals(2, iso.first { it.code == KeyEvent.KEYCODE_ENTER }.rows)

        val ansi = board("de", "tkl", BoardOptions(physical = KeyboardPhysical.ANSI)).flatten()
        assertTrue(ansi.none { it.code == KeyboardLocalizer.KEY_ISO_EXTRA })
        assertEquals(1, ansi.first { it.code == KeyEvent.KEYCODE_ENTER }.rows)

        val korean = board("us", "tkl", BoardOptions(physical = KeyboardPhysical.ANSI, korean = true)).flatten()
        assertTrue(korean.any { it.code == KeyboardLocalizer.KEY_HANGUL })
        assertTrue(korean.any { it.code == KeyboardLocalizer.KEY_HANJA })
    }

    @Test
    fun boardsWithoutRoomPutTheExtraKeysBehindFn() {
        val forty = board("de", "ortho40").flatten()
        assertEquals(KeyboardLocalizer.KEY_ISO_EXTRA, forty.first { it.code == KeyEvent.KEYCODE_Z }.fnCode)
        // The digits are behind Fn on the top row, with the legends of the layout.
        assertEquals(KeyEvent.KEYCODE_1, forty.first { it.code == KeyEvent.KEYCODE_Q }.fnCode)
        val jp = board("jp", "ortho40").flatten()
        assertEquals(KeyEvent.KEYCODE_YEN, jp.first { it.code == KeyEvent.KEYCODE_C }.fnCode)
        assertEquals(KeyEvent.KEYCODE_RO, jp.first { it.code == KeyEvent.KEYCODE_X }.fnCode)
    }

    @Test
    fun theLanguageKeySitsBesideSpaceWithTheCodeOfTheLayout() {
        for (size in KeyboardBoards.NAMES.filter { !KeyboardBoards.isNumpad(it) }) {
            val plain = spaceRow(board("de", size))
            val right = spaceRow(board("de", size, BoardOptions(langKey = BoardOptions.LANG_RIGHT)))
            val key = right.single { it.kind == KeyKind.LANG }
            assertEquals("DE", key.label)
            assertEquals(0, key.code)
            val at = right.indexOf(key)
            assertEquals("$size: right of Space", KeyEvent.KEYCODE_SPACE, right[at - 1].code)
            assertEquals(
                "$size: its room comes from Space",
                plain.filter { it.code == KeyEvent.KEYCODE_SPACE }.sumOf { it.width.toDouble() } - 1.0,
                right.filter { it.code == KeyEvent.KEYCODE_SPACE }.sumOf { it.width.toDouble() }, 1e-3
            )
            val left = spaceRow(board("de", size, BoardOptions(langKey = BoardOptions.LANG_LEFT)))
            assertEquals("$size: left of Space", KeyEvent.KEYCODE_SPACE, left[left.indexOfFirst { it.kind == KeyKind.LANG } + 1].code)
            assertTrue(spaceRow(board("de", size, BoardOptions(langKey = BoardOptions.LANG_HIDDEN))).none { it.kind == KeyKind.LANG })
        }
        assertEquals("RU", board("ru", "75", BoardOptions(langKey = BoardOptions.LANG_RIGHT)).flatten().single { it.kind == KeyKind.LANG }.label)
        // The number pads have no Space and no language key.
        assertTrue(board("de", "numpad", BoardOptions(langKey = BoardOptions.LANG_RIGHT)).flatten().none { it.kind == KeyKind.LANG })
    }

    // endregion

    // region style and modifiers

    @Test
    fun theStyleFollowsTheLayoutUnlessOneIsChosen() {
        assertEquals(KeyboardStyle.APPLE, BoardOptions.style("auto", layout("mac-us"), "75"))
        assertEquals(KeyboardStyle.PC, BoardOptions.style("auto", layout("us"), "75"))
        assertEquals(KeyboardStyle.PC, BoardOptions.style(null, null, "75"))
        assertEquals(KeyboardStyle.PC, BoardOptions.style("pc", layout("mac-us"), "75"))
        assertEquals(KeyboardStyle.APPLE, BoardOptions.style("apple", layout("us"), "full"))
        assertEquals(KeyboardStyle.LINUX, BoardOptions.style("linux", layout("us"), "full"))
        // The Apple sizes are Apple's whatever the setting.
        assertEquals(KeyboardStyle.APPLE, BoardOptions.style("pc", layout("us"), "apple"))
        assertEquals(KeyboardStyle.APPLE, BoardOptions.style("linux", layout("us"), "apple-full"))
    }

    @Test
    fun thePcIsAMacWhenSetOrReported() {
        assertTrue(BoardOptions.hostIsMac("macos", 0))
        assertFalse(BoardOptions.hostIsMac("windows", 2))
        assertFalse(BoardOptions.hostIsMac("linux", 2))
        assertTrue(BoardOptions.hostIsMac("auto", 2))
        assertFalse("not reported is taken as Windows", BoardOptions.hostIsMac("auto", 0))
        assertFalse(BoardOptions.hostIsMac(null, 1))
        assertFalse(BoardOptions.hostIsMac("auto", 3))
    }

    @Test
    fun controlAndCommandTradePlacesOnlyBetweenDifferentFamilies() {
        assertTrue("Apple board, Windows PC", KeyOutput.swaps(appleBoard = true, hostIsMac = false, commandAs = "ctrl"))
        assertTrue("PC board, Mac", KeyOutput.swaps(appleBoard = false, hostIsMac = true, commandAs = "ctrl"))
        assertTrue("Ctrl is the default", KeyOutput.swaps(appleBoard = true, hostIsMac = false, commandAs = null))
        assertFalse(KeyOutput.swaps(appleBoard = true, hostIsMac = false, commandAs = "win"))
        assertFalse(KeyOutput.swaps(appleBoard = true, hostIsMac = true, commandAs = "ctrl"))
        assertFalse(KeyOutput.swaps(appleBoard = false, hostIsMac = false, commandAs = "ctrl"))

        val out = KeyOutput().apply { swapCommand = true }
        assertEquals(KeyEvent.KEYCODE_CTRL_LEFT, out.send(KeyEvent.KEYCODE_META_LEFT, true))
        assertEquals(KeyEvent.KEYCODE_CTRL_LEFT, out.send(KeyEvent.KEYCODE_META_LEFT, false))
        assertEquals(KeyEvent.KEYCODE_META_RIGHT, out.send(KeyEvent.KEYCODE_CTRL_RIGHT, true))
        // Option is Alt and every other key goes out as it is.
        assertEquals(KeyEvent.KEYCODE_ALT_LEFT, out.send(KeyEvent.KEYCODE_ALT_LEFT, true))
        assertEquals(KeyEvent.KEYCODE_ALT_RIGHT, out.send(KeyEvent.KEYCODE_ALT_RIGHT, true))
        assertEquals(KeyEvent.KEYCODE_C, out.send(KeyEvent.KEYCODE_C, true))
        assertEquals(KeyEvent.KEYCODE_SHIFT_LEFT, out.send(KeyEvent.KEYCODE_SHIFT_LEFT, true))

        val plain = KeyOutput()
        assertEquals(KeyEvent.KEYCODE_META_LEFT, plain.send(KeyEvent.KEYCODE_META_LEFT, true))
        assertEquals(KeyEvent.KEYCODE_CTRL_LEFT, plain.send(KeyEvent.KEYCODE_CTRL_LEFT, true))
    }

    @Test
    fun aModifierIsLetGoWithTheCodeItWentDownWithWhenTheLayoutChanges() {
        // Command is held on an Apple board driving Windows, so Ctrl is down on the PC.
        val out = KeyOutput().apply { swapCommand = true }
        assertEquals(KeyEvent.KEYCODE_CTRL_LEFT, out.send(KeyEvent.KEYCODE_META_LEFT, true))
        // The switch to a PC layout ends the swap before the key is let go.
        out.swapCommand = false
        assertEquals("Ctrl is released, not the Windows key", KeyEvent.KEYCODE_CTRL_LEFT, out.send(KeyEvent.KEYCODE_META_LEFT, false))
        // After that the key follows the new mapping.
        assertEquals(KeyEvent.KEYCODE_META_LEFT, out.send(KeyEvent.KEYCODE_META_LEFT, true))
        assertEquals(KeyEvent.KEYCODE_META_LEFT, out.send(KeyEvent.KEYCODE_META_LEFT, false))
    }

    @Test
    fun aLayoutChangeLetsGoOfEveryHeldAndLatchedKeyOnce() {
        val held = listOf(KeyEvent.KEYCODE_SHIFT_LEFT, 0, KeyEvent.KEYCODE_A, 0)
        val latched = listOf(KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_ALT_RIGHT, KeyEvent.KEYCODE_SHIFT_LEFT)
        assertEquals(
            listOf(
                KeyEvent.KEYCODE_SHIFT_LEFT, KeyEvent.KEYCODE_A, KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_ALT_RIGHT
            ),
            KeyOutput.releaseOrder(held, latched)
        )
        assertEquals(emptyList<Int>(), KeyOutput.releaseOrder(listOf(0), emptyList()))
    }

    // endregion

    // region switching

    private val known: (String) -> Boolean = { set.byId(it) != null }

    @Test
    fun theLayoutsToSwitchBetweenDefaultToTheOneInUseAndTheDeviceLanguage() {
        assertEquals(listOf("us", "de"), KeyboardSwitcher.enabled("", "us", "de", known))
        assertEquals(listOf("us", "de"), KeyboardSwitcher.enabled(null, "us", "de", known))
        assertEquals("the same layout is listed once", listOf("de"), KeyboardSwitcher.enabled("", "de", "de", known))
        assertEquals(listOf("us"), KeyboardSwitcher.enabled("", "us", null, known))
        // A stored list is used in its order; ids that are not shipped drop out.
        assertEquals(listOf("fr", "us", "ru"), KeyboardSwitcher.enabled("fr, us,nothing,ru,fr", "de", "de", known))
        assertEquals(listOf("us", "de"), KeyboardSwitcher.enabled("nothing", "us", "de", known))
    }

    @Test
    fun aTapOnTheLanguageKeyStepsThroughTheLayoutsInOrder() {
        val enabled = listOf("us", "de", "ru")
        assertEquals("de", KeyboardSwitcher.next(enabled, "us"))
        assertEquals("ru", KeyboardSwitcher.next(enabled, "de"))
        assertEquals("round to the first", "us", KeyboardSwitcher.next(enabled, "ru"))
        assertEquals("backwards", "ru", KeyboardSwitcher.next(enabled, "us", -1))
        assertEquals("us", KeyboardSwitcher.next(enabled, "de", -1))
        // A layout chosen elsewhere is followed by the first of the list.
        assertEquals("us", KeyboardSwitcher.next(enabled, "fr"))
        assertEquals("ru", KeyboardSwitcher.next(enabled, "fr", -1))
        assertNull("nothing to step to", KeyboardSwitcher.next(listOf("us"), "us"))
        assertNull(KeyboardSwitcher.next(emptyList(), "us"))
        // A full round comes back to the start.
        var at = "us"
        val seen = ArrayList<String>()
        repeat(3) {
            at = KeyboardSwitcher.next(enabled, at)!!
            seen.add(at)
        }
        assertEquals(listOf("de", "ru", "us"), seen)
    }

    @Test
    fun aSwitchIsStoredAsTheLayoutOfTheModeAndAsTheMostRecent() {
        assertEquals("kbd_locale", KeyboardSwitcher.localeKey(false, KeyboardSwitcher.MODE_KEYBOARD))
        assertEquals("kbd_locale", KeyboardSwitcher.localeKey(false, KeyboardSwitcher.MODE_DECK))
        assertEquals("kbd_locale", KeyboardSwitcher.localeKey(false, KeyboardSwitcher.MODE_OVERLAY))
        assertEquals("kbd_locale", KeyboardSwitcher.localeKey(true, KeyboardSwitcher.MODE_KEYBOARD))
        assertEquals("kbd_locale_deck", KeyboardSwitcher.localeKey(true, KeyboardSwitcher.MODE_DECK))
        assertEquals("kbd_locale_overlay", KeyboardSwitcher.localeKey(true, KeyboardSwitcher.MODE_OVERLAY))

        val shared = KeyboardSwitcher.switchEdits(false, KeyboardSwitcher.MODE_DECK, "de", "us,de,fr")
        assertEquals(mapOf("kbd_locale" to "de", "kbd_locale_recents" to "de,us,fr"), shared)
        val own = KeyboardSwitcher.switchEdits(true, KeyboardSwitcher.MODE_OVERLAY, "ru", null)
        assertEquals(mapOf("kbd_locale_overlay" to "ru", "kbd_locale_recents" to "ru"), own)
    }

    @Test
    fun recentsFavouritesAndTheOrderAreKeptAsLists() {
        assertEquals(listOf("de", "us", "fr"), KeyboardSwitcher.pushRecent(listOf("us", "de", "fr"), "de"))
        val many = (1..9).map { "l$it" }
        val pushed = KeyboardSwitcher.pushRecent(many, "new")
        assertEquals(KeyboardSwitcher.MAX_RECENTS, pushed.size)
        assertEquals("new", pushed.first())

        assertEquals(listOf("us", "de"), KeyboardSwitcher.toggle(listOf("us"), "de"))
        assertEquals(listOf("us"), KeyboardSwitcher.toggle(listOf("us", "de"), "de"))

        val order = listOf("us", "de", "ru")
        assertEquals(listOf("de", "us", "ru"), KeyboardSwitcher.move(order, 1, -1))
        assertEquals(listOf("us", "ru", "de"), KeyboardSwitcher.move(order, 1, 1))
        assertEquals("the first cannot move up", order, KeyboardSwitcher.move(order, 0, -1))
        assertEquals("the last cannot move down", order, KeyboardSwitcher.move(order, 2, 1))

        assertEquals(listOf("us", "de"), KeyboardSwitcher.ids(" us, de ,,us"))
        assertEquals(emptyList<String>(), KeyboardSwitcher.ids(null))
        assertEquals("us,de", KeyboardSwitcher.join(listOf("us", "de", "us")))
    }

    // endregion

    // region what the PC runs

    @Test
    fun hostInfoMaySayWhatThePcRuns() {
        fun hostInfo(tail: ByteArray): Packet.HostInfo {
            val name = "PC".toByteArray()
            val version = "1.0".toByteArray()
            val wire = byteArrayOf(26, 1) + ByteArray(16) { (it + 1).toByte() } +
                byteArrayOf(name.size.toByte()) + name + byteArrayOf(version.size.toByte()) + version + tail
            return SimplePacketReader().read(wire) as Packet.HostInfo
        }
        assertEquals(0, hostInfo(ByteArray(0)).os)
        // An empty layout field, then the byte.
        assertEquals(2, hostInfo(byteArrayOf(0, 2)).os)
        assertEquals("", hostInfo(byteArrayOf(0, 2)).keyboardLayout)
        val klid = "00000409".toByteArray()
        val both = hostInfo(byteArrayOf(klid.size.toByte()) + klid + byteArrayOf(3, 7))
        assertEquals("00000409", both.keyboardLayout)
        assertEquals(3, both.os)
        assertEquals("a layout alone leaves it unknown", 0, hostInfo(byteArrayOf(klid.size.toByte()) + klid).os)
        assertEquals("a value outside 1 to 3 is unknown", 0, hostInfo(byteArrayOf(0, 9)).os)
    }

    // endregion
}
