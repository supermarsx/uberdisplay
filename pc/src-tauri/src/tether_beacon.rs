//! Finds the device at the other end of a USB tethering adapter by its announcement (spec.md
//! 7.3.2), so a tethered device is connected without anyone typing an address.
//!
//! For every USB tethering adapter that is up with an IPv4 address of its own and a known
//! device address (the adapter's gateway or DHCP server: the device), one UDP socket is bound
//! to this PC's address **on that adapter only**, port [`PORT`]. From it a query goes to the
//! device every two seconds; the device answers with its announcement (device id, name, TCP
//! port, handshake version), and also sends the announcement to the tether network's
//! broadcast address. An answer counts only when it comes from the adapter's device address.
//! Because the query goes out first, Windows Firewall lets the answer in on any network
//! category; only the unsolicited broadcast needs an inbound rule on a public network.
//!
//! When the adapter goes down or its addresses change, its socket is closed; when it comes
//! back a new one is bound. No socket is ever bound to another adapter because of this, and
//! nothing here changes adapters, routes or firewall rules.
//!
//! The protocol and the per-adapter bookkeeping ([`Watch`]) are pure and tested; the thread
//! that runs them is [`start`].

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;

/// UDP port of the announcement on both ends. TCP 1445 is the session, UDP 1445 is kept for
/// the planned QUIC transport (`ud-link`).
pub const PORT: u16 = 1446;
pub const VERSION: u8 = 1;
/// `UDTA`: an announcement, device to PC.
pub const MAGIC_ANNOUNCE: [u8; 4] = *b"UDTA";
/// `UDTQ`: a query, PC to device.
pub const MAGIC_QUERY: [u8; 4] = *b"UDTQ";
/// Announcement flag bit 0: the device's TCP listener accepts connections now.
pub const FLAG_LISTENING: u8 = 0x01;
pub const HEADER_BYTES: usize = 27;
pub const MAX_NAME_BYTES: usize = 63;
/// A datagram longer than this is not an announcement.
pub const MAX_DATAGRAM: usize = 512;

/// How often the device is asked while its adapter is up.
pub const QUERY_INTERVAL_MS: u64 = 2_000;
/// An announcement not heard again for this long is dropped (tethering off, app closed).
pub const HEARD_TTL_MS: u64 = 7_000;
/// How long to wait before trying again to bind an adapter's socket that could not be bound.
pub const BIND_RETRY_MS: u64 = 10_000;

// ---------------------------------------------------------------------------------------------
// The datagrams
// ---------------------------------------------------------------------------------------------

/// One announcement, checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Announcement {
    /// The device's id from `DeviceInfo`, as 32 lowercase hex digits.
    pub device_id: String,
    /// Cleaned: no control or direction-override characters; may be empty.
    pub name: String,
    /// The device's TCP port.
    pub port: u16,
    /// The handshake version the device speaks.
    pub proto: u16,
    /// The device's TCP listener accepts connections now.
    pub listening: bool,
}

/// Why a datagram was not taken as an announcement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reject {
    TooShort,
    TooLong,
    NotAnAnnouncement,
    OtherVersion,
    NoPort,
    NoDeviceId,
    NameTooLong,
    NameNotText,
}

/// The query this PC sends: `UDTQ`, version 1, three reserved zero bytes.
pub fn encode_query() -> [u8; 8] {
    let mut out = [0u8; 8];
    out[..4].copy_from_slice(&MAGIC_QUERY);
    out[4] = VERSION;
    out
}

/// The announcement a device sends (used by the tests and by any host-side simulator).
pub fn encode_announcement(device_id: &[u8; 16], port: u16, proto: u16, listening: bool, name: &str) -> Vec<u8> {
    let mut name_bytes = name.as_bytes();
    while name_bytes.len() > MAX_NAME_BYTES {
        let mut cut = MAX_NAME_BYTES.min(name_bytes.len() - 1);
        while cut > 0 && !name.is_char_boundary(cut) {
            cut -= 1;
        }
        name_bytes = &name_bytes[..cut];
    }
    let mut out = Vec::with_capacity(HEADER_BYTES + name_bytes.len());
    out.extend_from_slice(&MAGIC_ANNOUNCE);
    out.push(VERSION);
    out.push(if listening { FLAG_LISTENING } else { 0 });
    out.extend_from_slice(&port.to_le_bytes());
    out.extend_from_slice(&proto.to_le_bytes());
    out.extend_from_slice(device_id);
    out.push(name_bytes.len() as u8);
    out.extend_from_slice(name_bytes);
    out
}

