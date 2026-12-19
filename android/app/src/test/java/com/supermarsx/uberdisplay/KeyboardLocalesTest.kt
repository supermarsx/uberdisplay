package com.supermarsx.uberdisplay

import android.view.KeyEvent
import com.supermarsx.uberdisplay.input.DeadKeys
import com.supermarsx.uberdisplay.input.KeyKind
import com.supermarsx.uberdisplay.input.KeyLegends
import com.supermarsx.uberdisplay.input.KeySpec
import com.supermarsx.uberdisplay.input.KeyTyping
import com.supermarsx.uberdisplay.input.KeyboardLayouts
import com.supermarsx.uberdisplay.input.KeyboardLocale
import com.supermarsx.uberdisplay.input.KeyboardLocaleSet
import com.supermarsx.uberdisplay.input.KeyboardLocalizer
import com.supermarsx.uberdisplay.input.KeyboardPhysical
import com.supermarsx.uberdisplay.input.TextSender
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.FramedPacketWriter
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.protocol.SimplePacketReader
import com.supermarsx.uberdisplay.protocol.SimplePacketWriter
import java.io.File
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The shipped keyboard languages: the data, the boards built from it, and typed characters. */
class KeyboardLocalesTest {
    companion object {
        /** Gradle runs unit tests in the module folder; an IDE may run them one level up. */
        private fun assetFile(): File =
            listOf("src/main/assets/keyboard/layouts.txt", "app/src/main/assets/keyboard/layouts.txt")
                .map { File(it) }
                .first { it.isFile }

        val set: KeyboardLocaleSet by lazy { KeyboardLocaleSet.parse(assetFile().readText(Charsets.UTF_8)) }

        private val SIZES = listOf("full", "tkl", "75", "60", "phone", "numpad")
    }

    private fun layout(id: String): KeyboardLocale = set.byId(id) ?: error("no layout $id")

    private fun board(id: String, size: String): List<List<KeySpec>> =
        KeyboardLocalizer.localize(KeyboardLayouts.build(size), size, layout(id))

    // region data

    @Test
    fun everyLayoutLoadsWithAUniqueIdAndAName() {
        assertTrue("at least sixty layouts ship", set.layouts.size >= 60)
        assertEquals(set.layouts.size, set.layouts.map { it.id }.toSet().size)
        for (layout in set.layouts) {
            assertTrue("${layout.id} has a name", layout.name.isNotBlank())
            assertTrue("${layout.id} names its source", layout.source.isNotBlank())
        }
    }

    @Test
    fun theLayoutsAskedForAreAllThere() {
        val wanted = listOf(
            "us", "us-intl", "gb", "ie", "ca-multi", "ca-fr", "us-dvorak", "us-dvorak-l", "us-dvorak-r",
            "us-colemak", "us-colemak-dh", "us-workman", "de", "de-ch", "de-at", "fr", "fr-be", "fr-bepo",
            "fr-ch", "es", "es-latam", "pt", "pt-br", "it", "nl", "be", "da", "no", "sv", "fi", "is", "pl",
            "cs", "cs-qwerty", "sk", "hu", "ro", "hr", "sl", "sr-latn", "sr", "bg", "ru", "ua", "by", "gr",
            "tr", "tr-f", "il", "ar", "fa", "hi", "th", "vi", "jp", "kr", "zh", "et", "lv", "lt"
        )
        assertEquals(emptyList<String>(), wanted.filter { set.byId(it) == null })
    }

    @Test
    fun everyLayoutHasExactlyThePositionsOfItsBoard() {
        for (layout in set.layouts) {
            assertEquals(
                "${layout.id} (${layout.physical})",
                layout.expectedPositions().sorted(), layout.keys.keys.sorted()
            )
            for ((position, legends) in layout.keys) {
                assertEquals("${layout.id} $position", 4, legends.levels.size)
                for (level in 0..3) {
                    if (legends.isDead(level)) {
                        assertTrue("${layout.id} $position dead level $level has a legend", legends.text(level).isNotEmpty())
                    }
                }
            }
            // A handful of Indic charts leave a key without output; nothing else may be blank.
            val blank = layout.keys.count { it.value.text(0).isEmpty() }
            assertTrue("${layout.id} has $blank blank keys", blank <= 4)
        }
    }

