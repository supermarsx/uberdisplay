//! A stand-in for the tablet's receive path, used by tests and the headless stream check.
//!
//! It follows the Android client (`TcpPacketLoop`, `StreamBuffer`, `SimplePacketReader`) step
//! for step: handshake line up to the first NUL, `stream_id / u16 length` chunks, per-stream
//! `u32 length` packets, then the `Configure` and `Frame` layouts. If the host's bytes come out
//! of here as the packets it meant to send, the tablet parses them the same way.

use std::collections::HashMap;

use super::framing::write_stream_chunks;

const HANDSHAKE_BASE: &str = "KELOCUBE_MIRR_";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SimPacket {
    Configure {
        width: i32,
        height: i32,
        host_width: i32,
        host_height: i32,
        encoder_id: i32,
        codec_id: Option<u8>,
    },
    Frame {
        meta: u8,
        timestamp_100ns: Option<u64>,
        data: Vec<u8>,
    },
    Capabilities {
        codec_mask: u32,
        flags: u32,
    },
    /// The host's answer to a `HostAction`, or a page switch it asks for.
    HostActionResult(super::host_action::HostActionResultPacket),
    /// A packet type the tablet reads but this stand-in does not interpret.
    Other(u8),
}

#[derive(Default)]
pub struct ClientSim {
    handshake_version: Option<u16>,
    pending: Vec<u8>,
    streams: HashMap<u8, Vec<u8>>,
}

fn i32_at(bytes: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]])
}

fn parse_packet(bytes: &[u8]) -> Option<SimPacket> {
    let (&data_type, _) = bytes.split_first()?;
    match data_type {
        1 => {
            // The tablet accepts the short (width, height, encoderId) form too.
            if bytes.len() < 1 + 12 {
                return None;
            }
            let width = i32_at(bytes, 1);
            let height = i32_at(bytes, 5);
            let mut offset = 9;
            let (host_width, host_height) = if bytes.len() - offset >= 12 {
                offset += 8;
                (i32_at(bytes, 9), i32_at(bytes, 13))
            } else {
                (width, height)
            };
            let encoder_id = i32_at(bytes, offset);
            offset += 4;
            let codec_id = (bytes.len() - offset >= 4).then(|| bytes[offset]);
            Some(SimPacket::Configure {
                width,
                height,
                host_width,
                host_height,
                encoder_id,
                codec_id,
            })
        }
        3 => {
            if bytes.len() < 2 {
                return None;
            }
            let meta = bytes[1];
            let mut offset = 2;
            let mut timestamp_100ns = None;
            if meta & 0x80 != 0 {
                if bytes.len() < offset + 8 {
                    return None;
                }
                let mut raw = [0u8; 8];
                raw.copy_from_slice(&bytes[offset..offset + 8]);
                timestamp_100ns = Some(u64::from_le_bytes(raw));
                offset += 8;
            }
            Some(SimPacket::Frame {
                meta,
                timestamp_100ns,
                data: bytes[offset..].to_vec(),
            })
        }
        17 => {
            if bytes.len() < 1 + 8 {
                return None;
            }
            Some(SimPacket::Capabilities {
                codec_mask: i32_at(bytes, 1) as u32,
                flags: i32_at(bytes, 5) as u32,
            })
        }
        29 => super::host_action::parse_host_action_result(&bytes[1..]).map(SimPacket::HostActionResult),
        0 | 14 | 4 => Some(SimPacket::Other(data_type)),
        _ => None,
    }
}

impl ClientSim {
    pub fn new() -> Self {
        Self::default()
    }

    /// Protocol version from the host's handshake, once it has arrived and parsed.
    pub fn handshake_version(&self) -> Option<u16> {
        self.handshake_version
    }

    /// Feeds bytes as they come off the socket; returns the packets completed by them.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<SimPacket> {
        self.pending.extend_from_slice(bytes);
        let mut packets = Vec::new();

