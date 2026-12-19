package com.supermarsx.uberdisplay.pairing

import com.supermarsx.uberdisplay.pairing.PairingTest.Companion.DEVICE_ID
import com.supermarsx.uberdisplay.pairing.PairingTest.Companion.HOST_ID
import com.supermarsx.uberdisplay.pairing.PairingTest.Companion.NONCE
import com.supermarsx.uberdisplay.pairing.PairingTest.Companion.NOW
import com.supermarsx.uberdisplay.pairing.PairingTest.Companion.PAIR_KEY
import com.supermarsx.uberdisplay.pairing.PairingTest.Companion.TOKEN
import com.supermarsx.uberdisplay.pairing.PairingTest.Companion.TOKEN_TEXT
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

/** The whole exchange against a stand-in for the PC on a local socket. */
class PairingClientTest {
    /**
     * Accepts connections on loopback, reads one line, and answers with what [answer] makes of
     * it (null: say nothing and hold the connection open until the test ends).
     */
    private class FakeHost(private val answer: (Map<String, Any?>) -> ByteArray?) {
        private val server = ServerSocket(0, 4, InetAddress.getByName("127.0.0.1"))
        private val open = CopyOnWriteArrayList<Socket>()
        val port: Int get() = server.localPort
        val requests = CopyOnWriteArrayList<String>()
        val received = CountDownLatch(1)

        init {
            Thread {
                try {
                    while (true) {
                        val socket = server.accept()
                        open.add(socket)
                        try {
                            val line = PairingWire.readLine(socket.getInputStream()) ?: continue
                            requests.add(line)
                            received.countDown()
                            val reply = answer(PairingJson.parseObject(line).orEmpty())
                            if (reply != null) {
                                socket.getOutputStream().write(reply)
                                socket.getOutputStream().flush()
                                socket.close()
                            }
                        } catch (_: IOException) {
                            // The device hung up first; wait for the next one.
                        }
                    }
                } catch (_: IOException) {
                }
            }.apply { isDaemon = true }.start()
        }

        fun close() {
            server.close()
            open.forEach { it.close() }
        }
    }

    private val hosts = ArrayList<FakeHost>()

    @After
    fun closeHosts() = hosts.forEach { it.close() }

    private fun host(answer: (Map<String, Any?>) -> ByteArray?) = FakeHost(answer).also { hosts.add(it) }

    /** A PC that follows the protocol: checks the device's proof, then proves itself. */
    private fun honest(request: Map<String, Any?>): ByteArray {
        val nonce = Base64Url.decode(request["nonce"] as String)!!
        val deviceId = request["deviceId"] as String
        val proof = Base64Url.decode(request["proof"] as String)!!
        if (!PairingCrypto.same(proof, PairingCrypto.deviceProof(TOKEN, nonce, deviceId))) {
            return "{\"ok\":false,\"reason\":\"badProof\"}\n".toByteArray()
        }
        val mine = Base64Url.encode(PairingCrypto.hostProof(TOKEN, nonce, HOST_ID))
        return "{\"ok\":true,\"hostId\":\"$HOST_ID\",\"hostName\":\"Studio PC\",\"proof\":\"$mine\"}\n".toByteArray()
    }

    private fun code(vararg ports: Int, token: String = TOKEN_TEXT, expires: Long = NOW + 120): PairingCode =
        PairingTest.parsed(
            PairingTest.link(a = ports.joinToString(",") { "127.0.0.1:$it" }, t = token, e = expires.toString())
        )

    private fun client(timeoutMs: Int = 2_000, now: Long = NOW) =
        PairingClient(nowSec = { now }, newNonce = { NONCE.copyOf() }, timeoutMs = timeoutMs)

    private fun error(outcome: PairingClient.Outcome): PairingError =
        (outcome as PairingClient.Outcome.Failed).error

    /** A port nothing listens on. */
    private fun deadPort(): Int = ServerSocket(0, 1, InetAddress.getByName("127.0.0.1")).use { it.localPort }