/// Text from the network made safe to show: control and bidirectional-override characters
/// become spaces, runs of spaces collapse, the ends are trimmed.
fn clean_name(text: &str) -> String {
    let mapped: String = text
        .chars()
        .map(|c| {
            let bidi = matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}' | '\u{061C}');
            if c.is_control() || bidi { ' ' } else { c }
        })
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Reads an announcement from untrusted bytes. Everything is checked: the length, the magic,
/// the version (another version is ignored, not misread), a port of 1 to 65535, a device id
/// that is not all zero, a name of at most 63 bytes of UTF-8 that fits in the datagram. Bytes
/// after the name belong to a later revision of version 1 and are ignored.
pub fn decode_announcement(data: &[u8]) -> Result<Announcement, Reject> {
    if data.len() > MAX_DATAGRAM {
        return Err(Reject::TooLong);
    }
    if data.len() < 5 {
        return Err(Reject::TooShort);
    }
    if data[..4] != MAGIC_ANNOUNCE {
        return Err(Reject::NotAnAnnouncement);
    }
    if data[4] != VERSION {
        return Err(Reject::OtherVersion);
    }
    if data.len() < HEADER_BYTES {
        return Err(Reject::TooShort);
    }
    let flags = data[5];
    let port = u16::from_le_bytes([data[6], data[7]]);
    let proto = u16::from_le_bytes([data[8], data[9]]);
    let id = &data[10..26];
    if port == 0 {
        return Err(Reject::NoPort);
    }
    if id.iter().all(|byte| *byte == 0) {
        return Err(Reject::NoDeviceId);
    }
    let name_len = data[26] as usize;
    if name_len > MAX_NAME_BYTES {
        return Err(Reject::NameTooLong);
    }
    let name = data.get(HEADER_BYTES..HEADER_BYTES + name_len).ok_or(Reject::TooShort)?;
    let name = std::str::from_utf8(name).map_err(|_| Reject::NameNotText)?;
    Ok(Announcement {
        device_id: id.iter().map(|byte| format!("{byte:02x}")).collect(),
        name: clean_name(name),
        port,
        proto,
        listening: flags & FLAG_LISTENING != 0,
    })
}

// ---------------------------------------------------------------------------------------------
// Per-adapter bookkeeping
// ---------------------------------------------------------------------------------------------

/// One tethering adapter as the watch needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adapter {
    /// Stable key: the adapter id when known, else its name.
    pub key: String,
    pub interface: String,
    pub up: bool,
    /// This PC's IPv4 address on the adapter.
    pub local: Option<Ipv4Addr>,
    /// The device's address on the adapter (gateway or DHCP server).
    pub peer: Option<Ipv4Addr>,
    pub usb_serial: Option<String>,
    pub link_speed_bps: Option<u64>,
}

impl Adapter {
    fn usable(&self) -> Option<(Ipv4Addr, Ipv4Addr)> {
        match (self.up, self.local, self.peer) {
            (true, Some(local), Some(peer)) if local != peer => Some((local, peer)),
            _ => None,
        }
    }
}

/// What the runner should do with sockets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Bind a socket for this adapter to `local:PORT`.
    Bind { key: String, local: Ipv4Addr },
    /// Close this adapter's socket.
    Unbind { key: String },
    /// Send a query from this adapter's socket to `peer:PORT`.
    Query { key: String, peer: Ipv4Addr },
}

/// What changed, for the event log and the device list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A device was heard on an adapter for the first time (or after it was lost).
    Found { key: String, serial: Option<String>, announcement: Announcement, address: Ipv4Addr },
    /// The device on an adapter is no longer heard, or the adapter went away.
    Lost { key: String, serial: Option<String>, device_id: String },
    /// The adapter came up or went down.
    AdapterUp { key: String, interface: String },
    AdapterDown { key: String, interface: String },
}

/// One device heard on an adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heard {
    pub announcement: Announcement,
    pub at_ms: u64,
}

#[derive(Debug, Clone)]
struct Entry {
    adapter: Adapter,
    /// The address the socket is bound to, when one is.
    bound: Option<Ipv4Addr>,
    bind_failed_at: Option<u64>,
    bind_error: Option<String>,
    last_query_ms: Option<u64>,
    heard: Option<Heard>,
    rejected: u32,
}

/// The adapters and what was heard on each. Pure: the caller passes the time and does the I/O.
#[derive(Debug, Default)]
pub struct Watch {
    entries: HashMap<String, Entry>,
}

/// One adapter as the views show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TetherPeer {
    /// The watch's key of the adapter (its id, else its name).
    #[serde(skip)]
    pub key: String,
    pub interface: String,
    pub usb_serial: Option<String>,
    pub local_address: Option<String>,
    pub device_address: Option<String>,
    pub link_speed_bps: Option<u64>,
    /// `listening` (socket bound, asking), `heard`, `bindFailed` or `down`.
    pub state: &'static str,
    pub bind_error: Option<String>,
    pub announcement: Option<Announcement>,
    /// Milliseconds since the device was last heard.
    pub heard_ago_ms: Option<u64>,
    /// Datagrams on this adapter that were not a valid announcement from the device.
    pub rejected: u32,
    /// How Windows classifies the network on this adapter, when it could be read.
    pub category: Option<NetCategory>,
    /// What to do about the category, when it may get in the way (a public network).
    pub category_note: Option<String>,
}

