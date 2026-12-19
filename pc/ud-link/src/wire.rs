//! Every byte ud-link puts on the wire, as pure encode and decode functions.
//! `PROTOCOL.md` is the prose form of this file; the two must agree.
//!
//! All integers are little-endian.

use crate::error::LinkError;

/// ALPN protocol id offered and required by both sides.
pub const ALPN: &[u8] = b"uberdisplay/1";
/// TLS exporter label of the pairing proof (RFC 8446 section 7.5).
pub const EXPORTER_LABEL: &[u8] = b"EXPORTER-uberdisplay-auth";
/// Exporter output length used by the pairing proof.
pub const EXPORTER_LEN: usize = 32;
/// Server name the dialer puts in the TLS ClientHello. Never verified.
pub const SERVER_NAME: &str = "uberdisplay";

/// First byte of a unidirectional or bulk stream.
pub const STREAM_INPUT: u8 = 0x01;
pub const STREAM_BULK: u8 = 0x02;
pub const STREAM_VIDEO: u8 = 0x03;

/// First byte of a QUIC datagram.
pub const DG_PACKET: u8 = 0x00;
pub const DG_FRAGMENT: u8 = 0x01;
pub const DG_NACK: u8 = 0x02;
pub const DG_FEEDBACK: u8 = 0x03;

/// Largest packet accepted on a reliable stream and largest access unit.
pub const DEFAULT_MAX_PACKET: usize = 16 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Hello line and section 7.2 framing on the control stream
// ---------------------------------------------------------------------------

/// `KELOCUBE_MIRR_`, the fixed part of the hello line (spec 7.1).
pub const HELLO_BASE: &[u8] = b"KELOCUBE_MIRR_";
/// Length of the whole hello line: base, three digits, one NUL.
pub const HELLO_LEN: usize = 18;

/// `KELOCUBE_MIRR_###\0` for a protocol version of at most 999.
pub fn encode_hello(version: u16) -> [u8; HELLO_LEN] {
    let version = version.min(999);
    let mut out = [0u8; HELLO_LEN];
    out[..14].copy_from_slice(HELLO_BASE);
    out[14] = b'0' + (version / 100) as u8;
    out[15] = b'0' + (version / 10 % 10) as u8;
    out[16] = b'0' + (version % 10) as u8;
    out
}

/// The version in a hello line, or `None` when it is not one.
pub fn decode_hello(bytes: &[u8]) -> Option<u16> {
    if bytes.len() != HELLO_LEN || &bytes[..14] != HELLO_BASE || bytes[17] != 0 {
        return None;
    }
    let mut version = 0u16;
    for digit in &bytes[14..17] {
        if !digit.is_ascii_digit() {
            return None;
        }
        version = version * 10 + u16::from(digit - b'0');
    }
    Some(version)
}

/// Largest chunk body of the section 7.2 framing.
pub const MAX_CHUNK: usize = u16::MAX as usize;

/// One packet (`data_type` byte and payload) in the section 7.2 framing:
/// `packet_len u32` and the packet, cut into `stream_id u8, chunk_len u16`
/// chunks on stream id 0. Exactly what the TCP transport writes.
pub fn frame_control_packet(packet: &[u8], out: &mut Vec<u8>) {
    let mut inner = Vec::with_capacity(4 + packet.len());
    inner.extend_from_slice(&(packet.len() as u32).to_le_bytes());
    inner.extend_from_slice(packet);
    for chunk in inner.chunks(MAX_CHUNK) {
        out.push(0);
        out.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
        out.extend_from_slice(chunk);
    }
}

/// Splits section 7.2 bytes back into packets.
#[derive(Debug)]
pub struct Deframer {
    pending: Vec<u8>,
    streams: [Vec<u8>; 2],
    max_packet: usize,
}

impl Deframer {
    pub fn new(max_packet: usize) -> Self {
        Self { pending: Vec::new(), streams: [Vec::new(), Vec::new()], max_packet }
    }

