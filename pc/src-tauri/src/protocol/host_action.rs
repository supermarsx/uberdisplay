//! `HostAction` (type 28, device -> host) and `HostActionResult` (type 29, host -> device).
//!
//! A device's macro pad can show buttons the owner defined on the PC. The device only knows
//! such a button by its id: pressing it sends `HostAction` with that id, and the host answers
//! with `HostActionResult` so the button can flash success or failure. What the button does
//! lives on the host and never travels to the device.
//!
//! Layouts (little-endian, after the type byte):
//!
//! `HostAction`: `u8 version = 1`, `u8 phase` (0 press, 1 release, 2 hold-repeat),
//! `u8 idLen`, `idLen` bytes of id (1 to 64 of `[A-Za-z0-9_-]`). Longer payloads and higher
//! versions are accepted; the fields known here keep their place.
//!
//! `HostActionResult`: `u8 version = 1`, `u8 status`, `u8 idLen`, id, `u8 msgLen`, message
//! (UTF-8, at most 96 bytes), then the optional tail `u8 state` (0 none, 1 first state,
//! 2 second state of a toggle button), `u8 groupLen`, group, `u8 pageLen`, page (the page of
//! host-defined buttons the device should show now). A result with an empty id is not an
//! answer to a press: the host sends it to switch the page.

use super::packets::PacketError;

pub const TYPE_HOST_ACTION: u8 = 28;
pub const TYPE_HOST_ACTION_RESULT: u8 = 29;
pub const HOST_ACTION_VERSION: u8 = 1;

/// Longest action id, in bytes.
pub const MAX_ACTION_ID_BYTES: usize = 64;
/// Longest result message, in bytes.
pub const MAX_RESULT_MESSAGE_BYTES: usize = 96;
/// Longest group or page name in a result, in bytes.
pub const MAX_RESULT_NAME_BYTES: usize = 64;

pub const PHASE_PRESS: u8 = 0;
pub const PHASE_RELEASE: u8 = 1;
pub const PHASE_HOLD_REPEAT: u8 = 2;

pub const STATUS_OK: u8 = 0;
pub const STATUS_UNKNOWN_ID: u8 = 1;
pub const STATUS_NOT_ALLOWED: u8 = 2;
pub const STATUS_FAILED: u8 = 3;
pub const STATUS_BUSY: u8 = 4;
/// Not an outcome: the press was accepted and runs or waits (for its turn, or for the owner's
/// answer on the PC). A result with another status follows.
pub const STATUS_RUNNING: u8 = 5;

/// `HostActionResult.state`: the button is not a toggle, or its state did not change.
pub const STATE_NONE: u8 = 0;
/// The toggle shows its first label.
pub const STATE_FIRST: u8 = 1;
/// The toggle shows its second label.
pub const STATE_SECOND: u8 = 2;

/// An action id is 1 to 64 characters of `[A-Za-z0-9_-]`.
pub fn is_valid_action_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_ACTION_ID_BYTES
        && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// What `status` means, in a word, for logs.
pub fn status_name(status: u8) -> &'static str {
    match status {
        STATUS_OK => "ok",
        STATUS_UNKNOWN_ID => "unknown id",
        STATUS_NOT_ALLOWED => "not allowed",
        STATUS_FAILED => "failed",
        STATUS_BUSY => "busy",
        STATUS_RUNNING => "running",
        _ => "unknown status",
    }
}

pub fn phase_name(phase: u8) -> &'static str {
    match phase {
        PHASE_PRESS => "press",
        PHASE_RELEASE => "release",
        PHASE_HOLD_REPEAT => "hold-repeat",
        _ => "unknown phase",
    }
}

/// A button press (or release, or repeat while held) reported by a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostActionPacket {
    pub version: u8,
    pub phase: u8,
    /// The id as sent. It is only ever looked up; `is_valid_action_id` says whether it can
    /// name anything at all.
    pub id: String,
}

/// The host's answer to a press, or (with an empty id) a page switch.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostActionResultPacket {
    pub status: u8,
    pub id: String,
    pub message: String,
    pub state: u8,
    pub group: String,
    pub page: String,
}

fn cut(text: &str, max_bytes: usize) -> &str {
    super::device::truncate_utf8(text, max_bytes.min(255))
}

fn push_short(buffer: &mut Vec<u8>, text: &str, max_bytes: usize) {
    let text = cut(text, max_bytes);
    buffer.push(text.len() as u8);
    buffer.extend_from_slice(text.as_bytes());
}

pub fn build_host_action_packet(phase: u8, id: &str) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(4 + id.len());
    buffer.push(TYPE_HOST_ACTION);
    buffer.push(HOST_ACTION_VERSION);
    buffer.push(phase);
    push_short(&mut buffer, id, 255);
    buffer
}

/// Parses the payload of a `HostAction` (after the type byte). A packet shorter than its id
/// length says is dropped; an id that is not UTF-8 is kept as its lossy text, which matches
/// no button.
pub fn parse_host_action(payload: &[u8]) -> Result<HostActionPacket, PacketError> {
    if payload.len() < 3 {
        return Err(PacketError::PayloadTooShort);
    }
    let id_len = payload[2] as usize;
    let id = payload.get(3..3 + id_len).ok_or(PacketError::PayloadTooShort)?;
    Ok(HostActionPacket {
        version: payload[0],
        phase: payload[1],
        id: String::from_utf8_lossy(id).into_owned(),
    })
}

