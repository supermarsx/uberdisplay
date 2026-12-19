package com.supermarsx.uberdisplay.transport

import java.io.IOException
import java.io.InputStream
import java.net.ProtocolException
import java.net.SocketTimeoutException

/**
 * What the direct USB accessory link adds around the ordinary host stream, kept in one
 * place so it can follow the host's `pc/usb-accessory/PROTOCOL.md`.
 *
 * Session start (fixed by the host):
 * - host: ASCII `UDAC`, `u8` version `1`, 16 nonce bytes;
 * - tablet: discards everything until it has seen that, then answers ASCII `UDAK` and the
 *   same 16 bytes;
 * - host: the usual `KELOCUBE_MIRR_###\0`, and the ordinary chunk framing from there on.
 *
 * Heartbeat and goodbye (ASSUMED here, the host document did not exist when this was
 * written): a chunk on stream id `0xFF`, which carries no packets, with a one-byte body:
 * `0x01` = heartbeat, `0x02` = goodbye. Each side sends a heartbeat when it has written
 * nothing for [HEARTBEAT_MS]; [IDLE_TIMEOUT_MS] without a byte from the host ends the
 * session and the tablet waits for the next `UDAC`. Other stream ids than 0, 1 and 0xFF mean
 * the framing was lost, which also ends the session.
 */
object AccessoryCodec {
    const val VERSION = 1
    const val NONCE_BYTES = 16

    const val CONTROL_STREAM = 0xFF
    const val CONTROL_HEARTBEAT = 1
    const val CONTROL_BYE = 2

    const val HEARTBEAT_MS = 1_000L
    const val IDLE_TIMEOUT_MS = 5_000L

    /** How long the host has to follow its `UDAC` with the hello line. */
    const val HELLO_TIMEOUT_MS = 3_000L

    private val START = byteArrayOf('U'.code.toByte(), 'D'.code.toByte(), 'A'.code.toByte(), 'C'.code.toByte(), VERSION.toByte())
    private val REPLY = byteArrayOf('U'.code.toByte(), 'D'.code.toByte(), 'A'.code.toByte(), 'K'.code.toByte())
    private val HELLO_BASE = "KELOCUBE_MIRR_".toByteArray(Charsets.US_ASCII)

    /** `KELOCUBE_MIRR_`, three digits and the NUL. */
    const val HELLO_BYTES = 18

    /** The tablet's answer to a session start: `UDAK` and the host's nonce. */
    fun reply(nonce: ByteArray): ByteArray = REPLY + nonce

    /** A whole control chunk: stream `0xFF`, length 1, [code]. */
    fun controlChunk(code: Int): ByteArray =
        byteArrayOf(CONTROL_STREAM.toByte(), 1, 0, code.toByte())

    fun isHello(bytes: ByteArray): Boolean {
        if (bytes.size != HELLO_BYTES || bytes[HELLO_BYTES - 1].toInt() != 0) return false
        for (i in HELLO_BASE.indices) if (bytes[i] != HELLO_BASE[i]) return false
        for (i in HELLO_BASE.size until HELLO_BYTES - 1) {
            if (bytes[i] < '0'.code.toByte() || bytes[i] > '9'.code.toByte()) return false
        }
        return true
    }

    /**
     * Finds a session start in a byte stream fed one byte at a time, at any offset: bytes
     * left over from a host that went away mid-stream come first and are skipped.
     */
    class StartScanner {
        private var matched = 0
        private val nonce = ByteArray(NONCE_BYTES)
        private var nonceFilled = 0

        /** Returns the nonce with the byte that completes a start, else null. */
        fun feed(value: Int): ByteArray? {
            val byte = value.toByte()
            if (matched < START.size) {
                // `U` appears nowhere else in the pattern, so a mismatch can only restart there.
                matched = when {
                    byte == START[matched] -> matched + 1
                    byte == START[0] -> 1
                    else -> 0
                }
                return null
            }
            nonce[nonceFilled++] = byte
            if (nonceFilled < NONCE_BYTES) return null
            matched = 0
            nonceFilled = 0
            return nonce.copyOf()
        }
    }

    /**
     * The tablet's side of a session start on [input]. Not thread safe; one per link, as
     * bytes read past a failed start are kept for the next attempt.
     */
    class Opening(private val input: InputStream) {
        private val scanner = StartScanner()
        private val replay = ArrayDeque<Byte>()

        private fun next(): Int = if (replay.isEmpty()) input.read() else replay.removeFirst().toInt() and 0xFF

        /** Blocks until a session start arrives and returns its nonce; null at end of stream. */
        @Throws(IOException::class)
        fun awaitStart(): ByteArray? {
            while (true) {
                val value = next()
                if (value < 0) return null
                scanner.feed(value)?.let { return it }
            }
        }

        /**
         * Reads the hello line that must follow the start. Null when something else came (it
         * is searched for a new start by the next [awaitStart]), when the host went quiet, or
         * at end of stream.
         */
        @Throws(IOException::class)
        fun readHello(): ByteArray? {
            val hello = ByteArray(HELLO_BYTES)
            var count = 0
            try {
                while (count < HELLO_BYTES) {
                    val value = next()
                    if (value < 0) return null
                    hello[count++] = value.toByte()
                }
            } catch (_: SocketTimeoutException) {
                // Fall through: what did arrive is searched again.
            }
            if (count == HELLO_BYTES && isHello(hello)) return hello
            for (i in count - 1 downTo 0) replay.addFirst(hello[i])
            return null
        }

        /** Bytes already taken off [input] that belong to whatever is read next. */
        fun takeReplay(): ByteArray = ByteArray(replay.size) { replay.removeFirst() }
    }

    /** The accessory link's part in the chunk stream of one session. */
    class SessionControl : TcpPacketLoop.Control {
        @Volatile
        var byeReceived = false
            private set

        @Volatile
        var heartbeats = 0L
            private set

        override fun check(streamId: Int, length: Int) {
            if (streamId != 0 && streamId != 1 && streamId != CONTROL_STREAM) {
                throw ProtocolException("usb framing lost (stream $streamId)")
            }
        }

        override fun consume(streamId: Int, bytes: ByteArray, offset: Int, length: Int): Boolean {
            if (streamId != CONTROL_STREAM) return false
            when (if (length > 0) bytes[offset].toInt() and 0xFF else 0) {
                CONTROL_HEARTBEAT -> heartbeats++
                CONTROL_BYE -> {
                    byeReceived = true
                    throw HostSession.HostBye()
                }
                // Anything else is a later version's; reading it was enough.
                else -> Unit
            }
            return true
        }
    }
}
