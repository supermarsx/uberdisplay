//! The asynchronous core: QUIC endpoints, the authentication exchange, the
//! channels and the video paths. `blocking` wraps this for callers without
//! an async runtime.
//!
//! Everything here must be created inside a tokio runtime. Sending never
//! waits: it queues and returns, or answers `WouldBlock`.

use std::collections::{BTreeMap, VecDeque};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use quinn::{ConnectionError, ReadError, ReadExactError, RecvStream, SendStream, VarInt};
use tokio::sync::{mpsc, Notify};

use crate::auth::{self, ProofRole, FINGERPRINT_LEN};
use crate::config::{CongestionControl, ControlFraming, DialTarget, DialerConfig, LinkConfig, ListenerConfig, PeerDirectory, Role, VideoMode};
use crate::dgram::{self, DgramRx, DgramRxConfig, DgramRxOutput, DgramTx, DgramTxConfig};
use crate::error::{close_code, LinkError};
use crate::fec::FecLevel;
use crate::feedback::{DelayTracker, LinkFeedback, LossWindow, RttVariance};
use crate::sequencer::{FrameSequencer, SequencerOutput};
use crate::wire::{self, AuthParser, AuthStep, DeviceAuth, FragmentHeader, FrameHeader, HostAuth, Nack, ReceiverReport};

/// The channel a packet travels on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ChannelClass {
    /// Stream 0: reliable, ordered, both ways. Session control packets.
    Control = 0,
    /// Reliable, ordered, device to host, highest priority. Touch, pen and
    /// keys.
    Input = 1,
    /// Reliable, ordered, both ways, lowest priority. Profiles and other
    /// bulk data.
    Bulk = 2,
    /// Video frames (received only; send with `send_frame`). `data` is the
    /// 25-byte frame header followed by the access unit.
    Video = 3,
    /// Unreliable, unordered, latest wins. `FrameDone`, pointer moves.
    Datagram = 4,
    /// Not from the peer: something the link tells the application. `data`
    /// is one `event` code.
    Event = 5,
}

impl ChannelClass {
    pub fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => Self::Control,
            1 => Self::Input,
            2 => Self::Bulk,
            3 => Self::Video,
            4 => Self::Datagram,
            5 => Self::Event,
            _ => return None,
        })
    }
}

/// Codes of `ChannelClass::Event` packets.
pub mod event {
    /// The video receiver cannot continue without a keyframe: a frame was
    /// lost. Ask the sender for one (`Command` 1). Repeated every 500 ms
    /// while still waiting.
    pub const KEYFRAME_NEEDED: u8 = 1;
}

/// One received packet and the channel it came on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Received {
    pub class: ChannelClass,
    pub data: Vec<u8>,
}

/// Who is at the other end, known once the link is up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkInfo {
    pub role: Role,
    /// The peer's id as it stated it. Proven only when `paired`.
    pub peer_id: String,
    /// Both sides proved the pairing key for this TLS session.
    pub paired: bool,
    /// SHA-256 of the peer certificate's SubjectPublicKeyInfo. For an
    /// unpaired peer this is what a trust-on-first-use prompt shows.
    pub peer_fingerprint: [u8; FINGERPRINT_LEN],
    /// A pinned fingerprint was supplied and it matched.
    pub pinned: bool,
    pub remote_addr: SocketAddr,
    /// Version in the host's hello line (`Framed` control only, else 0).
    pub hello_version: u16,
}

/// A connection attempt the listener turned away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejection {
    pub remote_addr: SocketAddr,
    /// The host id the peer stated; empty when it did not get that far.
    pub peer_id: String,
    pub peer_fingerprint: [u8; FINGERPRINT_LEN],
    pub reason: LinkError,
}

/// Allowance for the peer's delayed acknowledgement when a frame's age is
/// turned into a backlog figure.
const ACK_ALLOWANCE: Duration = Duration::from_millis(6);
const PRIORITY_INPUT: i32 = 2;
const PRIORITY_CONTROL: i32 = 1;
const PRIORITY_BULK: i32 = i32::MIN / 2;
const DATAGRAM_SEND_BUFFER: usize = 64 * 1024;

/// Older frames first: priorities fall with the sequence number and stay
/// between control and bulk.
fn video_priority(frame_seq: u32) -> i32 {
    -1 - (frame_seq & 0xF_FFFF) as i32
}

/// Socket buffer sizes asked of the system. A keyframe leaves as a burst of
/// a few hundred kilobytes; the default UDP receive buffer (64 KiB on
/// Windows) overflows under it, which looks like packet loss on a perfect
/// network. The system may grant less (Linux and Android cap it at
/// `net.core.rmem_max`).
const SOCKET_RECEIVE_BUFFER: usize = 4 << 20;
const SOCKET_SEND_BUFFER: usize = 1 << 20;

/// A UDP socket with large buffers, ready for quinn.
fn bind_udp(addr: SocketAddr) -> std::io::Result<std::net::UdpSocket> {
    let socket = socket2::Socket::new(socket2::Domain::for_address(addr), socket2::Type::DGRAM, Some(socket2::Protocol::UDP))?;
    // Best effort: a refusal leaves the default size.
    let _ = socket.set_recv_buffer_size(SOCKET_RECEIVE_BUFFER);
    let _ = socket.set_send_buffer_size(SOCKET_SEND_BUFFER);
    socket.bind(&addr.into())?;
    socket.set_nonblocking(true)?;
    Ok(socket.into())
}

fn endpoint(addr: SocketAddr, server: Option<quinn::ServerConfig>) -> Result<quinn::Endpoint, LinkError> {
    let socket = bind_udp(addr)?;
    Ok(quinn::Endpoint::new(quinn::EndpointConfig::default(), server, socket, Arc::new(quinn::TokioRuntime))?)
}

fn transport_config(config: &LinkConfig) -> Result<Arc<quinn::TransportConfig>, LinkError> {
    let mut transport = quinn::TransportConfig::default();
    transport.keep_alive_interval(Some(Duration::from_millis(u64::from(config.keep_alive_ms.max(1)))));
    let idle = quinn::IdleTimeout::try_from(Duration::from_millis(u64::from(config.idle_timeout_ms.max(1))))
        .map_err(|_| LinkError::Invalid("idle timeout out of range".into()))?;
    transport.max_idle_timeout(Some(idle));
    transport.max_concurrent_uni_streams(1024u32.into());
    transport.max_concurrent_bidi_streams(8u32.into());
    let window = (config.max_frame_bytes as u64).clamp(1 << 20, 16 << 20) as u32;
    transport.stream_receive_window(window.into());
    transport.receive_window((window.saturating_mul(4)).into());
    transport.send_window(u64::from(window) * 2);
    transport.datagram_receive_buffer_size(Some(4 << 20));
    transport.datagram_send_buffer_size(DATAGRAM_SEND_BUFFER);
    match config.mtu_cap {
        0 => {}
        1200 => {
            transport.mtu_discovery_config(None);
        }
        cap if cap > 1200 => {
            let mut discovery = quinn::MtuDiscoveryConfig::default();
            discovery.upper_bound(cap);
            transport.mtu_discovery_config(Some(discovery));
        }
        _ => return Err(LinkError::Invalid("the MTU cap must be 0 or at least 1200".into())),
    }
    match config.congestion {
        CongestionControl::Cubic => transport.congestion_controller_factory(Arc::new(quinn::congestion::CubicConfig::default())),
        CongestionControl::NewReno => transport.congestion_controller_factory(Arc::new(quinn::congestion::NewRenoConfig::default())),
        CongestionControl::Bbr => transport.congestion_controller_factory(Arc::new(quinn::congestion::BbrConfig::default())),
    };
    // Ask the peer to acknowledge within 5 ms instead of 25: loss is seen
    // sooner and "delivered" follows the wire closely.
    let mut ack = quinn::AckFrequencyConfig::default();
    ack.max_ack_delay(Some(Duration::from_millis(5)));
    transport.ack_frequency_config(Some(ack));
    Ok(Arc::new(transport))
}

fn connection_error(error: &ConnectionError) -> LinkError {
    match error {
        ConnectionError::ApplicationClosed(close) => {
            let code = u32::try_from(close.error_code.into_inner()).unwrap_or(u32::MAX);
            LinkError::from_close_code(code, &String::from_utf8_lossy(&close.reason))
        }
        ConnectionError::TimedOut => LinkError::Closed { code: None, reason: "idle timeout".into() },
        ConnectionError::LocallyClosed => LinkError::Closed { code: None, reason: "closed locally".into() },
        other => LinkError::Closed { code: None, reason: other.to_string() },
    }
}

