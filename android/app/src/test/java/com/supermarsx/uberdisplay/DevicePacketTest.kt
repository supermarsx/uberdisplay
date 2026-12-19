package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.protocol.SimplePacketReader
import com.supermarsx.uberdisplay.protocol.SimplePacketWriter
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Wire layouts of data types 18..24. The byte vectors are the values of the Rust host's own
 * tests in `pc/src-tauri/src/protocol/device.rs` (`sample_info`, `set_name_is_length_prefixed
 * _and_capped`, `profile_packets_round_trip`), written out byte by byte.
 */
class DevicePacketTest {
    private val writer = SimplePacketWriter()
    private val reader = SimplePacketReader()

    private fun bytes(vararg values: Int) = ByteArray(values.size) { values[it].toByte() }

    private val deviceId = bytes(
        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF
    )

    private fun sampleInfo() = Packet.DeviceInfo(
        version = 1,
        deviceId = deviceId,
        capabilities = DeviceProtocol.DEVICE_CAP_SET_NAME or DeviceProtocol.DEVICE_CAP_PROFILE_SYNC or
            DeviceProtocol.DEVICE_CAP_PEN,
        screenWidth = 2560,
        screenHeight = 1600,
        refreshHz = 120,
        name = "Desk tablet",
        model = "samsung SM-X710",
        appVersion = "0.4.0"
    )

    private val sampleInfoBytes = bytes(18, 1) + deviceId +
        bytes(0x0B, 0, 0, 0) + // capabilities 0b1011
        bytes(0x00, 0x0A) + // 2560
        bytes(0x40, 0x06) + // 1600
        bytes(120, 0) +
        bytes(11, 0) + "Desk tablet".toByteArray() +
        bytes(15, 0) + "samsung SM-X710".toByteArray() +
        bytes(5, 0) + "0.4.0".toByteArray()

    /** transfer 7, schema 2, flags 0, 1 800 000 000 123 ms, 5 bytes, CRC-32 of "hello". */
    private val header = Packet.ProfileHeader(
        transferId = 7,
        schemaVersion = 2,
        flags = 0,
        timestampMs = 1_800_000_000_123,
        totalLen = 5,
        crc32 = 0x3610A686
    )

    private val headerBody = bytes(
        7, 0, 0, 0,
        2, 0,
        0, 0,
        0x7B, 0x50, 0x5C, 0x18, 0xA3, 0x01, 0x00, 0x00,
        5, 0, 0, 0,
        0x86, 0xA6, 0x10, 0x36
    )

    @Test
    fun crc32MatchesTheZipCheckValue() {
        assertEquals(0xCBF43926, DeviceProtocol.crc32("123456789".toByteArray()))
        assertEquals(0L, DeviceProtocol.crc32(ByteArray(0)))
        assertEquals(0x3610A686, DeviceProtocol.crc32("hello".toByteArray()))
    }

    @Test
    fun deviceInfoHasTheDocumentedLayout() {
        val written = writer.write(sampleInfo())
        assertArrayEquals(sampleInfoBytes, written)
        assertEquals(18, written[0].toInt())
        assertEquals(1, written[1].toInt())
        assertArrayEquals(deviceId, written.copyOfRange(2, 18))
        assertEquals("Desk tablet", String(written, 30, 11))
    }

    @Test
    fun deviceInfoRoundTripsAndIgnoresTrailingBytes() {
        val parsed = reader.read(sampleInfoBytes + bytes(9, 9, 9)) as Packet.DeviceInfo
        assertEquals(1, parsed.version)
        assertArrayEquals(deviceId, parsed.deviceId)
        assertEquals(0b1011, parsed.capabilities)
        assertEquals(2560, parsed.screenWidth)
        assertEquals(1600, parsed.screenHeight)
        assertEquals(120, parsed.refreshHz)
        assertEquals("Desk tablet", parsed.name)
        assertEquals("samsung SM-X710", parsed.model)
        assertEquals("0.4.0", parsed.appVersion)
        assertEquals("00112233445566778899aabbccddeeff", DeviceProtocol.hex(parsed.deviceId))
        assertArrayEquals(deviceId, DeviceProtocol.parseHex("00112233445566778899aabbccddeeff"))
    }

    @Test
    fun truncatedDeviceInfoIsRejected() {
        assertNull(reader.read(sampleInfoBytes.copyOf(20)))
        assertNull(reader.read(sampleInfoBytes.copyOf(sampleInfoBytes.size - 1)))
    }

    @Test
    fun anEmptyNameIsTwoZeroBytes() {
        val info = Packet.DeviceInfo(1, deviceId, 0, 0, 0, 0, "", "", "")
        val written = writer.write(info)
        assertEquals(28 + 6, written.size)
        assertTrue(written.copyOfRange(18, written.size).all { it.toInt() == 0 })
    }

