package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.sync.SyncedSettings
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DiscoveryTest {
    private val id = "00112233445566778899aabbccddeeff"

    private fun inputs(
        enabled: Boolean = true,
        listening: Boolean = true,
        usbMode: Boolean = false,
        usbKind: String = ConnectionSettings.USB_ADB,
        port: Int = 1445,
        name: String = "Studio tablet",
        model: String = "Acme Tab 10",
        network: String = "192.168.1.40"
    ) = Discovery.Inputs(enabled, listening, usbMode, usbKind, port, id, name, model, "0.26.1", network)

    private fun bytes(text: String) = text.toByteArray(Charsets.UTF_8).size

    @Test
    fun txtRecordsFollowTheContract() {
        val txt = Discovery.txtRecords(id.uppercase(), "Studio tablet", "Acme Tab 10", "0.26.1")
        assertEquals(listOf("id", "name", "model", "ver", "proto"), txt.keys.toList())
        assertEquals(id, txt["id"])
        assertEquals("Studio tablet", txt["name"])
        assertEquals("Acme Tab 10", txt["model"])
        assertEquals("0.26.1", txt["ver"])
        assertEquals("4", txt["proto"])
        assertEquals("_uberdisplay._tcp", Discovery.SERVICE_TYPE)
    }

    @Test
    fun txtNameFallsBackToTheModel() {
        assertEquals("Acme Tab 10", Discovery.txtRecords(id, "  ", "Acme Tab 10", "1")["name"])
        assertEquals("", Discovery.txtRecords(id, "", "", "1")["name"])
    }

    @Test
    fun everyTxtEntryFitsInOneLengthByte() {
        val long = "\u00e9".repeat(400) // two bytes each
        val txt = Discovery.txtRecords(id, long, "\uD83D\uDCBB".repeat(100), "v".repeat(600))
        for ((key, value) in txt) {
            assertTrue("$key is too long", bytes("$key=$value") <= Discovery.MAX_TXT_ENTRY_BYTES)
        }
        // Cut on a character boundary: 250 bytes of two-byte characters, not 251.
        assertEquals("\u00e9".repeat(125), txt["name"])
        // A four-byte character is kept whole or dropped: 249 bytes leave room for 62.
        assertEquals("\uD83D\uDCBB".repeat(62), txt["model"])
        assertEquals(251, txt.getValue("ver").length)
        // The whole record stays far below what Android accepts (1300 bytes).
        assertTrue(txt.entries.sumOf { bytes("${it.key}=${it.value}") + 1 } < 1300)
    }

    @Test
    fun txtValuesAreOneCleanLine() {
        val txt = Discovery.txtRecords(id, " Desk\ttablet\n", "Acme\u0000Tab", "1")
        assertEquals("Desk tablet", txt["name"])
        assertEquals("Acme Tab", txt["model"])
    }

    @Test
    fun serviceNameIsTheDeviceNameElseTheModel() {
        assertEquals("Studio tablet", Discovery.serviceName("Studio tablet", "Acme Tab 10"))
        assertEquals("Acme Tab 10", Discovery.serviceName("", "Acme Tab 10"))
        assertEquals("Acme Tab 10", Discovery.serviceName("   ", " Acme Tab 10 "))
        assertEquals(Discovery.FALLBACK_NAME, Discovery.serviceName("", ""))
    }

    @Test
    fun serviceNameFitsInOneDnsLabel() {
        assertEquals("a".repeat(63), Discovery.serviceName("a".repeat(64), ""))
        assertEquals("a".repeat(63), Discovery.serviceName("a".repeat(63), ""))
        // 63 bytes hold 31 two-byte characters, with one byte left unused.
        val accented = Discovery.serviceName("\u00e9".repeat(40), "")
        assertEquals("\u00e9".repeat(31), accented)
        assertTrue(bytes(accented) <= Discovery.MAX_SERVICE_NAME_BYTES)
        // A cut that would end on a space does not leave it there.
        assertEquals("a".repeat(62), Discovery.serviceName("a".repeat(62) + " tablet", ""))
    }

    @Test
    fun clipKeepsShortTextAndHandlesNoRoom() {
        assertEquals("abc", Discovery.clip("abc", 3))
        assertEquals("ab", Discovery.clip("abc", 2))
        assertEquals("", Discovery.clip("abc", 0))
        assertEquals("", Discovery.clip("\uD83D\uDCBB", 3))
    }

    @Test
    fun announcesOnlyWhenOnListeningAndOnANetwork() {
        assertNull(Discovery.blocker(inputs()))
        assertEquals(Discovery.Reason.OFF, Discovery.blocker(inputs(enabled = false)))
        assertEquals(Discovery.Reason.NOT_LISTENING, Discovery.blocker(inputs(listening = false)))
        assertEquals(Discovery.Reason.NOT_LISTENING, Discovery.blocker(inputs(port = 0)))
        assertEquals(Discovery.Reason.NO_NETWORK, Discovery.blocker(inputs(network = "")))
        // Off wins over everything: nothing is said about why else it would not work.
        assertEquals(
            Discovery.Reason.OFF,
            Discovery.blocker(inputs(enabled = false, listening = false, network = ""))
        )
        assertNull(Discovery.wanted(inputs(enabled = false)))
        assertNull(Discovery.wanted(inputs(listening = false)))
    }

    @Test
    fun usbDebuggingAndDirectUsbAreNotAnnouncedButTetheringIs() {
        assertEquals(
            Discovery.Reason.USB_CABLE,
            Discovery.blocker(inputs(usbMode = true, usbKind = ConnectionSettings.USB_ADB))
        )
        assertEquals(
            Discovery.Reason.USB_CABLE,
            Discovery.blocker(inputs(usbMode = true, usbKind = ConnectionSettings.USB_ACCESSORY))
        )
        assertNull(Discovery.blocker(inputs(usbMode = true, usbKind = ConnectionSettings.USB_TETHER)))
        // The USB mode only counts while USB is the chosen connection.
        assertNull(Discovery.blocker(inputs(usbMode = false, usbKind = ConnectionSettings.USB_ACCESSORY)))
    }

    @Test
    fun theAdvertCarriesTheListeningPortAndTheRecords() {
        val advert = Discovery.wanted(inputs(port = 5000))
        assertNotNull(advert)
        assertEquals("Studio tablet", advert!!.serviceName)
        assertEquals(5000, advert.port)
        assertEquals(id, advert.txt["id"])
        assertEquals("0.26.1", advert.txt["ver"])
    }

    @Test
    fun registersUnregistersAndReRegisters() {
        val a = Discovery.wanted(inputs())
        assertEquals(Discovery.Action.NONE, Discovery.action(null, null))
        assertEquals(Discovery.Action.REGISTER, Discovery.action(null, a))
        assertEquals(Discovery.Action.NONE, Discovery.action(a, Discovery.wanted(inputs())))
        assertEquals(Discovery.Action.UNREGISTER, Discovery.action(a, Discovery.wanted(inputs(listening = false))))
        assertEquals(Discovery.Action.UNREGISTER, Discovery.action(a, Discovery.wanted(inputs(enabled = false))))
        assertEquals(
            Discovery.Action.UNREGISTER,
            Discovery.action(a, Discovery.wanted(inputs(usbMode = true, usbKind = ConnectionSettings.USB_ADB)))
        )
        // A new name, port or network needs a new registration.
        assertEquals(Discovery.Action.REREGISTER, Discovery.action(a, Discovery.wanted(inputs(name = "Desk"))))
        assertEquals(Discovery.Action.REREGISTER, Discovery.action(a, Discovery.wanted(inputs(port = 1446))))
        assertEquals(
            Discovery.Action.REREGISTER,
            Discovery.action(a, Discovery.wanted(inputs(network = "10.0.0.7")))
        )
        assertEquals(Discovery.Action.UNREGISTER, Discovery.action(a, Discovery.wanted(inputs(network = ""))))
    }

    @Test
    fun offByDefaultAndNotSynced() {
        assertFalse(Discovery.State().enabled)
        assertFalse(Discovery.State().announced)
        assertEquals(Discovery.Reason.OFF, Discovery.State().reason)
        assertFalse(SyncedSettings.isSynced(Discovery.KEY_ENABLED))
        assertFalse(SyncedSettings.affectsProfile(Discovery.KEY_ENABLED))
    }
}
