//! A lossy-link simulator: loss (random and in bursts), reordering, delay,
//! jitter, a rate cap with a bounded queue, and blackouts.
//!
//! * [`LinkModel`] is the pure decision ("drop this packet, or deliver it at
//!   time t"), seeded and deterministic, for tests that simulate the clock.
//! * [`LossyProxy`] is a real UDP relay on loopback that applies one model
//!   per direction, for tests and measurements with real QUIC endpoints.
//!   It runs on plain threads and needs no async runtime.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// What one direction of the link does to packets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Impairment {
    /// Probability that a packet is lost on its own, 0..1.
    pub loss: f64,
    /// Probability per packet of entering a loss burst (Gilbert-Elliott bad
    /// state), 0..1.
    pub burst_enter: f64,
    /// Mean number of packets lost in a burst.
    pub burst_len: f64,
    /// Probability that a packet is held back and overtaken.
    pub reorder: f64,
    /// How long a reordered packet is held back.
    pub reorder_extra_us: u64,
    /// Fixed one-way delay.
    pub delay_us: u64,
    /// Uniform extra delay in `0..=jitter_us` per packet. Order is kept, as
    /// in a queue: a packet never leaves before the one in front of it.
    /// Use `reorder` to make packets overtake.
    pub jitter_us: u64,
    /// Rate cap in bits per second; 0 = unlimited.
    pub rate_bps: u64,
    /// Longest wait in the rate cap's queue; a packet that would wait
    /// longer is dropped (tail drop).
    pub max_queue_us: u64,
}

impl Default for Impairment {
    fn default() -> Self {
        Self {
            loss: 0.0,
            burst_enter: 0.0,
            burst_len: 1.0,
            reorder: 0.0,
            reorder_extra_us: 3_000,
            delay_us: 0,
            jitter_us: 0,
            rate_bps: 0,
            max_queue_us: 100_000,
        }
    }
}

impl Impairment {
    /// True when packets pass untouched and at once.
    pub fn is_clean(&self) -> bool {
        self.loss <= 0.0 && self.burst_enter <= 0.0 && self.reorder <= 0.0 && self.delay_us == 0 && self.jitter_us == 0 && self.rate_bps == 0
    }
}

/// Fate of one packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Drop,
    Deliver { at_us: u64 },
}

/// SplitMix64: small, seedable, good enough for a simulator. Not for keys.
#[derive(Debug, Clone)]
pub struct SimRng(u64);

impl SimRng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in 0..1.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn chance(&mut self, probability: f64) -> bool {
        probability > 0.0 && self.unit() < probability
    }
}

/// One direction of a simulated link. Deterministic for a given seed and
/// sequence of calls.
#[derive(Debug)]
pub struct LinkModel {
    impairment: Impairment,
    rng: SimRng,
    in_burst: bool,
    blackout: bool,
    /// When the rate cap's queue is empty again.
    queue_free_us: u64,
    /// Delivery time of the last packet that was not held back.
    last_at_us: u64,
    passed: u64,
    dropped: u64,
}

impl LinkModel {
    pub fn new(impairment: Impairment, seed: u64) -> Self {
        Self { impairment, rng: SimRng::new(seed), in_burst: false, blackout: false, queue_free_us: 0, last_at_us: 0, passed: 0, dropped: 0 }
    }

    pub fn set_impairment(&mut self, impairment: Impairment) {
        self.impairment = impairment;
    }

    /// While set, every packet is dropped.
    pub fn set_blackout(&mut self, blackout: bool) {
        self.blackout = blackout;
    }

    pub fn passed(&self) -> u64 {
        self.passed
    }

    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Decides the fate of a packet of `size` bytes that enters at `now_us`.
    pub fn decide(&mut self, now_us: u64, size: usize) -> Verdict {
        let imp = self.impairment;
        if self.blackout {
            self.dropped += 1;
            return Verdict::Drop;
        }
        // Burst loss: once in the bad state, leave it with probability
        // 1 / burst_len per packet.
        if self.in_burst {
            if self.rng.chance(1.0 / imp.burst_len.max(1.0)) {
                self.in_burst = false;
            }
        } else if self.rng.chance(imp.burst_enter) {
            self.in_burst = true;
        }
        if self.in_burst || self.rng.chance(imp.loss) {
            self.dropped += 1;
            return Verdict::Drop;
        }

        let mut at = now_us;
        if imp.rate_bps > 0 {
            let start = self.queue_free_us.max(now_us);
            if start - now_us > imp.max_queue_us {
                self.dropped += 1;
                return Verdict::Drop;
            }
            let serialise_us = (size as u64 * 8).saturating_mul(1_000_000) / imp.rate_bps;
            self.queue_free_us = start + serialise_us;
            at = self.queue_free_us;
        }
        at += imp.delay_us;
        if imp.jitter_us > 0 {
            at += self.rng.next_u64() % (imp.jitter_us + 1);
        }
        at = at.max(self.last_at_us);
        if self.rng.chance(imp.reorder) {
            // Held back: later packets overtake it.
            at += imp.reorder_extra_us;
        } else {
            self.last_at_us = at;
        }
        self.passed += 1;
        Verdict::Deliver { at_us: at }
    }
}

