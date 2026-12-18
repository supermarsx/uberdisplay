//! Session layer on top of the accessory byte stream: the resync preamble,
//! the bye packet and the idle heartbeat. `PROTOCOL.md` in this crate is the
//! byte-exact description for the tablet side; the tests here pin the same
//! bytes.
//!
//! Why it exists: accessory mode outlives both apps. A host that starts while
//! the tablet is already in accessory mode can receive bytes left over from
//! the previous session, and the tablet can be in the middle of an old
//! packet. The preamble is a marker both ends can find again, and the nonce
//! ties the tablet's answer to this attempt and no earlier one.

use std::fmt;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use crate::link::{BulkIn, LinkReader};

/// Host to tablet: `UDAC`, version, 16 nonce bytes.
pub const PREAMBLE_MAGIC: [u8; 4] = *b"UDAC";
/// Tablet to host: `UDAK`, the same 16 nonce bytes.
pub const ACK_MAGIC: [u8; 4] = *b"UDAK";
/// Preamble version this crate sends.
pub const PREAMBLE_VERSION: u8 = 1;
pub const NONCE_LEN: usize = 16;
pub const PREAMBLE_LEN: usize = 4 + 1 + NONCE_LEN;
pub const ACK_LEN: usize = 4 + NONCE_LEN;

/// The mirror protocol version the host announces in its hello.
pub const HELLO_VERSION: u16 = 4;
pub const HELLO_LEN: usize = 18;

/// Stream id of control chunks. Streams 0 and 1 carry packets; this one
/// carries one control message per chunk and no packets.
pub const CONTROL_STREAM: u8 = 0xFF;
/// First body byte of a heartbeat chunk.
pub const CONTROL_HEARTBEAT: u8 = 0x01;
/// First body byte of a bye chunk.
pub const CONTROL_BYE: u8 = 0x02;

/// The tablet waits this long for the hello after its ack, then goes back
/// to looking for a preamble.
pub const HELLO_DEADLINE: Duration = Duration::from_millis(3000);

/// A side that has sent nothing for this long sends a heartbeat.
pub const HEARTBEAT_IDLE: Duration = Duration::from_millis(1000);
/// A side that has received nothing for this long gives the session up.
pub const PEER_SILENCE_LIMIT: Duration = Duration::from_millis(5000);

/// The host repeats the preamble this often until it is acknowledged.
pub const PREAMBLE_RETRY: Duration = Duration::from_millis(1000);
/// How long the host keeps trying before reporting that nobody answers.
pub const PREAMBLE_GIVE_UP: Duration = Duration::from_millis(10_000);
/// Stale bytes the host is prepared to throw away while looking for the ack.
pub const MAX_DISCARD: usize = 8 * 1024 * 1024;

/// The random value that ties an ack to one preamble.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Nonce(pub [u8; NONCE_LEN]);

impl Nonce {
    /// Fresh random bytes from the operating system.
    pub fn random() -> io::Result<Self> {
        let mut bytes = [0u8; NONCE_LEN];
        getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
        Ok(Nonce(bytes))
    }
}

impl fmt::Debug for Nonce {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

/// `UDAC` + version + nonce, 21 bytes.
pub fn encode_preamble(nonce: &Nonce) -> [u8; PREAMBLE_LEN] {
    let mut out = [0u8; PREAMBLE_LEN];
    out[..4].copy_from_slice(&PREAMBLE_MAGIC);
    out[4] = PREAMBLE_VERSION;
    out[5..].copy_from_slice(&nonce.0);
    out
}

/// `UDAK` + nonce, 20 bytes.
pub fn encode_ack(nonce: &Nonce) -> [u8; ACK_LEN] {
    let mut out = [0u8; ACK_LEN];
    out[..4].copy_from_slice(&ACK_MAGIC);
    out[4..].copy_from_slice(&nonce.0);
    out
}

/// The existing hello: `KELOCUBE_MIRR_###\0`.
pub fn encode_hello(version: u16) -> [u8; HELLO_LEN] {
    let text = format!("KELOCUBE_MIRR_{:03}\0", version % 1000);
    let mut out = [0u8; HELLO_LEN];
    out.copy_from_slice(text.as_bytes());
    out
}

/// Finds a fixed byte pattern in a stream fed one byte at a time.
#[derive(Debug, Clone)]
struct PatternScanner {
    pattern: Vec<u8>,
    window: Vec<u8>,
}

impl PatternScanner {
    fn new(pattern: &[u8]) -> Self {
        PatternScanner {
            pattern: pattern.to_vec(),
            window: Vec::with_capacity(pattern.len()),
        }
    }

