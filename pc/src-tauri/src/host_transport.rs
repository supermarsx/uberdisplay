//! Connections to the tablets: one per device, all alive at the same time.
//!
//! The host dials each tablet (the tablet listens on TCP; USB goes through an `adb forward`).
//! Every device has its own connection here, keyed by its registry id, with its own socket,
//! reader thread, outbound queue and writer thread, statistics, adb forward and reconnect
//! loop. Nothing is shared between two connections except the input injectors, which keep
//! what each device holds apart (see `input_inject` and `pointer_inject`).
//!
//! One device is the *active* one. The functions without a device id (`connect`,
//! `send_framed_packet`, `take_last_frame_done`, ...) act on it; that is what the video stream
//! and the older single-session commands use.
//!
//! Lifetimes: `Conn::epoch` changes whenever the user connects or disconnects a device, which
//! cancels the dial and retry loops of the earlier intent. Each established socket is a
//! `Link` with a unique id, so a reader that outlives its link cannot disturb the next one.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::adb_bridge;
use crate::app_state::{InputPermissions, SessionLifecycle};
use crate::device_store::{now_ms, SyncMode};
use crate::event_log;
use crate::input_config::{self, InputOverrides, InputSettings};
use crate::input_inject::InputSource;
use crate::pointer_inject::{IgnoreReason, Injection};
use crate::profile_sync::{self, SyncOutput, SyncSession, SyncStatus};
use crate::protocol::device::{
    build_set_name_packet, DeviceInfoPacket, DisplayCapsPacket, CAP_FLAG_DEVICE_INFO,
    CAP_FLAG_PROFILE_SYNC, DEVICE_CAP_PROFILE_SYNC, DEVICE_CAP_SET_NAME, HOST_CAP_FLAGS,
};
use crate::protocol::framing::write_stream_chunks;
use crate::protocol::handshake::build_host_handshake;
use crate::protocol::packets::{
    build_capabilities_packet, parse_client_packet, CapabilitiesPacket, ClientPacket, PenPacket,
    TouchPacket,
};
use crate::session_state;
use crate::usb_transport::{self, UsbMode};

/// How long a USB connection is watched for an immediate close. adb accepts the local socket
/// before it knows whether the device side is listening, and closes it right after if not.
const USB_SETTLE_TIME: Duration = Duration::from_millis(600);
const TCP_CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const LOCAL_CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// A peer that does not take data for this long is dropped.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// Packets waiting for the writer thread, per connection. Senders block when it is full.
const OUTBOUND_QUEUE: usize = 512;
/// Largest packet accepted from a device. Anything longer is a broken or hostile peer.
const MAX_INBOUND_PACKET: usize = 4 * 1024 * 1024;
/// Attempts made for a device that is not set to auto-connect, after its link dropped.
const RECONNECT_ATTEMPTS: u32 = 4;
/// `SetName` packets sent per link at most, so two sides that disagree cannot loop.
const MAX_NAME_PUSHES: u32 = 4;
/// How long a new link is watched before it is reported as up. A tablet that admits the host
/// sends its capabilities at once; one that turns the host away closes the socket at once.
const SETTLE_TIME: Duration = USB_SETTLE_TIME;

/// `ConnectionSnapshot::reason_code`: the tablet accepted the socket and closed it without a
/// word, which is what its "allowed PCs" policy does to a PC it does not accept.
pub const REASON_REJECTED: &str = "rejected";
/// Over USB a silent close also happens when no session screen is open on the tablet.
pub const REASON_NOT_LISTENING: &str = "notListening";
/// The tablet could not be reached at all (wrong address, off, other network, no adb device).
pub const REASON_UNREACHABLE: &str = "unreachable";
/// An established link dropped.
pub const REASON_LOST: &str = "lost";
/// The device is set to a USB mode this build cannot use (`accessory`). Never retried.
pub const REASON_USB_MODE_UNAVAILABLE: &str = usb_transport::REASON_MODE_UNAVAILABLE;

fn rejected_message(over_usb: bool, serial: Option<&str>, device_port: u16) -> String {
    if over_usb {
        format!(
            "Device {} is attached but closed the connection on port {device_port} at once. \
             Open a session screen in the UberDisplay app on the device and try again. If one \
             is open, the tablet turned this PC away: approve this PC on the tablet.",
            serial.unwrap_or("(USB)")
        )
    } else {
        "The tablet turned this PC away. Approve this PC on the tablet, then connect again."
            .to_string()
    }
}

/// The device id used by `connect` and `connect_usb`, which know no registry.
pub const ADHOC_DEVICE_ID: &str = "adhoc";

/// Wait before reconnect attempt `attempt` (0-based): 1.5 s doubling up to 30 s.
pub fn backoff_delay(attempt: u32) -> Duration {
    const STEPS_MS: [u64; 6] = [1_500, 3_000, 6_000, 12_000, 20_000, 30_000];
    let ms = STEPS_MS[(attempt as usize).min(STEPS_MS.len() - 1)];
    // Tests reconnect on a much shorter clock.
    Duration::from_millis(if cfg!(test) { ms / 30 } else { ms })
}

// ---------------------------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------------------------

