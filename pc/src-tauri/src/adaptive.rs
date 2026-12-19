//! Adapts a stream's bitrate and frame rate to what the link and the encoder can carry.
//!
//! The stream feeds the controller a few times a second with how far the tablet's
//! acknowledgements lag, how long frames wait to be written and how long encoding takes.
//! The controller lowers the bitrate quickly when the link is congested and raises it slowly
//! when it has been clear for a while; when the lowest bitrate is still too much, or the
//! encoder cannot keep up, it lowers the frame rate one step at a time. Every limit is in
//! time, not frames, so the behaviour is the same at 60 and at 480 fps.

use std::time::{Duration, Instant};

/// How often the controller judges the link.
pub const WINDOW: Duration = Duration::from_millis(250);
/// Acknowledgements this far behind mean the tablet or the link is not keeping up.
const ACK_LAG_LIMIT: Duration = Duration::from_millis(150);
/// A few frames are always in flight or in the decoder.
const ACK_LAG_MIN_FRAMES: u32 = 4;
/// Frames waiting this long to be written mean the link is full.
const BACKLOG_LIMIT: Duration = Duration::from_millis(40);
/// Congested windows before the bitrate is lowered.
const WINDOWS_BEFORE_DECREASE: u32 = 2;
/// Clear windows before anything is raised, at first; doubled each time a raise is followed
/// by congestion, up to `MAX_WINDOWS_BEFORE_INCREASE`.
const WINDOWS_BEFORE_INCREASE: u32 = 8;
const MAX_WINDOWS_BEFORE_INCREASE: u32 = 64;
/// A raise that is followed by congestion within this many windows was a mistake.
const RAISE_REGRET_WINDOWS: u32 = 6;
/// Windows of encoder overload before the frame rate is lowered.
const WINDOWS_BEFORE_ENCODER_STEP: u32 = 4;
/// The frame rate is not lowered below this (or the stream's own rate, if lower).
pub const MIN_FPS: u32 = 15;

/// Frame rates the controller steps through, highest first.
const FPS_STEPS: [u32; 15] = [480, 360, 240, 165, 144, 120, 90, 75, 60, 50, 48, 30, 24, 20, 15];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AdaptiveConfig {
    /// The bitrate of a clear link.
    pub target_kbps: u32,
    pub min_kbps: u32,
    pub max_kbps: u32,
    /// The stream's frame rate when nothing holds it back.
    pub base_fps: u32,
}

/// What the stream saw since the last update.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Feedback {
    /// Frames sent and not yet acknowledged; `None` when the client does not acknowledge.
    pub unacked_frames: Option<u32>,
    /// How long the oldest frame that is not yet on the wire has been waiting.
    pub backlog: Duration,
    /// Pictures the stream had to skip because the previous frame was still unsent.
    pub skipped: u32,
    /// Mean time to convert and encode a frame, in milliseconds; 0 when none was made.
    pub encode_ms: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    pub bitrate_kbps: u32,
    pub fps: u32,
    pub bitrate_changed: bool,
    pub fps_changed: bool,
}

#[derive(Debug, Clone)]
pub struct Controller {
    config: AdaptiveConfig,
    bitrate_kbps: u32,
    fps: u32,
    last_update: Option<Instant>,
    congested_windows: u32,
    clear_windows: u32,
    overloaded_windows: u32,
    windows_before_increase: u32,
    windows_since_raise: Option<u32>,
    /// The frame rate was lowered for the link (true) or for the encoder (false).
    fps_lowered_for_link: bool,
    /// A frame rate the encoder could not hold; not tried again.
    encoder_ceiling: Option<u32>,
}

impl Controller {
    pub fn new(config: AdaptiveConfig) -> Self {
        let config = AdaptiveConfig {
            min_kbps: config.min_kbps.min(config.target_kbps).max(1),
            max_kbps: config.max_kbps.max(config.target_kbps),
            base_fps: config.base_fps.max(1),
            ..config
        };
        Self {
            bitrate_kbps: config.target_kbps,
            fps: config.base_fps,
            config,
            last_update: None,
            congested_windows: 0,
            clear_windows: 0,
            overloaded_windows: 0,
            windows_before_increase: WINDOWS_BEFORE_INCREASE,
            windows_since_raise: None,
            fps_lowered_for_link: false,
            encoder_ceiling: None,
        }
    }

