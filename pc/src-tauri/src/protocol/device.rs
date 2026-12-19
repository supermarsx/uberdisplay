//! Device identity, profile sync and display capability packets (data types 18..=25).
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
pub const TYPE_DISPLAY_CAPS: u8 = 25;

/// `Capabilities.flags`: the sender understands `DeviceInfo` and `SetName`.
pub const CAP_FLAG_DEVICE_INFO: u32 = 1 << 0;
/// `Capabilities.flags`: the sender understands the profile sync packets.
pub const CAP_FLAG_PROFILE_SYNC: u32 = 1 << 1;
/// `Capabilities.flags`: the sender understands `DisplayCaps`. A device sends that packet
/// right after its `DeviceInfo`, and only to a host that set this flag.
pub const CAP_FLAG_DISPLAY_CAPS: u32 = 1 << 2;
/// The flags this host advertises.
/// Host flag: the host accepts `MouseEvent` (type 27), the device's Touchpad mode.
pub const CAP_FLAG_MOUSE_EVENT: u32 = 1 << 3;
/// Device flag (in the `Capabilities` the device sends): it understands `HostInfo` (type 26).
/// Bit 2 in the other direction means "the host wants `DisplayCaps`"; a device never sets
/// that meaning, so the bit is free in its own packets.
pub const DEVICE_FLAG_HOST_INFO: u32 = 1 << 2;
/// In the device's flags: the `x`/`y` of its `Touch` and `Pen` packets are relative to the
/// picture as it shows it, not to its whole screen. The host must not compensate for the
/// device's bars itself.
pub const DEVICE_FLAG_PICTURE_RECT: u32 = 1 << 3;
/// Host flag: the host takes `HostAction` (type 28) and answers with `HostActionResult`
/// (type 29): buttons the owner defined on the PC. A device sends `HostAction` only to a host
/// that set this flag.
pub const CAP_FLAG_HOST_ACTIONS: u32 = 1 << 4;
/// Host flag: the host takes `TextInput` (type 30) and types its characters as Unicode.
pub const CAP_FLAG_TEXT_INPUT: u32 = 1 << 5;
/// Host flag: the host takes `Keyboard` with `down` = 2, "this key is still held", which it
/// injects nothing for and which keeps its key watchdog from releasing the key. A device sends
/// that form only to a host that set this flag; an older host would read it as a press.
pub const CAP_FLAG_KEY_KEEPALIVE: u32 = 1 << 6;
pub const HOST_CAP_FLAGS: u32 = CAP_FLAG_DEVICE_INFO
    | CAP_FLAG_PROFILE_SYNC
    | CAP_FLAG_DISPLAY_CAPS
    | CAP_FLAG_MOUSE_EVENT
    | CAP_FLAG_HOST_ACTIONS
    | CAP_FLAG_TEXT_INPUT
    | CAP_FLAG_KEY_KEEPALIVE;

pub const TYPE_HOST_INFO: u8 = 26;
pub const HOST_INFO_VERSION: u8 = 1;
/// Longest host name in bytes of UTF-8.
pub const MAX_HOST_NAME_BYTES: usize = 96;

/// The longest prefix of `text` that fits `max` bytes without cutting a character.
fn utf8_prefix(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// `HostInfo` (Host -> Client): `u8 version=1; 16 bytes hostId; u8 nameLen + UTF-8 name
/// (at most 96 bytes); u8 verLen + UTF-8 app version`. With its `data_type` byte.
pub fn build_host_info_packet(host_id: &[u8; 16], name: &str, app_version: &str) -> Vec<u8> {
    build_host_info_packet_with(host_id, name, app_version, None)
}

/// What `HostInfo` says about the PC's keyboard (its optional tail, spec.md §7.5 `HostInfo`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostKeyboard {
    /// The layout active in the foreground window as a Windows layout id (KLID), eight
    /// upper-case hex digits such as `00000816`; empty when unknown.
    pub klid: String,
    /// What the PC runs: 1 Windows, 2 macOS, 3 Linux, 0 unknown.
    pub os: u8,
    /// The input language of that layout as a BCP-47 tag (`pt-PT`); empty when unknown.
    pub language: String,
    /// Every layout installed on the PC, as KLIDs, at most `MAX_HOST_LAYOUTS`.
    pub installed: Vec<String>,
}

pub const HOST_OS_WINDOWS: u8 = 1;
pub const HOST_OS_MACOS: u8 = 2;
pub const HOST_OS_LINUX: u8 = 3;
/// Most installed layouts `HostInfo` lists.
pub const MAX_HOST_LAYOUTS: usize = 32;
/// Longest language tag `HostInfo` carries.
pub const MAX_LANGUAGE_TAG: usize = 35;