/// How a device is dialed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    Tcp { host: String, port: u16 },
    /// Over the cable, through the device's USB transport (`usb_transport`; `adb forward`
    /// unless `set_device_usb_mode` says otherwise). Without a serial the only attached
    /// device is used.
    Usb { serial: Option<String>, device_port: u16 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LinkState {
    /// Not connected and not trying.
    Offline,
    /// The first dial is in progress.
    Connecting,
    /// The device did not answer; the host keeps trying in the background.
    Waiting,
    Connected,
    /// Gave up. `ConnectionSnapshot::reason` says why.
    Error,
}

#[derive(Debug, Clone)]
pub struct ConnectOptions {
    /// Keep dialing until the device answers and after every loss (auto-connect). Without it
    /// the first failure is final and a lost link is retried a few times only.
    pub keep_trying: bool,
    /// The device's own input settings; what is not set follows the host defaults.
    pub input: InputOverrides,
    /// Display the device's touch and pen map onto. `None` follows the session target.
    pub target_display: Option<String>,
    pub sync_enabled: bool,
    /// Shared profile, or one the host keeps for this device alone.
    pub sync_mode: SyncMode,
}

impl Default for ConnectOptions {
    fn default() -> Self {
        Self {
            keep_trying: false,
            input: InputOverrides::default(),
            target_display: None,
            sync_enabled: true,
            sync_mode: SyncMode::Shared,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkStats {
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub packets_in: u64,
    pub packets_out: u64,
    /// `FrameDone` packets received.
    pub frames_acked: u64,
    /// Keyboard, touch and pen packets received (whether or not they were injected).
    pub key_events: u64,
    pub touch_packets: u64,
    pub pen_packets: u64,
    /// When the last input packet arrived, in Unix milliseconds.
    pub last_input_ms: Option<u64>,
    /// Packets waiting in the outbound queue.
    pub queue_depth: usize,
    /// How often the link was re-established since the user connected the device.
    pub reconnects: u32,
    /// `Frame` packets handed to this device's socket.
    pub frames_sent: u64,
    /// Time from handing a `Frame` to the socket to its `FrameDone`, smoothed, in
    /// milliseconds. `None` until a frame was acknowledged.
    pub ack_latency_ms: Option<f32>,
    /// `Command(REQUEST_KEYFRAME)` packets this device sent.
    pub keyframe_requests: u64,
    /// What became of the input packets, by kind.
    pub input: InputCounters,
    /// The keys this device holds down on the PC right now, by name.
    pub keys_held: Vec<String>,
}

/// Input packets of one kind: how many arrived, were injected, and were ignored and why.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KindCounters {
    pub received: u64,
    pub applied: u64,
    /// That kind of input is not allowed for the device.
    pub ignored_not_allowed: u64,
    /// Touch while the device's own pen was in range.
    pub ignored_palm: u64,
    /// Pen while another device's pen drove the host pen.
    pub ignored_pen_in_use: u64,
    /// Injection is off for the whole process (dry run).
    pub ignored_dry_run: u64,
    /// Touch or pen in a bar beside the picture on the device.
    pub ignored_outside_picture: u64,
    /// Windows refused the injection.
    pub failed: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputCounters {
    pub keyboard: KindCounters,
    pub touch: KindCounters,
    pub pen: KindCounters,
    pub mouse: KindCounters,
    /// The last injection failure of this device.
    pub last_error: Option<String>,
}

#[derive(Default)]
struct KindAtomics {
    received: AtomicU64,
    applied: AtomicU64,
    not_allowed: AtomicU64,
    palm: AtomicU64,
    pen_in_use: AtomicU64,
    dry_run: AtomicU64,
    outside_picture: AtomicU64,
    failed: AtomicU64,
}

impl KindAtomics {
    fn snapshot(&self) -> KindCounters {
        KindCounters {
            received: self.received.load(Ordering::Relaxed),
            applied: self.applied.load(Ordering::Relaxed),
            ignored_not_allowed: self.not_allowed.load(Ordering::Relaxed),
            ignored_palm: self.palm.load(Ordering::Relaxed),
            ignored_pen_in_use: self.pen_in_use.load(Ordering::Relaxed),
            ignored_dry_run: self.dry_run.load(Ordering::Relaxed),
            ignored_outside_picture: self.outside_picture.load(Ordering::Relaxed),
            failed: self.failed.load(Ordering::Relaxed),
        }
    }

    fn reset(&self) {
        for counter in [
            &self.received,
            &self.applied,
            &self.not_allowed,
            &self.palm,
            &self.pen_in_use,
            &self.dry_run,
            &self.outside_picture,
            &self.failed,
        ] {
            counter.store(0, Ordering::Relaxed);
        }
    }

    /// Counts the outcome. Returns the reason when this is the first packet ignored for it
    /// since the counters were reset, so it can be logged once.
    fn count(&self, outcome: &Result<Injection, String>) -> Option<IgnoreReason> {
        let (counter, reason) = match outcome {
            Ok(Injection::Applied) => (&self.applied, None),
            Ok(Injection::Ignored(reason)) => (
                match reason {
                    IgnoreReason::DryRun => &self.dry_run,
                    IgnoreReason::NotAllowed => &self.not_allowed,
                    IgnoreReason::PalmRejection => &self.palm,
                    IgnoreReason::PenInUse => &self.pen_in_use,
                    IgnoreReason::OutsidePicture => &self.outside_picture,
                },
                Some(*reason),
            ),
            Err(_) => (&self.failed, None),
        };
        let before = counter.fetch_add(1, Ordering::Relaxed);
        reason.filter(|_| before == 0)
    }
}

/// Everything the connection manager knows about one device, at one moment.
#[derive(Debug, Clone)]
pub struct ConnectionSnapshot {
    pub id: String,
    pub source: InputSource,
    pub state: LinkState,
    pub reason: Option<String>,
    /// Machine-readable kind of `reason`: one of the `REASON_*` constants.
    pub reason_code: Option<&'static str>,
    pub endpoint: Option<Endpoint>,
    /// The USB mode a USB endpoint of this device is dialed with.
    pub usb_mode: UsbMode,
    pub forward: Option<adb_bridge::ForwardInfo>,
    pub is_active: bool,
    pub connected_since_ms: Option<u64>,
    /// Codec mask and feature flags from the device's `Capabilities`, once received.
    pub peer_codec_mask: Option<u32>,
    pub peer_flags: u32,
    /// Display refresh rate the device appended to its `Capabilities`, when it did.
    pub peer_refresh_hz: Option<u16>,
    pub device_info: Option<DeviceInfoPacket>,
    /// What is injected from this device right now: each kind under the master switch, by
    /// the device's effective settings.
    pub effective: InputPermissions,
    /// The device's effective input settings: its overrides over the host defaults.
    pub input_settings: InputSettings,
    /// What the device said about its screen and decoders on this link.
    pub display_caps: Option<DisplayCapsPacket>,
    /// The device's own pen is in range, as far as its packets say.
    pub pen_in_range: bool,
    pub sync_mode: SyncMode,
    pub keys_held: usize,
    pub touch_contacts: usize,
    pub owns_pen: bool,
    pub sync_status: SyncStatus,
    pub sync_error: Option<String>,
    /// A session configuration was sent and will be sent again after a reconnect.
    pub configured: bool,
    pub stats: LinkStats,
}

/// Called with `(android_keycode, down)` for every keyboard packet received.
pub type KeyboardObserver = Box<dyn Fn(i32, bool) + Send>;
/// Called with every touch packet received.
pub type TouchObserver = Box<dyn Fn(&TouchPacket) + Send>;
/// Called with every pen packet received.
pub type PenObserver = Box<dyn Fn(&PenPacket) + Send>;

// ---------------------------------------------------------------------------------------------
// Connection state
// ---------------------------------------------------------------------------------------------

/// One packet on its way to the writer thread, already framed.
struct Outbound {
    bytes: Vec<u8>,
    /// Told whether the packet was written, for senders that wait for it.
    written: Option<SyncSender<bool>>,
}

struct Link {
    id: u64,
    /// Kept to shut the socket down; reading and writing happen on clones.
    stream: TcpStream,
    tx: SyncSender<Outbound>,
    /// The link is being watched for an immediate close (USB); it is not reported as up yet.
    settling: bool,
    name_pushes: u32,
}

struct ConnState {
    state: LinkState,
    reason: Option<String>,
    reason_code: Option<&'static str>,
    endpoint: Option<Endpoint>,
    /// The user wants this device connected.
    desired: bool,
    keep_trying: bool,
    /// A retry loop is running for the current epoch.
    retrying: bool,
    link: Option<Link>,
    input_overrides: InputOverrides,
    sync_mode: SyncMode,
    display_caps: Option<DisplayCapsPacket>,
    peer_codec_mask: Option<u32>,
    peer_flags: u32,
    peer_refresh_hz: Option<u16>,
    frame_done: Option<i32>,
    /// `FrameDone` packets not yet counted by the stream: `(encoder_id, count)`.
    frame_acks: (i32, u32),
    device_info: Option<DeviceInfoPacket>,
    /// Capabilities and configuration of the session, sent again after a reconnect.
    session_packets: Option<(Vec<u8>, Vec<u8>)>,
    sync: SyncSession,
    connected_since_ms: Option<u64>,
    reconnects: u32,
}

struct Conn {
    id: String,
    source: InputSource,
    epoch: AtomicU64,
    connected: AtomicBool,
    /// The settings this device's input is handled with: its overrides over the defaults.
    input: Mutex<InputSettings>,
    keyboard_counts: KindAtomics,
    touch_counts: KindAtomics,
    pen_counts: KindAtomics,
    mouse_counts: KindAtomics,
    input_error: Mutex<Option<String>>,
    frames_sent: AtomicU64,
    keyframe_requests: AtomicU64,
    /// When each `Frame` that is not acknowledged yet went to the socket.
    frame_sends: Mutex<VecDeque<Instant>>,
    /// Smoothed frame-to-ack time in microseconds; 0 until measured.
    ack_latency_us: AtomicU64,
    bytes_in: AtomicU64,
    bytes_out: AtomicU64,
    packets_in: AtomicU64,
    packets_out: AtomicU64,
    frames_acked: AtomicU64,
    key_events: AtomicU64,
    touch_packets: AtomicU64,
    pen_packets: AtomicU64,
    last_input_ms: AtomicU64,
    queue_depth: AtomicUsize,
    /// Bytes received on the current link. Zero when it closes means the tablet never spoke.
    link_bytes: AtomicU64,
    target_display: Mutex<Option<String>>,
    /// Which USB transport a `Endpoint::Usb` of this device goes through.
    usb_mode: Mutex<UsbMode>,
    state: Mutex<ConnState>,
}

impl Conn {
    fn new(id: &str, source: InputSource) -> Self {
        Self {
            id: id.to_string(),
            source,
            epoch: AtomicU64::new(0),
            connected: AtomicBool::new(false),
            input: Mutex::new(InputOverrides::default().resolve(&input_config::defaults())),
            keyboard_counts: KindAtomics::default(),
            touch_counts: KindAtomics::default(),
            pen_counts: KindAtomics::default(),
            mouse_counts: KindAtomics::default(),
            input_error: Mutex::new(None),
            frames_sent: AtomicU64::new(0),
            keyframe_requests: AtomicU64::new(0),
            frame_sends: Mutex::new(VecDeque::new()),
            ack_latency_us: AtomicU64::new(0),
            bytes_in: AtomicU64::new(0),
            bytes_out: AtomicU64::new(0),
            packets_in: AtomicU64::new(0),
            packets_out: AtomicU64::new(0),
            frames_acked: AtomicU64::new(0),
            key_events: AtomicU64::new(0),
            touch_packets: AtomicU64::new(0),
            pen_packets: AtomicU64::new(0),
            last_input_ms: AtomicU64::new(0),
            queue_depth: AtomicUsize::new(0),
            link_bytes: AtomicU64::new(0),
            target_display: Mutex::new(None),
            usb_mode: Mutex::new(UsbMode::default()),
            state: Mutex::new(ConnState {
                state: LinkState::Offline,
                reason: None,
                reason_code: None,
                endpoint: None,
                desired: false,
                keep_trying: false,
                retrying: false,
                link: None,
                input_overrides: InputOverrides::default(),
                sync_mode: SyncMode::Shared,
                display_caps: None,
                peer_codec_mask: None,
                peer_flags: 0,
                peer_refresh_hz: None,
                frame_done: None,
                frame_acks: (0, 0),
                device_info: None,
                session_packets: None,
                sync: SyncSession::new(true),
                connected_since_ms: None,
                reconnects: 0,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ConnState> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }

    fn is_connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    fn target_display(&self) -> Option<String> {
        self.target_display
            .lock()
            .ok()
            .and_then(|target| target.clone())
    }

    fn usb_mode(&self) -> UsbMode {
        self.usb_mode.lock().map(|mode| *mode).unwrap_or_default()
    }

    fn reset_counters(&self) {
        for counter in [
            &self.bytes_in,
            &self.bytes_out,
            &self.packets_in,
            &self.packets_out,
            &self.frames_acked,
            &self.key_events,
            &self.touch_packets,
            &self.pen_packets,
            &self.last_input_ms,
            &self.frames_sent,
            &self.keyframe_requests,
            &self.ack_latency_us,
        ] {
            counter.store(0, Ordering::Relaxed);
        }
        for counts in [&self.keyboard_counts, &self.touch_counts, &self.pen_counts, &self.mouse_counts] {
            counts.reset();
        }
        if let Ok(mut error) = self.input_error.lock() {
            *error = None;
        }
        if let Ok(mut sends) = self.frame_sends.lock() {
            sends.clear();
        }
    }

    /// The settings this device's input is handled with right now.
    fn input_settings(&self) -> InputSettings {
        self.input.lock().map(|settings| *settings).unwrap_or_else(|poisoned| *poisoned.into_inner())
    }

    /// Notes that a `Frame` went to the socket, for the frame-to-ack time.
    fn note_frame_sent(&self) {
        self.frames_sent.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut sends) = self.frame_sends.lock() {
            // A device that never acknowledges must not grow this without bound.
            if sends.len() >= 256 {
                sends.pop_front();
            }
            sends.push_back(Instant::now());
        }
    }

    /// Notes a `FrameDone`: it answers the oldest frame that is not acknowledged yet.
    fn note_frame_acked(&self) {
        let sent = self.frame_sends.lock().ok().and_then(|mut sends| sends.pop_front());
        if let Some(sent) = sent {
            let sample = sent.elapsed().as_micros().min(u64::MAX as u128) as u64;
            let previous = self.ack_latency_us.load(Ordering::Relaxed);
            let smoothed = if previous == 0 { sample } else { (previous * 7 + sample) / 8 };
            self.ack_latency_us.store(smoothed.max(1), Ordering::Relaxed);
        }
    }

    /// Lifts everything this device still holds on the host: its keys, its touch contacts and
    /// the pen when it owns it. Other devices' input is untouched.
    fn release_inputs(&self) {
        self.release_inputs_because("the device let go of its input");
    }

    /// `release_inputs`, naming why in the `keys.stuck_released` event of any key released.
    fn release_inputs_because(&self, reason: &str) {
        crate::input_inject::release_source_because(self.source, reason);
        crate::pointer_inject::release_source(self.source);
        crate::mouse_inject::release_source(self.source);
    }

    fn link_sender(&self) -> Result<SyncSender<Outbound>, String> {
        self.lock()
            .link
            .as_ref()
            .map(|link| link.tx.clone())
            .ok_or_else(|| "TCP stream not connected".to_string())
    }

    /// Queues one packet for the writer thread and returns. Blocks only while the queue is
    /// full.
    fn send(&self, packet: &[u8]) -> Result<(), String> {
        let tx = self.link_sender()?;
        self.send_on(&tx, packet, None)
    }

    /// Queues one packet and waits until the writer has handed it to the socket, so a sender
    /// that produces data continuously (the video stream) is slowed down by a slow link
    /// instead of piling packets up in the queue.
    fn send_and_wait(&self, packet: &[u8]) -> Result<(), String> {
        let tx = self.link_sender()?;
        let (written_tx, written_rx) = sync_channel::<bool>(1);
        self.send_on(&tx, packet, Some(written_tx))?;
        drop(tx);
        match written_rx.recv() {
            Ok(true) => {
                if packet.first() == Some(&3) {
                    self.note_frame_sent();
                }
                Ok(())
            }
            // The write failed, or the link went away with the packet still queued.
            _ => Err("TCP stream not connected".to_string()),
        }
    }

    fn send_on(
        &self,
        tx: &SyncSender<Outbound>,
        packet: &[u8],
        written: Option<SyncSender<bool>>,
    ) -> Result<(), String> {
        let mut framed = Vec::with_capacity(4 + packet.len());
        framed.extend_from_slice(&(packet.len() as u32).to_le_bytes());
        framed.extend_from_slice(packet);
        let mut bytes = Vec::with_capacity(framed.len() + 3 * (1 + framed.len() / 65_535));
        write_stream_chunks(0, &framed, &mut bytes);
        self.queue_depth.fetch_add(1, Ordering::Relaxed);
        tx.send(Outbound { bytes, written }).map_err(|_| {
            self.queue_depth.fetch_sub(1, Ordering::Relaxed);
            "TCP stream not connected".to_string()
        })
    }

    fn send_all(&self, packets: &[Vec<u8>]) {
        for packet in packets {
            if self.send(packet).is_err() {
                break;
            }
        }
    }
}

struct Manager {
    conns: Mutex<HashMap<String, Arc<Conn>>>,
    active: Mutex<Option<String>>,
    next_source: AtomicU32,
    next_link: AtomicU64,
    listener: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

static MANAGER: OnceLock<Manager> = OnceLock::new();
static KEYBOARD_OBSERVER: Mutex<Option<KeyboardObserver>> = Mutex::new(None);
static TOUCH_OBSERVER: Mutex<Option<TouchObserver>> = Mutex::new(None);
static PEN_OBSERVER: Mutex<Option<PenObserver>> = Mutex::new(None);

fn manager() -> &'static Manager {
    MANAGER.get_or_init(|| Manager {
        conns: Mutex::new(HashMap::new()),
        active: Mutex::new(None),
        // Source 0 is `input_inject::LOCAL_SOURCE`.
        next_source: AtomicU32::new(1),
        next_link: AtomicU64::new(1),
        listener: Mutex::new(None),
    })
}

fn conn_of(id: &str) -> Option<Arc<Conn>> {
    manager().conns.lock().ok().and_then(|conns| conns.get(id).cloned())
}

fn conn_or_create(id: &str) -> Arc<Conn> {
    let manager = manager();
    let mut conns = manager.conns.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    conns
        .entry(id.to_string())
        .or_insert_with(|| {
            let source = manager.next_source.fetch_add(1, Ordering::SeqCst);
            // Its keys are watched and the events about them name the device.
            crate::input_inject::set_source_device(source, Some(id));
            Arc::new(Conn::new(id, source))
        })
        .clone()
}

fn all_conns() -> Vec<Arc<Conn>> {
    manager()
        .conns
        .lock()
        .map(|conns| conns.values().cloned().collect())
        .unwrap_or_default()
}

fn active_conn() -> Option<Arc<Conn>> {
    active_device().and_then(|id| conn_of(&id))
}

fn is_active(conn: &Conn) -> bool {
    active_device().as_deref() == Some(conn.id.as_str())
}

// ---------------------------------------------------------------------------------------------
// Change notifications and observers
// ---------------------------------------------------------------------------------------------

/// Registers the callback that runs whenever a device's state changes. It is called from
/// connection threads and must return quickly.
pub fn set_change_listener(listener: Option<Arc<dyn Fn() + Send + Sync>>) {
    if let Ok(mut guard) = manager().listener.lock() {
        *guard = listener;
    }
}

/// Tells the listener that something about the devices changed.
pub fn notify_changed() {
    let listener = manager().listener.lock().ok().and_then(|guard| guard.clone());
    if let Some(listener) = listener {
        listener();
    }
}

/// Registers a callback that sees every received keyboard packet, before permission checks.
pub fn set_keyboard_observer(observer: Option<KeyboardObserver>) {
    if let Ok(mut guard) = KEYBOARD_OBSERVER.lock() {
        *guard = observer;
    }
}

/// Registers a callback that sees every received touch packet, before permission checks.
pub fn set_touch_observer(observer: Option<TouchObserver>) {
    if let Ok(mut guard) = TOUCH_OBSERVER.lock() {
        *guard = observer;
    }
}

/// Registers a callback that sees every received pen packet, before permission checks.
type MouseObserver = Box<dyn Fn(&crate::mouse_inject::MouseEventPacket) + Send>;
static MOUSE_OBSERVER: Mutex<Option<MouseObserver>> = Mutex::new(None);

/// Sees every `MouseEvent` before it is handled, whether or not it is injected.
pub fn set_mouse_observer(observer: Option<MouseObserver>) {
    if let Ok(mut guard) = MOUSE_OBSERVER.lock() {
        *guard = observer;
    }
}

pub fn set_pen_observer(observer: Option<PenObserver>) {
    if let Ok(mut guard) = PEN_OBSERVER.lock() {
        *guard = observer;
    }
}

// ---------------------------------------------------------------------------------------------
// Active device
// ---------------------------------------------------------------------------------------------

/// The device the single-session functions and the video stream act on.
pub fn active_device() -> Option<String> {
    manager().active.lock().ok().and_then(|active| active.clone())
}

/// Makes `id` the active device. A stream that runs for another device is stopped first,
/// because the stream follows the active device.
pub fn set_active_device(id: Option<&str>) {
    let changed = {
        let mut active = manager().active.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if active.as_deref() == id {
            false
        } else {
            *active = id.map(str::to_string);
            true
        }
    };
    if !changed {
        return;
    }
    crate::stream_loop::stop_streaming();
    session_state::reset_stats();
    let host_switches = input_config::defaults().permissions();
    session_state::update_active_device(id.map(str::to_string), host_switches);
    let lifecycle = match id.and_then(conn_of) {
        Some(conn) if conn.is_connected() => {
            if conn.lock().session_packets.is_some() {
                SessionLifecycle::Configured
            } else {
                SessionLifecycle::Idle
            }
        }
        _ => SessionLifecycle::Idle,
    };
    session_state::update_lifecycle(lifecycle);
    notify_changed();
}

/// Tracks the session lifecycle for the active device only; other devices do not move it.
fn set_lifecycle_if_active(conn: &Conn, lifecycle: SessionLifecycle) {
    if is_active(conn) {
        session_state::update_lifecycle(lifecycle);
    }
}

// ---------------------------------------------------------------------------------------------
// Permissions
// ---------------------------------------------------------------------------------------------

/// Recomputes the settings `conn`'s input is handled with (its overrides over the host
/// defaults) and releases what a kind that is now off still holds: its keys when the keyboard
/// goes off, its contacts for touch, the pen for pen.
fn refresh_conn_permissions(conn: &Conn) {
    let overrides = conn.lock().input_overrides;
    let settings = overrides.resolve(&input_config::defaults());
    if let Ok(mut current) = conn.input.lock() {
        *current = settings;
    }
    crate::pointer_inject::set_source_permissions(conn.source, settings.allows_touch(), settings.allows_pen());
    if !settings.allows_keyboard() {
        crate::input_inject::release_source_because(conn.source, "keyboard input was switched off for the device");
    }
    if !settings.allows_mouse() {
        crate::mouse_inject::release_source(conn.source);
    }
}

/// Sends `HostInfo` (this PC's id, name and app version) to a device that said it
/// understands it. Every link goes through here, whatever the route.
fn send_host_info(conn: &Conn) {
    if conn.lock().peer_flags & crate::protocol::device::DEVICE_FLAG_HOST_INFO == 0 {
        return;
    }
    let identity = crate::host_identity::current();
    // With the PC's keyboard layout and OS, so the device can show the same layout.
    let keyboard = crate::host_keyboard::current();
    let packet = crate::protocol::device::build_host_info_packet_with(
        &identity.id_bytes(),
        &identity.name,
        env!("CARGO_PKG_VERSION"),
        Some(&keyboard),
    );
    if conn.send(&packet).is_ok() {
        event_log::info(Some(&conn.id), "link.hostInfo", "Sent this PC's name to the device.");
    }
}

/// Sends `HostInfo` again to every connected device that understands it. Call after the
/// host name changed.
pub fn resend_host_info() {
    for conn in all_conns() {
        if is_device_connected(&conn.id) {
            send_host_info(&conn);
        }
    }
}

/// Applies the host defaults again to every device. Call after `input_config`'s defaults
/// changed.
pub fn refresh_permissions() {
    session_state::update_input_permissions(input_config::defaults().permissions());
    for conn in all_conns() {
        refresh_conn_permissions(&conn);
    }
    notify_changed();
}

/// Sets the four host-wide input switches, in memory only, and applies them to every device.
/// For the command line tools; the app saves its defaults through `input_config`.
pub fn apply_input_permissions(permissions: InputPermissions) {
    input_config::set_defaults_unsaved(InputSettings {
        enable_input: permissions.enable_input,
        keyboard: permissions.keyboard,
        touch: permissions.touch,
        pen: permissions.pen,
        ..input_config::defaults()
    });
    refresh_permissions();
}

/// Sets a device's own input settings. Works whether or not it is connected.
pub fn set_device_input(id: &str, overrides: InputOverrides) {
    let conn = conn_or_create(id);
    conn.lock().input_overrides = overrides;
    refresh_conn_permissions(&conn);
    notify_changed();
}

/// Sets whether a device shares the common profile or has the host keep one for it alone.
/// A transfer in progress is dropped; the next exchange uses the other store.
pub fn set_sync_mode(id: &str, mode: SyncMode) {
    let conn = conn_or_create(id);
    {
        let mut state = conn.lock();
        if state.sync_mode != mode {
            state.sync_mode = mode;
            let enabled = state.sync.is_enabled();
            state.sync = SyncSession::new(enabled);
        }
    }
    notify_changed();
}

/// Sets the display a device's touch and pen map onto. Pointers it has down are lifted, since
/// they would otherwise jump to the other display.
pub fn set_device_target_display(id: &str, target_display: Option<String>) {
    let conn = conn_or_create(id);
    let changed = {
        let mut target = conn.target_display.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let changed = *target != target_display;
        *target = target_display;
        changed
    };
    if changed {
        crate::pointer_inject::release_source(conn.source);
        notify_changed();
    }
}

/// Switches profile sync with a device on or off.
pub fn set_sync_enabled(id: &str, enabled: bool) {
    let conn = conn_or_create(id);
    conn.lock().sync.set_enabled(enabled);
    notify_changed();
}

/// Changes whether a device is redialed forever (auto-connect). Turning it off while the host
/// is still waiting for the device stops the waiting.
pub fn set_keep_trying(id: &str, keep_trying: bool) {
    let Some(conn) = conn_of(id) else {
        return;
    };
    let give_up = {
        let mut state = conn.lock();
        state.keep_trying = keep_trying;
        !keep_trying && state.state == LinkState::Waiting && state.link.is_none()
    };
    if give_up {
        let _ = disconnect_device(id);
    }
}

// ---------------------------------------------------------------------------------------------
// Connecting
// ---------------------------------------------------------------------------------------------

struct DialError {
    reason: String,
    code: &'static str,
    /// The intent changed while dialing; nobody should act on this failure.
    cancelled: bool,
    /// Dialing again cannot help, so not even an auto-connect device is retried.
    fatal: bool,
}

impl DialError {
    fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            code: REASON_UNREACHABLE,
            cancelled: false,
            fatal: false,
        }
    }

    fn turned_away(over_usb: bool, reason: String) -> Self {
        Self {
            reason,
            code: if over_usb { REASON_NOT_LISTENING } else { REASON_REJECTED },
            cancelled: false,
            fatal: false,
        }
    }

    fn cancelled() -> Self {
        Self {
            reason: "Cancelled".to_string(),
            code: REASON_UNREACHABLE,
            cancelled: true,
            fatal: false,
        }
    }

    /// The USB transport could not make a route to the device.
    fn no_usb_route(error: usb_transport::UsbRouteError) -> Self {
        Self {
            reason: error.message,
            code: error.code,
            cancelled: false,
            fatal: error.fatal,
        }
    }
}

fn open_socket(host: &str, port: u16, timeout: Duration) -> Result<TcpStream, String> {
    let addrs = format!("{host}:{port}")
        .to_socket_addrs()
        .map_err(|err| format!("Could not resolve {host}: {err}"))?;
    let mut last_error = "No address resolved".to_string();
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => return Ok(stream),
            Err(err) => last_error = err.to_string(),
        }
    }
    Err(last_error)
}

/// The host's `Capabilities` packet, including the feature flags for device info and sync.
pub fn host_capabilities_packet() -> Vec<u8> {
    build_capabilities_packet(CapabilitiesPacket {
        codec_mask: crate::codec::host_codec_mask(),
        flags: HOST_CAP_FLAGS,
    })
}

/// Dials the device once. On success the link is up, its reader and writer run, and the host
/// capabilities (and the session configuration, after a reconnect) are on their way.
fn dial_once(conn: &Arc<Conn>, epoch: u64) -> Result<(), DialError> {
    let usb_serial = match &conn.lock().endpoint {
        Some(Endpoint::Usb { serial, .. }) => Some(serial.clone()),
        _ => None,
    };
    let mode = conn.usb_mode();
    // A mode the owner chose that cannot work now is final ("mode unavailable").
    if let (Some(serial), false) = (usb_serial.as_ref(), mode == UsbMode::Auto) {
        usb_transport::check_explicit(mode, serial.as_deref()).map_err(DialError::no_usb_route)?;
    }
    let Some(usb_serial) = usb_serial.filter(|_| mode == UsbMode::Auto) else {
        return dial_via(conn, epoch, mode);
    };
    // Automatic: the best available mode first, the next one when it does not connect.
    usb_transport::connect_auto(
        &conn.id,
        usb_serial.as_deref(),
        |mode| dial_via(conn, epoch, mode),
        |error: &DialError| error.cancelled,
        |error: &DialError| error.reason.clone(),
        DialError::no_usb_route,
    )
    .map(|_| ())
}

/// `dial_once` with the USB mode a USB endpoint goes through (a concrete mode, not `Auto`).
fn dial_via(conn: &Arc<Conn>, epoch: u64, usb_mode: UsbMode) -> Result<(), DialError> {
    let endpoint = conn
        .lock()
        .endpoint
        .clone()
        .ok_or_else(|| DialError::new("No address is known for this device."))?;

    let (host, port, over_usb) = match &endpoint {
        Endpoint::Tcp { host, port } => (host.clone(), *port, false),
        Endpoint::Usb { serial, device_port } => {
            // The device's USB transport sets up the cable side and says where to dial. This
            // is the one place the connection manager touches USB: a second transport (the
            // accessory mode) plugs in behind `usb_transport::transport_for`.
            let transport = usb_transport::transport_for(usb_mode);
            let route = transport
                .open(&conn.id, serial.as_deref(), *device_port)
                .map_err(DialError::no_usb_route)?;
            if serial.as_deref() != Some(route.serial.as_str()) {
                // Remember which device "the only attached one" turned out to be.
                let mut state = conn.lock();
                if conn.epoch() == epoch {
                    state.endpoint = Some(Endpoint::Usb {
                        serial: Some(route.serial.clone()),
                        device_port: *device_port,
                    });
                }
                drop(state);
                crate::devices::on_usb_serial(&conn.id, &route.serial);
            }
            (route.local_addr.ip().to_string(), route.local_addr.port(), true)
        }
    };
    if conn.epoch() != epoch {
        return Err(DialError::cancelled());
    }

    let timeout = if over_usb { LOCAL_CONNECT_TIMEOUT } else { TCP_CONNECT_TIMEOUT };
    let mut stream = open_socket(&host, port, timeout).map_err(|err| {
        DialError::new(if over_usb {
            format!("Could not reach the USB route on {host}:{port}: {err}")
        } else {
            format!("Could not connect to {host}:{port}: {err}")
        })
    })?;
    let io_error = |err: std::io::Error| DialError::new(err.to_string());
    stream.set_nodelay(true).map_err(io_error)?;
    stream.set_write_timeout(Some(WRITE_TIMEOUT)).map_err(io_error)?;
    let handshake = build_host_handshake(4).map_err(|err| DialError::new(err.to_string()))?;
    stream.write_all(&handshake).map_err(io_error)?;
    let reader_stream = stream.try_clone().map_err(io_error)?;
    let writer_stream = stream.try_clone().map_err(io_error)?;

    let link_id = manager().next_link.fetch_add(1, Ordering::SeqCst);
    let (tx, rx) = sync_channel::<Outbound>(OUTBOUND_QUEUE);
    let (previous, session_packets) = {
        let mut state = conn.lock();
        if conn.epoch() != epoch {
            let _ = stream.shutdown(Shutdown::Both);
            return Err(DialError::cancelled());
        }
        let previous = state.link.replace(Link {
            id: link_id,
            stream,
            tx: tx.clone(),
            settling: true,
            name_pushes: 0,
        });
        state.peer_codec_mask = None;
        state.peer_flags = 0;
        state.peer_refresh_hz = None;
        state.frame_done = None;
        state.frame_acks = (0, 0);
        state.device_info = None;
        state.display_caps = None;
        let sync_enabled = state.sync.is_enabled();
        state.sync = SyncSession::new(sync_enabled);
        (previous, state.session_packets.clone())
    };
    if let Some(previous) = previous {
        // Dialed again while a link was up: stop the old reader so it cannot keep injecting.
        let _ = previous.stream.shutdown(Shutdown::Both);
        conn.release_inputs_because("the device was connected again");
    }
    conn.queue_depth.store(0, Ordering::Relaxed);
    conn.link_bytes.store(0, Ordering::SeqCst);
    conn.connected.store(true, Ordering::SeqCst);
    refresh_conn_permissions(conn);

    // The first packets go into the queue before the threads start, so they lead the stream.
    let _ = conn.send_on(&tx, &host_capabilities_packet(), None);
    if let Some((_, configure)) = &session_packets {
        let _ = conn.send_on(&tx, configure, None);
    }
    drop(tx);
    start_writer(conn.clone(), writer_stream, rx);
    start_reader(conn.clone(), reader_stream, link_id);

    // Watch the new link for a moment: an admitted host hears from the tablet at once, and a
    // refused one (no session screen over USB, or a PC the tablet does not allow) is closed
    // at once. A tablet that stays silent and open is taken as connected when the time is up.
    let deadline = Instant::now() + SETTLE_TIME;
    while Instant::now() < deadline && conn.link_bytes.load(Ordering::SeqCst) == 0 {
        if conn.epoch() != epoch {
            return Err(DialError::cancelled());
        }
        if !link_is_current(conn, link_id) {
            return Err(silent_close_error(conn, &endpoint));
        }
        thread::sleep(Duration::from_millis(10));
    }

    {
        let mut state = conn.lock();
        match state.link.as_mut() {
            Some(link) if link.id == link_id => link.settling = false,
            // Closed between the last check and now; the reader has cleaned up.
            _ if conn.link_bytes.load(Ordering::SeqCst) == 0 => {
                return Err(silent_close_error(conn, &endpoint))
            }
            _ => return Err(DialError::new("The device closed the connection.")),
        }
        if conn.epoch() != epoch {
            return Err(DialError::cancelled());
        }
        state.state = LinkState::Connected;
        state.reason = None;
        state.reason_code = None;
        state.connected_since_ms = Some(now_ms());
    }
    // Errors shown to the user are the ones of the current connections.
    crate::input_inject::clear_last_error();
    crate::pointer_inject::clear_last_error();
    if session_packets.is_some() {
        set_lifecycle_if_active(conn, SessionLifecycle::Configured);
    }
    event_log::info(
        Some(&conn.id),
        "link.connected",
        match &endpoint {
            Endpoint::Tcp { host, port } => format!("Connected over Wi-Fi or Ethernet to {host}:{port}"),
            Endpoint::Usb { serial, device_port } => format!(
                "Connected over USB ({}) to {} port {device_port}",
                usb_mode.as_str(),
                serial.as_deref().unwrap_or("the only attached device")
            ),
        },
    );
    crate::devices::on_connected(&conn.id);
    notify_changed();
    resume_stream_if_suspended(conn);
    Ok(())
}

/// The error for a link the tablet closed before saying anything.
fn silent_close_error(conn: &Conn, endpoint: &Endpoint) -> DialError {
    match endpoint {
        Endpoint::Usb { serial, device_port } => {
            let serial = adb_bridge::forward_of(&conn.id)
                .map(|forward| forward.serial)
                .or_else(|| serial.clone());
            DialError::turned_away(true, rejected_message(true, serial.as_deref(), *device_port))
        }
        Endpoint::Tcp { port, .. } => {
            DialError::turned_away(false, rejected_message(false, None, *port))
        }
    }
}

/// After an automatic reconnect of the active device, brings back the stream that was running
/// when its link dropped, so the picture returns without the user starting it again.
fn resume_stream_if_suspended(conn: &Arc<Conn>) {
    if !is_active(conn) {
        return;
    }
    let conn = conn.clone();
    // Starting a stream opens the capturer and encoder; keep that off the dialing thread.
    thread::spawn(move || {
        if !is_active(&conn) || !conn.is_connected() {
            return;
        }
        match crate::stream_loop::resume_after_reconnect() {
            Some(Ok(_)) => set_lifecycle_if_active(&conn, SessionLifecycle::Streaming),
            Some(Err(_)) => set_lifecycle_if_active(&conn, SessionLifecycle::Error),
            None => {}
        }
        notify_changed();
    });
}

fn link_is_current(conn: &Conn, link_id: u64) -> bool {
    conn.lock().link.as_ref().is_some_and(|link| link.id == link_id)
}

/// Starts a new intent for the device: cancels earlier dial loops and drops a live link.
fn begin_connect(id: &str, endpoint: Endpoint, options: ConnectOptions) -> (Arc<Conn>, u64) {
    begin_connect_with(id, endpoint, options, false)
}

/// `begin_connect`, optionally keeping the session configuration although the endpoint
/// changes: the same tablet reached another way (`switch_route`).
fn begin_connect_with(
    id: &str,
    endpoint: Endpoint,
    options: ConnectOptions,
    keep_session: bool,
) -> (Arc<Conn>, u64) {
    let conn = conn_or_create(id);
    let epoch = conn.epoch.fetch_add(1, Ordering::SeqCst) + 1;
    if matches!(endpoint, Endpoint::Tcp { .. }) {
        // Leaving the cable: whatever the USB transport still holds for this device goes.
        usb_transport::close_all_for(id);
    }
    let previous = {
        let mut state = conn.lock();
        let previous = state.link.take();
        if state.endpoint.as_ref() != Some(&endpoint) && !keep_session {
            state.session_packets = None;
        }
        state.endpoint = Some(endpoint);
        state.desired = true;
        state.keep_trying = options.keep_trying;
        state.retrying = false;
        state.input_overrides = options.input;
        state.sync_mode = options.sync_mode;
        state.sync.set_enabled(options.sync_enabled);
        state.state = LinkState::Connecting;
        state.reason = None;
        state.reason_code = None;
        state.reconnects = 0;
        state.connected_since_ms = None;
        previous
    };
    conn.connected.store(false, Ordering::SeqCst);
    if let Some(previous) = previous {
        let _ = previous.stream.shutdown(Shutdown::Both);
        conn.release_inputs_because("the device is being connected again");
    }
    if let Ok(mut target) = conn.target_display.lock() {
        *target = options.target_display;
    }
    conn.reset_counters();
    set_lifecycle_if_active(&conn, SessionLifecycle::Connecting);
    notify_changed();
    (conn, epoch)
}

/// Connects a device and waits for the outcome of the first attempt.
///
/// With `keep_trying` a failed attempt leaves the device `Waiting` and the host keeps dialing
/// in the background; the error of the first attempt is still returned. Without it the device
/// ends in `Error`.
pub fn connect_endpoint(id: &str, endpoint: Endpoint, options: ConnectOptions) -> Result<(), String> {
    let (conn, epoch) = begin_connect(id, endpoint, options);
    match dial_once(&conn, epoch) {
        Ok(()) => Ok(()),
        Err(error) => {
            if !error.cancelled {
                after_failed_dial(&conn, epoch, &error);
            }
            Err(error.reason)
        }
    }
}

/// Connects a device without waiting: it is `Connecting` at once and the dialing, with
/// retries, happens on a background thread. Used for auto-connect at startup.
pub fn connect_in_background(id: &str, endpoint: Endpoint, options: ConnectOptions) {
    let (conn, epoch) = begin_connect(id, endpoint, options);
    conn.lock().retrying = true;
    thread::spawn(move || retry_loop(conn, epoch, false));
}

/// Moves a device to another way of reaching the same tablet (USB to Wi-Fi when the cable is
/// unplugged, or back) without waiting. The session configuration is kept and sent again on
/// the new link, and a stream that was running comes back by itself, exactly as after a
/// reconnect. The earlier link, if one is still up, is dropped.
pub fn switch_route(id: &str, endpoint: Endpoint, options: ConnectOptions) {
    if let Some(conn) = conn_of(id) {
        if conn.is_connected() && is_active(&conn) {
            // The link is about to be replaced under a running stream: park the stream so
            // `resume_stream_if_suspended` restarts it on the new link.
            crate::stream_loop::suspend_for_reconnect();
            session_state::reset_stats();
        }
    }
    let (conn, epoch) = begin_connect_with(id, endpoint, options, true);
    conn.lock().retrying = true;
    thread::spawn(move || retry_loop(conn, epoch, false));
}

/// Sets which USB transport a USB endpoint of this device goes through. Takes effect at the
/// next dial; a live link stays as it is.
pub fn set_device_usb_mode(id: &str, mode: UsbMode) {
    let conn = conn_or_create(id);
    let changed = {
        let mut current = conn.usb_mode.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let changed = *current != mode;
        *current = mode;
        changed
    };
    if changed {
        notify_changed();
    }
}

/// Whether the user wants this device connected right now: it is connected, being dialed, or
/// waited for.
pub fn is_device_wanted(id: &str) -> bool {
    conn_of(id).is_some_and(|conn| {
        matches!(
            conn.lock().state,
            LinkState::Connected | LinkState::Connecting | LinkState::Waiting
        )
    })
}

/// Decides what follows the failed first dial: keep waiting for the device (auto-connect),
/// or give up.
fn after_failed_dial(conn: &Arc<Conn>, epoch: u64, error: &DialError) {
    let (gave_up, spawn) = {
        let mut state = conn.lock();
        if conn.epoch() != epoch {
            return;
        }
        if state.reason.as_deref() != Some(error.reason.as_str()) {
            // A device the host keeps dialing fails the same way every few seconds: log it once.
            event_log::record(
                if state.keep_trying && !error.fatal { event_log::Severity::Warning } else { event_log::Severity::Error },
                Some(&conn.id),
                &format!("link.failed.{}", error.code),
                format!("Connecting failed: {}", error.reason),
            );
        }
        state.reason = Some(error.reason.clone());
        state.reason_code = Some(error.code);
        if state.desired && state.keep_trying && !error.fatal {
            state.state = LinkState::Waiting;
            let spawn = !state.retrying;
            state.retrying = true;
            (false, spawn)
        } else {
            state.state = LinkState::Error;
            state.desired = false;
            state.retrying = false;
            (true, false)
        }
    };
    if gave_up {
        usb_transport::close_all_for(&conn.id);
        set_lifecycle_if_active(conn, SessionLifecycle::Error);
    } else if spawn {
        let conn = conn.clone();
        thread::spawn(move || retry_loop(conn, epoch, true));
    }
    notify_changed();
}

/// Dials until the device answers, the user changes their mind, or the attempts run out.
/// `wait_first` sleeps before the first attempt (after a failure) instead of dialing at once.
fn retry_loop(conn: Arc<Conn>, epoch: u64, wait_first: bool) {
    let mut attempt = 0u32;
    let mut wait = wait_first;
    loop {
        if wait {
            let deadline = Instant::now() + backoff_delay(attempt.saturating_sub(1));
            while Instant::now() < deadline {
                if conn.epoch() != epoch {
                    return;
                }
                thread::sleep(Duration::from_millis(if cfg!(test) { 5 } else { 100 }));
            }
        }
        wait = true;
        {
            let state = conn.lock();
            if conn.epoch() != epoch || !state.desired {
                return;
            }
        }
        match dial_once(&conn, epoch) {
            Ok(()) => {
                let mut state = conn.lock();
                if conn.epoch() == epoch {
                    state.retrying = false;
                }
                return;
            }
            Err(error) if error.cancelled => return,
            Err(error) => {
                attempt += 1;
                let (give_up, changed) = {
                    let mut state = conn.lock();
                    if conn.epoch() != epoch {
                        return;
                    }
                    // A PC the tablet turned away is not dialed again and again on its own:
                    // every attempt may put an approval prompt on the tablet's screen.
                    let give_up = error.fatal
                        || (!state.keep_trying
                            && (attempt >= RECONNECT_ATTEMPTS || error.code == REASON_REJECTED));
                    let changed = state.reason.as_deref() != Some(error.reason.as_str())
                        || state.state != LinkState::Waiting;
                    state.reason = Some(error.reason.clone());
                    state.reason_code = Some(error.code);
                    if give_up {
                        state.state = LinkState::Error;
                        state.desired = false;
                        state.retrying = false;
                    } else {
                        state.state = LinkState::Waiting;
                    }
                    (give_up, changed)
                };
                if give_up {
                    usb_transport::close_all_for(&conn.id);
                    set_lifecycle_if_active(&conn, SessionLifecycle::Error);
                    notify_changed();
                    return;
                }
                if changed {
                    notify_changed();
                }
            }
        }
    }
}

/// Disconnects a device and stops any attempt to reach it. Everything it held on the host is
/// released and its adb forward is removed.
pub fn disconnect_device(id: &str) -> Result<(), String> {
    let Some(conn) = conn_of(id) else {
        return Ok(());
    };
    conn.epoch.fetch_add(1, Ordering::SeqCst);
    let link = {
        let mut state = conn.lock();
        state.desired = false;
        state.retrying = false;
        state.state = LinkState::Offline;
        state.reason = None;
        state.reason_code = None;
        state.session_packets = None;
        state.connected_since_ms = None;
        state.link.take()
    };
    conn.connected.store(false, Ordering::SeqCst);
    let was_connected = link.is_some();
    if let Some(link) = link {
        // The reader thread owns a clone; shut the socket down so it stops delivering input.
        let _ = link.stream.shutdown(Shutdown::Both);
    }
    conn.release_inputs_because("the device was disconnected");
    if is_active(&conn) {
        crate::stream_loop::stop_streaming();
        session_state::reset_stats();
        session_state::update_lifecycle(SessionLifecycle::Idle);
    }
    usb_transport::close_all_for(id);
    if was_connected {
        crate::devices::on_disconnected(id);
    }
    notify_changed();
    Ok(())
}

/// Disconnects every device. Called when the host exits.
pub fn disconnect_all() {
    for conn in all_conns() {
        let _ = disconnect_device(&conn.id);
    }
    adb_bridge::close_all_forwards();
}

/// Disconnects a device and forgets its connection state.
pub fn forget_device(id: &str) {
    let _ = disconnect_device(id);
    if let Some(conn) = conn_of(id) {
        crate::pointer_inject::set_source_permissions(conn.source, true, true);
    }
    if let Ok(mut conns) = manager().conns.lock() {
        conns.remove(id);
    }
    if active_device().as_deref() == Some(id) {
        set_active_device(None);
    }
    notify_changed();
}

// ---------------------------------------------------------------------------------------------
// Link threads
// ---------------------------------------------------------------------------------------------

fn start_writer(conn: Arc<Conn>, mut stream: TcpStream, rx: Receiver<Outbound>) {
    let _ = thread::Builder::new()
        .name(format!("link-write-{}", conn.id))
        .spawn(move || {
            // Ends when the link is dropped (every sender gone) or the socket fails.
            for outbound in rx {
                conn.queue_depth.fetch_sub(1, Ordering::Relaxed);
                let written = stream.write_all(&outbound.bytes).is_ok();
                if let Some(waiter) = outbound.written {
                    let _ = waiter.send(written);
                }
                if !written {
                    // The reader notices the shutdown and cleans the link up. Packets still
                    // queued are dropped with the channel, which wakes their waiting senders.
                    let _ = stream.shutdown(Shutdown::Both);
                    break;
                }
                conn.bytes_out.fetch_add(outbound.bytes.len() as u64, Ordering::Relaxed);
                conn.packets_out.fetch_add(1, Ordering::Relaxed);
            }
        });
}

/// Splits the byte stream into stream chunks and those into packets.
#[derive(Default)]
struct Deframer {
    pending: Vec<u8>,
    streams: [Vec<u8>; 2],
}

impl Deframer {
    /// Feeds received bytes and returns the complete packets, or `Err` when the peer sent a
    /// packet length no client would.
    fn feed(&mut self, bytes: &[u8]) -> Result<Vec<Vec<u8>>, String> {
        self.pending.extend_from_slice(bytes);
        let mut packets = Vec::new();
        let mut offset = 0;
        while self.pending.len() - offset >= 3 {
            let stream_id = self.pending[offset] as usize;
            let chunk_len =
                u16::from_le_bytes([self.pending[offset + 1], self.pending[offset + 2]]) as usize;
            if self.pending.len() - offset < 3 + chunk_len {
                break;
            }
            let index = stream_id.min(self.streams.len() - 1);
            let chunk = &self.pending[offset + 3..offset + 3 + chunk_len];
            self.streams[index].extend_from_slice(chunk);
            offset += 3 + chunk_len;

            let buffer = &mut self.streams[index];
            let mut consumed = 0;
            while buffer.len() - consumed >= 4 {
                let packet_len = u32::from_le_bytes([
                    buffer[consumed],
                    buffer[consumed + 1],
                    buffer[consumed + 2],
                    buffer[consumed + 3],
                ]) as usize;
                if packet_len > MAX_INBOUND_PACKET {
                    return Err(format!("The device sent a {packet_len} byte packet."));
                }
                if buffer.len() - consumed < 4 + packet_len {
                    break;
                }
                packets.push(buffer[consumed + 4..consumed + 4 + packet_len].to_vec());
                consumed += 4 + packet_len;
            }
            buffer.drain(..consumed);
        }
        self.pending.drain(..offset);
        Ok(packets)
    }
}

fn start_reader(conn: Arc<Conn>, mut stream: TcpStream, link_id: u64) {
    let _ = thread::Builder::new()
        .name(format!("link-read-{}", conn.id))
        .spawn(move || {
            let mut deframer = Deframer::default();
            let mut buffer = [0u8; 16 * 1024];
            'read: loop {
                let read = match stream.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => read,
                };
                conn.bytes_in.fetch_add(read as u64, Ordering::Relaxed);
                conn.link_bytes.fetch_add(read as u64, Ordering::SeqCst);
                let packets = match deframer.feed(&buffer[..read]) {
                    Ok(packets) => packets,
                    Err(_) => break,
                };
                for payload in packets {
                    conn.packets_in.fetch_add(1, Ordering::Relaxed);
                    if let Ok(packet) = parse_client_packet(&payload) {
                        if !link_is_current(&conn, link_id) {
                            break 'read;
                        }
                        if let Some(refresh_hz) = capabilities_refresh_hz(&payload) {
                            conn.lock().peer_refresh_hz = Some(refresh_hz);
                            crate::devices::on_refresh_rate(&conn.id, refresh_hz);
                        }
                        handle_packet(&conn, packet);
                    }
                }
            }
            let _ = stream.shutdown(Shutdown::Both);
            on_link_closed(&conn, link_id);
        });
}

