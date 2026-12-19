//! Errors and the application close codes that travel in QUIC
//! `CONNECTION_CLOSE` frames (`PROTOCOL.md` section 9).

use std::fmt;

/// Application close codes. The numeric values are on the wire.
pub mod close_code {
    /// Ordinary end of a session.
    pub const NORMAL: u32 = 0;
    /// The device already serves another host.
    pub const BUSY: u32 = 1;
    /// A pairing proof did not verify.
    pub const AUTH_FAILED: u32 = 2;
    /// The peer is not paired and this side requires pairing, or the peer is
    /// known as paired and tried to connect without a proof.
    pub const PAIRING_REQUIRED: u32 = 3;
    /// The peer's certificate is not the one pinned for it.
    pub const PIN_MISMATCH: u32 = 4;
    /// Malformed or unexpected bytes on the wire.
    pub const PROTOCOL: u32 = 5;
    /// The host asked for a different device id than this device has.
    pub const WRONG_DEVICE: u32 = 6;
    /// The same host connected again; this older link gives way.
    pub const REPLACED: u32 = 7;
    /// The listener or dialer is shutting down.
    pub const SHUTDOWN: u32 = 8;
    /// The host sent a proof for a pairing this device does not hold.
    pub const UNKNOWN_PEER: u32 = 9;
}

/// Everything that can go wrong on a link. Carries no key material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkError {
    /// Socket or endpoint setup failed.
    Io(String),
    /// TLS or certificate setup failed.
    Tls(String),
    /// No answer within the allowed time.
    Timeout,
    /// The QUIC handshake failed (no listener, wrong ALPN, version, ...).
    Handshake(String),
    /// The device serves another host (`close_code::BUSY`).
    Busy,
    /// A pairing proof did not verify (`close_code::AUTH_FAILED`).
    AuthFailed,
    /// Pairing is required and missing (`close_code::PAIRING_REQUIRED`).
    PairingRequired,
    /// The certificate differs from the pinned one (`close_code::PIN_MISMATCH`).
    PinMismatch,
    /// The device is not the one the host asked for (`close_code::WRONG_DEVICE`).
    WrongDevice,
    /// The device holds no pairing for this host (`close_code::UNKNOWN_PEER`).
    UnknownPeer,
    /// Malformed bytes from the peer.
    Protocol(String),
    /// The link is closed. `code` is the application close code when the
    /// peer or this side closed it deliberately; `None` for an idle timeout
    /// or a transport error.
    Closed { code: Option<u32>, reason: String },
    /// The packet does not fit the channel (a datagram larger than the path
    /// allows, a frame above the configured maximum).
    TooLarge { size: usize, limit: usize },
    /// Too much is queued already; try again later.
    WouldBlock,
    /// The call does not apply (wrong role for the channel, bad argument).
    Invalid(String),
}

impl LinkError {
    /// The error a close code stands for.
    pub fn from_close_code(code: u32, reason: &str) -> Self {
        match code {
            close_code::BUSY => Self::Busy,
            close_code::AUTH_FAILED => Self::AuthFailed,
            close_code::PAIRING_REQUIRED => Self::PairingRequired,
            close_code::PIN_MISMATCH => Self::PinMismatch,
            close_code::WRONG_DEVICE => Self::WrongDevice,
            close_code::UNKNOWN_PEER => Self::UnknownPeer,
            _ => Self::Closed { code: Some(code), reason: reason.to_string() },
        }
    }

    /// A small stable number for wrappers that cannot carry the enum
    /// (`README.md`, "Error codes").
    pub fn code(&self) -> i32 {
        match self {
            Self::Io(_) => 1,
            Self::Tls(_) => 2,
            Self::Timeout => 3,
            Self::Handshake(_) => 4,
            Self::Busy => 5,
            Self::AuthFailed => 6,
            Self::PairingRequired => 7,
            Self::PinMismatch => 8,
            Self::WrongDevice => 9,
            Self::UnknownPeer => 10,
            Self::Protocol(_) => 11,
            Self::Closed { .. } => 12,
            Self::TooLarge { .. } => 13,
            Self::WouldBlock => 14,
            Self::Invalid(_) => 15,
        }
    }
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "socket error: {e}"),
            Self::Tls(e) => write!(f, "TLS setup failed: {e}"),
            Self::Timeout => write!(f, "timed out"),
            Self::Handshake(e) => write!(f, "handshake failed: {e}"),
            Self::Busy => write!(f, "the device is serving another host"),
            Self::AuthFailed => write!(f, "pairing proof did not verify"),
            Self::PairingRequired => write!(f, "pairing is required"),
            Self::PinMismatch => write!(f, "certificate differs from the pinned one"),
            Self::WrongDevice => write!(f, "this is not the device that was asked for"),
            Self::UnknownPeer => write!(f, "the device holds no pairing for this host"),
            Self::Protocol(e) => write!(f, "protocol error: {e}"),
            Self::Closed { code: Some(code), reason } => write!(f, "link closed (code {code}): {reason}"),
            Self::Closed { code: None, reason } => write!(f, "link closed: {reason}"),
            Self::TooLarge { size, limit } => write!(f, "{size} bytes do not fit (limit {limit})"),
            Self::WouldBlock => write!(f, "send queue is full"),
            Self::Invalid(e) => write!(f, "invalid call: {e}"),
        }
    }
}

impl std::error::Error for LinkError {}

impl From<std::io::Error> for LinkError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}