    pub fn bitrate_kbps(&self) -> u32 {
        self.bitrate_kbps
    }

    pub fn fps(&self) -> u32 {
        self.fps
    }

    /// The frame rate is below the stream's own because of the link.
    pub fn link_limits_fps(&self) -> bool {
        self.fps < self.config.base_fps && self.fps_lowered_for_link
    }

    /// The frame rate is below the stream's own because the encoder did not keep up.
    pub fn encoder_limits_fps(&self) -> bool {
        self.fps < self.config.base_fps && !self.fps_lowered_for_link
    }

    /// The stream's own frame rate changed (the device or the source reported a new limit).
    pub fn set_base_fps(&mut self, fps: u32) {
        let fps = fps.max(1);
        let was_at_base = self.fps >= self.config.base_fps;
        self.config.base_fps = fps;
        if was_at_base || self.fps > fps {
            self.fps = fps;
        }
        if let Some(ceiling) = self.encoder_ceiling {
            self.fps = self.fps.min(Self::step_below(ceiling).max(MIN_FPS.min(fps)));
        }
    }

    fn step_below(fps: u32) -> u32 {
        FPS_STEPS.iter().copied().find(|&step| step < fps).unwrap_or(fps.min(MIN_FPS))
    }

    fn step_above(&self, fps: u32) -> u32 {
        let next = FPS_STEPS.iter().rev().copied().find(|&step| step > fps);
        next.unwrap_or(self.config.base_fps).min(self.config.base_fps)
    }

    fn min_fps(&self) -> u32 {
        MIN_FPS.min(self.config.base_fps)
    }

    /// Whether `update` would judge a window now.
    pub fn due(&self, now: Instant) -> bool {
        self.last_update.map_or(true, |last| now.saturating_duration_since(last) >= WINDOW)
    }

    /// Judges the last window. Call when `due`; calls that come early change nothing.
    pub fn update(&mut self, now: Instant, feedback: Feedback) -> Decision {
        let before = (self.bitrate_kbps, self.fps);
        if self.due(now) {
            self.last_update = Some(now);
            self.judge(feedback);
        }
        Decision {
            bitrate_kbps: self.bitrate_kbps,
            fps: self.fps,
            bitrate_changed: self.bitrate_kbps != before.0,
            fps_changed: self.fps != before.1,
        }
    }

