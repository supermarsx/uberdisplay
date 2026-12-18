package com.supermarsx.uberdisplay.help

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Ranking of the help search, on the bundle that ships. Mirrors pc/scripts/help.test.mjs. */
class HelpSearchTest {
    private val bundle = HelpBundleTest.bundle

    private fun find(query: String, platform: String = "all", limit: Int = 40) =
        HelpSearch.search(bundle.index, query, platform, limit)

    private fun ids(result: HelpSearch.Result): List<String> = result.hits.map { bundle.topics[it.topic].id }

    @Test
    fun tokensFoldPluralsAndHyphens() {
        assertEquals(listOf("wi", "fi", "wifi", "key", "cafe", "pen"), HelpSearch.tokenize("Wi-Fi Keys, Caf\u00e9 S Pen"))
        assertEquals(listOf("s", "pen"), HelpSearch.tokenize("s pen", 1))
        assertEquals("press", HelpSearch.stem("press"))
        assertEquals("usb", HelpSearch.stem("usb"))
        assertEquals("setting", HelpSearch.stem("settings"))
        assertEquals(listOf("pen"), HelpSearch.queryTerms("s pen"))
        assertEquals(listOf("pen", "s"), HelpSearch.queryTerms("pen s"))
    }

    @Test
    fun anEmptyQueryFindsNothing() {
        assertTrue(find("").hits.isEmpty())
        assertTrue(find("   ").hits.isEmpty())
        assertTrue(find("?!").hits.isEmpty())
    }

    @Test
    fun titleAndKeywordsOutrankTheBody() {
        assertEquals("battery", ids(find("battery")).first())
        assertEquals("pairing", ids(find("pairing")).first())
        assertEquals("macro-pad", ids(find("macro")).first())
        assertEquals("glossary", ids(find("glossary")).first())
        assertEquals("usb-tethering", ids(find("tethering")).first())
    }

    @Test
    fun prefixesMatchWhileTyping() {
        for (typed in listOf("tet", "teth", "tether", "tetherin")) {
            assertTrue(typed, "usb-tethering" in ids(find(typed)).take(3))
        }
        assertEquals("pairing", ids(find("pair")).first())
        assertTrue("diagnostics" in ids(find("diag")).take(2))
    }

    @Test
    fun severalWordsMustAllMatchInAnyOrder() {
        val pen = find("pressure pen drawing")
        assertEquals("trouble-pen", ids(pen).first())
        assertEquals("pen-pressure-does-not-work-in-a-drawing-application", pen.hits.first().anchor)
        assertEquals("trouble-pen", ids(find("drawing pen pressure")).first())
        assertEquals("trouble-usb", ids(find("usb not detected")).first())
        assertEquals("trouble-video", ids(find("black screen")).first())
        val stuck = find("orientation stuck")
        assertEquals("trouble-video", ids(stuck).first())
        assertEquals("orientation-is-stuck", stuck.hits.first().anchor)
        assertTrue("trouble-connection" in ids(find("not listening")).take(3))
    }

    @Test
    fun wordsThatNeverOccurTogetherFallBackToPartialMatches() {
        val result = find("battery zzzzqqqq")
        assertEquals("battery", ids(result).first())
        assertTrue(result.hits.first().score < find("battery").hits.first().score)
    }

    @Test
    fun typingErrorsAreForgivenWhenNothingMatchesExactly() {
        assertEquals("usb-tethering", ids(find("tehtering")).first())
        assertEquals("battery", ids(find("batery")).first())
        assertEquals("pairing", ids(find("pairring")).first())
        assertEquals("glossary", ids(find("glosary")).first())
        assertTrue("pen" in ids(find("presure pen")).take(3))
        assertTrue(find("qzxv").hits.isEmpty())
        assertTrue(HelpSearch.withinEdits("tehter", "tether", 1))
        assertFalse(HelpSearch.withinEdits("tether", "weather", 1))
        assertTrue(HelpSearch.withinEdits("abcdefgh", "abxdefgy", 2))
        assertFalse(HelpSearch.withinEdits("abcdefgh", "xbxdefgy", 2))
    }