    /// Feeds received bytes and returns the packets they complete. A chunk
    /// on a stream id other than 0 or 1, or a packet length above the
    /// maximum, is a protocol error.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, LinkError> {
        self.pending.extend_from_slice(bytes);
        let mut packets = Vec::new();
        let mut offset = 0;
        while self.pending.len() - offset >= 3 {
            let stream_id = self.pending[offset] as usize;
            let chunk_len = u16::from_le_bytes([self.pending[offset + 1], self.pending[offset + 2]]) as usize;
            if stream_id > 1 {
                return Err(LinkError::Protocol(format!("control chunk on stream id {stream_id}")));
            }
            if self.pending.len() - offset < 3 + chunk_len {
                break;
            }
            self.streams[stream_id].extend_from_slice(&self.pending[offset + 3..offset + 3 + chunk_len]);
            offset += 3 + chunk_len;

            let buffer = &mut self.streams[stream_id];
            let mut consumed = 0;
            while buffer.len() - consumed >= 4 {
                let len = u32::from_le_bytes(buffer[consumed..consumed + 4].try_into().unwrap()) as usize;
                if len > self.max_packet {
                    return Err(LinkError::Protocol(format!("control packet of {len} bytes")));
                }
                if buffer.len() - consumed < 4 + len {
                    break;
                }
                packets.push(buffer[consumed + 4..consumed + 4 + len].to_vec());
                consumed += 4 + len;
            }
            buffer.drain(..consumed);
        }
        self.pending.drain(..offset);
        Ok(packets)
    }
}

// ---------------------------------------------------------------------------
// Authentication preamble on stream 0
// ---------------------------------------------------------------------------

/// `UDLA`, the first four bytes either side writes on stream 0.
pub const AUTH_MAGIC: &[u8; 4] = b"UDLA";
pub const AUTH_VERSION: u8 = 1;
/// Longest host or device id in the preamble.
pub const MAX_ID_LEN: usize = 64;
/// Length of a pairing proof (HMAC-SHA256).
pub const PROOF_LEN: usize = 32;

/// What the host writes first on stream 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostAuth {
    pub host_id: String,
    /// The device the host means to reach; empty when it does not know.
    pub device_id: String,
    /// Present when the host holds a pairing key for the device.
    pub proof: Option<[u8; PROOF_LEN]>,
}

/// What the device answers on stream 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceAuth {
    /// 0 when accepted; otherwise a `close_code` value.
    pub refusal: u8,
    pub device_id: String,
    /// Present when the device accepted a paired host.
    pub proof: Option<[u8; PROOF_LEN]>,
}

fn valid_id(id: &str) -> bool {
    id.len() <= MAX_ID_LEN && id.bytes().all(|b| (0x21..0x7f).contains(&b))
}

fn put_id(out: &mut Vec<u8>, id: &str) -> Result<(), LinkError> {
    if !valid_id(id) {
        return Err(LinkError::Invalid("an id must be at most 64 printable ASCII characters".into()));
    }
    out.push(id.len() as u8);
    out.extend_from_slice(id.as_bytes());
    Ok(())
}

impl HostAuth {
    /// `UDLA 01 mode idLen hostId idLen deviceId [proof]`; mode 0 = no
    /// proof, 1 = proof follows.
    pub fn encode(&self) -> Result<Vec<u8>, LinkError> {
        let mut out = Vec::with_capacity(8 + self.host_id.len() + self.device_id.len() + PROOF_LEN);
        out.extend_from_slice(AUTH_MAGIC);
        out.push(AUTH_VERSION);
        out.push(u8::from(self.proof.is_some()));
        put_id(&mut out, &self.host_id)?;
        put_id(&mut out, &self.device_id)?;
        if let Some(proof) = &self.proof {
            out.extend_from_slice(proof);
        }
        Ok(out)
    }
}

impl DeviceAuth {
    /// `UDLA 01 status refusal idLen deviceId [proof]`; status 0 = accepted
    /// unpaired, 1 = accepted paired (proof follows), 2 = refused.
    pub fn encode(&self) -> Result<Vec<u8>, LinkError> {
        let status = if self.refusal != 0 {
            2
        } else {
            u8::from(self.proof.is_some())
        };
        let mut out = Vec::with_capacity(8 + self.device_id.len() + PROOF_LEN);
        out.extend_from_slice(AUTH_MAGIC);
        out.push(AUTH_VERSION);
        out.push(status);
        out.push(self.refusal);
        put_id(&mut out, &self.device_id)?;
        if status == 1 {
            out.extend_from_slice(&self.proof.unwrap_or([0; PROOF_LEN]));
        }
        Ok(out)
    }
}

/// Incremental reader for the two preamble messages: tells how many more
/// bytes are needed, so the caller can read exactly that from the stream and
/// never swallow a byte of what follows.
#[derive(Debug, Default)]
pub struct AuthParser {
    buf: Vec<u8>,
}