    @Test
    fun aPositionListedTwiceIsRefused() {
        val text = "@\tx\tansi\t\tX\t\t\t\t\tsrc\nk\tE01\t1\t!\t\t\t0\nk\tE01\t2\t@\t\t\t0\n"
        try {
            KeyboardLocaleSet.parse(text)
            error("a duplicate position was accepted")
        } catch (expected: IllegalArgumentException) {
            assertTrue(expected.message.orEmpty().contains("E01"))
        }
    }

    @Test
    fun extraKeysArePresentWhereTheBoardHasThem() {
        assertEquals(KeyboardPhysical.ANSI, layout("us").physical)
        assertNull(layout("us").keys["B00"])
        for (id in listOf("gb", "de", "de-ch", "fr", "fr-be", "fr-bepo", "es", "it", "da", "no", "sv", "fi", "hu", "cs", "tr")) {
            assertEquals(id, KeyboardPhysical.ISO, layout(id).physical)
            assertNotNull("$id has the extra ISO key", layout(id).keys["B00"])
            assertNull("$id has no ABNT or JIS key", layout(id).keys["B11"])
        }
        val abnt = layout("pt-br")
        assertEquals(KeyboardPhysical.ABNT, abnt.physical)
        assertEquals("\\", abnt.keys["B00"]!!.text(0))
        assertEquals("/", abnt.keys["B11"]!!.text(0))
        assertEquals("?", abnt.keys["B11"]!!.text(1))
        val jis = layout("jp")
        assertEquals(KeyboardPhysical.JIS, jis.physical)
        assertEquals("\\", jis.keys["E13"]!!.text(0))
        assertEquals("_", jis.keys["B11"]!!.text(1))
        assertNull("JIS has no key between Shift and Z", jis.keys["B00"])
        assertNull("the key left of 1 switches the input method", jis.keys["E00"])
        assertEquals("ja", jis.ime)
        assertEquals("ko", layout("kr").ime)
        assertEquals("zh", layout("zh").ime)
    }

    @Test
    fun legendsAreThoseOfTheLanguage() {
        assertEquals("z", layout("de").keys["D06"]!!.text(0))
        assertEquals("y", layout("de").keys["B01"]!!.text(0))
        assertEquals("@", layout("de").keys["D01"]!!.text(2))
        assertEquals("a", layout("fr").keys["D01"]!!.text(0))
        assertEquals("1", layout("fr").keys["E01"]!!.text(1))
        assertEquals("\u0439", layout("ru").keys["D01"]!!.text(0))
        assertEquals("\u05E9", layout("il").keys["C01"]!!.text(0))
        assertEquals("b", layout("fr-bepo").keys["D01"]!!.text(0))
        assertEquals("f", layout("us-colemak").keys["D03"]!!.text(0))
        assertEquals("m", layout("us-colemak-dh").keys["C06"]!!.text(0))
        assertEquals("d", layout("us-workman").keys["D02"]!!.text(0))
        assertEquals("'", layout("us-dvorak").keys["D01"]!!.text(0))
        assertEquals("\u00A3", layout("gb").keys["E03"]!!.text(1))
        assertTrue(layout("de").hasAltGr)
        assertFalse(layout("us").hasAltGr)
        // Austria has no chart of its own on Windows: same legends as German.
        assertEquals(
            layout("de").keys.mapValues { it.value.levels },
            layout("de-at").keys.mapValues { it.value.levels }
        )
    }

    @Test
    fun deadKeysAreMarked() {
        val circumflex = layout("de").keys["E00"]!!
        assertEquals("^", circumflex.text(0))
        assertTrue(circumflex.isDead(0))
        assertFalse(circumflex.isDead(1))
        val acute = layout("de").keys["E12"]!!
        assertTrue(acute.isDead(0) && acute.isDead(1))
        val quote = layout("us-intl").keys["C11"]!!
        assertTrue(quote.isDead(0) && quote.isDead(1))
        assertEquals(0, layout("us").keys.values.sumOf { it.dead })
        assertTrue(layout("fr-bepo").keys["D06"]!!.isDead(0))
    }

