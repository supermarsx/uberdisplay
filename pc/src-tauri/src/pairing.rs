//! QR pairing, host side (spec 7.6).
//!
//! The host shows a QR code with a one-time token; the device scans it, opens a short TCP
//! connection to the **pairing listener** and proves it has seen the code. Both sides then
//! keep a pair key, the host saves the device and dials it as usual.
//!
//! The listener exists only while the "Pair a device" dialog is open: it is bound to an
//! ephemeral port when the dialog opens and closed when the dialog closes, when the dialog
//! stops asking for its state, after five failed attempts, at the end of the session's
//! lifetime, and a moment after a device has paired. Tokens come from the operating system's
//! random number generator, last 120 seconds, are replaced when they run out while the dialog
//! is open, and work once. The token, the proofs and the pair key are never logged and are
//! not part of the diagnostics report.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use hmac::{Hmac, Mac};
use serde::Serialize;
use sha2::Sha256;

use crate::device_store::{self, now_ms};
use crate::event_log;
use crate::net_discovery::sanitize_text;

pub const VERSION: u64 = 1;
pub const TOKEN_BYTES: usize = 16;
pub const NONCE_BYTES: usize = 16;
pub const MAC_BYTES: usize = 32;
/// How long one token (one QR code) is good for.
pub const TOKEN_LIFETIME: Duration = Duration::from_secs(120);
pub const MAX_LINE_BYTES: usize = 4096;
pub const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// Failed attempts after which the dialog's session ends.
pub const MAX_FAILED_ATTEMPTS: usize = 5;
pub const MAX_ADDRESSES: usize = 8;
pub const MAX_URI_CHARS: usize = 2048;
const MAX_TEXT_CHARS: usize = 64;
/// The listener stays this long after a device paired, to tell a second scan of the same
/// code that it was used.
const AFTER_SUCCESS: Duration = Duration::from_secs(2);
/// A dialog that stopped asking for its state is taken as closed.
const DIALOG_SILENCE: Duration = Duration::from_secs(15);
/// The longest a dialog's session lasts, however often it is polled.
const SESSION_LIFETIME: Duration = Duration::from_secs(30 * 60);
pub const KEYS_FILE: &str = "pair_keys.json";

// ---------------------------------------------------------------------------------------------
// base64url, HMAC
// ---------------------------------------------------------------------------------------------

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// base64 with the URL alphabet and no padding.
pub fn b64url_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(B64[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(B64[n as usize & 63] as char);
        }
    }
    out
}

/// Decodes unpadded base64url. `None` for padding, another alphabet, a length no encoder
/// produces, or stray bits in the last character.
pub fn b64url_decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if bytes.len() % 4 == 1 || bytes.len() > MAX_LINE_BYTES {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (at, byte) in chunk.iter().enumerate() {
            let value = B64.iter().position(|known| known == byte)? as u32;
            n |= value << (18 - 6 * at);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
        let unused_bits = match chunk.len() {
            2 => n & 0xffff,
            3 => n & 0xff,
            _ => 0,
        };
        if unused_bits != 0 {
            return None;
        }
    }
    Some(out)
}

fn hmac_sha256(key: &[u8], parts: &[&[u8]]) -> [u8; MAC_BYTES] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes a key of any length");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

/// HMAC-SHA256(token, "device" || nonce || deviceId as ASCII): what the device sends.
pub fn device_proof(token: &[u8], nonce: &[u8], device_id: &str) -> [u8; MAC_BYTES] {
    hmac_sha256(token, &[b"device", nonce, device_id.as_bytes()])
}

/// HMAC-SHA256(token, "host" || nonce || hostId as ASCII): what the host answers.
pub fn host_proof(token: &[u8], nonce: &[u8], host_id: &str) -> [u8; MAC_BYTES] {
    hmac_sha256(token, &[b"host", nonce, host_id.as_bytes()])
}

/// HMAC-SHA256(token, "pair" || hostId || deviceId, both as ASCII): what both sides keep.
pub fn pair_key(token: &[u8], host_id: &str, device_id: &str) -> [u8; MAC_BYTES] {
    hmac_sha256(token, &[b"pair", host_id.as_bytes(), device_id.as_bytes()])
}

/// Whether `proof` is the device proof for these values. Compared in constant time.
fn device_proof_matches(token: &[u8], nonce: &[u8], device_id: &str, proof: &[u8]) -> bool {
    let mut mac = Hmac::<Sha256>::new_from_slice(token).expect("HMAC takes a key of any length");
    mac.update(b"device");
    mac.update(nonce);
    mac.update(device_id.as_bytes());
    mac.verify_slice(proof).is_ok()
}

/// Bytes from the operating system's random number generator.
pub fn random_bytes<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|error| format!("The system's random number generator failed: {error}"))?;
    Ok(bytes)
}

// ---------------------------------------------------------------------------------------------
// The QR text
// ---------------------------------------------------------------------------------------------

/// What the QR code says.
#[derive(Clone, PartialEq, Eq)]
pub struct PairingCode {
    /// 32 hexadecimal digits.
    pub host_id: String,
    pub host_name: String,
    /// Where the pairing listener is, in the order to try.
    pub addresses: Vec<SocketAddr>,
    pub token: [u8; TOKEN_BYTES],
    /// Unix seconds.
    pub expiry: u64,
}

impl std::fmt::Debug for PairingCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The token is a secret: never printed.
        write!(f, "PairingCode {{ host_id: {}, addresses: {:?}, expiry: {} }}", self.host_id, self.addresses, self.expiry)
    }
}