        if self.handshake_version.is_none() {
            let Some(nul) = self.pending.iter().position(|&byte| byte == 0) else {
                return packets;
            };
            let line = String::from_utf8_lossy(&self.pending[..nul]).into_owned();
            self.pending.drain(..=nul);
            self.handshake_version = line
                .strip_prefix(HANDSHAKE_BASE)
                .and_then(|rest| rest.get(..3))
                .and_then(|digits| digits.parse().ok());
            if self.handshake_version.is_none() {
                return packets;
            }
        }

        while self.pending.len() >= 3 {
            let stream_id = self.pending[0];
            let chunk_len = u16::from_le_bytes([self.pending[1], self.pending[2]]) as usize;
            if self.pending.len() < 3 + chunk_len {
                break;
            }
            let buffer = self.streams.entry(stream_id).or_default();
            buffer.extend_from_slice(&self.pending[3..3 + chunk_len]);
            self.pending.drain(..3 + chunk_len);

            while buffer.len() >= 4 {
                let len = i32_at(buffer, 0);
                if len <= 0 {
                    // The tablet drops the length and waits for the next chunk.
                    buffer.drain(..4);
                    break;
                }
                let len = len as usize;
                if buffer.len() < 4 + len {
                    break;
                }
                if let Some(packet) = parse_packet(&buffer[4..4 + len]) {
                    packets.push(packet);
                }
                buffer.drain(..4 + len);
            }
        }
        packets
    }
}

/// Wraps a client packet the way the tablet's sender does: length prefix, then stream-0 chunks.
pub fn client_wire_bytes(packet: &[u8]) -> Vec<u8> {
    let mut framed = Vec::with_capacity(4 + packet.len());
    framed.extend_from_slice(&(packet.len() as u32).to_le_bytes());
    framed.extend_from_slice(packet);
    let mut out = Vec::with_capacity(framed.len() + 3);
    write_stream_chunks(0, &framed, &mut out);
    out
}

/// The `FrameDone` the tablet sends after every `Frame`.
pub fn frame_done_wire_bytes(encoder_id: i32) -> Vec<u8> {
    let mut packet = vec![4u8];
    packet.extend_from_slice(&encoder_id.to_le_bytes());
    client_wire_bytes(&packet)
}

/// The `DeviceInfo` the tablet sends once it has seen the host's `Capabilities`.
pub fn device_info_wire_bytes(info: &super::device::DeviceInfoPacket) -> Vec<u8> {
    client_wire_bytes(&super::device::build_device_info_packet(info))
}

/// A `MouseEvent` as the tablet sends it in Touchpad mode. The tablet only sends it to a host
/// whose `Capabilities.flags` has `CAP_FLAG_MOUSE_EVENT`.
pub fn mouse_event_wire_bytes(packet: &crate::mouse_inject::MouseEventPacket) -> Vec<u8> {
    client_wire_bytes(&crate::mouse_inject::build_mouse_event_packet(packet))
}

/// The `DisplayCaps` the tablet sends right after its `DeviceInfo`.
pub fn display_caps_wire_bytes(caps: &super::device::DisplayCapsPacket) -> Vec<u8> {
    client_wire_bytes(&super::device::build_display_caps_packet(caps))
}

/// What the tablet sends about itself after the host's `Capabilities` arrived with
/// `host_flags`: its `DeviceInfo` when the host understands it, followed by its `DisplayCaps`
/// only when the host set `CAP_FLAG_DISPLAY_CAPS`. An older host gets neither packet it does
/// not know.
pub fn identity_wire_bytes(
    host_flags: u32,
    info: &super::device::DeviceInfoPacket,
    caps: &super::device::DisplayCapsPacket,
) -> Vec<u8> {
    let mut wire = Vec::new();
    if host_flags & super::device::CAP_FLAG_DEVICE_INFO != 0 {
        wire.extend(device_info_wire_bytes(info));
        if host_flags & super::device::CAP_FLAG_DISPLAY_CAPS != 0 {
            wire.extend(display_caps_wire_bytes(caps));
        }
    }
    wire
}

