//! The video streams: one per device, each capturing (or sharing the capture of) a source,
//! scaling and encoding it for its device and sending it there.
//!
//! Every device has its own stream with its own source, size, frame rate, codec, bitrate and
//! encoder, started, stopped and reconfigured on its own. Streams that show the same display
//! share one capture (`capture_hub`); each still scales and encodes for itself, because each
//! device has its own size, its own keyframe requests and its own link to adapt to.
//!
//! A stream is one thread. It wakes when its source has a new picture, takes the newest one
//! (never one that is more than a frame old), and sends it unless the device's link is still
//! busy with the frame before, in which case the picture is skipped rather than queued.
//! Every stream starts with `Configure` followed by a keyframe that carries its parameter
//! sets, so the tablet's decoder can start from the first frame it is handed.
//!
//! The functions without a device id (`start_streaming`, `stop_streaming`, ...) act on the
//! transport's active device, which is the device the single-device commands mean.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::adaptive::{AdaptiveConfig, Controller, Feedback};
use crate::app_state::{SessionLifecycle, SessionStats};
use crate::capture::{bgra_to_nv12_placed, conversion_threads, BgraView, TestPattern};
use crate::capture_hub::{self, Picture, Producer, SourceKey, Subscription};
use crate::codec::{codec_name, CodecId};
use crate::stream_geometry::{PixelRect, Placement, Plan};
use crate::host_transport;
use crate::mf_encoder::{
    nv12_len, sustainable_rate, EncodedFrame, EncoderConfig, EncoderInput, EncoderPreference,
    MfEncoder,
};
use crate::negotiate::{
    decide_bitrate, decide_rate, negotiate_codec, BitrateDecision, BitrateRequest, DeviceLimits,
    HostEncoder, Origin, QualityPreset, RateDecision, RateInputs, RateLimit,
};
use crate::protocol::packets::{
    build_configure_packet, build_frame_packet, ConfigurePacket, FramePacket,
    COMMAND_REQUEST_KEYFRAME, FRAME_META_KEYFRAME,
};
use crate::session_state;
use crate::timing::{self, Signal, TimerResolution};

pub use crate::negotiate::MAX_FPS;

/// Frame rate of an automatic stream to a device that has not reported what it can show.
pub const DEFAULT_FPS: u32 = crate::negotiate::UNKNOWN_DEVICE_FPS;
/// Streams that may run at once unless `set_max_concurrent_streams` says otherwise.
pub const DEFAULT_MAX_STREAMS: usize = 4;

/// Unchanged frames sent after the last change. The tablet releases a decoded picture when
/// the next access unit is queued, so the final picture of a burst needs a follower to show.
const FLUSH_REPEATS: u32 = 2;
/// Gap between frames while the display is idle. Keeps acks and periodic keyframes flowing.
const IDLE_INTERVAL: Duration = Duration::from_millis(200);
/// How long a source may fail before the stream is restarted.
const CAPTURE_FAILURE_LIMIT: Duration = Duration::from_secs(3);
/// Consecutive encode failures before the encoder is reopened.
const ENCODE_ERRORS_BEFORE_REOPEN: u32 = 3;
/// Forced keyframes an encoder may ignore before it is reopened (a fresh one starts with one).
const IGNORED_KEYFRAMES_BEFORE_REOPEN: u32 = 5;
/// How long a start waits for the source and encoder to come up (encoders are timed first).
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// Packets that may wait for the device's socket before pictures are skipped.
const MAX_QUEUED_PACKETS: usize = 2;
/// Restarts of a failing stream within `RESTART_WINDOW` before it is given up.
const MAX_RESTARTS: usize = 5;
const RESTART_WINDOW: Duration = Duration::from_secs(60);

/// Running totals since the process started, over all streams.
static CONFIGURES_SENT: AtomicU64 = AtomicU64::new(0);
static FRAMES_SENT: AtomicU64 = AtomicU64::new(0);
static KEYFRAMES_SENT: AtomicU64 = AtomicU64::new(0);
static KEYFRAME_REQUESTS: AtomicU64 = AtomicU64::new(0);
/// Whether the newest stream's `Configure` was on the wire when its first `Frame` went out.
static FIRST_FRAME_ORDER: AtomicU8 = AtomicU8::new(ORDER_NO_FRAME);
const ORDER_NO_FRAME: u8 = 0;
const ORDER_CONFIGURE_FIRST: u8 = 1;
const ORDER_FRAME_FIRST: u8 = 2;
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
static MAX_STREAMS: AtomicUsize = AtomicUsize::new(0);

/// What a stream (or, from `counters()`, every stream together) has put on the wire. The
/// totals only grow; take one snapshot before a stream starts and subtract.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StreamCounters {
    /// `Configure` packets written by streams as they opened.
    pub configures_sent: u64,
    /// `Frame` packets written.
    pub frames_sent: u64,
    /// Of those, keyframes.
    pub keyframes_sent: u64,
    /// `Command(REQUEST_KEYFRAME)` packets received from the client.
    pub keyframe_requests: u64,
    /// Whether the stream's `Configure` had been written when its first `Frame` was. `None`
    /// until it has sent a frame.
    pub configure_before_first_frame: Option<bool>,
}

fn order_flag(order: u8) -> Option<bool> {
    match order {
        ORDER_CONFIGURE_FIRST => Some(true),
        ORDER_FRAME_FIRST => Some(false),
        _ => None,
    }
}

/// Totals over all streams; `configure_before_first_frame` is the newest stream's.
pub fn counters() -> StreamCounters {
    StreamCounters {
        configures_sent: CONFIGURES_SENT.load(Ordering::Relaxed),
        frames_sent: FRAMES_SENT.load(Ordering::Relaxed),
        keyframes_sent: KEYFRAMES_SENT.load(Ordering::Relaxed),
        keyframe_requests: KEYFRAME_REQUESTS.load(Ordering::Relaxed),
        configure_before_first_frame: order_flag(FIRST_FRAME_ORDER.load(Ordering::SeqCst)),
    }
}

/// Where the pictures come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameSource {
    /// The stream's display.
    Display,
    /// A synthetic moving pattern at the full stream frame rate, made on the CPU. Lets a
    /// first run tell a capture problem from an encode, transport or decode problem.
    TestPattern,
    /// The test pattern with a corner label and a running frame counter drawn into it, so a
    /// photo of the tablet shows which way up the picture is and that it moves.
    LabelledTestPattern,
    /// A moving pattern made on the GPU and shared like a display capture: exercises the
    /// GPU path (scaling, texture input) without depending on desktop activity.
    GpuPattern,
}

impl FrameSource {
    /// `UBERDISPLAY_TEST_PATTERN=1` swaps the display for the test pattern.
    pub fn from_env() -> Self {
        match std::env::var("UBERDISPLAY_TEST_PATTERN").as_deref() {
            Ok("1") | Ok("true") => Self::TestPattern,
            _ => Self::Display,
        }
    }
}

/// A picture source supplied by the caller, shared between streams by `name`.
#[derive(Clone)]
pub struct CustomSource {
    pub name: String,
    #[allow(clippy::type_complexity)]
    pub factory: Arc<dyn Fn() -> Result<Box<dyn Producer>, String> + Send + Sync>,
}

impl std::fmt::Debug for CustomSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CustomSource({})", self.name)
    }
}

/// Everything about a stream beyond its basic parameters. The default is automatic
/// throughout; each field is an override or an input from the command layer.
#[derive(Debug, Clone, Default)]
pub struct StreamOptions {
    /// Choose the codec here, from the host's encoders and `device`, instead of using
    /// `StreamParams::codec_id` as given.
    pub negotiate_codec: bool,
    /// With `negotiate_codec`: the codec the user wants. Used when both sides have it; if
    /// not, the automatic choice is made and the status says why.
    pub codec_override: Option<CodecId>,
    /// A specific encoder, by (part of) its name. Falls back to the automatic choice, with
    /// the reason in the status, when no such encoder can be opened.
    pub encoder_name: Option<String>,
    pub preset: QualityPreset,
    /// The host's 0..=100 quality setting, for the automatic bitrate; `None` is 70.
    pub quality: Option<u8>,
    pub bits_per_pixel: Option<f32>,
    pub max_bitrate_kbps: Option<u32>,
    pub min_bitrate_kbps: Option<u32>,
    /// `StreamParams::fps` is a manual maximum: the device's reported refresh rate and
    /// decoder limit are not applied (the source's rate and the encoder still are).
    pub manual_max_fps: bool,
    /// What the device reported about itself. `None` when the command layer knows nothing.
    pub device: Option<DeviceLimits>,
    /// The scaling plan the command layer made for this device (`stream_geometry::plan`):
    /// its crop and content rectangle are used as they are, so the picture matches the
    /// pointer mapping bound with the same plan. Wins over `crop` and `stretch`.
    pub plan: Option<Plan>,
    /// The part of the source to show, in source pixels; `None` is all of it.
    pub crop: Option<PixelRect>,
    /// Fill the frame even if that distorts the picture. Without it a frame of another
    /// shape than the source rectangle gets black bars.
    pub stretch: bool,
    /// Keep bitrate and frame rate fixed instead of adapting them to the link.
    pub fixed_rate: bool,
    /// Size of the `GpuPattern` source; the frame size when `None`.
    pub pattern_size: Option<(u32, u32)>,
    /// Rate of the `GpuPattern` source; the requested frame rate (or 120) when `None`.
    pub pattern_hz: Option<u32>,
    /// Replaces the display as the source.
    pub custom_source: Option<CustomSource>,
}

#[derive(Debug, Clone)]
pub struct StreamParams {
    pub codec_id: CodecId,
    pub encoder_id: i32,
    /// Size of the encoded frame. Rounded down to even.
    pub width: i32,
    pub height: i32,
    /// Requested frame rate; 0 is automatic: the lowest of the device's maximum refresh
    /// rate, the source's rate and what the encoder sustains.
    pub fps: u32,
    /// Bitrate in kbit/s; 0 is automatic.
    pub bitrate_kbps: u32,
    /// Frames between periodic keyframes (never more often than once a second).
    pub keyframe_interval: u32,
    /// Display device name (`\\.\DISPLAY2`); `None` is the primary display.
    pub display_target_id: Option<String>,
    pub encoder_preference: EncoderPreference,
    pub source: FrameSource,
    pub options: StreamOptions,
}

impl StreamParams {
    /// Builds the stream parameters from the host settings (`refreshCapHz`, `quality`,
    /// `keyframeInterval`). A `refresh_cap_hz` of 0 is automatic.
    #[allow(clippy::too_many_arguments)]
    pub fn from_settings(
        codec_id: CodecId,
        encoder_id: i32,
        width: i32,
        height: i32,
        refresh_cap_hz: u16,
        quality: u8,
        keyframe_interval: u16,
        display_target_id: Option<String>,
    ) -> Self {
        Self {
            codec_id,
            encoder_id,
            width,
            height,
            fps: (refresh_cap_hz as u32).min(MAX_FPS),
            bitrate_kbps: 0,
            keyframe_interval: keyframe_interval as u32,
            display_target_id,
            encoder_preference: EncoderPreference::from_env(),
            source: FrameSource::from_env(),
            options: StreamOptions { quality: Some(quality), ..StreamOptions::default() },
        }
    }
}

/// Everything there is to know about a device's stream. Serialised for the UI.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamStatus {
    pub device_id: String,
    /// "starting", "streaming", "restarting", "stopped", "suspended" or "failed".
    pub state: String,
    pub error: Option<String>,
    /// Times the stream was restarted after a failure.
    pub restarts: u32,

    /// The display's device name, or what else is shown.
    pub source: String,
    /// "DXGI (GPU)", "GDI", "GPU pattern", "Test pattern".
    pub capture_path: String,
    pub capture_adapter: String,
    /// Streams reading this capture, this one included.
    pub capture_subscribers: usize,
    /// How pictures reach the encoder: "GPU zero-copy", "GPU scale, NV12 readback",
    /// "CPU convert" or "generated NV12".
    pub pipeline: String,
    /// Source rectangle, frame size and picture rectangle; the pointer mapping must use
    /// exactly these.
    pub geometry: Placement,

    pub codec: String,
    pub codec_origin: Option<Origin>,
    pub codec_reason: String,
    pub codec_rejected: Vec<String>,

    pub encoder: String,
    pub hardware_encoder: bool,
    pub encoder_adapter: Option<String>,
    pub encoder_origin: Option<Origin>,
    pub encoder_reason: String,
    pub encoder_rejected: Vec<String>,

    /// The frame rate that was asked for; 0 is automatic.
    pub requested_fps: u32,
    pub manual_max_fps: bool,
    /// The frame rate the stream runs at.
    pub target_fps: u32,
    /// What set `target_fps`.
    pub limited_by: Option<RateLimit>,
    pub rate_note: Option<String>,
    pub source_hz: Option<u32>,
    pub device_max_hz: Option<u32>,
    pub decoder_max_fps: Option<u32>,
    /// What the encoder sustains at this size, when that is below what was wanted.
    pub encoder_sustainable_fps: Option<u32>,
    /// Frames sent in the last second.
    pub fps: f32,

    /// The bitrate of a clear link.
    pub target_bitrate_kbps: u32,
    pub min_bitrate_kbps: u32,
    pub max_bitrate_kbps: u32,
    pub bitrate_origin: Option<Origin>,
    pub bitrate_reason: String,
    /// The bitrate the encoder is set to now (the adaptive controller moves it).
    pub bitrate_kbps: u32,
    /// What was really sent in the last second.
    pub actual_bitrate_kbps: u32,
    pub keyframe_interval: u32,

    pub frames_sent: u64,
    pub keyframes_sent: u64,
    pub keyframe_requests: u64,
    pub frames_acked: u64,
    /// Pictures skipped because the link was still busy with the frame before.
    pub frames_skipped: u64,
    pub queue_depth: u32,
    /// Mean time to scale/convert one frame, in milliseconds, over the last second.
    pub convert_ms: f32,
    /// Mean time to convert and encode one frame.
    pub encode_ms: f32,
    /// Mean time from a picture's capture until its frame was handed to the link.
    pub latency_ms: f32,
}

