package com.supermarsx.uberdisplay.protocol

import java.util.zip.CRC32

/** Constants and helpers for device identity, profile sync and display report (data types 18..25). */
object DeviceProtocol {
    /** `Capabilities.flags`: the sender understands `DeviceInfo` and `SetName`. */
    const val CAP_FLAG_DEVICE_INFO = 1 shl 0

    /** `Capabilities.flags`: the sender understands the profile sync packets. */
    const val CAP_FLAG_PROFILE_SYNC = 1 shl 1

    /** `Capabilities.flags`: the sender wants (host) or understands `DisplayCaps`. */
    const val CAP_FLAG_DISPLAY_CAPS = 1 shl 2

    /**
     * In the device's flags, the same bit means "send me `HostInfo`" (the two directions
     * of `Capabilities` are separate sets of flags).
     */
    const val CAP_FLAG_HOST_INFO = 1 shl 2

    /** `Capabilities.flags`, in the host's flags: the host accepts `MouseEvent`. */
    const val CAP_FLAG_MOUSE = 1 shl 3

    /**
     * In the device's flags, the same bit means that `Touch` and `Pen` positions are relative
     * to the picture as the device shows it (after fit, fill, zoom and pan), not to the
     * device's whole screen, so the host must not compensate for bars or cropping itself.
     */
    const val CAP_FLAG_PICTURE_RECT = 1 shl 3

    /** `Capabilities.flags`, in the host's flags: the host accepts `TextInput` (bit 4 is host actions). */
    const val CAP_FLAG_TEXT_INPUT = 1 shl 5

    /**
     * `Capabilities.flags`, in the host's flags: the host takes `Keyboard` with `down` = 2,
     * "this key is still held", which keeps its key watchdog from letting go of the key. Sent
     * only to a host that set it; an older host would take it for a press.
     */
    const val CAP_FLAG_KEY_KEEPALIVE = 1 shl 6

    const val TEXT_INPUT_VERSION = 1

    /** The most UTF-8 bytes of text one `TextInput` carries; longer text is sent in pieces. */
    const val TEXT_INPUT_MAX_BYTES = 1024

    /** `Capabilities.flags`, in the host's flags: the host runs `HostAction` buttons. */
    const val CAP_FLAG_HOST_ACTIONS = 1 shl 4

    const val HOST_ACTION_VERSION = 1

    // `HostAction.phase`.
    const val HOST_ACTION_PRESS = 0
    const val HOST_ACTION_RELEASE = 1
    const val HOST_ACTION_REPEAT = 2

    // `HostActionResult.status`.
    const val HOST_RESULT_OK = 0
    const val HOST_RESULT_UNKNOWN_ID = 1
    const val HOST_RESULT_NOT_ALLOWED = 2
    const val HOST_RESULT_FAILED = 3
    const val HOST_RESULT_BUSY = 4

    /** Longest action id, in bytes. */
    const val MAX_ACTION_ID_BYTES = 64

    /** Longest `HostActionResult` message, in UTF-8 bytes. */
    const val MAX_ACTION_MESSAGE_BYTES = 96

    /** Longest group or page name in a `HostActionResult`, in UTF-8 bytes. */
    const val MAX_ACTION_NAME_BYTES = 64

    /** An action id is 1 to 64 characters of `[A-Za-z0-9_-]`. */
    fun isActionId(id: String): Boolean = id.length in 1..MAX_ACTION_ID_BYTES &&
        id.all { it in 'A'..'Z' || it in 'a'..'z' || it in '0'..'9' || it == '_' || it == '-' }

    const val MOUSE_EVENT_VERSION = 1

    // `MouseEvent.buttons` bits.
    const val MOUSE_LEFT = 1 shl 0
    const val MOUSE_RIGHT = 1 shl 1
    const val MOUSE_MIDDLE = 1 shl 2
    const val MOUSE_BACK = 1 shl 3
    const val MOUSE_FORWARD = 1 shl 4

    /** `MouseEvent.flags`: the wheel values come from a touchpad, not a notched wheel. */
    const val MOUSE_FLAG_PRECISE = 1 shl 0

    /** `MouseEvent.wheelV` / `wheelH` for one notch of a wheel. */
    const val WHEEL_NOTCH = 120

    /** Longest PC name kept, in UTF-8 bytes. */
    const val MAX_HOST_NAME_BYTES = 96

    /**
     * A name from the wire made safe to show and store: control and line characters
     * removed, runs of spaces collapsed, trimmed, cut to [maxBytes] of UTF-8 without
     * splitting a character.
     */
    fun cleanName(raw: String, maxBytes: Int = MAX_HOST_NAME_BYTES): String {
        val text = buildString {
            for (ch in raw) {
                val type = Character.getType(ch).toByte()
                val drop = ch.isISOControl() || type == Character.FORMAT || type == Character.LINE_SEPARATOR ||
                    type == Character.PARAGRAPH_SEPARATOR || ch == '\uFFFD'
                append(if (drop) ' ' else ch)
            }
        }.trim().replace(Regex("\\s+"), " ")
        var end = 0
        var bytes = 0
        while (end < text.length) {
            val cp = text.codePointAt(end)
            val size = when {
                cp < 0x80 -> 1
                cp < 0x800 -> 2
                cp < 0x10000 -> 3
                else -> 4
            }
            if (bytes + size > maxBytes) break
            bytes += size
            end += Character.charCount(cp)
        }
        return text.substring(0, end).trim()
    }

    const val DISPLAY_CAPS_VERSION = 1

    /** Most display modes one `DisplayCaps` lists. */
    const val MAX_DISPLAY_MODES = 32

    const val HDR_HDR10 = 1 shl 0
    const val HDR_HLG = 1 shl 1
    const val HDR_HDR10_PLUS = 1 shl 2
    const val HDR_DOLBY_VISION = 1 shl 3

    /** The flags this app advertises in its own `Capabilities`. */
    const val CLIENT_CAP_FLAGS =
        CAP_FLAG_DEVICE_INFO or CAP_FLAG_PROFILE_SYNC or CAP_FLAG_HOST_INFO or CAP_FLAG_PICTURE_RECT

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
