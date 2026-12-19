package com.supermarsx.uberdisplay

import com.supermarsx.uberdisplay.media.DeviceDisplay
import com.supermarsx.uberdisplay.protocol.CodecConstants
import com.supermarsx.uberdisplay.protocol.DeviceProtocol
import com.supermarsx.uberdisplay.protocol.Packet
import com.supermarsx.uberdisplay.protocol.SimplePacketReader
import com.supermarsx.uberdisplay.protocol.SimplePacketWriter
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Wire layout of data type 25 and how the report is made from what the device says. */
class DisplayCapsTest {
    private val writer = SimplePacketWriter()
    private val reader = SimplePacketReader()

    private fun bytes(vararg values: Int) = ByteArray(values.size) { values[it].toByte() }

    private val sample = Packet.DisplayCaps(
        version = 1,
        currentWidth = 2560,
        currentHeight = 1600,
        currentHz = 60,
        maxWidth = 2560,
        maxHeight = 1600,
        maxHz = 120,
        densityDpi = 340,
        hdrMask = DeviceProtocol.HDR_HDR10 or DeviceProtocol.HDR_HLG,
        codecs = listOf(
            Packet.DisplayCodec(CodecConstants.CODEC_ID_H264, true, 4096, 2304, 60),
            Packet.DisplayCodec(CodecConstants.CODEC_ID_AV1, false, 1920, 1080, 30)
        ),
        modes = listOf(Packet.DisplayMode(2560, 1600, 120), Packet.DisplayMode(2560, 1600, 60))
    )

    private val sampleBytes = bytes(
        25, 1,
        0x00, 0x0A, 0x40, 0x06, 60, 0, // current 2560 x 1600 @ 60
        0x00, 0x0A, 0x40, 0x06, 120, 0, // max 2560 x 1600, 120 Hz
        0x54, 0x01, // 340 dpi
        0x03, // HDR10 + HLG
        2,
        1, 1, 0x00, 0x10, 0x00, 0x09, 60, 0, // H.264 hardware 4096 x 2304 @ 60
        3, 0, 0x80, 0x07, 0x38, 0x04, 30, 0, // AV1 software 1920 x 1080 @ 30
        2,
        0x00, 0x0A, 0x40, 0x06, 120, 0,
        0x00, 0x0A, 0x40, 0x06, 60, 0
    )

    @Test
    fun writesTheDocumentedLayout() {
        assertArrayEquals(sampleBytes, writer.write(sample))
    }

    @Test
    fun readsBackWhatItWrote() {
        assertEquals(sample, reader.read(sampleBytes))
        // Bytes of a later version after the known fields are ignored.
        assertEquals(sample, reader.read(sampleBytes + bytes(9, 9, 9)))
    }

    @Test
    fun dropsAPacketShorterThanItsCountsSay() {
        for (length in 1 until sampleBytes.size) {
            assertNull("length $length", reader.read(sampleBytes.copyOf(length)))
        }
    }

    @Test
    fun emptyListsAreValid() {
        val bare = sample.copy(codecs = emptyList(), modes = emptyList())
        val wire = writer.write(bare)
        assertEquals(19, wire.size)
        assertEquals(bare, reader.read(wire))
    }

    @Test
    fun writesAtMostThirtyTwoModesAndClampsToSixteenBits() {
        val many = sample.copy(
            maxWidth = 70_000,
            densityDpi = -5,
            modes = List(40) { Packet.DisplayMode(1000 + it, 500, 60) }
        )
        val back = reader.read(writer.write(many)) as Packet.DisplayCaps
        assertEquals(32, back.modes.size)
        assertEquals(Packet.DisplayMode(1031, 500, 60), back.modes.last())
        assertEquals(0xFFFF, back.maxWidth)
        assertEquals(0, back.densityDpi)
    }

    @Test
    fun maximumsComeFromAllModesNotFromTheCurrentOne() {
        val snapshot = DeviceDisplay.Snapshot(
            current = DeviceDisplay.Mode(1920, 1200, 59.94f),
            modes = DeviceDisplay.sortModes(
                listOf(
                    DeviceDisplay.Mode(1920, 1200, 60f),
                    DeviceDisplay.Mode(2560, 1600, 60f),
                    DeviceDisplay.Mode(1280, 800, 144f),
                    DeviceDisplay.Mode(2560, 1600, 120f),
                    DeviceDisplay.Mode(2560, 1600, 120f)
                )
            ),
            densityDpi = 320,
            hdrMask = 0,
            codecs = emptyList()
        )
        val caps = DeviceDisplay.toCaps(snapshot)
        assertEquals(1920, caps.currentWidth)
        assertEquals(1200, caps.currentHeight)
        assertEquals(60, caps.currentHz)
        // The largest picture and the fastest mode are different modes here.
        assertEquals(2560, caps.maxWidth)
        assertEquals(1600, caps.maxHeight)
        assertEquals(144, caps.maxHz)
        assertEquals(
            listOf(
                Packet.DisplayMode(2560, 1600, 120),
                Packet.DisplayMode(2560, 1600, 60),
                Packet.DisplayMode(1920, 1200, 60),
                Packet.DisplayMode(1280, 800, 144)
            ),
            caps.modes
        )
    }

    @Test
    fun modesThatRoundToTheSameRateAreListedOnce() {
        val modes = DeviceDisplay.wireModes(
            listOf(DeviceDisplay.Mode(1920, 1080, 59.94f), DeviceDisplay.Mode(1920, 1080, 60f))
        )
        assertEquals(listOf(Packet.DisplayMode(1920, 1080, 60)), modes)
    }

    @Test
    fun aDeviceWithoutModesStillReportsItsCurrentOne() {
        val current = DeviceDisplay.Mode(1280, 800, 60f)
        val snapshot = DeviceDisplay.Snapshot(current, listOf(current), 160, 0, emptyList())
        val caps = DeviceDisplay.toCaps(snapshot)
        assertEquals(1280, caps.maxWidth)
        assertEquals(60, caps.maxHz)
        assertEquals(1, caps.modes.size)
    }

    @Test
    fun hdrTypesMapToTheWireBits() {
        // Display.HdrCapabilities: 1 Dolby Vision, 2 HDR10, 3 HLG, 4 HDR10+.
        assertEquals(0, DeviceDisplay.hdrMask(intArrayOf()))
        assertEquals(DeviceProtocol.HDR_HDR10, DeviceDisplay.hdrMask(intArrayOf(2)))
        assertEquals(0x0F, DeviceDisplay.hdrMask(intArrayOf(1, 2, 3, 4, 99)))
        assertEquals(listOf("HDR10", "Dolby Vision"), DeviceDisplay.hdrNames(0x09))
    }

    @Test
    fun refreshRatesAreShownWithoutNoise() {
        assertEquals("120", DeviceDisplay.formatHz(120.00001f))
        assertEquals("59.94", DeviceDisplay.formatHz(59.94f))
    }
}