/// A KLID as it goes on the wire: exactly eight hex digits, else nothing.
fn wire_klid(klid: &str) -> Option<&str> {
    (klid.len() == 8 && klid.bytes().all(|b| b.is_ascii_hexdigit())).then_some(klid)
}

/// `HostInfo` with the keyboard tail when `keyboard` is given: after the app version
/// `u8 layoutLen` + KLID (ASCII, 0 or 8 bytes), `u8 os`, `u8 tagLen` + BCP-47 tag (ASCII, at
/// most 35 bytes), `u8 count` + `count` KLIDs of 8 ASCII bytes each (at most 32).
pub fn build_host_info_packet_with(
    host_id: &[u8; 16],
    name: &str,
    app_version: &str,
    keyboard: Option<&HostKeyboard>,
) -> Vec<u8> {
    let name = utf8_prefix(name, MAX_HOST_NAME_BYTES);
    let version = utf8_prefix(app_version, 255);
    let mut out = vec![TYPE_HOST_INFO, HOST_INFO_VERSION];
    out.extend_from_slice(host_id);
    out.push(name.len() as u8);
    out.extend_from_slice(name.as_bytes());
    out.push(version.len() as u8);
    out.extend_from_slice(version.as_bytes());
    if let Some(keyboard) = keyboard {
        let klid = wire_klid(&keyboard.klid).unwrap_or("");
        out.push(klid.len() as u8);
        out.extend_from_slice(klid.as_bytes());
        out.push(keyboard.os);
        let tag: String = keyboard
            .language
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
            .take(MAX_LANGUAGE_TAG)
            .collect();
        out.push(tag.len() as u8);
        out.extend_from_slice(tag.as_bytes());
        let installed: Vec<&str> =
            keyboard.installed.iter().filter_map(|klid| wire_klid(klid)).take(MAX_HOST_LAYOUTS).collect();
        out.push(installed.len() as u8);
        for klid in installed {
            out.extend_from_slice(klid.as_bytes());
        }
    }
    out
}

/// Reads the keyboard tail of a `HostInfo` payload (after the `data_type` byte), as a device
/// does. `None` when the packet has no tail; a tail cut short keeps what came before the cut.
pub fn parse_host_keyboard(payload: &[u8]) -> Option<HostKeyboard> {
    let name_len = *payload.get(17)? as usize;
    let version_len = *payload.get(18 + name_len)? as usize;
    let mut at = 19 + name_len + version_len;
    let layout_len = *payload.get(at)? as usize;
    let mut keyboard = HostKeyboard::default();
    keyboard.klid = String::from_utf8_lossy(payload.get(at + 1..at + 1 + layout_len)?).into_owned();
    at += 1 + layout_len;
    let Some(os) = payload.get(at) else { return Some(keyboard) };
    keyboard.os = *os;
    at += 1;
    let Some(&tag_len) = payload.get(at) else { return Some(keyboard) };
    let Some(tag) = payload.get(at + 1..at + 1 + tag_len as usize) else { return Some(keyboard) };
    keyboard.language = String::from_utf8_lossy(tag).into_owned();
    at += 1 + tag_len as usize;
    let Some(&count) = payload.get(at) else { return Some(keyboard) };
    for index in 0..count as usize {
        let start = at + 1 + index * 8;
        let Some(klid) = payload.get(start..start + 8) else { break };
        keyboard.installed.push(String::from_utf8_lossy(klid).into_owned());
    }
    Some(keyboard)
}

/// Reads a `HostInfo` payload (after the `data_type` byte) the way a device does: host id,
/// name, app version. Later versions and trailing bytes are accepted.
pub fn parse_host_info(payload: &[u8]) -> Option<([u8; 16], String, String)> {
    let host_id: [u8; 16] = payload.get(1..17)?.try_into().ok()?;
    let name_len = *payload.get(17)? as usize;
    let name = payload.get(18..18 + name_len)?;
    let version_len = *payload.get(18 + name_len)? as usize;
    let version = payload.get(19 + name_len..19 + name_len + version_len)?;
    Some((host_id, String::from_utf8_lossy(name).into_owned(), String::from_utf8_lossy(version).into_owned()))
}

pub const DISPLAY_CAPS_VERSION: u8 = 1;
/// Most display modes a `DisplayCaps` may list.
pub const MAX_DISPLAY_MODES: usize = 32;
/// `DisplayCaps.hdr_mask` bits.
pub const HDR_HDR10: u8 = 1 << 0;
pub const HDR_HLG: u8 = 1 << 1;
pub const HDR_HDR10_PLUS: u8 = 1 << 2;
pub const HDR_DOLBY_VISION: u8 = 1 << 3;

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