fn peer_fingerprint(conn: &quinn::Connection) -> Result<[u8; FINGERPRINT_LEN], LinkError> {
    let identity = conn.peer_identity().ok_or_else(|| LinkError::Handshake("the peer showed no certificate".into()))?;
    let certs = identity
        .downcast::<Vec<rustls::pki_types::CertificateDer<'static>>>()
        .map_err(|_| LinkError::Handshake("unexpected peer identity type".into()))?;
    let cert = certs.first().ok_or_else(|| LinkError::Handshake("the peer showed no certificate".into()))?;
    auth::spki_fingerprint(cert.as_ref())
}

fn exporter(conn: &quinn::Connection, host_id: &str, device_id: &str) -> Result<[u8; wire::EXPORTER_LEN], LinkError> {
    let context = auth::exporter_context(host_id, device_id)?;
    let mut out = [0u8; wire::EXPORTER_LEN];
    conn.export_keying_material(&mut out, wire::EXPORTER_LABEL, &context)
        .map_err(|_| LinkError::Tls("the TLS session did not export keying material".into()))?;
    Ok(out)
}

/// A read error during the preamble: prefer the peer's close code.
fn preamble_error(conn: &quinn::Connection, fallback: &str) -> LinkError {
    match conn.close_reason() {
        Some(reason) => connection_error(&reason),
        None => LinkError::Protocol(fallback.to_string()),
    }
}

async fn read_host_auth(conn: &quinn::Connection, recv: &mut RecvStream) -> Result<HostAuth, LinkError> {
    let mut parser = AuthParser::default();
    loop {
        match parser.host()? {
            AuthStep::Done(message) => return Ok(message),
            AuthStep::Need(n) => {
                let mut buffer = vec![0u8; n];
                recv.read_exact(&mut buffer).await.map_err(|_| preamble_error(conn, "the stream ended inside the auth preamble"))?;
                parser.push(&buffer);
            }
        }
    }
}

