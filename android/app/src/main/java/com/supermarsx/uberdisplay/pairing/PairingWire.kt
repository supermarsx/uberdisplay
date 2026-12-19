package com.supermarsx.uberdisplay.pairing

import java.io.IOException
import java.io.InputStream

/** What this device says about itself when it pairs. */
class DeviceIdentity(
    /** 32 hex digits. */
    val deviceId: String,
    val name: String,
    val model: String,
    val appVersion: String,
    /** The port this device listens on for the PC. */
    val port: Int,
    /** This device's IP addresses. */
    val addresses: List<String>
)

/** The two lines of the pairing exchange: the device's request and the PC's reply. */
object PairingWire {
    /** No line of the exchange, either way, is longer than this many bytes. */
    const val MAX_LINE_BYTES = 4096
    const val VERSION = 1

    private const val MAX_TEXT_CHARS = 64
    private const val MAX_ADDRESSES = 8

    sealed class Reply {
        /** The PC accepted and proved it holds the token. [hostName] is what it calls itself. */
        class Accepted(val hostName: String) : Reply()
        class Refused(val error: PairingError) : Reply()
    }

    class LineTooLong : IOException("line too long")

    /** The request line, newline included. The token is only used as the HMAC key. */
    fun request(identity: DeviceIdentity, nonce: ByteArray, token: ByteArray): String {
        val proof = PairingCrypto.deviceProof(token, nonce, identity.deviceId)
        val addresses = identity.addresses.take(MAX_ADDRESSES)
            .joinToString(",") { PairingJson.quote(it.take(MAX_TEXT_CHARS)) }
        val line = "{\"v\":$VERSION" +
            ",\"deviceId\":" + PairingJson.quote(identity.deviceId) +
            ",\"name\":" + PairingJson.quote(identity.name.take(MAX_TEXT_CHARS)) +
            ",\"model\":" + PairingJson.quote(identity.model.take(MAX_TEXT_CHARS)) +
            ",\"appVersion\":" + PairingJson.quote(identity.appVersion.take(MAX_TEXT_CHARS)) +
            ",\"port\":" + identity.port +
            ",\"addresses\":[" + addresses + "]" +
            ",\"nonce\":" + PairingJson.quote(Base64Url.encode(nonce)) +
            ",\"proof\":" + PairingJson.quote(Base64Url.encode(proof)) +
            "}\n"
        require(line.toByteArray(Charsets.UTF_8).size <= MAX_LINE_BYTES) { "request too long" }
        return line
    }

    /**
     * Reads the PC's answer. Nothing in it is believed until the proof has been checked
     * against the token and the host id from the code, and the nonce this device sent.
     */
    fun parseReply(line: String, code: PairingCode, nonce: ByteArray): Reply {
        val fields = PairingJson.parseObject(line) ?: return Reply.Refused(PairingError.BAD_REPLY)
        return when (fields["ok"]) {
            false -> Reply.Refused(
                when (fields["reason"]) {
                    "expired" -> PairingError.HOST_EXPIRED
                    "badProof" -> PairingError.HOST_BAD_PROOF
                    "used" -> PairingError.HOST_USED
                    "busy" -> PairingError.HOST_BUSY
                    "version" -> PairingError.HOST_VERSION
                    else -> PairingError.HOST_REFUSED
                }
            )
            true -> {
                val hostId = fields["hostId"] as? String
                val proof = (fields["proof"] as? String)?.let(Base64Url::decode)
                if (hostId == null || proof == null) return Reply.Refused(PairingError.BAD_REPLY)
                val expected = PairingCrypto.hostProof(code.token, nonce, code.hostId)
                // Both checks always run, so the time taken says nothing about which one failed.
                val idMatches = PairingCrypto.same(
                    hostId.toByteArray(Charsets.UTF_8), code.hostId.toByteArray(Charsets.UTF_8)
                )
                val proofMatches = PairingCrypto.same(expected, proof)
                if (!idMatches || !proofMatches) return Reply.Refused(PairingError.HOST_UNVERIFIED)
                val name = PairingCode.cleanName(fields["hostName"] as? String ?: "")
                Reply.Accepted(name.ifEmpty { code.hostName })
            }
            else -> Reply.Refused(PairingError.BAD_REPLY)
        }
    }

    /**
     * One line of UTF-8 without its line ending, or null when the stream ended before any
     * byte. Throws [LineTooLong] past [MAX_LINE_BYTES]. A line cut short by the end of the
     * stream is returned as it is; it will not parse.
     */
    fun readLine(input: InputStream, maxBytes: Int = MAX_LINE_BYTES): String? {
        val buffer = ByteArray(maxBytes)
        var count = 0
        while (true) {
            val b = input.read()
            if (b < 0) {
                if (count == 0) return null
                break
            }
            if (b == '\n'.code) break
            if (count == maxBytes) throw LineTooLong()
            buffer[count++] = b.toByte()
        }
        if (count > 0 && buffer[count - 1] == '\r'.code.toByte()) count--
        return String(buffer, 0, count, Charsets.UTF_8)
    }
}