    /// True when the pattern ends at this byte.
    fn push(&mut self, byte: u8) -> bool {
        if self.window.len() == self.pattern.len() {
            self.window.remove(0);
        }
        self.window.push(byte);
        self.window == self.pattern
    }
}

/// Host side: looks for the ack of one nonce, discarding everything before.
#[derive(Debug, Clone)]
pub struct AckScanner {
    scanner: PatternScanner,
    discarded: usize,
}

impl AckScanner {
    pub fn new(nonce: &Nonce) -> Self {
        AckScanner {
            scanner: PatternScanner::new(&encode_ack(nonce)),
            discarded: 0,
        }
    }

    /// Feeds one byte. True when the ack is complete: the next byte from the
    /// tablet is the first byte of the new session.
    pub fn push(&mut self, byte: u8) -> bool {
        self.discarded += 1;
        self.scanner.push(byte)
    }

    /// Bytes thrown away before the ack: stale data from an older session.
    /// Meaningful once [`push`](Self::push) has returned true.
    pub fn stale_bytes(&self) -> usize {
        self.discarded.saturating_sub(ACK_LEN)
    }
}

/// Tablet side, as a reference for the Android implementation and for the
/// simulated tablet in tests: looks for a preamble in whatever arrives.
#[derive(Debug, Clone, Default)]
pub struct PreambleScanner {
    window: Vec<u8>,
}

/// What the tablet found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreambleEvent {
    /// A version-1 preamble: answer with [`encode_ack`] of this nonce.
    Preamble(Nonce),
    /// The magic with a version this side does not know: do not answer, keep
    /// scanning.
    UnknownVersion(u8),
}

impl PreambleScanner {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feeds one byte. Returns an event when a whole preamble ends here.
    pub fn push(&mut self, byte: u8) -> Option<PreambleEvent> {
        if self.window.len() == PREAMBLE_LEN {
            self.window.remove(0);
        }
        self.window.push(byte);
        if self.window.len() < PREAMBLE_LEN || self.window[..4] != PREAMBLE_MAGIC {
            return None;
        }
        let version = self.window[4];
        let mut nonce = [0u8; NONCE_LEN];
        nonce.copy_from_slice(&self.window[5..]);
        self.window.clear();
        Some(if version == PREAMBLE_VERSION {
            PreambleEvent::Preamble(Nonce(nonce))
        } else {
            PreambleEvent::UnknownVersion(version)
        })
    }
}

/// Why a session ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByeReason {
    /// No reason given, or the user ended the session.
    Normal,
    /// The sending app is closing.
    AppClosing,
    /// The session continues on another transport.
    SwitchingTransport,
    /// The sender could not make sense of what it received.
    ProtocolError,
    /// The sender heard nothing for [`PEER_SILENCE_LIMIT`].
    PeerSilent,
    /// A value this version does not know.
    Other(u8),
}

impl ByeReason {
    pub fn to_byte(self) -> u8 {
        match self {
            ByeReason::Normal => 0,
            ByeReason::AppClosing => 1,
            ByeReason::SwitchingTransport => 2,
            ByeReason::ProtocolError => 3,
            ByeReason::PeerSilent => 4,
            ByeReason::Other(b) => b,
        }
    }