async fn read_device_auth(conn: &quinn::Connection, recv: &mut RecvStream) -> Result<DeviceAuth, LinkError> {
    let mut parser = AuthParser::default();
    loop {
        match parser.device()? {
            AuthStep::Done(message) => return Ok(message),
            AuthStep::Need(n) => {
                let mut buffer = vec![0u8; n];
                recv.read_exact(&mut buffer).await.map_err(|_| preamble_error(conn, "the stream ended inside the auth preamble"))?;
                parser.push(&buffer);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Link
// ---------------------------------------------------------------------------

struct Flight {
    queued: Instant,
    bytes: usize,
    cancelled: AtomicBool,
    cancel: Notify,
}

struct VideoTx {
    next_seq: u32,
    flights: BTreeMap<u32, Arc<Flight>>,
}

struct DgramJob {
    frame_seq: u32,
    datagrams: Vec<Vec<u8>>,
    flight: Arc<Flight>,
}

struct VideoRx {
    sequencer: FrameSequencer,
    delay: DelayTracker,
    last_keyframe_event: Option<Instant>,
}

#[derive(Default)]
struct Sampler {
    rtt_var: RttVariance,
    loss: Option<LossWindow>,
    loss_ratio: f32,
}

#[derive(Default)]
struct Counters {
    frames_sent: AtomicU64,
    frames_cancelled: AtomicU64,
    video_bytes_sent: AtomicU64,
    rx_frames_delivered: AtomicU32,
    rx_frames_dropped: AtomicU32,
    rx_highest_seq: AtomicU32,
    rx_video_seen: AtomicBool,
    app_late_frames: AtomicU32,
    app_decoder_queue: AtomicU16,
    report_seq: AtomicU32,
    datagrams_dropped: AtomicU64,
}

struct Inner {
    conn: quinn::Connection,
    runtime: tokio::runtime::Handle,
    config: LinkConfig,
    info: LinkInfo,
    started: Instant,
    rx: tokio::sync::Mutex<mpsc::Receiver<Received>>,
    rx_tx: mpsc::Sender<Received>,
    control_tx: mpsc::Sender<Vec<u8>>,
    input_tx: mpsc::Sender<Vec<u8>>,
    bulk_tx: mpsc::Sender<Vec<u8>>,
    dgram_jobs: mpsc::UnboundedSender<DgramJob>,
    /// Fragments to send again; they go out before queued frames.
    dgram_urgent: mpsc::UnboundedSender<Vec<u8>>,
    video_mode: AtomicU8,
    fec: AtomicU8,
    video_tx: Mutex<VideoTx>,
    dgram_tx: Mutex<DgramTx>,
    dgram_rx: Mutex<DgramRx>,
    dgram_pending: Notify,
    video_rx: tokio::sync::Mutex<VideoRx>,
    counters: Counters,
    sampler: Mutex<Sampler>,
    rtt_us: AtomicU32,
    remote_report: Mutex<Option<(ReceiverReport, Instant)>>,
    local_close: Mutex<Option<LinkError>>,
}

/// Closes the connection when the last `Link` handle goes away.
struct CloseOnDrop(quinn::Connection);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        self.0.close(VarInt::from_u32(close_code::NORMAL), b"dropped");
    }
}

/// An established, authenticated link. Cheap to clone; the connection is
/// closed when the last clone is dropped or `close` is called.
#[derive(Clone)]
pub struct Link {
    inner: Arc<Inner>,
    _guard: Arc<CloseOnDrop>,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Link").field("info", &self.inner.info).finish()
    }
}

struct LinkStreams {
    control_send: SendStream,
    control_recv: RecvStream,
}

impl Link {
    fn start(conn: quinn::Connection, config: LinkConfig, info: LinkInfo, streams: LinkStreams) -> Self {
        let (rx_tx, rx) = mpsc::channel(config.recv_queue.max(1));
        let (control_tx, control_rx) = mpsc::channel(config.send_queue.max(1));
        let (input_tx, input_rx) = mpsc::channel(config.send_queue.max(1));
        let (bulk_tx, bulk_rx) = mpsc::channel(config.send_queue.max(1));
        let (dgram_jobs, dgram_job_rx) = mpsc::unbounded_channel();
        let (dgram_urgent, dgram_urgent_rx) = mpsc::unbounded_channel();
        let deadline_us = u64::from(config.frame_deadline_ms) * 1000;
        let inner = Arc::new(Inner {
            runtime: tokio::runtime::Handle::current(),
            started: Instant::now(),
            rx: tokio::sync::Mutex::new(rx),
            rx_tx,
            control_tx,
            input_tx,
            bulk_tx,
            dgram_jobs,
            dgram_urgent,
            video_mode: AtomicU8::new(config.video_mode as u8),
            fec: AtomicU8::new(config.fec.code()),
            video_tx: Mutex::new(VideoTx { next_seq: 0, flights: BTreeMap::new() }),
            dgram_tx: Mutex::new(DgramTx::new(DgramTxConfig { retransmit_deadline_us: deadline_us, ..Default::default() })),
            dgram_rx: Mutex::new(DgramRx::new(DgramRxConfig {
                frame_deadline_us: deadline_us,
                max_frame_bytes: config.max_frame_bytes,
                ..Default::default()
            })),
            dgram_pending: Notify::new(),
            video_rx: tokio::sync::Mutex::new(VideoRx { sequencer: FrameSequencer::new(64), delay: DelayTracker::default(), last_keyframe_event: None }),
            counters: Counters::default(),
            sampler: Mutex::new(Sampler::default()),
            rtt_us: AtomicU32::new(conn.rtt().as_micros().min(u128::from(u32::MAX)) as u32),
            remote_report: Mutex::new(None),
            local_close: Mutex::new(None),
            conn: conn.clone(),
            config,
            info,
        });

        let LinkStreams { control_send, control_recv } = streams;
        let _ = control_send.set_priority(PRIORITY_CONTROL);
        tokio::spawn(write_control(inner.clone(), control_send, control_rx));
        tokio::spawn(read_control(inner.clone(), control_recv));
        tokio::spawn(run_bulk(inner.clone(), bulk_rx));
        tokio::spawn(run_input_sender(inner.clone(), input_rx));
        tokio::spawn(accept_uni_streams(inner.clone()));
        tokio::spawn(read_datagrams(inner.clone()));
        tokio::spawn(send_dgram_frames(inner.clone(), dgram_job_rx, dgram_urgent_rx));
        tokio::spawn(tick(inner.clone()));
        Self { inner, _guard: Arc::new(CloseOnDrop(conn)) }
    }

    /// Who the peer is and how far it is trusted.
    pub fn info(&self) -> LinkInfo {
        self.inner.info.clone()
    }

    /// True once the connection is closed, by either side or by silence.
    pub fn is_closed(&self) -> bool {
        self.inner.conn.close_reason().is_some()
    }

    /// Why the link closed; `None` while it is up.
    pub fn close_reason(&self) -> Option<LinkError> {
        let reason = self.inner.conn.close_reason()?;
        if matches!(reason, ConnectionError::LocallyClosed) {
            if let Some(local) = self.inner.local_close.lock().unwrap().clone() {
                return Some(local);
            }
        }
        Some(connection_error(&reason))
    }

    /// Closes the link with an application close code (`close_code`).
    pub fn close(&self, code: u32, reason: &str) {
        self.inner.local_close.lock().unwrap().get_or_insert(LinkError::Closed { code: Some(code), reason: reason.to_string() });
        self.inner.conn.close(VarInt::from_u32(code), reason.as_bytes());
    }

    /// Largest packet `send(ChannelClass::Datagram, ..)` takes right now.
    pub fn max_datagram_packet(&self) -> usize {
        self.inner.conn.max_datagram_size().map_or(0, |size| size.saturating_sub(1))
    }

    /// Queues one packet (`data_type` byte and payload) on a channel and
    /// returns at once.
    ///
    /// * `Control`: framed per section 7.2, or the raw bytes in `Raw` mode.
    /// * `Input`: device only.
    /// * `Bulk`: either side.
    /// * `Datagram`: sent at once or not at all; `TooLarge` when it does
    ///   not fit one datagram.
    ///
    /// `WouldBlock` means the channel's queue is full.
    pub fn send(&self, class: ChannelClass, packet: &[u8]) -> Result<(), LinkError> {
        let inner = &self.inner;
        if let Some(reason) = self.close_reason() {
            return Err(reason);
        }
        if packet.len() > inner.config.max_frame_bytes {
            return Err(LinkError::TooLarge { size: packet.len(), limit: inner.config.max_frame_bytes });
        }
        let queue = |tx: &mpsc::Sender<Vec<u8>>, bytes: Vec<u8>| match tx.try_send(bytes) {
            Ok(()) => Ok(()),
            Err(mpsc::error::TrySendError::Full(_)) => Err(LinkError::WouldBlock),
            Err(mpsc::error::TrySendError::Closed(_)) => Err(LinkError::Closed { code: None, reason: "channel closed".into() }),
        };
        let prefixed = |packet: &[u8]| {
            let mut bytes = Vec::with_capacity(4 + packet.len());
            bytes.extend_from_slice(&(packet.len() as u32).to_le_bytes());
            bytes.extend_from_slice(packet);
            bytes
        };
        match class {
            ChannelClass::Control => {
                let bytes = match inner.config.control {
                    ControlFraming::Framed => {
                        let mut bytes = Vec::with_capacity(packet.len() + 16);
                        wire::frame_control_packet(packet, &mut bytes);
                        bytes
                    }
                    ControlFraming::Raw => packet.to_vec(),
                };
                queue(&inner.control_tx, bytes)
            }
            ChannelClass::Input => {
                if inner.info.role != Role::Device {
                    return Err(LinkError::Invalid("the input channel runs from the device to the host".into()));
                }
                queue(&inner.input_tx, prefixed(packet))
            }
            ChannelClass::Bulk => queue(&inner.bulk_tx, prefixed(packet)),
            ChannelClass::Datagram => {
                let limit = self.max_datagram_packet();
                if packet.len() > limit {
                    return Err(LinkError::TooLarge { size: packet.len(), limit });
                }
                let mut bytes = Vec::with_capacity(1 + packet.len());
                bytes.push(wire::DG_PACKET);
                bytes.extend_from_slice(packet);
                // quinn makes room in a full buffer by discarding the
                // oldest datagram, which could be a video fragment.
                if inner.conn.datagram_send_buffer_space() < bytes.len() {
                    return Err(LinkError::WouldBlock);
                }
                inner.conn.send_datagram(Bytes::from(bytes)).map_err(|e| match e {
                    quinn::SendDatagramError::TooLarge => LinkError::TooLarge { size: packet.len(), limit },
                    quinn::SendDatagramError::ConnectionLost(e) => connection_error(&e),
                    other => LinkError::Invalid(other.to_string()),
                })
            }
            ChannelClass::Video => Err(LinkError::Invalid("video is sent with send_frame".into())),
            ChannelClass::Event => Err(LinkError::Invalid("events are not sent".into())),
        }
    }

    /// Hands one access unit to the link and returns its `frameSeq` at
    /// once. `flags` bit 0 marks a keyframe; `epoch` is the `encoderId` of
    /// the frame's `Configure`. `WouldBlock` means too many frames are
    /// still on their way: skip capture, or cancel them.
    pub fn send_frame(&self, flags: u8, epoch: u32, capture_ts_100ns: u64, data: &[u8]) -> Result<u32, LinkError> {
        let inner = &self.inner;
        if let Some(reason) = self.close_reason() {
            return Err(reason);
        }
        if data.len() > inner.config.max_frame_bytes {
            return Err(LinkError::TooLarge { size: data.len(), limit: inner.config.max_frame_bytes });
        }
        let now = Instant::now();
        let send_ts_us = now.duration_since(inner.started).as_micros() as u32;
        let datagram_mode = inner.video_mode.load(Ordering::Relaxed) == VideoMode::Datagram as u8;
        let max_datagram = inner.conn.max_datagram_size();

        let mut video = inner.video_tx.lock().unwrap();
        if video.flights.len() >= inner.config.max_inflight_frames.max(1) {
            return Err(LinkError::WouldBlock);
        }
        let frame_seq = video.next_seq;
        let header = FrameHeader { flags, epoch, frame_seq, capture_ts_100ns, send_ts_us, len: data.len() as u32 };
        let flight = Arc::new(Flight { queued: now, bytes: data.len(), cancelled: AtomicBool::new(false), cancel: Notify::new() });

        if datagram_mode {
            let max_datagram = max_datagram.ok_or_else(|| LinkError::Invalid("the peer does not accept datagrams".into()))?;
            let level = FecLevel::from_code(inner.fec.load(Ordering::Relaxed)).unwrap_or_default();
            let loss = inner.sampler.lock().unwrap().loss_ratio;
            let percent = level.percent(inner.rtt_us.load(Ordering::Relaxed), loss);
            let fragmented = dgram::fragment_frame(&header, data, max_datagram, percent)?;
            inner.dgram_tx.lock().unwrap().remember(&fragmented, now.duration_since(inner.started).as_micros() as u64);
            video.flights.insert(frame_seq, flight.clone());
            video.next_seq = frame_seq.wrapping_add(1);
            drop(video);
            let _ = inner.dgram_jobs.send(DgramJob { frame_seq, datagrams: fragmented.datagrams, flight });
        } else {
            let mut bytes = Vec::with_capacity(1 + wire::FRAME_HEADER_LEN + data.len());
            bytes.push(wire::STREAM_VIDEO);
            bytes.extend_from_slice(&header.encode());
            bytes.extend_from_slice(data);
            video.flights.insert(frame_seq, flight.clone());
            video.next_seq = frame_seq.wrapping_add(1);
            drop(video);
            inner.runtime.spawn(send_frame_stream(inner.clone(), frame_seq, bytes, flight));
        }
        inner.counters.frames_sent.fetch_add(1, Ordering::Relaxed);
        inner.counters.video_bytes_sent.fetch_add(data.len() as u64, Ordering::Relaxed);
        Ok(frame_seq)
    }

    /// Abandons every frame that is still on its way (their streams are
    /// reset, their datagrams no longer sent or repeated) and returns how
    /// many. The next frame must be a keyframe.
    pub fn cancel_stale_frames(&self) -> u32 {
        let flights: Vec<Arc<Flight>> = self.inner.video_tx.lock().unwrap().flights.values().cloned().collect();
        let mut cancelled = 0;
        for flight in flights {
            if !flight.cancelled.swap(true, Ordering::SeqCst) {
                flight.cancel.notify_one();
                cancelled += 1;
            }
        }
        self.inner.dgram_tx.lock().unwrap().clear();
        self.inner.counters.frames_cancelled.fetch_add(u64::from(cancelled), Ordering::Relaxed);
        cancelled
    }

    /// Switches how this side sends video from the next frame on.
    pub fn set_video_mode(&self, mode: VideoMode) {
        self.inner.video_mode.store(mode as u8, Ordering::Relaxed);
    }

    /// Changes the parity level of datagram mode from the next frame on.
    pub fn set_fec(&self, level: FecLevel) {
        self.inner.fec.store(level.code(), Ordering::Relaxed);
    }

    /// The receiving application's decoder state, carried to the sender in
    /// the next receiver report: pictures waiting, and the running total of
    /// pictures presented late.
    pub fn report_decoder(&self, queue_depth: u16, late_frames_total: u32) {
        self.inner.counters.app_decoder_queue.store(queue_depth, Ordering::Relaxed);
        self.inner.counters.app_late_frames.store(late_frames_total, Ordering::Relaxed);
    }

    /// The next packet from the peer, or event from the link, with its
    /// channel. Waits; returns the close reason once the link is closed and
    /// everything received has been handed out.
    pub async fn recv(&self) -> Result<Received, LinkError> {
        let mut rx = self.inner.rx.lock().await;
        tokio::select! {
            biased;
            item = rx.recv() => item.ok_or_else(|| LinkError::Closed { code: None, reason: "receive queue closed".into() }),
            _ = self.inner.conn.closed() => match rx.try_recv() {
                Ok(item) => Ok(item),
                Err(_) => Err(self.close_reason().unwrap_or(LinkError::Closed { code: None, reason: "closed".into() })),
            },
        }
    }

    /// What the sender needs to adapt: see [`LinkFeedback`].
    pub fn feedback(&self) -> LinkFeedback {
        let inner = &self.inner;
        let stats = inner.conn.stats();
        let rtt = inner.conn.rtt();
        let (loss_ratio, rtt_var_us) = {
            let sampler = inner.sampler.lock().unwrap();
            (sampler.loss_ratio, sampler.rtt_var.deviation_us())
        };
        let (oldest, flight_bytes) = {
            let video = inner.video_tx.lock().unwrap();
            (video.flights.values().map(|f| f.queued).min(), video.flights.values().map(|f| f.bytes as u64).sum::<u64>())
        };
        let datagram_mode = inner.video_mode.load(Ordering::Relaxed) == VideoMode::Datagram as u8;
        let buffered = DATAGRAM_SEND_BUFFER.saturating_sub(inner.conn.datagram_send_buffer_space()) as u64;
        let age = oldest.map_or(Duration::ZERO, |queued| queued.elapsed());
        let send_backlog_ms = if datagram_mode {
            // Frames not yet handed to QUIC, plus what QUIC still holds at
            // the rate the congestion window allows.
            let drain_ms = if stats.path.cwnd > 0 { buffered as f64 * rtt.as_secs_f64() * 1000.0 / stats.path.cwnd as f64 } else { 0.0 };
            age.as_millis() as u32 + drain_ms as u32
        } else {
            age.saturating_sub(rtt + ACK_ALLOWANCE).as_millis() as u32
        };
        let (dgram_retransmits, fec_sent, nacks) = {
            let tx = inner.dgram_tx.lock().unwrap();
            (tx.retransmits, tx.fec_sent, tx.nacks)
        };
        let report = *inner.remote_report.lock().unwrap();
        let (remote, report_age_ms) = match report {
            Some((report, at)) => (report, at.elapsed().as_millis().min(u128::from(u32::MAX - 1)) as u32),
            None => (ReceiverReport::default(), u32::MAX),
        };
        LinkFeedback {
            rtt_us: rtt.as_micros().min(u128::from(u32::MAX)) as u32,
            rtt_var_us,
            loss_ratio,
            cwnd_bytes: stats.path.cwnd,
            send_backlog_ms,
            send_backlog_bytes: flight_bytes + if datagram_mode { buffered } else { 0 },
            delay_trend_ms_per_s: remote.delay_trend_us_per_s as f32 / 1000.0,
            jitter_us: remote.jitter_us,
            late_frames: remote.late_frames,
            decoder_queue: remote.decoder_queue,
            path_mtu: stats.path.current_mtu,
            max_datagram: inner.conn.max_datagram_size().unwrap_or(0).min(usize::from(u16::MAX)) as u16,
            sent_packets: stats.path.sent_packets,
            lost_packets: stats.path.lost_packets,
            congestion_events: stats.path.congestion_events,
            retransmits: dgram_retransmits,
            fec_sent,
            fec_recovered: u64::from(remote.fec_recovered),
            nacks,
            frames_sent: inner.counters.frames_sent.load(Ordering::Relaxed),
            frames_cancelled: inner.counters.frames_cancelled.load(Ordering::Relaxed),
            frames_delivered: remote.frames_delivered,
            frames_dropped: remote.frames_dropped,
            video_bytes_sent: inner.counters.video_bytes_sent.load(Ordering::Relaxed),
            report_age_ms,
        }
    }

    /// This side's own receiving statistics: what it reports to the sender.
    pub fn receiver_report(&self) -> ReceiverReport {
        local_report(&self.inner, None)
    }

    /// Latest-wins packets dropped because `recv` was not called fast
    /// enough.
    pub fn datagrams_dropped(&self) -> u64 {
        self.inner.counters.datagrams_dropped.load(Ordering::Relaxed)
    }
}

fn local_report(inner: &Inner, video_rx: Option<&VideoRx>) -> ReceiverReport {
    let stats = inner.dgram_rx.lock().unwrap().stats;
    let (trend, jitter) = match video_rx {
        Some(video_rx) => (video_rx.delay.trend_us_per_s(), video_rx.delay.jitter_us()),
        None => match inner.video_rx.try_lock() {
            Ok(video_rx) => (video_rx.delay.trend_us_per_s(), video_rx.delay.jitter_us()),
            Err(_) => (0, 0),
        },
    };
    ReceiverReport {
        report_seq: inner.counters.report_seq.load(Ordering::Relaxed),
        highest_frame_seq: inner.counters.rx_highest_seq.load(Ordering::Relaxed),
        frames_delivered: inner.counters.rx_frames_delivered.load(Ordering::Relaxed),
        frames_dropped: inner.counters.rx_frames_dropped.load(Ordering::Relaxed),
        late_frames: inner.counters.app_late_frames.load(Ordering::Relaxed),
        delay_trend_us_per_s: trend,
        jitter_us: jitter,
        fec_recovered: stats.fec_recovered as u32,
        nacks_sent: stats.nacks_sent as u32,
        fragments_received: stats.fragments_received as u32,
        decoder_queue: inner.counters.app_decoder_queue.load(Ordering::Relaxed),
    }
}

// ---------------------------------------------------------------------------
// Tasks
// ---------------------------------------------------------------------------

fn protocol_close(inner: &Inner, what: &str) {
    inner.local_close.lock().unwrap().get_or_insert(LinkError::Protocol(what.to_string()));
    inner.conn.close(VarInt::from_u32(close_code::PROTOCOL), what.as_bytes());
}

async fn write_control(inner: Arc<Inner>, mut send: SendStream, mut rx: mpsc::Receiver<Vec<u8>>) {
    while let Some(bytes) = rx.recv().await {
        if send.write_all(&bytes).await.is_err() {
            break;
        }
    }
    drop(inner);
}

async fn read_control(inner: Arc<Inner>, mut recv: RecvStream) {
    let mut deframer = wire::Deframer::new(inner.config.max_frame_bytes);
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        let len = match recv.read(&mut buffer).await {
            Ok(Some(len)) => len,
            // The control stream never ends while the link is up.
            Ok(None) => {
                protocol_close(&inner, "the control stream ended");
                return;
            }
            Err(_) => return,
        };
        match inner.config.control {
            ControlFraming::Raw => {
                if inner.rx_tx.send(Received { class: ChannelClass::Control, data: buffer[..len].to_vec() }).await.is_err() {
                    return;
                }
            }
            ControlFraming::Framed => match deframer.feed(&buffer[..len]) {
                Ok(packets) => {
                    for data in packets {
                        if inner.rx_tx.send(Received { class: ChannelClass::Control, data }).await.is_err() {
                            return;
                        }
                    }
                }
                Err(_) => {
                    protocol_close(&inner, "bad framing on the control stream");
                    return;
                }
            },
        }
    }
}

