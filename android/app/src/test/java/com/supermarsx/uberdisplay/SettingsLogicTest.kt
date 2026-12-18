package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.input.MacroButton
import com.supermarsx.uberdisplay.settings.SettingsDefaults
import com.supermarsx.uberdisplay.settings.SettingsDefaults.Type
import com.supermarsx.uberdisplay.settings.SettingsProfile
import com.supermarsx.uberdisplay.settings.SettingsSearch
import com.supermarsx.uberdisplay.settings.SettingsSearch.Entry
import com.supermarsx.uberdisplay.transport.ConnectionSettings
import com.supermarsx.uberdisplay.transport.HostPolicy
import com.supermarsx.uberdisplay.transport.HostPolicy.Decision
import com.supermarsx.uberdisplay.transport.HostPolicy.NetKind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SettingsSearchTest {
    private val entries = listOf(
        Entry("connection_port", 1, "Connection", "Port and socket", "Listening port", "1445"),
        Entry("pen_hover", 4, "Pen", "Pen", "Hover", "Show the cursor before the pen touches"),
        Entry("pen_pressure_curve", 4, "Pen", "Pressure", "Pressure feel", "Linear", "Soft Firm"),
        Entry("display_theme", 2, "Display", "Appearance", "Thème", "Follow the system", changed = true),
        Entry("kbd_sound", 3, "Input", "On-screen keyboard", "Key sound", "Report pressure", changed = true)
    )

    private fun keys(query: String, changedOnly: Boolean = false) =
        SettingsSearch.search(entries, query, changedOnly).map { it.key }

    @Test
    fun matchesTitleSummaryCategoryAndListEntries() {
        assertEquals(listOf("connection_port"), keys("listening"))
        // Matching is by substring, so "port" also finds "Report pressure", ranked after the title.
        assertEquals(listOf("connection_port", "kbd_sound"), keys("port"))
        assertEquals(listOf("pen_hover"), keys("cursor"))
        assertEquals(listOf("connection_port"), keys("socket"))
        assertEquals(listOf("pen_pressure_curve"), keys("firm"))
    }

    @Test
    fun ignoresCaseAndAccents() {
        assertEquals(listOf("display_theme"), keys("THEME"))
        assertEquals(listOf("display_theme"), keys("thème"))
        assertEquals("theme", SettingsSearch.fold("Thème"))
    }

    @Test
    fun everyWordMustMatchSomewhere() {
        assertEquals(listOf("pen_pressure_curve"), keys("pressure feel"))
        assertEquals(listOf("pen_pressure_curve"), keys("pen  linear"))
        assertTrue(keys("pressure banana").isEmpty())
        assertTrue(keys("   ").isEmpty())
    }

    @Test
    fun titleMatchesRankAboveSummaryMatches() {
        // "pressure" is in one title and in another entry's summary.
        assertEquals(listOf("pen_pressure_curve", "kbd_sound"), keys("pressure"))
        // A word-start match beats a mid-word match.
        val list = listOf(
            Entry("a", 1, "T", "C", "Import settings", ""),
            Entry("b", 1, "T", "C", "Port", "")
        )
        assertEquals(listOf("b", "a"), SettingsSearch.search(list, "port").map { it.key })
    }

    @Test
    fun changedFilterNarrowsAndListsEverythingChangedWhenEmpty() {
        assertEquals(listOf("display_theme", "kbd_sound"), keys("", changedOnly = true))
        assertEquals(listOf("kbd_sound"), keys("key", changedOnly = true))
        assertTrue(keys("socket", changedOnly = true).isEmpty())
    }

    @Test
    fun highlightsLineUpWithTheOriginalText() {
        assertEquals(listOf(0..4), SettingsSearch.highlights("Thème sombre", "theme"))
        assertEquals(listOf(0..2, 8..11), SettingsSearch.highlights("Pen and port", "pen port"))
        // Overlapping words merge into one range.
        assertEquals(listOf(0..7), SettingsSearch.highlights("Pressure", "press ssure"))
        assertTrue(SettingsSearch.highlights("Pressure", "zzz").isEmpty())
    }

    @Test
    fun breadcrumbNamesTabThenCategory() {
        assertEquals("Connection \u203A Port and socket", entries[0].breadcrumb)
        assertEquals("Pen", Entry("k", 4, "Pen", "", "t", "").breadcrumb)
    }
}

class SettingsDefaultsTest {
    @Test
    fun knowsWhichRowsStoreAValue() {
        assertEquals(Type.BOOL, SettingsDefaults.typeOf("SwitchPreferenceCompat"))
        assertEquals(Type.INT, SettingsDefaults.typeOf("SeekBarPreference"))
        assertEquals(Type.TEXT, SettingsDefaults.typeOf("androidx.preference.ListPreference"))
        assertEquals(Type.TEXT, SettingsDefaults.typeOf("EditTextPreference"))
        assertNull(SettingsDefaults.typeOf("Preference"))
        assertNull(SettingsDefaults.typeOf("PreferenceCategory"))
    }