impl Watch {
    /// Takes the adapters as they are now. Returns what to do with sockets and what changed.
    pub fn observe(&mut self, adapters: &[Adapter], now_ms: u64) -> (Vec<Step>, Vec<Event>) {
        let mut steps = Vec::new();
        let mut events = Vec::new();
        // Gone adapters.
        let gone: Vec<String> = self
            .entries
            .keys()
            .filter(|key| !adapters.iter().any(|adapter| &adapter.key == *key))
            .cloned()
            .collect();
        for key in gone {
            if let Some(entry) = self.entries.remove(&key) {
                Self::take_down(&key, entry, &mut steps, &mut events);
            }
        }
        for adapter in adapters {
            let entry = self.entries.entry(adapter.key.clone()).or_insert_with(|| Entry {
                adapter: Adapter { up: false, ..adapter.clone() },
                bound: None,
                bind_failed_at: None,
                bind_error: None,
                last_query_ms: None,
                heard: None,
                rejected: 0,
            });
            let was_usable = entry.adapter.usable();
            entry.adapter = adapter.clone();
            let now_usable = adapter.usable();
            match (was_usable, now_usable) {
                (None, Some(_)) => events.push(Event::AdapterUp { key: adapter.key.clone(), interface: adapter.interface.clone() }),
                (Some(_), None) => events.push(Event::AdapterDown { key: adapter.key.clone(), interface: adapter.interface.clone() }),
                _ => {}
            }
            match now_usable {
                None => {
                    if entry.bound.take().is_some() {
                        steps.push(Step::Unbind { key: adapter.key.clone() });
                    }
                    if let Some(heard) = entry.heard.take() {
                        events.push(Event::Lost {
                            key: adapter.key.clone(),
                            serial: adapter.usb_serial.clone(),
                            device_id: heard.announcement.device_id,
                        });
                    }
                    entry.bind_failed_at = None;
                    entry.bind_error = None;
                }
                Some((local, peer)) => {
                    if entry.bound.is_some_and(|bound| bound != local) {
                        // The address changed: a new socket on the new address.
                        entry.bound = None;
                        steps.push(Step::Unbind { key: adapter.key.clone() });
                        if let Some(heard) = entry.heard.take() {
                            events.push(Event::Lost {
                                key: adapter.key.clone(),
                                serial: adapter.usb_serial.clone(),
                                device_id: heard.announcement.device_id,
                            });
                        }
                    }
                    if entry.bound.is_none() {
                        let may_retry = entry.bind_failed_at.map_or(true, |at| now_ms.saturating_sub(at) >= BIND_RETRY_MS);
                        if may_retry {
                            entry.bound = Some(local);
                            entry.last_query_ms = None;
                            steps.push(Step::Bind { key: adapter.key.clone(), local });
                        }
                    }
                    if entry.bound.is_some() {
                        let due = entry.last_query_ms.map_or(true, |at| now_ms.saturating_sub(at) >= QUERY_INTERVAL_MS);
                        if due {
                            entry.last_query_ms = Some(now_ms);
                            steps.push(Step::Query { key: adapter.key.clone(), peer });
                        }
                    }
                }
            }
        }
        // Devices that stopped answering.
        for (key, entry) in self.entries.iter_mut() {
            let stale = entry.heard.as_ref().is_some_and(|heard| now_ms.saturating_sub(heard.at_ms) >= HEARD_TTL_MS);
            if stale {
                let heard = entry.heard.take().expect("checked above");
                events.push(Event::Lost { key: key.clone(), serial: entry.adapter.usb_serial.clone(), device_id: heard.announcement.device_id });
            }
        }
        (steps, events)
    }

    fn take_down(key: &str, entry: Entry, steps: &mut Vec<Step>, events: &mut Vec<Event>) {
        if entry.bound.is_some() {
            steps.push(Step::Unbind { key: key.to_string() });
        }
        if entry.adapter.usable().is_some() {
            events.push(Event::AdapterDown { key: key.to_string(), interface: entry.adapter.interface.clone() });
        }
        if let Some(heard) = entry.heard {
            events.push(Event::Lost { key: key.to_string(), serial: entry.adapter.usb_serial, device_id: heard.announcement.device_id });
        }
    }

    /// The runner could not bind the adapter's socket: tried again after [`BIND_RETRY_MS`].
    pub fn bind_failed(&mut self, key: &str, error: String, now_ms: u64) {
        if let Some(entry) = self.entries.get_mut(key) {
            entry.bound = None;
            entry.bind_failed_at = Some(now_ms);
            entry.bind_error = Some(error);
        }
    }

