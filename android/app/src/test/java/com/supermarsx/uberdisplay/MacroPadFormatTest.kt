package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.MacroButton
import com.supermarsx.uberdisplay.input.MacroKind
import com.supermarsx.uberdisplay.input.MacroLocal
import com.supermarsx.uberdisplay.input.MacroPadEdit
import com.supermarsx.uberdisplay.input.MacroPadFormat
import com.supermarsx.uberdisplay.input.MacroPadFormat.ImportError
import com.supermarsx.uberdisplay.input.MacroText
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The macro pad's JSON: the original array, the wider version 2 button, and what is tolerated. */
class MacroPadFormatTest {
    private val legacy = """[{"label":"Copy","keys":"Ctrl+C","color":"accent"},{"label":"Find","keys":"Ctrl+F","color":"plain"}]"""

    @Test
    fun theOriginalArrayLoadsAndIsWrittenBackUnchanged() {
        val pad = MacroPadFormat.parse(legacy)!!
        assertEquals(listOf(MacroButton("Copy", "Ctrl+C", "accent"), MacroButton("Find", "Ctrl+F")), pad)
        assertEquals(MacroKind.KEYS, pad[0].kind)
        assertFalse(pad[0].isManaged)
        // A pad that uses nothing new is still exactly what an older app wrote and reads.
        assertEquals(legacy, MacroPadFormat.write(pad))
    }

    @Test
    fun aVersionTwoButtonKeepsEveryField() {
        val text = """[{"label":"Build","keys":"","color":"gold","icon":"bolt","page":"Work","group":"Scripts",
            "w":2,"h":3,"hostAction":"build-1","repeat":true},
            {"label":"Hello","keys":"","color":"ok","text":"Hi there"},
            {"label":"Next","keys":"","color":"plain","local":"page_next"}]"""
        val pad = MacroPadFormat.parse(text)!!
        val build = pad[0]
        assertEquals(MacroKind.HOST, build.kind)
        assertTrue(build.isManaged)
        assertEquals("build-1", build.hostAction)
        assertEquals("bolt", build.icon)
        assertEquals("Work", build.page)
        assertEquals("Scripts", build.group)
        assertEquals(2, build.w)
        assertEquals(3, build.h)
        assertTrue(build.repeat)
        assertEquals(MacroKind.TEXT, pad[1].kind)
        assertEquals(MacroKind.LOCAL, pad[2].kind)
        assertEquals(pad, MacroPadFormat.parse(MacroPadFormat.write(pad)))
    }