/// What one of the device's video decoders can take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecoderCaps {
    /// Codec id as in `Configure` (1 H.264, 2 H.265, 3 AV1, ...).
    pub codec_id: u8,
    /// The decoder is a hardware one.
    pub hardware: bool,
    pub max_width: u16,
    pub max_height: u16,
    /// Frame rate the decoder reaches at its largest size; 0 when unknown.
    pub max_fps_at_max: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayModeCaps {
    pub width: u16,
    pub height: u16,
    pub refresh_hz: u16,
}

/// What a device's screen and decoders can do (Client -> Host, data type 25). Sent right
/// after `DeviceInfo`, only to a host whose `Capabilities.flags` has `CAP_FLAG_DISPLAY_CAPS`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayCapsPacket {
    pub version: u8,
    /// The mode the screen runs in now.
    pub current_width: u16,
    pub current_height: u16,
    pub current_hz: u16,
    /// The largest mode the screen can run in.
    pub max_width: u16,
    pub max_height: u16,
    pub max_hz: u16,
    pub density_dpi: u16,
    /// `HDR_*` bits.
    pub hdr_mask: u8,
    pub codecs: Vec<DecoderCaps>,
    pub modes: Vec<DisplayModeCaps>,
}

impl DisplayCapsPacket {
    /// The names of the HDR formats in `hdr_mask`, in bit order.
    pub fn hdr_names(&self) -> Vec<&'static str> {
        [
            (HDR_HDR10, "HDR10"),
            (HDR_HLG, "HLG"),
            (HDR_HDR10_PLUS, "HDR10+"),
            (HDR_DOLBY_VISION, "Dolby Vision"),
        ]
        .into_iter()
        .filter(|(bit, _)| self.hdr_mask & bit != 0)
        .map(|(_, name)| name)
        .collect()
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

pub fn build_display_caps_packet(packet: &DisplayCapsPacket) -> Vec<u8> {
    let codecs = &packet.codecs[..packet.codecs.len().min(u8::MAX as usize)];
    let modes = &packet.modes[..packet.modes.len().min(MAX_DISPLAY_MODES)];
    let mut buffer = Vec::with_capacity(19 + codecs.len() * 8 + modes.len() * 6);
    buffer.push(TYPE_DISPLAY_CAPS);
    buffer.push(packet.version);
    for value in [
        packet.current_width,
        packet.current_height,
        packet.current_hz,
        packet.max_width,
        packet.max_height,
        packet.max_hz,
        packet.density_dpi,
    ] {
        buffer.extend_from_slice(&value.to_le_bytes());
    }
    buffer.push(packet.hdr_mask);
    buffer.push(codecs.len() as u8);
    for codec in codecs {
        buffer.push(codec.codec_id);
        buffer.push(codec.hardware as u8);
        buffer.extend_from_slice(&codec.max_width.to_le_bytes());
        buffer.extend_from_slice(&codec.max_height.to_le_bytes());
        buffer.extend_from_slice(&codec.max_fps_at_max.to_le_bytes());
    }
    buffer.push(modes.len() as u8);
    for mode in modes {
        buffer.extend_from_slice(&mode.width.to_le_bytes());
        buffer.extend_from_slice(&mode.height.to_le_bytes());
        buffer.extend_from_slice(&mode.refresh_hz.to_le_bytes());
    }
    buffer
}

/// Parses a `DisplayCaps` payload (without the data type byte). A higher version is read by
/// its version 1 fields; bytes after them are ignored. A mode count above the limit of 32 is
/// read up to the limit.
pub fn parse_display_caps(payload: &[u8]) -> Result<DisplayCapsPacket, PacketError> {
    let mut cursor = Cursor { bytes: payload };
    let version = cursor.u8()?;
    let current_width = cursor.u16()?;
    let current_height = cursor.u16()?;
    let current_hz = cursor.u16()?;
    let max_width = cursor.u16()?;
    let max_height = cursor.u16()?;
    let max_hz = cursor.u16()?;
    let density_dpi = cursor.u16()?;
    let hdr_mask = cursor.u8()?;
    let codec_count = cursor.u8()? as usize;
    let mut codecs = Vec::with_capacity(codec_count);
    for _ in 0..codec_count {
        codecs.push(DecoderCaps {
            codec_id: cursor.u8()?,
            hardware: cursor.u8()? != 0,
            max_width: cursor.u16()?,
            max_height: cursor.u16()?,
            max_fps_at_max: cursor.u16()?,
        });
    }
    let mode_count = cursor.u8()? as usize;
    let mut modes = Vec::with_capacity(mode_count.min(MAX_DISPLAY_MODES));
    for index in 0..mode_count {
        let mode = DisplayModeCaps {
            width: cursor.u16()?,
            height: cursor.u16()?,
            refresh_hz: cursor.u16()?,
        };
        if index < MAX_DISPLAY_MODES {
            modes.push(mode);
        }
    }
    Ok(DisplayCapsPacket {
        version,
        current_width,
        current_height,
        current_hz,
        max_width,
        max_height,
        max_hz,
        density_dpi,
        hdr_mask,
        codecs,
        modes,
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

    fn sample_caps() -> DisplayCapsPacket {
        DisplayCapsPacket {
            version: DISPLAY_CAPS_VERSION,
            current_width: 2560,
            current_height: 1600,
            current_hz: 60,
            max_width: 2960,
            max_height: 1848,
            max_hz: 120,
            density_dpi: 274,
            hdr_mask: HDR_HDR10 | HDR_HDR10_PLUS,
            codecs: vec![
                DecoderCaps { codec_id: 1, hardware: true, max_width: 4096, max_height: 2304, max_fps_at_max: 60 },
                DecoderCaps { codec_id: 2, hardware: true, max_width: 8192, max_height: 4320, max_fps_at_max: 30 },
            ],
            modes: vec![
                DisplayModeCaps { width: 2960, height: 1848, refresh_hz: 120 },
                DisplayModeCaps { width: 2960, height: 1848, refresh_hz: 60 },
            ],
        }
    }

    #[test]
    fn display_caps_has_the_documented_layout() {
        let bytes = build_display_caps_packet(&sample_caps());
        assert_eq!(bytes[0], 25);
        assert_eq!(bytes[1], 1);
        let u16_at = |offset: usize| u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        assert_eq!((u16_at(2), u16_at(4), u16_at(6)), (2560, 1600, 60));
        assert_eq!((u16_at(8), u16_at(10), u16_at(12)), (2960, 1848, 120));
        assert_eq!(u16_at(14), 274);
        assert_eq!(bytes[16], 0b0101);
        assert_eq!(bytes[17], 2);
        // First codec entry: id, hardware, maxW, maxH, maxFpsAtMax.
        assert_eq!(&bytes[18..20], &[1, 1]);
        assert_eq!((u16_at(20), u16_at(22), u16_at(24)), (4096, 2304, 60));
        assert_eq!(bytes[34], 2, "mode count follows the two 8-byte codec entries");
        assert_eq!((u16_at(35), u16_at(37), u16_at(39)), (2960, 1848, 120));
        assert_eq!(bytes.len(), 35 + 12);
    }

    #[test]
    fn display_caps_round_trips_and_tolerates_later_versions_and_trailing_bytes() {
        let mut bytes = build_display_caps_packet(&sample_caps());
        match parse_client_packet(&bytes).unwrap() {
            ClientPacket::DisplayCaps(caps) => {
                assert_eq!(caps, sample_caps());
                assert_eq!(caps.hdr_names(), vec!["HDR10", "HDR10+"]);
            }
            other => panic!("unexpected packet {other:?}"),
        }
        // A later version with more fields at the end reads as its version 1 part.
        bytes[1] = 7;
        bytes.extend_from_slice(&[0xAA; 9]);
        match parse_client_packet(&bytes).unwrap() {
            ClientPacket::DisplayCaps(caps) => {
                assert_eq!(caps.version, 7);
                assert_eq!(caps.modes, sample_caps().modes);
                assert_eq!(caps.codecs, sample_caps().codecs);
            }
            other => panic!("unexpected packet {other:?}"),
        }
    }

    #[test]
    fn display_caps_without_codecs_or_modes_and_truncated_ones() {
        let empty = DisplayCapsPacket { codecs: Vec::new(), modes: Vec::new(), hdr_mask: 0, ..sample_caps() };
        let bytes = build_display_caps_packet(&empty);
        assert_eq!(bytes.len(), 19);
        assert_eq!(parse_display_caps(&bytes[1..]).unwrap(), empty);
        assert!(empty.hdr_names().is_empty());

        let bytes = build_display_caps_packet(&sample_caps());
        for len in [1, 5, 17, 20, 34, bytes.len() - 1] {
            assert!(parse_client_packet(&bytes[..len]).is_err(), "{len} bytes");
        }
    }

    #[test]
    fn display_caps_reads_at_most_32_modes() {
        // A sender that ignores the limit: 40 modes on the wire.
        let mut bytes = build_display_caps_packet(&DisplayCapsPacket { modes: Vec::new(), ..sample_caps() });
        *bytes.last_mut().unwrap() = 40;
        for index in 0..40u16 {
            for value in [1920u16, 1080, 30 + index] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        let caps = parse_display_caps(&bytes[1..]).unwrap();
        assert_eq!(caps.modes.len(), MAX_DISPLAY_MODES);
        assert_eq!(caps.modes[31].refresh_hz, 61);
    }

    #[test]
    fn the_host_advertises_display_caps_support() {
        assert_eq!(CAP_FLAG_DISPLAY_CAPS, 0x4);
        assert_eq!(CAP_FLAG_MOUSE_EVENT, 0x8);
        assert_ne!(HOST_CAP_FLAGS & CAP_FLAG_MOUSE_EVENT, 0);
        assert_eq!(DEVICE_FLAG_HOST_INFO, 0x4);

        // HostInfo: the documented layout, and names cut at 96 bytes on a character boundary.
        let id = [0xAB; 16];
        let packet = build_host_info_packet(&id, "Studio PC", "0.26.1");
        let mut expected = vec![26, 1];
        expected.extend_from_slice(&id);
        expected.push(9);
        expected.extend_from_slice(b"Studio PC");
        expected.push(6);
        expected.extend_from_slice(b"0.26.1");
        assert_eq!(packet, expected);
        assert_eq!(parse_host_info(&packet[1..]), Some((id, "Studio PC".to_string(), "0.26.1".to_string())));
        let long = "é".repeat(60);
        let packet = build_host_info_packet(&id, &long, "1");
        assert_eq!(packet[18], 96);
        assert_eq!(parse_host_info(&packet[1..]).unwrap().1, "é".repeat(48));
        let odd = format!("a{}", "é".repeat(60));
        assert_eq!(build_host_info_packet(&id, &odd, "1")[18], 95);
        assert_eq!(parse_host_info(&[1, 2, 3]), None);
        assert_ne!(HOST_CAP_FLAGS & CAP_FLAG_DISPLAY_CAPS, 0);
    }

    #[test]
    fn host_info_carries_the_pcs_keyboard_in_its_tail() {
        assert_eq!(CAP_FLAG_TEXT_INPUT, 0x20);
        assert_eq!(CAP_FLAG_KEY_KEEPALIVE, 0x40);
        assert_eq!(HOST_CAP_FLAGS, 0x7F);
        let id = [0x11; 16];
        let keyboard = HostKeyboard {
            klid: "00000816".into(),
            os: HOST_OS_WINDOWS,
            language: "pt-PT".into(),
            installed: vec!["00000816".into(), "00000409".into(), "bad".into()],
        };
        let packet = build_host_info_packet_with(&id, "PC", "1", Some(&keyboard));
        let mut expected = vec![26, 1];
        expected.extend_from_slice(&id);
        expected.extend_from_slice(&[2, b'P', b'C', 1, b'1']);
        expected.push(8);
        expected.extend_from_slice(b"00000816");
        expected.push(1);
        expected.push(5);
        expected.extend_from_slice(b"pt-PT");
        expected.push(2);
        expected.extend_from_slice(b"0000081600000409");
        assert_eq!(packet, expected);
        // An older reader still finds the id, name and version.
        assert_eq!(parse_host_info(&packet[1..]), Some((id, "PC".to_string(), "1".to_string())));
        let back = parse_host_keyboard(&packet[1..]).unwrap();
        assert_eq!(back, HostKeyboard { installed: vec!["00000816".into(), "00000409".into()], ..keyboard });
        // Without the tail the packet is as before, and there is nothing to read.
        let plain = build_host_info_packet(&id, "PC", "1");
        assert_eq!(plain.len(), 2 + 16 + 3 + 2);
        assert_eq!(parse_host_keyboard(&plain[1..]), None);
        // No layout to report: layoutLen 0, the os byte still follows.
        let none = HostKeyboard { os: HOST_OS_LINUX, ..HostKeyboard::default() };
        let packet = build_host_info_packet_with(&id, "PC", "1", Some(&none));
        assert_eq!(&packet[packet.len() - 4..], &[0, HOST_OS_LINUX, 0, 0]);
        // A tail cut after the os byte keeps the layout and the os.
        let packet = build_host_info_packet_with(&id, "PC", "1", Some(&keyboard));
        let cut = parse_host_keyboard(&packet[1..2 + 16 + 3 + 2 + 9 + 1]).unwrap();
        assert_eq!((cut.klid.as_str(), cut.os, cut.language.as_str()), ("00000816", 1, ""));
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