    pub fn from_byte(b: u8) -> Self {
        match b {
            0 => ByeReason::Normal,
            1 => ByeReason::AppClosing,
            2 => ByeReason::SwitchingTransport,
            3 => ByeReason::ProtocolError,
            4 => ByeReason::PeerSilent,
            b => ByeReason::Other(b),
        }
    }
}

/// A message on the control stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlMessage {
    /// "I am still here." Carries nothing and is never answered.
    Heartbeat,
    /// "This session is over." The link stays open for the next session.
    Bye(ByeReason),
    /// A code from a later version: ignore it.
    Unknown(u8),
}

impl ControlMessage {
    /// The body of the control chunk.
    pub fn body(&self) -> Vec<u8> {
        match self {
            ControlMessage::Heartbeat => vec![CONTROL_HEARTBEAT],
            ControlMessage::Bye(reason) => vec![CONTROL_BYE, reason.to_byte()],
            ControlMessage::Unknown(code) => vec![*code],
        }
    }

    /// The whole chunk as it goes on the wire in either direction: stream id
    /// `FF`, body length as u16 little endian, body.
    pub fn encode(&self) -> Vec<u8> {
        let body = self.body();
        let mut v = Vec::with_capacity(3 + body.len());
        v.push(CONTROL_STREAM);
        v.extend_from_slice(&(body.len() as u16).to_le_bytes());
        v.extend_from_slice(&body);
        v
    }

    /// Reads a received chunk. `None` when the chunk is not on the control
    /// stream, so that it is handled as packet data. Only the first body
    /// byte selects the message; a bye without a reason byte is a normal
    /// bye, and bytes after the known ones are ignored so bodies can grow.
    pub fn parse(stream_id: u8, body: &[u8]) -> Option<ControlMessage> {
        if stream_id != CONTROL_STREAM {
            return None;
        }
        Some(match body.first().copied() {
            Some(CONTROL_HEARTBEAT) => ControlMessage::Heartbeat,
            Some(CONTROL_BYE) => {
                ControlMessage::Bye(ByeReason::from_byte(body.get(1).copied().unwrap_or(0)))
            }
            other => ControlMessage::Unknown(other.unwrap_or(0)),
        })
    }
}

/// What the heartbeat clock asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockAction {
    /// Nothing to do; look again after this long at the latest.
    Wait(Duration),
    /// Write [`ControlMessage::Heartbeat`] now, then call [`LinkClock::sent`].
    SendHeartbeat,
    /// The peer has been silent too long: end the session.
    PeerSilent,
}

/// Idle heartbeat bookkeeping for one side of one session.
///
/// Any bytes count as activity: a side that is streaming video never sends a
/// heartbeat, and receiving anything proves the peer alive.
#[derive(Debug, Clone)]
pub struct LinkClock {
    last_sent: Instant,
    last_received: Instant,
}

impl LinkClock {
    pub fn new(now: Instant) -> Self {
        LinkClock {
            last_sent: now,
            last_received: now,
        }
    }

    /// Call after writing anything to the peer.
    pub fn sent(&mut self, now: Instant) {
        self.last_sent = now;
    }

    /// Call after reading anything from the peer.
    pub fn received(&mut self, now: Instant) {
        self.last_received = now;
    }

    pub fn poll(&self, now: Instant) -> ClockAction {
        let silent = now.saturating_duration_since(self.last_received);
        if silent >= PEER_SILENCE_LIMIT {
            return ClockAction::PeerSilent;
        }
        let idle = now.saturating_duration_since(self.last_sent);
        if idle >= HEARTBEAT_IDLE {
            return ClockAction::SendHeartbeat;
        }
        ClockAction::Wait((HEARTBEAT_IDLE - idle).min(PEER_SILENCE_LIMIT - silent))
    }
}

/// A reader whose blocking time can be bounded.
pub trait TimedRead: Read {
    /// `None` blocks. A read that runs out of time must fail with `TimedOut`
    /// or `WouldBlock` and must not lose data.
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()>;
}

