//! Device identity and profile sync packets (data types 18..=24).
//!
//! These are additions to the base protocol. A peer that does not know them ignores them: both
//! sides drop packets with an unknown data type, and support is advertised in the `flags` of
//! the `Capabilities` packet, which older peers send as 0.
//!
//! All integers are little endian. A string is a `u16` byte length followed by UTF-8 bytes.

use super::packets::PacketError;

pub const TYPE_DEVICE_INFO: u8 = 18;
pub const TYPE_SET_NAME: u8 = 19;
pub const TYPE_PROFILE_OFFER: u8 = 20;
pub const TYPE_PROFILE_CHUNK: u8 = 21;
pub const TYPE_PROFILE_PUSH: u8 = 22;
pub const TYPE_PROFILE_ACK: u8 = 23;
pub const TYPE_PROFILE_REQUEST: u8 = 24;

/// `Capabilities.flags`: the sender understands `DeviceInfo` and `SetName`.
pub const CAP_FLAG_DEVICE_INFO: u32 = 1 << 0;
/// `Capabilities.flags`: the sender understands the profile sync packets.
pub const CAP_FLAG_PROFILE_SYNC: u32 = 1 << 1;
/// The flags this host advertises.
pub const HOST_CAP_FLAGS: u32 = CAP_FLAG_DEVICE_INFO | CAP_FLAG_PROFILE_SYNC;

/// `DeviceInfo.capabilities` bits.
pub const DEVICE_CAP_SET_NAME: u32 = 1 << 0;
pub const DEVICE_CAP_PROFILE_SYNC: u32 = 1 << 1;
pub const DEVICE_CAP_TOUCH: u32 = 1 << 2;
pub const DEVICE_CAP_PEN: u32 = 1 << 3;
pub const DEVICE_CAP_KEYBOARD: u32 = 1 << 4;
pub const DEVICE_CAP_MACRO_PAD: u32 = 1 << 5;
pub const DEVICE_CAP_VIDEO: u32 = 1 << 6;

pub const DEVICE_INFO_VERSION: u8 = 1;
/// Longest friendly name on the wire, in UTF-8 bytes.
pub const MAX_NAME_BYTES: usize = 96;
/// Most profile bytes carried by one `ProfileChunk`.
pub const PROFILE_CHUNK_BYTES: usize = 8192;

pub const PROFILE_ACK_STORED: u8 = 0;
pub const PROFILE_ACK_SEND: u8 = 1;
pub const PROFILE_ACK_UP_TO_DATE: u8 = 2;
pub const PROFILE_ACK_NEWER_AVAILABLE: u8 = 3;
pub const PROFILE_ACK_SYNC_DISABLED: u8 = 4;
pub const PROFILE_ACK_REJECTED: u8 = 5;

/// What a device says about itself (Client -> Host).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfoPacket {
    pub version: u8,
    /// Random id the app generated on first run. Stable across reconnects and transports.
    pub device_id: [u8; 16],
    pub capabilities: u32,
    /// Native screen size in pixels and refresh rate in Hz; 0 when unknown.
    pub screen_width: u16,
    pub screen_height: u16,
    pub refresh_hz: u16,
    /// The name the user gave the device; empty when none.
    pub name: String,
    pub model: String,
    pub app_version: String,
}

