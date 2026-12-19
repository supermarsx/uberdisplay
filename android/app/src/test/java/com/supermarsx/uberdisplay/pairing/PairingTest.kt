package com.supermarsx.uberdisplay.pairing

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.io.ByteArrayInputStream
import java.io.File

/** The pairing link, the two lines of the exchange, and the HMACs both sides must agree on. */
class PairingTest {
    companion object {
        const val NOW = 1_800_000_000L
        const val DEVICE_ID = "00112233445566778899aabbccddeeff"
        const val HOST_ID = "ffeeddccbbaa99887766554433221100"
        val TOKEN = ByteArray(16) { it.toByte() }
        val NONCE = ByteArray(16) { (0x10 + it).toByte() }
        const val TOKEN_TEXT = "AAECAwQFBgcICQoLDA0ODw"

        // Fixed vectors shared with the host implementation (worked out separately from this code).
        const val DEVICE_PROOF = "feX75dghaaH5691hwXs8fNuRosnZyaSkL3H0XChkW_Y"
        const val DEVICE_PROOF_HEX = "7de5fbe5d82169a1f9ebdd61c17b3c7cdb91a2c9d9c9a4a42f71f45c28645bf6"
        const val HOST_PROOF = "1mU1l8NzLQ4i2SPsZsXmCFUzf5ZUHaasXpmApsEb86s"
        const val HOST_PROOF_HEX = "d6653597c3732d0e22d923ec66c5e60855337f96541da6ac5e9980a6c11bf3ab"
        const val PAIR_KEY = "cV0nyRUyuwNt9zKe8K6wzw-1p2ghOGL0Mk_xSI6YegQ"
        const val PAIR_KEY_HEX = "715d27c91532bb036df7329ef0aeb0cf0fb5a768213862f4324ff1488e987a04"

        fun link(
            v: String? = "1",
            h: String? = HOST_ID,
            n: String? = "Studio%20PC",
            a: String? = "192.168.1.20:47111",
            t: String? = TOKEN_TEXT,
            e: String? = (NOW + 120).toString(),
            prefix: String = "uberdisplay://pair?"
        ): String = prefix + listOfNotNull(
            v?.let { "v=$it" }, h?.let { "h=$it" }, n?.let { "n=$it" },
            a?.let { "a=$it" }, t?.let { "t=$it" }, e?.let { "e=$it" }
        ).joinToString("&")

        fun parsed(text: String?, now: Long = NOW): PairingCode =
            when (val result = PairingCode.parse(text, now)) {
                is PairingCode.Parsed.Ok -> result.code
                is PairingCode.Parsed.Failed -> throw AssertionError("refused: ${result.error}")
            }

        fun refusal(text: String?, now: Long = NOW): PairingError =
            when (val result = PairingCode.parse(text, now)) {
                is PairingCode.Parsed.Ok -> throw AssertionError("accepted")
                is PairingCode.Parsed.Failed -> result.error
            }

        fun hex(bytes: ByteArray) = bytes.joinToString("") { "%02x".format(it.toInt() and 0xFF) }

        fun identity(name: String = "Desk tablet") = DeviceIdentity(
            deviceId = DEVICE_ID, name = name, model = "SM-X710", appVersion = "0.26.1",
            port = 1445, addresses = listOf("192.168.1.42", "10.0.0.7")
        )

        fun acceptLine(
            hostId: String = HOST_ID,
            proof: String = HOST_PROOF,
            name: String = "Studio PC"
        ) = "{\"ok\":true,\"hostId\":\"$hostId\",\"hostName\":\"$name\",\"proof\":\"$proof\"}"
    }

    // region base64url

    @Test
    fun base64UrlRoundTripsEveryLength() {
        for (length in 0..40) {
            val bytes = ByteArray(length) { (it * 37 + 251).toByte() }
            val text = Base64Url.encode(bytes)
            assertFalse(text.contains('=') || text.contains('+') || text.contains('/'))
            assertArrayEquals(bytes, Base64Url.decode(text))
        }
        assertEquals(TOKEN_TEXT, Base64Url.encode(TOKEN))
        assertEquals("-_-_", Base64Url.encode(byteArrayOf(0xFB.toByte(), 0xFF.toByte(), 0xBF.toByte())))
    }