impl<I: BulkIn> TimedRead for LinkReader<I> {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        LinkReader::set_read_timeout(self, timeout);
        Ok(())
    }
}

impl<T: TimedRead + ?Sized> TimedRead for &mut T {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        (**self).set_read_timeout(timeout)
    }
}

/// Failure to open a session.
#[derive(Debug)]
pub enum OpenError {
    /// The tablet never acknowledged the preamble: the app is not running,
    /// has not opened the accessory, or is an older version.
    NoAnswer { preambles_sent: u32, stale_bytes: usize },
    /// More stale data than [`MAX_DISCARD`] arrived without an ack.
    TooMuchStaleData(usize),
    Io(io::Error),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OpenError::NoAnswer { preambles_sent, stale_bytes } => write!(
                f,
                "the tablet did not acknowledge the session preamble ({preambles_sent} sent, {stale_bytes} unrelated bytes received)"
            ),
            OpenError::TooMuchStaleData(n) => {
                write!(f, "{n} bytes arrived without a session acknowledgement")
            }
            OpenError::Io(e) => write!(f, "accessory link error: {e}"),
        }
    }
}

impl std::error::Error for OpenError {}

/// What opening a session observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenReport {
    pub nonce: Nonce,
    /// How many times the preamble was sent before the ack came.
    pub preambles_sent: u32,
    /// Bytes from an older session that were thrown away.
    pub stale_bytes: usize,
}

/// Timing of [`open`]. The defaults are the documented protocol values.
#[derive(Debug, Clone, Copy)]
pub struct OpenConfig {
    pub retry: Duration,
    pub give_up: Duration,
}

impl Default for OpenConfig {
    fn default() -> Self {
        OpenConfig {
            retry: PREAMBLE_RETRY,
            give_up: PREAMBLE_GIVE_UP,
        }
    }
}

/// The reading side of an opened session.
///
/// The tablet acknowledges every preamble it sees. When the host had to send
/// the preamble more than once, further acks can therefore arrive after the
/// first, always before the tablet's first session byte. A session byte
/// stream starts with a stream id (`00`, `01` or `FF`), never with the `U` of
/// an ack, so this reader drops those late acks and then passes everything
/// through untouched.
pub struct SessionReader<R: Read> {
    inner: R,
    ack: [u8; ACK_LEN],
    /// Late acks that may still come.
    may_skip: u32,
    /// Bytes read while checking that have to be handed out first.
    pending: Vec<u8>,
}

impl<R: Read> SessionReader<R> {
    fn new(inner: R, nonce: &Nonce, may_skip: u32) -> Self {
        SessionReader {
            inner,
            ack: encode_ack(nonce),
            may_skip,
            pending: Vec::new(),
        }
    }

    pub fn get_mut(&mut self) -> &mut R {
        &mut self.inner
    }

    pub fn into_inner(self) -> R {
        self.inner
    }
}

impl<R: Read> Read for SessionReader<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        while self.pending.is_empty() && self.may_skip > 0 {
            // Collect bytes for as long as they spell the ack.
            let mut seen = Vec::with_capacity(ACK_LEN);
            while seen.len() < ACK_LEN {
                let mut byte = [0u8; 1];
                match self.inner.read(&mut byte) {
                    Ok(0) => break,
                    Ok(_) => {
                        seen.push(byte[0]);
                        if byte[0] != self.ack[seen.len() - 1] {
                            break;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) if seen.is_empty() => return Err(e),
                    Err(_) => break,
                }
            }
            if seen == self.ack {
                self.may_skip -= 1;
                continue;
            }
            self.may_skip = 0;
            if seen.is_empty() {
                return Ok(0);
            }
            self.pending = seen;
        }
        if !self.pending.is_empty() {
            let n = out.len().min(self.pending.len());
            out[..n].copy_from_slice(&self.pending[..n]);
            self.pending.drain(..n);
            return Ok(n);
        }
        self.inner.read(out)
    }
}

