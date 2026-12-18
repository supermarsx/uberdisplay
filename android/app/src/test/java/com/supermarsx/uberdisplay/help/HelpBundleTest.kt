package com.supermarsx.uberdisplay.help

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The bundle that ships in the app: it loads, and every link in it leads somewhere. */
class HelpBundleTest {
    companion object {
        /** Gradle runs unit tests in the module folder; an IDE may run them one level up. */
        fun bundleFile(): File = listOf("src/main/assets/help/help.json", "app/src/main/assets/help/help.json")
            .map { File(it) }
            .first { it.isFile }

        val bundle: HelpModel.Bundle by lazy { HelpModel.parse(bundleFile().readText(Charsets.UTF_8)) }
    }

    @Test
    fun loadsWithEveryTopicFilledIn() {
        assertTrue("the documentation set is present", bundle.topics.size >= 40)
        assertEquals("topic ids are unique", bundle.topics.size, bundle.topics.map { it.id }.toSet().size)
        for (topic in bundle.topics) {
            assertTrue("${topic.id} has a title", topic.title.isNotBlank())
            assertTrue("${topic.id} has content", topic.blocks.isNotEmpty())
            assertTrue("${topic.id} is in a listed section", topic.section in bundle.sections)
            assertTrue("${topic.id} has a known platform", topic.platforms in setOf("android", "host", "both"))
            val anchors = topic.headings.map { it.id }
            assertEquals("${topic.id} has unique headings", anchors.size, anchors.toSet().size)
        }
    }

    @Test
    fun everyLinkLeadsSomewhere() {
        val problems = bundle.allLinks().mapNotNull { (topic, target) ->
            bundle.linkProblem(target)?.let { "$topic: $target: $it" }
        }
        assertEquals(emptyList<String>(), problems)
        assertTrue("there are links to check", bundle.allLinks().size > 100)
    }

    @Test
    fun brokenLinksAreNamed() {
        assertNotNull(bundle.linkProblem("topic:no-such-topic"))
        assertNotNull(bundle.linkProblem("topic:pen#no-such-heading"))
        assertNotNull(bundle.linkProblem("android:screen/nowhere"))
        assertNotNull(bundle.linkProblem("javascript:alert(1)"))
        assertNotNull(bundle.linkProblem("http://example.org"))
        assertEquals(null, bundle.linkProblem("topic:pen#pressure"))
        assertEquals(null, bundle.linkProblem("android:settings/pen"))
        assertEquals(null, bundle.linkProblem("host:/input"))
    }

    @Test
    fun onlyKnownLinkKindsCanBeTapped() {
        assertTrue(HelpRenderer.canFollow("topic:pen"))
        assertTrue(HelpRenderer.canFollow("android:settings/pen"))
        assertTrue(HelpRenderer.canFollow("https://example.org"))
        assertTrue(!HelpRenderer.canFollow("host:/input"))
        assertTrue(!HelpRenderer.canFollow("javascript:alert(1)"))
        assertTrue(!HelpRenderer.canFollow("file:///sdcard/x"))
    }

    @Test
    fun screensNamedByLinksExist() {
        val loader = javaClass.classLoader!!
        for ((target, name) in HelpLinks.screens + ("settings" to HelpLinks.SETTINGS_CLASS)) {
            try {
                Class.forName(name, false, loader)
            } catch (e: ClassNotFoundException) {
                throw AssertionError("android:$target names $name, which does not exist", e)
            }
        }
        // The tabs are opened by the name of their preference XML.
        val xml = listOf("src/main/res/xml", "app/src/main/res/xml").map { File(it) }.first { it.isDirectory }
        for ((target, name) in HelpLinks.settingsTabs) {
            assertTrue("android:$target names $name.xml, which does not exist", File(xml, "$name.xml").isFile)
        }
    }

    @Test
    fun theIndexMatchesTheTopics() {
        val index = bundle.index
        assertEquals(index.tokens.size, index.postings.size)
        assertEquals("tokens are sorted", index.tokens.toList(), index.tokens.sorted())
        for (entry in index.entries) {
            assertTrue(entry.topic in bundle.topics.indices)
            if (entry.anchor.isNotEmpty()) {
                assertTrue(
                    "${bundle.topics[entry.topic].id}#${entry.anchor} is a heading",
                    bundle.topics[entry.topic].headings.any { it.id == entry.anchor }
                )
            }
        }
        for (list in index.postings) {
            assertEquals(0, list.size % 2)
            for (i in list.indices step 2) assertTrue(list[i] in index.entries.indices && list[i + 1] > 0)
        }
    }
}
