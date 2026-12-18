//! The video stream: capture a display, encode it, send it.
//!
//! One thread owns the capturer and the encoder. It is paced by the display (a frame goes out
//! as soon as the desktop changes) and capped at the session frame rate. Every stream starts
//! with `Configure` followed by a keyframe that carries its parameter sets, so the tablet's
//! decoder can start from the first frame it is handed.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::app_state::{SessionLifecycle, SessionStats};
use crate::capture::{CaptureStats, CaptureStatus, ScreenCapturer, TestPattern};
use crate::codec::CodecId;
use crate::host_transport;
use crate::mf_encoder::{EncodedFrame, EncoderConfig, EncoderPreference, MfEncoder};
use crate::protocol::packets::{
    build_configure_packet, build_frame_packet, ConfigurePacket, FramePacket,
    COMMAND_REQUEST_KEYFRAME, FRAME_META_KEYFRAME,
};
use crate::session_state;

/// Frame rate used when the settings do not name one.
pub const DEFAULT_FPS: u32 = 120;
/// Highest frame rate a session may ask for.
pub const MAX_FPS: u32 = 240;

/// Unchanged frames sent after the last change. The tablet releases a decoded picture when
/// the next access unit is queued, so the final picture of a burst needs a follower to show.
const FLUSH_REPEATS: u32 = 2;
/// Gap between frames while the display is idle. Keeps acks and periodic keyframes flowing.
const IDLE_INTERVAL: Duration = Duration::from_millis(200);
/// Consecutive capture failures before the session is reported as broken.
const CAPTURE_ERRORS_BEFORE_REPORT: u32 = 20;
/// Consecutive encode failures before the encoder is reopened.
const ENCODE_ERRORS_BEFORE_REOPEN: u32 = 3;
/// Forced keyframes an encoder may ignore before it is reopened (a fresh one starts with one).
const IGNORED_KEYFRAMES_BEFORE_REOPEN: u32 = 5;
/// How long `start_streaming` waits for the capturer and encoder to come up.
const START_TIMEOUT: Duration = Duration::from_secs(15);

static RUNNING: AtomicBool = AtomicBool::new(false);
static GENERATION: AtomicU64 = AtomicU64::new(0);
static KEYFRAME_REQUESTED: AtomicBool = AtomicBool::new(false);
/// Serialises "is this still the current stream?" with the send that follows, so a stream
/// that has been replaced cannot slip a frame in after its successor's `Configure`.
static SEND_GATE: Mutex<()> = Mutex::new(());
static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);
/// Parameters of the stream the user started and has not stopped. Kept while the stream is
/// suspended by a lost connection, so it can be started again after the reconnect.
static RESUMABLE: Mutex<Option<StreamParams>> = Mutex::new(None);

/// Running totals since the process started, for tools that watch a stream from outside.
static CONFIGURES_SENT: AtomicU64 = AtomicU64::new(0);
static FRAMES_SENT: AtomicU64 = AtomicU64::new(0);
static KEYFRAMES_SENT: AtomicU64 = AtomicU64::new(0);
static KEYFRAME_REQUESTS: AtomicU64 = AtomicU64::new(0);
/// Whether the current stream's `Configure` was on the wire when its first `Frame` went out:
/// `ORDER_NO_FRAME` until a frame has been sent.
static FIRST_FRAME_ORDER: AtomicU8 = AtomicU8::new(ORDER_NO_FRAME);
const ORDER_NO_FRAME: u8 = 0;
const ORDER_CONFIGURE_FIRST: u8 = 1;
const ORDER_FRAME_FIRST: u8 = 2;

/// What the stream has put on the wire. The totals only grow, across streams; take one
/// snapshot before a stream starts and subtract.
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
    /// For the current (or last) stream: whether its `Configure` had been written when its
    /// first `Frame` was. `None` until that stream has sent a frame.
    pub configure_before_first_frame: Option<bool>,
}

pub fn counters() -> StreamCounters {
    StreamCounters {
        configures_sent: CONFIGURES_SENT.load(Ordering::Relaxed),
        frames_sent: FRAMES_SENT.load(Ordering::Relaxed),
        keyframes_sent: KEYFRAMES_SENT.load(Ordering::Relaxed),
        keyframe_requests: KEYFRAME_REQUESTS.load(Ordering::Relaxed),
        configure_before_first_frame: match FIRST_FRAME_ORDER.load(Ordering::SeqCst) {
            ORDER_CONFIGURE_FIRST => Some(true),
            ORDER_FRAME_FIRST => Some(false),
            _ => None,
        },
    }
}