/// What a started stream settled on.
#[derive(Debug, Clone)]
pub struct StreamInfo {
    pub width: u32,
    pub height: u32,
    /// The frame rate the stream runs at; see `status.limited_by` for what set it.
    pub fps: u32,
    /// The source's own rate; 0 when it has none.
    pub display_refresh_hz: u32,
    pub bitrate_kbps: u32,
    pub encoder: String,
    pub hardware_encoder: bool,
    /// Why this encoder was picked, when the choice was automatic.
    pub encoder_note: String,
    pub capture_path: String,
    pub capture_scale: String,
    pub codec: CodecId,
    pub status: StreamStatus,
}

/// Where a stream's packets go. `host_transport::StreamSender` is the real one.
pub trait FrameSink: Send + Sync {
    /// Queues one packet for the device. Must not wait for the device to read it.
    fn send(&self, packet: &[u8]) -> Result<(), String>;
    /// Packets queued and not yet written to the device.
    fn queue_depth(&self) -> usize;
    /// `FrameDone` packets for `encoder_id` that arrived since the last call.
    fn take_acks(&self, encoder_id: i32) -> u32;
    fn is_connected(&self) -> bool;
}

impl FrameSink for host_transport::StreamSender {
    fn send(&self, packet: &[u8]) -> Result<(), String> {
        self.queue_packet(packet)
    }

    fn queue_depth(&self) -> usize {
        host_transport::StreamSender::queue_depth(self)
    }

    fn take_acks(&self, encoder_id: i32) -> u32 {
        self.take_frame_acks(encoder_id)
    }

    fn is_connected(&self) -> bool {
        host_transport::StreamSender::is_connected(self)
    }
}

/// The frame rate for `requested` (0: the default) under a source rate, capped at `MAX_FPS`.
/// Streams decide their rate with `negotiate::decide_rate`; this is the simple form for
/// tools that have no device.
pub fn clamp_fps(requested: u32, display_refresh_hz: Option<u32>) -> u32 {
    let requested = if requested == 0 { DEFAULT_FPS } else { requested };
    let capped = requested.min(MAX_FPS);
    match display_refresh_hz {
        Some(hz) if hz > 0 => capped.min(hz),
        _ => capped,
    }
}

/// Bitrate for a picture size, frame rate and the 0..=100 quality setting.
pub fn default_bitrate_kbps(codec: CodecId, width: i32, height: i32, fps: u32, quality: u8) -> u32 {
    let request = BitrateRequest { quality, ..BitrateRequest::default() };
    decide_bitrate(codec, width.max(16) as u32, height.max(16) as u32, fps, &request).target_kbps
}

/// Wall-clock gap between periodic keyframes: `keyframe_interval` frames, at least a second.
pub fn keyframe_period(keyframe_interval: u32, fps: u32) -> Duration {
    let fps = fps.max(1);
    let frames = keyframe_interval.max(fps);
    Duration::from_secs_f64(frames as f64 / fps as f64)
}

fn even(value: i32) -> u32 {
    (value.max(0) as u32) & !1
}

/// Caps the frame rate without drifting against the source.
///
/// Slots advance by one frame interval. A frame that shows up late still gets the next slot
/// on schedule, so a display running at exactly the cap is never throttled below it; the
/// schedule is only allowed to lag by one interval, so a stall is not followed by a burst.
#[derive(Debug, Clone)]
pub struct FramePacer {
    interval: Duration,
    next: Instant,
}

impl FramePacer {
    pub fn new(fps: u32, now: Instant) -> Self {
        Self {
            interval: Duration::from_secs_f64(1.0 / fps.max(1) as f64),
            next: now,
        }
    }

    pub fn interval(&self) -> Duration {
        self.interval
    }

    /// Earliest moment the next frame may start.
    pub fn next_slot(&self) -> Instant {
        self.next
    }

    /// Records a frame that started at `now`.
    pub fn mark(&mut self, now: Instant) {
        let floor = now.checked_sub(self.interval).unwrap_or(now);
        self.next = self.next.max(floor) + self.interval;
    }

    /// Changes the rate, keeping the schedule.
    pub fn set_fps(&mut self, fps: u32) {
        self.interval = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
    }
}

/// Decides when a keyframe has to be forced.
#[derive(Debug, Clone)]
pub struct KeyframeSchedule {
    period: Duration,
    last: Option<Instant>,
}

impl KeyframeSchedule {
    pub fn new(period: Duration) -> Self {
        Self { period, last: None }
    }

    /// True when the periodic keyframe is due. A stream that has not produced one yet does
    /// not need forcing: an encoder's first frame is a keyframe.
    pub fn due(&self, now: Instant) -> bool {
        self.last
            .map(|last| now.saturating_duration_since(last) >= self.period)
            .unwrap_or(false)
    }

    pub fn mark(&mut self, now: Instant) {
        self.last = Some(now);
    }
}

/// How long after the previous frame an unchanged picture is sent again.
pub fn resend_delay(repeats_left: u32, frame_interval: Duration) -> Duration {
    if repeats_left > 0 {
        frame_interval
    } else {
        IDLE_INTERVAL.max(frame_interval)
    }
}

/// What to do with a picture that is ready to be encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendChoice {
    Send,
    /// The link has not taken the frames before: skip this picture; a newer one follows.
    Skip,
}

/// The drop policy. A picture is skipped while more than `MAX_QUEUED_PACKETS` packets wait
/// for the device's socket, or while the device's acknowledgements are more than a quarter
/// of a second (and at least eight frames) behind - but never for longer than the idle
/// interval, so a device that stopped acknowledging still gets a frame now and then.
pub fn send_choice(
    queue_depth: usize,
    unacked_frames: Option<u64>,
    fps: u32,
    since_last_frame: Option<Duration>,
) -> SendChoice {
    if queue_depth > MAX_QUEUED_PACKETS {
        return SendChoice::Skip;
    }
    let ack_limit = (fps as u64 / 4).max(8);
    let acks_behind = unacked_frames.is_some_and(|frames| frames > ack_limit);
    if acks_behind && since_last_frame.is_some_and(|since| since < IDLE_INTERVAL) {
        return SendChoice::Skip;
    }
    SendChoice::Send
}

/// The `Frame` packet for one access unit.
pub fn frame_packet(frame: &EncodedFrame) -> Vec<u8> {
    build_frame_packet(FramePacket {
        frame_meta: if frame.keyframe { FRAME_META_KEYFRAME } else { 0 },
        timestamp_100ns: Some(frame.timestamp_100ns),
        h264_bytes: &frame.data,
    })
}

/// The `Configure` packet that precedes a stream's first keyframe.
pub fn configure_packet(
    codec_id: CodecId,
    encoder_id: i32,
    width: u32,
    height: u32,
    host_size: (u32, u32),
) -> Vec<u8> {
    let (host_width, host_height) = if host_size.0 > 0 && host_size.1 > 0 {
        host_size
    } else {
        (width, height)
    };
    build_configure_packet(ConfigurePacket {
        width: width as i32,
        height: height as i32,
        host_width: host_width as i32,
        host_height: host_height as i32,
        encoder_id,
        codec_id: Some(codec_id as u8),
        codec_profile: 0,
        codec_level: 0,
        codec_flags: 0,
    })
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ---------------------------------------------------------------------------------------
// Per-device streams
// ---------------------------------------------------------------------------------------

#[derive(Clone)]
enum SinkKind {
    /// The device's connection in `host_transport`, looked up at every start.
    Transport,
    Custom(Arc<dyn FrameSink>),
}

struct Session {
    device_id: String,
    running: AtomicBool,
    finished: AtomicBool,
    keyframe_requested: AtomicBool,
    limits_dirty: AtomicBool,
    limits: Mutex<Option<DeviceLimits>>,
    signal: Arc<Signal>,
    sink: Arc<dyn FrameSink>,
    /// Shared by every stream of this device: serialises "is this still the device's
    /// stream?" with the send that follows, so a replaced stream cannot slip a frame in
    /// after its successor's `Configure`.
    gate: Arc<Mutex<()>>,
    status: Mutex<StreamStatus>,
    epoch: Mutex<Option<Instant>>,
    configures_sent: AtomicU64,
    frames_sent: AtomicU64,
    keyframes_sent: AtomicU64,
    keyframe_requests: AtomicU64,
    first_frame_order: AtomicU8,
}

impl Session {
    fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        self.signal.set();
    }

    /// Sends a packet unless this stream was stopped or replaced. `Ok(false)` means it was.
    fn send(&self, packet: &[u8]) -> Result<bool, String> {
        let _gate = lock(&self.gate);
        if !self.is_running() {
            return Ok(false);
        }
        self.sink.send(packet).map(|_| true)
    }

    fn counters(&self) -> StreamCounters {
        StreamCounters {
            configures_sent: self.configures_sent.load(Ordering::Relaxed),
            frames_sent: self.frames_sent.load(Ordering::Relaxed),
            keyframes_sent: self.keyframes_sent.load(Ordering::Relaxed),
            keyframe_requests: self.keyframe_requests.load(Ordering::Relaxed),
            configure_before_first_frame: order_flag(self.first_frame_order.load(Ordering::SeqCst)),
        }
    }

    /// The transport's active device is this one: the single-device session state follows
    /// this stream.
    fn is_focus(&self) -> bool {
        host_transport::active_device().as_deref() == Some(self.device_id.as_str())
    }
}

struct Entry {
    session: Option<Arc<Session>>,
    /// Parameters of the stream the user started and has not stopped. Kept while the stream
    /// is suspended by a lost connection, so it can be started again after the reconnect.
    resumable: Option<(StreamParams, SinkKind)>,
    last_error: Option<String>,
    last_status: Option<StreamStatus>,
    gate: Arc<Mutex<()>>,
}

fn registry() -> &'static Mutex<HashMap<String, Entry>> {
    static REGISTRY: OnceLock<Mutex<HashMap<String, Entry>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn live_session(entry: &Entry) -> Option<&Arc<Session>> {
    entry
        .session
        .as_ref()
        .filter(|session| session.is_running() && !session.finished.load(Ordering::SeqCst))
}

/// Streams that may run at once. `UBERDISPLAY_MAX_STREAMS` sets the default.
pub fn max_concurrent_streams() -> usize {
    match MAX_STREAMS.load(Ordering::SeqCst) {
        0 => std::env::var("UBERDISPLAY_MAX_STREAMS")
            .ok()
            .and_then(|value| value.trim().parse::<usize>().ok())
            .filter(|&value| value > 0)
            // The unit tests run their streams side by side in one process.
            .unwrap_or(if cfg!(test) { 64 } else { DEFAULT_MAX_STREAMS }),
        value => value,
    }
}

/// Refuses a new stream when `others` already run and that is the limit.
fn check_stream_limit(others: usize, limit: usize) -> Result<(), String> {
    if others >= limit {
        return Err(format!(
            "{others} streams are running, which is the maximum of {limit}; stop one first"
        ));
    }
    Ok(())
}

/// Sets how many streams may run at once (at least one). Running streams are not stopped.
pub fn set_max_concurrent_streams(limit: usize) {
    MAX_STREAMS.store(limit.max(1), Ordering::SeqCst);
}

/// Starts (or replaces) the stream to `device_id` over its connection and returns once the
/// first frame can be made. Fails, leaving nothing running for this device, when it is not
/// connected, the source or encoder cannot be opened, or the stream limit is reached.
pub fn start_device_stream(device_id: &str, params: StreamParams) -> Result<StreamInfo, String> {
    start_with(device_id, params, SinkKind::Transport)
}