/// Outcome of [`AuthParser`] after each read.
#[derive(Debug, PartialEq, Eq)]
pub enum AuthStep<T> {
    /// Read exactly this many more bytes and call again.
    Need(usize),
    Done(T),
}

impl AuthParser {
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    fn header(&self) -> Result<Option<usize>, LinkError> {
        // magic(4) version(1)
        if self.buf.len() < 5 {
            return Ok(Some(5 - self.buf.len()));
        }
        if &self.buf[..4] != AUTH_MAGIC {
            return Err(LinkError::Protocol("stream 0 does not start with UDLA".into()));
        }
        if self.buf[4] != AUTH_VERSION {
            return Err(LinkError::Protocol(format!("auth preamble version {}", self.buf[4])));
        }
        Ok(None)
    }

    /// Reads an id at `at`; `Err(n)` asks for `n` more bytes.
    fn id_at(&self, at: usize) -> Result<Result<(String, usize), usize>, LinkError> {
        if self.buf.len() <= at {
            return Ok(Err(at + 1 - self.buf.len()));
        }
        let len = self.buf[at] as usize;
        if len > MAX_ID_LEN {
            return Err(LinkError::Protocol("id longer than 64 bytes".into()));
        }
        let end = at + 1 + len;
        if self.buf.len() < end {
            return Ok(Err(end - self.buf.len()));
        }
        let id = std::str::from_utf8(&self.buf[at + 1..end])
            .ok()
            .filter(|id| valid_id(id))
            .ok_or_else(|| LinkError::Protocol("id is not printable ASCII".into()))?;
        Ok(Ok((id.to_string(), end)))
    }

    fn proof_at(&self, at: usize) -> Result<[u8; PROOF_LEN], usize> {
        if self.buf.len() < at + PROOF_LEN {
            return Err(at + PROOF_LEN - self.buf.len());
        }
        Ok(self.buf[at..at + PROOF_LEN].try_into().unwrap())
    }

    pub fn host(&self) -> Result<AuthStep<HostAuth>, LinkError> {
        if let Some(need) = self.header()? {
            return Ok(AuthStep::Need(need));
        }
        if self.buf.len() < 6 {
            return Ok(AuthStep::Need(1));
        }
        let mode = self.buf[5];
        if mode > 1 {
            return Err(LinkError::Protocol(format!("host auth mode {mode}")));
        }
        let (host_id, at) = match self.id_at(6)? {
            Ok(v) => v,
            Err(need) => return Ok(AuthStep::Need(need)),
        };
        let (device_id, at) = match self.id_at(at)? {
            Ok(v) => v,
            Err(need) => return Ok(AuthStep::Need(need)),
        };
        let proof = if mode == 1 {
            match self.proof_at(at) {
                Ok(proof) => Some(proof),
                Err(need) => return Ok(AuthStep::Need(need)),
            }
        } else {
            None
        };
        Ok(AuthStep::Done(HostAuth { host_id, device_id, proof }))
    }

    pub fn device(&self) -> Result<AuthStep<DeviceAuth>, LinkError> {
        if let Some(need) = self.header()? {
            return Ok(AuthStep::Need(need));
        }
        if self.buf.len() < 7 {
            return Ok(AuthStep::Need(7 - self.buf.len()));
        }
        let status = self.buf[5];
        let refusal = self.buf[6];
        if status > 2 || (status == 2) != (refusal != 0) {
            return Err(LinkError::Protocol(format!("device auth status {status}, refusal {refusal}")));
        }
        let (device_id, at) = match self.id_at(7)? {
            Ok(v) => v,
            Err(need) => return Ok(AuthStep::Need(need)),
        };
        let proof = if status == 1 {
            match self.proof_at(at) {
                Ok(proof) => Some(proof),
                Err(need) => return Ok(AuthStep::Need(need)),
            }
        } else {
            None
        };
        Ok(AuthStep::Done(DeviceAuth { refusal, device_id, proof }))
    }
}

// ---------------------------------------------------------------------------
// Video frame header (one stream per frame, and the head of a datagram frame)
// ---------------------------------------------------------------------------