/// Where the pictures come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameSource {
    /// The session's display.
    Display,
    /// A synthetic moving pattern at the full session frame rate. Lets a first run tell a
    /// capture problem from an encode, transport or decode problem.
    TestPattern,
    /// The test pattern with a corner label and a running frame counter drawn into it, so a
    /// photo of the tablet shows which way up the picture is and that it moves.
    LabelledTestPattern,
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

#[derive(Debug, Clone)]
pub struct StreamParams {
    pub codec_id: CodecId,
    pub encoder_id: i32,
    /// Size of the encoded picture; the display is scaled to it. Rounded down to even.
    pub width: i32,
    pub height: i32,
    /// Requested frame rate; clamped to `1..=MAX_FPS` and to the display's refresh rate.
    pub fps: u32,
    pub bitrate_kbps: u32,
    /// Frames between periodic keyframes (never more often than once a second).
    pub keyframe_interval: u32,
    /// Display device name (`\\.\DISPLAY2`); `None` is the primary display.
    pub display_target_id: Option<String>,
    pub encoder_preference: EncoderPreference,
    pub source: FrameSource,
}

impl StreamParams {
    /// Builds the stream parameters from the host settings (`refreshCapHz`, `quality`,
    /// `keyframeInterval`).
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
        let fps = clamp_fps(refresh_cap_hz as u32, None);
        Self {
            codec_id,
            encoder_id,
            width,
            height,
            fps,
            bitrate_kbps: default_bitrate_kbps(codec_id, width, height, fps, quality),
            keyframe_interval: keyframe_interval as u32,
            display_target_id,
            encoder_preference: EncoderPreference::from_env(),
            source: FrameSource::from_env(),
        }
    }
}

/// What a started stream settled on.
#[derive(Debug, Clone)]
pub struct StreamInfo {
    pub width: u32,
    pub height: u32,
    /// Frame rate after clamping to the display.
    pub fps: u32,
    pub display_refresh_hz: u32,
    pub bitrate_kbps: u32,
    pub encoder: String,
    pub hardware_encoder: bool,
    /// Why this encoder was picked, when the choice was automatic.
    pub encoder_note: String,
    pub capture_path: String,
    pub capture_scale: String,
}

/// The frame rate a session runs at: the request, capped by `MAX_FPS` and by the refresh rate
/// of the captured display when that is known (it cannot produce frames any faster).
pub fn clamp_fps(requested: u32, display_refresh_hz: Option<u32>) -> u32 {
    let requested = if requested == 0 { DEFAULT_FPS } else { requested };
    let capped = requested.min(MAX_FPS);
    match display_refresh_hz {
        Some(hz) if hz > 0 => capped.min(hz),
        _ => capped,
    }
}

