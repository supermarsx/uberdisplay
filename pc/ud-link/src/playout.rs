//! Playout clock for the receiver: when to present a picture, without any
//! wall-clock synchronisation between the two machines.
//!
//! `offset` is the smallest (arrival time − capture time) seen over a
//! window; a picture is due at `captureTs + offset + D`. `D` is fixed, or
//! automatic: 0 while arrival jitter is low, otherwise the 95th percentile
//! of the jitter, capped at 100 ms. A late picture is to be shown at once;
//! nothing here ever says "skip".

use std::collections::VecDeque;

/// Upper bound of the playout delay.
pub const MAX_PLAYOUT_DELAY_US: u64 = 100_000;

/// How the playout delay `D` is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayoutDelay {
    /// From measured jitter.
    Auto,
    /// A fixed delay in milliseconds, 0..=100.
    FixedMs(u32),
}

/// Tuning of [`PlayoutClock`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlayoutConfig {
    pub delay: PlayoutDelay,
    /// Window of the minimum-offset tracking and the jitter percentile.
    pub window_us: u64,
    /// Automatic delay stays 0 while the 95th percentile of jitter is below
    /// this.
    pub low_jitter_us: u64,
}

impl Default for PlayoutConfig {
    fn default() -> Self {
        Self { delay: PlayoutDelay::Auto, window_us: 10_000_000, low_jitter_us: 2_000 }
    }
}

/// When to show one picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Playout {
    /// Presentation time on the receiver's clock (the clock `arrival_us`
    /// was read from). Never earlier than the arrival.
    pub present_at_us: u64,
    /// How far past its slot the picture already was on arrival; 0 when it
    /// is on time.
    pub late_us: u64,
    /// The playout delay `D` in force.
    pub delay_us: u64,
}

/// See the module text.
#[derive(Debug)]
pub struct PlayoutClock {
    config: PlayoutConfig,
    /// (arrival, arrival − capture) per frame inside the window.
    samples: VecDeque<(u64, i64)>,
    /// Monotonic deque: candidates for the window minimum.
    minima: VecDeque<(u64, i64)>,
    auto_delay_us: u64,
    frames_since_estimate: u32,
    late_frames: u64,
}

impl PlayoutClock {
    pub fn new(config: PlayoutConfig) -> Self {
        Self { config, samples: VecDeque::new(), minima: VecDeque::new(), auto_delay_us: 0, frames_since_estimate: 0, late_frames: 0 }
    }

    pub fn set_delay(&mut self, delay: PlayoutDelay) {
        self.config.delay = delay;
    }

    /// The delay `D` in force, in microseconds.
    pub fn delay_us(&self) -> u64 {
        match self.config.delay {
            PlayoutDelay::Auto => self.auto_delay_us,
            PlayoutDelay::FixedMs(ms) => (u64::from(ms) * 1000).min(MAX_PLAYOUT_DELAY_US),
        }
    }

    /// Pictures that arrived after their slot.
    pub fn late_frames(&self) -> u64 {
        self.late_frames
    }

    /// 95th percentile of the arrival jitter over the window.
    pub fn jitter_p95_us(&self) -> u64 {
        let Some((_, min)) = self.minima.front() else { return 0 };
        let mut above: Vec<i64> = self.samples.iter().map(|(_, d)| d - min).collect();
        if above.is_empty() {
            return 0;
        }
        above.sort_unstable();
        let index = ((above.len() as f64) * 0.95).ceil() as usize;
        above[index.clamp(1, above.len()) - 1].max(0) as u64
    }

