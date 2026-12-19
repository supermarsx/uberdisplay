package com.supermarsx.uberdisplay.protocol

import java.nio.ByteBuffer
import java.nio.ByteOrder

class SimplePacketWriter : PacketWriter {
    override fun write(packet: Packet): ByteArray {
        return when (packet) {
            is Packet.Touch -> writeTouch(packet)
            is Packet.Pen -> writePen(packet)
            is Packet.Keyboard -> writeKeyboard(packet)
            is Packet.Command -> writeCommand(packet)
            is Packet.FrameDone -> writeFrameDone(packet)
            is Packet.InputKey -> writeInputKey(packet)
            is Packet.InputConfig -> writeInputConfig(packet)
            is Packet.Capabilities -> writeCapabilities(packet)
            is Packet.DeviceInfo -> writeDeviceInfo(packet)
            is Packet.SetName -> writeSetName(packet)
            is Packet.ProfileOffer -> writeProfileHeader(ProtocolDataTypes.PROFILE_OFFER, packet.header)
            is Packet.ProfilePush -> writeProfileHeader(ProtocolDataTypes.PROFILE_PUSH, packet.header)
            is Packet.ProfileChunk -> writeProfileChunk(packet)
            is Packet.ProfileAck -> writeProfileAck(packet)
            is Packet.ProfileRequest ->
                byteArrayOf(ProtocolDataTypes.PROFILE_REQUEST.toByte(), packet.reason.toByte())
            is Packet.DisplayCaps -> writeDisplayCaps(packet)
            is Packet.MouseEvent -> writeMouseEvent(packet)
            is Packet.HostAction -> writeHostAction(packet)
            is Packet.TextInput -> writeTextInput(packet)
            else -> ByteArray(0)
        }
    }