/// `flags` bit 0: the access unit is a keyframe that carries its parameter
/// sets (same meaning as `frame_meta` bit 0 of the `Frame` packet).
pub const FRAME_FLAG_KEYFRAME: u8 = 0x01;
/// Length of [`FrameHeader`] on the wire.
pub const FRAME_HEADER_LEN: usize = 25;

/// Header in front of every access unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FrameHeader {
    pub flags: u8,
    /// `encoderId` of the `Configure` the frame belongs to.
    pub epoch: u32,
    /// Counts frames on this link, starting at 0, never reset.
    pub frame_seq: u32,
    /// Capture time in 100 ns units, on the sender's clock.
    pub capture_ts_100ns: u64,
    /// Microseconds since the sender's link start when the frame was handed
    /// to the link, modulo 2^32.
    pub send_ts_us: u32,
    /// Length of the access unit that follows.
    pub len: u32,
}

impl FrameHeader {
    pub fn is_keyframe(&self) -> bool {
        self.flags & FRAME_FLAG_KEYFRAME != 0
    }

    pub fn encode(&self) -> [u8; FRAME_HEADER_LEN] {
        let mut out = [0u8; FRAME_HEADER_LEN];
        out[0] = self.flags;
        out[1..5].copy_from_slice(&self.epoch.to_le_bytes());
        out[5..9].copy_from_slice(&self.frame_seq.to_le_bytes());
        out[9..17].copy_from_slice(&self.capture_ts_100ns.to_le_bytes());
        out[17..21].copy_from_slice(&self.send_ts_us.to_le_bytes());
        out[21..25].copy_from_slice(&self.len.to_le_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < FRAME_HEADER_LEN {
            return None;
        }
        Some(Self {
            flags: bytes[0],
            epoch: u32::from_le_bytes(bytes[1..5].try_into().unwrap()),
            frame_seq: u32::from_le_bytes(bytes[5..9].try_into().unwrap()),
            capture_ts_100ns: u64::from_le_bytes(bytes[9..17].try_into().unwrap()),
            send_ts_us: u32::from_le_bytes(bytes[17..21].try_into().unwrap()),
            len: u32::from_le_bytes(bytes[21..25].try_into().unwrap()),
        })
    }
}

// ---------------------------------------------------------------------------
// Datagram video: fragment, NACK
// ---------------------------------------------------------------------------

/// Length of [`FragmentHeader`] on the wire, without the datagram kind byte.
pub const FRAGMENT_HEADER_LEN: usize = 11;
/// Kind byte plus fragment header.
pub const FRAGMENT_OVERHEAD: usize = 1 + FRAGMENT_HEADER_LEN;

/// Header of one fragment of a frame sent in datagrams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FragmentHeader {
    /// Low 16 bits of the frame's epoch.
    pub epoch: u16,
    pub frame_seq: u32,
    /// `0..frag_count` are data fragments, `frag_count..frag_count +
    /// parity_count` are parity fragments.
    pub frag_index: u16,
    /// Number of data fragments, at least 1.
    pub frag_count: u16,
    pub parity_count: u8,
}

impl FragmentHeader {
    pub fn encode_into(&self, out: &mut Vec<u8>) {
        out.push(DG_FRAGMENT);
        out.extend_from_slice(&self.epoch.to_le_bytes());
        out.extend_from_slice(&self.frame_seq.to_le_bytes());
        out.extend_from_slice(&self.frag_index.to_le_bytes());
        out.extend_from_slice(&self.frag_count.to_le_bytes());
        out.push(self.parity_count);
    }

    /// Parses a datagram that starts with `DG_FRAGMENT`; returns the header
    /// and the fragment body.
    pub fn decode(datagram: &[u8]) -> Option<(Self, &[u8])> {
        if datagram.len() < FRAGMENT_OVERHEAD || datagram[0] != DG_FRAGMENT {
            return None;
        }
        let header = Self {
            epoch: u16::from_le_bytes([datagram[1], datagram[2]]),
            frame_seq: u32::from_le_bytes(datagram[3..7].try_into().unwrap()),
            frag_index: u16::from_le_bytes([datagram[7], datagram[8]]),
            frag_count: u16::from_le_bytes([datagram[9], datagram[10]]),
            parity_count: datagram[11],
        };
        if header.frag_count == 0 || u32::from(header.frag_index) >= u32::from(header.frag_count) + u32::from(header.parity_count) {
            return None;
        }
        Some((header, &datagram[FRAGMENT_OVERHEAD..]))
    }
}