    /// A datagram arrived on the adapter's socket from `from`. Taken only from the adapter's
    /// device address and only when it is a valid announcement; anything else is counted.
    pub fn heard(&mut self, key: &str, from: SocketAddr, data: &[u8], now_ms: u64) -> Option<Event> {
        let entry = self.entries.get_mut(key)?;
        let (_, peer) = entry.adapter.usable()?;
        let from_peer = matches!(from.ip(), IpAddr::V4(ip) if ip == peer);
        let announcement = match (from_peer, decode_announcement(data)) {
            (true, Ok(announcement)) => announcement,
            _ => {
                entry.rejected = entry.rejected.saturating_add(1);
                return None;
            }
        };
        entry.bind_error = None;
        let new = entry.heard.as_ref().map_or(true, |heard| heard.announcement.device_id != announcement.device_id);
        entry.heard = Some(Heard { announcement: announcement.clone(), at_ms: now_ms });
        new.then(|| Event::Found { key: key.to_string(), serial: entry.adapter.usb_serial.clone(), announcement, address: peer })
    }

    /// What was heard on the adapter with that key.
    pub fn by_key(&self, key: &str) -> Option<&Heard> {
        self.entries.get(key).and_then(|entry| entry.heard.as_ref())
    }

    /// What was heard on the adapter with that USB serial.
    pub fn by_serial(&self, serial: &str) -> Option<(&Adapter, &Heard)> {
        self.entries.values().find_map(|entry| {
            (entry.adapter.usb_serial.as_deref() == Some(serial))
                .then_some(())
                .and(entry.heard.as_ref().map(|heard| (&entry.adapter, heard)))
        })
    }

    /// What was heard from the device with that id, on whichever adapter.
    pub fn by_device_id(&self, device_id: &str) -> Option<(&Adapter, &Heard)> {
        self.entries.values().find_map(|entry| {
            entry
                .heard
                .as_ref()
                .filter(|heard| heard.announcement.device_id.eq_ignore_ascii_case(device_id))
                .map(|heard| (&entry.adapter, heard))
        })
    }

    pub fn peers(&self, now_ms: u64) -> Vec<TetherPeer> {
        let mut peers: Vec<TetherPeer> = self
            .entries
            .values()
            .map(|entry| TetherPeer {
                key: entry.adapter.key.clone(),
                interface: entry.adapter.interface.clone(),
                usb_serial: entry.adapter.usb_serial.clone(),
                local_address: entry.adapter.local.map(|ip| ip.to_string()),
                device_address: entry.adapter.peer.map(|ip| ip.to_string()),
                link_speed_bps: entry.adapter.link_speed_bps,
                state: match (&entry.heard, entry.bound, &entry.bind_error, entry.adapter.usable()) {
                    (_, _, _, None) => "down",
                    (Some(_), _, _, _) => "heard",
                    (None, None, Some(_), _) => "bindFailed",
                    _ => "listening",
                },
                bind_error: entry.bind_error.clone(),
                announcement: entry.heard.as_ref().map(|heard| heard.announcement.clone()),
                heard_ago_ms: entry.heard.as_ref().map(|heard| now_ms.saturating_sub(heard.at_ms)),
                rejected: entry.rejected,
                category: None,
                category_note: None,
            })
            .collect();
        peers.sort_by(|a, b| a.interface.cmp(&b.interface));
        peers
    }
}

