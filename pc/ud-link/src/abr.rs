//! Adaptive bitrate from [`LinkFeedback`], and the two backlog signals the
//! capture loop acts on. Pure logic with the clock passed in.

use crate::feedback::LinkFeedback;

/// Why the controller last changed (or kept) the bitrate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbrReason {
    /// Nothing to do: not clean for long enough, or inside a hold-off.
    Hold,
    /// Cut: the send backlog is above the threshold.
    CutBacklog,
    /// Cut: the receiver sees delay rising.
    CutDelay,
    /// Cut: loss above the threshold.
    CutLoss,
    /// Raised after a clean period.
    Raise,
}

/// Tuning of [`BitrateController`]. The defaults are the design's numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AbrConfig {
    pub min_bps: u32,
    pub max_bps: u32,
    pub start_bps: u32,
    /// Multiplier applied on a cut (0.85 = cut 15 %).
    pub cut_factor: f32,
    /// Growth per second while clean (0.05 = 5 % per second).
    pub raise_per_s: f32,
    /// How long the link must be clean before the bitrate rises.
    pub clean_hold_ms: u32,
    /// Loss ratio above which the bitrate is cut.
    pub loss_threshold: f32,
    /// Send backlog above which the bitrate is cut.
    pub backlog_threshold_ms: u32,
    /// Delay slope above which the bitrate is cut.
    pub delay_trend_threshold_ms_per_s: f32,
    /// Shortest time between two cuts, so one event is not punished twice
    /// before the encoder has followed the first cut.
    pub cut_holdoff_ms: u32,
}

impl Default for AbrConfig {
    fn default() -> Self {
        Self {
            min_bps: 1_000_000,
            max_bps: 80_000_000,
            start_bps: 20_000_000,
            cut_factor: 0.85,
            raise_per_s: 0.05,
            clean_hold_ms: 2000,
            loss_threshold: 0.02,
            backlog_threshold_ms: 34,
            delay_trend_threshold_ms_per_s: 25.0,
            cut_holdoff_ms: 250,
        }
    }
}

/// Cuts about 15 % on backlog, rising delay or loss above 2 %; raises about
/// 5 % per second after two clean seconds; stays inside its bounds.
#[derive(Debug)]
pub struct BitrateController {
    config: AbrConfig,
    bitrate: f64,
    last_update_ms: Option<u64>,
    last_cut_ms: Option<u64>,
    clean_since_ms: Option<u64>,
    reason: AbrReason,
}

impl BitrateController {
    pub fn new(config: AbrConfig) -> Self {
        let bitrate = f64::from(config.start_bps.clamp(config.min_bps, config.max_bps));
        Self { config, bitrate, last_update_ms: None, last_cut_ms: None, clean_since_ms: None, reason: AbrReason::Hold }
    }

    pub fn bitrate_bps(&self) -> u32 {
        self.bitrate as u32
    }

    pub fn reason(&self) -> AbrReason {
        self.reason
    }

    /// Changes the ceiling (for example the user's bitrate cap).
    pub fn set_max_bps(&mut self, max_bps: u32) {
        self.config.max_bps = max_bps.max(self.config.min_bps);
        self.bitrate = self.bitrate.min(f64::from(self.config.max_bps));
    }