/// The display refresh rate a client may append to its `Capabilities` (a `u16` after the two
/// `u32` fields). `None` for other packets, older clients and a rate of 0.
fn capabilities_refresh_hz(payload: &[u8]) -> Option<u16> {
    if payload.first() != Some(&17) || payload.len() < 11 {
        return None;
    }
    Some(u16::from_le_bytes([payload[9], payload[10]])).filter(|hz| *hz > 0)
}

/// Cleans up after a link ended on its own, and starts reconnecting when the user still wants
/// the device connected.
fn on_link_closed(conn: &Arc<Conn>, link_id: u64) {
    let epoch = conn.epoch();
    let silent = conn.link_bytes.load(Ordering::SeqCst) == 0;
    let (settling, reconnect) = {
        let mut state = conn.lock();
        match state.link.as_ref() {
            Some(link) if link.id == link_id => {}
            // Disconnected or replaced by a newer link, which did the cleanup.
            _ => return,
        }
        let settling = state.link.take().is_some_and(|link| link.settling);
        conn.connected.store(false, Ordering::SeqCst);
        state.connected_since_ms = None;
        // A tablet that never said a word turned this PC away (it may have asked its user
        // first). Dialing again on our own would only repeat that, unless auto-connect is on.
        let turned_away = silent && !settling;
        let reconnect = !settling && state.desired && (state.keep_trying || !turned_away);
        if turned_away {
            let error = match state.endpoint.clone() {
                Some(endpoint) => silent_close_error(conn, &endpoint),
                None => DialError::turned_away(false, rejected_message(false, None, 0)),
            };
            state.reason = Some(error.reason);
            state.reason_code = Some(error.code);
            if reconnect {
                state.state = LinkState::Waiting;
            } else {
                state.state = LinkState::Error;
                state.desired = false;
            }
        } else if !settling {
            if reconnect {
                state.state = LinkState::Waiting;
                state.reason = Some("The connection was lost. Reconnecting...".to_string());
                state.reason_code = Some(REASON_LOST);
                state.reconnects += 1;
            } else {
                state.state = LinkState::Offline;
                state.reason = None;
                state.reason_code = None;
            }
        }
        (settling, reconnect)
    };
    // Release anything the device still held so no key, finger or pen stays stuck on the host.
    conn.release_inputs_because("the link to the device closed");
    if !settling {
        let (reason, code) = {
            let state = conn.lock();
            (state.reason.clone(), state.reason_code)
        };
        event_log::record(
            if code.is_some() { event_log::Severity::Warning } else { event_log::Severity::Info },
            Some(&conn.id),
            &format!("link.closed.{}", code.unwrap_or("closed")),
            match reason {
                Some(reason) => format!("The link closed: {reason}"),
                None => "The link closed.".to_string(),
            },
        );
    }
    if settling {
        // The dial that made this link is still watching it and reports the failure.
        return;
    }
    if is_active(conn) {
        if reconnect {
            // Remembered, so the stream comes back by itself once the link is up again.
            crate::stream_loop::suspend_for_reconnect();
        } else {
            crate::stream_loop::stop_streaming();
        }
        session_state::reset_stats();
    }
    crate::devices::on_disconnected(&conn.id);
    if reconnect {
        set_lifecycle_if_active(conn, SessionLifecycle::Connecting);
        let spawn = {
            let mut state = conn.lock();
            let spawn = conn.epoch() == epoch && !state.retrying;
            if spawn {
                state.retrying = true;
            }
            spawn
        };
        if spawn {
            let conn = conn.clone();
            thread::spawn(move || retry_loop(conn, epoch, true));
        }
    } else {
        usb_transport::close_all_for(&conn.id);
        let gave_up = conn.lock().state == LinkState::Error;
        set_lifecycle_if_active(
            conn,
            if gave_up { SessionLifecycle::Error } else { SessionLifecycle::Idle },
        );
    }
    notify_changed();
}