    @Test
    fun legendsThatDoNotShowOnTheirOwnGetAVisibleForm() {
        assertEquals("\u25CC\u0301", KeyLegends.display("\u0301"))
        assertEquals("ZWNJ", KeyLegends.display("\u200C"))
        assertEquals("NBSP", KeyLegends.display("\u00A0"))
        assertEquals("a", KeyLegends.display("a"))
        assertEquals("\\", KeyboardLocaleSet.unescape("\\u{5C}"))
        assertEquals("a\u0301", KeyboardLocaleSet.unescape("a\\u{301}"))
    }

    // endregion

    // region choosing a layout

    @Test
    fun theDeviceLanguagePicksItsUsualLayout() {
        fun id(language: String, country: String = "", script: String = "") =
            set.forLocale(language, country, script)?.id
        assertEquals("us", id("en", "US"))
        assertEquals("us", id("en", "AU"))
        assertEquals("gb", id("en", "GB"))
        assertEquals("ie", id("en", "IE"))
        assertEquals("de", id("de", "DE"))
        assertEquals("de-ch", id("de", "CH"))
        assertEquals("de-at", id("de", "AT"))
        assertEquals("fr", id("fr", "FR"))
        assertEquals("fr-be", id("fr", "BE"))
        assertEquals("fr-ch", id("fr", "CH"))
        assertEquals("ca-fr", id("fr", "CA"))
        assertEquals("es", id("es", "ES"))
        assertEquals("es-latam", id("es", "MX"))
        assertEquals("es-latam", id("es", "419"))
        assertEquals("pt", id("pt", "PT"))
        assertEquals("pt-br", id("pt", "BR"))
        assertEquals("pt-br", id("pt"))
        assertEquals("be", id("nl", "BE"))
        // Windows sets up the Netherlands with US International.
        assertEquals("us-intl", id("nl", "NL"))
        assertEquals("no", id("nb", "NO"))
        assertEquals("sr", id("sr", "RS"))
        assertEquals("sr-latn", id("sr", "RS", "Latn"))
        assertEquals("il", id("iw"))
        assertEquals("il", id("he", "IL"))
        assertEquals("zh", id("zh", "CN"))
        assertEquals("zh-hant", id("zh", "TW"))
        assertEquals("zh-hant", id("zh", "", "Hant"))
        assertEquals("jp", id("ja", "JP"))
        assertEquals("kr", id("ko", "KR"))
        assertEquals("ua", id("uk", "UA"))
        assertNull(id("xx"))
        assertNull(id(""))
    }

    @Test
    fun matchThePcFallsThroughToTheDeviceLanguageAndThenToUs() {
        // The PC reports its layout: that wins over the device language.
        val pc = set.resolve("auto", "0000040C", "de", "DE")
        assertEquals("fr", pc.layout.id)
        assertEquals(KeyboardLocaleSet.Origin.PC, pc.origin)
        // No report (what every host does today): the device language.
        val device = set.resolve("auto", null, "de", "CH")
        assertEquals("de-ch", device.layout.id)
        assertEquals(KeyboardLocaleSet.Origin.DEVICE_LANGUAGE, device.origin)
        // A report we know nothing close to: the device language, and the summary says so.
        val unmatched = set.resolve("auto", "0badf00d", "de")
        assertEquals("de", unmatched.layout.id)
        assertEquals(KeyboardLocaleSet.Origin.PC_UNMATCHED, unmatched.origin)
        assertEquals("0badf00d", unmatched.hostKlid)
        // Neither: US.
        val fallback = set.resolve(null, null, "xx")
        assertEquals("us", fallback.layout.id)
        assertEquals(KeyboardLocaleSet.Origin.DEFAULT, fallback.origin)
        // A chosen layout is used as it is, and an id that no longer exists counts as "Match the PC".
        val chosen = set.resolve("ru", "00000407", "de")
        assertEquals("ru", chosen.layout.id)
        assertEquals(KeyboardLocaleSet.Origin.CHOSEN, chosen.origin)
        assertEquals("de", set.resolve("gone", null, "de").layout.id)
    }