    @Test
    fun wifiIsFoundHoweverItIsWritten() {
        for (typed in listOf("wifi", "wi-fi", "Wi Fi", "WIFI")) {
            assertTrue(typed, "connect-network" in ids(find(typed)).take(3))
        }
        assertTrue("pen" in ids(find("s pen")).take(2))
        assertTrue("pen" in ids(find("spen")).take(2))
    }

    @Test
    fun thePlatformFilterKeepsTopicsForBoth() {
        val all = ids(find("install"))
        assertTrue("install-android" in all && "install-host" in all)
        val device = find("install", platform = "android")
        assertTrue("install-android" in ids(device))
        assertTrue(device.hits.none { bundle.topics[it.topic].platforms == "host" })
        val host = find("install", platform = "host")
        assertTrue("install-host" in ids(host))
        assertTrue(host.hits.none { bundle.topics[it.topic].platforms == "android" })
    }

    @Test
    fun atMostThreeResultsATopicBestFirstWithinTheLimit() {
        val result = find("usb")
        assertTrue(ids(result).groupingBy { it }.eachCount().values.all { it <= 3 })
        assertTrue(result.hits.zipWithNext().all { (a, b) -> a.score >= b.score })
        assertEquals(5, find("usb", limit = 5).hits.size)
    }

    @Test
    fun snippetsHoldTheMatchMarkedAndCutAtWords() {
        val result = find("tethering address")
        val value = HelpSearch.snippet(bundle.index.entries[result.hits.first().entry].text, result.marks)
        assertTrue(value.text.length <= 180)
        assertTrue(value.ranges.isNotEmpty())
        for (range in value.ranges) {
            val word = HelpSearch.fold(value.text.substring(range))
            assertTrue(word, word.startsWith("tether") || word.startsWith("address"))
        }
        assertEquals(listOf(4..8), HelpSearch.highlight("Use Wi-Fi here", HelpSearch.Marks(listOf("wifi"), emptyList())))
        assertEquals(
            listOf(0..3, 9..16),
            HelpSearch.highlight("Keys and Keyboard", HelpSearch.Marks(listOf("key"), emptyList()))
        )
        val long = "word ".repeat(100) + "needle " + "tail ".repeat(100)
        val cut = HelpSearch.snippet(long, HelpSearch.Marks(listOf("needle"), emptyList()))
        assertTrue(cut.text.startsWith("\u2026 ") && cut.text.endsWith(" \u2026"))
        assertEquals("needle", cut.text.substring(cut.ranges.first()))
        assertEquals(
            HelpSearch.Snippet("Short text.", emptyList()),
            HelpSearch.snippet("Short text.", HelpSearch.Marks(emptyList(), emptyList()))
        )
    }

    @Test
    fun aKeystrokeIsFast() {
        val queries = listOf(
            "pen pressure not working in drawing apps", "usb not detected", "black screen", "orientation stuck",
            "tehtering adress", "wi-fi discovery announce", "keyboard layout numpad", "battery saver refresh rate",
            "settings sync profile", "virtual display driver", "s", "qzxvqzxv nothing", "allowed pcs approve block"
        )
        val keystrokes = queries.flatMap { query -> (1..query.length).map { query.substring(0, it) } }
        fun run(query: String) {
            val result = find(query)
            for (hit in result.hits) HelpSearch.snippet(bundle.index.entries[hit.entry].text, result.marks)
        }
        repeat(3) { keystrokes.forEach(::run) } // warm up
        var worst = 0L
        val started = System.nanoTime()
        for (query in keystrokes) {
            val before = System.nanoTime()
            run(query)
            worst = maxOf(worst, System.nanoTime() - before)
        }
        val mean = (System.nanoTime() - started) / keystrokes.size
        println("help search: mean ${mean / 1000} us, worst ${worst / 1000} us over ${keystrokes.size} keystrokes (JVM)")
        // A wide margin: this guards against an accidental quadratic, not against a slow machine.
        assertTrue("mean $mean ns", mean < 16_000_000L)
    }
}