/// Longest NACK bitmap, in bytes (512 fragments).
pub const MAX_NACK_BITMAP: usize = 64;

/// "Send these data fragments of this frame again."
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nack {
    pub epoch: u16,
    pub frame_seq: u32,
    /// Fragment index bit 0 of the bitmap stands for.
    pub base: u16,
    /// Bit `i` (byte `i / 8`, bit `i % 8`, least significant first) set =
    /// fragment `base + i` is wanted.
    pub bitmap: Vec<u8>,
}

impl Nack {
    /// A NACK for the given fragment indices (ascending). Indices further
    /// than 512 past the first are left for the next NACK.
    pub fn for_indices(epoch: u16, frame_seq: u32, indices: &[u16]) -> Option<Self> {
        let base = *indices.first()?;
        let mut bitmap = Vec::new();
        for &index in indices {
            let bit = usize::from(index.checked_sub(base)?);
            if bit >= MAX_NACK_BITMAP * 8 {
                break;
            }
            if bitmap.len() <= bit / 8 {
                bitmap.resize(bit / 8 + 1, 0);
            }
            bitmap[bit / 8] |= 1 << (bit % 8);
        }
        Some(Self { epoch, frame_seq, base, bitmap })
    }

    pub fn indices(&self) -> Vec<u16> {
        let mut out = Vec::new();
        for (byte_index, byte) in self.bitmap.iter().enumerate() {
            for bit in 0..8 {
                if byte & (1 << bit) != 0 {
                    if let Some(index) = u16::try_from(byte_index * 8 + bit).ok().and_then(|i| self.base.checked_add(i)) {
                        out.push(index);
                    }
                }
            }
        }
        out
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(10 + self.bitmap.len());
        out.push(DG_NACK);
        out.extend_from_slice(&self.epoch.to_le_bytes());
        out.extend_from_slice(&self.frame_seq.to_le_bytes());
        out.extend_from_slice(&self.base.to_le_bytes());
        out.push(self.bitmap.len() as u8);
        out.extend_from_slice(&self.bitmap);
        out
    }

    pub fn decode(datagram: &[u8]) -> Option<Self> {
        if datagram.len() < 10 || datagram[0] != DG_NACK {
            return None;
        }
        let len = datagram[9] as usize;
        if len == 0 || len > MAX_NACK_BITMAP || datagram.len() < 10 + len {
            return None;
        }
        Some(Self {
            epoch: u16::from_le_bytes([datagram[1], datagram[2]]),
            frame_seq: u32::from_le_bytes(datagram[3..7].try_into().unwrap()),
            base: u16::from_le_bytes([datagram[7], datagram[8]]),
            bitmap: datagram[10..10 + len].to_vec(),
        })
    }
}

// ---------------------------------------------------------------------------
// Receiver report
// ---------------------------------------------------------------------------

/// Length of a `Feedback` datagram written by this version.
pub const FEEDBACK_LEN: usize = 43;

/// The video receiver's periodic report. Counters are totals since the link
/// started and wrap at 2^32.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReceiverReport {
    /// Counts reports; a report older than the last one seen is dropped.
    pub report_seq: u32,
    /// Highest `frameSeq` delivered to the application.
    pub highest_frame_seq: u32,
    pub frames_delivered: u32,
    /// Frames given up on (incomplete, cancelled, or undecodable after a gap).
    pub frames_dropped: u32,
    /// Frames the application reported as presented late.
    pub late_frames: u32,
    /// Slope of (arrival time minus `sendTsUs`) over the last second, in
    /// microseconds per second. Positive = a queue is building.
    pub delay_trend_us_per_s: i32,
    /// 95th percentile of arrival delay above the window minimum, in
    /// microseconds.
    pub jitter_us: u32,
    /// Data fragments rebuilt from parity.
    pub fec_recovered: u32,
    pub nacks_sent: u32,
    /// Fragments received, duplicates included.
    pub fragments_received: u32,
    /// Pictures waiting in the application's decoder.
    pub decoder_queue: u16,
}