    @Test
    fun setNameIsLengthPrefixedAndCapped() {
        val sofa = bytes(19, 4, 0, 'S'.code, 'o'.code, 'f'.code, 'a'.code)
        assertArrayEquals(sofa, writer.write(Packet.SetName("Sofa")))
        assertEquals(Packet.SetName("Sofa"), reader.read(sofa))

        // 100 two-byte characters: cut to 96 bytes, never through the middle of one.
        val long = writer.write(Packet.SetName("é".repeat(100)))
        val length = (long[1].toInt() and 0xFF) or ((long[2].toInt() and 0xFF) shl 8)
        assertEquals(DeviceProtocol.MAX_NAME_BYTES, length)
        assertEquals("é".repeat(48), String(long, 3, long.size - 3, Charsets.UTF_8))

        // 95 ASCII bytes and a three-byte character: the character does not fit and is dropped.
        val odd = DeviceProtocol.wireString("a".repeat(95) + "€")
        assertEquals(95, odd.size)
        assertEquals("a".repeat(95), DeviceProtocol.truncate("a".repeat(95) + "€"))

        // A name cut short on the wire is dropped, not read past its end.
        assertNull(reader.read(bytes(19, 9, 0, 'S'.code)))
        assertNull(reader.read(bytes(19)))
    }

    @Test
    fun offerAndPushShareOneHeader() {
        val offer = writer.write(Packet.ProfileOffer(header))
        assertEquals(25, offer.size)
        assertArrayEquals(bytes(20) + headerBody, offer)
        assertArrayEquals(bytes(22) + headerBody, writer.write(Packet.ProfilePush(header)))
        assertEquals(Packet.ProfileOffer(header), reader.read(bytes(20) + headerBody))
        assertEquals(Packet.ProfilePush(header), reader.read(bytes(22) + headerBody))
        assertNull(reader.read((bytes(22) + headerBody).copyOf(24)))
    }

    @Test
    fun hostTransferIdsAndLargeChecksumsKeepTheirBits() {
        val host = Packet.ProfileHeader(
            transferId = 0x80000001.toInt(),
            schemaVersion = 1,
            timestampMs = 42,
            totalLen = 1,
            crc32 = 0xFFFFFFFE
        )
        val written = writer.write(Packet.ProfilePush(host))
        assertArrayEquals(bytes(1, 0, 0, 0x80), written.copyOfRange(1, 5))
        assertArrayEquals(bytes(0xFE, 0xFF, 0xFF, 0xFF), written.copyOfRange(21, 25))
        assertEquals(Packet.ProfilePush(host), reader.read(written))
    }

    @Test
    fun chunkIsHeaderThenData() {
        val expected = bytes(21, 7, 0, 0, 0, 0, 0, 0, 0) + "hello".toByteArray()
        assertArrayEquals(expected, writer.write(Packet.ProfileChunk(7, 0, "hello".toByteArray())))
        val parsed = reader.read(expected) as Packet.ProfileChunk
        assertEquals(7, parsed.transferId)
        assertEquals(0, parsed.offset)
        assertArrayEquals("hello".toByteArray(), parsed.data)
        assertNull(reader.read(expected.copyOf(8)))
    }

    @Test
    fun ackIsFourteenBytes() {
        val expected = bytes(23, 7, 0, 0, 0, 0, 42, 0, 0, 0, 0, 0, 0, 0)
        val ack = Packet.ProfileAck(7, DeviceProtocol.ACK_STORED, 42)
        assertArrayEquals(expected, writer.write(ack))
        assertEquals(ack, reader.read(expected))
        assertNull(reader.read(expected.copyOf(13)))
    }

    @Test
    fun requestIsOneByte() {
        assertArrayEquals(bytes(24, 0), writer.write(Packet.ProfileRequest(0)))
        assertEquals(Packet.ProfileRequest(0), reader.read(bytes(24, 0)))
        assertNull(reader.read(bytes(24)))
    }

    @Test
    fun unknownDataTypesAreStillIgnored() {
        assertNull(reader.read(bytes(25, 1, 2, 3)))
        assertNull(reader.read(bytes(99)))
        assertNull(reader.read(bytes(0xFF, 0, 0)))
    }

    @Test
    fun hostCapabilityFlagsAreRead() {
        // codecMask 3, flags 3 (names + profile sync), as the host sends them.
        val packet = reader.read(bytes(17, 3, 0, 0, 0, 3, 0, 0, 0)) as Packet.Capabilities
        assertEquals(DeviceProtocol.CAP_FLAG_DEVICE_INFO or DeviceProtocol.CAP_FLAG_PROFILE_SYNC, packet.flags)
        // Bit 2 asks the host for HostInfo; bit 3 says positions are relative to the picture.
        assertEquals(0x8, DeviceProtocol.CAP_FLAG_PICTURE_RECT)
        assertEquals(15, DeviceProtocol.CLIENT_CAP_FLAGS)
    }
}