/// Reads `u32 len ‖ packet` records from a reliable stream into the receive
/// queue.
async fn read_packets(inner: &Arc<Inner>, recv: &mut RecvStream, class: ChannelClass) {
    loop {
        let mut len = [0u8; 4];
        if recv.read_exact(&mut len).await.is_err() {
            return;
        }
        let len = u32::from_le_bytes(len) as usize;
        if len > inner.config.max_frame_bytes {
            protocol_close(inner, "oversized packet");
            return;
        }
        let mut data = vec![0u8; len];
        if recv.read_exact(&mut data).await.is_err() {
            return;
        }
        if inner.rx_tx.send(Received { class, data }).await.is_err() {
            return;
        }
    }
}

async fn write_packets(send: &mut SendStream, rx: &mut mpsc::Receiver<Vec<u8>>) {
    while let Some(bytes) = rx.recv().await {
        if send.write_all(&bytes).await.is_err() {
            return;
        }
    }
}

/// The bulk stream: the host opens it and writes the tag at once; the
/// device accepts it. Packets queued on the device before it arrives wait
/// in the channel.
async fn run_bulk(inner: Arc<Inner>, mut rx: mpsc::Receiver<Vec<u8>>) {
    let (mut send, mut recv) = match inner.info.role {
        Role::Host => {
            let Ok((mut send, recv)) = inner.conn.open_bi().await else { return };
            let _ = send.set_priority(PRIORITY_BULK);
            if send.write_all(&[wire::STREAM_BULK]).await.is_err() {
                return;
            }
            (send, recv)
        }
        Role::Device => {
            let Ok((send, mut recv)) = inner.conn.accept_bi().await else { return };
            let _ = send.set_priority(PRIORITY_BULK);
            let mut tag = [0u8; 1];
            if recv.read_exact(&mut tag).await.is_err() {
                return;
            }
            if tag[0] != wire::STREAM_BULK {
                protocol_close(&inner, "unknown bidirectional stream");
                return;
            }
            (send, recv)
        }
    };
    let reader = inner.clone();
    tokio::join!(write_packets(&mut send, &mut rx), async move { read_packets(&reader, &mut recv, ChannelClass::Bulk).await });
}