impl DeviceInfoPacket {
    /// The device id as 32 lowercase hex digits.
    pub fn device_uid(&self) -> String {
        self.device_id.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

/// Header of a profile transfer, shared by `ProfileOffer` and `ProfilePush`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileHeader {
    /// Chosen by the sender; echoed in the chunks and the ack of this transfer.
    pub transfer_id: u32,
    /// Format version of the blob, defined by the client app.
    pub schema_version: u16,
    pub flags: u16,
    /// When the profile was last changed, in Unix milliseconds.
    pub timestamp_ms: u64,
    /// Blob size in bytes; 0 in an offer means "I have no profile".
    pub total_len: u32,
    /// CRC-32 (IEEE) of the whole blob.
    pub crc32: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileChunkPacket {
    pub transfer_id: u32,
    pub offset: u32,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileAckPacket {
    pub transfer_id: u32,
    pub status: u8,
    /// Timestamp of the profile the sender of the ack now holds; 0 when it holds none.
    pub timestamp_ms: u64,
}

/// The packets of this module a host sends, as a client would parse them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostDevicePacket {
    SetName(String),
    ProfilePush(ProfileHeader),
    ProfileChunk(ProfileChunkPacket),
    ProfileAck(ProfileAckPacket),
    ProfileRequest(u8),
}

struct Cursor<'a> {
    bytes: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], PacketError> {
        if self.bytes.len() < len {
            return Err(PacketError::PayloadTooShort);
        }
        let (head, tail) = self.bytes.split_at(len);
        self.bytes = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, PacketError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, PacketError> {
        let bytes = self.take(2)?;
        Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, PacketError> {
        let bytes = self.take(4)?;
        Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, PacketError> {
        let bytes = self.take(8)?;
        let mut raw = [0u8; 8];
        raw.copy_from_slice(bytes);
        Ok(u64::from_le_bytes(raw))
    }

    fn string(&mut self) -> Result<String, PacketError> {
        let len = self.u16()? as usize;
        Ok(String::from_utf8_lossy(self.take(len)?).into_owned())
    }
}

fn push_string(buffer: &mut Vec<u8>, text: &str, max_bytes: usize) {
    let text = truncate_utf8(text, max_bytes.min(u16::MAX as usize));
    buffer.extend_from_slice(&(text.len() as u16).to_le_bytes());
    buffer.extend_from_slice(text.as_bytes());
}

/// The longest prefix of `text` that fits in `max_bytes` without splitting a character.
pub fn truncate_utf8(text: &str, max_bytes: usize) -> &str {
    if text.len() <= max_bytes {
        return text;
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// CRC-32 as used by zip and `java.util.zip.CRC32` (IEEE 802.3, reflected).
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        crc ^= *byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

pub fn build_device_info_packet(packet: &DeviceInfoPacket) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(64);
    buffer.push(TYPE_DEVICE_INFO);
    buffer.push(packet.version);
    buffer.extend_from_slice(&packet.device_id);
    buffer.extend_from_slice(&packet.capabilities.to_le_bytes());
    buffer.extend_from_slice(&packet.screen_width.to_le_bytes());
    buffer.extend_from_slice(&packet.screen_height.to_le_bytes());
    buffer.extend_from_slice(&packet.refresh_hz.to_le_bytes());
    push_string(&mut buffer, &packet.name, MAX_NAME_BYTES);
    push_string(&mut buffer, &packet.model, MAX_NAME_BYTES);
    push_string(&mut buffer, &packet.app_version, MAX_NAME_BYTES);
    buffer
}

/// Parses a `DeviceInfo` payload (without the data type byte). Bytes after the known fields
/// belong to a later version and are ignored.
pub fn parse_device_info(payload: &[u8]) -> Result<DeviceInfoPacket, PacketError> {
    let mut cursor = Cursor { bytes: payload };
    let version = cursor.u8()?;
    let mut device_id = [0u8; 16];
    device_id.copy_from_slice(cursor.take(16)?);
    Ok(DeviceInfoPacket {
        version,
        device_id,
        capabilities: cursor.u32()?,
        screen_width: cursor.u16()?,
        screen_height: cursor.u16()?,
        refresh_hz: cursor.u16()?,
        name: cursor.string()?,
        model: cursor.string()?,
        app_version: cursor.string()?,
    })
}

pub fn build_set_name_packet(name: &str) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(3 + name.len());
    buffer.push(TYPE_SET_NAME);
    push_string(&mut buffer, name, MAX_NAME_BYTES);
    buffer
}

fn build_profile_header(data_type: u8, header: &ProfileHeader) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(25);
    buffer.push(data_type);
    buffer.extend_from_slice(&header.transfer_id.to_le_bytes());
    buffer.extend_from_slice(&header.schema_version.to_le_bytes());
    buffer.extend_from_slice(&header.flags.to_le_bytes());
    buffer.extend_from_slice(&header.timestamp_ms.to_le_bytes());
    buffer.extend_from_slice(&header.total_len.to_le_bytes());
    buffer.extend_from_slice(&header.crc32.to_le_bytes());
    buffer
}

pub fn build_profile_offer_packet(header: &ProfileHeader) -> Vec<u8> {
    build_profile_header(TYPE_PROFILE_OFFER, header)
}

pub fn build_profile_push_packet(header: &ProfileHeader) -> Vec<u8> {
    build_profile_header(TYPE_PROFILE_PUSH, header)
}

pub fn parse_profile_header(payload: &[u8]) -> Result<ProfileHeader, PacketError> {
    let mut cursor = Cursor { bytes: payload };
    Ok(ProfileHeader {
        transfer_id: cursor.u32()?,
        schema_version: cursor.u16()?,
        flags: cursor.u16()?,
        timestamp_ms: cursor.u64()?,
        total_len: cursor.u32()?,
        crc32: cursor.u32()?,
    })
}

pub fn build_profile_chunk_packet(transfer_id: u32, offset: u32, data: &[u8]) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(9 + data.len());
    buffer.push(TYPE_PROFILE_CHUNK);
    buffer.extend_from_slice(&transfer_id.to_le_bytes());
    buffer.extend_from_slice(&offset.to_le_bytes());
    buffer.extend_from_slice(data);
    buffer
}

pub fn parse_profile_chunk(payload: &[u8]) -> Result<ProfileChunkPacket, PacketError> {
    let mut cursor = Cursor { bytes: payload };
    Ok(ProfileChunkPacket {
        transfer_id: cursor.u32()?,
        offset: cursor.u32()?,
        data: cursor.bytes.to_vec(),
    })
}

pub fn build_profile_ack_packet(ack: &ProfileAckPacket) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(14);
    buffer.push(TYPE_PROFILE_ACK);
    buffer.extend_from_slice(&ack.transfer_id.to_le_bytes());
    buffer.push(ack.status);
    buffer.extend_from_slice(&ack.timestamp_ms.to_le_bytes());
    buffer
}