    @Test
    fun theLayoutsAPcReportsMapToTheClosestBundledOne() {
        // KLID -> bundled layout. 00000416 is what Windows calls "Portuguese (Brazil ABNT)"; its
        // ABNT2 layout is 00010416.
        val table = mapOf(
            "00000409" to "us",
            "00020409" to "us-intl",
            "00000809" to "gb",
            "00000816" to "pt",
            "00000416" to "pt-br-abnt",
            "00010416" to "pt-br",
            "00000407" to "de",
            "0000040C" to "fr",
            "00010409" to "us-dvorak",
            "00000411" to "jp",
            "00000412" to "kr"
        )
        for ((klid, id) in table) {
            val resolved = set.resolve("auto", klid, "en", "US")
            assertEquals(klid, id, resolved.layout.id)
            assertEquals(klid, KeyboardLocaleSet.Origin.PC, resolved.origin)
        }
        // A variant we do not bundle: the usual layout of its language (German IBM -> German).
        val close = set.resolve("auto", "00010407", "en", "US")
        assertEquals("de", close.layout.id)
        assertEquals(KeyboardLocaleSet.Origin.PC_CLOSE, close.origin)
        // An id whose language we do not know either, with the PC's language tag: the tag decides.
        val byTag = set.resolve("auto", "0badf00d", "en", "US", hostLanguage = "pt-PT")
        assertEquals("pt", byTag.layout.id)
        assertEquals(KeyboardLocaleSet.Origin.PC_CLOSE, byTag.origin)
        assertEquals("pt", set.closeTo(null, "pt-PT")?.id)
        assertNull(set.closeTo("0badf00d", "xx-YY"))
    }

    @Test
    fun windowsLayoutIdsMapToLayouts() {
        assertEquals("us", set.forKlid("00000409")?.id)
        assertEquals("us-intl", set.forKlid("00020409")?.id)
        assertEquals("de", set.forKlid("00000407")?.id)
        assertEquals("pt-br", set.forKlid("00010416")?.id)
        assertEquals("jp", set.forKlid("00000411")?.id)
        assertEquals("fr", set.forKlid(" 40c ")?.id)
        assertNull(set.forKlid(""))
        assertNull(set.forKlid(null))
        val seen = HashSet<String>()
        for (layout in set.layouts) for (klid in layout.klids) {
            assertTrue("$klid is eight hex digits", Regex("[0-9a-f]{8}").matches(klid))
            assertTrue("$klid is claimed once", seen.add(klid))
        }
    }

    @Test
    fun theSearchFilterFindsLayoutsByNameNativeNameFamilyAndBoard() {
        fun ids(query: String) = set.search(query).map { it.id }
        assertEquals(set.layouts.size, ids("").size)
        assertEquals(set.layouts.size, ids("   ").size)
        assertEquals("names are listed in order", ids("").sortedBy { layout(it).name.lowercase() }, ids(""))
        assertEquals("de", ids("german").first())
        assertTrue(ids("german").containsAll(listOf("de", "de-ch", "de-at")))
        assertTrue("native names match", "de" in ids("deutsch"))
        assertTrue("accents are optional", "fr" in ids("francais"))
        assertTrue("case is ignored", "es-latam" in ids("LATIN"))
        assertTrue(ids("azerty").containsAll(listOf("fr", "fr-be", "be")))
        // Every Dvorak: the Windows three, Programmer Dvorak and the Apple one.
        assertEquals(
            listOf("mac-dvorak", "us-dvorak", "us-dvorak-l", "us-dvorak-r", "us-dvp"),
            ids("dvorak").sorted()
        )
        assertEquals(listOf("us-dvorak-l"), ids("dvorak left"))
        // The board's name finds the layouts drawn on it: ABNT2 and the older ABNT, PC and Apple JIS.
        assertEquals(listOf("pt-br", "pt-br-abnt"), ids("abnt").sorted())
        assertEquals(listOf("jp", "mac-jp"), ids("jis").sorted())
        assertTrue("fr-bepo" in ids("bepo"))
        assertTrue("non-Latin native names match", "ru" in ids("\u0440\u0443\u0441"))
        assertTrue("every word has to match", ids("german dvorak").isEmpty())
        assertTrue(ids("zzzz").isEmpty())
        // A match at the start of the name comes before a match elsewhere.
        assertEquals("fr", ids("french").first())
    }

