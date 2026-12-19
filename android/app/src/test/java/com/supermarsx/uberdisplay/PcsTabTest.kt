package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.help.HelpLinks
import com.supermarsx.uberdisplay.transport.HostRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PcsTabTest {
    private val id = "00112233445566778899aabbccddeeff"

    private fun paired(): List<HostRegistry.Record> =
        HostRegistry.paired(emptyList(), id, "Studio PC", "192.168.1.20", 1_000)

    @Test
    fun removingThePairingKeepsThePcItsNameAndItsAccess() {
        val before = paired().single()
        val after = HostRegistry.withoutPairing(paired(), before.key).single()
        assertFalse(after.paired)
        assertEquals(before.copy(paired = false), after)
        assertEquals(HostRegistry.APPROVAL_ALLOWED, after.approval)
        assertEquals("Studio PC", after.name)
    }

    @Test
    fun removingThePairingOfAnotherKeyChangesNothing() {
        assertEquals(paired(), HostRegistry.withoutPairing(paired(), "192.168.1.99"))
    }

    @Test
    fun aPcWithoutPairingSurvivesEncodeAndDecode() {
        val records = HostRegistry.withoutPairing(paired(), paired().single().key)
        assertEquals(records, HostRegistry.decode(HostRegistry.encode(records)))
    }

    @Test
    fun syncIsOffForThePcSwitchedOffById() {
        val off = HostRegistry.withSync(emptySet(), "id:$id", on = false)
        assertTrue(HostRegistry.syncOff(off, id, "192.168.1.20"))
        // Another PC at the same address, as on the cable, keeps syncing.
        assertFalse(HostRegistry.syncOff(off, "ffeeddccbbaa99887766554433221100", "192.168.1.20"))
    }

    @Test
    fun aPcThatHasNotSaidWhoItIsIsMatchedByAddress() {
        val off = HostRegistry.withSync(emptySet(), "192.168.1.20", on = false)
        assertTrue(HostRegistry.syncOff(off, "", "192.168.1.20"))
        assertFalse(HostRegistry.syncOff(off, "", "192.168.1.21"))
        assertFalse(HostRegistry.syncOff(off, "", ""))
        assertFalse(HostRegistry.syncOff(setOf("?"), "", "?"))
    }

    @Test
    fun switchingSyncBackOnRemovesTheKey() {
        val off = HostRegistry.withSync(setOf("id:$id", "10.0.0.2"), "id:$id", on = true)
        assertEquals(setOf("10.0.0.2"), off)
        assertFalse(HostRegistry.syncOff(off, id, ""))
    }

    @Test
    fun helpLinksToThePcsOpenTheSettingsTab() {
        assertEquals("prefs_pcs", HelpLinks.settingsTabs["settings/pcs"])
        // Links written when the PCs were a screen of their own still lead somewhere.
        assertEquals("prefs_pcs", HelpLinks.settingsTabs["screen/pcs"])
        assertFalse("screen/pcs" in HelpLinks.screens)
        assertTrue(HelpLinks.isKnown("screen/pcs"))
    }
}
