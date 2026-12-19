package com.supermarsx.uberdisplay.transport

import com.supermarsx.uberdisplay.transport.UsbTether.Iface
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The USB tethering announcement, tether detection and the USB mode migration. */
class TetherBeaconTest {
    private val id = ByteArray(16) { (it * 0x11).toByte() }

    private fun hex(text: String): ByteArray =
        text.split(' ').filter { it.isNotEmpty() }.map { it.toInt(16).toByte() }.toByteArray()

    @Test
    fun theAnnouncementMatchesTheGoldenBytesSharedWithTheHost() {
        // The same bytes are in pc/src-tauri/src/tether_beacon.rs; the two must not drift.
        val golden = hex("55 44 54 41 01 01 A5 05 04 00 00 11 22 33 44 55 66 77 88 99 AA BB CC DD EE FF 03 54 61 62")
        assertArrayEquals(golden, TetherBeacon.encodeAnnouncement(id, 1445, 4, true, "Tab"))
        // Not listening clears flag bit 0.
        assertEquals(0, TetherBeacon.encodeAnnouncement(id, 1445, 4, false, "Tab")[5].toInt())
    }

    @Test
    fun theNameIsCleanedAndCutToSixtyThreeBytes() {
        val long = TetherBeacon.encodeAnnouncement(id, 2000, 4, true, "é".repeat(40))
        assertEquals(62, long[26].toInt())
        assertEquals(TetherBeacon.HEADER_BYTES + 62, long.size)
        val empty = TetherBeacon.encodeAnnouncement(id, 2000, 4, true, "\n\t ")
        assertEquals(0, empty[26].toInt())
        assertEquals(TetherBeacon.HEADER_BYTES, empty.size)
    }

    @Test
    fun onlyAVersionOneQueryIsAnswered() {
        val query = TetherBeacon.encodeQuery()
        assertArrayEquals(hex("55 44 54 51 01 00 00 00"), query)
        assertTrue(TetherBeacon.isQuery(query, query.size))
        // Later bytes are ignored; shorter, other versions and other magic are not queries.
        assertTrue(TetherBeacon.isQuery(query + byteArrayOf(9, 9), query.size + 2))
        assertFalse(TetherBeacon.isQuery(query, 7))
        assertFalse(TetherBeacon.isQuery(query.copyOf().also { it[4] = 2 }, 8))
        assertFalse(TetherBeacon.isQuery(TetherBeacon.encodeAnnouncement(id, 1445, 4, true, ""), 27))
        assertFalse(TetherBeacon.isQuery(query, 99))
    }

    @Test
    fun announcingNeedsTetheringInUseAnInterfaceAndAListener() {
        val tether = UsbTether.Active("rndis0", "192.168.42.129", "192.168.42.255")
        val auto = ConnectionSettings(usbMode = true)
        assertEquals(
            TetherBeacon.Wanted("192.168.42.129", "192.168.42.255", 1445),
            TetherBeacon.wanted(auto, tether, true, 1445)
        )
        assertEquals(tether.address, TetherBeacon.wanted(ConnectionSettings(usbMode = true, usbKind = "tether"), tether, true, 1445)?.address)
        // Wi-Fi chosen, the debugging bridge or direct USB: nothing on the cable network.
        assertNull(TetherBeacon.wanted(ConnectionSettings(usbMode = false), tether, true, 1445))
        assertNull(TetherBeacon.wanted(ConnectionSettings(usbMode = true, usbKind = "adb"), tether, true, 1445))
        assertNull(TetherBeacon.wanted(ConnectionSettings(usbMode = true, usbKind = "accessory"), tether, true, 1445))
        assertNull(TetherBeacon.wanted(auto, null, true, 1445))
        assertNull(TetherBeacon.wanted(auto, tether, false, 1445))
        // A broadcast address that is not one is left out; the PC's queries still get answers.
        assertNull(TetherBeacon.wanted(auto, tether.copy(broadcast = "nonsense"), true, 1445)?.broadcast)
    }

    @Test
    fun theTetherInterfaceKeepsItsBroadcastAddress() {
        val picked = UsbTether.select(
            listOf(Iface("rndis0", true, listOf("192.168.42.129"), listOf("192.168.42.255")))
        )
        assertEquals(UsbTether.Active("rndis0", "192.168.42.129", "192.168.42.255"), picked)
        // The broadcast of the address that was picked, not of a skipped one.
        val second = UsbTether.select(
            listOf(Iface("ncm0", true, listOf("127.0.0.5", "10.42.0.1"), listOf("", "10.42.0.255")))
        )
        assertEquals("10.42.0.255", second?.broadcast)
        assertNull(UsbTether.select(listOf(Iface("ncm0", true, listOf("10.0.0.1"), listOf("")))) ?.broadcast)
    }

    @Test
    fun anInterfaceTheSystemNamesAsTetheredIsUsedAndComesFirst() {
        val odd = Iface("eth5", true, listOf("192.168.50.1"))
        val usb = Iface("usb0", true, listOf("10.0.0.1"))
        assertNull(UsbTether.select(listOf(odd)))
        assertEquals("eth5", UsbTether.select(listOf(usb, odd), setOf("eth5"))?.name)
        // A Wi-Fi hotspot is tethered too, but it is not the cable.
        assertNull(UsbTether.select(listOf(Iface("wlan1", true, listOf("192.168.43.1"))), setOf("wlan1")))
        assertEquals(setOf("rndis0"), UsbTether.tetheredNames(arrayListOf("rndis0", "")))
        assertEquals(setOf("ncm0"), UsbTether.tetheredNames(arrayOf("ncm0")))
        assertTrue(UsbTether.tetheredNames(null).isEmpty())
        assertTrue(UsbTether.tetheredNames(42).isEmpty())
    }

    @Test
    fun anOldDebuggingBridgeDefaultBecomesAutomaticButAChoiceStays() {
        // Stored before the version marker: adb was the old default, not a choice.
        assertNull(ConnectionSettings.migrateUsbKind("adb", 0))
        assertNull(ConnectionSettings.migrateUsbKind(null, 0))
        assertNull(ConnectionSettings.migrateUsbKind("auto", 0))
        assertNull(ConnectionSettings.migrateUsbKind("adb", 1))
        // Other old values were choices.
        assertEquals("tether", ConnectionSettings.migrateUsbKind("tether", 0))
        assertEquals("accessory", ConnectionSettings.migrateUsbKind("accessory", 0))
        // Written under the marker: kept, adb included.
        assertEquals("adb", ConnectionSettings.migrateUsbKind("adb", ConnectionSettings.USB_KIND_VERSION))
    }

    @Test
    fun theRootModuleTetherActionIsOfferedOnlyWhenEverythingAgrees() {
        assertTrue(RootTether.offered(true, true, 0x10))
        assertTrue(RootTether.offered(true, true, 0x1F))
        assertFalse(RootTether.offered(false, true, 0x10))
        assertFalse(RootTether.offered(true, false, 0x10))
        assertFalse(RootTether.offered(true, true, 0x0F))
        assertEquals("TETHER USB ON\n", RootTether.command(true))
        assertNull(RootTether.parseReply("OK"))
        assertNull(RootTether.parseReply("OK done\n"))
        assertEquals("unsupported", RootTether.parseReply("ERR unsupported"))
        assertEquals("no answer", RootTether.parseReply(null))
        assertEquals("unexpected answer", RootTether.parseReply("PONG"))
    }
}