impl ReceiverReport {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(FEEDBACK_LEN);
        out.push(DG_FEEDBACK);
        out.extend_from_slice(&self.report_seq.to_le_bytes());
        out.extend_from_slice(&self.highest_frame_seq.to_le_bytes());
        out.extend_from_slice(&self.frames_delivered.to_le_bytes());
        out.extend_from_slice(&self.frames_dropped.to_le_bytes());
        out.extend_from_slice(&self.late_frames.to_le_bytes());
        out.extend_from_slice(&self.delay_trend_us_per_s.to_le_bytes());
        out.extend_from_slice(&self.jitter_us.to_le_bytes());
        out.extend_from_slice(&self.fec_recovered.to_le_bytes());
        out.extend_from_slice(&self.nacks_sent.to_le_bytes());
        out.extend_from_slice(&self.fragments_received.to_le_bytes());
        out.extend_from_slice(&self.decoder_queue.to_le_bytes());
        out
    }

    /// Accepts a longer datagram too, so later versions can append fields.
    pub fn decode(datagram: &[u8]) -> Option<Self> {
        if datagram.len() < FEEDBACK_LEN || datagram[0] != DG_FEEDBACK {
            return None;
        }
        let u32_at = |at: usize| u32::from_le_bytes(datagram[at..at + 4].try_into().unwrap());
        Some(Self {
            report_seq: u32_at(1),
            highest_frame_seq: u32_at(5),
            frames_delivered: u32_at(9),
            frames_dropped: u32_at(13),
            late_frames: u32_at(17),
            delay_trend_us_per_s: u32_at(21) as i32,
            jitter_us: u32_at(25),
            fec_recovered: u32_at(29),
            nacks_sent: u32_at(33),
            fragments_received: u32_at(37),
            decoder_queue: u16::from_le_bytes([datagram[41], datagram[42]]),
        })
    }
}