/// As `start_device_stream`, sending to `sink` instead of the device's connection.
pub fn start_device_stream_on(
    device_id: &str,
    params: StreamParams,
    sink: Arc<dyn FrameSink>,
) -> Result<StreamInfo, String> {
    start_with(device_id, params, SinkKind::Custom(sink))
}

fn start_with(device_id: &str, params: StreamParams, kind: SinkKind) -> Result<StreamInfo, String> {
    let sink: Arc<dyn FrameSink> = match &kind {
        SinkKind::Custom(sink) => sink.clone(),
        SinkKind::Transport => match host_transport::stream_sender(device_id) {
            Some(sender) if sender.is_connected() => Arc::new(sender),
            _ => return Err("No client is connected".to_string()),
        },
    };
    if !sink.is_connected() {
        return Err("No client is connected".to_string());
    }

    let (session, previous) = {
        let mut registry = lock(registry());
        let others = registry
            .iter()
            .filter(|(id, entry)| id.as_str() != device_id && live_session(entry).is_some())
            .count();
        check_stream_limit(others, max_concurrent_streams())?;
        let entry = registry.entry(device_id.to_string()).or_insert_with(|| Entry {
            session: None,
            resumable: None,
            last_error: None,
            last_status: None,
            gate: Arc::new(Mutex::new(())),
        });
        let previous = entry.session.take();
        {
            let _gate = lock(&entry.gate);
            if let Some(previous) = &previous {
                previous.stop();
            }
        }
        let session = Arc::new(Session {
            device_id: device_id.to_string(),
            running: AtomicBool::new(true),
            finished: AtomicBool::new(false),
            keyframe_requested: AtomicBool::new(false),
            limits_dirty: AtomicBool::new(false),
            limits: Mutex::new(params.options.device.clone()),
            signal: Arc::new(Signal::new()),
            sink,
            gate: entry.gate.clone(),
            status: Mutex::new(StreamStatus {
                device_id: device_id.to_string(),
                state: "starting".to_string(),
                ..StreamStatus::default()
            }),
            epoch: Mutex::new(None),
            configures_sent: AtomicU64::new(0),
            frames_sent: AtomicU64::new(0),
            keyframes_sent: AtomicU64::new(0),
            keyframe_requests: AtomicU64::new(0),
            first_frame_order: AtomicU8::new(ORDER_NO_FRAME),
        });
        entry.session = Some(session.clone());
        entry.last_error = None;
        (session, previous)
    };
    // Let the stream being replaced release its encoder before the new one asks for one.
    if let Some(previous) = previous {
        let deadline = Instant::now() + Duration::from_secs(3);
        while !previous.finished.load(Ordering::SeqCst) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(2));
        }
    }

    let (ready_tx, ready_rx) = mpsc::channel();
    let thread_session = session.clone();
    let thread_params = params.clone();
    let spawned = thread::Builder::new()
        .name(format!("uberdisplay-stream-{device_id}"))
        .spawn(move || run_session(thread_session, thread_params, ready_tx));
    let outcome = match spawned {
        Ok(_) => match ready_rx.recv_timeout(START_TIMEOUT) {
            Ok(outcome) => outcome,
            Err(_) => Err("the stream did not start in time".to_string()),
        },
        Err(err) => {
            session.finished.store(true, Ordering::SeqCst);
            Err(format!("could not start the stream thread: {err}"))
        }
    };
    if outcome.is_err() {
        session.stop();
    }
    {
        let mut registry = lock(registry());
        if let Some(entry) = registry.get_mut(device_id) {
            let current = entry.session.as_ref().is_some_and(|live| Arc::ptr_eq(live, &session));
            if current {
                entry.last_error = outcome.as_ref().err().cloned();
                entry.resumable = outcome.is_ok().then(|| (params, kind));
                if outcome.is_err() {
                    entry.session = None;
                }
            }
        }
    }
    *lock(&LAST_ERROR) = outcome.as_ref().err().cloned();
    outcome
}

fn with_session<T>(device_id: &str, action: impl FnOnce(&Arc<Session>) -> T) -> Option<T> {
    let registry = lock(registry());
    registry.get(device_id).and_then(live_session).map(action)
}

/// Stops the device's stream for good: it is not started again after a reconnect. Returns
/// whether a stream was running. The stream winds down on its own thread; use
/// `wait_device_stream_stopped` to wait for that.
pub fn stop_device_stream(device_id: &str) -> bool {
    let mut registry = lock(registry());
    let Some(entry) = registry.get_mut(device_id) else { return false };
    entry.resumable = None;
    match entry.session.as_ref() {
        Some(session) => {
            let was_running = session.is_running();
            session.stop();
            was_running
        }
        None => false,
    }
}

/// Stops every stream for good.
pub fn stop_all_streams() {
    let mut registry = lock(registry());
    for entry in registry.values_mut() {
        entry.resumable = None;
        if let Some(session) = entry.session.as_ref() {
            session.stop();
        }
    }
}

