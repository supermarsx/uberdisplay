package com.supermarsx.uberdisplay.protocol

import java.nio.ByteBuffer
import java.nio.ByteOrder

class SimplePacketReader : PacketReader {
    override fun read(bytes: ByteArray): Packet? {
        if (bytes.isEmpty()) return null
        return when (bytes[0].toInt()) {
            ProtocolDataTypes.CONFIGURE -> parseConfigure(bytes)
            ProtocolDataTypes.FRAME -> parseFrame(bytes)
            ProtocolDataTypes.STATE -> parseState(bytes)
            ProtocolDataTypes.ERROR -> parseError(bytes)
            ProtocolDataTypes.FRAME_DONE -> parseFrameDone(bytes)
            ProtocolDataTypes.CAPABILITIES -> parseCapabilities(bytes)
            ProtocolDataTypes.DEVICE_INFO -> parseDeviceInfo(bytes)
            ProtocolDataTypes.SET_NAME -> parseSetName(bytes)
            ProtocolDataTypes.PROFILE_OFFER -> parseProfileHeader(bytes)?.let { Packet.ProfileOffer(it) }
            ProtocolDataTypes.PROFILE_PUSH -> parseProfileHeader(bytes)?.let { Packet.ProfilePush(it) }
            ProtocolDataTypes.PROFILE_CHUNK -> parseProfileChunk(bytes)
            ProtocolDataTypes.PROFILE_ACK -> parseProfileAck(bytes)
            ProtocolDataTypes.PROFILE_REQUEST ->
                if (bytes.size < 2) null else Packet.ProfileRequest(bytes[1].toInt() and 0xFF)
            ProtocolDataTypes.DISPLAY_CAPS -> parseDisplayCaps(bytes)
            ProtocolDataTypes.HOST_INFO -> parseHostInfo(bytes)
            ProtocolDataTypes.MOUSE_EVENT -> parseMouseEvent(bytes)
            ProtocolDataTypes.HOST_ACTION_RESULT -> parseHostActionResult(bytes)
            ProtocolDataTypes.TEXT_INPUT -> parseTextInput(bytes)
            else -> null
        }
    }

    /**
     * `type 30`, `u8 version`, `u8 flags`, `u16 byteLen`, UTF-8 text. A higher version and
     * bytes after the text are accepted; a packet shorter than its length says is dropped.
     */
    private fun parseTextInput(bytes: ByteArray): Packet? {
        if (bytes.size < 1 + 4) return null
        val version = bytes[1].toInt() and 0xFF
        if (version < 1) return null
        val length = (bytes[3].toInt() and 0xFF) or ((bytes[4].toInt() and 0xFF) shl 8)
        if (5 + length > bytes.size) return null
        return Packet.TextInput(version, bytes[2].toInt() and 0xFF, String(bytes, 5, length, Charsets.UTF_8))
    }

    /**
     * `type 29`, `u8 version`, `u8 status`, `u8 idLen` + id, `u8 msgLen` + message, then the
     * optional tail `u8 state`, `u8 groupLen` + group, `u8 pageLen` + page. A higher version
     * and bytes after the known fields are accepted. Dropped: a packet cut short of its id or
     * message, an id that is not `[A-Za-z0-9_-]` or longer than 64 bytes, a message longer
     * than 96 bytes. An empty id is the page switch and is kept. A tail that is cut short or
     * over-long is read as far as it is whole.
     */
    private fun parseHostActionResult(bytes: ByteArray): Packet? {
        if (bytes.size < 1 + 4) return null
        val version = bytes[1].toInt() and 0xFF
        if (version < 1) return null
        val status = bytes[2].toInt() and 0xFF
        var at = 3

        /** The next length-prefixed string, or null when it is cut short or over [max]. */
        fun short(max: Int): String? {
            if (at >= bytes.size) return null
            val length = bytes[at].toInt() and 0xFF
            if (length > max || at + 1 + length > bytes.size) return null
            val text = String(bytes, at + 1, length, Charsets.UTF_8)
            at += 1 + length
            return text
        }

        val id = short(DeviceProtocol.MAX_ACTION_ID_BYTES) ?: return null
        if (id.isNotEmpty() && !DeviceProtocol.isActionId(id)) return null
        val message = short(DeviceProtocol.MAX_ACTION_MESSAGE_BYTES) ?: return null
        var state = 0
        var group = ""
        var page = ""
        if (at < bytes.size) {
            state = bytes[at].toInt() and 0xFF
            at += 1
            val groupText = short(DeviceProtocol.MAX_ACTION_NAME_BYTES)
            if (groupText != null) {
                group = DeviceProtocol.cleanName(groupText, DeviceProtocol.MAX_ACTION_NAME_BYTES)
                short(DeviceProtocol.MAX_ACTION_NAME_BYTES)?.let {
                    page = DeviceProtocol.cleanName(it, DeviceProtocol.MAX_ACTION_NAME_BYTES)
                }
            }
        }
        return Packet.HostActionResult(
            version, status, id,
            DeviceProtocol.cleanName(message, DeviceProtocol.MAX_ACTION_MESSAGE_BYTES), state, group, page
        )
    }

