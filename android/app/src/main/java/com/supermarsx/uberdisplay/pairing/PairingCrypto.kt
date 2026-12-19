package com.supermarsx.uberdisplay.pairing

import java.security.MessageDigest
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * The three HMAC-SHA256 values of the pairing exchange, all keyed with the one-time token
 * from the QR code. Ids go in as the ASCII text of their 32 hex digits.
 */
object PairingCrypto {
    const val NONCE_BYTES = 16
    const val MAC_BYTES = 32

    /** What the device sends to show it has seen the code: `"device" || nonce || deviceId`. */
    fun deviceProof(token: ByteArray, nonce: ByteArray, deviceId: String): ByteArray =
        hmac(token, ascii("device"), nonce, ascii(deviceId))

    /** What the PC answers to show it made the code: `"host" || nonce || hostId`. */
    fun hostProof(token: ByteArray, nonce: ByteArray, hostId: String): ByteArray =
        hmac(token, ascii("host"), nonce, ascii(hostId))

    /** The key both sides keep for this pairing: `"pair" || hostId || deviceId`. */
    fun pairKey(token: ByteArray, hostId: String, deviceId: String): ByteArray =
        hmac(token, ascii("pair"), ascii(hostId), ascii(deviceId))

    /** Comparison that takes the same time wherever the first difference is. */
    fun same(a: ByteArray, b: ByteArray): Boolean = MessageDigest.isEqual(a, b)

    private fun ascii(text: String) = text.toByteArray(Charsets.US_ASCII)

    private fun hmac(key: ByteArray, vararg parts: ByteArray): ByteArray {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(key, "HmacSHA256"))
        for (part in parts) mac.update(part)
        return mac.doFinal()
    }
}
