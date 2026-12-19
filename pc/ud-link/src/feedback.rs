//! `LinkFeedback`, the one struct a sender reads to adapt, and the small
//! estimators that fill it.

use std::collections::VecDeque;

/// What the sending side knows about the link right now. Counters are
/// totals since the link started.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LinkFeedback {
    /// Smoothed round-trip time.
    pub rtt_us: u32,
    /// Mean deviation of the round-trip time (RFC 6298 style, sampled every
    /// feedback tick).
    pub rtt_var_us: u32,
    /// Share of QUIC packets declared lost over the last second, 0..1.
    pub loss_ratio: f32,
    /// Congestion window in bytes.
    pub cwnd_bytes: u64,
    /// How long the oldest video frame has been waiting beyond one round
    /// trip. 0 when everything handed to the link is delivered.
    pub send_backlog_ms: u32,
    /// Video bytes handed to the link and not yet delivered (stream mode) or
    /// not yet put on the wire (datagram mode).
    pub send_backlog_bytes: u64,
    /// Receiver's delay slope in milliseconds per second; positive means a
    /// queue is building on the path.
    pub delay_trend_ms_per_s: f32,
    /// Receiver's arrival jitter (95th percentile above the minimum).
    pub jitter_us: u32,
    /// Frames the receiving application presented late.
    pub late_frames: u32,
    /// Pictures waiting in the receiver's decoder.
    pub decoder_queue: u16,
    /// Current path MTU (UDP payload) found by discovery.
    pub path_mtu: u16,
    /// Largest datagram the link accepts right now; 0 when the peer does
    /// not take datagrams.
    pub max_datagram: u16,
    /// QUIC packets sent and declared lost.
    pub sent_packets: u64,
    pub lost_packets: u64,
    /// Times the congestion controller reacted to loss.
    pub congestion_events: u64,
    /// Video fragments sent again after a NACK (datagram mode). QUIC's own
    /// retransmissions of stream data are not exposed by quinn;
    /// `lost_packets` is the nearest figure for stream mode.
    pub retransmits: u64,
    /// Parity fragments sent.
    pub fec_sent: u64,
    /// Data fragments the receiver rebuilt from parity.
    pub fec_recovered: u64,
    /// NACKs received from the peer.
    pub nacks: u64,
    /// Frames handed to the link, and frames cancelled as stale.
    pub frames_sent: u64,
    pub frames_cancelled: u64,
    /// Frames the receiver delivered to its application, and gave up on.
    pub frames_delivered: u32,
    pub frames_dropped: u32,
    /// Video payload bytes handed to the link.
    pub video_bytes_sent: u64,
    /// Milliseconds since the last receiver report; `u32::MAX` before the
    /// first one.
    pub report_age_ms: u32,
}

impl LinkFeedback {
    /// Length of [`LinkFeedback::encode`].
    pub const ENCODED_LEN: usize = 144;

    /// Fixed little-endian layout for wrappers that pass bytes: the fields
    /// in declaration order, `f32` as IEEE 754 bits (`README.md` lists the
    /// offsets).
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(Self::ENCODED_LEN);
        out.extend_from_slice(&self.rtt_us.to_le_bytes());
        out.extend_from_slice(&self.rtt_var_us.to_le_bytes());
        out.extend_from_slice(&self.loss_ratio.to_le_bytes());
        out.extend_from_slice(&self.cwnd_bytes.to_le_bytes());
        out.extend_from_slice(&self.send_backlog_ms.to_le_bytes());
        out.extend_from_slice(&self.send_backlog_bytes.to_le_bytes());
        out.extend_from_slice(&self.delay_trend_ms_per_s.to_le_bytes());
        out.extend_from_slice(&self.jitter_us.to_le_bytes());
        out.extend_from_slice(&self.late_frames.to_le_bytes());
        out.extend_from_slice(&self.decoder_queue.to_le_bytes());
        out.extend_from_slice(&self.path_mtu.to_le_bytes());
        out.extend_from_slice(&self.max_datagram.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&self.sent_packets.to_le_bytes());
        out.extend_from_slice(&self.lost_packets.to_le_bytes());
        out.extend_from_slice(&self.congestion_events.to_le_bytes());
        out.extend_from_slice(&self.retransmits.to_le_bytes());
        out.extend_from_slice(&self.fec_sent.to_le_bytes());
        out.extend_from_slice(&self.fec_recovered.to_le_bytes());
        out.extend_from_slice(&self.nacks.to_le_bytes());
        out.extend_from_slice(&self.frames_sent.to_le_bytes());
        out.extend_from_slice(&self.frames_cancelled.to_le_bytes());
        out.extend_from_slice(&self.frames_delivered.to_le_bytes());
        out.extend_from_slice(&self.frames_dropped.to_le_bytes());
        out.extend_from_slice(&self.video_bytes_sent.to_le_bytes());
        out.extend_from_slice(&self.report_age_ms.to_le_bytes());
        debug_assert_eq!(out.len(), Self::ENCODED_LEN);
        out
    }
}