    @Test
    fun base64UrlRefusesPaddingOtherAlphabetsAndLooseBits() {
        assertNull(Base64Url.decode("AAECAwQFBgcICQoLDA0ODw=="))
        assertNull(Base64Url.decode("+/+/"))
        assertNull(Base64Url.decode("AAEC AwQF"))
        assertNull(Base64Url.decode("A"))
        // The last character carries four bits that no whole byte uses.
        assertNull(Base64Url.decode("AAECAwQFBgcICQoLDA0ODx"))
        assertArrayEquals(ByteArray(0), Base64Url.decode(""))
    }

    // endregion

    // region link

    @Test
    fun parsesAFullLink() {
        val code = parsed(link())
        assertEquals(HOST_ID, code.hostId)
        assertEquals("Studio PC", code.hostName)
        assertEquals(listOf(PairingCode.Endpoint("192.168.1.20", 47111)), code.addresses)
        assertArrayEquals(TOKEN, code.token)
        assertEquals(NOW + 120, code.expiresAtSec)
    }

    @Test
    fun toleratesSurroundingSpaceUnknownFieldsAndFieldOrder() {
        val code = parsed("  \n" + link() + "&x=later \n")
        assertEquals(HOST_ID, code.hostId)
        val shuffled = "uberdisplay://pair?e=${NOW + 5}&t=$TOKEN_TEXT&a=10.0.0.2:9&n=&h=$HOST_ID&v=1"
        assertEquals("", parsed(shuffled).hostName)
        assertEquals(HOST_ID, parsed(link(prefix = "UberDisplay://pair?")).hostId)
    }

    @Test
    fun percentEncodedNamesDecodeAsUtf8() {
        assertEquals("Ana's PC & more", parsed(link(n = "Ana%27s%20PC%20%26%20more")).hostName)
        assertEquals("Büro – 東京", parsed(link(n = "B%C3%BCro%20%E2%80%93%20%E6%9D%B1%E4%BA%AC")).hostName)
        // A plus sign is a plus sign, not a space.
        assertEquals("A+B", parsed(link(n = "A+B")).hostName)
        // Control characters never reach the screen, and long names are cut.
        assertEquals("ab", parsed(link(n = "a%0A%1Bb")).hostName)
        assertEquals(64, parsed(link(n = "x".repeat(300))).hostName.length)
    }

    @Test
    fun badPercentEncodingIsRefused() {
        assertEquals(PairingError.MALFORMED, refusal(link(n = "bad%")))
        assertEquals(PairingError.MALFORMED, refusal(link(n = "bad%2")))
        assertEquals(PairingError.MALFORMED, refusal(link(n = "bad%zz")))
        assertEquals(PairingError.MALFORMED, refusal(link(n = "%FF%FE")))
    }

    @Test
    fun severalAddressesKeepTheirOrder() {
        val code = parsed(link(a = "192.168.1.20:47111,10.8.0.1:47111,[fe80::1c2d:3eff:fe4f:5a6b]:47112"))
        assertEquals(
            listOf(
                PairingCode.Endpoint("192.168.1.20", 47111),
                PairingCode.Endpoint("10.8.0.1", 47111),
                PairingCode.Endpoint("fe80::1c2d:3eff:fe4f:5a6b", 47112)
            ),
            code.addresses
        )
    }

    @Test
    fun ipv6NeedsBracketsAndMayBePercentEncoded() {
        assertEquals(
            listOf(PairingCode.Endpoint("2001:db8::1", 5000)),
            parsed(link(a = "[2001:db8::1]:5000")).addresses
        )
        assertEquals(
            listOf(PairingCode.Endpoint("::1", 5000), PairingCode.Endpoint("fe80::1%wlan0", 6000)),
            parsed(link(a = "%5B%3A%3A1%5D%3A5000%2C%5Bfe80%3A%3A1%25wlan0%5D:6000")).addresses
        )
        assertEquals(PairingError.MALFORMED, refusal(link(a = "2001:db8::1:5000")))
        assertEquals(PairingError.MALFORMED, refusal(link(a = "[2001:db8::1]")))
        assertEquals(PairingError.MALFORMED, refusal(link(a = "[2001:db8::1]5000")))
        assertEquals(PairingError.MALFORMED, refusal(link(a = "[192.168.1.20]:5000")))
        assertEquals(PairingError.MALFORMED, refusal(link(a = "[example.com]:5000")))
    }