    // endregion

    // region boards

    @Test
    fun everyRowOfEveryBoardKeepsTheWidthOfItsSize() {
        for (size in SIZES) {
            val expected = KeyboardLayouts.build(size).map { row -> row.sumOf { it.width.toDouble() } }
            for (layout in set.layouts) {
                val rows = board(layout.id, size)
                assertEquals("${layout.id} $size", expected.size, rows.size)
                rows.forEachIndexed { index, row ->
                    assertEquals("${layout.id} $size row $index", expected[index], row.sumOf { it.width.toDouble() }, 1e-3)
                    for (key in row) assertTrue("${layout.id} $size: no key under 0.75", key.kind == KeyKind.GAP || key.width >= 0.75f)
                }
            }
        }
    }

    @Test
    fun everyPositionOfTheLayoutIsOnTheBoardOnceWithItsLegend() {
        for (size in listOf("full", "tkl", "75", "60", "phone")) {
            for (layout in set.layouts) {
                val keys = board(layout.id, size).flatten()
                val codes = keys.filter { it.kind != KeyKind.GAP && it.kind != KeyKind.FN }.map { it.code }
                assertEquals("${layout.id} $size: no key twice", codes.size, codes.toSet().size)
                for ((position, legends) in layout.keys) {
                    val code = KeyboardLocalizer.POSITION_CODES[position]!!
                    val direct = keys.filter { it.code == code }
                    val behindFn = keys.filter { it.fnCode == code }
                    assertEquals("${layout.id} $size $position", 1, direct.size + behindFn.size)
                    if (direct.isNotEmpty()) {
                        assertTrue("${layout.id} $size $position legend", direct[0].legends === legends)
                        assertEquals(KeyLegends.display(legends.text(0)), direct[0].label)
                    } else {
                        assertTrue("${layout.id} $size $position Fn legend", behindFn[0].fnLegends === legends)
                    }
                }
            }
        }
    }

    @Test
    fun isoBoardsGetTheExtraKeyAndTheTallEnter() {
        for (size in listOf("full", "tkl", "75", "60")) {
            val us = board("us", size).flatten()
            assertTrue(us.none { it.code == KeyboardLocalizer.KEY_ISO_EXTRA })
            assertEquals(1, us.first { it.code == KeyEvent.KEYCODE_ENTER }.rows)

            val rows = board("de", size)
            val keys = rows.flatten()
            val extra = keys.single { it.code == KeyboardLocalizer.KEY_ISO_EXTRA }
            assertEquals("<", extra.label)
            assertEquals(">", extra.shifted)
            val shiftRow = rows.first { row -> row.any { it.code == KeyEvent.KEYCODE_SHIFT_LEFT } }
            assertEquals("next to the left Shift", 1, shiftRow.indexOf(extra))
            assertEquals(KeyEvent.KEYCODE_Z, shiftRow[2].code)
            val enter = keys.single { it.code == KeyEvent.KEYCODE_ENTER }
            assertEquals(2, enter.rows)
            // The cell under the Enter is a gap of the same width, at the same place.
            val upper = rows.first { enter in it }
            val lower = rows[rows.indexOf(upper) + 1]
            val gap = lower.first { it.kind == KeyKind.GAP && it.width == enter.width }
            assertEquals(
                upper.takeWhile { it !== enter }.sumOf { it.width.toDouble() },
                lower.takeWhile { it !== gap }.sumOf { it.width.toDouble() }, 1e-3
            )
            assertEquals("#", lower[lower.indexOf(gap) - 1].label)
        }
        // On the phone size the extra key is behind Fn.
        assertEquals(
            KeyboardLocalizer.KEY_ISO_EXTRA,
            board("de", "phone").flatten().single { it.code == KeyEvent.KEYCODE_Z }.fnCode
        )
    }

