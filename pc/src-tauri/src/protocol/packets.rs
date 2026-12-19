use thiserror::Error;

#[derive(Debug, Error)]
pub enum PacketError {
    #[error("packet payload too short")]
    PayloadTooShort,
    #[error("touch packet length mismatch")]
    TouchLengthMismatch,
    #[error("unsupported data type {0}")]
    UnsupportedDataType(u8),
}

#[derive(Debug, PartialEq)]
pub struct ConfigurePacket {
    pub width: i32,
    pub height: i32,
    pub host_width: i32,
    pub host_height: i32,
    pub encoder_id: i32,
    pub codec_id: Option<u8>,
    pub codec_profile: u8,
    pub codec_level: u8,
    pub codec_flags: u8,
}

#[derive(Debug, PartialEq)]
pub struct FramePacket<'a> {
    pub frame_meta: u8,
    pub timestamp_100ns: Option<u64>,
    pub h264_bytes: &'a [u8],
}

#[derive(Debug, PartialEq)]
pub struct TouchPoint {
    pub pointer_id: u8,
    pub down: bool,
    pub x: i16,
    pub y: i16,
    pub size: i16,
}

#[derive(Debug, PartialEq)]
pub struct TouchPacket {
    pub points: Vec<TouchPoint>,
}

#[derive(Debug, PartialEq)]
pub struct PenPacket {
    pub flags: u8,
    pub x: i16,
    pub y: i16,
    pub pressure: i16,
    pub rotation: i16,
    pub tilt: i16,
}

#[derive(Debug, PartialEq)]
pub struct KeyboardPacket {
    /// True for a press (`down` = 1) and for a keep-alive (`down` = 2).
    pub down: bool,
    pub key_index: i32,
    /// `down` = 2: the key is still held; nothing is injected (host flag
    /// `CAP_FLAG_KEY_KEEPALIVE`).
    pub keep_alive: bool,
}

/// `TextInput` (type 30): characters to type as they are, whatever layout the PC uses.
#[derive(Debug, PartialEq)]
pub struct TextInputPacket {
    pub version: u8,
    pub flags: u8,
    pub text: String,
}

#[derive(Debug, PartialEq)]
pub struct InputKeyPacket {
    pub down: bool,
    pub button_index: u8,
    pub action: i32,
}

#[derive(Debug, PartialEq)]
pub struct FrameDonePacket {
    pub encoder_id: i32,
}

#[derive(Debug, PartialEq)]
pub struct CapabilitiesPacket {
    pub codec_mask: u32,
    pub flags: u32,
}

#[derive(Debug, PartialEq)]
pub struct CommandPacket {
    pub command_id: i32,
}

/// `Command` id a client sends when its decoder needs a fresh keyframe (new surface, decode
/// error, dropped input).
pub const COMMAND_REQUEST_KEYFRAME: i32 = 1;

/// `frame_meta` bit 0: the payload is a keyframe that carries its parameter sets.
pub const FRAME_META_KEYFRAME: u8 = 0x01;
/// `frame_meta` bit 7: an 8-byte timestamp follows the meta byte.
pub const FRAME_META_TIMESTAMP: u8 = 0x80;

#[derive(Debug, PartialEq)]
pub enum ClientPacket {
    Touch(TouchPacket),
    Pen(PenPacket),
    Keyboard(KeyboardPacket),
    InputKey(InputKeyPacket),
    FrameDone(FrameDonePacket),
    Capabilities(CapabilitiesPacket),
    DeviceInfo(super::device::DeviceInfoPacket),
    ProfileOffer(super::device::ProfileHeader),
    ProfileChunk(super::device::ProfileChunkPacket),
    ProfileAck(super::device::ProfileAckPacket),
    DisplayCaps(super::device::DisplayCapsPacket),
    Mouse(crate::mouse_inject::MouseEventPacket),
    HostAction(super::host_action::HostActionPacket),
    Command(CommandPacket),
    TextInput(TextInputPacket),
}