/// The screen size a device reported: the size in use from `DisplayCaps`, else the screen
/// size from `DeviceInfo`.
fn reported_view(state: &ConnState) -> Option<(u32, u32)> {
    state
        .display_caps
        .as_ref()
        .map(|caps| (caps.current_width as u32, caps.current_height as u32))
        .filter(|(width, height)| *width > 0 && *height > 0)
        .or_else(|| {
            state
                .device_info
                .as_ref()
                .map(|info| (info.screen_width as u32, info.screen_height as u32))
                .filter(|(width, height)| *width > 0 && *height > 0)
        })
}

/// Where this device's touch and pen positions land right now: the display its picture comes
/// from, and the picture's place on its screen.
fn pointer_mapping_of(conn: &Conn) -> crate::pointer_map::Resolved {
    let (view, picture_relative) = {
        let state = conn.lock();
        (reported_view(&state), state.peer_flags & crate::protocol::device::DEVICE_FLAG_PICTURE_RECT != 0)
    };
    let target = conn.target_display();
    crate::pointer_map::resolve(&conn.id, target.as_deref(), is_active(conn), view, picture_relative)
}

/// The "Pointer mapping" diagnostics of a connected device.
pub fn pointer_mapping_view(id: &str) -> Option<crate::pointer_map::PointerMappingView> {
    let conn = conn_of(id)?;
    let has_video = is_active(&conn) && conn.lock().session_packets.is_some();
    Some(crate::pointer_map::view_of(&pointer_mapping_of(&conn), Some(conn.source), has_video))
}