/// Bitrate for a picture size, frame rate and the 0..=100 quality setting.
///
/// Frames get more alike as the rate goes up, so frames past 60 per second count half.
pub fn default_bitrate_kbps(codec: CodecId, width: i32, height: i32, fps: u32, quality: u8) -> u32 {
    let pixels = width.max(16) as u64 * height.max(16) as u64;
    let fps = fps.max(1) as u64;
    let weighted_fps = if fps <= 60 { fps } else { 60 + (fps - 60) / 2 };
    // 0.02 to 0.08 bits per pixel, in thousandths.
    let millibits_per_pixel = 20 + 60 * quality.min(100) as u64 / 100;
    let mut kbps = pixels * weighted_fps * millibits_per_pixel / 1_000_000;
    if codec == CodecId::H265 {
        kbps = kbps * 7 / 10;
    }
    kbps.clamp(1_000, 80_000) as u32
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

/// Caps the capture rate without drifting against the display.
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

    /// Earliest moment the next capture may start.
    pub fn next_slot(&self) -> Instant {
        self.next
    }

    /// Records a capture that started at `now`.
    pub fn mark(&mut self, now: Instant) {
        let floor = now.checked_sub(self.interval).unwrap_or(now);
        self.next = self.next.max(floor) + self.interval;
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

fn is_current(generation: u64) -> bool {
    RUNNING.load(Ordering::SeqCst) && GENERATION.load(Ordering::SeqCst) == generation
}

/// Sends a packet unless this stream has been stopped or replaced. `Ok(false)` means it has.
fn send_if_current(generation: u64, packet: &[u8]) -> Result<bool, String> {
    let _gate = SEND_GATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !is_current(generation) {
        return Ok(false);
    }
    host_transport::send_framed_packet(packet).map(|_| true)
}

fn sleep_until(deadline: Instant) {
    loop {
        let now = Instant::now();
        if now >= deadline {
            return;
        }
        let left = deadline - now;
        if left > Duration::from_micros(700) {
            thread::sleep(left - Duration::from_micros(500));
        } else {
            thread::yield_now();
        }
    }
}

/// Asks the running stream for a keyframe on its next frame. Harmless when nothing streams.
pub fn request_keyframe() {
    KEYFRAME_REQUESTED.store(true, Ordering::SeqCst);
}

/// Handles a client `Command` that concerns the video stream. Returns true when it did.
pub fn handle_client_command(command_id: i32) -> bool {
    if command_id == COMMAND_REQUEST_KEYFRAME {
        KEYFRAME_REQUESTS.fetch_add(1, Ordering::Relaxed);
        request_keyframe();
        return true;
    }
    false
}

pub fn is_streaming() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

/// Why the last stream failed to start or stopped on its own, if it did.
pub fn last_error() -> Option<String> {
    LAST_ERROR.lock().ok().and_then(|guard| guard.clone())
}

fn set_last_error(error: Option<String>) {
    if let Ok(mut guard) = LAST_ERROR.lock() {
        *guard = error;
    }
}

/// Starts streaming to the connected client and returns once the first frame can be made.
///
/// A stream that is already running is replaced. Fails, without leaving anything running,
/// when there is no connection or the display or encoder cannot be opened.
pub fn start_streaming(params: StreamParams) -> Result<StreamInfo, String> {
    if !host_transport::is_connected() {
        return Err("No client is connected".to_string());
    }
    let generation = {
        let _gate = SEND_GATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        RUNNING.store(true, Ordering::SeqCst);
        GENERATION.fetch_add(1, Ordering::SeqCst) + 1
    };
    KEYFRAME_REQUESTED.store(false, Ordering::SeqCst);
    let resumable = params.clone();

    let (ready_tx, ready_rx) = mpsc::channel();
    thread::Builder::new()
        .name("uberdisplay-stream".to_string())
        .spawn(move || run_stream(params, generation, ready_tx))
        .map_err(|err| {
            RUNNING.store(false, Ordering::SeqCst);
            format!("could not start the stream thread: {err}")
        })?;

    let outcome = match ready_rx.recv_timeout(START_TIMEOUT) {
        Ok(outcome) => outcome,
        Err(_) => Err("the stream did not start in time".to_string()),
    };
    if outcome.is_err() && GENERATION.load(Ordering::SeqCst) == generation {
        RUNNING.store(false, Ordering::SeqCst);
    }
    set_last_error(outcome.as_ref().err().cloned());
    if let Ok(mut guard) = RESUMABLE.lock() {
        *guard = outcome.is_ok().then_some(resumable);
    }
    outcome
}

/// Stops the stream for good: it is not started again after a reconnect.
pub fn stop_streaming() {
    RUNNING.store(false, Ordering::SeqCst);
    if let Ok(mut guard) = RESUMABLE.lock() {
        *guard = None;
    }
}

/// Stops the stream because the connection dropped, keeping its parameters so
/// `resume_after_reconnect` can start it again. Returns whether there is a stream to resume.
pub fn suspend_for_reconnect() -> bool {
    RUNNING.store(false, Ordering::SeqCst);
    RESUMABLE.lock().map(|guard| guard.is_some()).unwrap_or(false)
}

/// Starts the suspended stream again on the new connection. `None` when no stream was
/// suspended (the user never started one, or stopped it meanwhile).
pub fn resume_after_reconnect() -> Option<Result<StreamInfo, String>> {
    let params = RESUMABLE.lock().ok().and_then(|guard| guard.clone())?;
    Some(start_streaming(params))
}

/// The stream's picture source: a display or the test pattern.
enum Source {
    Screen(ScreenCapturer),
    Pattern { pattern: TestPattern, started: bool },
}

impl Source {
    fn capture(&mut self, timeout_ms: u32) -> Result<CaptureStatus, String> {
        match self {
            Self::Screen(capturer) => capturer.capture(timeout_ms),
            Self::Pattern { pattern, started } => {
                if *started {
                    pattern.advance();
                }
                *started = true;
                Ok(CaptureStatus::NewFrame)
            }
        }
    }

    fn has_frame(&self) -> bool {
        match self {
            Self::Screen(capturer) => capturer.has_frame(),
            Self::Pattern { started, .. } => *started,
        }
    }

    fn frame(&self) -> &[u8] {
        match self {
            Self::Screen(capturer) => capturer.frame(),
            Self::Pattern { pattern, .. } => pattern.frame(),
        }
    }

    /// 0 when the source has no rate of its own.
    fn refresh_hz(&self) -> u32 {
        match self {
            Self::Screen(capturer) => capturer.refresh_hz(),
            Self::Pattern { .. } => 0,
        }
    }

    fn source_size(&self) -> (u32, u32) {
        match self {
            Self::Screen(capturer) => capturer.source_size(),
            Self::Pattern { .. } => (0, 0),
        }
    }

    fn stats(&self) -> CaptureStats {
        match self {
            Self::Screen(capturer) => capturer.stats(),
            Self::Pattern { .. } => CaptureStats {
                path: "Test pattern".to_string(),
                scale: "1:1".to_string(),
                ..CaptureStats::default()
            },
        }
    }
}

struct Pipeline {
    capturer: Source,
    encoder: MfEncoder,
    config: EncoderConfig,
    info: StreamInfo,
}

fn open_pipeline(params: &StreamParams) -> Result<Pipeline, String> {
    let (width, height) = (even(params.width), even(params.height));
    if width < 16 || height < 16 {
        return Err(format!(
            "session size {}x{} is too small to encode",
            params.width, params.height
        ));
    }
    let capturer = match params.source {
        FrameSource::Display => Source::Screen(ScreenCapturer::new(
            params.display_target_id.as_deref(),
            width,
            height,
        )?),
        FrameSource::TestPattern => Source::Pattern {
            pattern: TestPattern::new(width, height)?,
            started: false,
        },
        FrameSource::LabelledTestPattern => Source::Pattern {
            pattern: TestPattern::labelled(width, height)?,
            started: false,
        },
    };
    let display_refresh_hz = capturer.refresh_hz();
    let fps = clamp_fps(params.fps, Some(display_refresh_hz));
    let period = keyframe_period(params.keyframe_interval, fps);
    let config = EncoderConfig {
        codec: params.codec_id,
        width,
        height,
        fps,
        bitrate_kbps: params.bitrate_kbps.max(250),
        // The loop forces keyframes on the wall clock; the encoder's own interval is only a
        // backstop behind that.
        gop_frames: ((period.as_secs_f64() * fps as f64).round() as u32).saturating_mul(8),
        preference: params.encoder_preference,
    };
    let encoder = MfEncoder::new(config)?;
    // Keep the encoder's own view: an automatic choice is settled by now.
    let config = encoder.config().clone();
    let stats = capturer.stats();
    let info = StreamInfo {
        width,
        height,
        fps,
        display_refresh_hz,
        bitrate_kbps: config.bitrate_kbps,
        encoder: encoder.name().to_string(),
        hardware_encoder: encoder.is_hardware(),
        encoder_note: encoder.selection_note().to_string(),
        capture_path: stats.path,
        capture_scale: stats.scale,
    };
    Ok(Pipeline {
        capturer,
        encoder,
        config,
        info,
    })
}

/// Why the loop ended.
enum Exit {
    /// Stopped or replaced from outside.
    Stopped,
    /// The connection went away.
    Disconnected,
    Failed(String),
}

fn run_stream(
    params: StreamParams,
    generation: u64,
    ready: mpsc::Sender<Result<StreamInfo, String>>,
) {
    let pipeline = match open_pipeline(&params) {
        Ok(pipeline) => pipeline,
        Err(err) => {
            let _ = ready.send(Err(err));
            return;
        }
    };
    session_state::update_backend(pipeline.encoder.backend());
    let _ = ready.send(Ok(pipeline.info.clone()));

    let exit = stream_frames(&params, generation, pipeline);
    if GENERATION.load(Ordering::SeqCst) != generation {
        // A newer stream owns the session state now.
        return;
    }
    RUNNING.store(false, Ordering::SeqCst);
    session_state::reset_stats();
    if let Exit::Failed(error) = exit {
        // A stream that broke on its own is not brought back by a reconnect.
        if let Ok(mut guard) = RESUMABLE.lock() {
            *guard = None;
        }
        set_last_error(Some(error));
        session_state::update_lifecycle(SessionLifecycle::Error);
    }
}

fn stream_frames(params: &StreamParams, generation: u64, pipeline: Pipeline) -> Exit {
    let Pipeline {
        mut capturer,
        mut encoder,
        mut config,
        info,
    } = pipeline;

    let configure = configure_packet(
        params.codec_id,
        params.encoder_id,
        info.width,
        info.height,
        capturer.source_size(),
    );
    FIRST_FRAME_ORDER.store(ORDER_NO_FRAME, Ordering::SeqCst);
    let configure_sent = match send_if_current(generation, &configure) {
        Ok(true) => {
            CONFIGURES_SENT.fetch_add(1, Ordering::Relaxed);
            true
        }
        Ok(false) => return Exit::Stopped,
        Err(_) => return Exit::Disconnected,
    };

    let start = Instant::now();
    let mut pacer = FramePacer::new(info.fps, start);
    let frame_interval = pacer.interval();
    let mut keyframes = KeyframeSchedule::new(keyframe_period(params.keyframe_interval, info.fps));

    let mut last_sent: Option<Instant> = None;
    let mut repeats_left = 0u32;
    let mut capture_errors = 0u32;
    let mut encode_errors = 0u32;
    let mut ignored_keyframes = 0u32;

    let mut frames_sent = 0u64;
    let mut frames_acked = 0u64;
    let mut keyframes_sent = 0u64;
    let mut last_frame_bytes = 0u32;
    let mut window_started = Instant::now();
    let mut window_frames = 0u32;
    let mut window_bytes = 0u64;
    let mut window_encode = Duration::ZERO;

    while is_current(generation) {
        sleep_until(pacer.next_slot());
        let slot_start = Instant::now();
        pacer.mark(slot_start);

        // Counted by the transport, so acknowledgements that arrive between two slots are
        // all seen.
        frames_acked = frames_acked
            .saturating_add(host_transport::take_frame_acks(params.encoder_id) as u64);

        // Wait for the display to change, but no longer than until the held picture has to
        // go out again.
        let resend_at = last_sent.map(|sent| sent + resend_delay(repeats_left, frame_interval));
        let wait = match resend_at {
            Some(at) => at.saturating_duration_since(slot_start),
            None => IDLE_INTERVAL,
        };
        let wait_ms = (wait.as_micros().div_ceil(1000) as u32).min(IDLE_INTERVAL.as_millis() as u32);
        let status = match capturer.capture(wait_ms) {
            Ok(status) => {
                if capture_errors >= CAPTURE_ERRORS_BEFORE_REPORT {
                    session_state::update_lifecycle(SessionLifecycle::Streaming);
                }
                capture_errors = 0;
                status
            }
            Err(_) => {
                capture_errors = capture_errors.saturating_add(1);
                if capture_errors == CAPTURE_ERRORS_BEFORE_REPORT {
                    session_state::update_lifecycle(SessionLifecycle::Error);
                }
                thread::sleep(Duration::from_millis(50));
                continue;
            }
        };
        if !capturer.has_frame() {
            continue;
        }
        let captured_at = Instant::now();
        let is_new = status == CaptureStatus::NewFrame;
        if !is_new && resend_at.map(|at| captured_at < at).unwrap_or(false) {
            continue;
        }

        let requested = KEYFRAME_REQUESTED.swap(false, Ordering::SeqCst);
        let force_keyframe = requested || keyframes.due(captured_at);
        let timestamp_100ns = (start.elapsed().as_nanos() / 100) as u64;
        let frames = match encoder.encode(capturer.frame(), timestamp_100ns, force_keyframe) {
            Ok(frames) => {
                encode_errors = 0;
                frames
            }
            Err(err) => {
                if requested {
                    KEYFRAME_REQUESTED.store(true, Ordering::SeqCst);
                }
                encode_errors += 1;
                if encode_errors < ENCODE_ERRORS_BEFORE_REOPEN {
                    continue;
                }
                // A hardware encoder that keeps failing gives way to the software one.
                if encoder.is_hardware() && params.encoder_preference == EncoderPreference::Auto {
                    config.preference = EncoderPreference::Software;
                }
                match MfEncoder::new(config.clone()) {
                    Ok(reopened) => {
                        encoder = reopened;
                        session_state::update_backend(encoder.backend());
                        encode_errors = 0;
                        continue;
                    }
                    Err(reopen_err) => {
                        return Exit::Failed(format!("{err}; reopening failed: {reopen_err}"));
                    }
                }
            }
        };
        window_encode += captured_at.elapsed();

        let mut produced_keyframe = false;
        for frame in &frames {
            match send_if_current(generation, &frame_packet(frame)) {
                Ok(true) => {}
                Ok(false) => return Exit::Stopped,
                Err(_) => return Exit::Disconnected,
            }
            if frame.keyframe {
                produced_keyframe = true;
                keyframes.mark(captured_at);
                keyframes_sent += 1;
            }
            if frames_sent == 0 {
                let order = if configure_sent { ORDER_CONFIGURE_FIRST } else { ORDER_FRAME_FIRST };
                FIRST_FRAME_ORDER.store(order, Ordering::SeqCst);
            }
            if frame.keyframe {
                KEYFRAMES_SENT.fetch_add(1, Ordering::Relaxed);
            }
            FRAMES_SENT.fetch_add(1, Ordering::Relaxed);
            frames_sent += 1;
            window_frames += 1;
            window_bytes += frame.data.len() as u64;
            last_frame_bytes = frame.data.len() as u32;
        }
        if !frames.is_empty() {
            last_sent = Some(captured_at);
            repeats_left = if is_new {
                FLUSH_REPEATS
            } else {
                repeats_left.saturating_sub(1)
            };
            if force_keyframe && !produced_keyframe {
                if requested {
                    KEYFRAME_REQUESTED.store(true, Ordering::SeqCst);
                }
                ignored_keyframes += 1;
                if ignored_keyframes >= IGNORED_KEYFRAMES_BEFORE_REOPEN {
                    if let Ok(reopened) = MfEncoder::new(config.clone()) {
                        encoder = reopened;
                    }
                    ignored_keyframes = 0;
                }
            } else {
                ignored_keyframes = 0;
            }
        }

        if window_started.elapsed() >= Duration::from_secs(1) {
            let elapsed = window_started.elapsed().as_secs_f32().max(0.001);
            let capture = capturer.stats();
            let encode_ms = if window_frames == 0 {
                0.0
            } else {
                window_encode.as_secs_f32() * 1000.0 / window_frames as f32
            };
            session_state::update_stats(SessionStats {
                fps: (window_frames as f32 / elapsed * 10.0).round() / 10.0,
                bitrate_kbps: ((window_bytes as f32 * 8.0) / 1000.0 / elapsed).round() as u32,
                frames_sent,
                frames_acked,
                last_frame_bytes,
                queue_depth: 0,
                dxgi_timeouts: capture.timeouts,
                dxgi_access_lost: capture.access_lost,
                dxgi_failures: capture.failures,
                dxgi_last_bytes: capturer.frame().len() as u32,
                capture_path: capture.path,
                capture_scale: capture.scale,
                target_fps: info.fps,
                encoder: encoder.name().to_string(),
                keyframes_sent,
                capture_ms: (capture.convert_ms * 100.0).round() / 100.0,
                encode_ms: (encode_ms * 100.0).round() / 100.0,
            });
            window_started = Instant::now();
            window_frames = 0;
            window_bytes = 0;
            window_encode = Duration::ZERO;
        }
    }
    Exit::Stopped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::client_sim::{client_wire_bytes, ClientSim, SimPacket};
    use crate::protocol::handshake::build_host_handshake;

    #[test]
    fn session_frame_rate_is_not_capped_at_sixty() {
        assert_eq!(clamp_fps(120, None), 120);
        assert_eq!(clamp_fps(120, Some(240)), 120);
        assert_eq!(clamp_fps(144, Some(144)), 144);
        assert_eq!(clamp_fps(90, Some(120)), 90);
    }

    #[test]
    fn frame_rate_follows_the_display_and_the_limits() {
        assert_eq!(clamp_fps(120, Some(60)), 60, "a 60 Hz display cannot give 120");
        assert_eq!(clamp_fps(1000, None), MAX_FPS);
        assert_eq!(clamp_fps(0, None), DEFAULT_FPS);
        assert_eq!(clamp_fps(120, Some(0)), 120, "unknown refresh rate does not clamp");
        assert_eq!(clamp_fps(1, Some(60)), 1);
    }

    #[test]
    fn settings_default_to_a_120_fps_stream() {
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
        assert_eq!(params.fps, 120);
        assert!(params.bitrate_kbps >= 10_000, "{} kbps", params.bitrate_kbps);
    }

    #[test]
    fn bitrate_grows_with_size_rate_and_quality() {
        let at = |w, h, fps, q| default_bitrate_kbps(CodecId::H264, w, h, fps, q);
        assert!(at(2560, 1600, 60, 80) > at(1920, 1080, 60, 80));
        assert!(at(2560, 1600, 120, 80) > at(2560, 1600, 60, 80));
        assert!(at(2560, 1600, 120, 80) < 2 * at(2560, 1600, 60, 80), "sub-linear in fps");
        assert!(at(2560, 1600, 120, 100) > at(2560, 1600, 120, 20));
        assert!(default_bitrate_kbps(CodecId::H265, 2560, 1600, 120, 80) < at(2560, 1600, 120, 80));
        assert_eq!(at(64, 64, 1, 0), 1_000, "floor");
        assert_eq!(at(7680, 4320, 240, 100), 80_000, "ceiling");
    }

    #[test]
    fn periodic_keyframes_are_at_least_a_second_apart() {
        assert_eq!(keyframe_period(60, 120), Duration::from_secs(1));
        assert_eq!(keyframe_period(60, 60), Duration::from_secs(1));
        assert_eq!(keyframe_period(240, 120), Duration::from_secs(2));
        assert_eq!(keyframe_period(0, 30), Duration::from_secs(1));
    }

    #[test]
    fn pacer_gives_one_slot_per_frame_interval() {
        let start = Instant::now();
        let mut pacer = FramePacer::new(120, start);
        let interval = pacer.interval();
        assert!(interval > Duration::from_micros(8_300) && interval < Duration::from_micros(8_400));

        // Captures taken exactly on their slots: slots stay on the grid.
        let mut now = start;
        for frame in 1..=240u32 {
            assert!(pacer.next_slot() <= now);
            pacer.mark(now);
            now = start + interval * frame;
        }
        let drift = pacer.next_slot().saturating_duration_since(start + interval * 240);
        assert!(drift < Duration::from_micros(10), "{drift:?}");
    }

    #[test]
    fn pacer_does_not_lose_frames_to_jitter() {
        // A 120 Hz display delivering each frame a little late must still get 120 slots.
        let start = Instant::now();
        let mut pacer = FramePacer::new(120, start);
        let interval = pacer.interval();
        let jitter = Duration::from_micros(900);
        let mut granted = 0;
        for frame in 0..120u32 {
            let arrival = start + interval * frame + jitter;
            if pacer.next_slot() <= arrival {
                pacer.mark(arrival);
                granted += 1;
            }
        }
        assert_eq!(granted, 120);
    }

    #[test]
    fn pacer_halves_a_display_twice_as_fast_as_the_cap() {
        let start = Instant::now();
        let mut pacer = FramePacer::new(120, start);
        let display = Duration::from_secs_f64(1.0 / 240.0);
        let granted = (0..240u32)
            .filter(|&frame| {
                let arrival = start + display * frame;
                let free = pacer.next_slot() <= arrival + Duration::from_micros(50);
                if free {
                    pacer.mark(arrival);
                }
                free
            })
            .count();
        assert!((119..=121).contains(&granted), "{granted}");
    }

    #[test]
    fn pacer_does_not_burst_after_a_stall() {
        let start = Instant::now();
        let mut pacer = FramePacer::new(120, start);
        pacer.mark(start);
        let resumed = start + Duration::from_secs(2);
        pacer.mark(resumed);
        // One immediate catch-up slot at most, then back to the frame interval.
        assert!(pacer.next_slot() <= resumed);
        pacer.mark(resumed);
        assert!(pacer.next_slot() > resumed);
        assert!(pacer.next_slot() <= resumed + pacer.interval());
    }

    #[test]
    fn keyframes_come_due_on_the_wall_clock() {
        let start = Instant::now();
        let mut schedule = KeyframeSchedule::new(Duration::from_secs(1));
        assert!(!schedule.due(start), "the first frame is a keyframe without being forced");
        schedule.mark(start);
        assert!(!schedule.due(start + Duration::from_millis(999)));
        assert!(schedule.due(start + Duration::from_secs(1)));
        schedule.mark(start + Duration::from_secs(1));
        assert!(!schedule.due(start + Duration::from_millis(1500)));
    }

    #[test]
    fn idle_display_slows_down_after_the_flush_frames() {
        let interval = Duration::from_micros(8_333);
        assert_eq!(resend_delay(2, interval), interval);
        assert_eq!(resend_delay(1, interval), interval);
        assert_eq!(resend_delay(0, interval), IDLE_INTERVAL);
        // A very slow session never resends faster than its own frame interval.
        assert_eq!(resend_delay(0, Duration::from_secs(1)), Duration::from_secs(1));
    }

    #[test]
    fn keyframe_request_command_is_recognised() {
        KEYFRAME_REQUESTED.store(false, Ordering::SeqCst);
        assert!(!handle_client_command(99));
        assert!(!KEYFRAME_REQUESTED.load(Ordering::SeqCst));
        assert!(handle_client_command(COMMAND_REQUEST_KEYFRAME));
        assert!(KEYFRAME_REQUESTED.swap(false, Ordering::SeqCst));
    }

    #[test]
    fn stream_opening_reaches_the_tablet_as_configure_then_keyframe() {
        let key = EncodedFrame {
            data: vec![0, 0, 0, 1, 0x67, 100, 0, 52, 0, 0, 0, 1, 0x68, 0xEE, 0, 0, 0, 1, 0x65, 0x88],
            keyframe: true,
            timestamp_100ns: 0,
        };
        let delta = EncodedFrame {
            data: vec![0, 0, 0, 1, 0x41, 0x9A],
            keyframe: false,
            timestamp_100ns: 83_333,
        };

        let mut wire = build_host_handshake(4).unwrap();
        // `send_framed_packet` wraps packets exactly like the client's writer does.
        wire.extend(client_wire_bytes(&configure_packet(
            CodecId::H264,
            7,
            2560,
            1600,
            (2560, 1440),
        )));
        wire.extend(client_wire_bytes(&frame_packet(&key)));
        wire.extend(client_wire_bytes(&frame_packet(&delta)));

        let packets = ClientSim::new().feed(&wire);
        assert_eq!(packets.len(), 3);
        assert_eq!(
            packets[0],
            SimPacket::Configure {
                width: 2560,
                height: 1600,
                host_width: 2560,
                host_height: 1440,
                encoder_id: 7,
                codec_id: Some(1),
            }
        );
        let SimPacket::Frame { meta, timestamp_100ns, data } = &packets[1] else {
            panic!("expected a frame, got {:?}", packets[1]);
        };
        assert_eq!(*meta & FRAME_META_KEYFRAME, FRAME_META_KEYFRAME);
        assert_eq!(*timestamp_100ns, Some(0));
        assert!(crate::bitstream::inspect(CodecId::H264, data).is_decoder_entry_point(CodecId::H264));
        let SimPacket::Frame { meta, timestamp_100ns, data } = &packets[2] else {
            panic!("expected a frame, got {:?}", packets[2]);
        };
        assert_eq!(*meta & FRAME_META_KEYFRAME, 0);
        assert_eq!(*timestamp_100ns, Some(83_333));
        assert_eq!(data, &delta.data);
    }

    #[test]
    fn configure_falls_back_to_the_stream_size_for_an_unknown_display() {
        let packet = configure_packet(CodecId::H265, 3, 1920, 1080, (0, 0));
        assert_eq!(i32::from_le_bytes(packet[9..13].try_into().unwrap()), 1920);
        assert_eq!(i32::from_le_bytes(packet[13..17].try_into().unwrap()), 1080);
        assert_eq!(packet[21], 2);
    }

    #[test]
    fn starting_without_a_connection_fails_and_leaves_nothing_running() {
        if host_transport::is_connected() {
            return;
        }
        let params = StreamParams::from_settings(CodecId::H264, 1, 1280, 720, 120, 80, 60, None);
        assert!(start_streaming(params).is_err());
        assert!(!is_streaming());
    }

    #[test]
    fn odd_sizes_round_down_to_even() {
        assert_eq!(even(1921), 1920);
        assert_eq!(even(1080), 1080);
        assert_eq!(even(-5), 0);
    }
}
