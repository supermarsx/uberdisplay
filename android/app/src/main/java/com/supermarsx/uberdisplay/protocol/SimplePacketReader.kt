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
            else -> null
        }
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