    @Test
    fun badAddressesAreRefused() {
        for (bad in listOf(
            "", "192.168.1.20", "192.168.1.20:", "192.168.1.20:0", "192.168.1.20:65536",
            "192.168.1.20:-1", "192.168.1.20:12x", "192.168.1.300:5000", "pc.local:5000",
            "192.168.1.20:5000,", ",192.168.1.20:5000", "192.168.1.20:5000,nope",
            "%20192.168.1.20:5000", List(9) { "10.0.0.$it:5000" }.joinToString(",")
        )) {
            assertEquals("address '$bad'", PairingError.MALFORMED, refusal(link(a = bad)))
        }
        assertEquals(PairingError.MALFORMED, refusal(link(a = null)))
    }

    @Test
    fun wrongSchemeOrPathIsNotAPairingCode() {
        for (text in listOf(
            null, "", "hello", "https://example.com/pair?v=1", "uberdisplay://connect?v=1",
            "uberdisplay://pairing?v=1", "uberdisplay:pair?v=1", "x" + link(),
            link() + "&pad=" + "x".repeat(3000)
        )) {
            assertEquals("text '${text?.take(40)}'", PairingError.NOT_A_CODE, refusal(text))
        }
    }

    @Test
    fun otherVersionsAreToldApart() {
        assertEquals(PairingError.CODE_VERSION, refusal(link(v = "2")))
        // Checked before anything else: a later version may not have today's fields.
        assertEquals(PairingError.CODE_VERSION, refusal("uberdisplay://pair?v=3&k=whatever"))
        assertEquals(PairingError.MALFORMED, refusal(link(v = null)))
        assertEquals(PairingError.MALFORMED, refusal(link(v = "")))
        assertEquals(PairingError.MALFORMED, refusal(link(v = "one")))
        assertEquals(PairingError.MALFORMED, refusal("uberdisplay://pair"))
    }

    @Test
    fun missingOrRepeatedFieldsAreRefused() {
        assertEquals(PairingError.MALFORMED, refusal(link(h = null)))
        assertEquals(PairingError.MALFORMED, refusal(link(n = null)))
        assertEquals(PairingError.MALFORMED, refusal(link(t = null)))
        assertEquals(PairingError.MALFORMED, refusal(link(e = null)))
        assertEquals(PairingError.MALFORMED, refusal(link() + "&h=" + DEVICE_ID))
    }

    @Test
    fun badHostIdsAreRefused() {
        for (bad in listOf(
            "", "ffee", HOST_ID.dropLast(1), HOST_ID + "0", HOST_ID.replace('f', 'g'),
            HOST_ID.dropLast(2) + "%20"
        )) {
            assertEquals("host id '$bad'", PairingError.MALFORMED, refusal(link(h = bad)))
        }
        // Capitals are hex too; the text is kept as written because the proofs are made over it.
        assertEquals(HOST_ID.uppercase(), parsed(link(h = HOST_ID.uppercase())).hostId)
    }

    @Test
    fun badTokensAreRefused() {
        for (bad in listOf(
            "", "AAEC", "$TOKEN_TEXT==", TOKEN_TEXT.dropLast(1), TOKEN_TEXT + "AA",
            "AAECAwQFBgcICQoLDA0O/w", "AAECAwQFBgcICQoLDA0O+w", "AAECAwQFBgcICQoLDA0OD!",
            "AAECAwQFBgcICQoLDA0ODx"
        )) {
            assertEquals("token '$bad'", PairingError.MALFORMED, refusal(link(t = bad)))
        }
    }

    @Test
    fun expiryInThePastIsRefusedLocally() {
        assertEquals(PairingError.EXPIRED, refusal(link(e = (NOW - 1).toString())))
        assertEquals(PairingError.EXPIRED, refusal(link(e = NOW.toString())))
        assertEquals(PairingError.EXPIRED, refusal(link(e = "0")))
        assertEquals(NOW + 1, parsed(link(e = (NOW + 1).toString())).expiresAtSec)
        for (bad in listOf("", "soon", "-5", "1.5e9", "1800000120s", "9".repeat(13))) {
            assertEquals("expiry '$bad'", PairingError.MALFORMED, refusal(link(e = bad)))
        }
    }