    @Test
    fun unknownFieldsSurviveARoundTrip() {
        val text = """[{"label":"Mute","keys":"","color":"danger","hostAction":"mute","toggle":{"on":"Muted","n":2},
            "tags":["a",1.5,true,null],"future":"yes"}]"""
        val pad = MacroPadFormat.parse(text)!!
        assertEquals(setOf("toggle", "tags", "future"), pad[0].extras.keys)
        val written = MacroPadFormat.write(pad)
        assertTrue(written, written.contains(""""toggle":{"on":"Muted","n":2}"""))
        assertTrue(written, written.contains(""""tags":["a",1.5,true,null]"""))
        assertTrue(written, written.contains(""""future":"yes""""))
        assertEquals(pad, MacroPadFormat.parse(written))
        // Editing the button on the device keeps them too.
        val edited = pad[0].copy(label = "Mute mic")
        assertEquals(pad[0].extras, MacroPadFormat.parse(MacroPadFormat.write(listOf(edited)))!![0].extras)
    }

    @Test
    fun unknownIconsAndColoursAreKeptAndDrawnAsTheFallback() {
        val pad = MacroPadFormat.parse("""[{"label":"X","keys":"F1","color":"ultraviolet","icon":"hoverboard"}]""")!!
        assertEquals("ultraviolet", pad[0].color)
        assertEquals("plain", MacroPadFormat.colorOf(pad[0].color))
        assertEquals("danger", MacroPadFormat.colorOf("danger"))
        assertEquals("hoverboard", pad[0].icon)
        assertTrue(MacroPadFormat.write(pad).contains("ultraviolet"))
        assertEquals(listOf("plain", "accent", "ok", "gold", "danger", "muted", "ink", "raised"), MacroPadFormat.COLORS)
    }

    @Test
    fun wrongTypesAreIgnoredNotFatal() {
        val text = """[{"label":7,"keys":["Ctrl+C"],"color":null,"icon":3,"w":"2","h":2.5,"repeat":"yes",
            "hostAction":12,"page":{"a":1},"managed":1},
            "not a button", 42, null, [],
            {"label":"Wide","keys":"F2","w":99,"h":-4}]"""
        val pad = MacroPadFormat.parse(text)!!
        assertEquals(2, pad.size)
        assertEquals(MacroButton("", ""), pad[0])
        assertEquals(8, pad[1].w)
        assertEquals(1, pad[1].h)
        assertNull(MacroPadFormat.parse("{}"))
        assertNull(MacroPadFormat.parse("\"pad\""))
        assertNull(MacroPadFormat.parse("[{"))
        assertNull(MacroPadFormat.parse(""))
        assertNull(MacroPadFormat.parse("[".repeat(100_000)))
        assertEquals(emptyList<MacroButton>(), MacroPadFormat.parse("[]"))
    }

    @Test
    fun theWrappedFormLoadsInPageOrder() {
        val text = """{"version":2,"pages":[{"id":"p2","title":"Media"},"Main"],"note":"from the PC",
            "buttons":[
              {"label":"Copy","keys":"Ctrl+C","page":"Main"},
              {"label":"Play","keys":"PlayPause","page":"p2"},
              {"label":"Stray","keys":"F5","page":"Elsewhere"},
              {"label":"Mute","keys":"Mute","page":0},
              {"label":"Loose","keys":"F6"}]}"""
        val pad = MacroPadFormat.parse(text)!!
        assertEquals(listOf("Play", "Mute", "Copy", "Stray", "Loose"), pad.map { it.label })
        assertEquals(listOf("Media", "Media", "Main", "Elsewhere", ""), pad.map { it.page })
        assertEquals(listOf("Media", "Main", "Elsewhere", ""), MacroPadEdit.pages(pad))
        // The device writes the array form, which an older app still reads.
        assertTrue(MacroPadFormat.write(pad).startsWith("[{"))
        assertNull(MacroPadFormat.parse("""{"version":2,"buttons":"none"}"""))
        assertEquals(1, MacroPadFormat.parse("""{"buttons":[{"label":"A","keys":"F1"}],"pages":7}""")!!.size)
    }

    @Test
    fun textIsEscapedWhenWritten() {
        val pad = listOf(MacroButton("Say \"hi\"\\", "", text = "line one\nline two\ttab \u0001 \u00e9"))
        val written = MacroPadFormat.write(pad)
        assertTrue(written, written.contains("""Say \"hi\"\\"""))
        assertTrue(written, written.contains("""line one\nline two\ttab \u0001 """))
        assertEquals(pad, MacroPadFormat.parse(written))
    }

    @Test
    fun aButtonThatCanDoNothingIsNotUsable() {
        assertTrue(MacroPadFormat.usable(MacroButton("Copy", "Ctrl+C")))
        assertFalse(MacroPadFormat.usable(MacroButton("Bad", "Ctrl+Banana")))
        assertFalse(MacroPadFormat.usable(MacroButton("", "")))
        assertTrue(MacroPadFormat.usable(MacroButton("Build", "", hostAction = "build-1")))
        assertTrue(MacroPadFormat.usable(MacroButton("Hi", "", text = "hello")))
        assertTrue(MacroPadFormat.usable(MacroButton("Next", "", local = MacroLocal.PAGE_NEXT)))
    }

    // --- import ---

    @Test
    fun importTakesAPadFileAnArrayAndASettingsFile() {
        val pad = MacroPadFormat.parse(legacy)!!
        val file = MacroPadFormat.writeFile(pad)
        assertTrue(file.startsWith("""{"format":"uberdisplay-macro-pad","version":2,"buttons":["""))
        assertEquals(pad, MacroPadFormat.validateImport(file.toByteArray()).buttons)
        assertEquals(pad, MacroPadFormat.validateImport(legacy.toByteArray()).buttons)
        // With the byte order mark a Windows editor adds.
        assertEquals(pad, MacroPadFormat.validateImport(("\uFEFF" + legacy).toByteArray()).buttons)
        val settings = """{"format":"uberdisplay-settings","version":1,"settings":{},"macros":$legacy}"""
        val fromSettings = MacroPadFormat.validateImport(settings.toByteArray())
        assertNull(fromSettings.error)
        assertEquals(pad, fromSettings.buttons)
    }

    @Test
    fun importDropsWhatCannotBeUsedAndCountsIt() {
        val text = """[{"label":"Copy","keys":"Ctrl+C"},{"label":"Bad","keys":"Ctrl+Banana"},7,
            {"label":"Build","keys":"","hostAction":"build-1"},{"label":"","keys":""}]"""
        val result = MacroPadFormat.validateImport(text.toByteArray())
        assertNull(result.error)
        assertEquals(listOf("Copy", "Build"), result.buttons.map { it.label })
        assertEquals(3, result.dropped)
        assertEquals(1, result.managed)
    }

    @Test
    fun importRefusesWhatIsNotAPad() {
        fun error(text: String) = MacroPadFormat.validateImport(text.toByteArray()).error
        assertEquals(ImportError.NOT_JSON, error("not json"))
        assertEquals(ImportError.NOT_JSON, error("[{\"label\":"))
        assertEquals(ImportError.NOT_A_PAD, error("{\"format\":\"something-else\",\"buttons\":[]}"))
        assertEquals(ImportError.NOT_A_PAD, error("{\"settings\":{}}"))
        assertEquals(ImportError.NOT_A_PAD, error("12"))
        assertEquals(ImportError.NO_BUTTONS, error("[]"))
        assertEquals(ImportError.NO_BUTTONS, error("[{\"label\":\"Bad\",\"keys\":\"Nope+1\"}]"))
        val huge = ByteArray(MacroPadFormat.MAX_IMPORT_BYTES + 1) { ' '.code.toByte() }
        assertEquals(ImportError.TOO_LARGE, MacroPadFormat.validateImport(huge).error)
        val many = (1..600).joinToString(",", "[", "]") { """{"label":"B$it","keys":"F1"}""" }
        assertEquals(MacroPadFormat.MAX_BUTTONS, MacroPadFormat.validateImport(many.toByteArray()).buttons.size)
    }

    // --- editing ---

    @Test
    fun movingAButtonTakesThePlaceAndThePageOfTheOneItIsDroppedOn() {
        val pad = listOf(
            MacroButton("A", "F1"), MacroButton("B", "F2"),
            MacroButton("C", "F3", page = "Media", group = "Sound"), MacroButton("D", "F4", page = "Media")
        )
        assertEquals(listOf("B", "A", "C", "D"), MacroPadEdit.move(pad, 0, 1).map { it.label })
        assertEquals(listOf("B", "A", "C", "D"), MacroPadEdit.move(pad, 1, 0).map { it.label })
        val moved = MacroPadEdit.move(pad, 0, 2)
        assertEquals(listOf("B", "C", "A", "D"), moved.map { it.label })
        assertEquals("Media", moved[2].page)
        assertEquals("Sound", moved[2].group)
        assertEquals(pad, MacroPadEdit.move(pad, 1, 1))
        assertEquals(pad, MacroPadEdit.move(pad, 9, 0))
    }

    @Test
    fun localActionsAreKnownByName() {
        assertTrue(MacroLocal.isKnown("page_next"))
        assertTrue(MacroLocal.isKnown("keyboard"))
        assertTrue(MacroLocal.isKnown("page:Media"))
        assertEquals("Media", MacroLocal.pageOf("page:Media"))
        assertNull(MacroLocal.pageOf("page:"))
        assertNull(MacroLocal.pageOf("keyboard"))
        assertFalse(MacroLocal.isKnown("page:"))
        assertFalse(MacroLocal.isKnown("self_destruct"))
    }

    // --- text ---

    @Test
    fun textBecomesKeysWhereAUsKeyboardHasThem() {
        val plan = MacroText.plan("Hi, a_b!\r\n")
        val shift = android.view.KeyEvent.KEYCODE_SHIFT_LEFT
        assertEquals(
            listOf(
                listOf(shift, android.view.KeyEvent.KEYCODE_H), listOf(android.view.KeyEvent.KEYCODE_I),
                listOf(android.view.KeyEvent.KEYCODE_COMMA), listOf(android.view.KeyEvent.KEYCODE_SPACE),
                listOf(android.view.KeyEvent.KEYCODE_A), listOf(shift, android.view.KeyEvent.KEYCODE_MINUS),
                listOf(android.view.KeyEvent.KEYCODE_B), listOf(shift, android.view.KeyEvent.KEYCODE_1),
                listOf(android.view.KeyEvent.KEYCODE_ENTER)
            ),
            plan.steps
        )
        assertEquals("", plan.untyped)
        val mixed = MacroText.plan("a\u00e9b\uD83D\uDE00\u4e2d")
        assertEquals(2, mixed.steps.size)
        assertEquals("\u00e9\uD83D\uDE00\u4e2d", mixed.untyped)
    }

    @Test
    fun longTextIsCutBetweenCharacters() {
        assertEquals(listOf("abc", "def", "g"), MacroText.chunks("abcdefg", 3))
        // 'é' is two bytes, the emoji four: neither is split.
        assertEquals(listOf("\u00e9", "\u00e9a", "\uD83D\uDE00"), MacroText.chunks("\u00e9\u00e9a\uD83D\uDE00", 3))
        assertEquals(emptyList<String>(), MacroText.chunks("", 8))
        assertEquals("x".repeat(2500), MacroText.chunks("x".repeat(2500), 1024).joinToString(""))
    }

    @Test
    fun whatThePcAddsIsReadAndKept() {
        val text = """[{"label":"Mute","keys":"","color":"plain","hostAction":"mute","icon":"mic","group":"Calls",""" +
            """"page":"Main","w":2,"h":1,"columns":4,"repeatMs":250,"altLabel":"Unmute","altIcon":"mic_off",""" +
            """"altColor":"danger","devices":["00112233445566778899AABBCCDDEEFF"]}]"""
        val button = MacroPadFormat.parse(text)!!.single()
        assertEquals(MacroKind.HOST, button.kind)
        assertEquals(250L, button.repeatMs)
        assertEquals("Unmute", button.altLabel)
        assertEquals("mic_off", button.altIcon)
        assertEquals("danger", button.altColor)
        assertTrue(button.shownOn("00112233445566778899aabbccddeeff"))
        assertFalse(button.shownOn("ffffffffffffffffffffffffffffffff"))
        // Until the device knows its own id nothing is held back.
        assertTrue(button.shownOn(""))
        // Written back as it came.
        assertEquals(button, MacroPadFormat.parse(MacroPadFormat.write(listOf(button)))!!.single())
        assertTrue(MacroPadFormat.write(listOf(button)).contains("\"repeatMs\":250"))

        val plain = MacroButton("Copy", "Ctrl+C")
        assertEquals(0L, plain.repeatMs)
        assertEquals("", plain.altLabel)
        assertTrue(plain.shownOn("ffffffffffffffffffffffffffffffff"))
        // Wrong types count as absent.
        val odd = MacroPadFormat.parse("""[{"label":"A","keys":"","hostAction":"a","repeatMs":"fast","altLabel":7,"devices":"all"}]""")!!.single()
        assertEquals(0L, odd.repeatMs)
        assertEquals("", odd.altLabel)
        assertTrue(odd.shownOn("ffffffffffffffffffffffffffffffff"))
    }
}
