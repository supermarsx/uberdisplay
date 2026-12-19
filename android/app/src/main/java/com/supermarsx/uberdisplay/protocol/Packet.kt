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
    /** [keepAlive]: `down` = 2, the key is still held (only to a host with `CAP_FLAG_KEY_KEEPALIVE`). */
    data class Keyboard(val keyCode: Int, val down: Boolean, val keepAlive: Boolean = false) : Packet()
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

    /** One video codec's best decoder: the largest picture it takes and how fast at that size. */
    data class DisplayCodec(
        /** The ids of `Configure.codecId` ([CodecConstants]). */
        val codecId: Int,
        val hardware: Boolean,
        val maxWidth: Int,
        val maxHeight: Int,
        val maxFpsAtMax: Int
    )

    data class DisplayMode(val width: Int, val height: Int, val hz: Int)

    /**
     * What this tablet's screen and decoders can do (Client -> Host, data type 25). Sizes are
     * in the device's natural orientation. [hdrMask]: bit 0 HDR10, bit 1 HLG, bit 2 HDR10+,
     * bit 3 Dolby Vision. At most 32 [modes] and 255 [codecs] go on the wire.
     */
    /** The PC's identity, sent after its `Capabilities`. [hostId] is 32 hex characters. */
    data class HostInfo(
        val version: Int,
        val hostId: String,
        val name: String,
        val appVersion: String,
        /** The PC's active keyboard layout as a Windows layout id (`00000407`); empty when not sent. */
        val keyboardLayout: String = "",
        /** What the PC runs: 1 Windows, 2 macOS, 3 Linux; 0 when not sent. */
        val os: Int = 0,
        /** The input language of that layout as a BCP-47 tag (`pt-PT`); empty when not sent. */
        val language: String = "",
        /** The layouts installed on the PC, as lower-case KLIDs; empty when not sent. */
        val installedLayouts: List<String> = emptyList()
    ) : Packet()

    data class DisplayCaps(
        val version: Int = DeviceProtocol.DISPLAY_CAPS_VERSION,
        val currentWidth: Int,
        val currentHeight: Int,
        val currentHz: Int,
        val maxWidth: Int,
        val maxHeight: Int,
        val maxHz: Int,
        val densityDpi: Int,
        val hdrMask: Int,
        val codecs: List<DisplayCodec>,
        val modes: List<DisplayMode>
    ) : Packet()

    /**
     * Relative pointer input (Client -> Host, data type 27). [buttons] is the full current
     * state (`DeviceProtocol.MOUSE_*`); [dx], [dy], [wheelV] and [wheelH] are `i16` on the
     * wire and are clamped when written; 120 wheel units are one notch.
     */
    data class MouseEvent(
        val version: Int = DeviceProtocol.MOUSE_EVENT_VERSION,
        val buttons: Int = 0,
        val dx: Int = 0,
        val dy: Int = 0,
        val wheelV: Int = 0,
        val wheelH: Int = 0,
        val flags: Int = 0
    ) : Packet()

    /**
     * A press of a button the host defined (Client -> Host, data type 28). Only the [id] of
     * the button travels; what it does is known to the host alone. [phase] is one of
     * `DeviceProtocol.HOST_ACTION_PRESS`, `_RELEASE` or `_REPEAT`.
     */
    data class HostAction(
        val version: Int = DeviceProtocol.HOST_ACTION_VERSION,
        val phase: Int = 0,
        val id: String = ""
    ) : Packet()

    /**
     * How a [HostAction] went (Host -> Client, data type 29). [status] is one of
     * `DeviceProtocol.HOST_RESULT_*`. The optional tail: [state] 1 or 2 for the two states
     * of a toggle button (0 otherwise), and the [group] and [page] of host-defined buttons
     * to show now. With an empty [id] the packet answers no press and only switches the page.
     */
    data class HostActionResult(
        val version: Int = DeviceProtocol.HOST_ACTION_VERSION,
        val status: Int = 0,
        val id: String = "",
        val message: String = "",
        val state: Int = 0,
        val group: String = "",
        val page: String = ""
    ) : Packet()

    /**
     * Characters for the host to type as they are, whatever its keyboard layout (Client ->
     * Host, data type 30). At most `DeviceProtocol.TEXT_INPUT_MAX_BYTES` bytes of UTF-8 go
     * on the wire; the writer cuts longer text at a character boundary.
     */
    data class TextInput(
        val version: Int = DeviceProtocol.TEXT_INPUT_VERSION,
        val flags: Int = 0,
        val text: String = ""
    ) : Packet()
}