    /// Feeds the latest feedback; call a few times a second. Returns the
    /// bitrate to give the encoder.
    pub fn update(&mut self, now_ms: u64, feedback: &LinkFeedback) -> u32 {
        let dt_ms = self.last_update_ms.map_or(0, |last| now_ms.saturating_sub(last));
        self.last_update_ms = Some(now_ms);

        let trouble = if feedback.send_backlog_ms > self.config.backlog_threshold_ms {
            Some(AbrReason::CutBacklog)
        } else if feedback.loss_ratio > self.config.loss_threshold {
            Some(AbrReason::CutLoss)
        } else if feedback.delay_trend_ms_per_s > self.config.delay_trend_threshold_ms_per_s {
            Some(AbrReason::CutDelay)
        } else {
            None
        };

        if let Some(reason) = trouble {
            self.clean_since_ms = None;
            let held = self.last_cut_ms.is_some_and(|last| now_ms.saturating_sub(last) < u64::from(self.config.cut_holdoff_ms));
            if held {
                self.reason = AbrReason::Hold;
            } else {
                self.bitrate *= f64::from(self.config.cut_factor);
                self.last_cut_ms = Some(now_ms);
                self.reason = reason;
            }
        } else {
            let clean_since = *self.clean_since_ms.get_or_insert(now_ms);
            if now_ms.saturating_sub(clean_since) >= u64::from(self.config.clean_hold_ms) {
                // Compounded, so the result does not depend on how often
                // the caller polls.
                self.bitrate *= (1.0 + f64::from(self.config.raise_per_s)).powf(dt_ms as f64 / 1000.0);
                self.reason = AbrReason::Raise;
            } else {
                self.reason = AbrReason::Hold;
            }
        }

        self.bitrate = self.bitrate.clamp(f64::from(self.config.min_bps), f64::from(self.config.max_bps));
        self.bitrate as u32
    }
}

/// Backlog above which the sender should drop what is queued and start again
/// from a keyframe.
pub const FLUSH_BACKLOG_MS: u32 = 250;

/// True when the capture loop should skip this frame before encoding: the
/// link already holds more than two frame intervals of video. Skipping
/// before the encoder keeps the reference chain intact.
pub fn should_skip_capture(send_backlog_ms: u32, frame_interval_ms: f32) -> bool {
    send_backlog_ms as f32 > 2.0 * frame_interval_ms.max(1.0)
}