    @Test
    fun pairsWithAnHonestHost() {
        val pc = host(::honest)
        val outcome = client().pair(code(pc.port), PairingTest.identity()) as PairingClient.Outcome.Paired
        assertEquals(HOST_ID, outcome.hostId)
        assertEquals("Studio PC", outcome.hostName)
        assertEquals("127.0.0.1", outcome.address)
        assertEquals(PAIR_KEY, Base64Url.encode(outcome.pairKey))

        assertEquals(1, pc.requests.size)
        val request = PairingJson.parseObject(pc.requests[0])!!
        assertEquals(DEVICE_ID, request["deviceId"])
        assertEquals(1445.0, request["port"])
        assertEquals(PairingTest.DEVICE_PROOF, request["proof"])
        assertFalse(pc.requests[0].contains(TOKEN_TEXT))
    }

    @Test
    fun usesAFreshRandomNonceEachTime() {
        val pc = host(::honest)
        val real = PairingClient(nowSec = { NOW }, timeoutMs = 2_000)
        assertTrue(real.pair(code(pc.port), PairingTest.identity()) is PairingClient.Outcome.Paired)
        assertTrue(real.pair(code(pc.port), PairingTest.identity()) is PairingClient.Outcome.Paired)
        val nonces = pc.requests.map { PairingJson.parseObject(it)!!["nonce"] as String }
        assertEquals(2, nonces.toSet().size)
        assertTrue(nonces.all { Base64Url.decode(it)?.size == 16 })
    }

    @Test
    fun skipsAddressesThatDoNotAnswer() {
        val pc = host(::honest)
        val outcome = client().pair(code(deadPort(), pc.port), PairingTest.identity())
        assertTrue(outcome is PairingClient.Outcome.Paired)
    }

    @Test
    fun staysWithTheFirstAddressThatAccepts() {
        val first = host { "{\"ok\":false,\"reason\":\"busy\"}\n".toByteArray() }
        val second = host(::honest)
        assertEquals(
            PairingError.HOST_BUSY,
            error(client().pair(code(first.port, second.port), PairingTest.identity()))
        )
        assertTrue(second.requests.isEmpty())
    }

    @Test
    fun reportsWhenNoAddressIsReachable() {
        assertEquals(
            PairingError.UNREACHABLE,
            error(client().pair(code(deadPort(), deadPort()), PairingTest.identity()))
        )
    }

    @Test
    fun refusesAnExpiredCodeWithoutConnecting() {
        val pc = host(::honest)
        val stale = code(pc.port, expires = NOW + 10)
        assertEquals(PairingError.EXPIRED, error(client(now = NOW + 10).pair(stale, PairingTest.identity())))
        assertTrue(pc.requests.isEmpty())
    }

    @Test
    fun aCodeWithAnotherTokenIsTurnedDownByTheHost() {
        // The PC here holds TOKEN; the code scanned carries a different one.
        val pc = host(::honest)
        val other = Base64Url.encode(ByteArray(16) { 0x55 })
        assertEquals(
            PairingError.HOST_BAD_PROOF,
            error(client().pair(code(pc.port, token = other), PairingTest.identity()))
        )
    }

    @Test
    fun aHostThatCannotProveItselfIsNotTrusted() {
        // Answers "ok" with a proof made from a token it guessed.
        val impostor = host { request ->
            val nonce = Base64Url.decode(request["nonce"] as String)!!
            val forged = Base64Url.encode(PairingCrypto.hostProof(ByteArray(16), nonce, HOST_ID))
            "{\"ok\":true,\"hostId\":\"$HOST_ID\",\"hostName\":\"Studio PC\",\"proof\":\"$forged\"}\n".toByteArray()
        }
        assertEquals(
            PairingError.HOST_UNVERIFIED,
            error(client().pair(code(impostor.port), PairingTest.identity()))
        )

        // Replays a proof that was right for an earlier nonce.
        val replay = host {
            val old = Base64Url.encode(PairingCrypto.hostProof(TOKEN, TOKEN, HOST_ID))
            "{\"ok\":true,\"hostId\":\"$HOST_ID\",\"proof\":\"$old\"}\n".toByteArray()
        }
        assertEquals(
            PairingError.HOST_UNVERIFIED,
            error(client().pair(code(replay.port), PairingTest.identity()))
        )
    }