    @Test
    fun readsDefaultsInTheStoredType() {
        assertEquals(true, SettingsDefaults.typed(Type.BOOL, "true"))
        assertEquals(false, SettingsDefaults.typed(Type.BOOL, null))
        assertEquals(420, SettingsDefaults.typed(Type.INT, "420"))
        assertEquals(0, SettingsDefaults.typed(Type.INT, null))
        assertEquals("1445", SettingsDefaults.typed(Type.TEXT, "1445"))
        assertNull(SettingsDefaults.typed(Type.TEXT, null))
    }

    @Test
    fun unsetAndEmptyCountAsDefault() {
        val port = SettingsDefaults.Spec("connection_port", Type.TEXT, "1445")
        assertFalse(SettingsDefaults.differs(port, null))
        assertFalse(SettingsDefaults.differs(port, "1445"))
        assertTrue(SettingsDefaults.differs(port, "5000"))
        val name = SettingsDefaults.Spec("device_name", Type.TEXT, null)
        assertFalse(SettingsDefaults.differs(name, ""))
        assertTrue(SettingsDefaults.differs(name, "Desk tablet"))
        val hover = SettingsDefaults.Spec("pen_hover", Type.BOOL, true)
        assertTrue(SettingsDefaults.differs(hover, false))
        assertFalse(SettingsDefaults.differs(hover, true))
        val delay = SettingsDefaults.Spec("kbd_repeat_delay", Type.INT, 420)
        assertTrue(SettingsDefaults.differs(delay, 300))
    }
}

class SettingsProfileTest {
    private val schema = mapOf(
        "connection_port" to Type.TEXT,
        "pen_hover" to Type.BOOL,
        "kbd_repeat_delay" to Type.INT
    )

    @Test
    fun exportLeavesOutWhatBelongsToThisTablet() {
        val exported = SettingsProfile.exportable(
            mapOf(
                "pen_hover" to false,
                "kbd_repeat_delay" to 300,
                "connection_port" to "5000",
                "onboarding_done" to true,
                "connection_approved_hosts" to setOf("192.168.1.20"),
                "macro_deck" to "[]",
                "some_float" to 1.5f
            )
        )
        assertEquals(setOf("pen_hover", "kbd_repeat_delay", "connection_port"), exported.keys)
    }

    @Test
    fun planAppliesOnlyKnownKeysOfTheRightType() {
        val plan = SettingsProfile.plan(
            incoming = mapOf(
                "connection_port" to "5000",
                "pen_hover" to true,
                "kbd_repeat_delay" to 300.0,
                "kbd_full_width" to 80,
                "unknown_key" to "x",
                "onboarding_done" to true,
                "connection_approved_hosts" to "10.0.0.1"
            ),
            current = mapOf("pen_hover" to true, "connection_port" to "1445"),
            schema = schema
        )
        assertEquals(
            mapOf<String, Any>("connection_port" to "5000", "kbd_repeat_delay" to 300, "kbd_full_width" to 80),
            plan.changes
        )
        assertEquals(1, plan.unchanged)
        assertEquals(
            setOf("unknown_key", "onboarding_done", "connection_approved_hosts"),
            plan.skipped.toSet()
        )
    }

    @Test
    fun planSkipsValuesOfTheWrongType() {
        val plan = SettingsProfile.plan(
            incoming = mapOf("pen_hover" to "yes", "kbd_repeat_delay" to 1.5, "connection_port" to 5000),
            current = emptyMap<String, Any>(),
            schema = schema
        )
        assertTrue(plan.changes.isEmpty())
        assertEquals(3, plan.skipped.size)
    }

    @Test
    fun macrosReplaceThePadOnlyWhenDifferentAndValid() {
        val pad = listOf(MacroButton("Copy", "Ctrl+C"), MacroButton("Bad", "Ctrl+Banana"), MacroButton("", ""))
        val kept = listOf(MacroButton("Copy", "Ctrl+C"))
        assertEquals(kept, SettingsProfile.plan(emptyMap(), emptyMap<String, Any>(), schema, pad, emptyList()).macros)
        assertNull(SettingsProfile.plan(emptyMap(), emptyMap<String, Any>(), schema, pad, kept).macros)
        assertNull(SettingsProfile.plan(emptyMap(), emptyMap<String, Any>(), schema, null, kept).macros)
    }

    @Test
    fun frameKeysAreRecognisedWithoutAnXmlRow() {
        assertTrue(SettingsProfile.isFrameKey("kbd_overlay_opacity"))
        assertTrue(SettingsProfile.isFrameKey("kbd_full_anchor"))
        assertFalse(SettingsProfile.isFrameKey("kbd_full_secret"))
        assertFalse(SettingsProfile.isFrameKey("pen_width"))
    }
}

