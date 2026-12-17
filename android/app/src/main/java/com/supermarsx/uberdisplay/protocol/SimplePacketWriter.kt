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
            else -> ByteArray(0)
        }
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
        buffer.put(if (packet.down) 1 else 0)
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
        val buffer = ByteBuffer.allocate(9).order(ByteOrder.LITTLE_ENDIAN)
        buffer.put(ProtocolDataTypes.CAPABILITIES.toByte())
        buffer.putInt(packet.codecMask)
        buffer.putInt(packet.flags)
        return buffer.array()
    }

    private fun clampToShort(value: Int): Short {
        return value.coerceIn(Short.MIN_VALUE.toInt(), Short.MAX_VALUE.toInt()).toShort()
    }
}