/// The input stream: the device opens it lazily, with the first packet.
async fn run_input_sender(inner: Arc<Inner>, mut rx: mpsc::Receiver<Vec<u8>>) {
    if inner.info.role != Role::Device {
        return;
    }
    let Some(first) = rx.recv().await else { return };
    let Ok(mut send) = inner.conn.open_uni().await else { return };
    let _ = send.set_priority(PRIORITY_INPUT);
    let mut opening = Vec::with_capacity(1 + first.len());
    opening.push(wire::STREAM_INPUT);
    opening.extend_from_slice(&first);
    if send.write_all(&opening).await.is_err() {
        return;
    }
    write_packets(&mut send, &mut rx).await;
}

async fn accept_uni_streams(inner: Arc<Inner>) {
    while let Ok(recv) = inner.conn.accept_uni().await {
        tokio::spawn(handle_uni_stream(inner.clone(), recv));
    }
}

/// The frame number a reset stream carried in its error code.
fn reset_frame_seq(error: &ReadExactError) -> Option<u32> {
    match error {
        ReadExactError::ReadError(ReadError::Reset(code)) => u32::try_from(code.into_inner()).ok(),
        _ => None,
    }
}

async fn handle_uni_stream(inner: Arc<Inner>, mut recv: RecvStream) {
    let mut tag = [0u8; 1];
    if let Err(error) = recv.read_exact(&mut tag).await {
        // Only frame streams are ever reset, and the code is the frame.
        if let Some(frame_seq) = reset_frame_seq(&error) {
            video_lost(&inner, frame_seq).await;
        }
        return;
    }
    match tag[0] {
        wire::STREAM_VIDEO => {
            let mut header = [0u8; wire::FRAME_HEADER_LEN];
            if let Err(error) = recv.read_exact(&mut header).await {
                if let Some(frame_seq) = reset_frame_seq(&error) {
                    video_lost(&inner, frame_seq).await;
                }
                return;
            }
            let header = FrameHeader::decode(&header).expect("25 bytes");
            if header.len as usize > inner.config.max_frame_bytes {
                protocol_close(&inner, "oversized frame");
                return;
            }
            let mut data = vec![0u8; header.len as usize];
            match recv.read_exact(&mut data).await {
                Ok(()) => video_complete(&inner, header, data).await,
                Err(error) => {
                    if reset_frame_seq(&error).is_some() {
                        video_lost(&inner, header.frame_seq).await;
                    }
                }
            }
        }
        wire::STREAM_INPUT if inner.info.role == Role::Host => read_packets(&inner, &mut recv, ChannelClass::Input).await,
        _ => protocol_close(&inner, "unknown unidirectional stream"),
    }
}

async fn video_complete(inner: &Arc<Inner>, header: FrameHeader, data: Vec<u8>) {
    let arrival_us = inner.started.elapsed().as_micros() as u64;
    let mut video_rx = inner.video_rx.lock().await;
    inner.counters.rx_video_seen.store(true, Ordering::Relaxed);
    video_rx.delay.on_frame(header.send_ts_us, arrival_us);
    let out = video_rx.sequencer.push(header, data);
    deliver(inner, &mut video_rx, out).await;
}

async fn video_lost(inner: &Arc<Inner>, frame_seq: u32) {
    let mut video_rx = inner.video_rx.lock().await;
    inner.counters.rx_video_seen.store(true, Ordering::Relaxed);
    let out = video_rx.sequencer.mark_lost(frame_seq);
    deliver(inner, &mut video_rx, out).await;
}

/// Hands sequenced frames to the application in order. Called with the
/// video lock held so two completions cannot interleave.
async fn deliver(inner: &Arc<Inner>, video_rx: &mut VideoRx, out: SequencerOutput) {
    inner.counters.rx_frames_dropped.fetch_add(out.dropped, Ordering::Relaxed);
    for frame in out.frames {
        inner.counters.rx_frames_delivered.fetch_add(1, Ordering::Relaxed);
        inner.counters.rx_highest_seq.store(frame.header.frame_seq, Ordering::Relaxed);
        let mut data = Vec::with_capacity(wire::FRAME_HEADER_LEN + frame.data.len());
        data.extend_from_slice(&frame.header.encode());
        data.extend_from_slice(&frame.data);
        if inner.rx_tx.send(Received { class: ChannelClass::Video, data }).await.is_err() {
            return;
        }
    }
    if out.keyframe_needed {
        video_rx.last_keyframe_event = Some(Instant::now());
        let _ = inner.rx_tx.try_send(Received { class: ChannelClass::Event, data: vec![event::KEYFRAME_NEEDED] });
    }
}

async fn send_frame_stream(inner: Arc<Inner>, frame_seq: u32, bytes: Vec<u8>, flight: Arc<Flight>) {
    let opened = tokio::select! {
        opened = inner.conn.open_uni() => opened.ok(),
        _ = flight.cancel.notified() => None,
    };
    if let Some(mut send) = opened {
        let _ = send.set_priority(video_priority(frame_seq));
        let cancelled = tokio::select! {
            _ = async {
                if send.write_all(&bytes).await.is_ok() && send.finish().is_ok() {
                    // Resolves when the peer has acknowledged everything.
                    let _ = send.stopped().await;
                }
            } => false,
            _ = flight.cancel.notified() => true,
        };
        if cancelled {
            // The error code tells the receiver which frame is gone, even
            // when no byte of it arrived.
            let _ = send.reset(VarInt::from_u32(frame_seq));
        }
    }
    inner.video_tx.lock().unwrap().flights.remove(&frame_seq);
}