    /** `type 27` and 11 bytes; a higher version and bytes after the known fields are accepted. */
    private fun parseMouseEvent(bytes: ByteArray): Packet? {
        if (bytes.size < 1 + 11) return null
        val buffer = ByteBuffer.wrap(bytes, 1, bytes.size - 1).order(ByteOrder.LITTLE_ENDIAN)
        val version = buffer.get().toInt() and 0xFF
        if (version < 1) return null
        return Packet.MouseEvent(
            version = version,
            buttons = buffer.get().toInt() and 0xFF,
            dx = buffer.short.toInt(),
            dy = buffer.short.toInt(),
            wheelV = buffer.short.toInt(),
            wheelH = buffer.short.toInt(),
            flags = buffer.get().toInt() and 0xFF
        )
    }

    /**
     * `type 26`, `u8 version`, 16 bytes id, `u8 nameLen` + name, `u8 verLen` + version.
     * A higher version and bytes after the known fields are accepted; a packet cut short
     * of its name is dropped, a missing app version is read as empty.
     */
    private fun parseHostInfo(bytes: ByteArray): Packet? {
        if (bytes.size < 1 + 1 + 16 + 1) return null
        val version = bytes[1].toInt() and 0xFF
        if (version < 1) return null
        val id = DeviceProtocol.hex(bytes.copyOfRange(2, 18))
        val nameLen = bytes[18].toInt() and 0xFF
        var at = 19
        if (at + nameLen > bytes.size) return null
        val name = DeviceProtocol.cleanName(String(bytes, at, nameLen, Charsets.UTF_8))
        at += nameLen
        var appVersion = ""
        if (at < bytes.size) {
            val verLen = bytes[at].toInt() and 0xFF
            if (at + 1 + verLen <= bytes.size) {
                appVersion = DeviceProtocol.cleanName(String(bytes, at + 1, verLen, Charsets.UTF_8), 32)
                at += 1 + verLen
            } else {
                at = bytes.size
            }
        }
        // Optional: the PC's active keyboard layout, a Windows layout id of eight hex digits.
        var keyboardLayout = ""
        var os = 0
        var language = ""
        val installed = ArrayList<String>()
        if (at < bytes.size) {
            val layoutLen = bytes[at].toInt() and 0xFF
            if (layoutLen in 1..16 && at + 1 + layoutLen <= bytes.size) {
                keyboardLayout = hexId(String(bytes, at + 1, layoutLen, Charsets.US_ASCII))
            }
            // Optional: what the PC runs, one byte after the layout field (which may be empty).
            val osAt = at + 1 + layoutLen
            if (layoutLen <= 16 && osAt < bytes.size) {
                os = (bytes[osAt].toInt() and 0xFF).takeIf { it in 1..3 } ?: 0
                // Optional after it: the layout's language as a BCP-47 tag, then the installed
                // layouts, eight ASCII hex digits each. A part cut short is left out.
                val tagAt = osAt + 1
                if (tagAt < bytes.size) {
                    val tagLen = bytes[tagAt].toInt() and 0xFF
                    if (tagAt + 1 + tagLen <= bytes.size) {
                        val raw = String(bytes, tagAt + 1, tagLen, Charsets.US_ASCII)
                        if (tagLen <= 35 && raw.all { it.isLetterOrDigit() || it == '-' }) language = raw
                        val countAt = tagAt + 1 + tagLen
                        if (countAt < bytes.size) {
                            val count = bytes[countAt].toInt() and 0xFF
                            for (i in 0 until count) {
                                val start = countAt + 1 + i * 8
                                if (start + 8 > bytes.size) break
                                hexId(String(bytes, start, 8, Charsets.US_ASCII)).takeIf { it.isNotEmpty() }
                                    ?.let { if (it !in installed) installed.add(it) }
                            }
                        }
                    }
                }
            }
        }
        return Packet.HostInfo(version, id, name, appVersion, keyboardLayout, os, language, installed)
    }

