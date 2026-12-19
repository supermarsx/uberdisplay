package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.protocol.SimplePacketReader
import com.supermarsx.uberdisplay.transport.HostRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Packet 26 `HostInfo` and keeping remembered PCs by the id it carries. */
class HostInfoTest {
    private val reader = SimplePacketReader()
    private val idBytes = ByteArray(16) { (0xF0 + it).toByte() }
    private val id = "f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff"

    private fun packet(name: ByteArray, version: ByteArray? = "0.9.2".toByteArray(), ver: Int = 1, tail: ByteArray = ByteArray(0)): ByteArray {
        var out = byteArrayOf(26, ver.toByte()) + idBytes + byteArrayOf(name.size.toByte()) + name
        if (version != null) out = out + byteArrayOf(version.size.toByte()) + version
        return out + tail
    }

    @Test
    fun readsIdNameAndVersion() {
        val info = reader.read(packet("Studio PC".toByteArray())) as Packet.HostInfo
        assertEquals(1, info.version)
        assertEquals(id, info.hostId)
        assertEquals("Studio PC", info.name)
        assertEquals("0.9.2", info.appVersion)
    }

    @Test
    fun toleratesHigherVersionsAndLongerPayloads() {
        val info = reader.read(packet("Büro".toByteArray(), ver = 3, tail = byteArrayOf(1, 2, 3, 4))) as Packet.HostInfo
        assertEquals(3, info.version)
        assertEquals("Büro", info.name)
        assertEquals("0.9.2", info.appVersion)
        // The app version is optional for the reader.
        val bare = reader.read(packet("PC".toByteArray(), version = null)) as Packet.HostInfo
        assertEquals("", bare.appVersion)
    }

    @Test
    fun readsThePcsKeyboardFromTheTail() {
        // What the host sends for Portuguese (Portugal) with US also installed.
        val tail = byteArrayOf(8) + "00000816".toByteArray() + byteArrayOf(1, 5) + "pt-PT".toByteArray() +
            byteArrayOf(2) + "0000081600000409".toByteArray()
        val info = reader.read(packet("PC".toByteArray(), tail = tail)) as Packet.HostInfo
        assertEquals("00000816", info.keyboardLayout)
        assertEquals(1, info.os)
        assertEquals("pt-PT", info.language)
        assertEquals(listOf("00000816", "00000409"), info.installedLayouts)
    }

    @Test
    fun anOlderHostInfoStillReads() {
        // No tail at all (hosts before the keyboard report).
        val none = reader.read(packet("PC".toByteArray())) as Packet.HostInfo
        assertEquals("", none.keyboardLayout)
        assertEquals(0, none.os)
        assertEquals("", none.language)
        assertTrue(none.installedLayouts.isEmpty())
        // Only the layout and the OS (the first form of the tail).
        val short = reader.read(packet("PC".toByteArray(), tail = byteArrayOf(8) + "0000040C".toByteArray() + byteArrayOf(1))) as Packet.HostInfo
        assertEquals("0000040c", short.keyboardLayout)
        assertEquals(1, short.os)
        assertEquals("", short.language)
        // An empty layout, and a list cut short: what is whole is kept.
        val cut = reader.read(
            packet(
                "PC".toByteArray(),
                tail = byteArrayOf(0, 1, 0, 3) + "00000409".toByteArray() + "0000".toByteArray()
            )
        ) as Packet.HostInfo
        assertEquals("", cut.keyboardLayout)
        assertEquals(listOf("00000409"), cut.installedLayouts)
    }

    @Test
    fun dropsPacketsCutShort() {
        assertNull(reader.read(byteArrayOf(26, 1) + idBytes))
        // Announces 9 name bytes, carries 3.
        assertNull(reader.read(byteArrayOf(26, 1) + idBytes + byteArrayOf(9) + "abc".toByteArray()))
        assertNull(reader.read(packet("PC".toByteArray(), ver = 0)))
    }

    @Test
    fun namesAreCleanedAndCut() {
        val info = reader.read(packet("  Desk\u0000top\n\tPC\u202E  ".toByteArray())) as Packet.HostInfo
        assertEquals("Desk top PC", info.name)
        assertEquals("", DeviceProtocol.cleanName("\u0007\n"))
        // 96 bytes at most, never half a character: 'é' is two bytes.
        val long = DeviceProtocol.cleanName("é".repeat(60))
        assertEquals(48, long.length)
        assertEquals(96, long.toByteArray().size)
        assertEquals("ab", DeviceProtocol.cleanName("abc", 2))
        assertEquals("a", DeviceProtocol.cleanName("aé", 2))
    }

    @Test
    fun deviceAsksForHostInfoWithBitTwo() {
        assertEquals(4, DeviceProtocol.CAP_FLAG_HOST_INFO)
        assertTrue(DeviceProtocol.CLIENT_CAP_FLAGS and DeviceProtocol.CAP_FLAG_HOST_INFO != 0)
    }