/// `a` is later than `b` in 32-bit sequence space.
pub fn seq_after(a: u32, b: u32) -> bool {
    a != b && a.wrapping_sub(b) < 0x8000_0000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hello_matches_the_tcp_transport() {
        assert_eq!(&encode_hello(4), b"KELOCUBE_MIRR_004\0");
        assert_eq!(decode_hello(b"KELOCUBE_MIRR_004\0"), Some(4));
        assert_eq!(decode_hello(b"KELOCUBE_MIRR_0x4\0"), None);
        assert_eq!(decode_hello(b"KELOCUBE_MIRR_004\n"), None);
    }

    #[test]
    fn control_framing_round_trips_and_splits_large_packets() {
        let small = vec![17u8, 1, 2, 3];
        let large: Vec<u8> = (0..150_000u32).map(|i| i as u8).collect();
        let mut bytes = Vec::new();
        frame_control_packet(&small, &mut bytes);
        // stream id 0, chunk_len 8, packet_len 4, then the packet
        assert_eq!(&bytes[..11], &[0, 8, 0, 4, 0, 0, 0, 17, 1, 2, 3]);
        frame_control_packet(&large, &mut bytes);

        let mut deframer = Deframer::new(DEFAULT_MAX_PACKET);
        let mut packets = Vec::new();
        for piece in bytes.chunks(977) {
            packets.extend(deframer.feed(piece).unwrap());
        }
        assert_eq!(packets, vec![small, large]);
    }

    #[test]
    fn deframer_rejects_unknown_stream_ids_and_huge_packets() {
        assert!(Deframer::new(100).feed(&[9, 1, 0, 0]).is_err());
        assert!(Deframer::new(100).feed(&[0, 4, 0, 101, 0, 0, 0]).is_err());
    }

    #[test]
    fn frame_header_bytes() {
        let header = FrameHeader {
            flags: 1,
            epoch: 0x0102_0304,
            frame_seq: 0x1112_1314,
            capture_ts_100ns: 0x2122_2324_2526_2728,
            send_ts_us: 0x3132_3334,
            len: 0x4142_4344,
        };
        let bytes = header.encode();
        assert_eq!(
            bytes,
            [
                0x01, 0x04, 0x03, 0x02, 0x01, 0x14, 0x13, 0x12, 0x11, 0x28, 0x27, 0x26, 0x25, 0x24, 0x23, 0x22, 0x21,
                0x34, 0x33, 0x32, 0x31, 0x44, 0x43, 0x42, 0x41
            ]
        );
        assert_eq!(FrameHeader::decode(&bytes), Some(header));
    }

    #[test]
    fn fragment_header_bytes() {
        let header = FragmentHeader { epoch: 0x0102, frame_seq: 0x1112_1314, frag_index: 0x2122, frag_count: 0x3132, parity_count: 0x41 };
        let mut bytes = Vec::new();
        header.encode_into(&mut bytes);
        bytes.extend_from_slice(b"xy");
        assert_eq!(&bytes[..12], &[0x01, 0x02, 0x01, 0x14, 0x13, 0x12, 0x11, 0x22, 0x21, 0x32, 0x31, 0x41]);
        assert_eq!(FragmentHeader::decode(&bytes), Some((header, &b"xy"[..])));
        // an index outside data + parity is refused
        let bad = FragmentHeader { frag_index: 9, frag_count: 4, parity_count: 2, ..header };
        let mut bytes = Vec::new();
        bad.encode_into(&mut bytes);
        assert_eq!(FragmentHeader::decode(&bytes), None);
    }

    #[test]
    fn nack_bitmap_round_trips() {
        let nack = Nack::for_indices(7, 99, &[3, 4, 12, 40]).unwrap();
        assert_eq!(nack.base, 3);
        assert_eq!(nack.bitmap, vec![0b0000_0011, 0b0000_0010, 0, 0, 0b0010_0000]);
        let bytes = nack.encode();
        assert_eq!(&bytes[..10], &[0x02, 7, 0, 99, 0, 0, 0, 3, 0, 5]);
        let back = Nack::decode(&bytes).unwrap();
        assert_eq!(back.indices(), vec![3, 4, 12, 40]);
        assert!(Nack::for_indices(0, 0, &[]).is_none());
    }

    #[test]
    fn receiver_report_round_trips_and_tolerates_extra_bytes() {
        let report = ReceiverReport {
            report_seq: 1,
            highest_frame_seq: 2,
            frames_delivered: 3,
            frames_dropped: 4,
            late_frames: 5,
            delay_trend_us_per_s: -6,
            jitter_us: 7,
            fec_recovered: 8,
            nacks_sent: 9,
            fragments_received: 10,
            decoder_queue: 11,
        };
        let mut bytes = report.encode();
        assert_eq!(bytes.len(), FEEDBACK_LEN);
        bytes.extend_from_slice(&[1, 2, 3]);
        assert_eq!(ReceiverReport::decode(&bytes), Some(report));
    }

    #[test]
    fn auth_messages_round_trip_through_the_incremental_parser() {
        let host = HostAuth { host_id: "ffeeddccbbaa99887766554433221100".into(), device_id: "00112233445566778899aabbccddeeff".into(), proof: Some([7; 32]) };
        let bytes = host.encode().unwrap();
        assert_eq!(&bytes[..7], &[b'U', b'D', b'L', b'A', 1, 1, 32]);
        let mut parser = AuthParser::default();
        let mut fed = 0;
        loop {
            match parser.host().unwrap() {
                AuthStep::Need(n) => {
                    parser.push(&bytes[fed..fed + n]);
                    fed += n;
                }
                AuthStep::Done(parsed) => {
                    assert_eq!(parsed, host);
                    break;
                }
            }
        }
        assert_eq!(fed, bytes.len(), "the parser must not ask for more than the message");

        for device in [
            DeviceAuth { refusal: 0, device_id: "dev".into(), proof: Some([9; 32]) },
            DeviceAuth { refusal: 0, device_id: "dev".into(), proof: None },
            DeviceAuth { refusal: 3, device_id: String::new(), proof: None },
        ] {
            let bytes = device.encode().unwrap();
            let mut parser = AuthParser::default();
            let mut fed = 0;
            loop {
                match parser.device().unwrap() {
                    AuthStep::Need(n) => {
                        parser.push(&bytes[fed..fed + n]);
                        fed += n;
                    }
                    AuthStep::Done(parsed) => {
                        assert_eq!(parsed, device);
                        break;
                    }
                }
            }
            assert_eq!(fed, bytes.len());
        }
    }

    #[test]
    fn auth_parser_rejects_garbage() {
        let mut parser = AuthParser::default();
        parser.push(b"KELOC");
        assert!(parser.host().is_err());
        let mut parser = AuthParser::default();
        parser.push(b"UDLA\x02");
        assert!(parser.device().is_err());
        assert!(HostAuth { host_id: "a b".into(), device_id: String::new(), proof: None }.encode().is_err());
    }

    #[test]
    fn sequence_comparison_wraps() {
        assert!(seq_after(1, 0));
        assert!(seq_after(0, u32::MAX));
        assert!(!seq_after(5, 5));
        assert!(!seq_after(0, 1));
    }
}