    @Test
    fun jisAbntAndKoreanBoardsGetTheirKeys() {
        for (size in listOf("full", "tkl", "75", "60")) {
            val jis = board("jp", size).flatten()
            for (code in listOf(
                KeyEvent.KEYCODE_YEN, KeyEvent.KEYCODE_RO, KeyEvent.KEYCODE_MUHENKAN,
                KeyEvent.KEYCODE_HENKAN, KeyEvent.KEYCODE_KATAKANA_HIRAGANA
            )) {
                assertEquals("jp $size key $code", 1, jis.count { it.code == code })
            }
            assertTrue(jis.none { it.code == KeyboardLocalizer.KEY_ISO_EXTRA })
            assertEquals(2, jis.single { it.code == KeyEvent.KEYCODE_ENTER }.rows)

            val abnt = board("pt-br", size).flatten()
            assertEquals("/", abnt.single { it.code == KeyEvent.KEYCODE_RO }.label)
            assertEquals("\\", abnt.single { it.code == KeyboardLocalizer.KEY_ISO_EXTRA }.label)

            val korean = board("kr", size).flatten()
            assertEquals(1, korean.count { it.code == KeyboardLocalizer.KEY_HANGUL })
            assertEquals(1, korean.count { it.code == KeyboardLocalizer.KEY_HANJA })
        }
        val grave = board("jp", "full").flatten().single { it.code == KeyEvent.KEYCODE_GRAVE }
        assertEquals(KeyKind.SPECIAL, grave.kind)
        assertNull(grave.legends)
    }

    @Test
    fun rightToLeftLayoutsKeepEveryKeyInItsPlace() {
        for (id in listOf("il", "ar", "fa", "ur")) {
            for (size in listOf("full", "tkl", "75", "60", "phone")) {
                val us = board("us", size).map { row -> row.map { it.code to it.width } }
                val rtl = board(id, size).map { row -> row.map { it.code to it.width } }
                assertEquals("$id $size", us, rtl)
            }
        }
        // Same position, the legend of the language: Q is / in Hebrew and Dad in Arabic.
        val q = board("il", "tkl").flatten().single { it.code == KeyEvent.KEYCODE_Q }
        assertEquals("/", q.label)
        assertEquals("\u0636", board("ar", "tkl").flatten().single { it.code == KeyEvent.KEYCODE_Q }.label)
    }

    @Test
    fun theRightAltKeyIsAltGrOnlyWhereTheLayoutHasAThirdLevel() {
        fun rightAlt(id: String) = board(id, "tkl").flatten().single { it.code == KeyEvent.KEYCODE_ALT_RIGHT }.label
        assertEquals("AltGr", rightAlt("de"))
        assertEquals("Alt", rightAlt("us"))
    }

    @Test
    fun withoutALayoutAndForTheNumberPadTheRowsAreUntouched() {
        val rows = KeyboardLayouts.build("tkl")
        assertTrue(KeyboardLocalizer.localize(rows, "tkl", null) === rows)
        val pad = KeyboardLayouts.build("numpad")
        assertTrue(KeyboardLocalizer.localize(pad, "numpad", layout("de")) === pad)
    }

    @Test
    fun theKeycapShowsTheLevelInEffect() {
        val q = layout("de").keys["D01"]!!
        assertEquals("q", q.keycap(shift = false, altGr = false))
        assertEquals("Q", q.keycap(shift = true, altGr = false))
        assertEquals("@", q.keycap(shift = false, altGr = true))
        // No fourth level on this key: the keycap keeps the Shift legend.
        assertEquals("Q", q.keycap(shift = true, altGr = true))
        assertTrue(q.isLetterPair)
        assertFalse(layout("de").keys["E01"]!!.isLetterPair)
    }

    // endregion

    // region typing characters

