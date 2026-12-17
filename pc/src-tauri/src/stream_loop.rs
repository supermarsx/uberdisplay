use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use crate::codec::CodecId;
use crate::app_state::{SessionLifecycle, SessionStats};
use crate::host_transport;
use crate::mf_encoder::MfEncoder;
use crate::protocol::packets::{build_frame_packet, FramePacket};
use crate::session_state;

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkerState {
    Idle,
    Running,
    Stopping,
}

static WORKER: Mutex<WorkerState> = Mutex::new(WorkerState::Idle);

fn reserve_worker(state: &Mutex<WorkerState>) -> Result<(), String> {
    let mut state = state.lock().unwrap_or_else(|err| err.into_inner());
    if *state != WorkerState::Idle {
        return Err("A video worker is already running or stopping".into());
    }
    *state = WorkerState::Running;
    Ok(())
}

fn while_running(action: impl FnOnce()) -> bool {
    let state = WORKER.lock().unwrap_or_else(|err| err.into_inner());
    if *state != WorkerState::Running {
        return false;
    }
    action();
    true
}

struct WorkerGuard;

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        let mut state = WORKER.lock().unwrap_or_else(|err| err.into_inner());
        session_state::reset_stats();
        *state = WorkerState::Idle;
    }
}

fn report_worker_error(error: &str) {
    while_running(|| {
        eprintln!("UberDisplay video worker: {error}");
        session_state::update_lifecycle(SessionLifecycle::Error);
    });
}

fn remaining_capture_period(fps: u32, elapsed: Duration) -> Duration {
    Duration::from_secs_f64(1.0 / f64::from(fps.clamp(1, 250))).saturating_sub(elapsed)
}