    /** A layout id in lower case when it is hex digits only, else empty. */
    private fun hexId(raw: String): String {
        val lower = raw.lowercase()
        return if (lower.isNotEmpty() && lower.all { it in '0'..'9' || it in 'a'..'f' }) lower else ""
    }

    /** A packet cut short of what its counts announce is dropped; later bytes are ignored. */
    private fun parseDisplayCaps(bytes: ByteArray): Packet? {
        if (bytes.size < 1 + 17) return null
        val buffer = ByteBuffer.wrap(bytes, 1, bytes.size - 1).order(ByteOrder.LITTLE_ENDIAN)
        fun u8() = buffer.get().toInt() and 0xFF
        fun u16() = buffer.short.toInt() and 0xFFFF
        val version = u8()
        val currentWidth = u16()
        val currentHeight = u16()
        val currentHz = u16()
        val maxWidth = u16()
        val maxHeight = u16()
        val maxHz = u16()
        val densityDpi = u16()
        val hdrMask = u8()
        val codecCount = u8()
        if (buffer.remaining() < codecCount * 8 + 1) return null
        val codecs = List(codecCount) {
            Packet.DisplayCodec(u8(), u8() != 0, u16(), u16(), u16())
        }
        val modeCount = u8()
        if (buffer.remaining() < modeCount * 6) return null
        val modes = List(modeCount) { Packet.DisplayMode(u16(), u16(), u16()) }
        return Packet.DisplayCaps(
            version, currentWidth, currentHeight, currentHz, maxWidth, maxHeight, maxHz,
            densityDpi, hdrMask, codecs, modes
        )
    }

    private fun parseFrame(bytes: ByteArray): Packet? {
        if (bytes.size < 2) return null
        val meta = bytes[1].toInt() and 0xFF
        var offset = 2
        var timestamp: Long? = null
        if ((meta and 0x80) != 0) {
            if (bytes.size < offset + 8) return null
            val buffer = ByteBuffer.wrap(bytes, offset, 8).order(ByteOrder.LITTLE_ENDIAN)
            timestamp = buffer.long
            offset += 8
        }
        val keyframe = (meta and 0x01) != 0
        if (bytes.size <= offset) return Packet.Frame(byteArrayOf(), timestamp, keyframe)
        return Packet.Frame(bytes.copyOfRange(offset, bytes.size), timestamp, keyframe)
    }

    private fun parseConfigure(bytes: ByteArray): Packet? {
        if (bytes.size < 1 + 12) return null
        val buffer = ByteBuffer.wrap(bytes, 1, bytes.size - 1).order(ByteOrder.LITTLE_ENDIAN)
        val width = buffer.int
        val height = buffer.int
        val hostWidth: Int
        val hostHeight: Int
        val encoderId: Int
        if (buffer.remaining() >= 12) {
            hostWidth = buffer.int
            hostHeight = buffer.int
            encoderId = buffer.int
        } else {
            encoderId = buffer.int
            hostWidth = width
            hostHeight = height
        }

        var codecId: Int? = null
        var codecProfile = 0
        var codecLevel = 0
        var codecFlags = 0
        if (buffer.remaining() >= 4) {
            codecId = buffer.get().toInt() and 0xFF
            codecProfile = buffer.get().toInt() and 0xFF
            codecLevel = buffer.get().toInt() and 0xFF
            codecFlags = buffer.get().toInt() and 0xFF
        }

        return Packet.Configure(
            width = width,
            height = height,
            hostWidth = hostWidth,
            hostHeight = hostHeight,
            encoderId = encoderId,
            codecId = codecId,
            codecProfile = codecProfile,
            codecLevel = codecLevel,
            codecFlags = codecFlags
        )
    }

    private fun parseState(bytes: ByteArray): Packet? {
        if (bytes.size < 2) return null
        val code = bytes[1].toInt() and 0xFF
        return Packet.State(code)
    }

