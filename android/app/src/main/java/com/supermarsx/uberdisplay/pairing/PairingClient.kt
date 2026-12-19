package com.supermarsx.uberdisplay.pairing

import java.io.BufferedInputStream
import java.io.IOException
import java.io.InputStream
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.net.SocketTimeoutException
import java.security.SecureRandom

/**
 * The device's side of pairing: connect to the PC's pairing listener, send the request,
 * check the reply. Blocking; run it off the main thread. Nothing here logs.
 */
class PairingClient(
    private val nowSec: () -> Long = { System.currentTimeMillis() / 1000 },
    private val newNonce: () -> ByteArray = {
        ByteArray(PairingCrypto.NONCE_BYTES).also { SecureRandom().nextBytes(it) }
    },
    private val connect: (PairingCode.Endpoint, Int) -> Socket = ::open,
    private val timeoutMs: Int = TIMEOUT_MS
) {
    sealed class Outcome {
        /**
         * The PC proved itself. [address] is the IP it was reached on and [pairKey] the key
         * to keep for it.
         */
        class Paired(
            val hostId: String,
            val hostName: String,
            val address: String,
            val pairKey: ByteArray
        ) : Outcome()

        class Failed(val error: PairingError) : Outcome()
    }

    private val lock = Any()
    private var socket: Socket? = null
    private var cancelled = false

    /** Stops a [pair] that is under way; it then returns [PairingError.CANCELLED]. */
    fun cancel() {
        val open = synchronized(lock) {
            cancelled = true
            socket
        }
        try {
            open?.close()
        } catch (_: IOException) {
        }
    }

    private fun isCancelled() = synchronized(lock) { cancelled }

    fun pair(code: PairingCode, identity: DeviceIdentity): Outcome {
        if (nowSec() >= code.expiresAtSec) return Outcome.Failed(PairingError.EXPIRED)
        // The first address that accepts a connection is the one; the rest are not tried after it.
        var link: Socket? = null
        for (endpoint in code.addresses) {
            if (isCancelled()) return Outcome.Failed(PairingError.CANCELLED)
            link = try {
                connect(endpoint, timeoutMs)
            } catch (_: IOException) {
                null
            } catch (_: SecurityException) {
                null
            } catch (_: IllegalArgumentException) {
                null
            }
            if (link != null) break
        }
        if (link == null) {
            return Outcome.Failed(if (isCancelled()) PairingError.CANCELLED else PairingError.UNREACHABLE)
        }
        val keep = synchronized(lock) {
            socket = link
            !cancelled
        }
        try {
            if (!keep) return Outcome.Failed(PairingError.CANCELLED)
            val outcome = exchange(link, code, identity)
            return if (outcome is Outcome.Failed && isCancelled()) Outcome.Failed(PairingError.CANCELLED) else outcome
        } finally {
            synchronized(lock) { socket = null }
            try {
                link.close()
            } catch (_: IOException) {
            }
        }
    }

    private fun exchange(link: Socket, code: PairingCode, identity: DeviceIdentity): Outcome {
        val nonce = newNonce()
        val line = try {
            link.tcpNoDelay = true
            val out = link.getOutputStream()
            out.write(PairingWire.request(identity, nonce, code.token).toByteArray(Charsets.UTF_8))
            out.flush()
            PairingWire.readLine(Deadline(link, timeoutMs))
        } catch (_: PairingWire.LineTooLong) {
            return Outcome.Failed(PairingError.BAD_REPLY)
        } catch (_: IOException) {
            return Outcome.Failed(PairingError.NO_REPLY)
        } ?: return Outcome.Failed(PairingError.NO_REPLY)

        return when (val reply = PairingWire.parseReply(line, code, nonce)) {
            is PairingWire.Reply.Refused -> Outcome.Failed(reply.error)
            is PairingWire.Reply.Accepted -> Outcome.Paired(
                hostId = code.hostId,
                hostName = reply.hostName,
                address = (link.inetAddress?.hostAddress ?: "").substringBefore('%'),
                pairKey = PairingCrypto.pairKey(code.token, code.hostId, identity.deviceId)
            )
        }
    }

    /** The socket's input with one time limit for the whole line, however slowly it arrives. */
    private class Deadline(private val link: Socket, timeoutMs: Int) : InputStream() {
        private val input = BufferedInputStream(link.getInputStream(), 1024)
        private val endNs = System.nanoTime() + timeoutMs * 1_000_000L

        override fun read(): Int {
            if (input.available() == 0) {
                val leftMs = (endNs - System.nanoTime()) / 1_000_000L
                if (leftMs <= 0) throw SocketTimeoutException()
                link.soTimeout = leftMs.toInt().coerceAtLeast(1)
            }
            return input.read()
        }
    }

    companion object {
        /** Both for connecting and for the reply. */
        const val TIMEOUT_MS = 5_000

        private fun open(endpoint: PairingCode.Endpoint, timeoutMs: Int): Socket {
            val socket = Socket()
            try {
                // The host is an IP literal (the code is refused otherwise), so this never asks DNS.
                socket.connect(InetSocketAddress(InetAddress.getByName(endpoint.host), endpoint.port), timeoutMs)
                return socket
            } catch (e: Exception) {
                try {
                    socket.close()
                } catch (_: IOException) {
                }
                throw e
            }
        }
    }
}