/// The one task that puts video datagrams on the wire. It waits for room in
/// QUIC's datagram buffer, so a congested link shows up as backlog; sending
/// without waiting would make quinn discard the oldest queued datagram to
/// make room. Retransmissions overtake queued frames.
async fn send_dgram_frames(inner: Arc<Inner>, mut jobs: mpsc::UnboundedReceiver<DgramJob>, mut urgent: mpsc::UnboundedReceiver<Vec<u8>>) {
    loop {
        let job = tokio::select! {
            biased;
            again = urgent.recv() => {
                let Some(datagram) = again else { return };
                if matches!(inner.conn.send_datagram_wait(Bytes::from(datagram)).await, Err(quinn::SendDatagramError::ConnectionLost(_))) {
                    return;
                }
                continue;
            }
            job = jobs.recv() => match job {
                Some(job) => job,
                None => return,
            },
        };
        inner.dgram_tx.lock().unwrap().mark_sent(job.frame_seq, inner.started.elapsed().as_micros() as u64);
        for datagram in job.datagrams {
            while let Ok(again) = urgent.try_recv() {
                let _ = inner.conn.send_datagram_wait(Bytes::from(again)).await;
            }
            if job.flight.cancelled.load(Ordering::Relaxed) {
                break;
            }
            match inner.conn.send_datagram_wait(Bytes::from(datagram)).await {
                Ok(()) => {}
                Err(quinn::SendDatagramError::TooLarge) => break,
                Err(_) => return,
            }
        }
        inner.video_tx.lock().unwrap().flights.remove(&job.frame_seq);
    }
}

/// Sends a small link-level datagram (NACK, receiver report) unless that
/// would push a queued datagram out.
fn send_small_datagram(inner: &Inner, bytes: Vec<u8>) {
    if inner.conn.datagram_send_buffer_space() >= bytes.len() {
        let _ = inner.conn.send_datagram(Bytes::from(bytes));
    }
}

async fn handle_dgram_output(inner: &Arc<Inner>, out: DgramRxOutput) {
    for nack in out.nacks {
        send_small_datagram(inner, nack.encode());
    }
    // Losses first: a frame completed in the same step may be the keyframe
    // that ends the gap.
    for frame_seq in out.lost {
        video_lost(inner, frame_seq).await;
    }
    for (header, data) in out.completed {
        video_complete(inner, header, data).await;
    }
}

async fn read_datagrams(inner: Arc<Inner>) {
    while let Ok(datagram) = inner.conn.read_datagram().await {
        let Some(kind) = datagram.first().copied() else { continue };
        match kind {
            wire::DG_PACKET => {
                let received = Received { class: ChannelClass::Datagram, data: datagram[1..].to_vec() };
                if inner.rx_tx.try_send(received).is_err() {
                    inner.counters.datagrams_dropped.fetch_add(1, Ordering::Relaxed);
                }
            }
            wire::DG_FRAGMENT => {
                let Some((header, body)) = FragmentHeader::decode(&datagram) else { continue };
                let now_us = inner.started.elapsed().as_micros() as u64;
                let rtt_us = u64::from(inner.rtt_us.load(Ordering::Relaxed));
                let (out, pending) = {
                    let mut rx = inner.dgram_rx.lock().unwrap();
                    let out = rx.on_fragment(header, body, now_us, rtt_us);
                    (out, rx.has_pending())
                };
                inner.counters.rx_video_seen.store(true, Ordering::Relaxed);
                if pending {
                    inner.dgram_pending.notify_one();
                }
                handle_dgram_output(&inner, out).await;
            }
            wire::DG_NACK => {
                let Some(nack) = Nack::decode(&datagram) else { continue };
                let now_us = inner.started.elapsed().as_micros() as u64;
                let resend = inner.dgram_tx.lock().unwrap().on_nack(&nack, now_us);
                for datagram in resend {
                    let _ = inner.dgram_urgent.send(datagram);
                }
            }
            wire::DG_FEEDBACK => {
                let Some(report) = ReceiverReport::decode(&datagram) else { continue };
                let mut latest = inner.remote_report.lock().unwrap();
                let newer = latest.is_none_or(|(old, _)| wire::seq_after(report.report_seq, old.report_seq));
                if newer {
                    *latest = Some((report, Instant::now()));
                }
            }
            _ => {}
        }
    }
}