    // endregion

    // region HMACs

    @Test
    fun hmacsMatchTheSharedVectors() {
        val deviceProof = PairingCrypto.deviceProof(TOKEN, NONCE, DEVICE_ID)
        val hostProof = PairingCrypto.hostProof(TOKEN, NONCE, HOST_ID)
        val pairKey = PairingCrypto.pairKey(TOKEN, HOST_ID, DEVICE_ID)
        println("PAIRING VECTOR device proof  " + Base64Url.encode(deviceProof) + "  " + hex(deviceProof))
        println("PAIRING VECTOR host proof    " + Base64Url.encode(hostProof) + "  " + hex(hostProof))
        println("PAIRING VECTOR pair key      " + Base64Url.encode(pairKey) + "  " + hex(pairKey))
        assertEquals(DEVICE_PROOF, Base64Url.encode(deviceProof))
        assertEquals(DEVICE_PROOF_HEX, hex(deviceProof))
        assertEquals(HOST_PROOF, Base64Url.encode(hostProof))
        assertEquals(HOST_PROOF_HEX, hex(hostProof))
        assertEquals(PAIR_KEY, Base64Url.encode(pairKey))
        assertEquals(PAIR_KEY_HEX, hex(pairKey))
    }

    @Test
    fun theThreeHmacsDifferAndDependOnEveryInput() {
        val base = PairingCrypto.deviceProof(TOKEN, NONCE, DEVICE_ID)
        assertEquals(32, base.size)
        assertFalse(base.contentEquals(PairingCrypto.hostProof(TOKEN, NONCE, DEVICE_ID)))
        assertFalse(base.contentEquals(PairingCrypto.deviceProof(NONCE, NONCE, DEVICE_ID)))
        assertFalse(base.contentEquals(PairingCrypto.deviceProof(TOKEN, TOKEN, DEVICE_ID)))
        assertFalse(base.contentEquals(PairingCrypto.deviceProof(TOKEN, NONCE, HOST_ID)))
        assertFalse(
            PairingCrypto.pairKey(TOKEN, HOST_ID, DEVICE_ID)
                .contentEquals(PairingCrypto.pairKey(TOKEN, DEVICE_ID, HOST_ID))
        )
    }

    // endregion

    // region request line

    @Test
    fun requestLineIsOneJsonLineWithTheProofAndWithoutTheToken() {
        val line = PairingWire.request(identity(), NONCE, TOKEN)
        assertEquals(
            "{\"v\":1,\"deviceId\":\"$DEVICE_ID\",\"name\":\"Desk tablet\",\"model\":\"SM-X710\"," +
                "\"appVersion\":\"0.26.1\",\"port\":1445,\"addresses\":[\"192.168.1.42\",\"10.0.0.7\"]," +
                "\"nonce\":\"EBESExQVFhcYGRobHB0eHw\",\"proof\":\"$DEVICE_PROOF\"}\n",
            line
        )
        assertFalse(line.contains(TOKEN_TEXT))
        assertFalse(line.contains(hex(TOKEN)))
    }

    @Test
    fun requestLineEscapesNamesAndStaysOneLine() {
        val name = "Ana's \"desk\"\n\\ tab\u0001 東京"
        val line = PairingWire.request(identity(name = name), NONCE, TOKEN)
        assertEquals(1, line.count { it == '\n' })
        assertTrue(line.endsWith("}\n"))
        val fields = PairingJson.parseObject(line.trim())!!
        assertEquals(name, fields["name"])
        assertEquals(1.0, fields["v"])
        assertEquals(1445.0, fields["port"])
        assertEquals(listOf("192.168.1.42", "10.0.0.7"), fields["addresses"])
    }