/// The watch's view of the adapters `usb_accessory::tether` found.
pub fn adapters_of(links: &[usb_accessory::tether::TetherLink]) -> Vec<Adapter> {
    links
        .iter()
        .map(|link| Adapter {
            key: key_of(link),
            interface: link.interface.clone(),
            up: link.up,
            local: link.local_addresses.iter().find_map(|ip| match ip {
                IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_unspecified() && !v4.is_link_local() => Some(*v4),
                _ => None,
            }),
            peer: match link.peer {
                Some((IpAddr::V4(v4), _)) if !v4.is_unspecified() && !v4.is_loopback() => Some(v4),
                _ => None,
            },
            usb_serial: link.usb_serial.clone(),
            link_speed_bps: link.link_speed_bps,
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The runner
// ---------------------------------------------------------------------------------------------

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);
static EPOCH: Mutex<Option<Instant>> = Mutex::new(None);

fn now_ms() -> u64 {
    let mut epoch = EPOCH.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    epoch.get_or_insert_with(Instant::now).elapsed().as_millis() as u64
}

fn with_watch<T>(action: impl FnOnce(&mut Watch) -> T) -> T {
    let mut guard = WATCH.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action(guard.get_or_insert_with(Watch::default))
}

/// The network category per adapter key, read now and then by the runner.
static CATEGORIES: Mutex<Option<HashMap<String, Option<NetCategory>>>> = Mutex::new(None);

/// Every tethering adapter with what was heard on it.
pub fn peers() -> Vec<TetherPeer> {
    let now = now_ms();
    let mut peers = with_watch(|watch| watch.peers(now));
    let categories = CATEGORIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone().unwrap_or_default();
    for peer in peers.iter_mut() {
        peer.category = categories.get(&peer.key).copied().flatten();
        peer.category_note = category_note(peer.category);
    }
    peers
}

/// The key the watch knows a tethering link by.
pub fn key_of(link: &usb_accessory::tether::TetherLink) -> String {
    link.adapter_id.clone().unwrap_or_else(|| link.interface.clone())
}

/// The announcement heard on that link, if any.
pub fn heard_on(link: &usb_accessory::tether::TetherLink) -> Option<Announcement> {
    let key = key_of(link);
    with_watch(|watch| watch.by_key(&key).map(|heard| heard.announcement.clone()))
}

/// The device heard on the adapter that belongs to `serial`, or the device with `device_id`
/// on any adapter: its address on the adapter and its announcement.
pub fn lookup(serial: Option<&str>, device_id: Option<&str>) -> Option<(Ipv4Addr, Announcement)> {
    with_watch(|watch| {
        serial
            .and_then(|serial| watch.by_serial(serial))
            .or_else(|| device_id.and_then(|id| watch.by_device_id(id)))
            .and_then(|(adapter, heard)| adapter.peer.map(|peer| (peer, heard.announcement.clone())))
    })
}

/// Starts the watch thread once. Read-only toward the system: it binds UDP sockets to this
/// PC's addresses on USB tethering adapters and nothing else.
pub fn start() {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let started = crate::panic_guard::spawn("tether-beacon", 3, run);
    if started.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
    }
}

pub fn is_running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

const TICK: Duration = Duration::from_millis(250);
/// How often the adapters are listed.
const ADAPTER_LOOK_MS: u64 = 2_000;

fn bind(local: Ipv4Addr) -> std::io::Result<UdpSocket> {
    let socket = UdpSocket::bind(SocketAddrV4::new(local, PORT))?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

fn run() {
    let mut sockets: HashMap<String, UdpSocket> = HashMap::new();
    let mut categories_at: HashMap<String, u64> = HashMap::new();
    let mut last_look: Option<u64> = None;
    let mut adapters: Vec<Adapter> = Vec::new();
    let mut buffer = [0u8; MAX_DATAGRAM + 1];
    loop {
        let now = now_ms();
        if last_look.map_or(true, |at| now.saturating_sub(at) >= ADAPTER_LOOK_MS) {
            last_look = Some(now);
            adapters = adapters_of(&usb_accessory::tether::detect().unwrap_or_default());
        }
        let (steps, mut events) = with_watch(|watch| watch.observe(&adapters, now));
        for step in steps {
            match step {
                Step::Bind { key, local } => match bind(local) {
                    Ok(socket) => {
                        // Read the network category again for a new socket.
                        categories_at.remove(&key);
                        sockets.insert(key, socket);
                    }
                    Err(error) => {
                        let text = format!("UDP port {PORT} on {local} could not be opened: {error}");
                        crate::event_log::warning(None, "usb.tether.bindFailed", text.clone());
                        with_watch(|watch| watch.bind_failed(&key, text, now));
                    }
                },
                Step::Unbind { key } => {
                    sockets.remove(&key);
                }
                Step::Query { key, peer } => {
                    if let Some(socket) = sockets.get(&key) {
                        let _ = socket.send_to(&encode_query(), SocketAddrV4::new(peer, PORT));
                    }
                }
            }
        }
        // The category of each adapter with a socket, read when it is new and every half minute.
        for key in sockets.keys() {
            if categories_at.get(key).map_or(true, |at| now.saturating_sub(*at) >= 30_000) {
                categories_at.insert(key.clone(), now);
                let category = if key.starts_with('{') { network_category(key) } else { None };
                CATEGORIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get_or_insert_with(HashMap::new).insert(key.clone(), category);
            }
        }
        for (key, socket) in &sockets {
            // Bounded: a flood cannot keep the thread here.
            for _ in 0..32 {
                match socket.recv_from(&mut buffer) {
                    Ok((len, from)) => {
                        if let Some(event) = with_watch(|watch| watch.heard(key, from, &buffer[..len], now)) {
                            events.push(event);
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        if !events.is_empty() {
            for event in events {
                report(event);
            }
            crate::host_transport::notify_changed();
        }
        std::thread::sleep(TICK);
    }
}

fn report(event: Event) {
    match event {
        Event::AdapterUp { interface, .. } => {
            crate::event_log::info(None, "usb.tether.up", format!("USB tethering adapter {interface} is up; asking the device who it is."));
        }
        Event::AdapterDown { interface, .. } => {
            crate::event_log::info(None, "usb.tether.down", format!("USB tethering adapter {interface} went down."));
        }
        Event::Found { serial, announcement, address, .. } => {
            crate::event_log::info(
                None,
                "usb.tether.found",
                format!(
                    "{} answered over USB tethering at {address}, port {}{}.",
                    if announcement.name.is_empty() { "A device" } else { announcement.name.as_str() },
                    announcement.port,
                    serial.as_deref().map(|serial| format!(", USB serial {serial}")).unwrap_or_default()
                ),
            );
            crate::devices::on_tether_found(serial.as_deref(), &announcement.device_id);
        }
        Event::Lost { serial, .. } => {
            crate::event_log::info(
                None,
                "usb.tether.lost",
                format!(
                    "The device on USB tethering{} stopped answering.",
                    serial.as_deref().map(|serial| format!(" ({serial})")).unwrap_or_default()
                ),
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The network category of the adapter (read-only)
// ---------------------------------------------------------------------------------------------

/// How Windows classifies the network on an adapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NetCategory {
    Public,
    Private,
    Domain,
}

/// The network category of the adapter with that id (`{GUID}`), through
/// `INetworkListManager`. Read-only. `None` when it cannot be read.
#[cfg(windows)]
pub fn network_category(adapter_id: &str) -> Option<NetCategory> {
    use windows::core::GUID;
    use windows::Win32::Networking::NetworkListManager::{
        INetworkConnection, INetworkListManager, NetworkListManager, NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED,
        NLM_NETWORK_CATEGORY_PRIVATE, NLM_NETWORK_CATEGORY_PUBLIC,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

    let wanted = adapter_id.trim().trim_start_matches('{').trim_end_matches('}');
    let wanted = u128::from_str_radix(&wanted.replace('-', ""), 16).ok().map(GUID::from_u128)?;
    // SAFETY: COM is initialized for this thread before use; every interface pointer comes
    // from the system and is released when it is dropped.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let manager: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL).ok()?;
        let connections = manager.GetNetworkConnections().ok()?;
        loop {
            let mut slot: [Option<INetworkConnection>; 1] = [None];
            let mut fetched = 0u32;
            connections.Next(&mut slot, Some(&mut fetched)).ok()?;
            if fetched == 0 {
                return None;
            }
            let Some(connection) = slot[0].take() else { return None };
            if connection.GetAdapterId().ok() != Some(wanted) {
                continue;
            }
            let category = connection.GetNetwork().ok()?.GetCategory().ok()?;
            return match category {
                c if c == NLM_NETWORK_CATEGORY_PUBLIC => Some(NetCategory::Public),
                c if c == NLM_NETWORK_CATEGORY_PRIVATE => Some(NetCategory::Private),
                c if c == NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED => Some(NetCategory::Domain),
                _ => None,
            };
        }
    }
}

#[cfg(not(windows))]
pub fn network_category(_adapter_id: &str) -> Option<NetCategory> {
    None
}

/// What the owner is told about the network category of a tethering adapter.
pub fn category_note(category: Option<NetCategory>) -> Option<String> {
    match category {
        Some(NetCategory::Public) => Some(format!(
            "Windows treats this tethering link as a public network. The host asks the device first, so its answer \
             comes back through the firewall; only the device's unsolicited announcement (UDP port {PORT}) is \
             blocked. If the device is still not found, allow UberDisplay for inbound UDP {PORT} on public \
             networks, or set this network to Private in Windows Settings > Network & internet. {FIREWALL_RULE_HINT}"
        )),
        _ => None,
    }
}

/// The firewall rule an elevated helper would add (`firewall-allow-tether`); this build has no
/// such task, so it is only explained.
pub const FIREWALL_RULE_HINT: &str = "An administrator can add the rule with: netsh advfirewall firewall add rule \
     name=\"UberDisplay USB tethering\" dir=in action=allow protocol=UDP localport=1446 profile=public,private";

#[cfg(test)]
mod tests {
    use super::*;

    const ID: [u8; 16] = [0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF];

    fn golden() -> Vec<u8> {
        // The same bytes are in android/.../transport/TetherBeaconTest.kt.
        vec![
            0x55, 0x44, 0x54, 0x41, 0x01, 0x01, 0xA5, 0x05, 0x04, 0x00, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88,
            0x99, 0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF, 0x03, 0x54, 0x61, 0x62,
        ]
    }

    #[test]
    fn the_announcement_matches_the_golden_bytes_shared_with_the_device() {
        assert_eq!(encode_announcement(&ID, 1445, 4, true, "Tab"), golden());
        let decoded = decode_announcement(&golden()).unwrap();
        assert_eq!(
            decoded,
            Announcement { device_id: "00112233445566778899aabbccddeeff".into(), name: "Tab".into(), port: 1445, proto: 4, listening: true }
        );
        assert_eq!(encode_query(), [0x55, 0x44, 0x54, 0x51, 0x01, 0x00, 0x00, 0x00]);
    }

    #[test]
    fn untrusted_bytes_are_checked_before_anything_is_believed() {
        let good = golden();
        assert_eq!(decode_announcement(&[]), Err(Reject::TooShort));
        assert_eq!(decode_announcement(&good[..26]), Err(Reject::TooShort));
        // The name says three bytes; only two arrived.
        assert_eq!(decode_announcement(&good[..29]), Err(Reject::TooShort));
        assert_eq!(decode_announcement(&encode_query()), Err(Reject::NotAnAnnouncement));
        let mut other = good.clone();
        other[4] = 2;
        assert_eq!(decode_announcement(&other), Err(Reject::OtherVersion));
        let mut no_port = good.clone();
        no_port[6] = 0;
        no_port[7] = 0;
        assert_eq!(decode_announcement(&no_port), Err(Reject::NoPort));
        let mut no_id = good.clone();
        no_id[10..26].fill(0);
        assert_eq!(decode_announcement(&no_id), Err(Reject::NoDeviceId));
        let mut long_name = good.clone();
        long_name[26] = 64;
        long_name.extend(std::iter::repeat(b'a').take(64));
        assert_eq!(decode_announcement(&long_name), Err(Reject::NameTooLong));
        let mut bad_text = good.clone();
        bad_text[27] = 0xFF;
        assert_eq!(decode_announcement(&bad_text), Err(Reject::NameNotText));
        assert_eq!(decode_announcement(&vec![0x55; MAX_DATAGRAM + 1]), Err(Reject::TooLong));
        // Later bytes are a later revision: ignored.
        let mut longer = good.clone();
        longer.extend_from_slice(&[1, 2, 3]);
        assert_eq!(decode_announcement(&longer).unwrap().name, "Tab");
        // Control and direction-override characters never reach the views.
        let sneaky = encode_announcement(&ID, 1445, 4, false, "Ev\u{202E}il\nTab");
        let decoded = decode_announcement(&sneaky).unwrap();
        assert_eq!(decoded.name, "Ev il Tab");
        assert!(!decoded.listening);
        // A long name is cut at a character boundary.
        let cut = encode_announcement(&ID, 1445, 4, true, &"é".repeat(40));
        assert_eq!(cut[26], 62);
        assert_eq!(decode_announcement(&cut).unwrap().name.chars().count(), 31);
    }

    fn adapter(key: &str, up: bool, local: &str, peer: &str, serial: Option<&str>) -> Adapter {
        Adapter {
            key: key.into(),
            interface: format!("Ethernet {key}"),
            up,
            local: local.parse().ok(),
            peer: peer.parse().ok(),
            usb_serial: serial.map(str::to_string),
            link_speed_bps: Some(425_984_000),
        }
    }

    fn from(ip: &str) -> SocketAddr {
        SocketAddr::new(ip.parse().unwrap(), PORT)
    }

    #[test]
    fn a_socket_is_bound_on_the_tether_adapter_only_and_the_device_is_asked() {
        let mut watch = Watch::default();
        let a = adapter("{A}", true, "192.168.42.10", "192.168.42.129", Some("R52T"));
        let (steps, events) = watch.observe(&[a.clone()], 0);
        assert_eq!(
            steps,
            vec![
                Step::Bind { key: "{A}".into(), local: "192.168.42.10".parse().unwrap() },
                Step::Query { key: "{A}".into(), peer: "192.168.42.129".parse().unwrap() }
            ]
        );
        assert_eq!(events, vec![Event::AdapterUp { key: "{A}".into(), interface: "Ethernet {A}".into() }]);
        // Asked again only after the interval.
        assert!(watch.observe(&[a.clone()], 1_000).0.is_empty());
        assert_eq!(watch.observe(&[a.clone()], 2_000).0, vec![Step::Query { key: "{A}".into(), peer: "192.168.42.129".parse().unwrap() }]);
        // An adapter that is down, or has no device address, gets no socket.
        let mut other = Watch::default();
        assert!(other.observe(&[adapter("{B}", false, "10.0.0.2", "10.0.0.1", None)], 0).0.is_empty());
        assert!(other.observe(&[adapter("{C}", true, "10.0.0.2", "", None)], 0).0.is_empty());
    }

    #[test]
    fn only_the_device_address_is_believed() {
        let mut watch = Watch::default();
        let a = adapter("{A}", true, "192.168.42.10", "192.168.42.129", Some("R52T"));
        watch.observe(&[a.clone()], 0);
        // Someone else on the link, or junk from the device: counted, not believed.
        assert_eq!(watch.heard("{A}", from("192.168.42.77"), &golden(), 10), None);
        assert_eq!(watch.heard("{A}", from("192.168.42.129"), b"hello", 10), None);
        assert_eq!(watch.peers(10)[0].rejected, 2);
        assert_eq!(watch.peers(10)[0].state, "listening");
        // The device: found once, then refreshed quietly.
        let found = watch.heard("{A}", from("192.168.42.129"), &golden(), 20).unwrap();
        assert!(matches!(&found, Event::Found { serial: Some(serial), announcement, .. } if serial == "R52T" && announcement.port == 1445));
        assert_eq!(watch.heard("{A}", from("192.168.42.129"), &golden(), 2_000), None);
        assert_eq!(lookup_in(&watch, Some("R52T"), None), Some("192.168.42.129".parse().unwrap()));
        assert_eq!(lookup_in(&watch, None, Some("00112233445566778899AABBCCDDEEFF")), Some("192.168.42.129".parse().unwrap()));
        assert_eq!(lookup_in(&watch, Some("OTHER"), None), None);
        // An unknown adapter key is ignored.
        assert_eq!(watch.heard("{Z}", from("192.168.42.129"), &golden(), 30), None);
    }

    fn lookup_in(watch: &Watch, serial: Option<&str>, id: Option<&str>) -> Option<Ipv4Addr> {
        serial
            .and_then(|serial| watch.by_serial(serial))
            .or_else(|| id.and_then(|id| watch.by_device_id(id)))
            .and_then(|(adapter, _)| adapter.peer)
    }

    #[test]
    fn the_watch_follows_the_adapter_down_and_up_again() {
        let mut watch = Watch::default();
        let up = adapter("{A}", true, "192.168.42.10", "192.168.42.129", Some("R52T"));
        watch.observe(&[up.clone()], 0);
        watch.heard("{A}", from("192.168.42.129"), &golden(), 100);
        // Cable pulled or tethering switched off: the adapter goes down.
        let down = Adapter { up: false, ..up.clone() };
        let (steps, events) = watch.observe(&[down.clone()], 500);
        assert_eq!(steps, vec![Step::Unbind { key: "{A}".into() }]);
        assert!(events.contains(&Event::AdapterDown { key: "{A}".into(), interface: "Ethernet {A}".into() }));
        assert!(events.iter().any(|event| matches!(event, Event::Lost { device_id, .. } if device_id == "00112233445566778899aabbccddeeff")));
        assert_eq!(watch.peers(500)[0].state, "down");
        // Back up with a new address (a new DHCP lease): a new socket on the new address.
        let again = Adapter { local: "192.168.42.20".parse().ok(), ..up.clone() };
        let (steps, _) = watch.observe(&[again.clone()], 1_000);
        assert_eq!(steps[0], Step::Bind { key: "{A}".into(), local: "192.168.42.20".parse().unwrap() });
        assert!(watch.heard("{A}", from("192.168.42.129"), &golden(), 1_100).is_some());
        // The address changes while up: unbind, bind again, the device is found again.
        let moved = Adapter { local: "192.168.42.30".parse().ok(), ..again.clone() };
        let (steps, events) = watch.observe(&[moved], 1_200);
        assert_eq!(steps[0], Step::Unbind { key: "{A}".into() });
        assert_eq!(steps[1], Step::Bind { key: "{A}".into(), local: "192.168.42.30".parse().unwrap() });
        assert!(events.iter().any(|event| matches!(event, Event::Lost { .. })));
        // The adapter disappears entirely.
        let (steps, _) = watch.observe(&[], 1_300);
        assert_eq!(steps, vec![Step::Unbind { key: "{A}".into() }]);
        assert!(watch.peers(1_300).is_empty());
    }

    #[test]
    fn a_silent_device_is_dropped_and_a_failed_bind_waits_before_trying_again() {
        let mut watch = Watch::default();
        let a = adapter("{A}", true, "192.168.42.10", "192.168.42.129", None);
        watch.observe(&[a.clone()], 0);
        watch.heard("{A}", from("192.168.42.129"), &golden(), 0);
        let (_, events) = watch.observe(&[a.clone()], HEARD_TTL_MS);
        assert!(events.iter().any(|event| matches!(event, Event::Lost { .. })));
        assert_eq!(watch.peers(HEARD_TTL_MS)[0].state, "listening");

        let mut failing = Watch::default();
        failing.observe(&[a.clone()], 0);
        failing.bind_failed("{A}", "in use".into(), 0);
        assert_eq!(failing.peers(0)[0].state, "bindFailed");
        assert!(failing.observe(&[a.clone()], 5_000).0.is_empty());
        assert!(matches!(failing.observe(&[a.clone()], BIND_RETRY_MS).0.first(), Some(Step::Bind { .. })));
    }

    #[test]
    fn adapters_are_read_from_the_tether_links() {
        use usb_accessory::tether::{PeerSource, TetherKind, TetherLink};
        let link = TetherLink {
            interface: "Ethernet 5".into(),
            description: None,
            kind: TetherKind::Rndis,
            up: true,
            local_addresses: vec!["fe80::1".parse().unwrap(), "169.254.3.4".parse().unwrap(), "192.168.42.10".parse().unwrap()],
            peer: Some(("192.168.42.129".parse().unwrap(), PeerSource::Gateway)),
            usb_vendor_id: None,
            usb_product_id: None,
            usb_serial: Some("R52T".into()),
            platform_id: None,
            link_speed_bps: Some(425_984_000),
            adapter_id: Some("{GUID}".into()),
        };
        let adapters = adapters_of(&[link]);
        assert_eq!(adapters[0].key, "{GUID}");
        assert_eq!(adapters[0].local, Some("192.168.42.10".parse().unwrap()));
        assert_eq!(adapters[0].peer, Some("192.168.42.129".parse().unwrap()));
    }

    #[test]
    fn a_public_tether_network_is_explained() {
        assert!(category_note(Some(NetCategory::Public)).unwrap().contains("UDP port 1446"));
        assert_eq!(category_note(Some(NetCategory::Private)), None);
        assert_eq!(category_note(None), None);
        // Reading the category of an adapter that does not exist is not an error.
        assert_eq!(network_category("{00000000-0000-0000-0000-000000000000}"), None);
        assert_eq!(network_category("not a guid"), None);
    }
}