fn is_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn percent_encode(text: &str, keep: &[u8]) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) || keep.contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn percent_decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let pair = text.get(at + 1..at + 3)?;
            out.push(u8::from_str_radix(pair, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `uberdisplay://pair?v=1&h=<hostId>&n=<name>&a=<ip:port,...>&t=<token>&e=<expiry>`.
pub fn build_uri(code: &PairingCode) -> String {
    let addresses: Vec<String> = code.addresses.iter().take(MAX_ADDRESSES).map(SocketAddr::to_string).collect();
    format!(
        "uberdisplay://pair?v={VERSION}&h={}&n={}&a={}&t={}&e={}",
        code.host_id,
        percent_encode(&code.host_name, b""),
        percent_encode(&addresses.join(","), b":,"),
        b64url_encode(&code.token),
        code.expiry
    )
}

/// Reads a pairing link as the device does: fields in any order, unknown fields ignored, a
/// repeated field an error, everything checked.
pub fn parse_uri(text: &str) -> Result<PairingCode, &'static str> {
    if text.len() > MAX_URI_CHARS {
        return Err("the link is too long");
    }
    let query = text.strip_prefix("uberdisplay://pair?").ok_or("not a pairing link")?;
    let mut fields: HashMap<&str, &str> = HashMap::new();
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (key, value) = pair.split_once('=').ok_or("a field has no value")?;
        if fields.insert(key, value).is_some() {
            return Err("a field is repeated");
        }
    }
    if *fields.get("v").ok_or("no version")? != "1" {
        return Err("unknown version");
    }
    let host_id = fields.get("h").ok_or("no host id")?.to_string();
    if !is_id(&host_id) {
        return Err("the host id is not 32 hexadecimal digits");
    }
    let host_name = percent_decode(fields.get("n").copied().unwrap_or("")).ok_or("the name is malformed")?;
    let listed = percent_decode(fields.get("a").ok_or("no addresses")?).ok_or("the addresses are malformed")?;
    let addresses: Vec<SocketAddr> =
        listed.split(',').map(|entry| entry.parse::<SocketAddr>().map_err(|_| "an address is malformed")).collect::<Result<_, _>>()?;
    if addresses.is_empty() || addresses.len() > MAX_ADDRESSES || addresses.iter().any(|address| address.port() == 0) {
        return Err("the addresses are malformed");
    }
    let token_text = fields.get("t").ok_or("no token")?;
    let token: [u8; TOKEN_BYTES] = (token_text.len() == 22)
        .then(|| b64url_decode(token_text))
        .flatten()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or("the token is malformed")?;
    let expiry_text = fields.get("e").ok_or("no expiry")?;
    if expiry_text.is_empty() || expiry_text.len() > 12 || !expiry_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("the expiry is malformed");
    }
    Ok(PairingCode {
        host_id,
        host_name: sanitize_text(&host_name, MAX_TEXT_CHARS),
        addresses,
        token,
        expiry: expiry_text.parse().map_err(|_| "the expiry is malformed")?,
    })
}

// ---------------------------------------------------------------------------------------------
// The exchange
// ---------------------------------------------------------------------------------------------

/// What a device said about itself in a pairing request that was accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedDevice {
    /// 32 lowercase hexadecimal digits.
    pub device_id: String,
    pub name: String,
    pub model: String,
    pub app_version: String,
    /// The port the device listens on for the host.
    pub port: u16,
    /// The device's own addresses, as it listed them.
    pub addresses: Vec<IpAddr>,
    /// Where the pairing connection came from.
    pub source: IpAddr,
}

/// A request that passed every check but the proof.
struct Request {
    /// The id exactly as the device wrote it: the HMACs use this text.
    device_id_text: String,
    device: PairedDevice,
    nonce: [u8; NONCE_BYTES],
    proof: Vec<u8>,
}

/// Why a request line is refused before its proof is looked at.
#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    Version,
    Malformed,
}

fn parse_request(line: &str, source: IpAddr) -> Result<Request, Refusal> {
    let value: serde_json::Value = serde_json::from_str(line).map_err(|_| Refusal::Malformed)?;
    let object = value.as_object().ok_or(Refusal::Malformed)?;
    match object.get("v").and_then(serde_json::Value::as_u64) {
        Some(VERSION) => {}
        Some(_) => return Err(Refusal::Version),
        None => return Err(Refusal::Malformed),
    }
    let text = |key: &str| object.get(key).and_then(serde_json::Value::as_str);
    let device_id_text = text("deviceId").filter(|id| is_id(id)).ok_or(Refusal::Malformed)?.to_string();
    let port = object
        .get("port")
        .and_then(serde_json::Value::as_u64)
        .filter(|port| (1..=65535).contains(port))
        .ok_or(Refusal::Malformed)? as u16;
    let nonce: [u8; NONCE_BYTES] =
        text("nonce").and_then(b64url_decode).and_then(|bytes| bytes.try_into().ok()).ok_or(Refusal::Malformed)?;
    let proof = text("proof").and_then(b64url_decode).filter(|proof| proof.len() == MAC_BYTES).ok_or(Refusal::Malformed)?;
    let addresses: Vec<IpAddr> = match object.get("addresses") {
        None | Some(serde_json::Value::Null) => Vec::new(),
        Some(serde_json::Value::Array(list)) if list.len() <= MAX_ADDRESSES => list
            .iter()
            .filter_map(|entry| entry.as_str())
            .filter_map(|entry| entry.parse::<IpAddr>().ok())
            .collect(),
        Some(_) => return Err(Refusal::Malformed),
    };
    let clean = |key: &str| sanitize_text(text(key).unwrap_or(""), MAX_TEXT_CHARS);
    Ok(Request {
        device: PairedDevice {
            device_id: device_id_text.to_ascii_lowercase(),
            name: clean("name"),
            model: clean("model"),
            app_version: clean("appVersion"),
            port,
            addresses: crate::net_discovery::usable_addresses(addresses),
            source,
        },
        device_id_text,
        nonce,
        proof,
    })
}