    private fun writeTextInput(packet: Packet.TextInput): ByteArray {
        var text = packet.text.toByteArray(Charsets.UTF_8)
        if (text.size > DeviceProtocol.TEXT_INPUT_MAX_BYTES) {
            // Never split a character: back up over UTF-8 continuation bytes.
            var end = DeviceProtocol.TEXT_INPUT_MAX_BYTES
            while (end > 0 && (text[end].toInt() and 0xC0) == 0x80) end--
            text = text.copyOf(end)
        }
        val buffer = ByteBuffer.allocate(5 + text.size).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.TEXT_INPUT.toByte())
        buffer.put(packet.version.toByte())
        buffer.put(packet.flags.toByte())
        buffer.putShort(text.size.toShort())
        buffer.put(text)
        return buffer.array()
    }

    /** `type 28`, version, phase, `u8 idLen`, id. Nothing is written for an id that names no button. */
    private fun writeHostAction(packet: Packet.HostAction): ByteArray {
        if (!DeviceProtocol.isActionId(packet.id)) return ByteArray(0)
        val id = packet.id.toByteArray(Charsets.US_ASCII)
        val buffer = ByteBuffer.allocate(4 + id.size)
        buffer.put(ProtocolDataTypes.HOST_ACTION.toByte())
        buffer.put(packet.version.toByte())
        buffer.put(packet.phase.toByte())
        buffer.put(id.size.toByte())
        buffer.put(id)
        return buffer.array()
    }

    private fun writeMouseEvent(packet: Packet.MouseEvent): ByteArray {
        val buffer = ByteBuffer.allocate(12).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.MOUSE_EVENT.toByte())
        buffer.put(packet.version.toByte())
        buffer.put(packet.buttons.toByte())
        buffer.putShort(clampToShort(packet.dx))
        buffer.putShort(clampToShort(packet.dy))
        buffer.putShort(clampToShort(packet.wheelV))
        buffer.putShort(clampToShort(packet.wheelH))
        buffer.put(packet.flags.toByte())
        return buffer.array()
    }

    private fun writeDisplayCaps(packet: Packet.DisplayCaps): ByteArray {
        val codecs = packet.codecs.take(0xFF)
        val modes = packet.modes.take(DeviceProtocol.MAX_DISPLAY_MODES)
        val buffer = ByteBuffer.allocate(18 + codecs.size * 8 + 1 + modes.size * 6)
            .order(ByteOrder.LITTLE_ENDIAN)
        fun u16(value: Int) = buffer.putShort(value.coerceIn(0, 0xFFFF).toShort())
        buffer.put(ProtocolDataTypes.DISPLAY_CAPS.toByte())
        buffer.put(packet.version.toByte())
        u16(packet.currentWidth)
        u16(packet.currentHeight)
        u16(packet.currentHz)
        u16(packet.maxWidth)
        u16(packet.maxHeight)
        u16(packet.maxHz)
        u16(packet.densityDpi)
        buffer.put(packet.hdrMask.toByte())
        buffer.put(codecs.size.toByte())
        for (codec in codecs) {
            buffer.put(codec.codecId.toByte())
            buffer.put(if (codec.hardware) 1 else 0)
            u16(codec.maxWidth)
            u16(codec.maxHeight)
            u16(codec.maxFpsAtMax)
        }
        buffer.put(modes.size.toByte())
        for (mode in modes) {
            u16(mode.width)
            u16(mode.height)
            u16(mode.hz)
        }
        return buffer.array()
    }

    private fun writeTouch(packet: Packet.Touch): ByteArray {
        val count = packet.points.size
        val buffer = ByteBuffer.allocate(2 + count * 8).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.TOUCH.toByte())
        buffer.put(count.toByte())
        for (point in packet.points) {
            buffer.put(point.pointerId.toByte())
            buffer.put(if (point.down) 1 else 0)
            buffer.putShort(clampToShort(point.x))
            buffer.putShort(clampToShort(point.y))
            buffer.putShort(clampToShort(point.size))
        }
        return buffer.array()
    }

    private fun writePen(packet: Packet.Pen): ByteArray {
        val buffer = ByteBuffer.allocate(2 + 5 * Short.SIZE_BYTES).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.PEN.toByte())
        buffer.put(packet.flags.toByte())
        buffer.putShort(clampToShort(packet.x))
        buffer.putShort(clampToShort(packet.y))
        buffer.putShort(clampToShort(packet.pressure))
        buffer.putShort(clampToShort(packet.rotation))
        buffer.putShort(clampToShort(packet.tilt))
        return buffer.array()
    }

    private fun writeKeyboard(packet: Packet.Keyboard): ByteArray {
        val buffer = ByteBuffer.allocate(6).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.KEYBOARD.toByte())
        buffer.put(if (packet.keepAlive) 2 else if (packet.down) 1 else 0)
        buffer.putInt(packet.keyCode)
        return buffer.array()
    }

    private fun writeCommand(packet: Packet.Command): ByteArray {
        val buffer = ByteBuffer.allocate(5).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.COMMAND.toByte())
        buffer.putInt(packet.commandId)
        return buffer.array()
    }

    private fun writeFrameDone(packet: Packet.FrameDone): ByteArray {
        val buffer = ByteBuffer.allocate(5).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.FRAME_DONE.toByte())
        buffer.putInt(packet.encoderId)
        return buffer.array()
    }

    private fun writeInputKey(packet: Packet.InputKey): ByteArray {
        val buffer = ByteBuffer.allocate(7).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.INPUT_KEY.toByte())
        buffer.put(if (packet.down) 1 else 0)
        buffer.put(packet.buttonIndex.toByte())
        buffer.putInt(packet.actionId)
        return buffer.array()
    }

    private fun writeInputConfig(packet: Packet.InputConfig): ByteArray {
        val buffer = ByteBuffer.allocate(5).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.INPUT_CONFIG.toByte())
        buffer.putInt(packet.buttonFunction)
        return buffer.array()
    }

    private fun writeCapabilities(packet: Packet.Capabilities): ByteArray {
        val refreshHz = packet.refreshHz
        val buffer = ByteBuffer.allocate(if (refreshHz == null) 9 else 11).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.CAPABILITIES.toByte())
        buffer.putInt(packet.codecMask)
        buffer.putInt(packet.flags)
        if (refreshHz != null) {
            buffer.putShort(refreshHz.coerceIn(0, 0xFFFF).toShort())
        }
        return buffer.array()
    }

    private fun writeDeviceInfo(packet: Packet.DeviceInfo): ByteArray {
        val name = DeviceProtocol.wireString(packet.name)
        val model = DeviceProtocol.wireString(packet.model)
        val appVersion = DeviceProtocol.wireString(packet.appVersion)
        val buffer = ByteBuffer.allocate(28 + 6 + name.size + model.size + appVersion.size)
            .order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.DEVICE_INFO.toByte())
        buffer.put(packet.version.toByte())
        // Always 16 bytes on the wire, whatever was handed in.
        buffer.put(packet.deviceId.copyOf(DeviceProtocol.DEVICE_ID_BYTES))
        buffer.putInt(packet.capabilities)
        buffer.putShort(packet.screenWidth.coerceIn(0, 0xFFFF).toShort())
        buffer.putShort(packet.screenHeight.coerceIn(0, 0xFFFF).toShort())
        buffer.putShort(packet.refreshHz.coerceIn(0, 0xFFFF).toShort())
        for (text in arrayOf(name, model, appVersion)) {
            buffer.putShort(text.size.toShort())
            buffer.put(text)
        }
        return buffer.array()
    }

    private fun writeSetName(packet: Packet.SetName): ByteArray {
        val name = DeviceProtocol.wireString(packet.name)
        val buffer = ByteBuffer.allocate(3 + name.size).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.SET_NAME.toByte())
        buffer.putShort(name.size.toShort())
        buffer.put(name)
        return buffer.array()
    }

    private fun writeProfileHeader(dataType: Int, header: Packet.ProfileHeader): ByteArray {
        val buffer = ByteBuffer.allocate(25).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(dataType.toByte())
        buffer.putInt(header.transferId)
        buffer.putShort(header.schemaVersion.toShort())
        buffer.putShort(header.flags.toShort())
        buffer.putLong(header.timestampMs)
        buffer.putInt(header.totalLen)
        buffer.putInt(header.crc32.toInt())
        return buffer.array()
    }

    private fun writeProfileChunk(packet: Packet.ProfileChunk): ByteArray {
        val buffer = ByteBuffer.allocate(9 + packet.data.size).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.PROFILE_CHUNK.toByte())
        buffer.putInt(packet.transferId)
        buffer.putInt(packet.offset)
        buffer.put(packet.data)
        return buffer.array()
    }

    private fun writeProfileAck(packet: Packet.ProfileAck): ByteArray {
        val buffer = ByteBuffer.allocate(14).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.PROFILE_ACK.toByte())
        buffer.putInt(packet.transferId)
        buffer.put(packet.status.toByte())
        buffer.putLong(packet.timestampMs)
        return buffer.array()
    }

    private fun clampToShort(value: Int): Short {
        return value.coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt()).toShort()
    }
}
