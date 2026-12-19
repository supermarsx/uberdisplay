package com.supermarsx.uberdisplay.pairing

import com.supermarsx.uberdisplay.transport.ConnectionSettings
import java.nio.ByteBuffer
import java.nio.charset.CharacterCodingException
import java.nio.charset.CodingErrorAction

/**
 * What the PC's pairing QR code says:
 * `uberdisplay://pair?v=1&h=<hostId>&n=<name>&a=<ip:port,...>&t=<token>&e=<expiry>`.
 * No `toString`, so the token cannot end up in a log by accident.
 */
class PairingCode(
    /** 32 hex digits, kept exactly as the code wrote them: the proofs are made over this text. */
    val hostId: String,
    val hostName: String,
    /** Where the PC's pairing listener is, in the order to try. */
    val addresses: List<Endpoint>,
    /** The one-time secret, 16 bytes. Never sent and never logged. */
    val token: ByteArray,
    val expiresAtSec: Long
) {
    /** An IP literal (IPv6 without its brackets) and a port. */
    data class Endpoint(val host: String, val port: Int)

    sealed class Parsed {
        class Ok(val code: PairingCode) : Parsed()
        class Failed(val error: PairingError) : Parsed()
    }

    companion object {
        const val PREFIX = "uberdisplay://pair"
        const val VERSION = "1"
        const val TOKEN_BYTES = 16
        const val HOST_ID_CHARS = 32
        const val MAX_TEXT = 2048
        const val MAX_ADDRESSES = 8
        const val MAX_NAME_CHARS = 64

        /** Reads a scanned or pasted link. [nowSec] is the device clock in unix seconds. */
        fun parse(text: String?, nowSec: Long): Parsed {
            val link = text?.trim().orEmpty()
            if (link.length > MAX_TEXT) return Parsed.Failed(PairingError.NOT_A_CODE)
            if (!link.regionMatches(0, PREFIX, 0, PREFIX.length, ignoreCase = true)) {
                return Parsed.Failed(PairingError.NOT_A_CODE)
            }
            val rest = link.substring(PREFIX.length)
            if (rest.isNotEmpty() && rest[0] != '?') return Parsed.Failed(PairingError.NOT_A_CODE)
            val fields = query(rest.drop(1)) ?: return Parsed.Failed(PairingError.MALFORMED)

            // Checked first: a later version may change every other field.
            val version = fields["v"] ?: return Parsed.Failed(PairingError.MALFORMED)
            if (version != VERSION) {
                return Parsed.Failed(
                    if (version.isNotEmpty() && version.all { it in '0'..'9' }) PairingError.CODE_VERSION
                    else PairingError.MALFORMED
                )
            }

            val hostId = fields["h"]
            if (hostId == null || hostId.length != HOST_ID_CHARS || !hostId.all(::isHex)) {
                return Parsed.Failed(PairingError.MALFORMED)
            }
            val name = fields["n"] ?: return Parsed.Failed(PairingError.MALFORMED)
            val addresses = endpoints(fields["a"]) ?: return Parsed.Failed(PairingError.MALFORMED)
            val token = fields["t"]?.let(Base64Url::decode)
            if (token == null || token.size != TOKEN_BYTES) return Parsed.Failed(PairingError.MALFORMED)
            val expiryText = fields["e"]
            if (expiryText.isNullOrEmpty() || expiryText.length > 12 || !expiryText.all { it in '0'..'9' }) {
                return Parsed.Failed(PairingError.MALFORMED)
            }
            val expiry = expiryText.toLong()
            if (nowSec >= expiry) return Parsed.Failed(PairingError.EXPIRED)

            return Parsed.Ok(PairingCode(hostId, cleanName(name), addresses, token, expiry))
        }

        /** A name fit to show: no control characters, trimmed, at most [MAX_NAME_CHARS] long. */
        fun cleanName(name: String): String {
            val shown = name.filter { it >= ' ' && it != '\u007f' }.trim()
            if (shown.length <= MAX_NAME_CHARS) return shown
            // Not in the middle of a surrogate pair.
            val end = if (Character.isHighSurrogate(shown[MAX_NAME_CHARS - 1])) MAX_NAME_CHARS - 1 else MAX_NAME_CHARS
            return shown.substring(0, end)
        }

        private fun isHex(ch: Char) = ch in '0'..'9' || ch in 'a'..'f' || ch in 'A'..'F'

        /** `key=value` pairs with the values percent-decoded; null for a repeat or a bad escape. */
        private fun query(text: String): Map<String, String>? {
            val out = HashMap<String, String>()
            if (text.isEmpty()) return out
            for (part in text.split('&')) {
                if (part.isEmpty()) continue
                val eq = part.indexOf('=')
                val key = if (eq < 0) part else part.substring(0, eq)
                val value = percentDecode(if (eq < 0) "" else part.substring(eq + 1)) ?: return null
                if (out.put(key, value) != null) return null
            }
            return out
        }

        /** Strict percent-decoding to UTF-8 text; null for a bad escape or bad UTF-8. */
        fun percentDecode(text: String): String? {
            val bytes = ByteArray(text.length * 3)
            var count = 0
            var i = 0
            while (i < text.length) {
                val ch = text[i]
                if (ch == '%') {
                    if (i + 2 >= text.length || !isHex(text[i + 1]) || !isHex(text[i + 2])) return null
                    val hi = Character.digit(text[i + 1], 16)
                    val lo = Character.digit(text[i + 2], 16)
                    bytes[count++] = ((hi shl 4) or lo).toByte()
                    i += 3
                } else {
                    for (b in ch.toString().toByteArray(Charsets.UTF_8)) bytes[count++] = b
                    i += 1
                }
            }
            return try {
                Charsets.UTF_8.newDecoder()
                    .onMalformedInput(CodingErrorAction.REPORT)
                    .onUnmappableCharacter(CodingErrorAction.REPORT)
                    .decode(ByteBuffer.wrap(bytes, 0, count))
                    .toString()
            } catch (_: CharacterCodingException) {
                null
            }
        }

        /** `1.2.3.4:5,[fe80::1]:5` as endpoints; null unless every entry is an IP literal and a port. */
        private fun endpoints(text: String?): List<Endpoint>? {
            if (text.isNullOrEmpty()) return null
            val parts = text.split(',')
            if (parts.size > MAX_ADDRESSES) return null
            val out = ArrayList<Endpoint>(parts.size)
            for (part in parts) out.add(endpoint(part) ?: return null)
            return out
        }

        private fun endpoint(text: String): Endpoint? {
            val host: String
            val portText: String
            if (text.startsWith("[")) {
                val close = text.indexOf(']')
                if (close < 0 || close + 1 >= text.length || text[close + 1] != ':') return null
                host = text.substring(1, close)
                portText = text.substring(close + 2)
                if (!isIpv6(host)) return null
            } else {
                val colon = text.lastIndexOf(':')
                if (colon < 0) return null
                host = text.substring(0, colon)
                portText = text.substring(colon + 1)
                if (!ConnectionSettings.isIpv4(host) || host != host.trim()) return null
            }
            if (portText.isEmpty() || portText.length > 5 || !portText.all { it in '0'..'9' }) return null
            val port = portText.toInt()
            if (port !in 1..65535) return null
            return Endpoint(host, port)
        }

        /**
         * Loose shape check for an IPv6 literal, with an optional `%zone`. The real parse is
         * `InetAddress`, which never asks DNS about text that has a colon in it.
         */
        private fun isIpv6(text: String): Boolean {
            val percent = text.indexOf('%')
            val address = if (percent < 0) text else text.substring(0, percent)
            val zone = if (percent < 0) null else text.substring(percent + 1)
            if (zone != null && (zone.isEmpty() || zone.length > 16 ||
                    !zone.all { it.isLetterOrDigit() && it.code < 128 || it == '_' || it == '-' || it == '.' })
            ) return false
            return address.length in 2..45 && address.count { it == ':' } >= 2 &&
                address.all { isHex(it) || it == ':' || it == '.' }
        }
    }
}