/// Mean deviation of a sampled round-trip time.
#[derive(Debug, Default)]
pub struct RttVariance {
    smoothed_us: f64,
    deviation_us: f64,
    primed: bool,
}

impl RttVariance {
    pub fn sample(&mut self, rtt_us: u32) {
        let rtt = f64::from(rtt_us);
        if !self.primed {
            self.smoothed_us = rtt;
            self.deviation_us = rtt / 2.0;
            self.primed = true;
            return;
        }
        self.deviation_us = 0.75 * self.deviation_us + 0.25 * (self.smoothed_us - rtt).abs();
        self.smoothed_us = 0.875 * self.smoothed_us + 0.125 * rtt;
    }

    pub fn deviation_us(&self) -> u32 {
        self.deviation_us as u32
    }
}

/// Loss ratio over a sliding window of cumulative (sent, lost) counters.
#[derive(Debug)]
pub struct LossWindow {
    window_ms: u64,
    samples: VecDeque<(u64, u64, u64)>,
}

impl LossWindow {
    pub fn new(window_ms: u64) -> Self {
        Self { window_ms, samples: VecDeque::new() }
    }

    /// Adds the totals at `now_ms` and returns lost / sent over the window.
    pub fn sample(&mut self, now_ms: u64, sent_total: u64, lost_total: u64) -> f32 {
        self.samples.push_back((now_ms, sent_total, lost_total));
        while self.samples.len() > 2 && now_ms.saturating_sub(self.samples[1].0) >= self.window_ms {
            self.samples.pop_front();
        }
        let (_, sent0, lost0) = self.samples[0];
        let sent = sent_total.saturating_sub(sent0);
        let lost = lost_total.saturating_sub(lost0);
        if sent == 0 {
            0.0
        } else {
            (lost as f32 / sent as f32).min(1.0)
        }
    }
}

/// Tracks how the one-way delay of frames moves, from the sender's
/// `sendTsUs` and the receiver's arrival clock. The two clocks are not
/// synchronised; only changes matter.
#[derive(Debug)]
pub struct DelayTracker {
    trend_window_us: u64,
    min_window_us: u64,
    last_raw: Option<u32>,
    /// Unwrapped (arrival - send) in microseconds, offset by an arbitrary
    /// constant.
    relative_us: i64,
    samples: VecDeque<(u64, i64)>,
    /// Monotonic deque for the window minimum.
    minima: VecDeque<(u64, i64)>,
}

impl Default for DelayTracker {
    fn default() -> Self {
        Self::new(1_000_000, 10_000_000)
    }
}

impl DelayTracker {
    pub fn new(trend_window_us: u64, min_window_us: u64) -> Self {
        Self { trend_window_us, min_window_us, last_raw: None, relative_us: 0, samples: VecDeque::new(), minima: VecDeque::new() }
    }

    /// One frame: the sender's `sendTsUs` and the local arrival time.
    pub fn on_frame(&mut self, send_ts_us: u32, arrival_us: u64) {
        let raw = (arrival_us as u32).wrapping_sub(send_ts_us);
        if let Some(last) = self.last_raw {
            self.relative_us += i64::from(raw.wrapping_sub(last) as i32);
        }
        self.last_raw = Some(raw);
        let value = self.relative_us;

        self.samples.push_back((arrival_us, value));
        while self.samples.front().is_some_and(|(t, _)| arrival_us.saturating_sub(*t) > self.trend_window_us) {
            self.samples.pop_front();
        }
        while self.minima.back().is_some_and(|(_, v)| *v >= value) {
            self.minima.pop_back();
        }
        self.minima.push_back((arrival_us, value));
        while self.minima.front().is_some_and(|(t, _)| arrival_us.saturating_sub(*t) > self.min_window_us) {
            self.minima.pop_front();
        }
    }