    private class Recorder(var accepts: Boolean = true) : TextSender {
        val sent = ArrayList<String>()
        override fun acceptsText() = accepts
        override fun sendText(text: String): Boolean {
            sent.add(text)
            return true
        }
    }

    private fun typing(id: String, sender: TextSender = Recorder()) = KeyTyping(sender).apply {
        layout = layout(id)
        characters = true
    }

    private fun KeyTyping.press(position: String, shift: Boolean = false, altGr: Boolean = false, command: Boolean = false) =
        type(layout!!.keys[position], shift, altGr, command)

    @Test
    fun deadKeysComposeOnTheDevice() {
        assertEquals("\u00E9", DeadKeys.compose("\u00B4", "e"))
        assertEquals("\u00C0", DeadKeys.compose("`", "A"))
        assertEquals("\u00F1", DeadKeys.compose("~", "n"))
        assertEquals("\u00FC", DeadKeys.compose("\u00A8", "u"))
        assertEquals("\u010D", DeadKeys.compose("\u02C7", "c"))
        assertEquals("\u00E5", DeadKeys.compose("\u00B0", "a"))
        assertEquals("\u03AC", DeadKeys.compose("\u0384", "\u03B1"))
        assertEquals("\u00F8", DeadKeys.compose("\u0338", "o"))
        // A space or the dead key again gives the mark itself.
        assertEquals("^", DeadKeys.compose("^", " "))
        assertEquals("^", DeadKeys.compose("^", "^"))
        // No such letter: both are typed, as Windows does.
        assertEquals("^x", DeadKeys.compose("^", "x"))
        // A combination the layout lists wins over Unicode composition.
        assertEquals("\u00E7", DeadKeys.compose("'", "c", mapOf("'c" to "\u00E7")))
        assertEquals("\u0107", DeadKeys.compose("'", "c"))
    }

    @Test
    fun aDeadKeyWaitsForTheNextKey() {
        val german = typing("de")
        assertEquals("", german.press("E12"))
        assertNotNull(german.pendingKey)
        assertEquals("\u00E9", german.press("D03"))
        assertNull(german.pendingKey)
        assertEquals("", german.press("E00"))
        assertEquals("\u00C2", german.press("C01", shift = true))
        // Dead key, then Space: the mark on its own.
        assertEquals("", german.press("E00"))
        assertEquals("^", german.type(KeyLegends(listOf(" ", " ", "", "")), false, false, false))
        // A key without a character (Backspace, an arrow) drops the waiting dead key.
        assertEquals("", german.press("E00"))
        assertNull(german.type(null, false, false, false))
        assertEquals("a", german.press("C01"))

        val intl = typing("us-intl")
        assertEquals("", intl.press("C11"))
        assertEquals("the layout's own combination", "\u00E7", intl.press("B03"))
        assertEquals("", intl.press("C11", shift = true))
        assertEquals("\u00F6", intl.press("D09"))

        val polish = typing("pl")
        assertEquals("", polish.press("E00", shift = true))
        assertEquals("\u0105", polish.press("C01"))
    }

    @Test
    fun charactersAreTypedAndShortcutsStayKeys() {
        val german = typing("de")
        assertEquals("z", german.press("D06"))
        assertEquals("Z", german.press("D06", shift = true))
        assertEquals("@", german.press("D01", altGr = true))
        assertEquals("\u20AC", german.press("D03", altGr = true))
        assertNull("Ctrl+C is a shortcut", german.press("B03", command = true))
        assertNull("AltGr with nothing on the key", german.press("C01", altGr = true))
        assertNull("a plain space stays a key", german.type(KeyLegends(listOf(" ", " ", "", "")), false, false, false))
        // Without a third level the right Alt is a plain Alt: a shortcut.
        assertNull(typing("us").press("C01", altGr = true))
        assertEquals("\u0439", typing("ru").press("D01"))
    }