pub fn build_state_packet(payload: &[u8]) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(1 + payload.len());
    buffer.push(0);
    buffer.extend_from_slice(payload);
    buffer
}

pub fn build_configure_packet(packet: ConfigurePacket) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(1 + 5 * 4 + 4);
    buffer.push(1);
    buffer.extend_from_slice(&packet.width.to_le_bytes());
    buffer.extend_from_slice(&packet.height.to_le_bytes());
    buffer.extend_from_slice(&packet.host_width.to_le_bytes());
    buffer.extend_from_slice(&packet.host_height.to_le_bytes());
    buffer.extend_from_slice(&packet.encoder_id.to_le_bytes());
    if let Some(codec_id) = packet.codec_id {
        buffer.push(codec_id);
        buffer.push(packet.codec_profile);
        buffer.push(packet.codec_level);
        buffer.push(packet.codec_flags);
    }
    buffer
}

pub fn build_frame_packet(packet: FramePacket<'_>) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(2 + packet.h264_bytes.len() + 8);
    buffer.push(3);
    let mut frame_meta = packet.frame_meta;
    if packet.timestamp_100ns.is_some() {
        frame_meta |= FRAME_META_TIMESTAMP;
    }
    buffer.push(frame_meta);
    if let Some(timestamp) = packet.timestamp_100ns {
        buffer.extend_from_slice(&timestamp.to_le_bytes());
    }
    buffer.extend_from_slice(packet.h264_bytes);
    buffer
}

pub fn build_capabilities_packet(packet: CapabilitiesPacket) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(1 + 8);
    buffer.push(17);
    buffer.extend_from_slice(&packet.codec_mask.to_le_bytes());
    buffer.extend_from_slice(&packet.flags.to_le_bytes());
    buffer
}

pub fn parse_client_packet(bytes: &[u8]) -> Result<ClientPacket, PacketError> {
    let (data_type, payload) = bytes.split_first().ok_or(PacketError::PayloadTooShort)?;

    match data_type {
        8 => parse_touch_packet(payload).map(ClientPacket::Touch),
        9 => parse_pen_packet(payload).map(ClientPacket::Pen),
        13 => parse_input_key_packet(payload).map(ClientPacket::InputKey),
        15 => parse_keyboard_packet(payload).map(ClientPacket::Keyboard),
        4 => parse_frame_done_packet(payload).map(ClientPacket::FrameDone),
        17 => parse_capabilities_packet(payload).map(ClientPacket::Capabilities),
        18 => super::device::parse_device_info(payload).map(ClientPacket::DeviceInfo),
        20 => super::device::parse_profile_header(payload).map(ClientPacket::ProfileOffer),
        21 => super::device::parse_profile_chunk(payload).map(ClientPacket::ProfileChunk),
        23 => super::device::parse_profile_ack(payload).map(ClientPacket::ProfileAck),
        25 => super::device::parse_display_caps(payload).map(ClientPacket::DisplayCaps),
        27 => crate::mouse_inject::parse_mouse_event(payload).map(ClientPacket::Mouse),
        28 => super::host_action::parse_host_action(payload).map(ClientPacket::HostAction),
        16 => parse_command_packet(payload).map(ClientPacket::Command),
        30 => parse_text_input_packet(payload).map(ClientPacket::TextInput),
        other => Err(PacketError::UnsupportedDataType(*other)),
    }
}

fn parse_touch_packet(payload: &[u8]) -> Result<TouchPacket, PacketError> {
    let (count, rest) = payload.split_first().ok_or(PacketError::PayloadTooShort)?;
    let expected_len = 1 + (*count as usize * 8);
    if payload.len() != expected_len {
        return Err(PacketError::TouchLengthMismatch);
    }

    let mut points = Vec::with_capacity(*count as usize);
    for chunk in rest.chunks_exact(8) {
        points.push(TouchPoint {
            pointer_id: chunk[0],
            down: chunk[1] != 0,
            x: i16::from_le_bytes([chunk[2], chunk[3]]),
            y: i16::from_le_bytes([chunk[4], chunk[5]]),
            size: i16::from_le_bytes([chunk[6], chunk[7]]),
        });
    }

    Ok(TouchPacket { points })
}