    @Test
    fun requestLineStaysUnderTheCapWhateverTheNames() {
        val huge = DeviceIdentity(
            deviceId = DEVICE_ID, name = "\u0001".repeat(5000), model = "東".repeat(5000),
            appVersion = "9".repeat(5000), port = 65535, addresses = List(200) { "192.168.100.$it" }
        )
        val line = PairingWire.request(huge, NONCE, TOKEN)
        assertTrue(line.toByteArray(Charsets.UTF_8).size <= PairingWire.MAX_LINE_BYTES)
        assertEquals(8, (PairingJson.parseObject(line.trim())!!["addresses"] as List<*>).size)
        val empty = DeviceIdentity(DEVICE_ID, "", "", "", 1445, emptyList())
        assertTrue(PairingWire.request(empty, NONCE, TOKEN).contains("\"addresses\":[]"))
    }

    // endregion

    // region reply

    private fun reply(line: String, hostId: String = HOST_ID): PairingWire.Reply =
        PairingWire.parseReply(line, parsed(link(h = hostId)), NONCE)

    private fun refused(line: String): PairingError =
        (reply(line) as PairingWire.Reply.Refused).error

    @Test
    fun acceptsAReplyWithTheRightProof() {
        val accepted = reply(acceptLine()) as PairingWire.Reply.Accepted
        assertEquals("Studio PC", accepted.hostName)
        // Extra members and spacing do not matter; a missing name falls back to the code's.
        val spaced = " { \"extra\" : [1, {\"a\": null}], \"proof\" : \"$HOST_PROOF\" , \"ok\" : true, " +
            "\"hostId\":\"$HOST_ID\" } "
        assertEquals("Studio PC", (reply(spaced) as PairingWire.Reply.Accepted).hostName)
        val escaped = acceptLine(name = "B\\u00fcro \\\"PC\\\"\\n")
        assertEquals("Büro \"PC\"", (reply(escaped) as PairingWire.Reply.Accepted).hostName)
    }

    @Test
    fun hostProofMustMatchTokenNonceAndHostId() {
        // Right shape, wrong content.
        val otherNonce = Base64Url.encode(PairingCrypto.hostProof(TOKEN, TOKEN, HOST_ID))
        val otherToken = Base64Url.encode(PairingCrypto.hostProof(NONCE, NONCE, HOST_ID))
        val flipped = HOST_PROOF.dropLast(2) + "AA"
        for (proof in listOf(otherNonce, otherToken, DEVICE_PROOF, flipped, HOST_PROOF.dropLast(3), "", "AAAA")) {
            assertEquals("proof '$proof'", PairingError.HOST_UNVERIFIED, refused(acceptLine(proof = proof)))
        }
        // A reply naming another host, even with a proof that host could make.
        val other = DEVICE_ID
        val otherProof = Base64Url.encode(PairingCrypto.hostProof(TOKEN, NONCE, other))
        assertEquals(PairingError.HOST_UNVERIFIED, refused(acceptLine(hostId = other, proof = otherProof)))
        assertEquals(PairingError.HOST_UNVERIFIED, refused(acceptLine(hostId = other)))
        assertEquals(PairingError.HOST_UNVERIFIED, refused(acceptLine(hostId = HOST_ID.uppercase())))
        // The proof is made over the id exactly as the code wrote it.
        val upper = HOST_ID.uppercase()
        val upperProof = Base64Url.encode(PairingCrypto.hostProof(TOKEN, NONCE, upper))
        assertTrue(reply(acceptLine(hostId = upper, proof = upperProof), hostId = upper) is PairingWire.Reply.Accepted)
    }

    @Test
    fun refusalsMapToTheirReasons() {
        assertEquals(PairingError.HOST_EXPIRED, refused("{\"ok\":false,\"reason\":\"expired\"}"))
        assertEquals(PairingError.HOST_BAD_PROOF, refused("{\"ok\":false,\"reason\":\"badProof\"}"))
        assertEquals(PairingError.HOST_USED, refused("{\"ok\":false,\"reason\":\"used\"}"))
        assertEquals(PairingError.HOST_BUSY, refused("{\"ok\":false,\"reason\":\"busy\"}"))
        assertEquals(PairingError.HOST_VERSION, refused("{\"ok\":false,\"reason\":\"version\"}"))
        assertEquals(PairingError.HOST_REFUSED, refused("{\"ok\":false,\"reason\":\"other\"}"))
        assertEquals(PairingError.HOST_REFUSED, refused("{\"ok\":false}"))
        // A refusal wins over anything else in the line.
        assertEquals(
            PairingError.HOST_USED,
            refused("{\"ok\":false,\"reason\":\"used\",\"hostId\":\"$HOST_ID\",\"proof\":\"$HOST_PROOF\"}")
        )
    }

