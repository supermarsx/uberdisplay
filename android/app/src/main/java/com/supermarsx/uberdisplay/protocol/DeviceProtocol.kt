package com.supermarsx.uberdisplay.protocol

import java.util.zip.CRC32

/** Constants and helpers for device identity and profile sync (data types 18..24). */
object DeviceProtocol {
    /** `Capabilities.flags`: the sender understands `DeviceInfo` and `SetName`. */
    const val CAP_FLAG_DEVICE_INFO = 1 shl 0

    /** `Capabilities.flags`: the sender understands the profile sync packets. */
    const val CAP_FLAG_PROFILE_SYNC = 1 shl 1

    /** The flags this app advertises in its own `Capabilities`. */
    const val CLIENT_CAP_FLAGS = CAP_FLAG_DEVICE_INFO or CAP_FLAG_PROFILE_SYNC

    // `DeviceInfo.capabilities` bits.
    const val DEVICE_CAP_SET_NAME = 1 shl 0
    const val DEVICE_CAP_PROFILE_SYNC = 1 shl 1
    const val DEVICE_CAP_TOUCH = 1 shl 2
    const val DEVICE_CAP_PEN = 1 shl 3
    const val DEVICE_CAP_KEYBOARD = 1 shl 4
    const val DEVICE_CAP_MACRO_PAD = 1 shl 5
    const val DEVICE_CAP_VIDEO = 1 shl 6

    const val DEVICE_INFO_VERSION = 1
    const val DEVICE_ID_BYTES = 16

    /** Longest string on the wire, in UTF-8 bytes. */
    const val MAX_NAME_BYTES = 96

    /** Most profile bytes carried by one `ProfileChunk`. */
    const val PROFILE_CHUNK_BYTES = 8192

    /** Largest profile either side stores or sends. */
    const val MAX_PROFILE_BYTES = 1024 * 1024

    const val ACK_STORED = 0
    const val ACK_SEND = 1
    const val ACK_UP_TO_DATE = 2
    const val ACK_NEWER_AVAILABLE = 3
    const val ACK_SYNC_DISABLED = 4
    const val ACK_REJECTED = 5

    /** CRC-32 (IEEE) of [bytes] as an unsigned value. */
    fun crc32(bytes: ByteArray): Long = CRC32().apply { update(bytes) }.value

    /** [text] as UTF-8, cut to [maxBytes] without splitting a character. */
    fun wireString(text: String, maxBytes: Int = MAX_NAME_BYTES): ByteArray {
        val bytes = text.toByteArray(Charsets.UTF_8)
        if (bytes.size <= maxBytes) return bytes
        var end = maxBytes
        // A continuation byte (10xxxxxx) at the cut means the character started earlier.
        while (end > 0 && (bytes[end].toInt() and 0xC0) == 0x80) end--
        return bytes.copyOf(end)
    }

    /** The longest prefix of [text] that fits in [maxBytes] of UTF-8. */
    fun truncate(text: String, maxBytes: Int = MAX_NAME_BYTES): String =
        String(wireString(text, maxBytes), Charsets.UTF_8)

    /** [document] as the chunks of one transfer, in order. An empty document has none. */
    fun chunks(transferId: Int, document: ByteArray): List<Packet.ProfileChunk> {
        val out = ArrayList<Packet.ProfileChunk>(document.size / PROFILE_CHUNK_BYTES + 1)
        var offset = 0
        while (offset < document.size) {
            val end = minOf(offset + PROFILE_CHUNK_BYTES, document.size)
            out.add(Packet.ProfileChunk(transferId, offset, document.copyOfRange(offset, end)))
            offset = end
        }
        return out
    }

    fun hex(bytes: ByteArray): String = bytes.joinToString("") { "%02x".format(it.toInt() and 0xFF) }

    /** Reads 32 hex digits back into 16 bytes; null for anything else. */
    fun parseHex(text: String?): ByteArray? {
        if (text == null || text.length != DEVICE_ID_BYTES * 2) return null
        val out = ByteArray(DEVICE_ID_BYTES)
        for (i in out.indices) {
            val value = text.substring(i * 2, i * 2 + 2).toIntOrNull(16) ?: return null
            out[i] = value.toByte()
        }
        return out
    }
}
