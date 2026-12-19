//! UberDisplay's low-latency network link, shared by the host and (through
//! a JNI wrapper) the Android app.
//!
//! * [`link`]: QUIC endpoints (`quinn`), the authentication exchange, the
//!   channels (control, input, bulk, video, datagrams) and both video
//!   modes. Asynchronous.
//! * [`blocking`]: the same for plain threads and wrappers, with timeouts
//!   and numeric handles.
//! * [`auth`]: identity certificates, fingerprints, the pairing proof.
//! * [`wire`]: every byte on the wire; `PROTOCOL.md` is its prose form.
//! * [`dgram`], [`fec`], [`sequencer`]: datagram video (fragments, parity,
//!   NACK) and in-order delivery, as state machines without sockets.
//! * [`feedback`], [`abr`]: `LinkFeedback`, the adaptive bitrate controller
//!   and the skip-capture signal.
//! * [`playout`]: the receiver's playout clock.
//! * [`sim`]: a lossy-link model and UDP relay for tests and measurements.
//!
//! Which calls touch the network: binding a listener or dialer, dialing,
//! and everything on an open link. The rest is pure computation.

pub mod abr;
pub mod auth;
pub mod blocking;
pub mod config;
pub mod dgram;
pub mod error;
pub mod fec;
pub mod feedback;
pub mod link;
pub mod playout;
pub mod sequencer;
pub mod sim;
pub mod wire;

pub use abr::{should_flush_to_keyframe, should_skip_capture, AbrConfig, AbrReason, BitrateController};
pub use auth::{fingerprint_hex, fingerprint_short, Identity, IdentityStore};
pub use config::{
    CongestionControl, ControlFraming, DialTarget, DialerConfig, LinkConfig, ListenerConfig, NoPeers, PeerDirectory, PeerTrust, Role, VideoMode,
};
pub use error::{close_code, LinkError};
pub use fec::FecLevel;
pub use feedback::LinkFeedback;
pub use link::{event, ChannelClass, LinkInfo, Received, Rejection};
pub use playout::{Playout, PlayoutClock, PlayoutConfig, PlayoutDelay};
pub use wire::{FrameHeader, ReceiverReport, FRAME_FLAG_KEYFRAME, FRAME_HEADER_LEN};
