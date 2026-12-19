//! Checks that count what the whole process holds (threads, handles, timer accuracy). They
//! live here, in a test binary of their own with one test, because the library's unit tests
//! run streams side by side in one process and would disturb the counts.

#![cfg(windows)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use uberdisplay_pc::codec::CodecId;
use uberdisplay_pc::mf_encoder::{self, EncoderPreference};
use uberdisplay_pc::stream_loop::{
    self, FrameSink, FrameSource, StreamOptions, StreamParams,
};
use uberdisplay_pc::{capture_hub, timing};

#[derive(Default)]
struct CountingSink {
    frames: AtomicUsize,
}

impl FrameSink for CountingSink {
    fn send(&self, packet: &[u8]) -> Result<(), String> {
        if packet.first() == Some(&3) {
            self.frames.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }

    fn queue_depth(&self) -> usize {
        0
    }

    fn take_acks(&self, _encoder_id: i32) -> u32 {
        0
    }

    fn is_connected(&self) -> bool {
        true
    }
}

fn params(width: i32, height: i32, fps: u32, source: FrameSource, encoder: EncoderPreference) -> StreamParams {
    StreamParams {
        codec_id: CodecId::H264,
        encoder_id: 1,
        width,
        height,
        fps,
        bitrate_kbps: 1_500,
        keyframe_interval: 600,
        display_target_id: None,
        encoder_preference: encoder,
        source,
        options: StreamOptions::default(),
    }
}

fn run_once(device: &str, params: StreamParams) {
    let sink = Arc::new(CountingSink::default());
    stream_loop::start_device_stream_on(device, params, sink.clone())
        .unwrap_or_else(|err| panic!("{device} did not start: {err}"));
    let deadline = Instant::now() + Duration::from_secs(10);
    while sink.frames.load(Ordering::SeqCst) < 3 {
        assert!(Instant::now() < deadline, "{device} sent no frames");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn stop(device: &str) {
    stream_loop::stop_device_stream(device);
    assert!(stream_loop::wait_device_stream_stopped(device, Duration::from_secs(5)), "{device} did not stop");
}

/// The process counts once they have stopped changing (worker threads end a moment after
/// the stream that used them).
fn settled_counts() -> (u32, u32) {
    let mut last = timing::process_counts();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let now = timing::process_counts();
        if now == last || Instant::now() >= deadline {
            return now;
        }
        last = now;
    }
}

fn sleeps_are_exact_at_high_frame_rates() {
    let _resolution = timing::TimerResolution::acquire();
    // The frame periods of 144, 240, 360 and 480 fps.
    for micros in [6_944u64, 4_167, 2_778, 2_083] {
        let period = Duration::from_micros(micros);
        let mut worst = Duration::ZERO;
        let mut late = 0;
        for _ in 0..40 {
            let started = Instant::now();
            timing::sleep_until(started + period);
            let over = started.elapsed().saturating_sub(period);
            worst = worst.max(over);
            if over > Duration::from_micros(500) {
                late += 1;
            }
        }
        // A loaded machine may preempt a few sleeps; a tick-bound timer misses them all.
        assert!(late <= 8, "{micros} us sleeps: {late} of 40 late, worst {worst:?}");
    }
}

/// Ten rounds of two streams side by side, one of them replaced while it runs. Returns how
/// many threads and handles the process gained.
fn rounds(second_encoder: EncoderPreference) -> (i64, i64) {
    let round = |index: usize| {
        run_once("leak-a", params(320, 180, 60, FrameSource::TestPattern, EncoderPreference::Software));
        run_once("leak-b", params(640, 360, 60, FrameSource::GpuPattern, second_encoder));
        if index % 2 == 0 {
            run_once("leak-a", params(322, 182, 30, FrameSource::TestPattern, EncoderPreference::Software));
        }
        stop("leak-a");
        stop("leak-b");
    };
    // Everything that is created once per process (thread pools, Media Foundation, the
    // GPU device, the encoder's driver) is created by the first rounds.
    round(0);
    round(1);
    let (threads_before, handles_before) = settled_counts();
    for index in 0..10 {
        round(index);
    }
    let (threads_after, handles_after) = settled_counts();

    let encoders = mf_encoder::live_counts();
    assert_eq!(encoders.encoders, 0, "encoders left: {encoders:?}");
    assert_eq!(encoders.event_threads, 0, "encoder event threads left: {encoders:?}");
    assert_eq!(capture_hub::live_captures(), 0, "captures left running");
    assert!(stream_loop::streaming_devices().is_empty());
    (
        threads_after as i64 - threads_before as i64,
        handles_after as i64 - handles_before as i64,
    )
}

fn starting_and_stopping_streams_leaks_nothing() {
    if !mf_encoder::codec_available(CodecId::H264) {
        eprintln!("no H.264 encoder on this machine: stream leak check skipped");
        return;
    }
    // Software encoders: 25 streams came and went. One leaked thread or handle per stream
    // would show as 25; system thread pools may grow or shrink by a few.
    let (threads, handles) = rounds(EncoderPreference::Software);
    assert!(threads <= 4, "software streams: {threads} threads gained");
    assert!(handles <= 8, "software streams: {handles} handles gained");

    // Hardware where there is one. Intel's Quick Sync encoder keeps three handles for every
    // time it is activated, also when nothing but activating and releasing it is done, so
    // up to four per hardware stream are let through here; threads are counted exactly.
    let (threads, handles) = rounds(EncoderPreference::Auto);
    assert!(threads <= 4, "hardware streams: {threads} threads gained");
    assert!(handles <= 8 + 4 * 10, "hardware streams: {handles} handles gained");
}

#[test]
fn process_wide_resources() {
    sleeps_are_exact_at_high_frame_rates();
    starting_and_stopping_streams_leaks_nothing();
}