// ---------------------------------------------------------------------------
// UDP relay
// ---------------------------------------------------------------------------

struct Scheduled {
    at: Instant,
    order: u64,
    packet: Vec<u8>,
    to: SocketAddr,
}

impl PartialEq for Scheduled {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at && self.order == other.order
    }
}
impl Eq for Scheduled {}
impl PartialOrd for Scheduled {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Scheduled {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.at, self.order).cmp(&(other.at, other.order))
    }
}

struct Direction {
    model: Mutex<LinkModel>,
    queue: Mutex<BinaryHeap<Reverse<Scheduled>>>,
    wake: Condvar,
    order: AtomicU64,
}

impl Direction {
    fn new(impairment: Impairment, seed: u64) -> Self {
        Self { model: Mutex::new(LinkModel::new(impairment, seed)), queue: Mutex::new(BinaryHeap::new()), wake: Condvar::new(), order: AtomicU64::new(0) }
    }
}

struct ProxyShared {
    /// Faces the dialer.
    front: UdpSocket,
    /// Faces the listener.
    back: UdpSocket,
    target: Mutex<SocketAddr>,
    client: Mutex<Option<SocketAddr>>,
    /// Dialer to listener, and listener to dialer.
    up: Direction,
    down: Direction,
    stop: AtomicBool,
    epoch: Instant,
}

/// Counters of a [`LossyProxy`], per direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProxyStats {
    pub up_passed: u64,
    pub up_dropped: u64,
    pub down_passed: u64,
    pub down_dropped: u64,
}

/// A UDP relay between a dialer and a listener that applies an
/// [`Impairment`] in each direction. Dial [`LossyProxy::local_addr`]
/// instead of the listener. One dialer at a time: replies go to whoever
/// sent last.
pub struct LossyProxy {
    shared: Arc<ProxyShared>,
    threads: Vec<thread::JoinHandle<()>>,
    addr: SocketAddr,
}

impl LossyProxy {
    /// Starts a relay on a free loopback port in front of `target`. `up` is
    /// applied to packets going to the target, `down` to packets coming
    /// back.
    pub fn start(target: SocketAddr, up: Impairment, down: Impairment, seed: u64) -> io::Result<Self> {
        let loopback: SocketAddr = if target.is_ipv6() { "[::1]:0".parse().unwrap() } else { "127.0.0.1:0".parse().unwrap() };
        let front = UdpSocket::bind(loopback)?;
        let back = UdpSocket::bind(loopback)?;
        front.set_read_timeout(Some(Duration::from_millis(50)))?;
        back.set_read_timeout(Some(Duration::from_millis(50)))?;
        let addr = front.local_addr()?;
        let shared = Arc::new(ProxyShared {
            front,
            back,
            target: Mutex::new(target),
            client: Mutex::new(None),
            up: Direction::new(up, seed),
            down: Direction::new(down, seed ^ 0x5DEE_CE66_D1CE_4E5B),
            stop: AtomicBool::new(false),
            epoch: Instant::now(),
        });

        let mut threads = Vec::new();
        for upward in [true, false] {
            let state = shared.clone();
            threads.push(thread::Builder::new().name("udlink-sim-rx".into()).spawn(move || receive_loop(&state, upward))?);
            let state = shared.clone();
            threads.push(thread::Builder::new().name("udlink-sim-tx".into()).spawn(move || send_loop(&state, upward))?);
        }
        Ok(Self { shared, threads, addr })
    }

    /// The address to dial.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Points the relay at another listener address (the device moved).
    pub fn set_target(&self, target: SocketAddr) {
        *self.shared.target.lock().unwrap() = target;
    }

    /// Drops everything in both directions while set.
    pub fn set_blackout(&self, blackout: bool) {
        self.shared.up.model.lock().unwrap().set_blackout(blackout);
        self.shared.down.model.lock().unwrap().set_blackout(blackout);
    }

    pub fn set_impairment(&self, up: Impairment, down: Impairment) {
        self.shared.up.model.lock().unwrap().set_impairment(up);
        self.shared.down.model.lock().unwrap().set_impairment(down);
    }

    pub fn stats(&self) -> ProxyStats {
        let up = self.shared.up.model.lock().unwrap();
        let down = self.shared.down.model.lock().unwrap();
        ProxyStats { up_passed: up.passed(), up_dropped: up.dropped(), down_passed: down.passed(), down_dropped: down.dropped() }
    }
}