/// A plausible tablet screen for tests and the loopback check: 2560x1600 at 60 Hz now, up to
/// 120 Hz, HDR10, hardware H.264 and H.265 decoders.
pub fn sample_display_caps() -> super::device::DisplayCapsPacket {
    use super::device::{DecoderCaps, DisplayCapsPacket, DisplayModeCaps, DISPLAY_CAPS_VERSION, HDR_HDR10};
    DisplayCapsPacket {
        version: DISPLAY_CAPS_VERSION,
        current_width: 2560,
        current_height: 1600,
        current_hz: 60,
        max_width: 2560,
        max_height: 1600,
        max_hz: 120,
        density_dpi: 274,
        hdr_mask: HDR_HDR10,
        codecs: vec![
            DecoderCaps { codec_id: 1, hardware: true, max_width: 4096, max_height: 2304, max_fps_at_max: 60 },
            DecoderCaps { codec_id: 2, hardware: true, max_width: 4096, max_height: 2304, max_fps_at_max: 120 },
        ],
        modes: vec![
            DisplayModeCaps { width: 2560, height: 1600, refresh_hz: 120 },
            DisplayModeCaps { width: 2560, height: 1600, refresh_hz: 60 },
        ],
    }
}

/// The `Capabilities` the tablet sends when a host connects.
pub fn capabilities_wire_bytes(codec_mask: u32) -> Vec<u8> {
    let mut packet = vec![17u8];
    packet.extend_from_slice(&codec_mask.to_le_bytes());
    packet.extend_from_slice(&0u32.to_le_bytes());
    client_wire_bytes(&packet)
}