fn parse_pen_packet(payload: &[u8]) -> Result<PenPacket, PacketError> {
    if payload.len() != 11 {
        return Err(PacketError::PayloadTooShort);
    }

    Ok(PenPacket {
        flags: payload[0],
        x: i16::from_le_bytes([payload[1], payload[2]]),
        y: i16::from_le_bytes([payload[3], payload[4]]),
        pressure: i16::from_le_bytes([payload[5], payload[6]]),
        rotation: i16::from_le_bytes([payload[7], payload[8]]),
        tilt: i16::from_le_bytes([payload[9], payload[10]]),
    })
}

fn parse_keyboard_packet(payload: &[u8]) -> Result<KeyboardPacket, PacketError> {
    if payload.len() != 5 {
        return Err(PacketError::PayloadTooShort);
    }

    Ok(KeyboardPacket {
        down: payload[0] != 0,
        key_index: i32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]),
        keep_alive: payload[0] == 2,
    })
}

/// Most UTF-8 bytes one `TextInput` carries.
pub const MAX_TEXT_INPUT_BYTES: usize = 1024;

/// `u8 version` (1 or higher), `u8 flags`, `u16 byteLen` (at most 1024), UTF-8 text. Bytes
/// after the text are ignored; a packet shorter than `byteLen` says, or whose text is not
/// UTF-8, is dropped.
fn parse_text_input_packet(payload: &[u8]) -> Result<TextInputPacket, PacketError> {
    if payload.len() < 4 || payload[0] == 0 {
        return Err(PacketError::PayloadTooShort);
    }
    let len = u16::from_le_bytes([payload[2], payload[3]]) as usize;
    if len > MAX_TEXT_INPUT_BYTES {
        return Err(PacketError::PayloadTooShort);
    }
    let bytes = payload.get(4..4 + len).ok_or(PacketError::PayloadTooShort)?;
    let text = std::str::from_utf8(bytes).map_err(|_| PacketError::PayloadTooShort)?;
    Ok(TextInputPacket { version: payload[0], flags: payload[1], text: text.to_string() })
}

fn parse_input_key_packet(payload: &[u8]) -> Result<InputKeyPacket, PacketError> {
    if payload.len() != 6 {
        return Err(PacketError::PayloadTooShort);
    }

    Ok(InputKeyPacket {
        down: payload[0] != 0,
        button_index: payload[1],
        action: i32::from_le_bytes([payload[2], payload[3], payload[4], payload[5]]),
    })
}

fn parse_frame_done_packet(payload: &[u8]) -> Result<FrameDonePacket, PacketError> {
    if payload.len() != 4 {
        return Err(PacketError::PayloadTooShort);
    }

    Ok(FrameDonePacket {
        encoder_id: i32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]),
    })
}

fn parse_command_packet(payload: &[u8]) -> Result<CommandPacket, PacketError> {
    if payload.len() != 4 {
        return Err(PacketError::PayloadTooShort);
    }

    Ok(CommandPacket {
        command_id: i32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]),
    })
}

