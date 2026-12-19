package com.supermarsx.uberdisplay.pairing

/**
 * Base64 with the URL alphabet (`-` and `_`) and no padding, as the pairing exchange writes
 * tokens, nonces and proofs. Written out here because `java.util.Base64` needs API 26 and
 * `android.util.Base64` is not there in plain JVM tests.
 */
object Base64Url {
    private const val ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"

    fun encode(bytes: ByteArray): String {
        val out = StringBuilder((bytes.size * 4 + 2) / 3)
        var i = 0
        while (i < bytes.size) {
            val left = bytes.size - i
            val b0 = bytes[i].toInt() and 0xFF
            val b1 = if (left > 1) bytes[i + 1].toInt() and 0xFF else 0
            val b2 = if (left > 2) bytes[i + 2].toInt() and 0xFF else 0
            out.append(ALPHABET[b0 shr 2])
            out.append(ALPHABET[((b0 and 0x03) shl 4) or (b1 shr 4)])
            if (left > 1) out.append(ALPHABET[((b1 and 0x0F) shl 2) or (b2 shr 6)])
            if (left > 2) out.append(ALPHABET[b2 and 0x3F])
            i += 3
        }
        return out.toString()
    }

    /**
     * The bytes [text] stands for; null when it has padding, a character outside the URL
     * alphabet, an impossible length, or loose bits after the last whole byte.
     */
    fun decode(text: String): ByteArray? {
        if (text.length % 4 == 1) return null
        val out = ByteArray(text.length * 3 / 4)
        var bits = 0
        var count = 0
        var at = 0
        for (ch in text) {
            val value = ALPHABET.indexOf(ch)
            if (value < 0) return null
            bits = (bits shl 6) or value
            count += 6
            if (count >= 8) {
                count -= 8
                out[at++] = ((bits shr count) and 0xFF).toByte()
            }
        }
        if (count > 0 && (bits and ((1 shl count) - 1)) != 0) return null
        return out
    }
}
