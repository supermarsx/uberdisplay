package com.supermarsx.uberdisplay.diagnostics

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RedactorTest {
    private fun redact(text: String, names: List<String> = emptyList(), ids: List<String> = emptyList()) =
        Redactor(names, ids).redact(text)

    @Test
    fun ipv4AddressIsReplaced() {
        assertEquals("Connected to <addr-1>", redact("Connected to 192.168.1.20"))
    }

    @Test
    fun portAfterAnAddressIsKept() {
        assertEquals("<addr-1>:1445", redact("192.168.1.20:1445"))
        assertEquals("Listening on port 1445", redact("Listening on port 1445"))
        assertEquals("[<addr-1>]:1445", redact("[fe80::1c2b:3aff:fe4d:5e6f]:1445"))
    }

    @Test
    fun addressAtTheEndOfASentenceIsReplaced() {
        assertEquals("Dial <addr-1>.", redact("Dial 10.0.0.7."))
        assertEquals("Dial <addr-1>.", redact("Dial fe80::1."))
    }

    @Test
    fun sameValueGetsTheSamePlaceholder() {
        assertEquals(
            "<addr-1> then <addr-2> then <addr-1> again",
            redact("192.168.1.20 then 10.0.0.7 then 192.168.1.20 again")
        )
    }

    @Test
    fun placeholdersStayTheSameAcrossCalls() {
        val redactor = Redactor()
        assertEquals("<addr-1>", redactor.redact("192.168.1.20"))
        assertEquals("<addr-2> <addr-1>", redactor.redact("10.0.0.7 192.168.1.20"))
    }

    @Test
    fun loopbackAndUnspecifiedAddressesAreKept() {
        assertEquals("127.0.0.1 and ::1 and 0.0.0.0", redact("127.0.0.1 and ::1 and 0.0.0.0"))
    }

    @Test
    fun versionNumbersAreKept() {
        for (text in listOf("Version: 0.26.1 (build 2601)", "Android: 8.1.0 (API 27)", "Android: 14 (API 34)")) {
            assertEquals(text, redact(text))
        }
    }

    @Test
    fun resolutionsRatesAndCountersAreKept() {
        val text = "2560x1600 at 120 Hz, 59.94 fps, 1234567890123 bytes (1.1 TB), 3840x2160@60"
        assertEquals(text, redact(text))
    }

    @Test
    fun numbersThatAreNotAddressesAreKept() {
        // Five dotted parts, an out-of-range part, and a number glued to a word.
        for (text in listOf("1.2.3.4.5", "300.1.1.1", "v1.2.3.4", "build1.2.3.4")) {
            assertEquals(text, redact(text))
        }
    }

    @Test
    fun ipv6AddressesAreReplaced() {
        assertEquals("<addr-1>", redact("fe80::1c2b:3aff:fe4d:5e6f"))
        assertEquals("<addr-1>", redact("2001:0db8:85a3:0000:0000:8a2e:0370:7334"))
        assertEquals("<addr-1>", redact("2001:db8::1"))
        assertEquals("a <addr-1> b", redact("a fd00::2 b"))
    }

    @Test
    fun ipv6ZoneIsKeptAsTheInterfaceName() {
        assertEquals("<addr-1>%wlan0", redact("fe80::1c2b:3aff:fe4d:5e6f%wlan0"))
    }

    @Test
    fun ipv4MappedIpv6HidesTheAddress() {
        val out = redact("::ffff:192.168.1.20")
        assertFalse(out, out.contains("192"))
        assertFalse(out, out.contains("168.1.20"))
    }

    @Test
    fun sameIpv6InDifferentCaseIsOneValue() {
        assertEquals("<addr-1> <addr-1>", redact("FE80::AB12 fe80::ab12"))
    }

    @Test
    fun timesAreNotAddresses() {
        for (text in listOf("12:30:05", "12:30:05.123 INFO  tcp_handshake version=4", "2026-12-18 09:15:00")) {
            assertEquals(text, redact(text))
        }
        assertFalse(Redactor.isIpv6("12:30:05"))
        assertFalse(Redactor.isIpv6("1:2:3:4:5:6:7"))
        assertFalse(Redactor.isIpv6("1::2::3"))
        assertFalse(Redactor.isIpv6("::"))
        assertFalse(Redactor.isIpv6("12345::1"))
        assertTrue(Redactor.isIpv6("1:2:3:4:5:6:7:8"))
        assertTrue(Redactor.isIpv6("::1"))
        assertTrue(Redactor.isIpv6("fe80::"))
    }

    @Test
    fun codecSummaryLineIsKept() {
        val text = "display_caps now=2560x1600@120 max=2560x1600 maxHz=120 modes=4 dpi=274 hdr=HDR10+HLG " +
            "codecs=[H.264:hw:4096x2304@120,H.265:hw:8192x4320@60,AV1:sw:2048x2048@30]"
        assertEquals(text, redact(text))
    }

    @Test
    fun decoderNamesAreKept() {
        for (text in listOf("c2.qti.avc.decoder (hardware)", "OMX.Exynos.avc.dec", "c2.exynos2100.hevc.decoder", "c2.android.avc.decoder")) {
            assertEquals(text, redact(text))
        }
    }

    @Test
    fun deviceIdOf32HexDigitsIsReplaced() {
        assertEquals("Device id: <id-1>", redact("Device id: 0123456789abcdef0123456789abcdef"))
    }

    @Test
    fun longHexIdsAreReplacedAndShortOnesKept() {
        assertEquals("id <id-1> caps 0x0000001f", redact("id 9f8e7d6c5b4a3210 caps 0x0000001f"))
        assertEquals("<id-1> <id-2> <id-1>", redact("aaaa1111bbbb2222 cccc3333dddd4444 AAAA1111BBBB2222"))
    }

    @Test
    fun uuidAndMacAddressAreReplaced() {
        assertEquals("<id-1>", redact("123e4567-e89b-12d3-a456-426614174000"))
        assertEquals("mac <id-1>", redact("mac 02:00:5e:10:ab:cd"))
    }

    @Test
    fun serialLikeIdsAreReplaced() {
        assertEquals("serial=<id-1>", redact("serial=R58N30ABCDE"))
        // Words in capitals and plain numbers are not serial numbers.
        for (text in listOf("DECODER_STUCK", "LISTENINGNOW", "1234567890", "SM-X910B", "HDR10")) {
            assertEquals(text, redact(text))
        }
    }

    @Test
    fun deviceNameIsReplacedAsAWholeWordOnly() {
        assertEquals(
            "Device name: <name-1>; tablets stay",
            redact("Device name: Tab; tablets stay", names = listOf("Tab"))
        )
        assertEquals("<name-1> and <name-1>", redact("Desk Tablet and desk tablet", names = listOf("Desk Tablet")))
    }

    @Test
    fun blankOrOneLetterNamesAreIgnored() {
        assertEquals("a b c", redact("a b c", names = listOf("", " ", "a")))
    }

    @Test
    fun knownIdIsReplacedWhateverItsShape() {
        assertEquals("id <id-1>", redact("id abc-42", ids = listOf("abc-42")))
    }

    @Test
    fun emptyTextStaysEmpty() {
        assertEquals("", redact(""))
    }
}