fn note_input(conn: &Conn, counter: &AtomicU64, counts: &KindAtomics) {
    counter.fetch_add(1, Ordering::Relaxed);
    counts.received.fetch_add(1, Ordering::Relaxed);
    conn.last_input_ms.store(now_ms(), Ordering::Relaxed);
}

/// Counts what became of an input packet and logs the first one ignored for each reason and
/// every new failure, so the log says why input does nothing without one line per packet.
fn note_outcome(conn: &Conn, kind: &str, counts: &KindAtomics, outcome: Result<Injection, String>) {
    if let Some(reason) = counts.count(&outcome) {
        let why = match reason {
            IgnoreReason::DryRun => "input injection is switched off for this run",
            IgnoreReason::NotAllowed => "that input is not allowed for this device",
            IgnoreReason::PalmRejection => "the device's pen is in range (palm rejection)",
            IgnoreReason::PenInUse => "another device's pen is in use",
            IgnoreReason::OutsidePicture => "it is in a bar beside the picture on the device, not on the picture",
        };
        event_log::info(
            Some(&conn.id),
            &format!("input.ignored.{kind}.{}", reason.code()),
            format!("Ignoring {kind} input: {why}. Later packets ignored for this reason are counted, not logged."),
        );
    }
    if let Err(error) = outcome {
        let mut last = conn.input_error.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if last.as_deref() != Some(error.as_str()) {
            event_log::error(
                Some(&conn.id),
                &format!("input.failed.{kind}"),
                format!("Injecting {kind} input failed: {error}"),
            );
            *last = Some(error);
        }
    }
}

fn handle_packet(conn: &Arc<Conn>, packet: ClientPacket) {
    match packet {
        ClientPacket::Capabilities(caps) => {
            {
                let mut state = conn.lock();
                state.peer_codec_mask = Some(caps.codec_mask);
                state.peer_flags = caps.flags;
            }
            event_log::info(
                Some(&conn.id),
                "link.capabilities",
                format!("Device capabilities: codec mask 0x{:x}, flags 0x{:x}", caps.codec_mask, caps.flags),
            );
            // The device's Capabilities answer the host's own, so this is the first moment
            // the host knows whether the device takes HostInfo.
            send_host_info(conn);
            notify_changed();
        }
        ClientPacket::FrameDone(frame) => {
            conn.note_frame_acked();
            {
                let mut state = conn.lock();
                state.frame_done = Some(frame.encoder_id);
                state.frame_acks = if state.frame_acks.0 == frame.encoder_id {
                    (frame.encoder_id, state.frame_acks.1.saturating_add(1))
                } else {
                    (frame.encoder_id, 1)
                };
            }
            // Counted last, so whoever sees the count also sees the acknowledgement.
            conn.frames_acked.fetch_add(1, Ordering::Relaxed);
        }
        ClientPacket::Command(command) => {
            if command.command_id == crate::protocol::packets::COMMAND_REQUEST_KEYFRAME {
                let count = conn.keyframe_requests.fetch_add(1, Ordering::Relaxed) + 1;
                if count == 1 || count % 20 == 0 {
                    event_log::info(
                        Some(&conn.id),
                        "stream.keyframeRequest",
                        format!("The device asked for a keyframe ({count} so far)."),
                    );
                }
            }
            // Stream commands (such as "send a keyframe now") concern the device being
            // streamed to, which is the active one while there is a single stream.
            if is_active(conn) {
                crate::stream_loop::handle_client_command(command.command_id);
            }
        }
        ClientPacket::Keyboard(key) if key.keep_alive => {
            // "Still held": nothing is injected; the key watchdog learns the key is meant down.
            conn.last_input_ms.store(now_ms(), Ordering::Relaxed);
            crate::input_inject::refresh_key(conn.source, key.key_index);
        }
        ClientPacket::TextInput(text) => {
            note_input(conn, &conn.key_events, &conn.keyboard_counts);
            let outcome = if !conn.input_settings().allows_keyboard() {
                Ok(Injection::Ignored(IgnoreReason::NotAllowed))
            } else if !crate::input_inject::injection_enabled() {
                Ok(Injection::Ignored(IgnoreReason::DryRun))
            } else {
                crate::input_inject::inject_text(&text.text).map(|_| Injection::Applied)
            };
            note_outcome(conn, "keyboard", &conn.keyboard_counts, outcome);
        }
        ClientPacket::Keyboard(key) => {
            note_input(conn, &conn.key_events, &conn.keyboard_counts);
            if let Ok(guard) = KEYBOARD_OBSERVER.lock() {
                if let Some(observer) = guard.as_ref() {
                    observer(key.key_index, key.down);
                }
            }
            let allowed = conn.input_settings().allows_keyboard();
            // A key-up for a key this device pressed is always delivered, so revoking the
            // permission mid-press cannot leave the key stuck.
            let releases_held =
                !key.down && crate::input_inject::is_held_by(conn.source, key.key_index);
            let outcome = if !(allowed || releases_held) {
                Ok(Injection::Ignored(IgnoreReason::NotAllowed))
            } else if !crate::input_inject::injection_enabled() {
                Ok(Injection::Ignored(IgnoreReason::DryRun))
            } else {
                crate::input_inject::inject_key_from(conn.source, key.key_index, key.down)
                    .map(|()| Injection::Applied)
            };
            note_outcome(conn, "keyboard", &conn.keyboard_counts, outcome);
        }
        ClientPacket::Touch(touch) => {
            note_input(conn, &conn.touch_packets, &conn.touch_counts);
            if let Ok(guard) = TOUCH_OBSERVER.lock() {
                if let Some(observer) = guard.as_ref() {
                    observer(&touch);
                }
            }
            // The settings of the device the packet came from decide, including its own palm
            // rejection.
            let settings = conn.input_settings();
            let mapping = pointer_mapping_of(conn).mapping;
            let outcome = crate::pointer_inject::inject_touch_mapped(conn.source, &touch.points, &mapping, &settings);
            note_outcome(conn, "touch", &conn.touch_counts, outcome);
        }
        ClientPacket::Pen(pen) => {
            note_input(conn, &conn.pen_packets, &conn.pen_counts);
            if let Ok(guard) = PEN_OBSERVER.lock() {
                if let Some(observer) = guard.as_ref() {
                    observer(&pen);
                }
            }
            let settings = conn.input_settings();
            let mapping = pointer_mapping_of(conn).mapping;
            let outcome = crate::pointer_inject::inject_pen_mapped(conn.source, &pen, &mapping, &settings);
            note_outcome(conn, "pen", &conn.pen_counts, outcome);
        }
        ClientPacket::Mouse(mouse) => {
            conn.mouse_counts.received.fetch_add(1, Ordering::Relaxed);
            conn.last_input_ms.store(now_ms(), Ordering::Relaxed);
            if let Ok(guard) = MOUSE_OBSERVER.lock() {
                if let Some(observer) = guard.as_ref() {
                    observer(&mouse);
                }
            }
            // By the settings of the device the packet came from.
            let settings = conn.input_settings();
            let outcome = crate::mouse_inject::inject_mouse_with(conn.source, &mouse, &settings);
            note_outcome(conn, "mouse", &conn.mouse_counts, outcome);
        }
        ClientPacket::DeviceInfo(info) => {
            conn.lock().device_info = Some(info.clone());
            event_log::info(
                Some(&conn.id),
                "device.info",
                format!(
                    "Device identity: {} (app {}), screen {}x{} at {} Hz, capabilities 0x{:x}",
                    if info.model.is_empty() { "unknown model" } else { &info.model },
                    if info.app_version.is_empty() { "unknown" } else { &info.app_version },
                    info.screen_width,
                    info.screen_height,
                    info.refresh_hz,
                    info.capabilities
                ),
            );
            crate::devices::on_device_info(&conn.id, &info);
            notify_changed();
        }
        ClientPacket::DisplayCaps(caps) => {
            conn.lock().display_caps = Some(caps.clone());
            event_log::info(
                Some(&conn.id),
                "device.displayCaps",
                format!(
                    "Display capabilities: now {}x{} at {} Hz, up to {}x{} at {} Hz, {} decoder(s), {} mode(s)",
                    caps.current_width,
                    caps.current_height,
                    caps.current_hz,
                    caps.max_width,
                    caps.max_height,
                    caps.max_hz,
                    caps.codecs.len(),
                    caps.modes.len()
                ),
            );
            crate::devices::on_display_caps(&conn.id, &caps);
            notify_changed();
        }
        ClientPacket::ProfileOffer(header) => {
            let output = {
                let mut state = conn.lock();
                let scope = sync_scope(&conn.id, state.sync_mode);
                profile_sync::with_store_of(scope, |store| state.sync.on_offer(store, header, now_ms()))
            };
            finish_sync(conn, output);
        }
        ClientPacket::ProfileChunk(chunk) => {
            let output = {
                let mut state = conn.lock();
                let scope = sync_scope(&conn.id, state.sync_mode);
                profile_sync::with_store_of(scope, |store| {
                    state.sync.on_chunk(store, Some(&conn.id), chunk, now_ms())
                })
            };
            finish_sync(conn, output);
        }
        ClientPacket::ProfileAck(ack) => {
            let output = conn.lock().sync.on_ack(ack);
            finish_sync(conn, output);
        }
        ClientPacket::HostAction(action) => crate::macro_engine::on_host_action(&conn.id, action),
        _ => {}
    }
}

/// The profile store a device syncs with: the shared one, or the one kept under its id.
fn sync_scope(id: &str, mode: SyncMode) -> Option<&str> {
    match mode {
        SyncMode::Shared => None,
        SyncMode::Separate => Some(id),
    }
}

/// Sends what a sync step produced and passes its results on.
fn finish_sync(conn: &Arc<Conn>, output: SyncOutput) {
    let quiet = output.packets.is_empty() && !output.stored_new && output.peer_timestamp_ms.is_none();
    conn.send_all(&output.packets);
    if let Some(timestamp_ms) = output.peer_timestamp_ms {
        crate::devices::on_profile_synced(&conn.id, timestamp_ms);
    }
    if output.stored_new {
        let separate = conn.lock().sync_mode == SyncMode::Separate;
        event_log::info(
            Some(&conn.id),
            "sync.stored",
            if separate {
                "Stored this device's profile under its own id. It is not shared with other devices."
            } else {
                "Stored this device's profile as the shared profile."
            },
        );
        // A profile kept for one device alone is never handed to the others.
        if !separate {
            push_profile_to_others(&conn.id);
        }
    }
    if !quiet {
        notify_changed();
    }
}

// ---------------------------------------------------------------------------------------------
// Names and profile sync
// ---------------------------------------------------------------------------------------------

fn peer_supports(state: &ConnState, device_cap: u32) -> bool {
    state
        .device_info
        .as_ref()
        .is_some_and(|info| info.capabilities & device_cap != 0)
}

/// Sends the friendly name to the device when it is connected and accepts `SetName`. Returns
/// whether the name was sent.
pub fn send_device_name(id: &str, name: &str) -> bool {
    let Some(conn) = conn_of(id) else {
        return false;
    };
    let tx = {
        let mut state = conn.lock();
        if !peer_supports(&state, DEVICE_CAP_SET_NAME) {
            return false;
        }
        match state.link.as_mut() {
            Some(link) if link.name_pushes < MAX_NAME_PUSHES => {
                link.name_pushes += 1;
                link.tx.clone()
            }
            _ => return false,
        }
    };
    conn.send_on(&tx, &build_set_name_packet(name), None).is_ok()
}

/// Asks a connected device for its profile now and lets the usual exchange follow: the newer
/// side wins. Fails with a reason the user can read when sync cannot run.
pub fn sync_now(id: &str) -> Result<(), String> {
    let conn = conn_of(id)
        .filter(|conn| conn.is_connected())
        .ok_or_else(|| "The device is not connected.".to_string())?;
    let output = {
        let mut state = conn.lock();
        if !state.sync.is_enabled() {
            return Err("Profile sync is switched off for this device.".to_string());
        }
        if !peer_supports(&state, DEVICE_CAP_PROFILE_SYNC) {
            return Err(
                "This device's app does not support profile sync. Update UberDisplay on the \
                 device."
                    .to_string(),
            );
        }
        state.sync.request_offer()
    };
    finish_sync(&conn, output);
    Ok(())
}