pub fn build_host_action_result_packet(result: &HostActionResultPacket) -> Vec<u8> {
    let mut buffer = Vec::with_capacity(8 + result.id.len() + result.message.len() + result.group.len() + result.page.len());
    buffer.push(TYPE_HOST_ACTION_RESULT);
    buffer.push(HOST_ACTION_VERSION);
    buffer.push(result.status);
    push_short(&mut buffer, &result.id, MAX_ACTION_ID_BYTES);
    push_short(&mut buffer, &result.message, MAX_RESULT_MESSAGE_BYTES);
    buffer.push(result.state);
    push_short(&mut buffer, &result.group, MAX_RESULT_NAME_BYTES);
    push_short(&mut buffer, &result.page, MAX_RESULT_NAME_BYTES);
    buffer
}

/// Parses the payload of a `HostActionResult` (after the type byte), the way a device does:
/// the tail after the message is optional.
pub fn parse_host_action_result(payload: &[u8]) -> Option<HostActionResultPacket> {
    fn short(payload: &[u8], offset: &mut usize) -> Option<String> {
        let len = *payload.get(*offset)? as usize;
        let bytes = payload.get(*offset + 1..*offset + 1 + len)?;
        *offset += 1 + len;
        Some(String::from_utf8_lossy(bytes).into_owned())
    }
    if payload.len() < 2 {
        return None;
    }
    let status = payload[1];
    let mut offset = 2;
    let id = short(payload, &mut offset)?;
    let message = short(payload, &mut offset)?;
    let mut result = HostActionResultPacket { status, id, message, ..HostActionResultPacket::default() };
    if let Some(&state) = payload.get(offset) {
        result.state = state;
        offset += 1;
        if let Some(group) = short(payload, &mut offset) {
            result.group = group;
            if let Some(page) = short(payload, &mut offset) {
                result.page = page;
            }
        }
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::packets::{parse_client_packet, ClientPacket};

    #[test]
    fn a_press_has_the_documented_bytes_and_reads_back() {
        let packet = build_host_action_packet(PHASE_PRESS, "build-1");
        assert_eq!(packet, [&[28u8, 1, 0, 7][..], b"build-1"].concat());
        assert_eq!(
            parse_client_packet(&packet).unwrap(),
            ClientPacket::HostAction(HostActionPacket { version: 1, phase: 0, id: "build-1".into() })
        );
        let repeat = build_host_action_packet(PHASE_HOLD_REPEAT, "vol_up");
        assert_eq!(parse_host_action(&repeat[1..]).unwrap().phase, PHASE_HOLD_REPEAT);
    }

    #[test]
    fn a_later_version_with_more_bytes_is_still_read() {
        let mut packet = build_host_action_packet(PHASE_RELEASE, "a");
        packet[1] = 3;
        packet.extend_from_slice(&[9, 9, 9]);
        let parsed = parse_host_action(&packet[1..]).unwrap();
        assert_eq!((parsed.version, parsed.phase, parsed.id.as_str()), (3, PHASE_RELEASE, "a"));
    }

    #[test]
    fn a_press_that_is_cut_short_is_dropped() {
        assert!(parse_host_action(&[1, 0]).is_err());
        assert!(parse_host_action(&[1, 0, 5, b'a', b'b']).is_err());
        assert!(parse_client_packet(&[28]).is_err());
        // An empty id parses; it names nothing.
        assert_eq!(parse_host_action(&[1, 0, 0]).unwrap().id, "");
    }

    #[test]
    fn id_rules() {
        assert!(is_valid_action_id("a"));
        assert!(is_valid_action_id("Build_2-fast"));
        assert!(is_valid_action_id(&"x".repeat(64)));
        assert!(!is_valid_action_id(""));
        assert!(!is_valid_action_id(&"x".repeat(65)));
        for bad in ["a b", "a/b", "a.b", "ä", "a\0", "..\\x", "a;b", "$(x)"] {
            assert!(!is_valid_action_id(bad), "{bad}");
        }
    }

    #[test]
    fn a_result_has_the_documented_bytes_and_reads_back() {
        let result = HostActionResultPacket {
            status: STATUS_FAILED,
            id: "build-1".into(),
            message: "exit code 2".into(),
            ..HostActionResultPacket::default()
        };
        let packet = build_host_action_result_packet(&result);
        let mut expected = vec![29u8, 1, 3, 7];
        expected.extend_from_slice(b"build-1");
        expected.push(11);
        expected.extend_from_slice(b"exit code 2");
        expected.extend_from_slice(&[0, 0, 0]);
        assert_eq!(packet, expected);
        assert_eq!(parse_host_action_result(&packet[1..]).unwrap(), result);
        // A device that knows only the first fields reads the same status, id and message.
        let short = &packet[1..packet.len() - 3];
        let parsed = parse_host_action_result(short).unwrap();
        assert_eq!((parsed.status, parsed.id.as_str(), parsed.message.as_str()), (3, "build-1", "exit code 2"));
    }

    #[test]
    fn a_result_carries_toggle_state_and_page_and_cuts_long_text() {
        let result = HostActionResultPacket {
            status: STATUS_OK,
            id: "mute".into(),
            message: "é".repeat(80),
            state: STATE_SECOND,
            group: "Editing".into(),
            page: "Brushes".into(),
        };
        let parsed = parse_host_action_result(&build_host_action_result_packet(&result)[1..]).unwrap();
        assert_eq!(parsed.state, STATE_SECOND);
        assert_eq!((parsed.group.as_str(), parsed.page.as_str()), ("Editing", "Brushes"));
        // 96 bytes at most, and never half a character.
        assert_eq!(parsed.message, "é".repeat(48));
        // A page switch: no id, only the page.
        let switch = HostActionResultPacket { group: "Editing".into(), page: "Main".into(), ..HostActionResultPacket::default() };
        let parsed = parse_host_action_result(&build_host_action_result_packet(&switch)[1..]).unwrap();
        assert_eq!(parsed, switch);
    }
}