/// A failed [`open`], with the reader handed back.
pub struct OpenFailure<R> {
    pub error: OpenError,
    pub reader: R,
}

impl<R> fmt::Debug for OpenFailure<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.error)
    }
}

/// Host side of the session start, up to and including the hello.
///
/// Sends the preamble, discards whatever the tablet sends until the ack with
/// this nonce, repeating the preamble every [`PREAMBLE_RETRY`], then sends
/// the hello. The returned reader is positioned at the first byte of the new
/// session and blocks without a timeout again.
pub fn open<R: TimedRead, W: Write>(
    mut reader: R,
    writer: &mut W,
    nonce: Nonce,
    config: OpenConfig,
) -> Result<(SessionReader<R>, OpenReport), OpenFailure<R>> {
    let result = open_inner(&mut reader, writer, nonce, config);
    let _ = reader.set_read_timeout(None);
    let result = result.and_then(|report| {
        writer
            .write_all(&encode_hello(HELLO_VERSION))
            .map_err(OpenError::Io)?;
        Ok(report)
    });
    match result {
        Ok(report) => Ok((
            SessionReader::new(reader, &nonce, report.preambles_sent - 1),
            report,
        )),
        Err(error) => Err(OpenFailure { error, reader }),
    }
}

fn open_inner<R: TimedRead, W: Write>(
    reader: &mut R,
    writer: &mut W,
    nonce: Nonce,
    config: OpenConfig,
) -> Result<OpenReport, OpenError> {
    let preamble = encode_preamble(&nonce);
    let mut scanner = AckScanner::new(&nonce);
    let start = Instant::now();
    let mut preambles_sent = 0u32;
    let mut received = 0usize;
    loop {
        if start.elapsed() >= config.give_up {
            return Err(OpenError::NoAnswer {
                preambles_sent,
                stale_bytes: received,
            });
        }
        writer.write_all(&preamble).map_err(OpenError::Io)?;
        preambles_sent += 1;
        let attempt_ends = Instant::now() + config.retry;
        loop {
            let now = Instant::now();
            if now >= attempt_ends {
                break;
            }
            reader
                .set_read_timeout(Some(attempt_ends - now))
                .map_err(OpenError::Io)?;
            let mut byte = [0u8; 1];
            match reader.read(&mut byte) {
                Ok(0) => {
                    return Err(OpenError::Io(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "the link closed before the session was acknowledged",
                    )))
                }
                Ok(_) => {
                    received += 1;
                    if scanner.push(byte[0]) {
                        return Ok(OpenReport {
                            nonce,
                            preambles_sent,
                            stale_bytes: scanner.stale_bytes(),
                        });
                    }
                    if received > MAX_DISCARD {
                        return Err(OpenError::TooMuchStaleData(received));
                    }
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    break
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(OpenError::Io(e)),
            }
        }
    }
}