    /// One frame: its `captureTs100ns` and the time it became available on
    /// the receiver's own monotonic clock, in microseconds.
    pub fn on_frame(&mut self, capture_ts_100ns: u64, arrival_us: u64) -> Playout {
        let capture_us = capture_ts_100ns / 10;
        let diff = arrival_us as i64 - capture_us as i64;

        self.samples.push_back((arrival_us, diff));
        while self.samples.front().is_some_and(|(t, _)| arrival_us.saturating_sub(*t) > self.config.window_us) {
            self.samples.pop_front();
        }
        while self.minima.back().is_some_and(|(_, d)| *d >= diff) {
            self.minima.pop_back();
        }
        self.minima.push_back((arrival_us, diff));
        while self.minima.front().is_some_and(|(t, _)| arrival_us.saturating_sub(*t) > self.config.window_us) {
            self.minima.pop_front();
        }
        let offset = self.minima.front().map_or(diff, |(_, d)| *d);

        self.frames_since_estimate += 1;
        if self.frames_since_estimate >= 16 || self.samples.len() <= 16 {
            self.frames_since_estimate = 0;
            let p95 = self.jitter_p95_us();
            self.auto_delay_us = if p95 < self.config.low_jitter_us { 0 } else { p95.min(MAX_PLAYOUT_DELAY_US) };
        }

        let delay_us = self.delay_us();
        // How far behind the fastest path this frame is.
        let behind = (diff - offset).max(0) as u64;
        let late_us = behind.saturating_sub(delay_us);
        if late_us > 0 {
            self.late_frames += 1;
        }
        Playout { present_at_us: arrival_us + delay_us.saturating_sub(behind), late_us, delay_us }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Capture clock in 100 ns units, one frame every 16,667 µs, starting
    /// far from the receiver's clock.
    fn capture(i: u64) -> u64 {
        7_000_000_000 + i * 166_670
    }

    #[test]
    fn steady_arrivals_play_immediately_with_no_delay() {
        let mut clock = PlayoutClock::new(PlayoutConfig::default());
        for i in 0..300 {
            let arrival = 1_000_000 + i * 16_667 + 4_000;
            let playout = clock.on_frame(capture(i), arrival);
            assert_eq!(playout.delay_us, 0);
            assert!(playout.present_at_us - arrival <= 1, "frame {i}");
        }
        assert!(clock.jitter_p95_us() < 100);
    }

    #[test]
    fn jittery_arrivals_get_the_95th_percentile_as_delay_and_are_smoothed() {
        let mut clock = PlayoutClock::new(PlayoutConfig::default());
        let mut late = 0;
        let mut last = Playout { present_at_us: 0, late_us: 0, delay_us: 0 };
        for i in 0..600u64 {
            // Every fourth frame is 12 ms slower; one in 50 is 30 ms slower.
            let extra = if i % 50 == 49 {
                30_000
            } else if i % 4 == 3 {
                12_000
            } else {
                0
            };
            let arrival = 1_000_000 + i * 16_667 + 4_000 + extra;
            last = clock.on_frame(capture(i), arrival);
            if i > 100 && last.late_us > 0 {
                late += 1;
            }
            if i > 100 && extra == 12_000 {
                // A frame inside the delay budget is presented exactly at
                // its slot: capture + offset + D.
                let slot = 1_000_000 + i * 16_667 + 4_000 + last.delay_us;
                assert!(last.present_at_us.abs_diff(slot) <= 1, "frame {i}");
            }
        }
        assert!((11_000..=13_000).contains(&last.delay_us), "delay {}", last.delay_us);
        // Only the 30 ms outliers are late: 2 % of frames.
        assert!((8..=12).contains(&late), "late {late}");
    }

    #[test]
    fn automatic_delay_is_capped_at_100_ms() {
        let mut clock = PlayoutClock::new(PlayoutConfig::default());
        let mut last = None;
        for i in 0..200u64 {
            let extra = if i % 2 == 1 { 400_000 } else { 0 };
            last = Some(clock.on_frame(capture(i), 1_000_000 + i * 16_667 + extra));
        }
        assert_eq!(last.unwrap().delay_us, MAX_PLAYOUT_DELAY_US);
    }

    #[test]
    fn fixed_delay_is_used_as_given_and_capped() {
        let mut clock = PlayoutClock::new(PlayoutConfig { delay: PlayoutDelay::FixedMs(20), ..Default::default() });
        let first = clock.on_frame(capture(0), 1_000_000);
        assert_eq!(first.delay_us, 20_000);
        assert_eq!(first.present_at_us, 1_020_000);
        // 5 ms slower than the fastest: shown 15 ms after arrival.
        let second = clock.on_frame(capture(1), 1_000_000 + 16_667 + 5_000);
        assert_eq!(second.present_at_us, 1_000_000 + 16_667 + 20_000);
        assert_eq!(second.late_us, 0);
        // 50 ms slower: late by 30 ms, shown at once.
        let third = clock.on_frame(capture(2), 1_000_000 + 2 * 16_667 + 50_000);
        assert_eq!(third.late_us, 30_000);
        assert_eq!(third.present_at_us, 1_000_000 + 2 * 16_667 + 50_000);
        assert_eq!(clock.late_frames(), 1);

        clock.set_delay(PlayoutDelay::FixedMs(500));
        assert_eq!(clock.delay_us(), MAX_PLAYOUT_DELAY_US);
    }

    #[test]
    fn offset_follows_a_path_that_got_slower_after_the_window() {
        let config = PlayoutConfig { window_us: 1_000_000, ..Default::default() };
        let mut clock = PlayoutClock::new(config);
        for i in 0..120u64 {
            clock.on_frame(capture(i), 1_000_000 + i * 16_667);
        }
        // The path is now 20 ms slower for good. At first that is lateness;
        // once the old minimum leaves the window it is the new baseline.
        let mut last = None;
        for i in 120..360u64 {
            last = Some(clock.on_frame(capture(i), 1_000_000 + i * 16_667 + 20_000));
        }
        let last = last.unwrap();
        assert_eq!(last.late_us, 0);
        assert_eq!(last.delay_us, 0);
    }
}