impl Drop for LossyProxy {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.up.wake.notify_all();
        self.shared.down.wake.notify_all();
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
    }
}

fn receive_loop(shared: &ProxyShared, upward: bool) {
    let (socket, direction) = if upward { (&shared.front, &shared.up) } else { (&shared.back, &shared.down) };
    let mut buffer = vec![0u8; 65_536];
    while !shared.stop.load(Ordering::Relaxed) {
        let (len, from) = match socket.recv_from(&mut buffer) {
            Ok(received) => received,
            // Timeouts, and on Windows the "connection reset" a UDP socket
            // reports after an ICMP port-unreachable.
            Err(_) => continue,
        };
        let to = if upward {
            *shared.client.lock().unwrap() = Some(from);
            *shared.target.lock().unwrap()
        } else {
            match *shared.client.lock().unwrap() {
                Some(client) => client,
                None => continue,
            }
        };
        let now = Instant::now();
        let now_us = now.duration_since(shared.epoch).as_micros() as u64;
        let verdict = direction.model.lock().unwrap().decide(now_us, len);
        let Verdict::Deliver { at_us } = verdict else { continue };
        let at = shared.epoch + Duration::from_micros(at_us);
        let scheduled = Scheduled { at, order: direction.order.fetch_add(1, Ordering::Relaxed), packet: buffer[..len].to_vec(), to };
        direction.queue.lock().unwrap().push(Reverse(scheduled));
        direction.wake.notify_one();
    }
}

