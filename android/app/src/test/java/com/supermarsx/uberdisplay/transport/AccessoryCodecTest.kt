package com.supermarsx.uberdisplay.transport

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.ByteArrayInputStream
import java.net.ProtocolException

/** The session start of the direct USB link, and finding it again in a stream gone wrong. */
class AccessoryCodecTest {
    private val nonce = ByteArray(16) { (0xA0 + it).toByte() }
    private val start = "UDAC".toByteArray() + byteArrayOf(1) + nonce
    private val hello = Wire.HELLO.toByteArray()

    private fun opening(bytes: ByteArray) = AccessoryCodec.Opening(ByteArrayInputStream(bytes))

    @Test
    fun answersWithUdakAndTheSameNonce() {
        assertArrayEquals("UDAK".toByteArray() + nonce, AccessoryCodec.reply(nonce))
    }

    @Test
    fun findsAStartAtTheVeryBeginning() {
        val opening = opening(start + hello)
        assertArrayEquals(nonce, opening.awaitStart())
        assertArrayEquals(hello, opening.readHello())
    }

    @Test
    fun skipsStaleLeadingBytes() {
        // The tail of a video chunk from a host that went away, then a new start.
        val stale = ByteArray(5000) { (it * 31).toByte() }
        val opening = opening(stale + start + hello)
        assertArrayEquals(nonce, opening.awaitStart())
        assertArrayEquals(hello, opening.readHello())
    }

    @Test
    fun aPartialMagicBeforeTheRealOneDoesNotHideIt() {
        for (prefix in listOf("U", "UD", "UDA", "UDAC", "UDUDA", "UUU", "UDAK")) {
            val opening = opening(prefix.toByteArray() + start + hello)
            assertArrayEquals(prefix, nonce, opening.awaitStart())
        }
    }

    @Test
    fun anotherVersionIsNotAStart() {
        val other = "UDAC".toByteArray() + byteArrayOf(2) + nonce
        val opening = opening(other + start)
        assertArrayEquals(nonce, opening.awaitStart())
        assertNull(opening.awaitStart())
    }

    @Test
    fun endOfStreamBeforeAStartIsNull() {
        assertNull(opening("UDAC".toByteArray() + byteArrayOf(1, 2, 3)).awaitStart())
        assertNull(opening(ByteArray(0)).awaitStart())
    }

    @Test
    fun aStartThatIsNotFollowedByTheHelloIsSearchedAgain() {
        // Stale bytes that happen to look like a start, and the real start right behind
        // them, inside what was read as the hello.
        val fake = "UDAC".toByteArray() + byteArrayOf(1) + ByteArray(16) { 9 }
        val opening = opening(fake + byteArrayOf(4, 5) + start + hello)
        assertArrayEquals(ByteArray(16) { 9 }, opening.awaitStart())
        assertNull(opening.readHello())
        assertArrayEquals(nonce, opening.awaitStart())
        assertArrayEquals(hello, opening.readHello())
        assertEquals(0, opening.takeReplay().size)
    }

    @Test
    fun onlyTheRealHelloLineCounts() {
        assertTrue(AccessoryCodec.isHello(hello))
        assertFalse(AccessoryCodec.isHello("KELOCUBE_MIRR_00X\u0000".toByteArray()))
        assertFalse(AccessoryCodec.isHello("HELLOCUBE_MIRR_04\u0000".toByteArray()))
        assertFalse(AccessoryCodec.isHello("KELOCUBE_MIRR_0044".toByteArray()))
    }

    @Test
    fun scannerCanBeFedAcrossAnyBoundary() {
        val scanner = AccessoryCodec.StartScanner()
        var found: ByteArray? = null
        for (byte in byteArrayOf(1, 2, 3) + start) {
            scanner.feed(byte.toInt() and 0xFF)?.let { found = it }
        }
        assertArrayEquals(nonce, found)
    }

    @Test
    fun controlChunksAreTakenOutOfTheStream() {
        assertArrayEquals(
            byteArrayOf(0xFF.toByte(), 1, 0, 1),
            AccessoryCodec.controlChunk(AccessoryCodec.CONTROL_HEARTBEAT)
        )
        val control = AccessoryCodec.SessionControl()
        assertFalse(control.consume(0, byteArrayOf(1), 0, 1))
        assertTrue(control.consume(0xFF, byteArrayOf(1), 0, 1))
        assertEquals(1, control.heartbeats)
        // A code of a later version is read and ignored.
        assertTrue(control.consume(0xFF, byteArrayOf(77), 0, 1))
        try {
            control.consume(0xFF, byteArrayOf(2), 0, 1)
            fail("a goodbye ends the session")
        } catch (_: HostSession.HostBye) {
        }
        assertTrue(control.byeReceived)
    }

    @Test
    fun anUnknownStreamMeansTheFramingIsLost() {
        val control = AccessoryCodec.SessionControl()
        control.check(0, 10)
        control.check(1, 10)
        control.check(0xFF, 1)
        try {
            control.check('U'.code, 0x4144)
            fail("stream 0x55 is not a stream")
        } catch (_: ProtocolException) {
        }
    }
}