    // --- remembered PCs ---

    private fun seen(address: String, route: String = "") =
        HostRegistry.connected(emptyList(), address, route, 1_000)

    @Test
    fun aNewPcIsKeptUnderItsId() {
        val records = HostRegistry.identified(emptyList(), id, "Studio PC", "192.168.1.20", "wifi", 5_000)
        val record = records.single()
        assertEquals("id:$id", record.key)
        assertEquals(id, record.hostId)
        assertEquals("Studio PC", record.name)
        assertEquals("192.168.1.20", record.lastAddress)
        assertEquals("wifi", record.route)
        assertEquals(HostRegistry.APPROVAL_ASK, record.approval)
        assertFalse(record.paired)
    }

    @Test
    fun theAddressEntryIsMergedIntoTheIdEntry() {
        var records = seen("192.168.1.20", "wifi")
        records = HostRegistry.withApproval(records, "192.168.1.20", HostRegistry.APPROVAL_ALLOWED)
        records = HostRegistry.withLabel(records, "192.168.1.20", "Desk")
        records = HostRegistry.identified(records, id, "Studio PC", "192.168.1.20", "wifi", 9_000)
        val record = records.single()
        assertEquals(id, record.hostId)
        // The reported name is kept beside the local label, which still wins on screen.
        assertEquals("Studio PC", record.name)
        assertEquals("Desk", record.label)
        assertEquals("Desk", HostRegistry.displayName(record))
        assertEquals(HostRegistry.APPROVAL_ALLOWED, record.approval)
        assertEquals(1_000, record.firstConnectedMs)
        assertEquals(9_000, record.lastConnectedMs)
    }

    @Test
    fun theSamePcIsOneEntryOnEveryRouteAndAddress() {
        var records = HostRegistry.identified(emptyList(), id, "Studio PC", "192.168.1.20", "wifi", 1_000)
        records = HostRegistry.withApproval(records, "id:$id", HostRegistry.APPROVAL_BLOCKED)
        // Later over the debugging bridge, where the address is loopback.
        records = HostRegistry.connected(records, "127.0.0.1", "usb-adb", 2_000)
        records = HostRegistry.identified(records, id, "Studio PC", "127.0.0.1", "usb-adb", 2_000)
        val record = records.single()
        assertEquals("127.0.0.1", record.lastAddress)
        assertEquals("usb-adb", record.route)
        // What was decided for the PC stays, whatever the address entry said.
        assertEquals(HostRegistry.APPROVAL_BLOCKED, record.approval)
        assertEquals(1_000, record.firstConnectedMs)
    }

    @Test
    fun twoPcsOnTheCableStayApart() {
        val other = "00112233445566778899aabbccddeeff"
        var records = HostRegistry.identified(emptyList(), id, "Studio PC", "127.0.0.1", "usb-adb", 1_000)
        records = HostRegistry.identified(records, other, "Laptop", "127.0.0.1", "usb-adb", 2_000)
        assertEquals(setOf("Studio PC", "Laptop"), records.map { it.name }.toSet())
        assertEquals("Laptop", HostRegistry.findById(records, other)?.name)
        assertNull(HostRegistry.findById(records, ""))
    }

    @Test
    fun aRenameOnThePcUpdatesTheNameAndAnEmptyOneKeepsTheOld() {
        var records = HostRegistry.identified(emptyList(), id, "Studio PC", "10.0.0.2", "wifi", 1_000)
        records = HostRegistry.identified(records, id, "Workshop", "10.0.0.2", "wifi", 2_000)
        assertEquals("Workshop", records.single().name)
        records = HostRegistry.identified(records, id, "", "10.0.0.2", "wifi", 3_000)
        assertEquals("Workshop", records.single().name)
    }

    @Test
    fun badIdsChangeNothing() {
        val before = seen("10.0.0.2")
        assertEquals(before, HostRegistry.identified(before, "", "PC", "10.0.0.2", "wifi", 2_000))
        assertEquals(before, HostRegistry.identified(before, "xyz", "PC", "10.0.0.2", "wifi", 2_000))
        assertEquals(before, HostRegistry.identified(before, "0".repeat(32), "PC", "10.0.0.2", "wifi", 2_000))
    }

    @Test
    fun aPairedPcStaysPaired() {
        var records = HostRegistry.paired(emptyList(), id, "Studio PC", "10.0.0.2", 1_000)
        records = HostRegistry.identified(records, id, "Studio PC", "10.0.0.9", "wifi", 2_000)
        val record = records.single()
        assertTrue(record.paired)
        assertEquals(HostRegistry.APPROVAL_ALLOWED, record.approval)
        assertEquals("10.0.0.9", record.lastAddress)
    }
}