/// The `HostAction` the device sends when a host-defined button is pressed.
pub fn host_action_wire_bytes(phase: u8, id: &str) -> Vec<u8> {
    client_wire_bytes(&super::host_action::build_host_action_packet(phase, id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::handshake::build_host_handshake;
    use crate::protocol::packets::{
        build_configure_packet, build_frame_packet, parse_client_packet, ClientPacket,
        ConfigurePacket, FrameDonePacket, FramePacket, FRAME_META_KEYFRAME,
    };

    /// What `host_transport::send_framed_packet` puts on the socket for one packet.
    fn host_wire_bytes(packet: &[u8]) -> Vec<u8> {
        client_wire_bytes(packet)
    }

    fn session_bytes(frame: &[u8]) -> Vec<u8> {
        let mut wire = build_host_handshake(4).unwrap();
        wire.extend(host_wire_bytes(&build_configure_packet(ConfigurePacket {
            width: 2560,
            height: 1600,
            host_width: 2560,
            host_height: 1440,
            encoder_id: 7,
            codec_id: Some(1),
            codec_profile: 0,
            codec_level: 0,
            codec_flags: 0,
        })));
        wire.extend(host_wire_bytes(&build_frame_packet(FramePacket {
            frame_meta: FRAME_META_KEYFRAME,
            timestamp_100ns: Some(83_333),
            h264_bytes: frame,
        })));
        wire
    }

    fn expected(frame: &[u8]) -> Vec<SimPacket> {
        vec![
            SimPacket::Configure {
                width: 2560,
                height: 1600,
                host_width: 2560,
                host_height: 1440,
                encoder_id: 7,
                codec_id: Some(1),
            },
            SimPacket::Frame {
                meta: 0x81,
                timestamp_100ns: Some(83_333),
                data: frame.to_vec(),
            },
        ]
    }

    #[test]
    fn tablet_reads_back_what_the_host_sends() {
        let frame = [0u8, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 0, 1, 0x65, 9, 9];
        let mut sim = ClientSim::new();
        let packets = sim.feed(&session_bytes(&frame));
        assert_eq!(sim.handshake_version(), Some(4));
        assert_eq!(packets, expected(&frame));
    }

    #[test]
    fn a_frame_larger_than_one_chunk_survives_any_socket_split() {
        // Bigger than three 65535-byte chunks, with a pattern that would expose reordering.
        let frame: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let wire = session_bytes(&frame);
        assert!(wire.len() > frame.len() + 3 * 3, "chunk headers are present");

        for step in [1usize << 20, 4096, 1500, 7] {
            let mut sim = ClientSim::new();
            let mut packets = Vec::new();
            for piece in wire.chunks(step) {
                packets.extend(sim.feed(piece));
            }
            assert_eq!(packets, expected(&frame), "socket reads of {step} bytes");
        }
    }

    #[test]
    fn bad_handshake_blocks_everything_after_it() {
        let mut wire = b"HELLO_WORLD_004\0".to_vec();
        wire.extend(host_wire_bytes(&[3, 0, 1, 2, 3]));
        let mut sim = ClientSim::new();
        assert!(sim.feed(&wire).is_empty());
        assert_eq!(sim.handshake_version(), None);
    }

    #[test]
    fn empty_frame_payload_is_still_a_frame() {
        let mut wire = build_host_handshake(4).unwrap();
        wire.extend(host_wire_bytes(&build_frame_packet(FramePacket {
            frame_meta: 0,
            timestamp_100ns: None,
            h264_bytes: &[],
        })));
        let mut sim = ClientSim::new();
        assert_eq!(
            sim.feed(&wire),
            vec![SimPacket::Frame { meta: 0, timestamp_100ns: None, data: Vec::new() }]
        );
    }

    #[test]
    fn display_caps_follow_device_info_only_for_a_host_that_asked() {
        use crate::protocol::device::{
            DeviceInfoPacket, CAP_FLAG_DEVICE_INFO, CAP_FLAG_DISPLAY_CAPS, HOST_CAP_FLAGS,
        };
        let info = DeviceInfoPacket {
            version: 1,
            device_id: [7; 16],
            capabilities: 0,
            screen_width: 2560,
            screen_height: 1600,
            refresh_hz: 60,
            name: "Desk".into(),
            model: "Tab".into(),
            app_version: "0.26.1".into(),
        };
        let caps = sample_display_caps();
        // Undoes the stream chunking and length prefixes the way the host's reader does.
        let packets = |wire: &[u8]| {
            let mut stream = Vec::new();
            let mut rest = wire;
            while rest.len() >= 3 {
                let len = u16::from_le_bytes([rest[1], rest[2]]) as usize;
                stream.extend_from_slice(&rest[3..3 + len]);
                rest = &rest[3 + len..];
            }
            let mut parsed = Vec::new();
            let mut rest = &stream[..];
            while rest.len() >= 4 {
                let len = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
                parsed.push(parse_client_packet(&rest[4..4 + len]).unwrap());
                rest = &rest[4 + len..];
            }
            parsed
        };

        let both = packets(&identity_wire_bytes(HOST_CAP_FLAGS, &info, &caps));
        assert_eq!(both, vec![ClientPacket::DeviceInfo(info.clone()), ClientPacket::DisplayCaps(caps.clone())]);
        // A host without flag bit 2 gets the identity only; one without bit 0 gets nothing.
        let older = packets(&identity_wire_bytes(CAP_FLAG_DEVICE_INFO, &info, &caps));
        assert_eq!(older, vec![ClientPacket::DeviceInfo(info.clone())]);
        assert!(identity_wire_bytes(CAP_FLAG_DISPLAY_CAPS, &info, &caps).is_empty());
        assert!(identity_wire_bytes(0, &info, &caps).is_empty());
    }

    #[test]
    fn host_parses_what_the_tablet_sends() {
        // Undo the stream chunking the way the host's reader does, then parse.
        let wire = frame_done_wire_bytes(7);
        assert_eq!(wire[0], 0, "stream 0");
        let chunk_len = u16::from_le_bytes([wire[1], wire[2]]) as usize;
        let chunk = &wire[3..3 + chunk_len];
        let packet_len = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]) as usize;
        let packet = parse_client_packet(&chunk[4..4 + packet_len]).unwrap();
        assert_eq!(packet, ClientPacket::FrameDone(FrameDonePacket { encoder_id: 7 }));

        let caps = capabilities_wire_bytes(0b11);
        let packet = parse_client_packet(&caps[7..]).unwrap();
        assert!(matches!(packet, ClientPacket::Capabilities(caps) if caps.codec_mask == 3));
    }
}