/// Waits until the device's stream thread has released its source and encoder. True when it
/// has (or none was running).
pub fn wait_device_stream_stopped(device_id: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let done = {
            let registry = lock(registry());
            registry
                .get(device_id)
                .and_then(|entry| entry.session.as_ref())
                .map_or(true, |session| session.finished.load(Ordering::SeqCst))
        };
        if done {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

/// Stops the device's stream because its connection dropped, keeping the parameters so
/// `resume_device_after_reconnect` can start it again. Returns whether there is a stream to
/// resume.
pub fn suspend_device_for_reconnect(device_id: &str) -> bool {
    let mut registry = lock(registry());
    let Some(entry) = registry.get_mut(device_id) else { return false };
    if let Some(session) = entry.session.as_ref() {
        session.stop();
    }
    if entry.resumable.is_some() {
        if let Some(status) = entry.last_status.as_mut() {
            status.state = "suspended".to_string();
        }
    }
    entry.resumable.is_some()
}

/// Starts the device's suspended stream again on its new connection. `None` when no stream
/// was suspended (none was started, or it was stopped meanwhile).
pub fn resume_device_after_reconnect(device_id: &str) -> Option<Result<StreamInfo, String>> {
    let (params, kind) = lock(registry()).get(device_id)?.resumable.clone()?;
    Some(start_with(device_id, params, kind))
}

pub fn is_device_streaming(device_id: &str) -> bool {
    with_session(device_id, |_| ()).is_some()
}

/// Ids of the devices that have a stream running.
pub fn streaming_devices() -> Vec<String> {
    let registry = lock(registry());
    let mut ids: Vec<String> = registry
        .iter()
        .filter(|(_, entry)| live_session(entry).is_some())
        .map(|(id, _)| id.clone())
        .collect();
    ids.sort();
    ids
}

/// The status of the device's stream: live while it runs, else how it ended. `None` when
/// the device never had one.
pub fn device_stream_status(device_id: &str) -> Option<StreamStatus> {
    let registry = lock(registry());
    let entry = registry.get(device_id)?;
    match live_session(entry) {
        Some(session) => Some(lock(&session.status).clone()),
        None => entry.last_status.clone().or_else(|| {
            entry.last_error.as_ref().map(|error| StreamStatus {
                device_id: device_id.to_string(),
                state: "failed".to_string(),
                error: Some(error.clone()),
                ..StreamStatus::default()
            })
        }),
    }
}

/// The status of every device that has or had a stream.
pub fn stream_statuses() -> Vec<StreamStatus> {
    let ids: Vec<String> = lock(registry()).keys().cloned().collect();
    let mut statuses: Vec<StreamStatus> =
        ids.iter().filter_map(|id| device_stream_status(id)).collect();
    statuses.sort_by(|a, b| a.device_id.cmp(&b.device_id));
    statuses
}

/// What the device's running stream has put on the wire.
pub fn device_counters(device_id: &str) -> Option<StreamCounters> {
    with_session(device_id, |session| session.counters())
}

/// The instant the running stream's frame timestamps count from.
pub fn device_stream_epoch(device_id: &str) -> Option<Instant> {
    with_session(device_id, |session| *lock(&session.epoch)).flatten()
}

/// Why the device's last stream failed to start or stopped on its own, if it did.
pub fn device_last_error(device_id: &str) -> Option<String> {
    lock(registry()).get(device_id).and_then(|entry| entry.last_error.clone())
}

/// Asks the device's stream for a keyframe on its next frame. False when it has no stream.
pub fn request_device_keyframe(device_id: &str) -> bool {
    with_session(device_id, |session| {
        session.keyframe_requested.store(true, Ordering::SeqCst);
        session.signal.set();
    })
    .is_some()
}

/// Handles a `Command` from `device_id` that concerns its video stream. Returns true when
/// the command was one.
pub fn handle_device_command(device_id: &str, command_id: i32) -> bool {
    if command_id != COMMAND_REQUEST_KEYFRAME {
        return false;
    }
    KEYFRAME_REQUESTS.fetch_add(1, Ordering::Relaxed);
    with_session(device_id, |session| {
        session.keyframe_requests.fetch_add(1, Ordering::Relaxed);
        session.keyframe_requested.store(true, Ordering::SeqCst);
        session.signal.set();
    });
    true
}

/// Tells the device's stream what the device now reports about itself (a new refresh rate,
/// other decoder limits). The running stream re-evaluates its frame rate at once, without
/// restarting; a stream whose codec the device no longer decodes renegotiates. The limits
/// are also used when the stream is resumed. Returns whether the device has a stream.
pub fn update_device_limits(device_id: &str, limits: DeviceLimits) -> bool {
    let mut registry = lock(registry());
    let Some(entry) = registry.get_mut(device_id) else { return false };
    if let Some((params, _)) = entry.resumable.as_mut() {
        params.options.device = Some(limits.clone());
    }
    match live_session(entry) {
        Some(session) => {
            *lock(&session.limits) = Some(limits);
            session.limits_dirty.store(true, Ordering::SeqCst);
            session.signal.set();
            true
        }
        None => entry.resumable.is_some(),
    }
}

// ---------------------------------------------------------------------------------------
// The single-device commands: the transport's active device
// ---------------------------------------------------------------------------------------

fn focus() -> Option<String> {
    host_transport::active_device()
}

/// Asks the active device's stream for a keyframe. Harmless when nothing streams.
pub fn request_keyframe() {
    if let Some(device_id) = focus() {
        request_device_keyframe(&device_id);
    }
}

/// Handles a client `Command` from the active device. Returns true when it concerned the
/// video stream.
pub fn handle_client_command(command_id: i32) -> bool {
    match focus() {
        Some(device_id) => handle_device_command(&device_id, command_id),
        None => {
            if command_id == COMMAND_REQUEST_KEYFRAME {
                KEYFRAME_REQUESTS.fetch_add(1, Ordering::Relaxed);
                return true;
            }
            false
        }
    }
}

/// Whether the active device has a stream running.
pub fn is_streaming() -> bool {
    focus().is_some_and(|device_id| is_device_streaming(&device_id))
}

/// Why the last stream failed to start or stopped on its own, if it did.
pub fn last_error() -> Option<String> {
    focus()
        .and_then(|device_id| device_last_error(&device_id))
        .or_else(|| lock(&LAST_ERROR).clone())
}

/// Starts streaming to the active device and returns once the first frame can be made.
pub fn start_streaming(params: StreamParams) -> Result<StreamInfo, String> {
    let device_id = match focus() {
        Some(device_id) if host_transport::is_connected() => device_id,
        _ => {
            let error = "No client is connected".to_string();
            *lock(&LAST_ERROR) = Some(error.clone());
            return Err(error);
        }
    };
    start_device_stream(&device_id, params)
}

/// Stops the active device's stream for good.
pub fn stop_streaming() {
    if let Some(device_id) = focus() {
        stop_device_stream(&device_id);
    }
}

/// Suspends the active device's stream for a reconnect; see `suspend_device_for_reconnect`.
pub fn suspend_for_reconnect() -> bool {
    focus().is_some_and(|device_id| suspend_device_for_reconnect(&device_id))
}

/// Resumes the active device's stream; see `resume_device_after_reconnect`.
pub fn resume_after_reconnect() -> Option<Result<StreamInfo, String>> {
    resume_device_after_reconnect(&focus()?)
}

// ---------------------------------------------------------------------------------------
// The stream thread
// ---------------------------------------------------------------------------------------

/// The host's encoders, enumerated at most every ten seconds.
fn cached_host_encoders() -> Vec<HostEncoder> {
    static CACHE: Mutex<Option<(Instant, Vec<HostEncoder>)>> = Mutex::new(None);
    let mut cache = lock(&CACHE);
    match cache.as_ref() {
        Some((at, encoders)) if at.elapsed() < Duration::from_secs(10) => encoders.clone(),
        _ => {
            let encoders = crate::negotiate::host_encoders();
            *cache = Some((Instant::now(), encoders.clone()));
            encoders
        }
    }
}

enum Feed {
    Hub {
        subscription: Subscription,
        last_seq: u64,
        #[cfg(windows)]
        scaler: Option<crate::gpu::GpuScaler>,
        scratch: Vec<u8>,
        failing_since: Option<Instant>,
    },
    Pattern {
        pattern: TestPattern,
        started: bool,
    },
}

struct Pipeline {
    feed: Feed,
    encoder: MfEncoder,
    config: EncoderConfig,
    #[cfg(windows)]
    gpu: Option<Arc<crate::gpu::GpuDevice>>,
    nv12: Vec<u8>,
    geometry: Placement,
    codec: CodecId,
    rate: RateDecision,
    /// The rate wanted before the encoder was asked: what the rate returns to if the
    /// encoder turns out not to be the limit.
    wanted_fps: u32,
    source_hz: Option<u32>,
    bitrate: BitrateDecision,
    frame_ms: Option<f32>,
    info: StreamInfo,
}

fn open_encoder(config: &EncoderConfig, pipeline_gpu: &PipelineGpu) -> Result<MfEncoder, String> {
    #[cfg(windows)]
    {
        MfEncoder::open(config.clone(), pipeline_gpu.as_ref())
    }
    #[cfg(not(windows))]
    {
        let _ = pipeline_gpu;
        MfEncoder::new(config.clone())
    }
}

#[cfg(windows)]
type PipelineGpu = Option<Arc<crate::gpu::GpuDevice>>;
#[cfg(not(windows))]
type PipelineGpu = Option<()>;

fn rate_inputs(
    params: &StreamParams,
    device: Option<&DeviceLimits>,
    codec: CodecId,
    source_hz: Option<u32>,
    encoder_sustainable_fps: Option<u32>,
) -> RateInputs {
    RateInputs {
        requested: (params.fps > 0).then_some(params.fps),
        manual_max: params.options.manual_max_fps,
        device_max_hz: device.and_then(|device| device.max_refresh_hz),
        decoder_max_fps: device.and_then(|device| device.decoder_max_fps(codec)),
        source_hz,
        encoder_sustainable_fps,
    }
}

fn bitrate_request(params: &StreamParams) -> BitrateRequest {
    BitrateRequest {
        preset: params.options.preset,
        quality: params.options.quality.unwrap_or(70),
        bitrate_kbps: (params.bitrate_kbps > 0).then_some(params.bitrate_kbps),
        bits_per_pixel: params.options.bits_per_pixel,
        max_bitrate_kbps: params.options.max_bitrate_kbps,
        min_bitrate_kbps: params.options.min_bitrate_kbps,
    }
}

fn open_pipeline(session: &Session, params: &StreamParams) -> Result<Pipeline, String> {
    let (width, height) = (even(params.width), even(params.height));
    if width < 16 || height < 16 {
        return Err(format!(
            "session size {}x{} is too small to encode",
            params.width, params.height
        ));
    }
    let device = lock(&session.limits).clone();
    let options = &params.options;
    let mut status = StreamStatus {
        device_id: session.device_id.clone(),
        state: "streaming".to_string(),
        restarts: lock(&session.status).restarts,
        requested_fps: params.fps,
        manual_max_fps: options.manual_max_fps && params.fps > 0,
        keyframe_interval: params.keyframe_interval,
        ..StreamStatus::default()
    };

    // The source.
    let key = match (&options.custom_source, params.source) {
        (Some(custom), _) => Some(SourceKey::Named(custom.name.clone())),
        (None, FrameSource::Display) => Some(SourceKey::Display(params.display_target_id.clone())),
        (None, FrameSource::GpuPattern) => {
            let (pattern_width, pattern_height) = options.pattern_size.unwrap_or((width, height));
            let hz = options.pattern_hz.unwrap_or(if params.fps > 0 { params.fps } else { DEFAULT_FPS });
            Some(SourceKey::GpuPattern { width: pattern_width, height: pattern_height, hz })
        }
        (None, FrameSource::TestPattern | FrameSource::LabelledTestPattern) => None,
    };
    let mut pipeline_gpu: PipelineGpu = None;
    let (mut feed, geometry, source_hz) = match key {
        Some(key) => {
            let subscription = match &options.custom_source {
                Some(custom) => {
                    let factory = custom.factory.clone();
                    capture_hub::subscribe_with(&key, session.signal.clone(), move || factory())?
                }
                None => capture_hub::subscribe(&key, session.signal.clone())?,
            };
            let first = subscription.wait_first(Duration::from_secs(5))?;
            let info = subscription.info();
            let captured = (first.width, first.height);
            let geometry = match &options.plan {
                Some(plan) if (plan.frame_width, plan.frame_height) == (width, height) => {
                    let (placement, note) = Placement::from_plan(plan, captured);
                    if let Some(note) = note {
                        crate::event_log::info(Some(session.device_id.as_str()), "stream.crop.rescaled", note);
                    }
                    placement
                }
                _ => Placement::with_crop(captured, options.crop, (width, height), options.stretch),
            };
            status.source = match &key {
                SourceKey::Display(Some(name)) => name.clone(),
                SourceKey::Display(None) => "primary display".to_string(),
                SourceKey::GpuPattern { width, height, hz } => format!("GPU pattern {width}x{height} at {hz} Hz"),
                SourceKey::Named(name) => name.clone(),
            };
            status.capture_path = info.path.clone();
            status.capture_adapter = info.adapter.clone();
            #[cfg(windows)]
            let scaler = match &first.picture {
                Picture::Gpu { gpu, .. } => {
                    pipeline_gpu = Some(gpu.clone());
                    None
                }
                Picture::Cpu(_) => None,
            };
            let feed = Feed::Hub {
                subscription,
                last_seq: 0,
                #[cfg(windows)]
                scaler,
                scratch: Vec::new(),
                failing_since: None,
            };
            (feed, geometry, (info.refresh_hz > 0).then_some(info.refresh_hz))
        }
        None => {
            let pattern = if params.source == FrameSource::LabelledTestPattern {
                TestPattern::labelled(width, height)?
            } else {
                TestPattern::new(width, height)?
            };
            status.source = "test pattern".to_string();
            status.capture_path = "Test pattern".to_string();
            let geometry = Placement::whole((width, height), (width, height));
            (Feed::Pattern { pattern, started: false }, geometry, None)
        }
    };
    status.geometry = geometry;
    status.source_hz = source_hz;

    // The codec.
    let decision = if options.negotiate_codec {
        let limits = device.clone().unwrap_or_default();
        negotiate_codec(&cached_host_encoders(), &limits, width, height, options.codec_override)?
    } else {
        crate::negotiate::CodecDecision {
            codec: params.codec_id,
            origin: Origin::Override,
            reason: format!("{} as negotiated for the session", codec_name(params.codec_id)),
            ranked: vec![params.codec_id],
            rejected: Vec::new(),
        }
    };
    status.codec_rejected = decision.rejected.clone();

    // The encoder: opened for the rate everything else allows, and timed. When the best
    // codec's encoder cannot hold that rate and another codec's can, the other is used.
    let bitrate_request = bitrate_request(params);
    let period_frames = |fps: u32| {
        let period = keyframe_period(params.keyframe_interval, fps);
        ((period.as_secs_f64() * fps as f64).round() as u32).saturating_mul(8)
    };
    let mut encoder_rejected = Vec::new();
    let mut encoder_origin = if options.encoder_name.is_some() || params.encoder_preference != EncoderPreference::Auto {
        Origin::Override
    } else {
        Origin::Automatic
    };
    let mut chosen: Option<(CodecId, MfEncoder, u32)> = None;
    let mut last_error = None;
    for &codec in &decision.ranked {
        let wanted = decide_rate(rate_inputs(params, device.as_ref(), codec, source_hz, None)).fps;
        let mut config = EncoderConfig {
            codec,
            width,
            height,
            fps: wanted,
            bitrate_kbps: decide_bitrate(codec, width, height, wanted, &bitrate_request).target_kbps,
            // The loop forces keyframes on the wall clock; the encoder's own interval is
            // only a backstop behind that.
            gop_frames: period_frames(wanted),
            preference: params.encoder_preference,
            allow_lower_fps: true,
            encoder_name: options.encoder_name.clone(),
            adapter_luid: None,
            tuning: Default::default(),
        };
        let mut opened = open_encoder(&config, &pipeline_gpu);
        if let (Err(err), Some(name)) = (&opened, &options.encoder_name) {
            encoder_rejected.push(format!("\"{name}\" as requested: {err}"));
            encoder_origin = Origin::Fallback;
            config.encoder_name = None;
            opened = open_encoder(&config, &pipeline_gpu);
        }
        if let (Err(err), true) = (&opened, params.encoder_preference != EncoderPreference::Auto) {
            // A hardware- or software-only request that cannot be met: any encoder.
            encoder_rejected.push(format!("{:?} encoder as requested: {err}", params.encoder_preference));
            encoder_origin = Origin::Fallback;
            config.preference = EncoderPreference::Auto;
            opened = open_encoder(&config, &pipeline_gpu);
        }
        match opened {
            Ok(encoder) => {
                let sustained = encoder.report().fps;
                let better = chosen.as_ref().map_or(true, |(_, _, best)| sustained > *best);
                if !better {
                    encoder_rejected.push(format!(
                        "{} with {}: sustains {sustained} fps, no more than the first choice",
                        codec_name(codec),
                        encoder.name()
                    ));
                    continue;
                }
                if let Some((previous_codec, previous, previous_fps)) = chosen.take() {
                    encoder_rejected.push(format!(
                        "{} with {}: sustains {previous_fps} of {wanted} fps",
                        codec_name(previous_codec),
                        previous.name()
                    ));
                }
                let enough = sustained >= wanted;
                chosen = Some((codec, encoder, wanted));
                if let Some(entry) = chosen.as_mut() {
                    entry.2 = sustained;
                }
                if enough {
                    break;
                }
            }
            Err(err) => {
                encoder_rejected.push(format!("{}: {err}", codec_name(codec)));
                last_error = Some(err);
            }
        }
    }
    let Some((codec, mut encoder, _)) = chosen else {
        return Err(last_error.unwrap_or_else(|| "no encoder could be opened".to_string()));
    };
    let report = encoder.report().clone();
    let wanted = decide_rate(rate_inputs(params, device.as_ref(), codec, source_hz, None));
    let sustainable = (report.fps < wanted.fps).then_some(report.fps);
    let rate = decide_rate(rate_inputs(params, device.as_ref(), codec, source_hz, sustainable));
    let bitrate = decide_bitrate(codec, width, height, rate.fps, &bitrate_request);
    if bitrate.target_kbps != encoder.config().bitrate_kbps {
        encoder.set_bitrate(bitrate.target_kbps);
    }
    let config = EncoderConfig { bitrate_kbps: bitrate.target_kbps, ..encoder.config().clone() };

    status.codec = codec_name(codec).to_string();
    status.codec_origin = Some(decision.origin);
    status.codec_reason = if codec == decision.codec {
        decision.reason.clone()
    } else {
        format!(
            "{} holds the frame rate here and {} does not ({})",
            codec_name(codec),
            codec_name(decision.codec),
            decision.reason
        )
    };
    status.encoder = encoder.name().to_string();
    status.hardware_encoder = encoder.is_hardware();
    status.encoder_adapter = cached_host_encoders()
        .iter()
        .find(|known| known.hardware && known.codec == codec && known.name == encoder.name())
        .and_then(|known| known.adapter.clone())
        .filter(|_| encoder.is_hardware());
    status.encoder_origin = Some(encoder_origin);
    status.encoder_reason = match (&report.hardware_fallback, report.selection.is_empty()) {
        (Some(fallback), _) => format!("software: {fallback}"),
        (None, false) => report.selection.clone(),
        (None, true) => "the only candidate".to_string(),
    };
    status.encoder_rejected = encoder_rejected;
    status.target_fps = rate.fps;
    status.limited_by = Some(rate.limited_by);
    status.rate_note = report.rate_note.clone().filter(|_| rate.limited_by == RateLimit::Encoder);
    status.device_max_hz = device.as_ref().and_then(|device| device.max_refresh_hz);
    status.decoder_max_fps = device.as_ref().and_then(|device| device.decoder_max_fps(codec));
    status.encoder_sustainable_fps = sustainable;
    status.target_bitrate_kbps = bitrate.target_kbps;
    status.min_bitrate_kbps = bitrate.min_kbps;
    status.max_bitrate_kbps = bitrate.max_kbps;
    status.bitrate_origin = Some(bitrate.origin);
    status.bitrate_reason = bitrate.reason.clone();
    status.bitrate_kbps = bitrate.target_kbps;

    // How pictures reach the encoder.
    status.pipeline = match &mut feed {
        Feed::Pattern { .. } => "generated NV12".to_string(),
        #[cfg(windows)]
        Feed::Hub { scaler, .. } => match &pipeline_gpu {
            Some(gpu) => {
                *scaler = Some(crate::gpu::GpuScaler::with_placement(gpu, &geometry, rate.fps)?);
                if encoder.accepts_textures() {
                    "GPU zero-copy".to_string()
                } else {
                    "GPU scale, NV12 readback".to_string()
                }
            }
            None => "CPU convert".to_string(),
        },
        #[cfg(not(windows))]
        Feed::Hub { .. } => "CPU convert".to_string(),
    };
    if let Feed::Hub { subscription, .. } = &feed {
        status.capture_subscribers = subscription.stats().subscribers;
    }

    let info = StreamInfo {
        width,
        height,
        fps: rate.fps,
        display_refresh_hz: source_hz.unwrap_or(0),
        bitrate_kbps: bitrate.target_kbps,
        encoder: status.encoder.clone(),
        hardware_encoder: status.hardware_encoder,
        encoder_note: status.encoder_reason.clone(),
        capture_path: status.capture_path.clone(),
        capture_scale: geometry.describe(),
        codec,
        status: status.clone(),
    };
    {
        let mut live = lock(&session.status);
        let keep = (live.frames_sent, live.keyframes_sent, live.frames_acked, live.frames_skipped, live.keyframe_requests);
        *live = status;
        (live.frames_sent, live.keyframes_sent, live.frames_acked, live.frames_skipped, live.keyframe_requests) = keep;
    }
    Ok(Pipeline {
        feed,
        encoder,
        config,
        #[cfg(windows)]
        gpu: pipeline_gpu,
        nv12: vec![0u8; nv12_len(width, height)],
        geometry,
        codec,
        rate,
        wanted_fps: wanted.fps,
        source_hz,
        bitrate,
        frame_ms: report.frame_ms,
        info,
    })
}

/// Why the frame loop ended.
enum Exit {
    /// Stopped or replaced from outside.
    Stopped,
    /// The connection went away.
    Disconnected,
    /// The source changed shape, or the device's limits changed what is negotiated: open
    /// the pipeline again.
    Reopen,
    Failed(String),
}

fn run_session(
    session: Arc<Session>,
    params: StreamParams,
    ready: mpsc::Sender<Result<StreamInfo, String>>,
) {
    let _resolution = TimerResolution::acquire();
    timing::raise_thread_priority();
    let mut ready = Some(ready);
    let mut restarts: Vec<Instant> = Vec::new();
    let restart_allowed = |restarts: &mut Vec<Instant>| {
        let now = Instant::now();
        restarts.retain(|at| now.saturating_duration_since(*at) < RESTART_WINDOW);
        restarts.push(now);
        restarts.len() <= MAX_RESTARTS
    };
    let exit = loop {
        if !session.is_running() {
            break Exit::Stopped;
        }
        let failure = match open_pipeline(&session, &params) {
            Ok(pipeline) => {
                if session.is_focus() {
                    session_state::update_backend(pipeline.encoder.backend());
                }
                if let Some(ready) = ready.take() {
                    let _ = ready.send(Ok(pipeline.info.clone()));
                }
                match stream_frames(&session, &params, pipeline) {
                    Exit::Reopen => continue,
                    Exit::Failed(error) => error,
                    other => break other,
                }
            }
            Err(error) => {
                if let Some(ready) = ready.take() {
                    let _ = ready.send(Err(error.clone()));
                    break Exit::Failed(error);
                }
                error
            }
        };
        // The stream broke on its own: bring this one back, a few times, with a pause that
        // grows. Other devices' streams are not touched.
        if !restart_allowed(&mut restarts) {
            break Exit::Failed(failure);
        }
        {
            let mut status = lock(&session.status);
            status.state = "restarting".to_string();
            status.error = Some(failure);
            status.restarts += 1;
        }
        let pause = Duration::from_millis(200 * (1 << restarts.len().min(4)) as u64);
        let until = Instant::now() + pause;
        while session.is_running() && Instant::now() < until {
            session.signal.wait_until(until);
        }
    };
    finish(&session, exit);
}

fn finish(session: &Arc<Session>, exit: Exit) {
    let focus = session.is_focus();
    let mut registry = lock(registry());
    let mut status = lock(&session.status).clone();
    status.fps = 0.0;
    status.actual_bitrate_kbps = 0;
    let current = registry
        .get(&session.device_id)
        .and_then(|entry| entry.session.as_ref())
        .is_some_and(|live| Arc::ptr_eq(live, session));
    session.running.store(false, Ordering::SeqCst);
    if current {
        if let Some(entry) = registry.get_mut(&session.device_id) {
            match exit {
                Exit::Failed(error) => {
                    // A stream that broke for good is not brought back by a reconnect.
                    entry.resumable = None;
                    entry.last_error = Some(error.clone());
                    status.state = "failed".to_string();
                    status.error = Some(error);
                    if focus {
                        session_state::update_lifecycle(SessionLifecycle::Error);
                    }
                }
                _ => {
                    status.state =
                        if entry.resumable.is_some() { "suspended" } else { "stopped" }.to_string();
                    status.error = None;
                }
            }
            entry.last_status = Some(status);
            entry.session = None;
        }
        if focus {
            session_state::reset_stats();
        }
    }
    drop(registry);
    session.finished.store(true, Ordering::SeqCst);
}

/// How long an encode call waits for its frame to come out: most of a frame interval. An
/// encoder that fits the interval then delivers every frame at once (no added delay); one
/// that does not is fed on time all the same and delivers one call later.
fn output_wait(interval: Duration) -> Duration {
    interval.mul_f32(0.85)
}

/// Per-second measurements.
#[derive(Default)]
struct Window {
    frames: u32,
    /// Pictures given to the encoder.
    encoded: u32,
    bytes: u64,
    encode: Duration,
    convert: Duration,
    latency: Duration,
    latency_frames: u32,
}

/// What the adaptive controller is told at its next update.
#[derive(Default)]
struct AdaptiveWindow {
    skipped: u32,
    encode: Duration,
    frames: u32,
}

fn stream_frames(session: &Session, params: &StreamParams, pipeline: Pipeline) -> Exit {
    let Pipeline {
        mut feed,
        mut encoder,
        mut config,
        #[cfg(windows)]
        gpu,
        mut nv12,
        geometry,
        codec,
        rate,
        wanted_fps,
        source_hz,
        bitrate,
        frame_ms,
        info,
    } = pipeline;
    #[cfg(windows)]
    let encoder_gpu: PipelineGpu = gpu;
    #[cfg(not(windows))]
    let encoder_gpu: PipelineGpu = None;
    let sink = &session.sink;
    let threads = conversion_threads();

    let configure = configure_packet(
        codec,
        params.encoder_id,
        info.width,
        info.height,
        (geometry.source_width, geometry.source_height),
    );
    session.first_frame_order.store(ORDER_NO_FRAME, Ordering::SeqCst);
    FIRST_FRAME_ORDER.store(ORDER_NO_FRAME, Ordering::SeqCst);
    let configure_sent = match session.send(&configure) {
        Ok(true) => {
            CONFIGURES_SENT.fetch_add(1, Ordering::Relaxed);
            session.configures_sent.fetch_add(1, Ordering::Relaxed);
            true
        }
        Ok(false) => return Exit::Stopped,
        Err(_) => return Exit::Disconnected,
    };

    let start = Instant::now();
    *lock(&session.epoch) = Some(start);
    // The stream's own rate (what the limits allow) and the rate it runs at now (which the
    // adaptive controller may hold lower).
    let mut base_rate = rate;
    let mut fps = rate.fps;
    let mut pacer = FramePacer::new(fps, start);
    let mut interval = pacer.interval();
    let mut keyframes = KeyframeSchedule::new(keyframe_period(params.keyframe_interval, fps));
    let mut controller = Controller::new(AdaptiveConfig {
        target_kbps: bitrate.target_kbps,
        min_kbps: bitrate.min_kbps,
        max_kbps: bitrate.max_kbps,
        base_fps: fps,
    });
    let mut bitrate_adjustable = true;
    // A frame the encoder has not finished when the next picture is nearly due comes out
    // with the next call instead of holding that picture up.
    encoder.set_output_wait(output_wait(interval));
    // The forced keyframe that has not come out yet: its timestamp, and whether a device
    // asked for it.
    let mut forced: Option<(u64, bool)> = None;

    let mut last_sent: Option<Instant> = None;
    let mut last_timestamp = 0u64;
    let mut repeats_left = 0u32;
    let mut encode_errors = 0u32;
    let mut ignored_keyframes = 0u32;
    let mut frames_sent = 0u64;
    let mut frames_acked = 0u64;
    let mut acks_seen = false;
    let mut keyframes_sent = 0u64;
    let mut frames_skipped = 0u64;
    let mut last_frame_bytes = 0u32;
    let mut window_started = Instant::now();
    let mut window = Window::default();
    let mut adaptive = AdaptiveWindow::default();

    loop {
        if !session.is_running() {
            return Exit::Stopped;
        }
        if !sink.is_connected() {
            return Exit::Disconnected;
        }

        // The device reported new limits: the frame rate follows at once.
        if session.limits_dirty.swap(false, Ordering::SeqCst) {
            let device = lock(&session.limits).clone();
            if let Some(device) = device.as_ref() {
                let decodes = device.codec_mask.map_or(true, |mask| mask & crate::codec::codec_mask(codec) != 0);
                if !decodes {
                    return Exit::Reopen;
                }
            }
            let open = decide_rate(rate_inputs(params, device.as_ref(), codec, source_hz, None));
            let sustainable = frame_ms
                .map(|ms| sustainable_rate(open.fps, ms))
                .filter(|&sustained| sustained < open.fps);
            let decided = decide_rate(rate_inputs(params, device.as_ref(), codec, source_hz, sustainable));
            if decided != base_rate {
                base_rate = decided;
                controller.set_base_fps(decided.fps);
                fps = controller.fps();
                pacer.set_fps(fps);
                interval = pacer.interval();
                encoder.set_output_wait(output_wait(interval));
                keyframes = KeyframeSchedule {
                    period: keyframe_period(params.keyframe_interval, fps),
                    last: keyframes.last,
                };
            }
            let mut status = lock(&session.status);
            status.target_fps = fps;
            status.limited_by = Some(base_rate.limited_by);
            status.device_max_hz = device.as_ref().and_then(|device| device.max_refresh_hz);
            status.decoder_max_fps = device.as_ref().and_then(|device| device.decoder_max_fps(codec));
            status.encoder_sustainable_fps = sustainable;
            let _ = wanted_fps;
        }

        let now = Instant::now();
        // Adapt to the link and the encoder. Done here, before the wait, so that it also
        // happens while pictures are being skipped.
        if !params.options.fixed_rate && controller.due(now) {
            let feedback = Feedback {
                unacked_frames: acks_seen.then(|| frames_sent.saturating_sub(frames_acked) as u32),
                backlog: Duration::ZERO,
                skipped: adaptive.skipped,
                encode_ms: if adaptive.frames == 0 {
                    0.0
                } else {
                    adaptive.encode.as_secs_f32() * 1000.0 / adaptive.frames as f32
                },
            };
            adaptive = AdaptiveWindow::default();
            let decision = controller.update(now, feedback);
            if decision.bitrate_changed && bitrate_adjustable {
                if encoder.set_bitrate(decision.bitrate_kbps) {
                    config.bitrate_kbps = decision.bitrate_kbps;
                } else {
                    // This encoder takes its bitrate only when it is opened.
                    bitrate_adjustable = false;
                }
            }
            if decision.fps_changed {
                fps = decision.fps;
                pacer.set_fps(fps);
                interval = pacer.interval();
                encoder.set_output_wait(output_wait(interval));
                keyframes = KeyframeSchedule {
                    period: keyframe_period(params.keyframe_interval, fps),
                    last: keyframes.last,
                };
            }
            if decision.bitrate_changed || decision.fps_changed {
                let mut status = lock(&session.status);
                status.bitrate_kbps = config.bitrate_kbps;
                status.target_fps = fps;
                status.limited_by = Some(if controller.link_limits_fps() {
                    RateLimit::Link
                } else if controller.encoder_limits_fps() {
                    RateLimit::Encoder
                } else {
                    base_rate.limited_by
                });
            }
        }

        let acks = sink.take_acks(params.encoder_id) as u64;
        if acks > 0 {
            acks_seen = true;
            frames_acked = frames_acked.saturating_add(acks);
        }
        let keyframe_wanted = session.keyframe_requested.load(Ordering::SeqCst);
        let resend_at = last_sent.map(|sent| sent + resend_delay(repeats_left, interval));

        // Wait for a new picture, the moment the held one has to go out again, or a request.
        let (is_new, captured_at) = match &mut feed {
            Feed::Pattern { pattern, started } => {
                let slot = pacer.next_slot();
                if now < slot {
                    timing::sleep_until(slot.min(now + Duration::from_millis(50)));
                    if Instant::now() < slot {
                        continue;
                    }
                }
                if *started {
                    pattern.advance();
                }
                *started = true;
                (true, Instant::now())
            }
            Feed::Hub { subscription, last_seq, failing_since, .. } => {
                let latest = subscription.latest();
                let fresh = latest.as_ref().is_some_and(|frame| frame.seq != *last_seq);
                let resend_due = resend_at.map_or(latest.is_some(), |at| now >= at);
                match subscription.error() {
                    Some(error) => {
                        let since = *failing_since.get_or_insert(now);
                        if now.saturating_duration_since(since) > CAPTURE_FAILURE_LIMIT {
                            return Exit::Failed(format!("capture failed: {error}"));
                        }
                    }
                    None => *failing_since = None,
                }
                if latest.is_none() || (!fresh && !resend_due && !keyframe_wanted) {
                    let until = resend_at.unwrap_or(now + IDLE_INTERVAL).min(now + Duration::from_millis(100));
                    session.signal.wait_until(until);
                    continue;
                }
                // The frame-rate cap. The newest picture is taken after the wait, so the
                // stream is never more than one picture behind its source. A source that is
                // no faster than the stream paces it by itself: its pictures go out as they
                // arrive, without waiting for a slot.
                let slot = pacer.next_slot();
                let source_paced = fresh && source_hz.is_some_and(|hz| hz <= fps);
                if now < slot && !source_paced {
                    timing::sleep_until(slot.min(now + Duration::from_millis(50)));
                    if Instant::now() < slot {
                        continue;
                    }
                }
                let Some(frame) = subscription.latest() else { continue };
                if (frame.width, frame.height) != (geometry.source_width, geometry.source_height) {
                    // The display changed mode.
                    return Exit::Reopen;
                }
                let is_new = frame.seq != *last_seq;
                *last_seq = frame.seq;
                (is_new, frame.captured_at)
            }
        };

        // Back-pressure: while the link is busy with earlier frames this picture is dropped,
        // not queued; the next one is newer.
        let slot_start = Instant::now();
        let unacked = acks_seen.then(|| frames_sent.saturating_sub(frames_acked));
        let since_last = last_sent.map(|sent| slot_start.saturating_duration_since(sent));
        if send_choice(sink.queue_depth(), unacked, fps, since_last) == SendChoice::Skip {
            frames_skipped += 1;
            adaptive.skipped += 1;
            if let Feed::Hub { last_seq, .. } = &mut feed {
                // Look at this picture again if nothing newer comes.
                *last_seq = 0;
            }
            timing::sleep_until(slot_start + interval.min(Duration::from_millis(4)));
            continue;
        }
        pacer.mark(slot_start);

        // One forced keyframe at a time: a request that comes while one is on its way out
        // of the encoder is served by that one.
        let requested = session.keyframe_requested.swap(false, Ordering::SeqCst);
        let force_keyframe = forced.is_none() && (requested || keyframes.due(slot_start));
        // Timestamps are the pictures' capture times on the stream's clock, in 100 ns
        // units, and strictly increasing.
        let stamp_at = if is_new { captured_at.max(start) } else { slot_start };
        let timestamp_100ns =
            ((stamp_at.saturating_duration_since(start).as_nanos() / 100) as u64).max(last_timestamp + 1);
        last_timestamp = timestamp_100ns;

        let mut convert_time = Duration::ZERO;
        let encoded = match &mut feed {
            Feed::Pattern { pattern, .. } => encoder.encode(pattern.frame(), timestamp_100ns, force_keyframe),
            Feed::Hub { subscription, scratch, #[cfg(windows)] scaler, .. } => {
                let Some(frame) = subscription.latest() else { continue };
                match &frame.picture {
                    #[cfg(windows)]
                    Picture::Gpu { texture, gpu: frame_gpu } => {
                        let same_device = encoder_gpu.as_ref().is_some_and(|gpu| Arc::ptr_eq(gpu, frame_gpu));
                        let Some(scaler) = scaler.as_mut().filter(|_| same_device) else {
                            // The capture was reopened on another device.
                            return Exit::Reopen;
                        };
                        match scaler.convert(&texture.0) {
                            Ok(converted) => {
                                if encoder.accepts_textures() {
                                    convert_time = slot_start.elapsed();
                                    encoder.encode_input(
                                        EncoderInput::Texture(&converted),
                                        timestamp_100ns,
                                        force_keyframe,
                                    )
                                } else {
                                    match scaler.read_back(&converted, &mut nv12) {
                                        Ok(()) => {
                                            convert_time = slot_start.elapsed();
                                            encoder.encode(&nv12, timestamp_100ns, force_keyframe)
                                        }
                                        Err(err) => Err(err),
                                    }
                                }
                            }
                            Err(err) => Err(err),
                        }
                    }
                    Picture::Cpu(pixels) => {
                        let view = BgraView {
                            data: pixels,
                            pitch: frame.width as usize * 4,
                            width: frame.width,
                            height: frame.height,
                        };
                        match bgra_to_nv12_placed(view, None, &geometry, &mut nv12, scratch, threads) {
                            Ok(()) => {
                                convert_time = slot_start.elapsed();
                                encoder.encode(&nv12, timestamp_100ns, force_keyframe)
                            }
                            Err(err) => Err(err),
                        }
                    }
                }
            }
        };
        let frames = match encoded {
            Ok(frames) => {
                encode_errors = 0;
                frames
            }
            Err(err) => {
                if requested {
                    session.keyframe_requested.store(true, Ordering::SeqCst);
                }
                forced = None;
                encode_errors += 1;
                if encode_errors < ENCODE_ERRORS_BEFORE_REOPEN {
                    continue;
                }
                // A hardware encoder that keeps failing gives way to the software one.
                if encoder.is_hardware() && params.encoder_preference == EncoderPreference::Auto {
                    config.preference = EncoderPreference::Software;
                    config.encoder_name = None;
                }
                config.allow_lower_fps = false;
                drop(encoder);
                match open_encoder(&config, &encoder_gpu) {
                    Ok(reopened) => {
                        encoder = reopened;
                        encoder.set_output_wait(output_wait(interval));
                        if session.is_focus() {
                            session_state::update_backend(encoder.backend());
                        }
                        let mut status = lock(&session.status);
                        status.encoder = encoder.name().to_string();
                        status.hardware_encoder = encoder.is_hardware();
                        status.encoder_reason = format!("reopened after: {err}");
                        if status.pipeline.starts_with("GPU") {
                            status.pipeline = if encoder.accepts_textures() {
                                "GPU zero-copy".to_string()
                            } else {
                                "GPU scale, NV12 readback".to_string()
                            };
                        }
                        encode_errors = 0;
                        continue;
                    }
                    Err(reopen_err) => {
                        return Exit::Failed(format!("{err}; reopening failed: {reopen_err}"));
                    }
                }
            }
        };
        let encode_time = slot_start.elapsed();
        if force_keyframe {
            forced = Some((timestamp_100ns, requested));
        }
        // The picture is with the encoder; its frame may come out now or with the next call.
        last_sent = Some(slot_start);
        repeats_left = if is_new { FLUSH_REPEATS } else { repeats_left.saturating_sub(1) };
        window.encode += encode_time;
        window.convert += convert_time;
        window.encoded += 1;
        adaptive.encode += encode_time;
        adaptive.frames += 1;

        let mut frame_data = Vec::new();
        for frame in frames {
            match session.send(&frame_packet(&frame)) {
                Ok(true) => {}
                Ok(false) => return Exit::Stopped,
                Err(_) => return Exit::Disconnected,
            }
            if frames_sent == 0 {
                let order = if configure_sent { ORDER_CONFIGURE_FIRST } else { ORDER_FRAME_FIRST };
                session.first_frame_order.store(order, Ordering::SeqCst);
                FIRST_FRAME_ORDER.store(order, Ordering::SeqCst);
            }
            // Did the forced keyframe come out as one?
            if forced.is_some_and(|(at, _)| frame.timestamp_100ns >= at) {
                let was_requested = forced.take().is_some_and(|(_, requested)| requested);
                if frame.keyframe {
                    ignored_keyframes = 0;
                } else {
                    if was_requested {
                        session.keyframe_requested.store(true, Ordering::SeqCst);
                    }
                    ignored_keyframes += 1;
                }
            }
            let pictured_at = start + Duration::from_nanos(frame.timestamp_100ns.saturating_mul(100));
            window.latency += Instant::now().saturating_duration_since(pictured_at);
            window.latency_frames += 1;
            if frame.keyframe {
                keyframes.mark(slot_start);
                keyframes_sent += 1;
                KEYFRAMES_SENT.fetch_add(1, Ordering::Relaxed);
                session.keyframes_sent.fetch_add(1, Ordering::Relaxed);
            }
            FRAMES_SENT.fetch_add(1, Ordering::Relaxed);
            session.frames_sent.fetch_add(1, Ordering::Relaxed);
            frames_sent += 1;
            window.frames += 1;
            window.bytes += frame.data.len() as u64;
            last_frame_bytes = frame.data.len() as u32;
            frame_data = frame.data;
        }
        // The output buffer goes back to the encoder: no allocation per frame.
        if !frame_data.is_empty() {
            encoder.recycle(frame_data);
        }
        if ignored_keyframes >= IGNORED_KEYFRAMES_BEFORE_REOPEN {
            // The encoder keeps ignoring forced keyframes: a fresh one starts with one.
            config.allow_lower_fps = false;
            if let Ok(reopened) = open_encoder(&config, &encoder_gpu) {
                encoder = reopened;
                encoder.set_output_wait(output_wait(interval));
            }
            ignored_keyframes = 0;
            forced = None;
        }

        if window_started.elapsed() >= Duration::from_secs(1) {
            let elapsed = window_started.elapsed().as_secs_f32().max(0.001);
            let per_frame = |total: Duration, frames: u32| {
                if frames == 0 {
                    0.0
                } else {
                    (total.as_secs_f32() * 1000.0 / frames as f32 * 100.0).round() / 100.0
                }
            };
            let measured_fps = (window.frames as f32 / elapsed * 10.0).round() / 10.0;
            let measured_kbps = ((window.bytes as f32 * 8.0) / 1000.0 / elapsed).round() as u32;
            let encode_ms = per_frame(window.encode, window.encoded);
            let convert_ms = per_frame(window.convert, window.encoded);
            let queue_depth = sink.queue_depth() as u32;
            let (hub_stats, source_bytes) = match &feed {
                Feed::Hub { subscription, .. } => {
                    (Some(subscription.stats()), geometry.source_width * geometry.source_height * 4)
                }
                Feed::Pattern { pattern, .. } => (None, pattern.frame().len() as u32),
            };
            let snapshot = {
                let mut status = lock(&session.status);
                status.state = "streaming".to_string();
                status.error = None;
                status.fps = measured_fps;
                status.actual_bitrate_kbps = measured_kbps;
                status.frames_sent = frames_sent;
                status.keyframes_sent = keyframes_sent;
                status.keyframe_requests = session.keyframe_requests.load(Ordering::Relaxed);
                status.frames_acked = frames_acked;
                status.frames_skipped = frames_skipped;
                status.queue_depth = queue_depth;
                status.encode_ms = encode_ms;
                status.convert_ms = convert_ms;
                status.latency_ms = per_frame(window.latency, window.latency_frames);
                if let Some(stats) = &hub_stats {
                    status.capture_subscribers = stats.subscribers;
                }
                status.clone()
            };
            if session.is_focus() {
                let stats = hub_stats.unwrap_or_default();
                session_state::update_stats(SessionStats {
                    fps: measured_fps,
                    bitrate_kbps: measured_kbps,
                    frames_sent,
                    frames_acked,
                    last_frame_bytes,
                    queue_depth,
                    dxgi_timeouts: stats.timeouts,
                    dxgi_access_lost: stats.access_lost,
                    dxgi_failures: stats.failures,
                    dxgi_last_bytes: source_bytes,
                    capture_path: snapshot.capture_path,
                    capture_scale: geometry.describe(),
                    target_fps: fps,
                    encoder: encoder.name().to_string(),
                    keyframes_sent,
                    capture_ms: convert_ms,
                    encode_ms,
                });
            }
            window_started = Instant::now();
            window = Window::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture_hub::test_support::FakeProducer;
    use crate::protocol::client_sim::{client_wire_bytes, ClientSim, SimPacket};
    use crate::protocol::handshake::build_host_handshake;

    /// A device that keeps what it is sent.
    #[derive(Default)]
    struct MemorySink {
        packets: Mutex<Vec<Vec<u8>>>,
        disconnected: AtomicBool,
        depth: AtomicUsize,
        acks: AtomicUsize,
        auto_ack: AtomicBool,
    }

    impl MemorySink {
        fn frames(&self) -> Vec<(bool, u64)> {
            lock(&self.packets)
                .iter()
                .filter(|packet| packet.first() == Some(&3))
                .map(|packet| {
                    let meta = packet[1];
                    let timestamp = u64::from_le_bytes(packet[2..10].try_into().unwrap());
                    (meta & FRAME_META_KEYFRAME != 0, timestamp)
                })
                .collect()
        }

        fn packet_types(&self) -> Vec<u8> {
            lock(&self.packets).iter().filter_map(|packet| packet.first().copied()).collect()
        }
    }

    impl FrameSink for MemorySink {
        fn send(&self, packet: &[u8]) -> Result<(), String> {
            if self.disconnected.load(Ordering::SeqCst) {
                return Err("gone".to_string());
            }
            lock(&self.packets).push(packet.to_vec());
            if self.auto_ack.load(Ordering::SeqCst) && packet.first() == Some(&3) {
                self.acks.fetch_add(1, Ordering::SeqCst);
            }
            Ok(())
        }

        fn queue_depth(&self) -> usize {
            self.depth.load(Ordering::SeqCst)
        }

        fn take_acks(&self, _encoder_id: i32) -> u32 {
            self.acks.swap(0, Ordering::SeqCst) as u32
        }

        fn is_connected(&self) -> bool {
            !self.disconnected.load(Ordering::SeqCst)
        }
    }

    fn pattern_params(width: i32, height: i32, fps: u32) -> StreamParams {
        StreamParams {
            codec_id: CodecId::H264,
            encoder_id: 1,
            width,
            height,
            fps,
            bitrate_kbps: 1_500,
            keyframe_interval: 600,
            display_target_id: None,
            encoder_preference: EncoderPreference::Software,
            source: FrameSource::TestPattern,
            options: StreamOptions::default(),
        }
    }

    fn shared_source(name: &str, made: &Arc<AtomicUsize>, alive: &Arc<AtomicUsize>) -> CustomSource {
        let (made, alive) = (made.clone(), alive.clone());
        CustomSource {
            name: name.to_string(),
            factory: Arc::new(move || {
                Ok(Box::new(FakeProducer::new(Duration::from_millis(8), made.clone(), alive.clone()))
                    as Box<dyn Producer>)
            }),
        }
    }

    fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn encoder_available() -> bool {
        crate::mf_encoder::codec_available(CodecId::H264)
    }

    #[test]
    fn session_frame_rate_is_not_capped_at_120() {
        assert_eq!(clamp_fps(120, None), 120);
        assert_eq!(clamp_fps(240, Some(240)), 240);
        assert_eq!(clamp_fps(144, Some(144)), 144);
        assert_eq!(clamp_fps(360, None), 360);
        assert_eq!(clamp_fps(480, Some(480)), 480);
        assert_eq!(clamp_fps(120, Some(60)), 60, "a 60 Hz display cannot give 120");
        assert_eq!(clamp_fps(1000, None), MAX_FPS);
        assert_eq!(clamp_fps(0, None), DEFAULT_FPS);
        assert_eq!(clamp_fps(120, Some(0)), 120, "unknown refresh rate does not clamp");
    }

    #[test]
    fn settings_default_to_an_automatic_frame_rate() {
        let settings = crate::app_state::HostSettings::default();
        let params = StreamParams::from_settings(
            CodecId::H264,
            1,
            2560,
            1600,
            settings.refresh_cap_hz,
            settings.quality,
            settings.keyframe_interval,
            None,
        );
        assert_eq!(params.fps, 0, "automatic: the device, the source and the encoder decide");
        assert_eq!(params.bitrate_kbps, 0, "automatic");
        assert_eq!(params.options.quality, Some(settings.quality));
        // An explicit cap is kept, up to the maximum.
        let capped = StreamParams::from_settings(CodecId::H264, 1, 1280, 720, 240, 80, 60, None);
        assert_eq!(capped.fps, 240);
        let over = StreamParams::from_settings(CodecId::H264, 1, 1280, 720, 1000, 80, 60, None);
        assert_eq!(over.fps, MAX_FPS);
    }

    #[test]
    fn bitrate_grows_with_size_rate_and_quality() {
        let base = default_bitrate_kbps(CodecId::H264, 1920, 1080, 60, 50);
        assert!(default_bitrate_kbps(CodecId::H264, 2560, 1600, 60, 50) > base);
        assert!(default_bitrate_kbps(CodecId::H264, 1920, 1080, 120, 50) > base);
        assert!(default_bitrate_kbps(CodecId::H264, 1920, 1080, 240, 50) > default_bitrate_kbps(CodecId::H264, 1920, 1080, 120, 50));
        assert!(default_bitrate_kbps(CodecId::H264, 1920, 1080, 60, 90) > base);
        assert!(default_bitrate_kbps(CodecId::H265, 1920, 1080, 60, 50) < base);
    }

    #[test]
    fn periodic_keyframes_are_at_least_a_second_apart_at_any_rate() {
        assert_eq!(keyframe_period(60, 120), Duration::from_secs(1));
        assert_eq!(keyframe_period(240, 120), Duration::from_secs(2));
        assert_eq!(keyframe_period(0, 60), Duration::from_secs(1));
        for fps in [144, 165, 240, 360, 480] {
            assert_eq!(keyframe_period(60, fps), Duration::from_secs(1), "{fps} fps");
            assert_eq!(keyframe_period(fps * 3, fps), Duration::from_secs(3), "{fps} fps");
        }
    }

    #[test]
    fn pacer_gives_one_slot_per_frame_interval_at_every_rate() {
        for fps in [60u32, 120, 144, 165, 240, 360, 480] {
            let start = Instant::now();
            let mut pacer = FramePacer::new(fps, start);
            let interval = pacer.interval();
            assert!((interval.as_secs_f64() - 1.0 / fps as f64).abs() < 1e-9);
            let mut now = start;
            for _ in 0..fps {
                assert!(pacer.next_slot() <= now);
                pacer.mark(now);
                now = pacer.next_slot();
            }
            // One second of slots is one second of wall clock, to the nanosecond rounding.
            let drift = now.saturating_duration_since(start).as_secs_f64() - 1.0;
            assert!(drift.abs() < 1e-5, "{fps} fps drifted {drift}");
        }
    }

    #[test]
    fn pacer_does_not_lose_frames_to_jitter_or_burst_after_a_stall() {
        let start = Instant::now();
        let mut pacer = FramePacer::new(240, start);
        let interval = pacer.interval();
        // Frames arriving a little late still get every slot.
        let mut slots = 0;
        let mut now = start;
        for index in 0..240u32 {
            let arrival = start + interval * index + Duration::from_micros(300);
            now = arrival.max(pacer.next_slot());
            pacer.mark(now);
            slots += 1;
        }
        assert_eq!(slots, 240);
        assert!(now.saturating_duration_since(start) < Duration::from_millis(1_010));
        // After a stall the schedule is one interval behind at most: no burst.
        let later = now + Duration::from_secs(2);
        pacer.mark(later);
        assert!(pacer.next_slot() >= later);
        assert!(pacer.next_slot() <= later + interval);
        // A source twice as fast as the cap is halved.
        let mut pacer = FramePacer::new(120, start);
        let mut taken = 0;
        for index in 0..240u32 {
            let arrival = start + Duration::from_secs_f64(index as f64 / 240.0);
            if arrival >= pacer.next_slot() {
                pacer.mark(arrival);
                taken += 1;
            }
        }
        assert!((119..=121).contains(&taken), "{taken}");
    }

    #[test]
    fn keyframes_come_due_on_the_wall_clock() {
        let start = Instant::now();
        let mut schedule = KeyframeSchedule::new(Duration::from_secs(1));
        assert!(!schedule.due(start), "the first frame is a keyframe without forcing");
        schedule.mark(start);
        assert!(!schedule.due(start + Duration::from_millis(999)));
        assert!(schedule.due(start + Duration::from_secs(1)));
    }

    #[test]
    fn idle_display_slows_down_after_the_flush_frames() {
        for fps in [120u32, 240, 480] {
            let interval = Duration::from_secs_f64(1.0 / fps as f64);
            assert_eq!(resend_delay(2, interval), interval);
            assert_eq!(resend_delay(1, interval), interval);
            assert_eq!(resend_delay(0, interval), IDLE_INTERVAL);
        }
        assert_eq!(resend_delay(0, Duration::from_millis(500)), Duration::from_millis(500));
    }

    #[test]
    fn busy_links_drop_pictures_instead_of_queueing_them() {
        // An empty or nearly empty queue: send.
        assert_eq!(send_choice(0, None, 120, None), SendChoice::Send);
        assert_eq!(send_choice(MAX_QUEUED_PACKETS, Some(2), 120, Some(Duration::from_millis(8))), SendChoice::Send);
        // Frames still waiting for the socket: skip, whatever the rate.
        for fps in [60, 120, 240, 480] {
            assert_eq!(send_choice(MAX_QUEUED_PACKETS + 1, None, fps, Some(Duration::from_millis(1))), SendChoice::Skip);
        }
        // Acknowledgements a quarter of a second behind: skip...
        assert_eq!(send_choice(0, Some(31), 120, Some(Duration::from_millis(8))), SendChoice::Skip);
        assert_eq!(send_choice(0, Some(30), 120, Some(Duration::from_millis(8))), SendChoice::Send);
        assert_eq!(send_choice(0, Some(100), 480, Some(Duration::from_millis(2))), SendChoice::Send);
        assert_eq!(send_choice(0, Some(121), 480, Some(Duration::from_millis(2))), SendChoice::Skip);
        // ...but a device that stopped acknowledging still gets a frame every 200 ms.
        assert_eq!(send_choice(0, Some(500), 120, Some(Duration::from_millis(200))), SendChoice::Send);
        // A client that never acknowledges is not held back by that.
        assert_eq!(send_choice(0, None, 120, Some(Duration::from_millis(1))), SendChoice::Send);
    }

    #[test]
    fn the_stream_limit_refuses_one_stream_too_many() {
        assert!(check_stream_limit(0, 1).is_ok());
        assert!(check_stream_limit(3, 4).is_ok());
        let err = check_stream_limit(4, 4).unwrap_err();
        assert!(err.contains("maximum of 4"), "{err}");
        assert!(max_concurrent_streams() >= 1);
    }

    #[test]
    fn keyframe_request_command_is_recognised() {
        let before = counters().keyframe_requests;
        assert!(handle_device_command("nobody", COMMAND_REQUEST_KEYFRAME));
        assert!(!handle_device_command("nobody", 99));
        assert!(counters().keyframe_requests > before);
        assert!(!request_device_keyframe("nobody"));
    }

    #[test]
    fn stream_opening_reaches_the_tablet_as_configure_then_keyframe() {
        let configure = configure_packet(CodecId::H264, 7, 1280, 800, (2560, 1600));
        let frame = frame_packet(&EncodedFrame {
            data: vec![0, 0, 0, 1, 0x67, 1, 2, 3, 0, 0, 0, 1, 0x68, 4, 0, 0, 0, 1, 0x65, 5],
            keyframe: true,
            timestamp_100ns: 0,
        });
        let delta = frame_packet(&EncodedFrame {
            data: vec![0, 0, 0, 1, 0x41, 9],
            keyframe: false,
            timestamp_100ns: 83_333,
        });
        let mut wire = build_host_handshake(4).unwrap();
        for packet in [&configure, &frame, &delta] {
            wire.extend_from_slice(&client_wire_bytes(packet));
        }
        let mut client = ClientSim::new();
        let packets = client.feed(&wire);
        assert_eq!(packets.len(), 3);
        match &packets[0] {
            SimPacket::Configure { width, height, encoder_id, codec_id, .. } => {
                assert_eq!((*width, *height, *encoder_id), (1280, 800, 7));
                assert_eq!(*codec_id, Some(CodecId::H264 as u8));
            }
            other => panic!("expected Configure first, got {other:?}"),
        }
        assert!(matches!(&packets[1], SimPacket::Frame { meta, .. } if meta & FRAME_META_KEYFRAME != 0));
        assert!(matches!(&packets[2], SimPacket::Frame { meta, .. } if meta & FRAME_META_KEYFRAME == 0));
    }

    #[test]
    fn configure_falls_back_to_the_stream_size_for_an_unknown_display() {
        let known = configure_packet(CodecId::H264, 1, 1280, 800, (2560, 1600));
        let unknown = configure_packet(CodecId::H264, 1, 1280, 800, (0, 0));
        let same = configure_packet(CodecId::H264, 1, 1280, 800, (1280, 800));
        assert_ne!(known, unknown);
        assert_eq!(unknown, same);
    }

    #[test]
    fn starting_without_a_connection_fails_and_leaves_nothing_running() {
        let err = start_streaming(pattern_params(640, 360, 60)).unwrap_err();
        assert_eq!(err, "No client is connected");
        assert!(!is_streaming());
        let err = start_device_stream("not-connected", pattern_params(640, 360, 60)).unwrap_err();
        assert_eq!(err, "No client is connected");
        assert!(!is_device_streaming("not-connected"));
        // A sink that is gone is refused as well.
        let sink = Arc::new(MemorySink::default());
        sink.disconnected.store(true, Ordering::SeqCst);
        assert!(start_device_stream_on("gone-sink", pattern_params(640, 360, 60), sink).is_err());
        assert!(!is_device_streaming("gone-sink"));
    }

    #[test]
    fn odd_sizes_round_down_to_even() {
        assert_eq!(even(1281), 1280);
        assert_eq!(even(800), 800);
        assert_eq!(even(-4), 0);
    }

    #[test]
    fn a_device_stream_starts_configures_streams_and_stops() {
        if !encoder_available() {
            return;
        }
        let sink = Arc::new(MemorySink::default());
        let info = start_device_stream_on("life-a", pattern_params(321, 181, 60), sink.clone()).unwrap();
        assert_eq!((info.width, info.height), (320, 180), "odd sizes round down");
        assert_eq!(info.fps, 60);
        assert_eq!(info.status.limited_by, Some(RateLimit::User));
        assert!(is_device_streaming("life-a"));
        assert_eq!(streaming_devices().iter().filter(|id| id.as_str() == "life-a").count(), 1);
        wait_for("frames", || sink.frames().len() >= 20);

        // Configure first, then a keyframe, then frames with rising timestamps.
        let types = sink.packet_types();
        assert_eq!(types[0], 1, "Configure opens the stream");
        let frames = sink.frames();
        assert!(frames[0].0, "the first frame is a keyframe");
        assert!(frames.windows(2).all(|pair| pair[1].1 > pair[0].1), "timestamps rise");
        let counters = device_counters("life-a").unwrap();
        assert_eq!(counters.configures_sent, 1);
        assert_eq!(counters.configure_before_first_frame, Some(true));
        assert!(device_stream_epoch("life-a").is_some());

        let status = device_stream_status("life-a").unwrap();
        assert_eq!(status.state, "streaming");
        assert_eq!(status.codec, "H.264");
        assert_eq!((status.geometry.frame_width, status.geometry.frame_height), (320, 180));
        assert_eq!(status.bitrate_origin, Some(Origin::Override));
        let json = serde_json::to_value(&status).unwrap();
        assert!(json.get("limitedBy").is_some() && json.get("geometry").is_some(), "{json}");

        assert!(stop_device_stream("life-a"));
        assert!(wait_device_stream_stopped("life-a", Duration::from_secs(5)));
        assert!(!is_device_streaming("life-a"));
        assert_eq!(device_stream_status("life-a").unwrap().state, "stopped");
        let sent = sink.frames().len();
        thread::sleep(Duration::from_millis(60));
        assert_eq!(sink.frames().len(), sent, "nothing is sent after the stop");
        assert!(resume_device_after_reconnect("life-a").is_none(), "a stopped stream is not resumed");
    }

    #[test]
    fn two_devices_stream_independently_with_their_own_keyframes() {
        if !encoder_available() {
            return;
        }
        let (first, second) = (Arc::new(MemorySink::default()), Arc::new(MemorySink::default()));
        start_device_stream_on("pair-a", pattern_params(320, 180, 60), first.clone()).unwrap();
        start_device_stream_on("pair-b", pattern_params(480, 270, 30), second.clone()).unwrap();
        wait_for("both streams", || first.frames().len() >= 15 && second.frames().len() >= 8);
        let a = device_stream_status("pair-a").unwrap();
        let b = device_stream_status("pair-b").unwrap();
        assert_eq!((a.geometry.frame_width, a.target_fps), (320, 60));
        assert_eq!((b.geometry.frame_width, b.target_fps), (480, 30));

        // A keyframe request from one device gives that device a keyframe, not the other.
        let keyframes = |sink: &MemorySink| sink.frames().iter().filter(|frame| frame.0).count();
        let (a_before, b_before) = (keyframes(&first), keyframes(&second));
        assert!(handle_device_command("pair-b", COMMAND_REQUEST_KEYFRAME));
        wait_for("the requested keyframe", || keyframes(&second) > b_before);
        assert_eq!(keyframes(&first), a_before, "the other device's stream is untouched");
        assert_eq!(device_counters("pair-b").unwrap().keyframe_requests, 1);
        assert_eq!(device_counters("pair-a").unwrap().keyframe_requests, 0);

        // Stopping one leaves the other running.
        stop_device_stream("pair-a");
        assert!(wait_device_stream_stopped("pair-a", Duration::from_secs(5)));
        let before = second.frames().len();
        wait_for("the second stream to go on", || second.frames().len() > before + 5);
        assert!(is_device_streaming("pair-b") && !is_device_streaming("pair-a"));
        stop_device_stream("pair-b");
        assert!(wait_device_stream_stopped("pair-b", Duration::from_secs(5)));
    }

    #[test]
    fn streams_of_one_source_share_its_capture_and_scale_for_themselves() {
        if !encoder_available() {
            return;
        }
        let made = Arc::new(AtomicUsize::new(0));
        let alive = Arc::new(AtomicUsize::new(0));
        let source = shared_source("fanout-source", &made, &alive);
        let params = |width: i32, height: i32, crop: Option<PixelRect>| StreamParams {
            options: StreamOptions { custom_source: Some(source.clone()), crop, ..StreamOptions::default() },
            fps: 0,
            ..pattern_params(width, height, 0)
        };
        let (first, second) = (Arc::new(MemorySink::default()), Arc::new(MemorySink::default()));
        // The fake source is 64x32. One device shows all of it at its own shape, the other
        // a crop of it.
        let a = start_device_stream_on("fan-a", params(128, 64, None), first.clone()).unwrap();
        let b = start_device_stream_on("fan-b", params(64, 64, Some(PixelRect { left: 16, top: 0, width: 32, height: 32 })), second.clone())
            .unwrap();
        assert_eq!(alive.load(Ordering::SeqCst), 1, "one capture for both devices");
        assert_eq!(a.status.geometry.content, PixelRect { left: 0, top: 0, width: 128, height: 64 });
        assert_eq!(b.status.geometry.crop, PixelRect { left: 16, top: 0, width: 32, height: 32 });
        assert_eq!(b.status.geometry.content, PixelRect { left: 0, top: 0, width: 64, height: 64 });
        // Automatic rate: the source's 125 Hz is the limit, nothing else is known... the
        // default for an unknown device caps it at 120.
        assert!(a.fps <= 125 && a.fps >= 60, "{}", a.fps);
        wait_for("frames on both", || first.frames().len() >= 10 && second.frames().len() >= 10);
        wait_for("the shared capture in the status", || {
            device_stream_status("fan-a").unwrap().capture_subscribers == 2
        });

        // A frame of another shape than the source is letterboxed, never stretched.
        let third = Arc::new(MemorySink::default());
        let c = start_device_stream_on("fan-c", params(128, 128, None), third.clone()).unwrap();
        assert!(c.status.geometry.letterboxed);
        assert_eq!(c.status.geometry.content, PixelRect { left: 0, top: 32, width: 128, height: 64 });
        assert_eq!(alive.load(Ordering::SeqCst), 1);

        for id in ["fan-a", "fan-b"] {
            stop_device_stream(id);
            assert!(wait_device_stream_stopped(id, Duration::from_secs(5)));
        }
        assert_eq!(alive.load(Ordering::SeqCst), 1, "the capture stays for the last device");
        wait_for("the third stream", || third.frames().len() >= 5);
        stop_device_stream("fan-c");
        assert!(wait_device_stream_stopped("fan-c", Duration::from_secs(5)));
        assert_eq!(alive.load(Ordering::SeqCst), 0, "and ends with it");
    }

    #[test]
    fn the_device_report_caps_the_rate_and_changes_apply_live() {
        if !encoder_available() {
            return;
        }
        let sink = Arc::new(MemorySink::default());
        let mut params = pattern_params(320, 180, 0);
        params.options.device = Some(DeviceLimits { max_refresh_hz: Some(30), ..DeviceLimits::default() });
        let info = start_device_stream_on("limits-a", params.clone(), sink.clone()).unwrap();
        assert_eq!((info.fps, info.status.limited_by), (30, Some(RateLimit::Device)));

        // The device now reports 90 Hz: the running stream follows without a restart.
        assert!(update_device_limits("limits-a", DeviceLimits { max_refresh_hz: Some(90), ..DeviceLimits::default() }));
        wait_for("the new rate", || device_stream_status("limits-a").unwrap().target_fps == 90);
        assert_eq!(device_counters("limits-a").unwrap().configures_sent, 1, "no restart");

        // A requested rate above the device's report is cut to the report...
        params.fps = 120;
        let info = start_device_stream_on("limits-a", params.clone(), sink.clone()).unwrap();
        assert_eq!((info.fps, info.status.limited_by), (30, Some(RateLimit::Device)));
        // ...unless it is a manual maximum.
        params.options.manual_max_fps = true;
        let info = start_device_stream_on("limits-a", params, sink.clone()).unwrap();
        assert_eq!((info.fps, info.status.limited_by), (120, Some(RateLimit::Manual)));
        stop_device_stream("limits-a");
        assert!(wait_device_stream_stopped("limits-a", Duration::from_secs(5)));
    }

    #[test]
    fn a_lost_connection_suspends_and_a_reconnect_resumes() {
        if !encoder_available() {
            return;
        }
        let sink = Arc::new(MemorySink::default());
        start_device_stream_on("resume-a", pattern_params(320, 180, 60), sink.clone()).unwrap();
        wait_for("frames", || sink.frames().len() >= 5);
        sink.disconnected.store(true, Ordering::SeqCst);
        assert!(suspend_device_for_reconnect("resume-a"));
        assert!(wait_device_stream_stopped("resume-a", Duration::from_secs(5)));
        assert!(!is_device_streaming("resume-a"));
        assert_eq!(device_stream_status("resume-a").unwrap().state, "suspended");

        sink.disconnected.store(false, Ordering::SeqCst);
        let before = sink.packet_types().iter().filter(|&&kind| kind == 1).count();
        resume_device_after_reconnect("resume-a").unwrap().unwrap();
        wait_for("a new Configure", || {
            sink.packet_types().iter().filter(|&&kind| kind == 1).count() > before
        });
        assert!(is_device_streaming("resume-a"));
        stop_device_stream("resume-a");
        assert!(wait_device_stream_stopped("resume-a", Duration::from_secs(5)));
    }

    #[test]
    fn a_busy_link_skips_pictures_and_the_bitrate_gives_way() {
        if !encoder_available() {
            return;
        }
        let sink = Arc::new(MemorySink::default());
        sink.auto_ack.store(true, Ordering::SeqCst);
        start_device_stream_on("busy-a", pattern_params(320, 180, 60), sink.clone()).unwrap();
        wait_for("frames", || sink.frames().len() >= 10);
        // The device's socket stops taking data.
        sink.depth.store(8, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(100));
        let stalled = sink.frames().len();
        thread::sleep(Duration::from_millis(150));
        assert!(sink.frames().len() <= stalled + 1, "nothing is queued behind a busy link");
        // It drains: the stream goes on, at a lower bitrate for now.
        thread::sleep(Duration::from_millis(600));
        sink.depth.store(0, Ordering::SeqCst);
        wait_for("the stream to continue", || sink.frames().len() > stalled + 10);
        wait_for("the status", || device_stream_status("busy-a").unwrap().frames_skipped > 0);
        let status = device_stream_status("busy-a").unwrap();
        assert!(status.bitrate_kbps < status.target_bitrate_kbps, "{} of {}", status.bitrate_kbps, status.target_bitrate_kbps);
        assert!(status.bitrate_kbps >= status.min_bitrate_kbps);
        stop_device_stream("busy-a");
        assert!(wait_device_stream_stopped("busy-a", Duration::from_secs(5)));
    }

    #[test]
    fn starting_over_and_over_leaks_nothing() {
        if !encoder_available() {
            return;
        }
        // Warm up everything that is created once per process.
        let sink = Arc::new(MemorySink::default());
        start_device_stream_on("leak-a", pattern_params(320, 180, 60), sink.clone()).unwrap();
        stop_device_stream("leak-a");
        assert!(wait_device_stream_stopped("leak-a", Duration::from_secs(5)));
        for round in 0..12 {
            let info = start_device_stream_on("leak-a", pattern_params(320, 180, 60), sink.clone());
            assert!(info.is_ok(), "round {round}: {:?}", info.err());
            wait_for("a frame", || device_counters("leak-a").is_some_and(|counters| counters.frames_sent >= 2));
            if round % 2 == 0 {
                // Replace the running stream instead of stopping it first.
                start_device_stream_on("leak-a", pattern_params(322, 182, 30), sink.clone()).unwrap();
            }
            stop_device_stream("leak-a");
            assert!(wait_device_stream_stopped("leak-a", Duration::from_secs(5)));
        }
        // Other tests run streams of their own in this process at the same time, so the
        // process-wide thread and handle counts are compared in `tests/stream_resources.rs`
        // (and by `uberdisplay_streamcheck --multi`); here: the device leaves nothing.
        assert!(!is_device_streaming("leak-a"));
    }
}