    @Test
    fun withoutTheSettingOrAHostThatAcceptsTextKeysGoOutByPosition() {
        val off = typing("de").apply { characters = false }
        assertFalse(off.active())
        assertNull(off.press("D06"))

        val recorder = Recorder(accepts = false)
        val unsupported = typing("de", recorder)
        assertFalse(unsupported.active())
        assertNull(unsupported.press("D06"))
        assertNull("a dead key is a key too", unsupported.press("E00"))

        recorder.accepts = true
        assertTrue(unsupported.active())
        assertEquals("z", unsupported.press("D06"))
        assertTrue(unsupported.send("z"))
        assertEquals(listOf("z"), recorder.sent)
        assertTrue("an armed dead key sends nothing", unsupported.send(""))
        assertEquals(1, recorder.sent.size)
    }

    // endregion

    // region wire

    private val writer = SimplePacketWriter()
    private val reader = SimplePacketReader()

    private fun bytes(vararg values: Int) = ByteArray(values.size) { values[it].toByte() }

    @Test
    fun theTextPacketHasTheDocumentedLayout() {
        assertEquals(30, com.supermarsx.uberdisplay.protocol.ProtocolDataTypes.TEXT_INPUT)
        assertEquals(0x20, DeviceProtocol.CAP_FLAG_TEXT_INPUT)
        val packet = Packet.TextInput(text = "\u00E9\u20AC")
        val wire = bytes(30, 1, 0, 5, 0, 0xC3, 0xA9, 0xE2, 0x82, 0xAC)
        assertArrayEquals(wire, writer.write(packet))
        assertEquals(packet, reader.read(wire))
    }

    @Test
    fun textSurvivesTheRoundTrip() {
        for (text in listOf("a", "\u00DF", "\u0439", "\u05E9", "\u0E01", "\uD83D\uDE00", "^x", "")) {
            assertEquals(Packet.TextInput(text = text), reader.read(writer.write(Packet.TextInput(text = text))))
        }
        // A later version and bytes after the text are accepted; a short packet is dropped.
        val wire = writer.write(Packet.TextInput(text = "ab"))
        assertEquals(Packet.TextInput(version = 2, text = "ab"), reader.read(wire.also { it[1] = 2 } + bytes(7, 7)))
        for (length in 1 until wire.size) assertNull("length $length", reader.read(wire.copyOf(length)))
    }

    @Test
    fun longTextIsCutAtACharacterBoundary() {
        val back = reader.read(writer.write(Packet.TextInput(text = "\u20AC".repeat(400)))) as Packet.TextInput
        assertEquals("\u20AC".repeat(341), back.text)
        assertTrue(back.text.toByteArray(Charsets.UTF_8).size <= DeviceProtocol.TEXT_INPUT_MAX_BYTES)
    }

    @Test
    fun theTextPacketGoesThroughTheFramedWriter() {
        val framed = FramedPacketWriter().write(Packet.TextInput(text = "z"))
        val payload = writer.write(Packet.TextInput(text = "z"))
        assertArrayEquals(payload, framed.copyOfRange(framed.size - payload.size, framed.size))
    }

    @Test
    fun hostInfoMayCarryThePcKeyboardLayout() {
        fun hostInfo(tail: ByteArray): Packet.HostInfo {
            val name = "PC".toByteArray()
            val version = "1.0".toByteArray()
            val wire = byteArrayOf(26, 1) + ByteArray(16) { (it + 1).toByte() } +
                byteArrayOf(name.size.toByte()) + name + byteArrayOf(version.size.toByte()) + version + tail
            return reader.read(wire) as Packet.HostInfo
        }
        assertEquals("", hostInfo(ByteArray(0)).keyboardLayout)
        val klid = "0000040C".toByteArray()
        val info = hostInfo(byteArrayOf(klid.size.toByte()) + klid + byteArrayOf(9, 9))
        assertEquals("0000040c", info.keyboardLayout)
        assertEquals("1.0", info.appVersion)
        assertEquals("fr", set.forKlid(info.keyboardLayout)?.id)
        // Anything that is not a layout id is ignored, not shown.
        assertEquals("", hostInfo(byteArrayOf(4) + "xy!z".toByteArray()).keyboardLayout)
        assertEquals("", hostInfo(byteArrayOf(8) + "0000".toByteArray()).keyboardLayout)
    }

    // endregion
}