    @Test
    fun malformedRepliesAreRefused() {
        for (line in listOf(
            "", " ", "ok", "true", "[]", "null", "{", "{}", "{\"ok\":\"true\"}", "{\"ok\":1}",
            "{\"ok\":true}", "{\"ok\":true,\"hostId\":\"$HOST_ID\"}",
            "{\"ok\":true,\"proof\":\"$HOST_PROOF\"}",
            "{\"ok\":true,\"hostId\":7,\"proof\":\"$HOST_PROOF\"}",
            "{\"ok\":true,\"hostId\":\"$HOST_ID\",\"proof\":\"not base64!\"}",
            "{\"ok\":true,\"hostId\":\"$HOST_ID\",\"proof\":\"$HOST_PROOF==\"}",
            acceptLine() + "x", acceptLine().dropLast(1), acceptLine() + acceptLine(),
            "{\"ok\":true,\"hostId\":\"$HOST_ID\",\"proof\":\"$HOST_PROOF\",}",
            "{'ok':true}", "{\"ok\":tru}", "{\"a\":\"\\x\"}", "{\"a\":\"\\u12\"}",
            "[".repeat(2000), "{\"a\":".repeat(50) + "1" + "}".repeat(50)
        )) {
            assertEquals("line '${line.take(40)}'", PairingError.BAD_REPLY, refused(line))
        }
    }

    @Test
    fun readLineStopsAtTheNewlineAndCapsTheLength() {
        fun read(text: String, max: Int = PairingWire.MAX_LINE_BYTES) =
            PairingWire.readLine(ByteArrayInputStream(text.toByteArray(Charsets.UTF_8)), max)
        assertEquals("{\"ok\":false}", read("{\"ok\":false}\nignored"))
        assertEquals("{\"ok\":false}", read("{\"ok\":false}\r\n"))
        assertEquals("cut short", read("cut short"))
        assertEquals("", read("\n"))
        assertNull(read(""))
        assertEquals("東京", read("東京\n"))
        // Exactly the cap is fine, one byte more is not, with or without a newline in sight.
        assertEquals(4096, read("x".repeat(4096) + "\n")!!.length)
        assertEquals(4096, read("x".repeat(4096))!!.length)
        for (text in listOf("x".repeat(4097) + "\n", "x".repeat(100_000))) {
            try {
                read(text)
                fail("expected the line to be refused")
            } catch (_: PairingWire.LineTooLong) {
            }
        }
    }

    // endregion

    // region key store

    @Test
    fun keyStoreKeepsOneKeyPerHost() {
        val folder = File(System.getProperty("java.io.tmpdir"), "ud-pair-" + System.nanoTime())
        try {
            val file = File(folder, "pair_keys")
            val store = PairKeyStore(file)
            assertNull(store.get(HOST_ID))
            val key = PairingCrypto.pairKey(TOKEN, HOST_ID, DEVICE_ID)
            assertTrue(store.put(HOST_ID, key))
            assertTrue(store.put(DEVICE_ID, NONCE))
            assertTrue(store.put(DEVICE_ID, TOKEN))

            val reopened = PairKeyStore(file)
            assertArrayEquals(key, reopened.get(HOST_ID))
            assertArrayEquals(key, reopened.get(HOST_ID.uppercase()))
            assertArrayEquals(TOKEN, reopened.get(DEVICE_ID))
            assertEquals(setOf(HOST_ID, DEVICE_ID), reopened.hostIds())

            assertTrue(reopened.remove(HOST_ID))
            assertTrue(reopened.remove(HOST_ID))
            assertFalse(PairKeyStore(file).has(HOST_ID))
            assertTrue(PairKeyStore(file).has(DEVICE_ID))

            // Lines that do not fit are skipped, not fatal.
            file.writeText("junk\n$HOST_ID\tzz\n$HOST_ID\t0a0b\n\n")
            assertArrayEquals(byteArrayOf(10, 11), PairKeyStore(file).get(HOST_ID))
        } finally {
            folder.deleteRecursively()
        }
    }

    // endregion
}