class HostPolicyTest {
    @Test
    fun portMustBeUnprivilegedAndInRange() {
        assertEquals(1445, ConnectionSettings.parsePort(" 1445 "))
        assertEquals(1024, ConnectionSettings.parsePort("1024"))
        assertEquals(65535, ConnectionSettings.parsePort("65535"))
        assertNull(ConnectionSettings.parsePort("1023"))
        assertNull(ConnectionSettings.parsePort("65536"))
        assertNull(ConnectionSettings.parsePort("14a5"))
        assertNull(ConnectionSettings.parsePort(""))
        assertNull(ConnectionSettings.parsePort(null))
    }

    @Test
    fun recognisesIpv4Only() {
        assertTrue(ConnectionSettings.isIpv4("192.168.1.20"))
        assertTrue(ConnectionSettings.isIpv4(" 10.0.0.1 "))
        assertFalse(ConnectionSettings.isIpv4("192.168.1"))
        assertFalse(ConnectionSettings.isIpv4("192.168.1.256"))
        assertFalse(ConnectionSettings.isIpv4("192.168.1.x"))
        assertFalse(ConnectionSettings.isIpv4("fe80::1"))
        assertFalse(ConnectionSettings.isIpv4(null))
    }

    @Test
    fun anyoneIsAllowedByDefault() {
        assertEquals(Decision.ALLOW, HostPolicy.decide(ConnectionSettings(), "192.168.1.9", false))
    }

    @Test
    fun approvedListAsksForStrangers() {
        val settings = ConnectionSettings(allow = "approved", approved = setOf("192.168.1.20"))
        assertEquals(Decision.ALLOW, HostPolicy.decide(settings, "192.168.1.20", false))
        assertEquals(Decision.ASK, HostPolicy.decide(settings, "192.168.1.21", false))
    }

    @Test
    fun singleAddressDeniesEveryoneElse() {
        val settings = ConnectionSettings(allow = "single", singleHost = "192.168.1.20")
        assertEquals(Decision.ALLOW, HostPolicy.decide(settings, "192.168.1.20", false))
        assertEquals(Decision.DENY, HostPolicy.decide(settings, "192.168.1.21", false))
        assertEquals(Decision.DENY, HostPolicy.decide(settings, "127.0.0.1", true))
        assertEquals(Decision.DENY, HostPolicy.decide(ConnectionSettings(allow = "single"), "", false))
    }

    @Test
    fun theUsbCableStillWorksWhenOnlyOneAddressIsAllowed() {
        val settings = ConnectionSettings(allow = "single", singleHost = "192.168.1.20", usbMode = true)
        assertEquals(Decision.ALLOW, HostPolicy.decide(settings, "127.0.0.1", true))
    }

    @Test
    fun networkChoiceFiltersByInterfaceButNeverTheCable() {
        assertEquals(NetKind.WIFI, HostPolicy.kindOf("wlan0", false))
        assertEquals(NetKind.ETHERNET, HostPolicy.kindOf("eth0", false))
        assertEquals(NetKind.USB, HostPolicy.kindOf("rndis0", false))
        assertEquals(NetKind.LOOPBACK, HostPolicy.kindOf("lo", true))
        assertEquals(NetKind.OTHER, HostPolicy.kindOf(null, false))
        assertTrue(HostPolicy.networkAllows("wifi", NetKind.WIFI))
        assertFalse(HostPolicy.networkAllows("wifi", NetKind.ETHERNET))
        assertFalse(HostPolicy.networkAllows("ethernet", NetKind.WIFI))
        assertTrue(HostPolicy.networkAllows("wifi", NetKind.LOOPBACK))
        assertTrue(HostPolicy.networkAllows("auto", NetKind.OTHER))
        assertTrue(HostPolicy.networkAllows("any", NetKind.USB))
    }

    @Test
    fun addressCardFollowsTheNetworkChoice() {
        val all = listOf(
            NetKind.LOOPBACK to "127.0.0.1",
            NetKind.USB to "192.168.42.129",
            NetKind.ETHERNET to "10.0.0.5",
            NetKind.WIFI to "192.168.1.7"
        )
        assertEquals(listOf("192.168.1.7", "10.0.0.5"), HostPolicy.selectAddresses("auto", all))
        assertEquals(listOf("192.168.1.7"), HostPolicy.selectAddresses("wifi", all))
        assertEquals(listOf("10.0.0.5"), HostPolicy.selectAddresses("ethernet", all))
        assertEquals(
            listOf("192.168.1.7", "10.0.0.5", "192.168.42.129"), HostPolicy.selectAddresses("any", all)
        )
        // Only a tethering address: automatic still shows it instead of nothing.
        assertEquals(
            listOf("192.168.42.129"),
            HostPolicy.selectAddresses("auto", listOf(NetKind.USB to "192.168.42.129"))
        )
    }
}