/// Reads one line of at most [`MAX_LINE_BYTES`] within `deadline`. `None` when the line is
/// longer, the time runs out, or the peer closes first.
fn read_line(stream: &mut TcpStream, deadline: Instant) -> Option<String> {
    let mut line = Vec::with_capacity(512);
    let mut buffer = [0u8; 512];
    loop {
        let left = deadline.checked_duration_since(Instant::now()).filter(|left| !left.is_zero())?;
        stream.set_read_timeout(Some(left)).ok()?;
        let count = match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return None,
            Ok(count) => count,
        };
        if let Some(end) = buffer[..count].iter().position(|byte| *byte == b'\n') {
            line.extend_from_slice(&buffer[..end]);
            if line.len() > MAX_LINE_BYTES {
                return None;
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return String::from_utf8(line).ok();
        }
        line.extend_from_slice(&buffer[..count]);
        if line.len() > MAX_LINE_BYTES {
            return None;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// One dialog's session
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Retired {
    Expired,
    Used,
}

/// Where the dialog is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "phase")]
pub enum Phase {
    /// The code is shown; nothing has scanned it yet.
    Waiting,
    /// A device paired; the host is about to dial it.
    Paired { device_name: String },
    Connecting { device_name: String, device_id: Option<String> },
    Connected { device_name: String, device_id: Option<String> },
    /// Paired and saved, but the first connect failed.
    ConnectFailed { device_name: String, device_id: Option<String>, reason: String },
    /// Too many failed attempts: the listener is closed.
    Locked,
    /// The session ended (the dialog closed or the session ran out).
    Closed,
}

struct Inner {
    token: [u8; TOKEN_BYTES],
    /// Unix seconds.
    expiry: u64,
    token_made: Instant,
    retired: Vec<([u8; TOKEN_BYTES], Retired)>,
    failed: usize,
    phase: Phase,
    last_poll: Instant,
    paired_at: Option<Instant>,
}

/// What a session is started with. The defaults are the documented values.
pub struct SessionConfig {
    /// The address the listener binds: every interface, or loopback in tests.
    pub bind: IpAddr,
    pub token_lifetime: Duration,
    /// Replace a token that ran out while the dialog is open.
    pub auto_refresh: bool,
    /// Close when the dialog has not asked for the state for this long.
    pub dialog_silence: Option<Duration>,
    pub host_id: String,
    pub host_name: String,
    /// Runs once for a device that paired, with the pair key.
    pub on_paired: Box<dyn Fn(PairedDevice, [u8; MAC_BYTES]) + Send + Sync>,
}

pub struct Session {
    config: SessionConfig,
    port: u16,
    /// Where a device can reach the listener.
    addresses: Vec<SocketAddr>,
    inner: Mutex<Inner>,
    closed: AtomicBool,
    busy: AtomicBool,
    handlers: AtomicUsize,
    started: Instant,
}

fn lan_addresses(bind: IpAddr, port: u16) -> Vec<SocketAddr> {
    if bind.is_loopback() {
        return vec![SocketAddr::new(bind, port)];
    }
    let found = if_addrs::get_if_addrs().unwrap_or_default().into_iter().filter(|interface| !interface.is_loopback()).map(|interface| interface.ip());
    crate::net_discovery::usable_addresses(found).into_iter().map(|address| SocketAddr::new(address, port)).collect()
}

/// Whether a connection may be a device on the local network: loopback, private, link-local
/// and carrier-grade NAT IPv4, and loopback, unique local and link-local IPv6.
fn is_local_peer(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local() || (v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_local_peer(IpAddr::V4(v4)),
            None => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
        },
    }
}

impl Session {
    /// Binds the listener on an ephemeral port and starts accepting.
    pub fn start(config: SessionConfig) -> Result<Arc<Session>, String> {
        let listener = TcpListener::bind(SocketAddr::new(config.bind, 0))
            .map_err(|error| format!("The pairing listener could not be opened: {error}"))?;
        listener.set_nonblocking(true).map_err(|error| error.to_string())?;
        let port = listener.local_addr().map_err(|error| error.to_string())?.port();
        let addresses = lan_addresses(config.bind, port);
        if addresses.is_empty() {
            return Err("This PC has no network address a device could reach.".to_string());
        }
        let lifetime = config.token_lifetime;
        let session = Arc::new(Session {
            config,
            port,
            addresses,
            inner: Mutex::new(Inner {
                token: random_bytes()?,
                expiry: now_ms() / 1000 + lifetime.as_secs(),
                token_made: Instant::now(),
                retired: Vec::new(),
                failed: 0,
                phase: Phase::Waiting,
                last_poll: Instant::now(),
                paired_at: None,
            }),
            closed: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            handlers: AtomicUsize::new(0),
            started: Instant::now(),
        });
        let accepting = session.clone();
        thread::spawn(move || accepting.accept_loop(listener));
        Ok(session)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Closes the listener. The phase is kept when the session already had an outcome.
    pub fn close(&self) {
        if !self.closed.swap(true, Ordering::SeqCst) {
            let mut inner = self.lock();
            if inner.phase == Phase::Waiting {
                inner.phase = Phase::Closed;
            }
        }
    }

    pub fn set_phase(&self, phase: Phase) {
        self.lock().phase = phase;
    }

    /// The code that is good right now.
    pub fn code(&self) -> PairingCode {
        let inner = self.lock();
        PairingCode {
            host_id: self.config.host_id.clone(),
            host_name: self.config.host_name.clone(),
            addresses: self.addresses.clone(),
            token: inner.token,
            expiry: inner.expiry,
        }
    }

    /// Notes that the dialog is still there, and returns where it is.
    pub fn poll(&self) -> (Phase, usize) {
        let mut inner = self.lock();
        inner.last_poll = Instant::now();
        (inner.phase.clone(), inner.failed)
    }

    fn accept_loop(self: Arc<Self>, listener: TcpListener) {
        while !self.is_closed() {
            self.housekeeping();
            match listener.accept() {
                Ok((stream, peer)) => {
                    // A few at a time at most; the rest are dropped unanswered.
                    if !is_local_peer(peer.ip()) || self.handlers.load(Ordering::SeqCst) >= 4 {
                        continue;
                    }
                    self.handlers.fetch_add(1, Ordering::SeqCst);
                    let session = self.clone();
                    thread::spawn(move || {
                        session.handle(stream, peer);
                        session.handlers.fetch_sub(1, Ordering::SeqCst);
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(25)),
                Err(_) => thread::sleep(Duration::from_millis(100)),
            }
        }
        // Dropping the listener closes the port.
    }

    fn housekeeping(&self) {
        let mut inner = self.lock();
        let silent = self.config.dialog_silence.is_some_and(|limit| inner.last_poll.elapsed() >= limit);
        let finished = inner.paired_at.is_some_and(|at| at.elapsed() >= AFTER_SUCCESS);
        if silent || finished || self.started.elapsed() >= SESSION_LIFETIME {
            if inner.phase == Phase::Waiting {
                inner.phase = Phase::Closed;
            }
            self.closed.store(true, Ordering::SeqCst);
            return;
        }
        if self.config.auto_refresh && inner.paired_at.is_none() && inner.token_made.elapsed() >= self.config.token_lifetime {
            let Ok(token) = random_bytes() else { return };
            let old = std::mem::replace(&mut inner.token, token);
            inner.retired.push((old, Retired::Expired));
            if inner.retired.len() > 4 {
                inner.retired.remove(0);
            }
            inner.token_made = Instant::now();
            inner.expiry = now_ms() / 1000 + self.config.token_lifetime.as_secs();
        }
    }

    fn handle(&self, mut stream: TcpStream, peer: SocketAddr) {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_write_timeout(Some(READ_TIMEOUT));
        let refuse = |stream: &mut TcpStream, reason: &str| {
            let _ = stream.write_all(format!("{{\"ok\":false,\"reason\":\"{reason}\"}}\n").as_bytes());
        };
        // One exchange at a time.
        if self.busy.swap(true, Ordering::SeqCst) {
            return refuse(&mut stream, "busy");
        }
        let outcome = self.exchange(&mut stream, peer);
        self.busy.store(false, Ordering::SeqCst);
        match outcome {
            Ok(reply) => {
                let _ = stream.write_all(reply.as_bytes());
            }
            Err(Some(reason)) => refuse(&mut stream, reason),
            Err(None) => {}
        }
        let _ = stream.shutdown(std::net::Shutdown::Both);
    }

    fn failed_attempt(&self, what: &str) {
        let mut inner = self.lock();
        inner.failed += 1;
        let locked = inner.failed >= MAX_FAILED_ATTEMPTS;
        if locked {
            if inner.phase == Phase::Waiting {
                inner.phase = Phase::Locked;
            }
            self.closed.store(true, Ordering::SeqCst);
        }
        let failed = inner.failed;
        drop(inner);
        event_log::warning(None, "pairing.refused", format!("A pairing attempt was refused: {what} (attempt {failed} of {MAX_FAILED_ATTEMPTS})."));
        if locked {
            event_log::warning(None, "pairing.locked", "Pairing was closed after too many failed attempts.");
        }
    }

    /// Runs one exchange. `Ok` is the reply line of a success; `Err(Some(reason))` a refusal
    /// to send; `Err(None)` ends the connection without an answer.
    fn exchange(&self, stream: &mut TcpStream, peer: SocketAddr) -> Result<String, Option<&'static str>> {
        let Some(line) = read_line(stream, Instant::now() + READ_TIMEOUT) else {
            self.failed_attempt("no request line within the limits");
            return Err(None);
        };
        let request = match parse_request(&line, peer.ip()) {
            Ok(request) => request,
            Err(Refusal::Version) => {
                self.failed_attempt("unknown pairing version");
                return Err(Some("version"));
            }
            Err(Refusal::Malformed) => {
                self.failed_attempt("malformed request");
                return Err(Some("badProof"));
            }
        };
        let mut inner = self.lock();
        let proves = |token: &[u8; TOKEN_BYTES]| device_proof_matches(token, &request.nonce, &request.device_id_text, &request.proof);
        // Every known token is checked, so the time taken does not say which one matched.
        let current = proves(&inner.token);
        let mut retired = None;
        for (token, why) in &inner.retired {
            if proves(token) {
                retired = Some(*why);
            }
        }
        if !current {
            drop(inner);
            return match retired {
                Some(Retired::Used) => Err(Some("used")),
                Some(Retired::Expired) => Err(Some("expired")),
                None => {
                    self.failed_attempt("wrong proof");
                    Err(Some("badProof"))
                }
            };
        }
        // The host goes by its own steady clock; the time in the code is for the device.
        if inner.token_made.elapsed() >= self.config.token_lifetime {
            return Err(Some("expired"));
        }
        // Accepted: the token is spent before anything else happens.
        let token = inner.token;
        inner.retired.push((token, Retired::Used));
        inner.token = random_bytes().map_err(|_| None)?;
        inner.token_made = Instant::now();
        inner.paired_at = Some(Instant::now());
        inner.phase = Phase::Paired { device_name: display_name(&request.device) };
        drop(inner);

        let key = pair_key(&token, &self.config.host_id, &request.device_id_text);
        let proof = host_proof(&token, &request.nonce, &self.config.host_id);
        let reply = serde_json::json!({
            "ok": true,
            "hostId": self.config.host_id,
            "hostName": self.config.host_name,
            "proof": b64url_encode(&proof),
        });
        event_log::info(None, "pairing.paired", format!("{} paired with this PC.", display_name(&request.device)));
        (self.config.on_paired)(request.device, key);
        Ok(format!("{reply}\n"))
    }
}

fn display_name(device: &PairedDevice) -> String {
    [&device.name, &device.model].into_iter().find(|text| !text.is_empty()).cloned().unwrap_or_else(|| "Device".to_string())
}

// ---------------------------------------------------------------------------------------------
// Pair keys
// ---------------------------------------------------------------------------------------------

static KEYS_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Points the pair key store at the app data folder.
pub fn init(dir: &Path) {
    *KEYS_PATH.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(dir.join(KEYS_FILE));
}

fn load_keys(path: &Path) -> HashMap<String, String> {
    std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// Stores the pair key of a device (by its 32-digit id) in `path`, replacing an older one.
pub fn store_key_in(path: &Path, device_id: &str, key: &[u8; MAC_BYTES]) -> Result<(), String> {
    let mut keys = load_keys(path);
    keys.insert(device_id.to_ascii_lowercase(), b64url_encode(key));
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, serde_json::to_string_pretty(&keys).map_err(|error| error.to_string())?).map_err(|error| error.to_string())?;
    std::fs::rename(&temp, path).map_err(|error| error.to_string())
}

/// The ids (32 hexadecimal digits) of the devices this host is paired with.
pub fn paired_device_ids() -> Vec<String> {
    let path = KEYS_PATH.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    let mut ids: Vec<String> = path.map(|path| load_keys(&path).into_keys().filter(|id| is_id(id)).collect()).unwrap_or_default();
    ids.sort();
    ids
}

/// Forgets the pair key of a device.
pub fn forget_key(device_id: &str) {
    let Some(path) = KEYS_PATH.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone() else { return };
    let mut keys = load_keys(&path);
    if keys.remove(&device_id.to_ascii_lowercase()).is_some() {
        if let Ok(text) = serde_json::to_string_pretty(&keys) {
            let _ = std::fs::write(&path, text);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The dialog
// ---------------------------------------------------------------------------------------------

static CURRENT: Mutex<Option<Arc<Session>>> = Mutex::new(None);

/// The QR code as an SVG path over a `size` by `size` grid of modules (no quiet zone).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct QrView {
    pub size: i32,
    pub path: String,
}

pub fn qr_of(text: &str) -> Result<QrView, String> {
    let code = qrcodegen::QrCode::encode_text(text, qrcodegen::QrCodeEcc::Medium)
        .map_err(|_| "The pairing link does not fit into a QR code.".to_string())?;
    let size = code.size();
    let mut path = String::new();
    for y in 0..size {
        let mut x = 0;
        while x < size {
            if !code.get_module(x, y) {
                x += 1;
                continue;
            }
            let start = x;
            while x < size && code.get_module(x, y) {
                x += 1;
            }
            path.push_str(&format!("M{start} {y}h{}v1h-{}z", x - start, x - start));
        }
    }
    Ok(QrView { size, path })
}

/// `pairing_start` and `pairing_status`. `link` and `qr` are for the dialog only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingStatus {
    /// The listener is open.
    pub active: bool,
    #[serde(flatten)]
    pub phase: Phase,
    /// The pairing link, the text of the QR code. Empty once the listener is closed.
    pub link: String,
    pub qr: Option<QrView>,
    /// When the code runs out, in Unix seconds, and how long that is from now.
    pub expires_at: u64,
    pub expires_in_seconds: u64,
    pub port: u16,
    /// The addresses of this PC in the code.
    pub addresses: Vec<String>,
    pub failed_attempts: usize,
    pub max_failed_attempts: usize,
    pub host_name: String,
}

fn status_of(session: &Session) -> PairingStatus {
    let (phase, failed_attempts) = session.poll();
    let active = !session.is_closed();
    let showing = active && phase == Phase::Waiting;
    let code = session.code();
    let link = if showing { build_uri(&code) } else { String::new() };
    PairingStatus {
        active,
        qr: if showing { qr_of(&link).ok() } else { None },
        link,
        expires_at: code.expiry,
        expires_in_seconds: code.expiry.saturating_sub(now_ms() / 1000),
        port: session.port(),
        addresses: code.addresses.iter().map(|address| address.ip().to_string()).collect(),
        failed_attempts,
        max_failed_attempts: MAX_FAILED_ATTEMPTS,
        host_name: code.host_name,
        phase,
    }
}

/// Saves a device that paired: a device already known by its id gets the new address, any
/// other is added. The address is where the pairing connection came from, else the first one
/// the device listed. Returns the registry id.
pub fn save_paired_device(device: &PairedDevice) -> Result<String, String> {
    let address = if device.source.is_loopback() && !device.addresses.is_empty() {
        device.addresses[0].to_string()
    } else {
        device.source.to_string()
    };
    let known = device_store::with(|registry| registry.find_by_uid(&device.device_id).map(|record| record.id.clone()));
    let record_id = match known {
        Some(id) => id,
        None => {
            crate::devices::add_device(crate::devices::NewDevice {
                name: (!device.name.is_empty()).then(|| device.name.clone()),
                transport: Some(device_store::TRANSPORT_TCP.to_string()),
                address: Some(address.clone()),
                port: Some(device.port),
                ..Default::default()
            })?
            .id
        }
    };
    device_store::update(&record_id, |record| {
        record.address = Some(address.clone());
        record.port = device.port;
        record.device_uid = Some(device.device_id.clone());
        if !device.model.is_empty() {
            record.model = Some(device.model.clone());
        }
        if !device.app_version.is_empty() {
            record.app_version = Some(device.app_version.clone());
        }
    })?;
    crate::host_transport::notify_changed();
    Ok(record_id)
}

/// Opens the pairing listener for the dialog, or answers with the one that is open.
pub fn start() -> Result<PairingStatus, String> {
    let mut current = CURRENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(session) = current.as_ref().filter(|session| !session.is_closed()) {
        return Ok(status_of(session));
    }
    let host = crate::host_identity::current();
    // The session is reached from its own callback through this slot.
    let slot: Arc<Mutex<Option<std::sync::Weak<Session>>>> = Arc::new(Mutex::new(None));
    let callback_slot = slot.clone();
    let session = Session::start(SessionConfig {
        bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        token_lifetime: TOKEN_LIFETIME,
        auto_refresh: true,
        dialog_silence: Some(DIALOG_SILENCE),
        host_id: host.host_id,
        host_name: host.name,
        on_paired: Box::new(move |device, key| {
            let session = callback_slot.lock().ok().and_then(|slot| slot.as_ref().and_then(std::sync::Weak::upgrade));
            let key_path = KEYS_PATH.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
            if let Some(path) = key_path {
                if let Err(error) = store_key_in(&path, &device.device_id, &key) {
                    event_log::error(None, "pairing.keyNotSaved", format!("The pair key could not be saved: {error}"));
                }
            }
            // Saving and dialing happen off the pairing connection's thread.
            thread::spawn(move || {
                let name = display_name(&device);
                let saved = save_paired_device(&device);
                let set = |phase: Phase| {
                    if let Some(session) = &session {
                        session.set_phase(phase);
                    }
                };
                match saved {
                    Ok(record_id) => {
                        set(Phase::Connecting { device_name: name.clone(), device_id: Some(record_id.clone()) });
                        match crate::devices::connect_device(&record_id) {
                            Ok(()) => set(Phase::Connected { device_name: name, device_id: Some(record_id) }),
                            Err(reason) => set(Phase::ConnectFailed { device_name: name, device_id: Some(record_id), reason }),
                        }
                    }
                    Err(reason) => set(Phase::ConnectFailed { device_name: name, device_id: None, reason }),
                }
                crate::host_transport::notify_changed();
            });
        }),
    })?;
    *slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Arc::downgrade(&session));
    event_log::info(None, "pairing.opened", format!("Pairing is open on port {} until the dialog closes.", session.port()));
    let status = status_of(&session);
    *current = Some(session);
    Ok(status)
}

/// The state of the dialog's session; `None` when none was started. Asking keeps it open.
pub fn status() -> Option<PairingStatus> {
    CURRENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref().map(|session| status_of(session))
}

/// The dialog closed: the listener is closed and the session forgotten.
pub fn stop() {
    if let Some(session) = CURRENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take() {
        if !session.is_closed() {
            event_log::info(None, "pairing.closed", "Pairing was closed.");
        }
        session.close();
    }
}

/// Whether a pairing listener is open right now, for diagnostics. Nothing secret.
pub fn is_open() -> bool {
    CURRENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref().is_some_and(|session| !session.is_closed())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const DEVICE_ID: &str = "00112233445566778899aabbccddeeff";
    const HOST_ID: &str = "ffeeddccbbaa99887766554433221100";

    fn vector_token() -> [u8; 16] {
        std::array::from_fn(|index| index as u8)
    }

    fn vector_nonce() -> [u8; 16] {
        std::array::from_fn(|index| 0x10 + index as u8)
    }

    #[test]
    fn the_proofs_and_the_pair_key_match_the_spec_vectors() {
        let (token, nonce) = (vector_token(), vector_nonce());
        let device = b64url_encode(&device_proof(&token, &nonce, DEVICE_ID));
        let host = b64url_encode(&host_proof(&token, &nonce, HOST_ID));
        let key = b64url_encode(&pair_key(&token, HOST_ID, DEVICE_ID));
        println!("device proof: {device}\nhost proof:   {host}\npairKey:      {key}");
        assert_eq!(device, "feX75dghaaH5691hwXs8fNuRosnZyaSkL3H0XChkW_Y");
        assert_eq!(host, "1mU1l8NzLQ4i2SPsZsXmCFUzf5ZUHaasXpmApsEb86s");
        assert_eq!(key, "cV0nyRUyuwNt9zKe8K6wzw-1p2ghOGL0Mk_xSI6YegQ");
        assert!(device_proof_matches(&token, &nonce, DEVICE_ID, &device_proof(&token, &nonce, DEVICE_ID)));
        assert!(!device_proof_matches(&token, &nonce, DEVICE_ID, &host_proof(&token, &nonce, HOST_ID)));
        assert!(!device_proof_matches(&token, &nonce, DEVICE_ID, &[0u8; 5]));
    }

    #[test]
    fn base64url_is_unpadded_and_strict() {
        assert_eq!(b64url_encode(&vector_token()), "AAECAwQFBgcICQoLDA0ODw");
        assert_eq!(b64url_encode(&vector_token()).len(), 22);
        assert_eq!(b64url_decode("AAECAwQFBgcICQoLDA0ODw").unwrap(), vector_token());
        assert_eq!(b64url_encode(&[0xfb, 0xff]), "-_8");
        assert_eq!(b64url_decode("-_8").unwrap(), vec![0xfb, 0xff]);
        for length in 0..40usize {
            let bytes: Vec<u8> = (0..length).map(|index| (index * 37 + 11) as u8).collect();
            assert_eq!(b64url_decode(&b64url_encode(&bytes)).unwrap(), bytes);
        }
        // Padding, the other alphabet, impossible lengths and stray bits are refused.
        for bad in ["AAECAwQFBgcICQoLDA0ODw==", "+/8", "A", "AAECA", "-_9", "AA EC"] {
            assert!(b64url_decode(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_pairing_link_is_built_and_read_back() {
        let code = PairingCode {
            host_id: HOST_ID.into(),
            host_name: "Studio PC & more+ä".into(),
            addresses: vec!["192.168.1.10:47111".parse().unwrap(), "[fd00::1]:47111".parse().unwrap()],
            token: vector_token(),
            expiry: 1_800_000_000,
        };
        let uri = build_uri(&code);
        assert_eq!(
            uri,
            "uberdisplay://pair?v=1&h=ffeeddccbbaa99887766554433221100&n=Studio%20PC%20%26%20more%2B%C3%A4\
             &a=192.168.1.10:47111,%5Bfd00::1%5D:47111&t=AAECAwQFBgcICQoLDA0ODw&e=1800000000"
        );
        assert_eq!(parse_uri(&uri).unwrap(), code);
        // Fields in any order, unknown fields ignored, the address list percent-encoded as a whole.
        let shuffled = "uberdisplay://pair?e=1800000000&x=1&t=AAECAwQFBgcICQoLDA0ODw&a=192.168.1.10%3A47111&n=&h=FFEEDDCCBBAA99887766554433221100&v=1";
        let parsed = parse_uri(shuffled).unwrap();
        assert_eq!(parsed.host_name, "");
        assert_eq!(parsed.addresses.len(), 1);
        // What is refused.
        let with = |change: &dyn Fn(&str) -> String| parse_uri(&change(&uri));
        assert!(with(&|uri| uri.replace("v=1", "v=2")).is_err());
        assert!(with(&|uri| uri.replace("uberdisplay://pair?", "https://pair?")).is_err());
        assert!(with(&|uri| format!("{uri}&t=AAECAwQFBgcICQoLDA0ODw")).is_err(), "a repeated field");
        assert!(with(&|uri| uri.replace("t=AAECAwQFBgcICQoLDA0ODw", "t=AAECAwQFBgcICQoLDA0O")).is_err());
        assert!(with(&|uri| uri.replace("t=AAECAwQFBgcICQoLDA0ODw", "t=AAECAwQFBgcICQoLDA0ODw==")).is_err());
        assert!(with(&|uri| uri.replace("h=ffee", "h=zzee")).is_err());
        assert!(with(&|uri| uri.replace("192.168.1.10:47111", "pc.local:47111")).is_err(), "names are not accepted");
        assert!(with(&|uri| uri.replace("e=1800000000", "e=soon")).is_err());
        assert!(with(&|uri| uri.replace("&e=1800000000", "")).is_err());
        assert!(parse_uri(&format!("{uri}&pad={}", "x".repeat(2100))).is_err());
        // The code fits a QR code, and printing it does not show the token.
        let qr = qr_of(&uri).unwrap();
        assert!(qr.size >= 21 && qr.path.starts_with('M'));
        assert!(!format!("{code:?}").contains("AAEC"));
    }

    struct Fixture {
        session: Arc<Session>,
        paired: mpsc::Receiver<(PairedDevice, [u8; MAC_BYTES])>,
    }

    fn fixture(token_lifetime: Duration, auto_refresh: bool) -> Fixture {
        let (tx, paired) = mpsc::channel();
        let tx = Mutex::new(tx);
        let session = Session::start(SessionConfig {
            bind: IpAddr::V4(Ipv4Addr::LOCALHOST),
            token_lifetime,
            auto_refresh,
            dialog_silence: None,
            host_id: HOST_ID.into(),
            host_name: "Studio PC".into(),
            on_paired: Box::new(move |device, key| {
                let _ = tx.lock().unwrap().send((device, key));
            }),
        })
        .unwrap();
        Fixture { session, paired }
    }

    fn request_line(token: &[u8], device_id: &str, nonce: &[u8; 16]) -> String {
        let proof = device_proof(token, nonce, device_id);
        format!(
            "{{\"v\":1,\"deviceId\":\"{device_id}\",\"name\":\"Slate\\u0007 one\",\"model\":\"Maker Slate\",\"appVersion\":\"0.26.1\",\"port\":1445,\
             \"addresses\":[\"192.168.1.77\",\"not an address\"],\"nonce\":\"{}\",\"proof\":\"{}\",\"extra\":true}}\n",
            b64url_encode(nonce),
            b64url_encode(&proof)
        )
    }

    /// Sends one line to the listener and returns the reply as JSON; `None` when the listener
    /// is gone or closes without answering.
    fn send(port: u16, line: &str) -> Option<serde_json::Value> {
        let mut stream = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), Duration::from_secs(2)).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        let _ = stream.write_all(line.as_bytes());
        let mut reply = String::new();
        let _ = stream.read_to_string(&mut reply);
        serde_json::from_str(reply.trim()).ok()
    }

    fn reason(reply: Option<serde_json::Value>) -> String {
        let reply = reply.expect("a reply");
        assert_eq!(reply["ok"], false, "{reply}");
        reply["reason"].as_str().unwrap().to_string()
    }

    #[test]
    fn a_device_with_the_code_pairs_once_and_the_code_is_then_used() {
        let fixture = fixture(TOKEN_LIFETIME, true);
        let code = fixture.session.code();
        // The link carries the listener's own address and the token; the device reads it.
        let read = parse_uri(&build_uri(&code)).unwrap();
        assert_eq!(read.addresses, vec![SocketAddr::from(([127, 0, 0, 1], fixture.session.port()))]);
        assert!(read.expiry > now_ms() / 1000 + 100);
        let nonce = vector_nonce();

        let reply = send(fixture.session.port(), &request_line(&read.token, DEVICE_ID, &nonce)).expect("a reply");
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(reply["hostId"], HOST_ID);
        assert_eq!(reply["hostName"], "Studio PC");
        // The device checks the host's proof before it trusts the reply.
        assert_eq!(reply["proof"], b64url_encode(&host_proof(&read.token, &nonce, HOST_ID)));
        // The token itself is nowhere in the reply.
        assert!(!reply.to_string().contains(&b64url_encode(&read.token)));

        let (device, key) = fixture.paired.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(device.device_id, DEVICE_ID);
        assert_eq!(device.name, "Slate one");
        assert_eq!(device.model, "Maker Slate");
        assert_eq!(device.port, 1445);
        assert_eq!(device.addresses, vec!["192.168.1.77".parse::<IpAddr>().unwrap()]);
        assert!(device.source.is_loopback());
        assert_eq!(key, pair_key(&read.token, HOST_ID, DEVICE_ID));
        assert_eq!(fixture.session.poll().0, Phase::Paired { device_name: "Slate one".into() });

        // The same code again, from the same or another device: used, and nothing is paired.
        assert_eq!(reason(send(fixture.session.port(), &request_line(&read.token, DEVICE_ID, &[7u8; 16]))), "used");
        assert_eq!(reason(send(fixture.session.port(), &request_line(&read.token, HOST_ID, &nonce))), "used");
        assert!(fixture.paired.try_recv().is_err());
        assert_eq!(fixture.session.poll().1, 0, "a used code is not a failed attempt");

        // A moment after the success the listener is gone.
        let deadline = Instant::now() + Duration::from_secs(6);
        while !fixture.session.is_closed() {
            assert!(Instant::now() < deadline, "the listener stayed open");
            thread::sleep(Duration::from_millis(50));
        }
        thread::sleep(Duration::from_millis(150));
        assert!(send(fixture.session.port(), &request_line(&read.token, DEVICE_ID, &nonce)).is_none());
    }

    #[test]
    fn an_expired_code_is_refused_and_replaced_while_the_dialog_is_open() {
        // Without refresh: the code runs out and stays out.
        let fixture = fixture(Duration::from_millis(300), false);
        let old = fixture.session.code();
        thread::sleep(Duration::from_millis(450));
        assert_eq!(reason(send(fixture.session.port(), &request_line(&old.token, DEVICE_ID, &vector_nonce()))), "expired");
        assert!(fixture.paired.try_recv().is_err());
        assert_eq!(fixture.session.poll(), (Phase::Waiting, 0));
        fixture.session.close();

        // With refresh: a new code replaces it; the old one is refused as expired, the new one pairs.
        let fixture = fixture_refreshing();
        let old = fixture.session.code();
        let deadline = Instant::now() + Duration::from_secs(5);
        while fixture.session.code().token == old.token {
            assert!(Instant::now() < deadline, "the code was not replaced");
            thread::sleep(Duration::from_millis(25));
        }
        assert_eq!(reason(send(fixture.session.port(), &request_line(&old.token, DEVICE_ID, &vector_nonce()))), "expired");
        // The lifetime is short here, so take a code that has most of it left.
        let reply = loop {
            let fresh = fixture.session.code();
            let reply = send(fixture.session.port(), &request_line(&fresh.token, DEVICE_ID, &vector_nonce())).expect("a reply");
            if reply["ok"] == true || reply["reason"] != "expired" {
                break reply;
            }
            assert!(Instant::now() < deadline + Duration::from_secs(5));
        };
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(fixture.paired.recv_timeout(Duration::from_secs(2)).unwrap().0.device_id, DEVICE_ID);
        fixture.session.close();
    }

    fn fixture_refreshing() -> Fixture {
        fixture(Duration::from_millis(400), true)
    }

    #[test]
    fn wrong_proofs_are_refused_and_five_of_them_close_the_listener() {
        let fixture = fixture(TOKEN_LIFETIME, true);
        let port = fixture.session.port();
        let code = fixture.session.code();
        let nonce = vector_nonce();
        // A proof made with another token.
        assert_eq!(reason(send(port, &request_line(&[9u8; 16], DEVICE_ID, &nonce))), "badProof");
        // The right token but a proof for another device id.
        let forged = request_line(&code.token, DEVICE_ID, &nonce).replace(DEVICE_ID, "aa112233445566778899aabbccddeeff");
        assert_eq!(reason(send(port, &forged)), "badProof");
        // Another version, and things that are not a request at all.
        assert_eq!(reason(send(port, &request_line(&code.token, DEVICE_ID, &nonce).replace("\"v\":1", "\"v\":2"))), "version");
        assert_eq!(reason(send(port, "{\"v\":1,\"deviceId\":\"../etc\",\"port\":70000}\n")), "badProof");
        assert_eq!(fixture.session.poll(), (Phase::Waiting, 4));
        assert!(fixture.paired.try_recv().is_err());
        // A line over 4 KiB ends the exchange without an answer, and is the fifth failure.
        assert!(send(port, &format!("{{\"v\":1,\"pad\":\"{}\"}}\n", "x".repeat(5000))).is_none());
        assert_eq!(fixture.session.poll(), (Phase::Locked, 5));
        assert!(fixture.session.is_closed());
        thread::sleep(Duration::from_millis(150));
        // Even the right code no longer works: the listener is gone.
        assert!(send(port, &request_line(&code.token, DEVICE_ID, &nonce)).is_none());
        assert!(fixture.paired.try_recv().is_err());
    }

    #[test]
    fn requests_are_checked_field_by_field() {
        let source: IpAddr = "192.168.1.77".parse().unwrap();
        let good = request_line(&vector_token(), DEVICE_ID, &vector_nonce());
        let request = parse_request(good.trim(), source).ok().unwrap();
        assert_eq!(request.device.source, source);
        assert_eq!(request.nonce, vector_nonce());
        let refused = |line: String| parse_request(line.trim(), source).err();
        assert_eq!(refused(good.replace("\"port\":1445", "\"port\":0")), Some(Refusal::Malformed));
        assert_eq!(refused(good.replace("\"port\":1445", "\"port\":65536")), Some(Refusal::Malformed));
        assert_eq!(refused(good.replace("\"port\":1445", "\"port\":\"1445\"")), Some(Refusal::Malformed));
        assert_eq!(refused(good.replace(DEVICE_ID, "0011")), Some(Refusal::Malformed));
        assert_eq!(refused(good.replace("\"nonce\":\"EBES", "\"nonce\":\"EBE")), Some(Refusal::Malformed));
        assert_eq!(refused(good.replace("\"v\":1", "\"v\":\"1\"")), Some(Refusal::Malformed));
        assert_eq!(refused(good.replace("\"v\":1", "\"v\":3")), Some(Refusal::Version));
        assert_eq!(refused("[1,2,3]".to_string()), Some(Refusal::Malformed));
        assert_eq!(refused("not json".to_string()), Some(Refusal::Malformed));
        let nine: Vec<String> = (1..=9).map(|last| format!("\"10.0.0.{last}\"")).collect();
        assert_eq!(refused(good.replace("\"192.168.1.77\",\"not an address\"", &nine.join(","))), Some(Refusal::Malformed));
        // An upper case id is accepted, kept as written for the proof, and saved lower case.
        let upper = parse_request(good.replace(DEVICE_ID, &DEVICE_ID.to_uppercase()).trim(), source).ok().unwrap();
        assert_eq!(upper.device_id_text, DEVICE_ID.to_uppercase());
        assert_eq!(upper.device.device_id, DEVICE_ID);
        // Only local peers are served.
        assert!(is_local_peer("192.168.1.5".parse().unwrap()) && is_local_peer("fe80::1".parse().unwrap()));
        assert!(is_local_peer("::ffff:10.0.0.1".parse().unwrap()));
        assert!(!is_local_peer("8.8.8.8".parse().unwrap()) && !is_local_peer("2001:db8::1".parse().unwrap()));
    }

    #[test]
    fn pair_keys_are_kept_per_device() {
        let dir = std::env::temp_dir().join(format!("uberdisplay-pairkeys-{}-{}", std::process::id(), now_ms()));
        let path = dir.join(KEYS_FILE);
        store_key_in(&path, DEVICE_ID, &[1u8; 32]).unwrap();
        store_key_in(&path, &HOST_ID.to_uppercase(), &[2u8; 32]).unwrap();
        store_key_in(&path, DEVICE_ID, &[3u8; 32]).unwrap();
        let keys = load_keys(&path);
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[DEVICE_ID], b64url_encode(&[3u8; 32]));
        assert!(keys.contains_key(HOST_ID));
        let _ = std::fs::remove_dir_all(dir);
    }
}