pub fn start_streaming(
    codec_id: CodecId,
    encoder_id: i32,
    width: i32,
    height: i32,
    bitrate_kbps: u32,
    fps: u32,
    keyframe_interval: u32,
    display_target_id: Option<String>,
) -> Result<(), String> {
    if !cfg!(windows) {
        return Err("Desktop video streaming is only implemented on Windows".into());
    }
    if !matches!(codec_id, CodecId::H264 | CodecId::H265) {
        return Err("The Windows streaming pipeline supports only H.264 and H.265".into());
    }
    reserve_worker(&WORKER)?;
    let guard = WorkerGuard;

    thread::Builder::new().name("uberdisplay-video".into()).spawn(move || {
        let _guard = guard;
        let mut encoder =
            match MfEncoder::new(
                codec_id,
                width,
                height,
                bitrate_kbps,
                fps,
                keyframe_interval,
                display_target_id,
            ) {
                Ok(encoder) => encoder,
                Err(error) => { report_worker_error(&error); return; }
            };
        let mut awaiting_ack = false;
        let mut last_send = Instant::now();
        let mut last_stats_at = Instant::now();
        let mut window_bytes = 0u64;
        let mut window_frames = 0u32;
        let mut frames_sent = 0u64;
        let mut frames_acked = 0u64;
        let mut mf_failures = 0u32;
        let mut announced_streaming = false;
        let max_wait_ms = (1000 / fps.max(1)).saturating_mul(2).max(8) as u64;
        while while_running(|| {}) {
            if awaiting_ack {
                let mut ack_received = false;
                if let Some(done) = host_transport::take_last_frame_done() {
                    if done == encoder_id {
                        ack_received = true;
                    }
                }
                if ack_received {
                    frames_acked = frames_acked.saturating_add(1);
                }
                if !(ack_received || last_send.elapsed().as_millis() as u64 >= max_wait_ms) {
                    thread::sleep(Duration::from_millis(4));
                    continue;
                }
                awaiting_ack = false;
            }

            let capture_started = Instant::now();
            let (payload, timestamp_100ns) = match encoder.encode_frame() {
                Ok(Some((payload, timestamp))) => {
                    mf_failures = 0;
                    (payload, Some(timestamp))
                }
                Ok(None) => {
                    thread::sleep(remaining_capture_period(fps, capture_started.elapsed()));
                    continue;
                }
                Err(error) => {
                    mf_failures = mf_failures.saturating_add(1);
                    if mf_failures >= 3 {
                        report_worker_error(&error);
                        break;
                    }
                    thread::sleep(remaining_capture_period(fps, capture_started.elapsed()));
                    continue;
                }
            };
            if !while_running(|| {}) {
                break;
            }
            let payload_len = payload.len() as u32;
            let packet = build_frame_packet(FramePacket {
                frame_meta: 0,
                timestamp_100ns,
                h264_bytes: &payload,
            });
            if let Err(error) = host_transport::send_framed_packet(&packet) {
                report_worker_error(&error);
                break;
            }
            if !announced_streaming {
                announced_streaming = while_running(|| {
                    session_state::update_lifecycle(SessionLifecycle::Streaming);
                });
            }
            frames_sent = frames_sent.saturating_add(1);
            window_frames = window_frames.saturating_add(1);
            window_bytes = window_bytes.saturating_add(payload.len() as u64);
            awaiting_ack = true;
            last_send = Instant::now();

            if last_stats_at.elapsed() >= Duration::from_millis(1000) {
                let elapsed = last_stats_at.elapsed().as_secs_f32().max(0.001);
                let fps_estimate = window_frames as f32 / elapsed;
                let bitrate_kbps =
                    ((window_bytes as f32 * 8.0) / 1000.0 / elapsed).round() as u32;
                let (dxgi_timeouts, dxgi_access_lost, dxgi_failures, dxgi_last_bytes) =
                    crate::capture::dxgi_stats_snapshot().unwrap_or((0, 0, 0, 0));
                let (capture_path, capture_scale) =
                    crate::capture::capture_info_snapshot()
                        .unwrap_or(("Unknown".to_string(), "Unknown".to_string()));
                session_state::update_stats(SessionStats {
                    fps: (fps_estimate * 10.0).round() / 10.0,
                    bitrate_kbps,
                    frames_sent,
                    frames_acked,
                    last_frame_bytes: payload_len,
                    queue_depth: if awaiting_ack { 1 } else { 0 },
                    dxgi_timeouts,
                    dxgi_access_lost,
                    dxgi_failures,
                    dxgi_last_bytes,
                    capture_path,
                    capture_scale,
                });
                window_bytes = 0;
                window_frames = 0;
                last_stats_at = Instant::now();
            }
            // Encoded output is in decode order, not necessarily PTS order.
            // Pace captures independently of media presentation timestamps.
            thread::sleep(remaining_capture_period(fps, capture_started.elapsed()));
        }

    }).map(|_| ()).map_err(|error| error.to_string())
}

pub fn stop_streaming(lifecycle: SessionLifecycle) {
    let mut state = WORKER.lock().unwrap_or_else(|err| err.into_inner());
    if *state == WorkerState::Running {
        *state = WorkerState::Stopping;
    }
    session_state::update_lifecycle(lifecycle);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restart_is_blocked_until_previous_worker_has_exited() {
        let state = Mutex::new(WorkerState::Idle);
        assert!(reserve_worker(&state).is_ok());
        assert!(reserve_worker(&state).is_err());
        *state.lock().unwrap() = WorkerState::Stopping;
        assert!(reserve_worker(&state).is_err());
        *state.lock().unwrap() = WorkerState::Idle;
        assert!(reserve_worker(&state).is_ok());
    }
}

#[cfg(test)]
mod capture_pace_tests {
    use super::*;

    #[test]
    fn only_sleeps_for_unused_capture_time() {
        let delay = remaining_capture_period(60, Duration::from_millis(8));
        assert_eq!(delay, Duration::from_nanos(8_666_667));
        assert_eq!(remaining_capture_period(60, Duration::from_millis(20)), Duration::ZERO);
        assert_eq!(remaining_capture_period(0, Duration::ZERO), Duration::from_secs(1));
        assert_eq!(remaining_capture_period(1000, Duration::ZERO), Duration::from_millis(4));
    }
}
