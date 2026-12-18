package com.supermarsx.uberdisplay.help

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class HelpJsonTest {
    @Test
    fun readsEveryKindOfValue() {
        val value = HelpJson.parse(
            """ { "a": [1, -2.5, 3e2], "b": "x\n\"y\" \u00e9 \\ /", "c": true, "d": false, "e": null, "f": {}, "g": [] } """
        ) as Map<*, *>
        assertEquals(listOf(1.0, -2.5, 300.0), value["a"])
        assertEquals("x\n\"y\" \u00e9 \\ /", value["b"])
        assertEquals(true, value["c"])
        assertEquals(false, value["d"])
        assertNull(value["e"])
        assertTrue(value.containsKey("e"))
        assertEquals(emptyMap<String, Any?>(), value["f"])
        assertEquals(emptyList<Any?>(), value["g"])
    }

    @Test
    fun keepsTextThatIsNotAscii() {
        assertEquals("Menu \u203A Rotate \u00b7 caf\u00e9 \u201cx\u201d", HelpJson.parse("\"Menu \u203A Rotate \u00b7 caf\u00e9 \u201cx\u201d\""))
    }

    @Test
    fun refusesBrokenDocuments() {
        for (text in listOf("", "{", "[1,", "{\"a\" 1}", "{\"a\":1,}", "\"open", "tru", "[1] 2", "{a:1}", "\"\\x\"", "-")) {
            assertThrows(text, HelpJson.ParseException::class.java) { HelpJson.parse(text) }
        }
    }

    @Test
    fun refusesABundleOfAnotherVersion() {
        assertThrows(HelpJson.ParseException::class.java) {
            HelpModel.parse("""{"version":2,"sections":[],"topics":[],"index":{"entries":[],"tokens":[],"postings":[]}}""")
        }
        assertThrows(HelpJson.ParseException::class.java) { HelpModel.parse("[]") }
        val empty = HelpModel.parse("""{"version":1,"sections":[],"topics":[],"index":{"entries":[],"tokens":[],"postings":[]}}""")
        assertTrue(empty.topics.isEmpty())
        assertTrue(HelpSearch.search(empty.index, "anything").hits.isEmpty())
    }
}