    /// Least-squares slope of the delay over the trend window, in
    /// microseconds per second. 0 with fewer than four samples or less than
    /// a fifth of the window covered.
    pub fn trend_us_per_s(&self) -> i32 {
        let n = self.samples.len();
        if n < 4 {
            return 0;
        }
        let t0 = self.samples[0].0;
        let span = self.samples[n - 1].0 - t0;
        if span < self.trend_window_us / 5 {
            return 0;
        }
        let (mut st, mut sv, mut stt, mut stv) = (0f64, 0f64, 0f64, 0f64);
        for (t, v) in &self.samples {
            let t = (*t - t0) as f64 / 1e6;
            let v = *v as f64;
            st += t;
            sv += v;
            stt += t * t;
            stv += t * v;
        }
        let n = n as f64;
        let denom = n * stt - st * st;
        if denom.abs() < 1e-12 {
            return 0;
        }
        ((n * stv - st * sv) / denom).clamp(i32::MIN as f64, i32::MAX as f64) as i32
    }

    /// 95th percentile of the delay above the window minimum, over the
    /// trend window.
    pub fn jitter_us(&self) -> u32 {
        let Some((_, min)) = self.minima.front() else { return 0 };
        let mut above: Vec<i64> = self.samples.iter().map(|(_, v)| v - min).collect();
        if above.is_empty() {
            return 0;
        }
        above.sort_unstable();
        let index = ((above.len() as f64) * 0.95).ceil() as usize;
        above[index.clamp(1, above.len()) - 1].clamp(0, i64::from(u32::MAX)) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loss_window_forgets_old_loss() {
        let mut window = LossWindow::new(1000);
        assert_eq!(window.sample(0, 0, 0), 0.0);
        assert!((window.sample(500, 1000, 50) - 0.05).abs() < 1e-6);
        assert!((window.sample(1000, 2000, 50) - 0.025).abs() < 1e-6);
        // The lossy first half has left the window.
        let ratio = window.sample(1600, 3000, 50);
        assert_eq!(ratio, 0.0, "got {ratio}");
    }

    #[test]
    fn rtt_variance_settles_on_a_steady_link_and_grows_on_a_noisy_one() {
        let mut steady = RttVariance::default();
        for _ in 0..200 {
            steady.sample(4000);
        }
        assert!(steady.deviation_us() < 10);

        let mut noisy = RttVariance::default();
        for i in 0..200 {
            noisy.sample(if i % 2 == 0 { 4000 } else { 12_000 });
        }
        assert!(noisy.deviation_us() > 2000, "{}", noisy.deviation_us());
    }

    #[test]
    fn delay_trend_is_flat_for_constant_delay_and_positive_for_a_growing_queue() {
        let mut flat = DelayTracker::default();
        let mut growing = DelayTracker::default();
        for i in 0..120u64 {
            let send = (i * 16_667) as u32;
            flat.on_frame(send, 5_000_000 + i * 16_667 + 3_000);
            // 50 ms more delay every second
            growing.on_frame(send, 5_000_000 + i * 16_667 + 3_000 + i * 16_667 / 20);
        }
        assert!(flat.trend_us_per_s().abs() < 50, "{}", flat.trend_us_per_s());
        let trend = growing.trend_us_per_s();
        assert!((45_000..55_000).contains(&trend), "{trend}");
    }

    #[test]
    fn delay_tracker_survives_send_timestamp_wrap() {
        let mut tracker = DelayTracker::default();
        let start = u64::from(u32::MAX) - 500_000;
        for i in 0..120u64 {
            let t = start + i * 16_667;
            tracker.on_frame(t as u32, t + 2_000);
        }
        assert!(tracker.trend_us_per_s().abs() < 50);
        assert!(tracker.jitter_us() < 50);
    }

    #[test]
    fn jitter_is_the_spread_above_the_minimum() {
        let mut tracker = DelayTracker::default();
        for i in 0..100u64 {
            let extra = if i % 10 == 9 { 8_000 } else { 0 };
            tracker.on_frame((i * 10_000) as u32, i * 10_000 + 1_000 + extra);
        }
        let jitter = tracker.jitter_us();
        assert!((7_900..8_100).contains(&jitter), "{jitter}");
    }

    #[test]
    fn feedback_encodes_to_its_documented_length() {
        let feedback = LinkFeedback { rtt_us: 0x01020304, report_age_ms: 0x0a0b0c0d, ..Default::default() };
        let bytes = feedback.encode();
        assert_eq!(bytes.len(), LinkFeedback::ENCODED_LEN);
        assert_eq!(&bytes[..4], &[4, 3, 2, 1]);
        assert_eq!(&bytes[140..], &[0x0d, 0x0c, 0x0b, 0x0a]);
    }
}