/// Periodic work: link sampling, receiver reports, keyframe reminders and
/// the datagram receiver's clock.
async fn tick(inner: Arc<Inner>) {
    const SAMPLE_EVERY: Duration = Duration::from_millis(50);
    const REPORT_EVERY: Duration = Duration::from_millis(100);
    const KEYFRAME_REMINDER: Duration = Duration::from_millis(500);
    let mut last_sample = Instant::now() - SAMPLE_EVERY;
    let mut last_report = Instant::now();
    loop {
        let pending = inner.dgram_rx.lock().unwrap().has_pending();
        let wait = if pending { Duration::from_millis(1) } else { SAMPLE_EVERY };
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = inner.dgram_pending.notified() => {}
            _ = inner.conn.closed() => return,
        }
        let now = Instant::now();

        if inner.dgram_rx.lock().unwrap().has_pending() {
            let now_us = inner.started.elapsed().as_micros() as u64;
            let rtt_us = u64::from(inner.rtt_us.load(Ordering::Relaxed));
            let out = inner.dgram_rx.lock().unwrap().poll(now_us, rtt_us);
            handle_dgram_output(&inner, out).await;
        }

        if now.duration_since(last_sample) >= SAMPLE_EVERY {
            last_sample = now;
            let stats = inner.conn.stats();
            let rtt_us = inner.conn.rtt().as_micros().min(u128::from(u32::MAX)) as u32;
            inner.rtt_us.store(rtt_us, Ordering::Relaxed);
            let mut sampler = inner.sampler.lock().unwrap();
            sampler.rtt_var.sample(rtt_us);
            let now_ms = inner.started.elapsed().as_millis() as u64;
            let ratio = sampler.loss.get_or_insert_with(|| LossWindow::new(1000)).sample(now_ms, stats.path.sent_packets, stats.path.lost_packets);
            sampler.loss_ratio = ratio;
        }

        if inner.counters.rx_video_seen.load(Ordering::Relaxed) {
            if now.duration_since(last_report) >= REPORT_EVERY {
                last_report = now;
                inner.counters.report_seq.fetch_add(1, Ordering::Relaxed);
                let report = local_report(&inner, None);
                send_small_datagram(&inner, report.encode());
            }
            if let Ok(mut video_rx) = inner.video_rx.try_lock() {
                if !video_rx.sequencer.waiting_for_keyframe() {
                    video_rx.last_keyframe_event = None;
                } else {
                    match video_rx.last_keyframe_event {
                        // Waiting without having asked (frames came before
                        // their keyframe): give it one period first.
                        None => video_rx.last_keyframe_event = Some(now),
                        Some(last) if now.duration_since(last) >= KEYFRAME_REMINDER => {
                            video_rx.last_keyframe_event = Some(now);
                            let _ = inner.rx_tx.try_send(Received { class: ChannelClass::Event, data: vec![event::KEYFRAME_NEEDED] });
                        }
                        Some(_) => {}
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Listener (device)
// ---------------------------------------------------------------------------

struct ActiveLink {
    conn: quinn::Connection,
    host_id: String,
    fingerprint: [u8; FINGERPRINT_LEN],
    paired: bool,
}

struct ListenerShared {
    device_id: String,
    link: LinkConfig,
    peers: Arc<dyn PeerDirectory>,
    active: Mutex<Option<ActiveLink>>,
    rejections: Mutex<VecDeque<Rejection>>,
    accepted: mpsc::Sender<Link>,
}

/// The listening side: accepts one host at a time.
pub struct Listener {
    endpoint: quinn::Endpoint,
    shared: Arc<ListenerShared>,
    accepted: tokio::sync::Mutex<mpsc::Receiver<Link>>,
}

impl Listener {
    /// Binds the UDP socket and starts accepting. Call inside a tokio
    /// runtime.
    pub fn bind(config: ListenerConfig) -> Result<Self, LinkError> {
        let tls = auth::server_tls(&config.identity)?;
        let crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls).map_err(|e| LinkError::Tls(e.to_string()))?;
        let mut server = quinn::ServerConfig::with_crypto(Arc::new(crypto));
        server.transport_config(transport_config(&config.link)?);
        let endpoint = endpoint(config.bind, Some(server))?;
        let (accepted_tx, accepted_rx) = mpsc::channel(4);
        let shared = Arc::new(ListenerShared {
            device_id: config.device_id,
            link: config.link,
            peers: config.peers,
            active: Mutex::new(None),
            rejections: Mutex::new(VecDeque::new()),
            accepted: accepted_tx,
        });
        let accepting = endpoint.clone();
        let state = shared.clone();
        tokio::spawn(async move {
            while let Some(incoming) = accepting.accept().await {
                tokio::spawn(admit(state.clone(), incoming));
            }
        });
        Ok(Self { endpoint, shared, accepted: tokio::sync::Mutex::new(accepted_rx) })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, LinkError> {
        Ok(self.endpoint.local_addr()?)
    }

    /// The next authenticated link. Hosts that are refused never show up
    /// here; see [`Listener::take_rejections`].
    pub async fn accept(&self) -> Result<Link, LinkError> {
        self.accepted.lock().await.recv().await.ok_or(LinkError::Closed { code: None, reason: "listener closed".into() })
    }

    /// Connection attempts turned away since the last call (at most the
    /// latest 32), for the event log and the "a PC tried to connect" hint.
    pub fn take_rejections(&self) -> Vec<Rejection> {
        self.shared.rejections.lock().unwrap().drain(..).collect()
    }

    /// Stops listening and closes the active link.
    pub fn close(&self) {
        self.endpoint.close(VarInt::from_u32(close_code::SHUTDOWN), b"listener closed");
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.close();
    }
}

fn reject(shared: &ListenerShared, rejection: Rejection) {
    let mut rejections = shared.rejections.lock().unwrap();
    if rejections.len() >= 32 {
        rejections.pop_front();
    }
    rejections.push_back(rejection);
}

async fn admit(shared: Arc<ListenerShared>, incoming: quinn::Incoming) {
    let remote_addr = incoming.remote_address();
    let Ok(connecting) = incoming.accept() else { return };
    let Ok(conn) = connecting.await else { return };
    let fingerprint = peer_fingerprint(&conn).unwrap_or([0; FINGERPRINT_LEN]);
    let mut peer_id = String::new();
    let timeout = Duration::from_millis(u64::from(shared.link.auth_timeout_ms.max(1)));
    let outcome = tokio::time::timeout(timeout, admit_inner(&shared, &conn, fingerprint, &mut peer_id)).await;
    let error = match outcome {
        Ok(Ok(link)) => {
            let _ = shared.accepted.send(link).await;
            return;
        }
        Ok(Err(error)) => error,
        Err(_) => LinkError::Timeout,
    };
    let code = match &error {
        LinkError::Busy => close_code::BUSY,
        LinkError::AuthFailed => close_code::AUTH_FAILED,
        LinkError::PairingRequired => close_code::PAIRING_REQUIRED,
        LinkError::PinMismatch => close_code::PIN_MISMATCH,
        LinkError::WrongDevice => close_code::WRONG_DEVICE,
        LinkError::UnknownPeer => close_code::UNKNOWN_PEER,
        _ => close_code::PROTOCOL,
    };
    conn.close(VarInt::from_u32(code), b"refused");
    reject(&shared, Rejection { remote_addr, peer_id, peer_fingerprint: fingerprint, reason: error });
}

async fn admit_inner(
    shared: &Arc<ListenerShared>,
    conn: &quinn::Connection,
    fingerprint: [u8; FINGERPRINT_LEN],
    peer_id: &mut String,
) -> Result<Link, LinkError> {
    let (mut send, mut recv) = conn.accept_bi().await.map_err(|e| connection_error(&e))?;
    let hello = read_host_auth(conn, &mut recv).await?;
    *peer_id = hello.host_id.clone();
    let trust = shared.peers.lookup(&hello.host_id);

    let verdict = (|| {
        if !hello.device_id.is_empty() && hello.device_id != shared.device_id {
            return Err(LinkError::WrongDevice);
        }
        let proof = match (&hello.proof, &trust.pair_key) {
            (Some(proof), Some(pair_key)) => {
                let exported = exporter(conn, &hello.host_id, &shared.device_id).map_err(|_| LinkError::AuthFailed)?;
                if !auth::verify_pairing_proof(pair_key, ProofRole::Host, &exported, proof) {
                    return Err(LinkError::AuthFailed);
                }
                Some(auth::pairing_proof(pair_key, ProofRole::Device, &exported))
            }
            (Some(_), None) => return Err(LinkError::UnknownPeer),
            // A host known as paired may not fall back to an unproven link.
            (None, Some(_)) => return Err(LinkError::PairingRequired),
            (None, None) if shared.link.require_pairing => return Err(LinkError::PairingRequired),
            (None, None) => None,
        };
        let pinned = match &trust.pinned_spki {
            Some(pin) if auth::fingerprints_equal(pin, &fingerprint) => true,
            Some(_) => return Err(LinkError::PinMismatch),
            None => false,
        };
        Ok((proof, pinned))
    })();

    let (proof, pinned) = match verdict {
        Ok(ok) => ok,
        Err(error) => {
            let refusal = match &error {
                LinkError::AuthFailed => close_code::AUTH_FAILED,
                LinkError::PairingRequired => close_code::PAIRING_REQUIRED,
                LinkError::PinMismatch => close_code::PIN_MISMATCH,
                LinkError::WrongDevice => close_code::WRONG_DEVICE,
                LinkError::UnknownPeer => close_code::UNKNOWN_PEER,
                _ => close_code::PROTOCOL,
            } as u8;
            // Best effort: the close code that follows says the same.
            if let Ok(bytes) = (DeviceAuth { refusal, device_id: String::new(), proof: None }).encode() {
                let _ = send.write_all(&bytes).await;
                let _ = send.finish();
                let _ = tokio::time::timeout(Duration::from_millis(250), send.stopped()).await;
            }
            return Err(error);
        }
    };
    let paired = proof.is_some();

    // One host at a time. The same host connecting again (it moved to
    // another address, or lost the old path) replaces its old link.
    {
        let mut active = shared.active.lock().unwrap();
        if let Some(current) = active.as_ref() {
            if current.conn.close_reason().is_none() {
                let same_host = current.host_id == hello.host_id
                    && current.paired == paired
                    && (paired || auth::fingerprints_equal(&current.fingerprint, &fingerprint));
                if !same_host {
                    return Err(LinkError::Busy);
                }
                current.conn.close(VarInt::from_u32(close_code::REPLACED), b"replaced by a new link from the same host");
            }
        }
        *active = Some(ActiveLink { conn: conn.clone(), host_id: hello.host_id.clone(), fingerprint, paired });
    }

    let answer = DeviceAuth { refusal: 0, device_id: shared.device_id.clone(), proof };
    send.write_all(&answer.encode()?).await.map_err(|_| preamble_error(conn, "could not answer the auth preamble"))?;

    let mut hello_version = 0;
    if shared.link.control == ControlFraming::Framed {
        let mut line = [0u8; wire::HELLO_LEN];
        recv.read_exact(&mut line).await.map_err(|_| preamble_error(conn, "the stream ended inside the hello line"))?;
        hello_version = wire::decode_hello(&line).ok_or_else(|| LinkError::Protocol("bad hello line".into()))?;
    }

    let info = LinkInfo {
        role: Role::Device,
        peer_id: hello.host_id,
        paired,
        peer_fingerprint: fingerprint,
        pinned,
        remote_addr: conn.remote_address(),
        hello_version,
    };
    Ok(Link::start(conn.clone(), shared.link.clone(), info, LinkStreams { control_send: send, control_recv: recv }))
}

// ---------------------------------------------------------------------------
// Dialer (host)
// ---------------------------------------------------------------------------

/// The dialing side. One UDP socket for every device.
pub struct Dialer {
    endpoint: quinn::Endpoint,
    config: DialerConfig,
    tls: Arc<quinn::crypto::rustls::QuicClientConfig>,
}

impl Dialer {
    /// Binds the local UDP socket. Call inside a tokio runtime.
    pub fn new(config: DialerConfig) -> Result<Self, LinkError> {
        let tls = auth::client_tls(&config.identity)?;
        let tls = quinn::crypto::rustls::QuicClientConfig::try_from(tls).map_err(|e| LinkError::Tls(e.to_string()))?;
        let endpoint = endpoint(config.bind, None)?;
        Ok(Self { endpoint, config, tls: Arc::new(tls) })
    }

    pub fn local_addr(&self) -> Result<SocketAddr, LinkError> {
        Ok(self.endpoint.local_addr()?)
    }

    /// Connects to one device and authenticates. `timeout` covers the QUIC
    /// handshake and the authentication exchange together.
    pub async fn dial(&self, target: &DialTarget, timeout: Duration) -> Result<Link, LinkError> {
        let link_config = target.link.clone().unwrap_or_else(|| self.config.link.clone());
        if link_config.require_pairing && target.trust.pair_key.is_none() {
            return Err(LinkError::PairingRequired);
        }
        let mut client = quinn::ClientConfig::new(self.tls.clone());
        client.transport_config(transport_config(&link_config)?);
        let connecting =
            self.endpoint.connect_with(client, target.addr, wire::SERVER_NAME).map_err(|e| LinkError::Handshake(e.to_string()))?;
        match tokio::time::timeout(timeout, self.establish(connecting, target, link_config)).await {
            Ok(result) => result,
            Err(_) => Err(LinkError::Timeout),
        }
    }

    /// Tries the addresses in order, each for at most `per_attempt`, and
    /// returns the first link together with the address that answered.
    /// This is the redial after a device changed its address: pass the
    /// addresses from discovery first, remembered ones after. An answer
    /// that is a refusal (busy, authentication) ends the search.
    pub async fn dial_any(&self, addrs: &[SocketAddr], target: &DialTarget, per_attempt: Duration) -> Result<(Link, SocketAddr), LinkError> {
        let mut last = LinkError::Invalid("no address to dial".into());
        for addr in addrs {
            let attempt = DialTarget { addr: *addr, ..target.clone() };
            match self.dial(&attempt, per_attempt).await {
                Ok(link) => return Ok((link, *addr)),
                Err(error @ (LinkError::Timeout | LinkError::Handshake(_) | LinkError::Io(_) | LinkError::Closed { .. })) => last = error,
                Err(refusal) => return Err(refusal),
            }
        }
        Err(last)
    }

    async fn establish(&self, connecting: quinn::Connecting, target: &DialTarget, link_config: LinkConfig) -> Result<Link, LinkError> {
        let conn = connecting.await.map_err(|e| match &e {
            ConnectionError::ApplicationClosed(_) => connection_error(&e),
            ConnectionError::TimedOut => LinkError::Timeout,
            other => LinkError::Handshake(other.to_string()),
        })?;
        let fail = |code: u32, error: LinkError| {
            conn.close(VarInt::from_u32(code), b"refused");
            error
        };
        let fingerprint = peer_fingerprint(&conn).map_err(|e| fail(close_code::PROTOCOL, e))?;
        let host_id = &self.config.host_id;

        let exported = match &target.trust.pair_key {
            Some(_) => Some(exporter(&conn, host_id, &target.device_id).map_err(|e| fail(close_code::PROTOCOL, e))?),
            None => None,
        };
        let proof = match (&target.trust.pair_key, &exported) {
            (Some(pair_key), Some(exported)) => Some(auth::pairing_proof(pair_key, ProofRole::Host, exported)),
            _ => None,
        };
        let hello = HostAuth { host_id: host_id.clone(), device_id: target.device_id.clone(), proof }.encode().map_err(|e| fail(close_code::PROTOCOL, e))?;

        let (mut send, mut recv) = conn.open_bi().await.map_err(|e| connection_error(&e))?;
        send.write_all(&hello).await.map_err(|_| preamble_error(&conn, "could not write the auth preamble"))?;
        let answer = read_device_auth(&conn, &mut recv).await?;
        if answer.refusal != 0 {
            return Err(fail(close_code::NORMAL, LinkError::from_close_code(u32::from(answer.refusal), "refused")));
        }
        if !target.device_id.is_empty() && answer.device_id != target.device_id {
            return Err(fail(close_code::WRONG_DEVICE, LinkError::WrongDevice));
        }
        let paired = match (&target.trust.pair_key, &exported) {
            (Some(pair_key), Some(exported)) => {
                let valid = answer.proof.as_ref().is_some_and(|proof| auth::verify_pairing_proof(pair_key, ProofRole::Device, exported, proof));
                if !valid {
                    return Err(fail(close_code::AUTH_FAILED, LinkError::AuthFailed));
                }
                true
            }
            _ => false,
        };
        let pinned = match &target.trust.pinned_spki {
            Some(pin) if auth::fingerprints_equal(pin, &fingerprint) => true,
            Some(_) => return Err(fail(close_code::PIN_MISMATCH, LinkError::PinMismatch)),
            None => false,
        };

        let mut hello_version = 0;
        if link_config.control == ControlFraming::Framed {
            hello_version = link_config.hello_version.min(999);
            send.write_all(&wire::encode_hello(hello_version)).await.map_err(|_| preamble_error(&conn, "could not write the hello line"))?;
        }
        let info = LinkInfo {
            role: Role::Host,
            peer_id: answer.device_id,
            paired,
            peer_fingerprint: fingerprint,
            pinned,
            remote_addr: conn.remote_address(),
            hello_version,
        };
        Ok(Link::start(conn, link_config, info, LinkStreams { control_send: send, control_recv: recv }))
    }

    /// Closes every link of this dialer and releases the socket.
    pub fn close(&self) {
        self.endpoint.close(VarInt::from_u32(close_code::SHUTDOWN), b"dialer closed");
    }
}

impl Drop for Dialer {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Identity;

    fn server_endpoint() -> quinn::Endpoint {
        let tls = auth::server_tls(&Identity::generate().unwrap()).unwrap();
        let crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls).unwrap();
        quinn::Endpoint::server(quinn::ServerConfig::with_crypto(Arc::new(crypto)), "127.0.0.1:0".parse().unwrap()).unwrap()
    }

    fn client_config(alpn: &[u8]) -> quinn::ClientConfig {
        let mut tls = auth::client_tls(&Identity::generate().unwrap()).unwrap();
        tls.alpn_protocols = vec![alpn.to_vec()];
        quinn::ClientConfig::new(Arc::new(quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap()))
    }

    async fn connect(server: &quinn::Endpoint, client: &quinn::Endpoint, alpn: &[u8]) -> Result<(quinn::Connection, quinn::Connection), ConnectionError> {
        let connecting = client.connect_with(client_config(alpn), server.local_addr().unwrap(), wire::SERVER_NAME).unwrap();
        let accepting = async { server.accept().await.expect("an incoming connection").await };
        let (client_conn, server_conn) = tokio::join!(connecting, accepting);
        Ok((client_conn?, server_conn?))
    }

    /// The property the pairing proof rests on: both ends of one TLS
    /// session export the same bytes, and no two sessions do.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_exporter_agrees_within_a_session_and_differs_between_sessions() {
        let server = server_endpoint();
        let client = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        let host_id = "ffeeddccbbaa99887766554433221100";
        let device_id = "00112233445566778899aabbccddeeff";

        let (client_a, server_a) = connect(&server, &client, wire::ALPN).await.unwrap();
        let (client_b, server_b) = connect(&server, &client, wire::ALPN).await.unwrap();
        let a = exporter(&client_a, host_id, device_id).unwrap();
        assert_eq!(a, exporter(&server_a, host_id, device_id).unwrap());
        let b = exporter(&client_b, host_id, device_id).unwrap();
        assert_eq!(b, exporter(&server_b, host_id, device_id).unwrap());
        assert_ne!(a, b, "a proof made for one session is useless on another");
        // The context is part of it: other ids, other bytes.
        assert_ne!(a, exporter(&client_a, device_id, host_id).unwrap());
        assert_ne!(a, [0u8; wire::EXPORTER_LEN]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_peer_with_another_alpn_is_refused_in_the_handshake() {
        let server = server_endpoint();
        let client = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        assert!(connect(&server, &client, b"h3").await.is_err());
        assert!(connect(&server, &client, wire::ALPN).await.is_ok());
    }

    #[test]
    fn video_priorities_put_older_frames_first_between_control_and_bulk() {
        assert!(video_priority(0) > video_priority(1));
        assert!(video_priority(0) < PRIORITY_CONTROL);
        const { assert!(PRIORITY_CONTROL < PRIORITY_INPUT) };
        assert!(video_priority(u32::MAX) > PRIORITY_BULK);
    }

    #[test]
    fn transport_defaults_are_the_designs_numbers() {
        let config = LinkConfig::default();
        assert_eq!((config.keep_alive_ms, config.idle_timeout_ms), (1_000, 5_000));
        assert_eq!(config.congestion, CongestionControl::Cubic);
        assert!(transport_config(&config).is_ok());
        assert!(transport_config(&LinkConfig { mtu_cap: 1199, ..config }).is_err());
    }
}