pub fn parse_profile_ack(payload: &[u8]) -> Result<ProfileAckPacket, PacketError> {
    let mut cursor = Cursor { bytes: payload };
    Ok(ProfileAckPacket {
        transfer_id: cursor.u32()?,
        status: cursor.u8()?,
        timestamp_ms: cursor.u64()?,
    })
}

pub fn build_profile_request_packet(reason: u8) -> Vec<u8> {
    vec![TYPE_PROFILE_REQUEST, reason]
}

/// Parses a host packet of this module the way a client does. Used by the in-memory test peer
/// and by a future PC receiver.
pub fn parse_host_device_packet(bytes: &[u8]) -> Result<HostDevicePacket, PacketError> {
    let (data_type, payload) = bytes.split_first().ok_or(PacketError::PayloadTooShort)?;
    match *data_type {
        TYPE_SET_NAME => {
            let mut cursor = Cursor { bytes: payload };
            cursor.string().map(HostDevicePacket::SetName)
        }
        TYPE_PROFILE_PUSH => parse_profile_header(payload).map(HostDevicePacket::ProfilePush),
        TYPE_PROFILE_CHUNK => parse_profile_chunk(payload).map(HostDevicePacket::ProfileChunk),
        TYPE_PROFILE_ACK => parse_profile_ack(payload).map(HostDevicePacket::ProfileAck),
        TYPE_PROFILE_REQUEST => {
            let mut cursor = Cursor { bytes: payload };
            cursor.u8().map(HostDevicePacket::ProfileRequest)
        }
        other => Err(PacketError::UnsupportedDataType(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::super::packets::{parse_client_packet, ClientPacket};
    use super::*;

    fn sample_info() -> DeviceInfoPacket {
        DeviceInfoPacket {
            version: DEVICE_INFO_VERSION,
            device_id: [
                0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC,
                0xDD, 0xEE, 0xFF,
            ],
            capabilities: DEVICE_CAP_SET_NAME | DEVICE_CAP_PROFILE_SYNC | DEVICE_CAP_PEN,
            screen_width: 2560,
            screen_height: 1600,
            refresh_hz: 120,
            name: "Desk tablet".to_string(),
            model: "samsung SM-X710".to_string(),
            app_version: "0.4.0".to_string(),
        }
    }

    #[test]
    fn crc32_matches_the_zip_check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn device_info_has_the_documented_layout() {
        let bytes = build_device_info_packet(&sample_info());
        assert_eq!(bytes[0], 18);
        assert_eq!(bytes[1], 1);
        assert_eq!(&bytes[2..18], &sample_info().device_id);
        assert_eq!(u32::from_le_bytes(bytes[18..22].try_into().unwrap()), 0b1011);
        assert_eq!(u16::from_le_bytes(bytes[22..24].try_into().unwrap()), 2560);
        assert_eq!(u16::from_le_bytes(bytes[24..26].try_into().unwrap()), 1600);
        assert_eq!(u16::from_le_bytes(bytes[26..28].try_into().unwrap()), 120);
        assert_eq!(u16::from_le_bytes(bytes[28..30].try_into().unwrap()), 11);
        assert_eq!(&bytes[30..41], b"Desk tablet");
    }

    #[test]
    fn device_info_round_trips_and_ignores_trailing_bytes() {
        let mut bytes = build_device_info_packet(&sample_info());
        bytes.extend_from_slice(&[9, 9, 9]);
        match parse_client_packet(&bytes).unwrap() {
            ClientPacket::DeviceInfo(info) => {
                assert_eq!(info, sample_info());
                assert_eq!(info.device_uid(), "00112233445566778899aabbccddeeff");
            }
            other => panic!("unexpected packet {other:?}"),
        }
    }

    #[test]
    fn truncated_device_info_is_rejected() {
        let bytes = build_device_info_packet(&sample_info());
        assert!(parse_client_packet(&bytes[..20]).is_err());
        assert!(parse_client_packet(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn set_name_is_length_prefixed_and_capped() {
        let bytes = build_set_name_packet("Sofa");
        assert_eq!(bytes, vec![19, 4, 0, b'S', b'o', b'f', b'a']);
        let long = "é".repeat(100);
        let bytes = build_set_name_packet(&long);
        let len = u16::from_le_bytes([bytes[1], bytes[2]]) as usize;
        assert_eq!(len, MAX_NAME_BYTES);
        assert!(std::str::from_utf8(&bytes[3..]).is_ok());
        assert_eq!(
            parse_host_device_packet(&build_set_name_packet("Sofa")).unwrap(),
            HostDevicePacket::SetName("Sofa".to_string())
        );
    }

    #[test]
    fn profile_packets_round_trip() {
        let header = ProfileHeader {
            transfer_id: 7,
            schema_version: 2,
            flags: 0,
            timestamp_ms: 1_800_000_000_123,
            total_len: 5,
            crc32: crc32(b"hello"),
        };
        let offer = build_profile_offer_packet(&header);
        assert_eq!(offer.len(), 25);
        assert_eq!(offer[0], 20);
        assert_eq!(
            parse_client_packet(&offer).unwrap(),
            ClientPacket::ProfileOffer(header)
        );
        assert_eq!(
            parse_host_device_packet(&build_profile_push_packet(&header)).unwrap(),
            HostDevicePacket::ProfilePush(header)
        );

        let chunk = build_profile_chunk_packet(7, 0, b"hello");
        assert_eq!(chunk[0], 21);
        assert_eq!(
            parse_client_packet(&chunk).unwrap(),
            ClientPacket::ProfileChunk(ProfileChunkPacket {
                transfer_id: 7,
                offset: 0,
                data: b"hello".to_vec(),
            })
        );

        let ack = ProfileAckPacket {
            transfer_id: 7,
            status: PROFILE_ACK_STORED,
            timestamp_ms: 42,
        };
        let bytes = build_profile_ack_packet(&ack);
        assert_eq!(bytes.len(), 14);
        assert_eq!(parse_client_packet(&bytes).unwrap(), ClientPacket::ProfileAck(ack));
        assert_eq!(
            parse_host_device_packet(&build_profile_request_packet(0)).unwrap(),
            HostDevicePacket::ProfileRequest(0)
        );
    }
}