/// Pushes the stored profile to every connected device except `source_id`, where it came
/// from. Devices without sync support or with sync switched off are skipped.
pub fn push_profile_to_others(source_id: &str) {
    for conn in all_conns() {
        if conn.id == source_id || !conn.is_connected() {
            continue;
        }
        let output = {
            let mut state = conn.lock();
            // A device with a profile of its own is not sent the shared one.
            if !peer_supports(&state, DEVICE_CAP_PROFILE_SYNC) || state.sync_mode == SyncMode::Separate {
                continue;
            }
            profile_sync::with_store(|store| state.sync.push(store))
        };
        finish_sync(&conn, output);
    }
}

/// Pushes the profile stored for one device (the shared one, or its own) to it now. Fails
/// with a reason the user can read when sync cannot run.
pub fn push_profile_to(id: &str) -> Result<(), String> {
    let conn = conn_of(id)
        .filter(|conn| conn.is_connected())
        .ok_or_else(|| "The device is not connected.".to_string())?;
    let output = {
        let mut state = conn.lock();
        if !state.sync.is_enabled() {
            return Err("Profile sync is switched off for this device.".to_string());
        }
        if !peer_supports(&state, DEVICE_CAP_PROFILE_SYNC) {
            return Err("This device's app does not support profile sync. Update UberDisplay on the device.".to_string());
        }
        let mode = state.sync_mode;
        profile_sync::with_store_of(sync_scope(&conn.id, mode), |store| state.sync.push(store))
    };
    finish_sync(&conn, output);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Per-device access
// ---------------------------------------------------------------------------------------------

pub fn is_device_connected(id: &str) -> bool {
    conn_of(id).is_some_and(|conn| conn.is_connected())
}

/// Queues a packet for one device, without waiting for it to be written.
pub fn send_to(id: &str, packet: &[u8]) -> Result<(), String> {
    conn_of(id)
        .ok_or_else(|| "TCP stream not connected".to_string())?
        .send(packet)
}

/// Remembers the session configuration of a device so it is sent again after a reconnect.
pub fn set_device_session(id: &str, caps_packet: Vec<u8>, configure_packet: Vec<u8>) {
    if let Some(conn) = conn_of(id) {
        conn.lock().session_packets = Some((caps_packet, configure_packet));
        notify_changed();
    }
}

/// The codec mask the device advertised on its current link, if it has.
pub fn device_codec_mask(id: &str) -> Option<u32> {
    conn_of(id).and_then(|conn| conn.lock().peer_codec_mask)
}

/// A handle for sending a video stream to one device: its outbound queue and its frame
/// acknowledgements. Cheap to clone and valid across reconnects of that device.
#[derive(Clone)]
pub struct StreamSender {
    conn: Arc<Conn>,
}

impl StreamSender {
    pub fn device_id(&self) -> &str {
        &self.conn.id
    }

    pub fn is_connected(&self) -> bool {
        self.conn.is_connected()
    }

    /// Sends one packet (for example a `Frame`) and returns when it has been handed to the
    /// device's socket, so a slow link slows the sender down. Fails when the device is not
    /// connected or the write fails.
    pub fn send_packet(&self, packet: &[u8]) -> Result<(), String> {
        self.conn.send_and_wait(packet)
    }

    /// Queues one packet without waiting for it to be written. Blocks only while the queue is
    /// full.
    pub fn queue_packet(&self, packet: &[u8]) -> Result<(), String> {
        self.conn.send(packet)
    }

    /// The encoder id of the last `FrameDone` this device sent, once.
    pub fn take_frame_done(&self) -> Option<i32> {
        self.conn.lock().frame_done.take()
    }

    /// How many `FrameDone` packets for `encoder_id` arrived from this device since the last
    /// call. Unlike `take_frame_done` this misses none when several arrive between calls.
    pub fn take_frame_acks(&self, encoder_id: i32) -> u32 {
        take_acks(&self.conn, encoder_id)
    }

    pub fn client_codec_mask(&self) -> Option<u32> {
        self.conn.lock().peer_codec_mask
    }

    /// Packets queued for the device and not yet written to its socket.
    pub fn queue_depth(&self) -> usize {
        self.conn.queue_depth.load(Ordering::Relaxed)
    }
}

/// The stream sender of a device the manager knows, connected or not.
pub fn stream_sender(id: &str) -> Option<StreamSender> {
    conn_of(id).map(|conn| StreamSender { conn })
}

fn take_acks(conn: &Conn, encoder_id: i32) -> u32 {
    let mut state = conn.lock();
    if state.frame_acks.0 != encoder_id {
        return 0;
    }
    std::mem::take(&mut state.frame_acks.1)
}

fn snapshot_of(conn: &Conn) -> ConnectionSnapshot {
    let active = is_active(conn);
    let state = conn.lock();
    let connected = state.state == LinkState::Connected;
    let last_input_ms = conn.last_input_ms.load(Ordering::Relaxed);
    ConnectionSnapshot {
        id: conn.id.clone(),
        source: conn.source,
        state: state.state,
        reason: state.reason.clone(),
        reason_code: state.reason_code,
        endpoint: state.endpoint.clone(),
        usb_mode: conn.usb_mode(),
        forward: adb_bridge::forward_of(&conn.id),
        is_active: active,
        connected_since_ms: state.connected_since_ms,
        peer_codec_mask: state.peer_codec_mask,
        peer_flags: state.peer_flags,
        peer_refresh_hz: state.peer_refresh_hz,
        device_info: state.device_info.clone(),
        effective: conn.input_settings().permissions(),
        input_settings: conn.input_settings(),
        display_caps: state.display_caps.clone(),
        pen_in_range: crate::pointer_inject::source_pen_in_range(conn.source),
        sync_mode: state.sync_mode,
        keys_held: crate::input_inject::held_count_of(conn.source),
        touch_contacts: crate::pointer_inject::touch_count_of(conn.source),
        owns_pen: crate::pointer_inject::pen_owner() == Some(conn.source),
        sync_status: state.sync.status(),
        sync_error: state.sync.last_error().map(str::to_string),
        configured: connected && state.session_packets.is_some(),
        stats: LinkStats {
            bytes_in: conn.bytes_in.load(Ordering::Relaxed),
            bytes_out: conn.bytes_out.load(Ordering::Relaxed),
            packets_in: conn.packets_in.load(Ordering::Relaxed),
            packets_out: conn.packets_out.load(Ordering::Relaxed),
            frames_acked: conn.frames_acked.load(Ordering::Relaxed),
            key_events: conn.key_events.load(Ordering::Relaxed),
            touch_packets: conn.touch_packets.load(Ordering::Relaxed),
            pen_packets: conn.pen_packets.load(Ordering::Relaxed),
            last_input_ms: (last_input_ms != 0).then_some(last_input_ms),
            queue_depth: conn.queue_depth.load(Ordering::Relaxed),
            reconnects: state.reconnects,
            frames_sent: conn.frames_sent.load(Ordering::Relaxed),
            ack_latency_ms: match conn.ack_latency_us.load(Ordering::Relaxed) {
                0 => None,
                micros => Some(micros as f32 / 1000.0),
            },
            keyframe_requests: conn.keyframe_requests.load(Ordering::Relaxed),
            input: InputCounters {
                keyboard: conn.keyboard_counts.snapshot(),
                touch: conn.touch_counts.snapshot(),
                pen: conn.pen_counts.snapshot(),
                mouse: conn.mouse_counts.snapshot(),
                last_error: conn.input_error.lock().ok().and_then(|error| error.clone()),
            },
            keys_held: crate::input_inject::held_key_names_of(conn.source),
        },
    }
}

pub fn snapshot(id: &str) -> Option<ConnectionSnapshot> {
    conn_of(id).map(|conn| snapshot_of(&conn))
}

pub fn snapshots() -> Vec<ConnectionSnapshot> {
    all_conns().iter().map(|conn| snapshot_of(conn)).collect()
}

/// Whether the device's `Capabilities` advertised device info and profile sync.
pub fn peer_feature_flags(snapshot: &ConnectionSnapshot) -> (bool, bool) {
    (
        snapshot.peer_flags & CAP_FLAG_DEVICE_INFO != 0,
        snapshot.peer_flags & CAP_FLAG_PROFILE_SYNC != 0,
    )
}

// ---------------------------------------------------------------------------------------------
// Single-session functions: they act on the active device
// ---------------------------------------------------------------------------------------------

/// Connects to `addr:port` as the active device, without a registry entry.
pub fn connect(addr: &str, port: u16) -> Result<(), String> {
    set_active_device(Some(ADHOC_DEVICE_ID));
    connect_endpoint(
        ADHOC_DEVICE_ID,
        Endpoint::Tcp {
            host: addr.to_string(),
            port,
        },
        ConnectOptions::default(),
    )
}

/// Connects over USB as the active device, without a registry entry: forwards a free local
/// port to `device_port` on the device with adb and dials it. `serial` picks the device;
/// `None` uses the only attached one.
pub fn connect_usb(
    serial: Option<&str>,
    device_port: u16,
) -> Result<adb_bridge::ForwardInfo, String> {
    set_active_device(Some(ADHOC_DEVICE_ID));
    connect_endpoint(
        ADHOC_DEVICE_ID,
        Endpoint::Usb {
            serial: serial.map(str::to_string),
            device_port,
        },
        ConnectOptions::default(),
    )?;
    adb_bridge::forward_of(ADHOC_DEVICE_ID)
        .ok_or_else(|| "The adb forward is gone.".to_string())
}

/// Disconnects the active device.
pub fn disconnect() -> Result<(), String> {
    match active_device() {
        Some(id) => disconnect_device(&id),
        None => Ok(()),
    }
}

/// Whether the active device is connected.
pub fn is_connected() -> bool {
    active_conn().is_some_and(|conn| conn.is_connected())
}

/// The adb forward of the active device, when it is connected over USB.
pub fn active_forward() -> Option<adb_bridge::ForwardInfo> {
    active_device().and_then(|id| adb_bridge::forward_of(&id))
}

/// Sends a packet to the active device and returns when it has been handed to the socket, as
/// a direct write would. The video stream relies on that for backpressure.
pub fn send_framed_packet(packet: &[u8]) -> Result<(), String> {
    active_conn()
        .ok_or_else(|| "TCP stream not connected".to_string())?
        .send_and_wait(packet)
}

/// Remembers the session of the active device for reconnecting. `host` and `port` are no
/// longer needed: the connection knows its own endpoint.
pub fn set_last_session(
    _host: String,
    _port: u16,
    caps_packet: Vec<u8>,
    configure_packet: Vec<u8>,
) {
    if let Some(id) = active_device() {
        set_device_session(&id, caps_packet, configure_packet);
    }
}

/// The codec mask the active device announced on its current link, once it has. Despite the
/// name the value stays available, so a session configured later still sees it.
pub fn take_last_client_codec_mask() -> Option<u32> {
    active_conn().and_then(|conn| conn.lock().peer_codec_mask)
}

/// How many `FrameDone` packets for `encoder_id` the active device sent since the last call.
pub fn take_frame_acks(encoder_id: i32) -> u32 {
    active_conn().map_or(0, |conn| take_acks(&conn, encoder_id))
}

/// The encoder id of the active device's last `FrameDone`, once.
pub fn take_last_frame_done() -> Option<i32> {
    active_conn().and_then(|conn| conn.lock().frame_done.take())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::device::{
        build_device_info_packet, build_profile_ack_packet, build_profile_chunk_packet,
        build_profile_offer_packet, crc32, parse_host_device_packet, HostDevicePacket,
        ProfileAckPacket, ProfileHeader, DEVICE_CAP_KEYBOARD, DEVICE_INFO_VERSION,
        PROFILE_ACK_SEND, PROFILE_ACK_STORED,
    };
    use std::net::TcpListener;
    use std::sync::mpsc::{channel, Receiver as PlainReceiver, Sender};

    const WAIT: Duration = Duration::from_secs(5);

    /// Nothing a test peer sends may reach the real keyboard or pointer.
    fn no_input() -> ConnectOptions {
        ConnectOptions {
            input: InputOverrides {
                enable_input: Some(false),
                keyboard: Some(false),
                touch: Some(false),
                pen: Some(false),
                ..InputOverrides::default()
            },
            ..ConnectOptions::default()
        }
    }

    fn unique_id(tag: &str) -> String {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        format!("test-{tag}-{}", NEXT.fetch_add(1, Ordering::SeqCst))
    }

    /// One accepted connection of a fake tablet.
    struct Session {
        stream: TcpStream,
        deframer: Deframer,
        packets: Vec<Vec<u8>>,
    }

    impl Session {
        /// Reads the handshake line the host sends first.
        fn read_handshake(&mut self) -> Vec<u8> {
            let mut line = Vec::new();
            let mut byte = [0u8; 1];
            while self.stream.read_exact(&mut byte).is_ok() {
                line.push(byte[0]);
                if byte[0] == 0 {
                    break;
                }
            }
            line
        }

        /// Sends bytes that are already framed the way the tablet frames them.
        fn send_raw(&mut self, wire: &[u8]) {
            self.stream.write_all(wire).unwrap();
        }

        fn send(&mut self, packet: &[u8]) {
            let mut framed = (packet.len() as u32).to_le_bytes().to_vec();
            framed.extend_from_slice(packet);
            let mut chunked = Vec::new();
            write_stream_chunks(0, &framed, &mut chunked);
            self.stream.write_all(&chunked).unwrap();
        }

        /// The next packet from the host, or `None` when it closed or stayed silent.
        fn next_packet(&mut self) -> Option<Vec<u8>> {
            let mut buffer = [0u8; 4096];
            loop {
                if !self.packets.is_empty() {
                    return Some(self.packets.remove(0));
                }
                match self.stream.read(&mut buffer) {
                    Ok(0) | Err(_) => return None,
                    Ok(read) => {
                        self.packets.extend(self.deframer.feed(&buffer[..read]).unwrap());
                    }
                }
            }
        }

        fn expect_type(&mut self, data_type: u8) -> Vec<u8> {
            loop {
                let packet = self.next_packet().expect("host packet");
                if packet[0] == data_type {
                    return packet;
                }
            }
        }
    }

    /// A tablet: listens like the app does and hands each accepted connection to the test.
    struct FakeTablet {
        port: u16,
        sessions: PlainReceiver<Session>,
        _stop: Sender<()>,
    }

    impl FakeTablet {
        fn start() -> Self {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let (tx, sessions) = channel();
            let (stop, _stopped) = channel::<()>();
            thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    stream.set_read_timeout(Some(WAIT)).unwrap();
                    let session = Session {
                        stream,
                        deframer: Deframer::default(),
                        packets: Vec::new(),
                    };
                    if tx.send(session).is_err() {
                        break;
                    }
                }
            });
            Self {
                port,
                sessions,
                _stop: stop,
            }
        }

        fn endpoint(&self) -> Endpoint {
            Endpoint::Tcp {
                host: "127.0.0.1".to_string(),
                port: self.port,
            }
        }

        fn accept(&self) -> Session {
            let mut session = self.sessions.recv_timeout(WAIT).expect("host dials the tablet");
            assert_eq!(session.read_handshake(), b"KELOCUBE_MIRR_004\0");
            session
        }
    }

    fn wait_for(what: &str, condition: impl Fn() -> bool) {
        let deadline = Instant::now() + WAIT;
        while !condition() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn info(id_byte: u8, capabilities: u32, name: &str) -> Vec<u8> {
        build_device_info_packet(&DeviceInfoPacket {
            version: DEVICE_INFO_VERSION,
            device_id: [id_byte; 16],
            capabilities,
            screen_width: 1920,
            screen_height: 1200,
            refresh_hz: 60,
            name: name.to_string(),
            model: "Test Tab".to_string(),
            app_version: "0.0.1".to_string(),
        })
    }

    #[test]
    fn deframer_reassembles_packets_split_across_reads_and_chunks() {
        let packet = vec![7u8; 70_000];
        let mut framed = (packet.len() as u32).to_le_bytes().to_vec();
        framed.extend_from_slice(&packet);
        framed.extend_from_slice(&2u32.to_le_bytes());
        framed.extend_from_slice(&[15, 1]);
        let mut wire = Vec::new();
        write_stream_chunks(0, &framed, &mut wire);

        let mut deframer = Deframer::default();
        let mut packets = Vec::new();
        for piece in wire.chunks(1000) {
            packets.extend(deframer.feed(piece).unwrap());
        }
        assert_eq!(packets.len(), 2);
        assert_eq!(packets[0], packet);
        assert_eq!(packets[1], vec![15, 1]);
    }

    #[test]
    fn deframer_refuses_absurd_packet_lengths() {
        let mut wire = vec![0u8, 4, 0];
        wire.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(Deframer::default().feed(&wire).is_err());
    }

    #[test]
    fn backoff_grows_and_is_capped() {
        let delays: Vec<Duration> = (0..8).map(backoff_delay).collect();
        assert!(delays.windows(2).all(|pair| pair[0] <= pair[1]));
        assert_eq!(delays[6], delays[7]);
    }

    #[test]
    fn two_tablets_are_connected_at_the_same_time_and_kept_apart() {
        let (first, second) = (FakeTablet::start(), FakeTablet::start());
        let (a, b) = (unique_id("a"), unique_id("b"));
        connect_endpoint(&a, first.endpoint(), no_input()).unwrap();
        connect_endpoint(&b, second.endpoint(), no_input()).unwrap();
        let (mut session_a, mut session_b) = (first.accept(), second.accept());

        // Each gets the host capabilities with the feature flags.
        for session in [&mut session_a, &mut session_b] {
            let caps = session.expect_type(17);
            assert_eq!(u32::from_le_bytes(caps[5..9].try_into().unwrap()), HOST_CAP_FLAGS);
        }
        assert!(is_device_connected(&a) && is_device_connected(&b));
        let (snap_a, snap_b) = (snapshot(&a).unwrap(), snapshot(&b).unwrap());
        assert_eq!(snap_a.state, LinkState::Connected);
        assert_eq!(snap_b.state, LinkState::Connected);
        assert_ne!(snap_a.source, snap_b.source);

        // A packet for one device arrives there and nowhere else.
        send_to(&a, &[0, 42]).unwrap();
        send_to(&b, &[0, 43]).unwrap();
        assert_eq!(session_a.expect_type(0), vec![0, 42]);
        assert_eq!(session_b.expect_type(0), vec![0, 43]);

        // Each device's own packets land in its own connection.
        session_a.send(&info(0xA1, DEVICE_CAP_KEYBOARD, "Alpha"));
        session_b.send(&[4, 9, 0, 0, 0]);
        wait_for("device info of a", || snapshot(&a).unwrap().device_info.is_some());
        assert_eq!(snapshot(&a).unwrap().device_info.unwrap().name, "Alpha");
        assert!(snapshot(&b).unwrap().device_info.is_none());
        let sender_b = stream_sender(&b).unwrap();
        wait_for("frame done of b", || snapshot(&b).unwrap().stats.frames_acked == 1);
        assert_eq!(sender_b.take_frame_done(), Some(9));
        assert_eq!(stream_sender(&a).unwrap().take_frame_done(), None);

        // Disconnecting one leaves the other up.
        disconnect_device(&a).unwrap();
        assert!(session_a.next_packet().is_none());
        assert_eq!(snapshot(&a).unwrap().state, LinkState::Offline);
        assert!(is_device_connected(&b));
        sender_b.send_packet(&[0, 44]).unwrap();
        assert_eq!(session_b.expect_type(0), vec![0, 44]);
        forget_device(&a);
        forget_device(&b);
        assert!(snapshot(&a).is_none());
    }

    fn touch_down() -> Vec<u8> {
        let mut packet = vec![8u8, 1, 0, 1];
        for value in [1000i16, 1000, 10] {
            packet.extend_from_slice(&value.to_le_bytes());
        }
        packet
    }

    fn pen_packet(flags: u8) -> Vec<u8> {
        let mut packet = vec![9u8, flags];
        for value in [1000i16, 1000, 2000, 0, 0] {
            packet.extend_from_slice(&value.to_le_bytes());
        }
        packet
    }

    #[test]
    fn each_devices_input_is_handled_by_its_own_settings() {
        // Nothing may reach the real pointer: the injectors run dry for the whole test
        // process. A dry run still reports the reason a real run would have.
        crate::input_inject::set_injection_enabled(false);
        let (first, second, third) = (FakeTablet::start(), FakeTablet::start(), FakeTablet::start());
        let (a, b, c) = (unique_id("palm-a"), unique_id("palm-b"), unique_id("palm-c"));
        let allowed = InputOverrides { enable_input: Some(true), touch: Some(true), pen: Some(true), ..InputOverrides::default() };
        let with_palm = ConnectOptions {
            input: InputOverrides { palm_rejection: Some(true), palm_linger_ms: Some(5_000), ..allowed },
            ..ConnectOptions::default()
        };
        let without_palm = ConnectOptions {
            input: InputOverrides { palm_rejection: Some(false), ..allowed },
            ..ConnectOptions::default()
        };
        connect_endpoint(&a, first.endpoint(), with_palm).unwrap();
        connect_endpoint(&b, second.endpoint(), without_palm).unwrap();
        // The third device has no overrides: it follows the defaults, which inject nothing.
        connect_endpoint(&c, third.endpoint(), ConnectOptions::default()).unwrap();
        let mut sessions = [first.accept(), second.accept(), third.accept()];
        for session in &mut sessions {
            session.expect_type(17);
        }
        assert!(snapshot(&a).unwrap().input_settings.palm_rejection);
        assert!(!snapshot(&b).unwrap().input_settings.palm_rejection);
        assert!(!snapshot(&c).unwrap().effective.touch);

        // Every device brings its pen into range, then touches.
        for session in &mut sessions {
            session.send(&pen_packet(0x02));
            session.send(&touch_down());
        }
        for id in [&a, &b, &c] {
            // Received and accounted for: the outcome is counted after the packet is handled.
            wait_for("the touch packet", || {
                let touch = snapshot(id).unwrap().stats.input.touch;
                touch.received == 1 && touch.ignored_palm + touch.ignored_dry_run + touch.ignored_not_allowed == 1
            });
        }
        let (stats_a, stats_b, stats_c) = (
            snapshot(&a).unwrap().stats.input,
            snapshot(&b).unwrap().stats.input,
            snapshot(&c).unwrap().stats.input,
        );
        // A: palm rejection on, its own pen is in range, so its touch is ignored for that.
        assert_eq!(stats_a.touch.ignored_palm, 1, "{stats_a:?}");
        assert_eq!(stats_a.touch.ignored_dry_run, 0);
        assert!(snapshot(&a).unwrap().pen_in_range);
        // B: palm rejection off, so its touch would be injected (this run is dry).
        assert_eq!(stats_b.touch.ignored_palm, 0, "{stats_b:?}");
        assert_eq!(stats_b.touch.ignored_dry_run, 1);
        // C: touch and pen are not allowed for it at all.
        assert_eq!((stats_c.touch.ignored_not_allowed, stats_c.pen.ignored_not_allowed), (1, 1), "{stats_c:?}");
        assert_eq!(stats_a.pen.received, 1);

        // Switching A's palm rejection off takes effect on its next packet.
        set_device_input(&a, InputOverrides { palm_rejection: Some(false), ..allowed });
        sessions[0].send(&touch_down());
        wait_for("the second touch packet", || {
            let touch = snapshot(&a).unwrap().stats.input.touch;
            touch.received == 2 && touch.ignored_palm + touch.ignored_dry_run == 2
        });
        let stats_a = snapshot(&a).unwrap().stats.input;
        assert_eq!((stats_a.touch.ignored_palm, stats_a.touch.ignored_dry_run), (1, 1), "{stats_a:?}");
        // The reasons were written to the event log, once each.
        let events = event_log::list(Some(&a), 0);
        assert!(events.iter().any(|event| event.code == "input.ignored.touch.palmRejection"));
        assert!(events.iter().any(|event| event.code == "link.connected"));
        for id in [&a, &b, &c] {
            forget_device(id);
        }
    }

    fn device_capabilities(flags: u32) -> Vec<u8> {
        let mut packet = vec![17u8];
        packet.extend_from_slice(&0x1u32.to_le_bytes());
        packet.extend_from_slice(&flags.to_le_bytes());
        packet
    }

    #[test]
    fn the_host_name_reaches_a_device_that_understands_it_and_again_after_a_rename() {
        use crate::protocol::device::{parse_host_info, DEVICE_FLAG_HOST_INFO};
        let (modern, old) = (FakeTablet::start(), FakeTablet::start());
        let (a, b) = (unique_id("hostinfo-new"), unique_id("hostinfo-old"));
        connect_endpoint(&a, modern.endpoint(), no_input()).unwrap();
        connect_endpoint(&b, old.endpoint(), no_input()).unwrap();
        let (mut session_a, mut session_b) = (modern.accept(), old.accept());
        session_a.expect_type(17);
        session_b.expect_type(17);

        // One device says it understands HostInfo, the other is an older app.
        session_a.send(&device_capabilities(DEVICE_FLAG_HOST_INFO));
        session_b.send(&device_capabilities(0));
        let packet = session_a.expect_type(26);
        let (id, name, version) = parse_host_info(&packet[1..]).unwrap();
        let identity = crate::host_identity::current();
        assert_eq!(id, identity.id_bytes());
        assert_eq!(name, identity.name);
        assert_eq!(version, env!("CARGO_PKG_VERSION"));

        // Renaming the host while connected sends it again, to that device only.
        crate::host_identity::set_name_unsaved("Renamed PC");
        resend_host_info();
        let packet = session_a.expect_type(26);
        assert_eq!(parse_host_info(&packet[1..]).unwrap().1, "Renamed PC");
        assert_eq!(parse_host_info(&packet[1..]).unwrap().0, id, "the id stays");

        // The older app got nothing it does not know: the next thing it sees is this probe.
        wait_for("the old device's capabilities", || snapshot(&b).is_some());
        send_to(&b, &[0, 77]).unwrap();
        assert_eq!(session_b.next_packet().unwrap(), vec![0, 77]);
        forget_device(&a);
        forget_device(&b);
    }

    #[test]
    fn mouse_events_are_counted_and_handled_by_the_devices_own_settings() {
        use crate::mouse_inject::{MouseEventPacket, BUTTON_LEFT};
        use crate::protocol::client_sim::mouse_event_wire_bytes;
        // Never inject: the process runs dry.
        crate::input_inject::set_injection_enabled(false);
        let (first, second) = (FakeTablet::start(), FakeTablet::start());
        let (a, b) = (unique_id("mouse-on"), unique_id("mouse-off"));
        let on = ConnectOptions {
            input: InputOverrides { enable_input: Some(true), mouse: Some(true), ..InputOverrides::default() },
            ..ConnectOptions::default()
        };
        connect_endpoint(&a, first.endpoint(), on).unwrap();
        // No override: mouse input follows the default, which is off.
        connect_endpoint(&b, second.endpoint(), ConnectOptions::default()).unwrap();
        let (mut session_a, mut session_b) = (first.accept(), second.accept());
        let caps = session_a.expect_type(17);
        assert_ne!(u32::from_le_bytes(caps[5..9].try_into().unwrap()) & 0x8, 0, "the host advertises MouseEvent");
        session_b.expect_type(17);

        let event = MouseEventPacket { version: 1, buttons: BUTTON_LEFT, dx: 4, dy: -2, ..MouseEventPacket::default() };
        session_a.send_raw(&mouse_event_wire_bytes(&event));
        session_b.send_raw(&mouse_event_wire_bytes(&event));
        wait_for("mouse packet of a", || snapshot(&a).unwrap().stats.input.mouse.received == 1);
        wait_for("mouse packet of b", || snapshot(&b).unwrap().stats.input.mouse.received == 1);
        wait_for("outcome of a", || snapshot(&a).unwrap().stats.input.mouse.ignored_dry_run == 1);
        wait_for("outcome of b", || snapshot(&b).unwrap().stats.input.mouse.ignored_not_allowed == 1);
        assert_eq!(snapshot(&a).unwrap().stats.input.mouse.applied, 0);
        assert!(snapshot(&a).unwrap().input_settings.allows_mouse());
        assert!(!snapshot(&b).unwrap().input_settings.allows_mouse());
        forget_device(&a);
        forget_device(&b);
    }

    #[test]
    fn display_caps_sent_after_the_identity_are_kept_for_the_device() {
        use crate::protocol::client_sim::{identity_wire_bytes, sample_display_caps};
        use crate::protocol::device::CAP_FLAG_DISPLAY_CAPS;
        let tablet = FakeTablet::start();
        let id = unique_id("caps");
        connect_endpoint(&id, tablet.endpoint(), no_input()).unwrap();
        let mut session = tablet.accept();
        let host_caps = session.expect_type(17);
        let host_flags = u32::from_le_bytes(host_caps[5..9].try_into().unwrap());
        assert_ne!(host_flags & CAP_FLAG_DISPLAY_CAPS, 0, "the host asks for display caps");
        assert!(snapshot(&id).unwrap().display_caps.is_none());

        // The tablet answers the way the app does: identity, then display caps, because the
        // host set flag bit 2.
        let info = DeviceInfoPacket {
            version: DEVICE_INFO_VERSION,
            device_id: [0xC4; 16],
            capabilities: 0,
            screen_width: 2560,
            screen_height: 1600,
            refresh_hz: 60,
            name: "Caps".into(),
            model: "Test Tab".into(),
            app_version: "0.26.1".into(),
        };
        session.send_raw(&identity_wire_bytes(host_flags, &info, &sample_display_caps()));
        wait_for("display caps", || snapshot(&id).unwrap().display_caps.is_some());
        let caps = snapshot(&id).unwrap().display_caps.unwrap();
        assert_eq!(caps, sample_display_caps());
        assert_eq!((caps.max_hz, caps.current_hz), (120, 60));
        assert!(event_log::list(Some(&id), 0).iter().any(|event| event.code == "device.displayCaps"));
        forget_device(&id);
    }

    #[test]
    fn a_failed_connect_reports_why_and_ends_in_error() {
        let id = unique_id("refused");
        // A port nobody listens on: bind, note the port, close.
        let port = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let endpoint = Endpoint::Tcp {
            host: "127.0.0.1".to_string(),
            port,
        };
        let error = connect_endpoint(&id, endpoint, no_input()).unwrap_err();
        assert!(error.contains("Could not connect to 127.0.0.1"), "{error}");
        let snap = snapshot(&id).unwrap();
        assert_eq!(snap.state, LinkState::Error);
        assert_eq!(snap.reason.as_deref(), Some(error.as_str()));
        assert_eq!(snap.reason_code, Some(REASON_UNREACHABLE));
        forget_device(&id);
    }

    #[test]
    fn a_tablet_that_closes_without_a_word_turned_this_pc_away() {
        // What the tablet's "allowed PCs" policy does: accept, then close before reading.
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let accepts = thread::spawn(move || {
            let mut count = 0;
            listener.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < deadline {
                match listener.accept() {
                    Ok((stream, _)) => {
                        count += 1;
                        drop(stream);
                    }
                    Err(_) => thread::sleep(Duration::from_millis(5)),
                }
            }
            count
        });
        let id = unique_id("turned-away");
        let endpoint = Endpoint::Tcp {
            host: "127.0.0.1".to_string(),
            port,
        };
        let error = connect_endpoint(&id, endpoint, no_input()).unwrap_err();
        assert!(error.contains("turned this PC away"), "{error}");
        let snap = snapshot(&id).unwrap();
        assert_eq!(snap.state, LinkState::Error);
        assert_eq!(snap.reason_code, Some(REASON_REJECTED));
        // It is not dialed again behind the user's back.
        assert_eq!(accepts.join().unwrap(), 1);
        forget_device(&id);
    }

    #[test]
    fn a_refresh_rate_appended_to_capabilities_is_read() {
        assert_eq!(capabilities_refresh_hz(&[17, 1, 0, 0, 0, 0, 0, 0, 0, 120, 0]), Some(120));
        assert_eq!(capabilities_refresh_hz(&[17, 1, 0, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(capabilities_refresh_hz(&[17, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(capabilities_refresh_hz(&[4, 1, 0, 0, 0, 0, 0, 0, 0, 120, 0]), None);
    }

    #[test]
    fn accessory_mode_says_what_is_missing_for_a_device_that_is_not_attached() {
        // Read-only on this machine's USB bus: nothing has this serial, so nothing is switched.
        let id = unique_id("accessory");
        set_device_usb_mode(&id, UsbMode::Accessory);
        let endpoint = Endpoint::Usb {
            serial: Some("TEST-ACCESSORY".to_string()),
            device_port: 1445,
        };
        let error = connect_endpoint(&id, endpoint.clone(), no_input()).unwrap_err();
        assert!(error.contains("Direct USB accessory cannot be used"), "{error}");
        assert!(error.contains("TEST-ACCESSORY"), "{error}");
        let link = snapshot(&id).unwrap();
        assert_eq!(link.state, LinkState::Error);
        assert_eq!(link.reason_code, Some(REASON_UNREACHABLE));
        assert_eq!(link.usb_mode, UsbMode::Accessory);
        assert!(link.forward.is_none());
        assert!(!is_device_wanted(&id));

        // The background path ends the same way.
        connect_in_background(&id, endpoint, no_input());
        wait_for("the error", || snapshot(&id).unwrap().state == LinkState::Error);
        assert_eq!(snapshot(&id).unwrap().reason_code, Some(REASON_UNREACHABLE));
        forget_device(&id);
    }

    #[test]
    fn switching_the_route_keeps_the_session_and_drops_the_old_link() {
        let cable = FakeTablet::start();
        let wifi = FakeTablet::start();
        let id = unique_id("route");
        connect_endpoint(&id, cable.endpoint(), no_input()).unwrap();
        let mut first = cable.accept();
        first.expect_type(17);
        set_device_session(&id, host_capabilities_packet(), vec![1, 0xAB, 0xCD]);

        // The cable goes; the same tablet is reached at its other address.
        switch_route(&id, wifi.endpoint(), no_input());
        let mut second = wifi.accept();
        second.expect_type(17);
        assert_eq!(second.expect_type(1), vec![1, 0xAB, 0xCD]);
        wait_for("the new link", || snapshot(&id).unwrap().state == LinkState::Connected);
        assert_eq!(snapshot(&id).unwrap().endpoint, Some(wifi.endpoint()));
        assert!(is_device_wanted(&id));
        // The first link was closed by the host and is not dialed again.
        assert!(first.next_packet().is_none());
        assert!(cable.sessions.recv_timeout(Duration::from_millis(300)).is_err());
        forget_device(&id);
    }

    #[test]
    fn a_lost_link_is_redialed_and_the_session_is_configured_again() {
        let tablet = FakeTablet::start();
        let id = unique_id("redial");
        connect_endpoint(&id, tablet.endpoint(), no_input()).unwrap();
        let mut session = tablet.accept();
        session.expect_type(17);
        // An admitted host hears the tablet's capabilities first.
        session.send(&[17, 1, 0, 0, 0, 0, 0, 0, 0, 90, 0]);
        wait_for("capabilities", || snapshot(&id).unwrap().peer_codec_mask == Some(1));
        assert_eq!(snapshot(&id).unwrap().peer_refresh_hz, Some(90));
        set_device_session(&id, host_capabilities_packet(), vec![1, 0xC0, 0xFF]);

        // The tablet drops the connection (app closed, Wi-Fi gone).
        drop(session);
        let mut session = tablet.accept();
        session.expect_type(17);
        assert_eq!(session.expect_type(1), vec![1, 0xC0, 0xFF]);
        wait_for("reconnected", || snapshot(&id).unwrap().state == LinkState::Connected);
        assert_eq!(snapshot(&id).unwrap().stats.reconnects, 1);

        // After a user disconnect nothing dials again.
        disconnect_device(&id).unwrap();
        assert!(session.next_packet().is_none());
        assert!(tablet.sessions.recv_timeout(Duration::from_millis(400)).is_err());
        forget_device(&id);
    }

    #[test]
    fn auto_connect_waits_for_a_tablet_that_is_not_listening_yet() {
        let id = unique_id("late");
        // Reserve a port, then free it so the first attempts are refused.
        let port = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let endpoint = Endpoint::Tcp {
            host: "127.0.0.1".to_string(),
            port,
        };
        let options = ConnectOptions {
            keep_trying: true,
            ..no_input()
        };
        connect_in_background(&id, endpoint, options);
        wait_for("waiting state", || snapshot(&id).unwrap().state == LinkState::Waiting);
        assert!(snapshot(&id).unwrap().reason.is_some());

        // The tablet opens its session screen: the next attempt gets through.
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        let mut handshake = [0u8; 18];
        stream.read_exact(&mut handshake).unwrap();
        assert_eq!(&handshake, b"KELOCUBE_MIRR_004\0");
        wait_for("connected", || snapshot(&id).unwrap().state == LinkState::Connected);
        assert!(snapshot(&id).unwrap().reason.is_none());

        // Switching auto-connect off while connected keeps the link.
        set_keep_trying(&id, false);
        assert!(is_device_connected(&id));
        forget_device(&id);
    }

    #[test]
    fn switching_auto_connect_off_stops_the_waiting() {
        let id = unique_id("stop");
        let port = TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let options = ConnectOptions {
            keep_trying: true,
            ..no_input()
        };
        let endpoint = Endpoint::Tcp {
            host: "127.0.0.1".to_string(),
            port,
        };
        assert!(connect_endpoint(&id, endpoint, options).is_err());
        assert_eq!(snapshot(&id).unwrap().state, LinkState::Waiting);
        set_keep_trying(&id, false);
        assert_eq!(snapshot(&id).unwrap().state, LinkState::Offline);
        forget_device(&id);
    }

    #[test]
    fn single_session_functions_follow_the_active_device() {
        // The only test that moves the active device.
        let (first, second) = (FakeTablet::start(), FakeTablet::start());
        let (a, b) = (unique_id("active-a"), unique_id("active-b"));
        connect_endpoint(&a, first.endpoint(), no_input()).unwrap();
        connect_endpoint(&b, second.endpoint(), no_input()).unwrap();
        let (mut session_a, mut session_b) = (first.accept(), second.accept());

        set_active_device(Some(&a));
        assert!(is_connected());
        send_framed_packet(&[0, 1]).unwrap();
        assert_eq!(session_a.expect_type(0), vec![0, 1]);
        session_a.send(&[17, 3, 0, 0, 0, 0, 0, 0, 0]);
        session_b.send(&[4, 5, 0, 0, 0]);
        wait_for("codec mask", || snapshot(&a).unwrap().peer_codec_mask == Some(3));
        wait_for("frame done", || snapshot(&b).unwrap().stats.frames_acked == 1);
        assert_eq!(take_last_client_codec_mask(), Some(3));
        assert_eq!(take_last_client_codec_mask(), Some(3));
        assert_eq!(take_frame_acks(5), 0);
        // The other device's acknowledgement is not the active device's.
        assert_eq!(take_last_frame_done(), None);

        set_active_device(Some(&b));
        assert_eq!(take_last_client_codec_mask(), None);
        // Every acknowledgement is counted, not just the last one seen.
        session_b.send(&[4, 5, 0, 0, 0]);
        session_b.send(&[4, 5, 0, 0, 0]);
        wait_for("three acks", || snapshot(&b).unwrap().stats.frames_acked == 3);
        assert_eq!(take_frame_acks(6), 0);
        assert_eq!(take_frame_acks(5), 3);
        assert_eq!(take_frame_acks(5), 0);
        assert_eq!(take_last_frame_done(), Some(5));
        send_framed_packet(&[0, 2]).unwrap();
        assert_eq!(session_b.expect_type(0), vec![0, 2]);

        // `disconnect` ends the active device only.
        disconnect().unwrap();
        assert!(!is_connected());
        assert!(is_device_connected(&a));
        assert!(send_framed_packet(&[0, 3]).is_err());
        set_active_device(None);
        forget_device(&a);
        forget_device(&b);
    }

    #[test]
    fn a_profile_offered_by_one_tablet_is_pushed_to_the_other() {
        let (first, second) = (FakeTablet::start(), FakeTablet::start());
        let (a, b) = (unique_id("sync-a"), unique_id("sync-b"));
        connect_endpoint(&a, first.endpoint(), no_input()).unwrap();
        connect_endpoint(&b, second.endpoint(), no_input()).unwrap();
        let (mut session_a, mut session_b) = (first.accept(), second.accept());
        session_a.send(&info(0xB1, DEVICE_CAP_PROFILE_SYNC, "Sync A"));
        session_b.send(&info(0xB2, DEVICE_CAP_PROFILE_SYNC, "Sync B"));
        wait_for("device info", || {
            snapshot(&a).unwrap().device_info.is_some() && snapshot(&b).unwrap().device_info.is_some()
        });

        // Far in the future of anything another test stores, but within the clock allowance.
        let timestamp_ms = now_ms() + 60 * 60 * 1000;
        let blob = br#"{"macroPad":{"rows":3},"appearance":"dusk"}"#;
        session_a.send(&build_profile_offer_packet(&ProfileHeader {
            transfer_id: 1,
            schema_version: 1,
            flags: 0,
            timestamp_ms,
            total_len: blob.len() as u32,
            crc32: crc32(blob),
        }));
        match parse_host_device_packet(&session_a.expect_type(23)).unwrap() {
            HostDevicePacket::ProfileAck(ack) => assert_eq!(ack.status, PROFILE_ACK_SEND),
            other => panic!("unexpected {other:?}"),
        }
        session_a.send(&build_profile_chunk_packet(1, 0, blob));
        match parse_host_device_packet(&session_a.expect_type(23)).unwrap() {
            HostDevicePacket::ProfileAck(ack) => {
                assert_eq!(ack.status, PROFILE_ACK_STORED);
                assert_eq!(ack.timestamp_ms, timestamp_ms);
            }
            other => panic!("unexpected {other:?}"),
        }

        // The other tablet is pushed the same document, and its ack completes the sync.
        let header = match parse_host_device_packet(&session_b.expect_type(22)).unwrap() {
            HostDevicePacket::ProfilePush(header) => header,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(header.timestamp_ms, timestamp_ms);
        assert_eq!(header.total_len as usize, blob.len());
        match parse_host_device_packet(&session_b.expect_type(21)).unwrap() {
            HostDevicePacket::ProfileChunk(chunk) => assert_eq!(chunk.data, blob),
            other => panic!("unexpected {other:?}"),
        }
        session_b.send(&build_profile_ack_packet(&ProfileAckPacket {
            transfer_id: header.transfer_id,
            status: PROFILE_ACK_STORED,
            timestamp_ms,
        }));
        wait_for("b in sync", || snapshot(&b).unwrap().sync_status == SyncStatus::InSync);
        assert_eq!(snapshot(&a).unwrap().sync_status, SyncStatus::InSync);

        // "Sync now" asks the device for an offer.
        sync_now(&b).unwrap();
        assert_eq!(session_b.expect_type(24), vec![24, 0]);
        // A device that is not connected cannot be synced.
        disconnect_device(&a).unwrap();
        assert!(sync_now(&a).is_err());
        forget_device(&a);
        forget_device(&b);
    }

    #[test]
    fn the_name_is_only_sent_to_devices_that_accept_it() {
        let tablet = FakeTablet::start();
        let id = unique_id("name");
        connect_endpoint(&id, tablet.endpoint(), no_input()).unwrap();
        let mut session = tablet.accept();
        // An old app says nothing about itself: no SetName for it.
        assert!(!send_device_name(&id, "Desk"));
        session.send(&info(0xC1, DEVICE_CAP_SET_NAME, ""));
        wait_for("device info", || snapshot(&id).unwrap().device_info.is_some());
        // The registry does not know this id, so nothing was pushed on its own.
        assert!(send_device_name(&id, "Desk"));
        assert_eq!(session.expect_type(19), vec![19, 4, 0, b'D', b'e', b's', b'k']);
        // Pushes are capped per link.
        let sent = (0..10).filter(|_| send_device_name(&id, "Desk")).count();
        assert_eq!(sent as u32, MAX_NAME_PUSHES - 1);
        forget_device(&id);
    }
}