/// Sends the bye chunk. Call it before closing the link on purpose: closing
/// alone is invisible to the tablet, which stays in accessory mode with its
/// read blocked.
pub fn send_bye<W: Write>(writer: &mut W, reason: ByeReason) -> io::Result<()> {
    writer.write_all(&ControlMessage::Bye(reason).encode())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::sim;

    fn nonce() -> Nonce {
        Nonce([
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C, 0x0D,
            0x0E, 0x0F,
        ])
    }

    #[test]
    fn preamble_bytes_are_exact() {
        let p = encode_preamble(&nonce());
        assert_eq!(p.len(), 21);
        assert_eq!(
            p,
            [
                0x55, 0x44, 0x41, 0x43, // "UDAC"
                0x01, // version
                0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x0C,
                0x0D, 0x0E, 0x0F,
            ]
        );
    }

    #[test]
    fn ack_bytes_are_exact() {
        let a = encode_ack(&nonce());
        assert_eq!(a.len(), 20);
        assert_eq!(&a[..4], &[0x55, 0x44, 0x41, 0x4B]); // "UDAK"
        assert_eq!(&a[4..], &nonce().0);
    }

    #[test]
    fn hello_bytes_are_exact() {
        assert_eq!(&encode_hello(4), b"KELOCUBE_MIRR_004\0");
        assert_eq!(encode_hello(HELLO_VERSION).len(), HELLO_LEN);
    }

    #[test]
    fn control_chunk_bytes_are_exact() {
        assert_eq!(ControlMessage::Heartbeat.encode(), [0xFF, 0x01, 0x00, 0x01]);
        assert_eq!(
            ControlMessage::Bye(ByeReason::Normal).encode(),
            [0xFF, 0x02, 0x00, 0x02, 0x00]
        );
        assert_eq!(
            ControlMessage::Bye(ByeReason::AppClosing).encode(),
            [0xFF, 0x02, 0x00, 0x02, 0x01]
        );
    }

    #[test]
    fn control_chunks_parse_and_tolerate_growth() {
        use ControlMessage as M;
        for m in [
            M::Heartbeat,
            M::Bye(ByeReason::PeerSilent),
            M::Bye(ByeReason::Other(200)),
        ] {
            assert_eq!(M::parse(CONTROL_STREAM, &m.body()), Some(m));
        }
        // The tablet's bye has no reason byte.
        assert_eq!(M::parse(0xFF, &[0x02]), Some(M::Bye(ByeReason::Normal)));
        assert_eq!(
            M::parse(0xFF, &[0x02, 2, 99, 99]),
            Some(M::Bye(ByeReason::SwitchingTransport))
        );
        assert_eq!(M::parse(0xFF, &[0x01, 7, 7]), Some(M::Heartbeat));
        assert_eq!(M::parse(0xFF, &[0x09]), Some(M::Unknown(9)));
        assert_eq!(M::parse(0xFF, &[]), Some(M::Unknown(0)));
        // Packet streams are not control messages, whatever they carry.
        assert_eq!(M::parse(0, &[0x02]), None);
        assert_eq!(M::parse(1, &[0x01]), None);
    }

    #[test]
    fn ack_scanner_skips_stale_data_and_other_nonces() {
        let other = Nonce([0xEE; 16]);
        let mut stream = b"old session leftovers UDAK".to_vec();
        stream.extend_from_slice(&encode_ack(&other));
        let stale = stream.len();
        stream.extend_from_slice(&encode_ack(&nonce()));
        stream.extend_from_slice(b"NEW");
        let mut scanner = AckScanner::new(&nonce());
        let end = stream.iter().position(|&b| scanner.push(b)).unwrap();
        assert_eq!(&stream[end + 1..], b"NEW");
        assert_eq!(scanner.stale_bytes(), stale);
    }

    #[test]
    fn ack_scanner_finds_an_ack_that_overlaps_a_false_start() {
        // "UDAUDAK..." : the first "UDA" must not hide the real magic.
        let mut stream = b"UDA".to_vec();
        stream.extend_from_slice(&encode_ack(&nonce()));
        let mut scanner = AckScanner::new(&nonce());
        assert_eq!(stream.iter().filter(|&&b| scanner.push(b)).count(), 1);
    }

    #[test]
    fn preamble_scanner_finds_preambles_in_noise() {
        let mut stream = vec![0xFF; 100];
        stream.extend_from_slice(b"UDAUD");
        stream.extend_from_slice(&encode_preamble(&nonce()));
        let mut unknown = encode_preamble(&Nonce([7; 16]));
        unknown[4] = 9;
        stream.extend_from_slice(&unknown);
        stream.extend_from_slice(&encode_preamble(&Nonce([8; 16])));
        let mut scanner = PreambleScanner::new();
        let events: Vec<PreambleEvent> = stream.iter().filter_map(|&b| scanner.push(b)).collect();
        assert_eq!(
            events,
            vec![
                PreambleEvent::Preamble(nonce()),
                PreambleEvent::UnknownVersion(9),
                PreambleEvent::Preamble(Nonce([8; 16])),
            ]
        );
    }

    #[test]
    fn random_nonces_differ() {
        assert_ne!(Nonce::random().unwrap(), Nonce::random().unwrap());
    }

    /// A tablet that follows PROTOCOL.md: acks every preamble it sees until
    /// the hello arrives, then collects the session bytes.
    fn run_tablet(tablet: sim::SimTablet, stop: std::sync::mpsc::Receiver<()>) -> Vec<u8> {
        let mut scanner = PreambleScanner::new();
        let mut session = Vec::new();
        let mut after_ack: Vec<u8> = Vec::new();
        let mut in_session = false;
        while stop.try_recv().is_err() {
            let Some(bytes) = tablet.read() else {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            };
            for b in bytes {
                if in_session {
                    session.push(b);
                    continue;
                }
                after_ack.push(b);
                if after_ack.ends_with(&encode_hello(HELLO_VERSION)) {
                    in_session = true;
                    tablet.write(&[0x00, 0x01, 0x00, 0x2A]); // first session bytes
                }
                if let Some(PreambleEvent::Preamble(n)) = scanner.push(b) {
                    tablet.write(&encode_ack(&n));
                    after_ack.clear();
                }
            }
        }
        session
    }

    #[test]
    fn open_resyncs_past_stale_bytes_and_sends_the_hello() {
        let (link, tablet) = sim::pair(512);
        let (reader, mut writer, _shutdown) = link.split();
        // Leftovers of an older session, including an ack for an old nonce.
        tablet.write(&[0xAB; 3000]);
        tablet.write(&encode_ack(&Nonce([0x11; 16])));
        let (stop_tx, stop_rx) = std::sync::mpsc::channel();
        let t = {
            let tablet = tablet.clone();
            std::thread::spawn(move || run_tablet(tablet, stop_rx))
        };
        let (mut reader, report) =
            open(reader, &mut writer, nonce(), OpenConfig::default()).unwrap();
        assert_eq!(report.preambles_sent, 1);
        assert_eq!(report.stale_bytes, 3000 + ACK_LEN);
        // The first bytes after the ack belong to the new session.
        let mut b = [0u8; 4];
        reader.read_exact(&mut b).unwrap();
        assert_eq!(b, [0x00, 0x01, 0x00, 0x2A]);
        writer.write_all(b"session data").unwrap();
        std::thread::sleep(Duration::from_millis(30));
        stop_tx.send(()).unwrap();
        assert_eq!(t.join().unwrap(), b"session data");
    }

    #[test]
    fn open_repeats_the_preamble_and_late_acks_never_reach_the_session() {
        let (link, tablet) = sim::pair(512);
        let (reader, mut writer, _shutdown) = link.split();
        let (stop_tx, stop_rx) = std::sync::mpsc::channel();
        let t = {
            let tablet = tablet.clone();
            std::thread::spawn(move || {
                // The app is busy for a while; then it finds several
                // preambles waiting and acknowledges each of them.
                std::thread::sleep(Duration::from_millis(170));
                run_tablet(tablet, stop_rx)
            })
        };
        let config = OpenConfig {
            retry: Duration::from_millis(50),
            give_up: Duration::from_secs(5),
        };
        let (mut reader, report) = open(reader, &mut writer, nonce(), config).unwrap();
        assert!(report.preambles_sent >= 2, "{report:?}");
        // Whatever number of acks the tablet sent, the session starts clean.
        let mut b = [0u8; 4];
        reader.read_exact(&mut b).unwrap();
        assert_eq!(b, [0x00, 0x01, 0x00, 0x2A]);
        stop_tx.send(()).unwrap();
        t.join().unwrap();
    }

    #[test]
    fn session_reader_drops_only_whole_leading_acks() {
        let ack = encode_ack(&nonce());
        let read_all = |stream: Vec<u8>, may_skip: u32| {
            let mut r = SessionReader::new(std::io::Cursor::new(stream), &nonce(), may_skip);
            let mut out = Vec::new();
            r.read_to_end(&mut out).unwrap();
            out
        };
        let session = [0x00u8, 0x02, 0x00, 0x55, 0x44];
        // Two late acks, then the session.
        let stream = [&ack[..], &ack[..], &session[..]].concat();
        assert_eq!(read_all(stream.clone(), 2), session);
        // Not more than the number that can exist.
        assert_eq!(read_all(stream.clone(), 1), [&ack[..], &session[..]].concat());
        assert_eq!(read_all(stream.clone(), 0), stream);
        // Something that only starts like an ack is session data.
        let lookalike = [&ack[..7], &session[..]].concat();
        assert_eq!(read_all(lookalike.clone(), 3), lookalike);
        // An ack later in the stream is left alone.
        let later = [&session[..], &ack[..]].concat();
        assert_eq!(read_all(later.clone(), 3), later);
        assert_eq!(read_all(Vec::new(), 3), Vec::<u8>::new());
    }

    #[test]
    fn open_reports_a_tablet_that_never_answers() {
        let (link, tablet) = sim::pair(512);
        let (reader, mut writer, _shutdown) = link.split();
        tablet.write(b"noise");
        let config = OpenConfig {
            retry: Duration::from_millis(10),
            give_up: Duration::from_millis(45),
        };
        match open(reader, &mut writer, nonce(), config) {
            Err(OpenFailure {
                error: OpenError::NoAnswer { preambles_sent, stale_bytes },
                ..
            }) => {
                assert!(preambles_sent >= 2);
                assert_eq!(stale_bytes, 5);
            }
            other => panic!("{:?}", other.map(|r| r.1)),
        }
        // No hello after a failed open.
        let sent = tablet.read_all();
        assert_eq!(sent.len() % PREAMBLE_LEN, 0);
        assert!(sent.chunks(PREAMBLE_LEN).all(|c| c == encode_preamble(&nonce())));
    }

    #[test]
    fn open_surfaces_link_errors() {
        let (link, tablet) = sim::pair(512);
        let (reader, mut writer, _shutdown) = link.split();
        tablet.detach();
        assert!(matches!(
            open(reader, &mut writer, nonce(), OpenConfig::default()),
            Err(OpenFailure { error: OpenError::Io(_), .. })
        ));
    }

    #[test]
    fn bye_reaches_the_tablet_as_one_chunk() {
        let (mut link, tablet) = sim::pair(512);
        send_bye(link.writer(), ByeReason::AppClosing).unwrap();
        assert_eq!(tablet.read().unwrap(), [0xFF, 0x02, 0x00, 0x02, 0x01]);
    }

    #[test]
    fn clock_sends_heartbeats_only_when_idle() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut clock = LinkClock::new(t0);
        assert_eq!(clock.poll(t0), ClockAction::Wait(ms(1000)));
        assert_eq!(clock.poll(t0 + ms(400)), ClockAction::Wait(ms(600)));
        assert_eq!(clock.poll(t0 + ms(1000)), ClockAction::SendHeartbeat);
        clock.sent(t0 + ms(1000));
        // Ordinary traffic postpones the next heartbeat.
        clock.sent(t0 + ms(1900));
        clock.received(t0 + ms(1900));
        assert_eq!(clock.poll(t0 + ms(2500)), ClockAction::Wait(ms(400)));
        assert_eq!(clock.poll(t0 + ms(2900)), ClockAction::SendHeartbeat);
    }

    #[test]
    fn clock_reports_a_silent_peer() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut clock = LinkClock::new(t0);
        clock.sent(t0 + ms(4500));
        // The wait never overshoots the silence limit.
        assert_eq!(clock.poll(t0 + ms(4600)), ClockAction::Wait(ms(400)));
        assert_eq!(clock.poll(t0 + ms(5000)), ClockAction::PeerSilent);
        clock.received(t0 + ms(5001));
        assert_ne!(clock.poll(t0 + ms(5002)), ClockAction::PeerSilent);
    }
}