fn send_loop(shared: &ProxyShared, upward: bool) {
    let (socket, direction) = if upward { (&shared.back, &shared.up) } else { (&shared.front, &shared.down) };
    loop {
        let mut queue = direction.queue.lock().unwrap();
        if shared.stop.load(Ordering::Relaxed) {
            return;
        }
        let now = Instant::now();
        match queue.peek() {
            None => {
                let _unused = direction.wake.wait_timeout(queue, Duration::from_millis(50)).unwrap();
            }
            Some(Reverse(next)) if next.at <= now => {
                let Reverse(next) = queue.pop().expect("peeked");
                drop(queue);
                let _ = socket.send_to(&next.packet, next.to);
            }
            Some(Reverse(next)) => {
                // `thread::sleep` is precise to well under a millisecond on
                // current systems; a condition variable is not, so sleep in
                // short steps instead of waiting on it.
                let wait = (next.at - now).min(Duration::from_micros(500));
                drop(queue);
                thread::sleep(wait);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(model: &mut LinkModel, packets: u64, spacing_us: u64, size: usize) -> Vec<Option<u64>> {
        (0..packets)
            .map(|i| match model.decide(i * spacing_us, size) {
                Verdict::Drop => None,
                Verdict::Deliver { at_us } => Some(at_us),
            })
            .collect()
    }

    #[test]
    fn a_clean_link_delivers_everything_at_once() {
        let mut model = LinkModel::new(Impairment::default(), 1);
        let fates = run(&mut model, 1000, 100, 1200);
        assert!(fates.iter().enumerate().all(|(i, at)| *at == Some(i as u64 * 100)));
        assert!(Impairment::default().is_clean());
    }

    #[test]
    fn the_same_seed_gives_the_same_fates() {
        let impairment = Impairment { loss: 0.1, jitter_us: 2_000, reorder: 0.05, ..Default::default() };
        let a = run(&mut LinkModel::new(impairment, 42), 5000, 100, 1200);
        let b = run(&mut LinkModel::new(impairment, 42), 5000, 100, 1200);
        let c = run(&mut LinkModel::new(impairment, 43), 5000, 100, 1200);
        assert_eq!(a, b);
        assert_ne!(a, c);
    }

    #[test]
    fn random_loss_matches_its_probability() {
        let mut model = LinkModel::new(Impairment { loss: 0.05, ..Default::default() }, 7);
        run(&mut model, 100_000, 100, 1200);
        let ratio = model.dropped() as f64 / 100_000.0;
        assert!((0.045..0.055).contains(&ratio), "{ratio}");
    }

    #[test]
    fn burst_loss_comes_in_runs_of_about_the_configured_length() {
        let mut model = LinkModel::new(Impairment { burst_enter: 0.01, burst_len: 8.0, ..Default::default() }, 11);
        let fates = run(&mut model, 200_000, 100, 1200);
        let mut runs = Vec::new();
        let mut current = 0u32;
        for fate in &fates {
            if fate.is_none() {
                current += 1;
            } else if current > 0 {
                runs.push(current);
                current = 0;
            }
        }
        let mean = runs.iter().map(|r| f64::from(*r)).sum::<f64>() / runs.len() as f64;
        assert!((6.5..9.5).contains(&mean), "mean run {mean}");
        assert!(runs.len() > 1000);
    }

    #[test]
    fn delay_and_jitter_stay_inside_their_bounds_and_keep_the_order() {
        let mut model = LinkModel::new(Impairment { delay_us: 10_000, jitter_us: 4_000, ..Default::default() }, 3);
        let fates = run(&mut model, 10_000, 100, 1200);
        let mut last = 0;
        let mut spread = (u64::MAX, 0);
        for (i, at) in fates.iter().enumerate() {
            let at = at.unwrap();
            let extra = at - i as u64 * 100;
            assert!((10_000..=14_000).contains(&extra));
            assert!(at >= last, "packet {i} overtook its predecessor");
            last = at;
            spread = (spread.0.min(extra), spread.1.max(extra));
        }
        assert!(spread.1 - spread.0 > 2_000, "the delay really varies: {spread:?}");
    }

    #[test]
    fn explicit_reordering_holds_back_the_configured_share() {
        let mut model = LinkModel::new(Impairment { reorder: 0.1, reorder_extra_us: 5_000, ..Default::default() }, 5);
        let fates = run(&mut model, 50_000, 100, 1200);
        let held = fates.iter().enumerate().filter(|(i, at)| at.unwrap() == *i as u64 * 100 + 5_000).count();
        assert!((4_500..5_500).contains(&held), "{held}");
        // The others are not delayed by the ones held back.
        let on_time = fates.iter().enumerate().filter(|(i, at)| at.unwrap() == *i as u64 * 100).count();
        assert_eq!(on_time + held, 50_000);
    }

    #[test]
    fn the_rate_cap_spaces_packets_and_drops_beyond_its_queue() {
        // 1200-byte packets at 9.6 Mbit/s take exactly 1 ms each.
        let impairment = Impairment { rate_bps: 9_600_000, max_queue_us: 20_000, ..Default::default() };
        let mut model = LinkModel::new(impairment, 9);
        // 100 packets at once: the first 21 fit the 20 ms queue.
        let fates: Vec<_> = (0..100).map(|_| model.decide(0, 1200)).collect();
        let delivered: Vec<u64> = fates
            .iter()
            .filter_map(|v| match v {
                Verdict::Deliver { at_us } => Some(*at_us),
                Verdict::Drop => None,
            })
            .collect();
        assert_eq!(delivered.len(), 21);
        assert_eq!(delivered[0], 1_000);
        assert_eq!(delivered[20], 21_000);
        // Below the cap nothing queues.
        let mut model = LinkModel::new(impairment, 9);
        let fates = run(&mut model, 1000, 2_000, 1200);
        assert!(fates.iter().enumerate().all(|(i, at)| *at == Some(i as u64 * 2_000 + 1_000)));
    }

    #[test]
    fn a_blackout_drops_everything_until_it_ends() {
        let mut model = LinkModel::new(Impairment::default(), 1);
        model.set_blackout(true);
        assert_eq!(model.decide(0, 100), Verdict::Drop);
        model.set_blackout(false);
        assert_eq!(model.decide(10, 100), Verdict::Deliver { at_us: 10 });
        assert_eq!((model.passed(), model.dropped()), (1, 1));
    }

    #[test]
    fn the_proxy_relays_both_ways_and_applies_loss_and_delay() {
        let server = UdpSocket::bind("127.0.0.1:0").unwrap();
        server.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let up = Impairment { delay_us: 20_000, ..Default::default() };
        let down = Impairment { loss: 0.5, ..Default::default() };
        let proxy = LossyProxy::start(server.local_addr().unwrap(), up, down, 99).unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        client.set_read_timeout(Some(Duration::from_millis(300))).unwrap();

        let mut buffer = [0u8; 64];
        let started = Instant::now();
        client.send_to(b"ping", proxy.local_addr()).unwrap();
        let (len, from) = server.recv_from(&mut buffer).unwrap();
        assert_eq!(&buffer[..len], b"ping");
        let took = started.elapsed();
        assert!(took >= Duration::from_millis(19), "delayed {took:?}");
        assert!(took < Duration::from_millis(60), "not much more than the delay: {took:?}");

        // Replies come back through the proxy with half of them lost.
        for i in 0..200u8 {
            server.send_to(&[i], from).unwrap();
        }
        let mut got = 0;
        while client.recv_from(&mut buffer).is_ok() {
            got += 1;
        }
        assert!((60..140).contains(&got), "{got} of 200");
        let stats = proxy.stats();
        assert_eq!(stats.up_passed, 1);
        assert_eq!(stats.down_passed + stats.down_dropped, 200);

        proxy.set_blackout(true);
        client.send_to(b"lost", proxy.local_addr()).unwrap();
        server.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        assert!(server.recv_from(&mut buffer).is_err());
    }
}