/// True when the backlog is so large that the queued frames are worthless:
/// cancel them (`Link::cancel_stale_frames`) and send a keyframe.
pub fn should_flush_to_keyframe(send_backlog_ms: u32) -> bool {
    send_backlog_ms > FLUSH_BACKLOG_MS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clean() -> LinkFeedback {
        LinkFeedback { rtt_us: 3000, ..Default::default() }
    }

    /// Runs a trace of (duration ms, feedback) at 100 ms steps and returns
    /// the bitrate after each step.
    fn run(controller: &mut BitrateController, start_ms: u64, trace: &[(u64, LinkFeedback)]) -> (u64, Vec<u32>) {
        let mut now = start_ms;
        let mut out = Vec::new();
        for (duration, feedback) in trace {
            for _ in 0..duration / 100 {
                now += 100;
                out.push(controller.update(now, feedback));
            }
        }
        (now, out)
    }

    #[test]
    fn holds_for_two_clean_seconds_then_raises_five_percent_a_second() {
        let mut controller = BitrateController::new(AbrConfig { start_bps: 10_000_000, ..Default::default() });
        let (_, rates) = run(&mut controller, 0, &[(2000, clean())]);
        assert!(rates.iter().all(|r| *r == 10_000_000), "no change before two clean seconds");
        let (_, rates) = run(&mut controller, 2000, &[(1000, clean())]);
        let after = *rates.last().unwrap();
        // The first step establishes the clean period's end; ten steps of
        // 100 ms then compound to 5 %.
        assert!((10_450_000..=10_510_000).contains(&after), "{after}");
        assert_eq!(controller.reason(), AbrReason::Raise);
    }

    #[test]
    fn cuts_fifteen_percent_on_each_kind_of_trouble() {
        for (feedback, reason) in [
            (LinkFeedback { send_backlog_ms: 60, ..clean() }, AbrReason::CutBacklog),
            (LinkFeedback { loss_ratio: 0.03, ..clean() }, AbrReason::CutLoss),
            (LinkFeedback { delay_trend_ms_per_s: 40.0, ..clean() }, AbrReason::CutDelay),
        ] {
            let mut controller = BitrateController::new(AbrConfig { start_bps: 20_000_000, ..Default::default() });
            let rate = controller.update(1000, &feedback);
            assert_eq!(rate, 17_000_000);
            assert_eq!(controller.reason(), reason);
        }
    }

    #[test]
    fn loss_at_or_below_two_percent_is_tolerated() {
        let mut controller = BitrateController::new(AbrConfig::default());
        let rate = controller.update(1000, &LinkFeedback { loss_ratio: 0.02, ..clean() });
        assert_eq!(rate, 20_000_000);
    }

    #[test]
    fn repeated_trouble_cuts_once_per_holdoff_and_stops_at_the_floor() {
        let config = AbrConfig { start_bps: 20_000_000, min_bps: 5_000_000, ..Default::default() };
        let mut controller = BitrateController::new(config);
        let bad = LinkFeedback { send_backlog_ms: 100, ..clean() };
        // 1 s of trouble at 100 ms steps with a 250 ms hold-off: cuts at
        // 100, 400, 700 and 1000 ms.
        let (now, rates) = run(&mut controller, 0, &[(1000, bad)]);
        let expected = (20_000_000f64 * 0.85f64.powi(4)) as u32;
        assert!(rates.last().unwrap().abs_diff(expected) < 10, "{:?} vs {expected}", rates.last());
        let (_, rates) = run(&mut controller, now, &[(20_000, bad)]);
        assert_eq!(*rates.last().unwrap(), 5_000_000);
    }

    #[test]
    fn recovers_towards_the_ceiling_after_trouble_and_never_passes_it() {
        let config = AbrConfig { start_bps: 20_000_000, max_bps: 24_000_000, ..Default::default() };
        let mut controller = BitrateController::new(config);
        let bad = LinkFeedback { loss_ratio: 0.1, ..clean() };
        let (now, rates) = run(&mut controller, 0, &[(500, bad)]);
        let low = *rates.last().unwrap();
        assert!(low < 20_000_000);
        // Trouble resets the clean timer: two more seconds without change.
        let (now, rates) = run(&mut controller, now, &[(2000, clean())]);
        assert_eq!(*rates.last().unwrap(), low);
        let (_, rates) = run(&mut controller, now, &[(60_000, clean())]);
        assert_eq!(*rates.last().unwrap(), 24_000_000);
        assert!(rates.windows(2).all(|w| w[1] >= w[0]), "monotonic while clean");
    }

    #[test]
    fn synthetic_congestion_trace_ends_below_the_bottleneck() {
        // A 12 Mbit/s bottleneck: above it the backlog grows, below it the
        // link is clean. The controller should settle around the bottleneck
        // instead of oscillating to the floor or the ceiling.
        let mut controller = BitrateController::new(AbrConfig { start_bps: 30_000_000, ..Default::default() });
        let bottleneck = 12_000_000f64;
        let mut backlog_ms = 0f64;
        let mut now = 0u64;
        let mut rates = Vec::new();
        for _ in 0..600 {
            now += 100;
            let rate = f64::from(controller.bitrate_bps());
            // Queue change over 100 ms, in milliseconds of video at the
            // bottleneck rate.
            backlog_ms = (backlog_ms + (rate - bottleneck) / bottleneck * 100.0).max(0.0);
            let feedback = LinkFeedback { send_backlog_ms: backlog_ms as u32, ..clean() };
            rates.push(controller.update(now, &feedback));
        }
        let tail = &rates[300..];
        let mean = tail.iter().map(|r| f64::from(*r)).sum::<f64>() / tail.len() as f64;
        assert!((8_000_000.0..13_500_000.0).contains(&mean), "mean {mean}");
        assert!(tail.iter().all(|r| *r > 5_000_000 && *r < 16_000_000), "bounded oscillation");
    }

    #[test]
    fn capture_skip_and_flush_thresholds() {
        // 60 fps: skip above two intervals (33.3 ms).
        assert!(!should_skip_capture(33, 16.667));
        assert!(should_skip_capture(34, 16.667));
        // 120 fps
        assert!(should_skip_capture(17, 8.333));
        assert!(!should_flush_to_keyframe(250));
        assert!(should_flush_to_keyframe(251));
    }
}