    private fun parseError(bytes: ByteArray): Packet? {
        if (bytes.size < 2) return null
        val code = bytes[1].toInt() and 0xFF
        return Packet.Error(code)
    }

    private fun parseFrameDone(bytes: ByteArray): Packet? {
        if (bytes.size < 1 + 4) return null
        val buffer = ByteBuffer.wrap(bytes, 1, bytes.size - 1).order(ByteOrder.LITTLE_ENDIAN)
        val encoderId = buffer.int
        return Packet.FrameDone(encoderId)
    }

    private fun parseCapabilities(bytes: ByteArray): Packet? {
        if (bytes.size < 1 + 8) return null
        val buffer = ByteBuffer.wrap(bytes, 1, bytes.size - 1).order(ByteOrder.LITTLE_ENDIAN)
        val codecMask = buffer.int
        val flags = buffer.int
        val refreshHz = if (buffer.remaining() >= 2) buffer.short.toInt() and 0xFFFF else null
        return Packet.Capabilities(codecMask, flags, refreshHz)
    }

    /** A `u16le` byte length followed by UTF-8 bytes; null when the payload is cut short. */
    private fun readString(buffer: ByteBuffer): String? {
        if (buffer.remaining() < 2) return null
        val length = buffer.short.toInt() and 0xFFFF
        if (buffer.remaining() < length) return null
        val raw = ByteArray(length)
        buffer.get(raw)
        return String(raw, Charsets.UTF_8)
    }

    /** Bytes after the known fields belong to a later version and are ignored. */
    private fun parseDeviceInfo(bytes: ByteArray): Packet? {
        if (bytes.size < 1 + 27) return null
        val buffer = ByteBuffer.wrap(bytes, 1, bytes.size - 1).order(ByteOrder.LITTLE_ENDIAN)
        val version = buffer.get().toInt() and 0xFF
        val deviceId = ByteArray(DeviceProtocol.DEVICE_ID_BYTES)
        buffer.get(deviceId)
        val capabilities = buffer.int
        val screenWidth = buffer.short.toInt() and 0xFFFF
        val screenHeight = buffer.short.toInt() and 0xFFFF
        val refreshHz = buffer.short.toInt() and 0xFFFF
        val name = readString(buffer) ?: return null
        val model = readString(buffer) ?: return null
        val appVersion = readString(buffer) ?: return null
        return Packet.DeviceInfo(
            version, deviceId, capabilities, screenWidth, screenHeight, refreshHz, name, model, appVersion
        )
    }

    private fun parseSetName(bytes: ByteArray): Packet? {
        val buffer = ByteBuffer.wrap(bytes, 1, bytes.size - 1).order(ByteOrder.LITTLE_ENDIAN)
        return readString(buffer)?.let { Packet.SetName(it) }
    }

    private fun parseProfileHeader(bytes: ByteArray): Packet.ProfileHeader? {
        if (bytes.size < 1 + 24) return null
        val buffer = ByteBuffer.wrap(bytes, 1, bytes.size - 1).order(ByteOrder.LITTLE_ENDIAN)
        return Packet.ProfileHeader(
            transferId = buffer.int,
            schemaVersion = buffer.short.toInt() and 0xFFFF,
            flags = buffer.short.toInt() and 0xFFFF,
            timestampMs = buffer.long,
            totalLen = buffer.int,
            crc32 = buffer.int.toLong() and 0xFFFFFFFFL
        )
    }

    private fun parseProfileChunk(bytes: ByteArray): Packet? {
        if (bytes.size < 1 + 8) return null
        val buffer = ByteBuffer.wrap(bytes, 1, bytes.size - 1).order(ByteOrder.LITTLE_ENDIAN)
        val transferId = buffer.int
        val offset = buffer.int
        return Packet.ProfileChunk(transferId, offset, bytes.copyOfRange(9, bytes.size))
    }

    private fun parseProfileAck(bytes: ByteArray): Packet? {
        if (bytes.size < 1 + 13) return null
        val buffer = ByteBuffer.wrap(bytes, 1, bytes.size - 1).order(ByteOrder.LITTLE_ENDIAN)
        return Packet.ProfileAck(
            transferId = buffer.int,
            status = buffer.get().toInt() and 0xFF,
            timestampMs = buffer.long
        )
    }
}
