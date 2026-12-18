package com.supermarsx.uberdisplay.protocol

sealed class Packet {
    data class State(val code: Int) : Packet()
    data class Configure(
        val width: Int,
        val height: Int,
        val hostWidth: Int,
        val hostHeight: Int,
        val encoderId: Int,
        val codecId: Int? = null,
        val codecProfile: Int = 0,
        val codecLevel: Int = 0,
        val codecFlags: Int = 0
    ) : Packet()
    /** [keyframe] is bit 0 of the wire `frame_meta` byte; hosts that never set it send false. */
    data class Frame(
        val data: ByteArray,
        val timestamp100ns: Long? = null,
        val keyframe: Boolean = false
    ) : Packet()
    data class FrameDone(val encoderId: Int) : Packet()
    data class TouchPoint(
        val pointerId: Int,
        val down: Boolean,
        val x: Int,
        val y: Int,
        val size: Int
    )
    data class Touch(val points: List<TouchPoint>) : Packet()
    data class Pen(
        val flags: Int,
        val x: Int,
        val y: Int,
        val pressure: Int,
        val rotation: Int,
        val tilt: Int
    ) : Packet()
    data class Keyboard(val keyCode: Int, val down: Boolean) : Packet()
    data class Command(val commandId: Int) : Packet()
    data class InputKey(val down: Boolean, val buttonIndex: Int, val actionId: Int) : Packet()
    data class InputConfig(val buttonFunction: Int) : Packet()
    data class Error(val code: Int) : Packet()
    /**
     * [refreshHz] is the optional trailing `u16le`: the refresh rate of the client's display
     * in Hz, 0 when unknown. Null leaves the field off the wire.
     */
    data class Capabilities(val codecMask: Int, val flags: Int, val refreshHz: Int? = null) : Packet()

    /**
     * Who this tablet is (Client -> Host). [deviceId] is 16 bytes; a string longer than 96
     * UTF-8 bytes is cut at a character boundary when written.
     */
    class DeviceInfo(
        val version: Int,
        val deviceId: ByteArray,
        val capabilities: Int,
        val screenWidth: Int,
        val screenHeight: Int,
        val refreshHz: Int,
        val name: String,
        val model: String,
        val appVersion: String
    ) : Packet()

    /** The host gives this tablet a friendly name (Host -> Client). */
    data class SetName(val name: String) : Packet()

    /**
     * Header shared by [ProfileOffer] and [ProfilePush]. [transferId] and [totalLen] hold the
     * wire `u32` bits; [crc32] is the unsigned value, as `java.util.zip.CRC32` gives it.
     */
    data class ProfileHeader(
        val transferId: Int,
        val schemaVersion: Int,
        val flags: Int = 0,
        val timestampMs: Long,
        val totalLen: Int,
        val crc32: Long
    )

    data class ProfileOffer(val header: ProfileHeader) : Packet()
    data class ProfilePush(val header: ProfileHeader) : Packet()
    class ProfileChunk(val transferId: Int, val offset: Int, val data: ByteArray) : Packet()
    data class ProfileAck(val transferId: Int, val status: Int, val timestampMs: Long) : Packet()
    data class ProfileRequest(val reason: Int) : Packet()
}