fn parse_capabilities_packet(payload: &[u8]) -> Result<CapabilitiesPacket, PacketError> {
    // Later protocol versions may append fields; the first eight bytes keep their meaning.
    if payload.len() < 8 {
        return Err(PacketError::PayloadTooShort);
    }

    Ok(CapabilitiesPacket {
        codec_mask: u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]),
        flags: u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_configure_packet() {
        let packet = build_configure_packet(ConfigurePacket {
            width: 1920,
            height: 1080,
            host_width: 2560,
            host_height: 1440,
            encoder_id: 7,
            codec_id: None,
            codec_profile: 0,
            codec_level: 0,
            codec_flags: 0,
        });

        assert_eq!(packet[0], 1);
        assert_eq!(i32::from_le_bytes(packet[1..5].try_into().unwrap()), 1920);
        assert_eq!(i32::from_le_bytes(packet[5..9].try_into().unwrap()), 1080);
        assert_eq!(i32::from_le_bytes(packet[9..13].try_into().unwrap()), 2560);
        assert_eq!(i32::from_le_bytes(packet[13..17].try_into().unwrap()), 1440);
        assert_eq!(i32::from_le_bytes(packet[17..21].try_into().unwrap()), 7);
    }

    #[test]
    fn builds_configure_packet_with_codec_extension() {
        let packet = build_configure_packet(ConfigurePacket {
            width: 1280,
            height: 720,
            host_width: 1280,
            host_height: 720,
            encoder_id: 3,
            codec_id: Some(2),
            codec_profile: 1,
            codec_level: 2,
            codec_flags: 0,
        });

        assert_eq!(packet[0], 1);
        assert_eq!(*packet.last().unwrap(), 0);
        assert_eq!(packet[21], 2);
    }

    #[test]
    fn builds_frame_packet_with_meta() {
        let packet = build_frame_packet(FramePacket {
            frame_meta: 2,
            timestamp_100ns: None,
            h264_bytes: &[0x01, 0x02],
        });

        assert_eq!(packet, vec![3, 2, 0x01, 0x02]);
    }

    #[test]
    fn builds_frame_packet_with_timestamp() {
        let packet = build_frame_packet(FramePacket {
            frame_meta: 0,
            timestamp_100ns: Some(42),
            h264_bytes: &[0xAA],
        });

        assert_eq!(packet[0], 3);
        assert_eq!(packet[1] & 0x80, 0x80);
        assert_eq!(
            u64::from_le_bytes(packet[2..10].try_into().unwrap()),
            42
        );
        assert_eq!(packet[10], 0xAA);
    }

    #[test]
    fn parses_touch_packet() {
        let payload = [
            2u8,
            1, 1, 10, 0, 20, 0, 30, 0,
            2, 0, 40, 0, 50, 0, 60, 0,
        ];
        let packet = parse_client_packet(&[8u8].iter().chain(payload.iter()).copied().collect::<Vec<_>>()).unwrap();

        match packet {
            ClientPacket::Touch(touch) => {
                assert_eq!(touch.points.len(), 2);
                assert_eq!(touch.points[0].pointer_id, 1);
                assert_eq!(touch.points[1].down, false);
            }
            _ => panic!("unexpected packet"),
        }
    }

    #[test]
    fn parses_pen_packet() {
        let payload = [1u8, 10, 0, 11, 0, 12, 0, 13, 0, 14, 0];
        let packet = parse_client_packet(&[9u8].iter().chain(payload.iter()).copied().collect::<Vec<_>>()).unwrap();

        match packet {
            ClientPacket::Pen(pen) => {
                assert_eq!(pen.flags, 1);
                assert_eq!(pen.pressure, 12);
            }
            _ => panic!("unexpected packet"),
        }
    }

    #[test]
    fn parses_keyboard_packet() {
        let payload = [1u8, 5, 0, 0, 0];
        let packet = parse_client_packet(&[15u8].iter().chain(payload.iter()).copied().collect::<Vec<_>>()).unwrap();

        assert_eq!(packet, ClientPacket::Keyboard(KeyboardPacket { down: true, key_index: 5, keep_alive: false }));
    }

    #[test]
    fn parses_keyboard_keep_alive_and_release() {
        let packet = parse_client_packet(&[15, 2, 59, 0, 0, 0]).unwrap();
        assert_eq!(packet, ClientPacket::Keyboard(KeyboardPacket { down: true, key_index: 59, keep_alive: true }));
        let packet = parse_client_packet(&[15, 0, 59, 0, 0, 0]).unwrap();
        assert_eq!(packet, ClientPacket::Keyboard(KeyboardPacket { down: false, key_index: 59, keep_alive: false }));
    }

    #[test]
    fn parses_text_input_packet() {
        // version 1, flags 0, 3 bytes: "a" and U+00E9.
        let packet = parse_client_packet(&[30, 1, 0, 3, 0, b'a', 0xC3, 0xA9, 0xFF]).unwrap();
        assert_eq!(packet, ClientPacket::TextInput(TextInputPacket { version: 1, flags: 0, text: "a\u{e9}".into() }));
        // Higher versions are read the same way.
        assert!(matches!(parse_client_packet(&[30, 2, 0, 1, 0, b'x']), Ok(ClientPacket::TextInput(_))));
        // Cut short, over 1024 bytes, not UTF-8, or version 0: dropped.
        assert!(parse_client_packet(&[30, 1, 0, 4, 0, b'a']).is_err());
        assert!(parse_client_packet(&[30, 1, 0, 0x01, 0x04]).is_err());
        assert!(parse_client_packet(&[30, 1, 0, 1, 0, 0xFF]).is_err());
        assert!(parse_client_packet(&[30, 0, 0, 1, 0, b'a']).is_err());
        assert!(parse_client_packet(&[30, 1, 0]).is_err());
    }

    #[test]
    fn parses_input_key_packet() {
        let payload = [1u8, 2, 9, 0, 0, 0];
        let packet = parse_client_packet(&[13u8].iter().chain(payload.iter()).copied().collect::<Vec<_>>()).unwrap();

        assert_eq!(
            packet,
            ClientPacket::InputKey(InputKeyPacket {
                down: true,
                button_index: 2,
                action: 9,
            })
        );
    }

    #[test]
    fn parses_frame_done_packet() {
        let payload = [7u8, 0, 0, 0];
        let packet = parse_client_packet(&[4u8].iter().chain(payload.iter()).copied().collect::<Vec<_>>()).unwrap();

        assert_eq!(
            packet,
            ClientPacket::FrameDone(FrameDonePacket { encoder_id: 7 })
        );
    }

    #[test]
    fn parses_capabilities_packet() {
        let payload = [1u8, 0, 0, 0, 2, 0, 0, 0];
        let packet = parse_client_packet(&[17u8].iter().chain(payload.iter()).copied().collect::<Vec<_>>()).unwrap();

        assert_eq!(
            packet,
            ClientPacket::Capabilities(CapabilitiesPacket {
                codec_mask: 1,
                flags: 2,
            })
        );
    }

    #[test]
    fn parses_capabilities_packet_with_appended_fields() {
        let payload = [3u8, 0, 0, 0, 0, 0, 0, 0, 0xAA, 0xBB];
        let packet = parse_client_packet(&[17u8].iter().chain(payload.iter()).copied().collect::<Vec<_>>()).unwrap();

        assert_eq!(
            packet,
            ClientPacket::Capabilities(CapabilitiesPacket {
                codec_mask: 3,
                flags: 0,
            })
        );
        assert!(parse_client_packet(&[17u8, 1, 0, 0]).is_err());
    }

    #[test]
    fn parses_keyframe_request_command() {
        let packet = parse_client_packet(&[16u8, 1, 0, 0, 0]).unwrap();

        assert_eq!(
            packet,
            ClientPacket::Command(CommandPacket {
                command_id: COMMAND_REQUEST_KEYFRAME,
            })
        );
        assert!(parse_client_packet(&[16u8, 1, 0]).is_err());
    }

    #[test]
    fn frame_packet_keeps_keyframe_flag_next_to_timestamp_flag() {
        let packet = build_frame_packet(FramePacket {
            frame_meta: FRAME_META_KEYFRAME,
            timestamp_100ns: Some(7),
            h264_bytes: &[0, 0, 0, 1, 0x65],
        });

        assert_eq!(packet[1], FRAME_META_KEYFRAME | FRAME_META_TIMESTAMP);
        assert_eq!(&packet[10..], &[0, 0, 0, 1, 0x65]);
    }
}
