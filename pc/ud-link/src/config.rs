//! Plain configuration values. Everything here is owned data without
//! generics or lifetimes, so a wrapper can fill it field by field.

use std::fmt;
use std::net::SocketAddr;
use std::sync::Arc;

use crate::auth::{Identity, FINGERPRINT_LEN, PAIR_KEY_LEN};
use crate::fec::FecLevel;

/// Which end of a link this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The PC: dials, sends video, receives input.
    Host,
    /// The tablet: listens, receives video, sends input.
    Device,
}

/// QUIC congestion controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CongestionControl {
    #[default]
    Cubic,
    NewReno,
    /// quinn marks its BBR implementation experimental.
    Bbr,
}

/// How video frames travel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VideoMode {
    /// One reliable unidirectional stream per frame.
    #[default]
    Stream,
    /// Fragments in QUIC datagrams with parity and NACK ("UDP").
    Datagram,
}

/// What the control channel carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ControlFraming {
    /// The link writes and checks the `KELOCUBE_MIRR_###\0` line and does
    /// the section 7.2 framing; the caller sends and receives packets.
    #[default]
    Framed,
    /// The caller sends and receives the raw bytes of stream 0 after the
    /// authentication preamble, and speaks hello and framing itself, the
    /// way existing session code does over TCP.
    Raw,
}

/// Settings of one link. `Default` gives the design's values.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkConfig {
    /// A keep-alive is sent after this much silence.
    pub keep_alive_ms: u32,
    /// The link is closed after this much silence from the peer.
    pub idle_timeout_ms: u32,
    /// Cap of the path MTU (UDP payload size): 0 = automatic discovery up
    /// to 1452, 1200 = no discovery, or an upper bound such as 1350 or 1452.
    pub mtu_cap: u16,
    pub congestion: CongestionControl,
    /// How this side sends video. Both modes are always accepted.
    pub video_mode: VideoMode,
    /// Parity in datagram mode.
    pub fec: FecLevel,
    pub control: ControlFraming,
    /// Version in the hello line the host writes (`Framed` only).
    pub hello_version: u16,
    /// Largest access unit and largest packet on a reliable channel.
    pub max_frame_bytes: usize,
    /// Frames handed to the link and not yet delivered; beyond this
    /// `send_frame` answers `WouldBlock`.
    pub max_inflight_frames: usize,
    /// Time allowed for the authentication exchange after the QUIC
    /// handshake.
    pub auth_timeout_ms: u32,
    /// Datagram mode: a frame not complete this long after its first
    /// fragment is given up, and fragments are not sent again later than
    /// this after the frame was sent.
    pub frame_deadline_ms: u32,
    /// Refuse peers that are not paired.
    pub require_pairing: bool,
    /// Packets waiting for `recv`; reliable channels stall the peer beyond
    /// this, latest-wins packets are dropped.
    pub recv_queue: usize,
    /// Packets waiting to be written, per reliable channel; beyond this
    /// `send` answers `WouldBlock`.
    pub send_queue: usize,
}

impl Default for LinkConfig {
    fn default() -> Self {
        Self {
            keep_alive_ms: 1_000,
            idle_timeout_ms: 5_000,
            mtu_cap: 0,
            congestion: CongestionControl::Cubic,
            video_mode: VideoMode::Stream,
            fec: FecLevel::Off,
            control: ControlFraming::Framed,
            hello_version: 4,
            max_frame_bytes: crate::wire::DEFAULT_MAX_PACKET,
            max_inflight_frames: 256,
            auth_timeout_ms: 5_000,
            frame_deadline_ms: 100,
            require_pairing: false,
            recv_queue: 1024,
            send_queue: 1024,
        }
    }
}

/// What this side knows about a peer before connecting.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PeerTrust {
    /// `pairKey` of spec 7.6, when the peer is paired.
    pub pair_key: Option<[u8; PAIR_KEY_LEN]>,
    /// SPKI fingerprint seen on an earlier link, when one is remembered. A
    /// peer that shows another certificate is refused.
    pub pinned_spki: Option<[u8; FINGERPRINT_LEN]>,
}

impl PeerTrust {
    pub fn unpaired() -> Self {
        Self::default()
    }

    pub fn paired(pair_key: [u8; PAIR_KEY_LEN]) -> Self {
        Self { pair_key: Some(pair_key), pinned_spki: None }
    }
}

impl fmt::Debug for PeerTrust {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never print the key.
        f.debug_struct("PeerTrust").field("paired", &self.pair_key.is_some()).field("pinned", &self.pinned_spki.is_some()).finish()
    }
}

/// The device's table of known hosts.
pub trait PeerDirectory: Send + Sync {
    /// What is stored for the host with this id; `PeerTrust::default()`
    /// for a host never seen.
    fn lookup(&self, host_id: &str) -> PeerTrust;
}

/// A directory that knows nobody: every host is unpaired and unpinned.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoPeers;

impl PeerDirectory for NoPeers {
    fn lookup(&self, _host_id: &str) -> PeerTrust {
        PeerTrust::default()
    }
}

/// Settings of the listening side.
#[derive(Clone)]
pub struct ListenerConfig {
    /// UDP address to listen on, for example `0.0.0.0:1445`.
    pub bind: SocketAddr,
    /// This device's id (32 hex digits for pairing to work).
    pub device_id: String,
    pub identity: Identity,
    pub link: LinkConfig,
    pub peers: Arc<dyn PeerDirectory>,
}

/// Settings of the dialing side. One dialer (one UDP socket) serves all
/// devices.
#[derive(Clone)]
pub struct DialerConfig {
    /// Local UDP address, normally `0.0.0.0:0`; use `[::]:0` to dial IPv6.
    pub bind: SocketAddr,
    /// This host's id (32 hex digits for pairing to work).
    pub host_id: String,
    pub identity: Identity,
    /// Link settings used when a target brings none.
    pub link: LinkConfig,
}

/// One device to dial.
#[derive(Debug, Clone)]
pub struct DialTarget {
    pub addr: SocketAddr,
    /// The device's id; may be empty for a device never seen, which then
    /// cannot be paired.
    pub device_id: String,
    pub trust: PeerTrust,
    /// Per-device link settings; `None` uses the dialer's.
    pub link: Option<LinkConfig>,
}

impl DialTarget {
    pub fn unpaired(addr: SocketAddr) -> Self {
        Self { addr, device_id: String::new(), trust: PeerTrust::default(), link: None }
    }
}