    fn judge(&mut self, feedback: Feedback) {
        let frame = Duration::from_secs_f64(1.0 / self.fps.max(1) as f64);
        let lag_limit_frames =
            ((ACK_LAG_LIMIT.as_secs_f64() / frame.as_secs_f64()).ceil() as u32).max(ACK_LAG_MIN_FRAMES);
        let acks_behind = feedback.unacked_frames.is_some_and(|frames| frames > lag_limit_frames);
        let congested = acks_behind || feedback.backlog > BACKLOG_LIMIT || feedback.skipped > 0;

        // The encoder: more than a frame interval per frame cannot hold the rate.
        let overloaded = feedback.encode_ms > 0.0
            && feedback.encode_ms > frame.as_secs_f32() * 1000.0 * 1.05;
        self.overloaded_windows = if overloaded { self.overloaded_windows + 1 } else { 0 };
        if self.overloaded_windows >= WINDOWS_BEFORE_ENCODER_STEP && self.fps > self.min_fps() {
            self.overloaded_windows = 0;
            self.encoder_ceiling = Some(self.fps);
            self.fps = Self::step_below(self.fps).max(self.min_fps());
            self.fps_lowered_for_link = false;
            self.clear_windows = 0;
            return;
        }

        if let Some(since) = self.windows_since_raise.as_mut() {
            *since += 1;
        }
        if congested {
            self.clear_windows = 0;
            self.congested_windows += 1;
            if self.congested_windows < WINDOWS_BEFORE_DECREASE {
                return;
            }
            self.congested_windows = 0;
            if self.windows_since_raise.take().is_some_and(|since| since <= RAISE_REGRET_WINDOWS) {
                // The last raise brought the congestion back: wait longer before the next.
                self.windows_before_increase =
                    (self.windows_before_increase * 2).min(MAX_WINDOWS_BEFORE_INCREASE);
            }
            if self.bitrate_kbps > self.config.min_kbps {
                self.bitrate_kbps = (self.bitrate_kbps * 7 / 10).max(self.config.min_kbps);
            } else if self.fps > self.min_fps() {
                self.fps = Self::step_below(self.fps).max(self.min_fps());
                self.fps_lowered_for_link = true;
            }
            return;
        }

        self.congested_windows = 0;
        self.clear_windows += 1;
        if self.clear_windows < self.windows_before_increase {
            return;
        }
        self.clear_windows = 0;
        let fps_ceiling = match self.encoder_ceiling {
            Some(ceiling) => Self::step_below(ceiling).min(self.config.base_fps),
            None => self.config.base_fps,
        };
        if self.fps < fps_ceiling && self.fps_lowered_for_link {
            // Motion first: bring the frame rate back before spending bits on quality.
            self.fps = self.step_above(self.fps).min(fps_ceiling);
            self.windows_since_raise = Some(0);
        } else if self.bitrate_kbps < self.config.target_kbps {
            let raised = self.bitrate_kbps + (self.bitrate_kbps / 8).max(100);
            self.bitrate_kbps = raised.min(self.config.target_kbps);
            self.windows_since_raise = Some(0);
        } else if self.windows_before_increase > WINDOWS_BEFORE_INCREASE {
            // Back at the target and stable: forget the caution.
            self.windows_before_increase /= 2;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controller(fps: u32) -> Controller {
        Controller::new(AdaptiveConfig { target_kbps: 20_000, min_kbps: 2_500, max_kbps: 20_000, base_fps: fps })
    }

    struct Clock(Instant);

    impl Clock {
        fn run(&mut self, controller: &mut Controller, windows: u32, feedback: Feedback) -> Decision {
            let mut decision = controller.update(self.0, feedback);
            for _ in 1..windows {
                self.0 += WINDOW;
                decision = controller.update(self.0, feedback);
            }
            self.0 += WINDOW;
            decision
        }
    }

    const CLEAR: Feedback = Feedback { unacked_frames: Some(2), backlog: Duration::ZERO, skipped: 0, encode_ms: 2.0 };

    fn congested() -> Feedback {
        Feedback { backlog: Duration::from_millis(120), ..CLEAR }
    }

    #[test]
    fn a_clear_link_keeps_the_target() {
        let mut clock = Clock(Instant::now());
        let mut controller = controller(120);
        let decision = clock.run(&mut controller, 200, CLEAR);
        assert_eq!((decision.bitrate_kbps, decision.fps), (20_000, 120));
    }

    #[test]
    fn congestion_lowers_the_bitrate_quickly_and_a_clear_link_raises_it_slowly() {
        let mut clock = Clock(Instant::now());
        let mut controller = controller(120);
        // One bad window is noise.
        assert_eq!(clock.run(&mut controller, 1, congested()).bitrate_kbps, 20_000);
        // The second lowers it: half a second after the trouble began.
        assert_eq!(clock.run(&mut controller, 1, congested()).bitrate_kbps, 14_000);
        assert_eq!(clock.run(&mut controller, 2, congested()).bitrate_kbps, 9_800);
        // Clear again: nothing for two seconds, then small steps.
        assert_eq!(clock.run(&mut controller, 7, CLEAR).bitrate_kbps, 9_800);
        let raised = clock.run(&mut controller, 1, CLEAR).bitrate_kbps;
        assert!(raised > 9_800 && raised < 12_000, "{raised}");
        // And back to the target in the end, never above it.
        assert_eq!(clock.run(&mut controller, 400, CLEAR).bitrate_kbps, 20_000);
    }

    #[test]
    fn a_raise_that_brings_congestion_back_makes_the_next_one_wait_longer() {
        let mut clock = Clock(Instant::now());
        let mut controller = controller(60);
        clock.run(&mut controller, 2, congested());
        clock.run(&mut controller, 8, CLEAR);
        let after_raise = controller.bitrate_kbps();
        assert!(after_raise > 14_000);
        clock.run(&mut controller, 2, congested());
        let lowered = controller.bitrate_kbps();
        assert!(lowered < after_raise);
        // Eight clear windows are no longer enough.
        clock.run(&mut controller, 8, CLEAR);
        assert_eq!(controller.bitrate_kbps(), lowered, "hysteresis: no raise yet");
        clock.run(&mut controller, 8, CLEAR);
        assert!(controller.bitrate_kbps() > lowered);
    }

    #[test]
    fn the_frame_rate_gives_way_only_at_the_lowest_bitrate_and_comes_back_first() {
        let mut clock = Clock(Instant::now());
        let mut controller = controller(240);
        clock.run(&mut controller, 12, congested());
        assert_eq!(controller.bitrate_kbps(), 2_500, "at the floor");
        assert_eq!(controller.fps(), 240, "the rate is untouched until then");
        clock.run(&mut controller, 2, congested());
        assert_eq!(controller.fps(), 165);
        assert!(controller.link_limits_fps());
        clock.run(&mut controller, 60, congested());
        assert_eq!(controller.fps(), MIN_FPS, "never below the minimum");
        // Recovery: frame rate before bitrate.
        clock.run(&mut controller, 8, CLEAR);
        assert!(controller.fps() > MIN_FPS);
        assert_eq!(controller.bitrate_kbps(), 2_500);
        clock.run(&mut controller, 2_000, CLEAR);
        assert_eq!((controller.fps(), controller.bitrate_kbps()), (240, 20_000));
        assert!(!controller.link_limits_fps());
    }

    #[test]
    fn late_acknowledgements_are_judged_in_time_not_frames() {
        // 30 unacknowledged frames are 250 ms at 120 fps, but only 62 ms at 480 fps.
        let lag = Feedback { unacked_frames: Some(30), ..CLEAR };
        for (fps, lowered) in [(120, true), (480, false)] {
            let mut clock = Clock(Instant::now());
            let mut controller = controller(fps);
            clock.run(&mut controller, 4, lag);
            assert_eq!(controller.bitrate_kbps() < 20_000, lowered, "{fps} fps");
        }
        // A client that never acknowledges is not treated as congested.
        let mut clock = Clock(Instant::now());
        let mut controller = controller(120);
        clock.run(&mut controller, 20, Feedback { unacked_frames: None, ..CLEAR });
        assert_eq!(controller.bitrate_kbps(), 20_000);
        // Skipped pictures are congestion whatever the acknowledgements say.
        clock.run(&mut controller, 2, Feedback { skipped: 3, ..CLEAR });
        assert!(controller.bitrate_kbps() < 20_000);
    }

    #[test]
    fn an_encoder_that_cannot_keep_up_lowers_the_frame_rate_for_good() {
        let mut clock = Clock(Instant::now());
        let mut controller = controller(240);
        // 6 ms per frame does not fit 4.17 ms.
        let slow = Feedback { encode_ms: 6.0, ..CLEAR };
        clock.run(&mut controller, 3, slow);
        assert_eq!(controller.fps(), 240);
        clock.run(&mut controller, 1, slow);
        assert_eq!(controller.fps(), 165);
        assert!(controller.encoder_limits_fps() && !controller.link_limits_fps());
        // 6 ms fits 165 fps (6.06 ms): it stays there, and a clear link does not push it
        // back to the rate the encoder failed at.
        clock.run(&mut controller, 400, slow);
        assert_eq!(controller.fps(), 165);
        assert_eq!(controller.bitrate_kbps(), 20_000, "the bitrate was never the problem");
    }

    #[test]
    fn updates_between_windows_change_nothing_and_base_rate_changes_apply() {
        let start = Instant::now();
        let mut controller = controller(120);
        controller.update(start, congested());
        for step in 1..50 {
            controller.update(start + Duration::from_millis(step), congested());
        }
        assert_eq!(controller.bitrate_kbps(), 20_000, "one window has passed, not fifty");
        assert!(!controller.due(start + Duration::from_millis(100)));
        assert!(controller.due(start + WINDOW));

        controller.set_base_fps(60);
        assert_eq!(controller.fps(), 60, "the device now reports 60 Hz");
        controller.set_base_fps(144);
        assert_eq!(controller.fps(), 144, "and back up when it reports more");
    }

    #[test]
    fn limits_hold_at_every_high_rate() {
        for fps in [144, 165, 240, 360, 480] {
            let mut clock = Clock(Instant::now());
            let mut controller = controller(fps);
            clock.run(&mut controller, 40, CLEAR);
            assert_eq!(controller.fps(), fps);
            clock.run(&mut controller, 100, congested());
            assert_eq!(controller.fps(), MIN_FPS);
            clock.run(&mut controller, 5_000, CLEAR);
            assert_eq!((controller.fps(), controller.bitrate_kbps()), (fps, 20_000), "{fps} fps");
        }
    }
}