    @Test
    fun everyRefusalReasonComesThrough() {
        for ((reason, expected) in listOf(
            "expired" to PairingError.HOST_EXPIRED, "badProof" to PairingError.HOST_BAD_PROOF,
            "used" to PairingError.HOST_USED, "busy" to PairingError.HOST_BUSY,
            "version" to PairingError.HOST_VERSION, "somethingNew" to PairingError.HOST_REFUSED
        )) {
            val pc = host { "{\"ok\":false,\"reason\":\"$reason\"}\n".toByteArray() }
            assertEquals(reason, expected, error(client().pair(code(pc.port), PairingTest.identity())))
        }
    }

    @Test
    fun oversizedAndMalformedRepliesAreRefused() {
        val flood = host { ByteArray(64 * 1024) { 'x'.code.toByte() } }
        assertEquals(PairingError.BAD_REPLY, error(client().pair(code(flood.port), PairingTest.identity())))

        val padded = host { request -> (" ".repeat(5000) + String(honest(request))).toByteArray() }
        assertEquals(PairingError.BAD_REPLY, error(client().pair(code(padded.port), PairingTest.identity())))

        val garbage = host { "HTTP/1.1 400 Bad Request\r\n\r\n".toByteArray() }
        assertEquals(PairingError.BAD_REPLY, error(client().pair(code(garbage.port), PairingTest.identity())))

        val silentClose = host { ByteArray(0) }
        assertEquals(PairingError.NO_REPLY, error(client().pair(code(silentClose.port), PairingTest.identity())))
    }

    @Test
    fun aSilentHostTimesOut() {
        val pc = host { null }
        val started = System.nanoTime()
        assertEquals(
            PairingError.NO_REPLY,
            error(client(timeoutMs = 300).pair(code(pc.port), PairingTest.identity()))
        )
        val tookMs = (System.nanoTime() - started) / 1_000_000
        assertTrue("took $tookMs ms", tookMs in 250..3_000)
    }

    @Test
    fun aHostThatTricklesItsReplyStillTimesOut() {
        // One byte every 100 ms never trips a per-read timeout; the limit is for the whole line.
        val trickle = FakeHostTrickle().also { trickles.add(it) }
        val started = System.nanoTime()
        assertEquals(
            PairingError.NO_REPLY,
            error(client(timeoutMs = 500).pair(code(trickle.port), PairingTest.identity()))
        )
        val tookMs = (System.nanoTime() - started) / 1_000_000
        assertTrue("took $tookMs ms", tookMs in 400..3_000)
    }

    private val trickles = ArrayList<FakeHostTrickle>()

    @After
    fun closeTrickles() = trickles.forEach { it.close() }

    private class FakeHostTrickle {
        private val server = ServerSocket(0, 1, InetAddress.getByName("127.0.0.1"))
        val port: Int get() = server.localPort

        init {
            Thread {
                try {
                    val socket = server.accept()
                    PairingWire.readLine(socket.getInputStream())
                    while (true) {
                        socket.getOutputStream().write(' '.code)
                        socket.getOutputStream().flush()
                        Thread.sleep(100)
                    }
                } catch (_: IOException) {
                }
            }.apply { isDaemon = true }.start()
        }

        fun close() = server.close()
    }

    @Test
    fun cancelStopsAnExchangeThatIsWaiting() {
        val pc = host { null }
        val waiting = client(timeoutMs = 20_000)
        val outcome = AtomicReference<PairingClient.Outcome>()
        val worker = Thread { outcome.set(waiting.pair(code(pc.port), PairingTest.identity())) }
        worker.start()
        assertTrue(pc.received.await(5, TimeUnit.SECONDS))
        waiting.cancel()
        worker.join(5_000)
        assertFalse(worker.isAlive)
        assertEquals(PairingError.CANCELLED, error(outcome.get()))
    }

    @Test
    fun limitsAreTheOnesInTheSpec() {
        assertEquals(5_000, PairingClient.TIMEOUT_MS)
        assertEquals(4096, PairingWire.MAX_LINE_BYTES)
    }
}
