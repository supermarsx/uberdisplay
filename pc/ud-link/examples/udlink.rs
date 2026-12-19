//! `udlink`: push synthetic video over the link and print what happens.
//!
//! ```text
//! udlink serve    [--listen ADDR] [--transport quic|tcp]
//! udlink dial     ADDR [options]
//! udlink loopback [options]          serve and dial in one process
//! ```
//!
//! Options of `dial` and `loopback`:
//!
//! ```text
//! --transport quic|quic-dgram|tcp   video on streams, in datagrams, or the TCP baseline
//! --fps N          frames per second (60)
//! --mbps N         video bitrate in Mbit/s (20)
//! --seconds N      how long to run (10)
//! --keyint N       a keyframe every N frames (120); keyframes are 8x a normal frame
//! --fec off|10|20|40|auto           parity in datagram mode (off)
//! --cc cubic|newreno|bbr            congestion controller (cubic)
//! --mtu N          path MTU cap: 0 = discover, 1200, 1350, 1452 (0)
//! --no-skip        do not skip frames when the link is backed up
//! --abr            let the bitrate controller steer the bitrate
//! --pair-key HEX   64 hex digits: authenticate as a paired peer (both ends)
//! --require-pairing                 refuse unpaired peers
//! Injected into the path (QUIC only; a UDP relay in front of the listener):
//! --loss PCT  --burst LEN  --burst-enter PCT  --delay MS  --jitter MS
//! --reorder PCT  --rate MBPS  --seed N
//! ```
//!
//! Latency is "arrival minus capture" on the wall clock, so it is absolute
//! only when both ends run on one machine (`loopback`, or `serve` and `dial`
//! on the same PC). Across machines `serve` also prints the latency above
//! the smallest value seen, which needs no common clock.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ud_link::blocking::{Dialer, Link, Listener};
use ud_link::sim::{Impairment, LossyProxy};
use ud_link::wire::{self, Deframer};
use ud_link::{
    event, should_flush_to_keyframe, should_skip_capture, AbrConfig, BitrateController, ChannelClass, CongestionControl, DialTarget, DialerConfig,
    FecLevel, FrameHeader, Identity, LinkConfig, ListenerConfig, PeerDirectory, PeerTrust, PlayoutClock, PlayoutConfig, VideoMode,
    FRAME_FLAG_KEYFRAME, FRAME_HEADER_LEN,
};

const HOST_ID: &str = "ffeeddccbbaa99887766554433221100";
const DEVICE_ID: &str = "00112233445566778899aabbccddeeff";
/// `Command` packet asking for a keyframe: data type 16, command id 1.
const KEYFRAME_REQUEST: [u8; 5] = [16, 1, 0, 0, 0];
const DEFAULT_PORT: u16 = 1445;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Transport {
    Quic,
    QuicDatagram,
    Tcp,
}

#[derive(Clone)]
struct Options {
    transport: Transport,
    listen: SocketAddr,
    fps: f64,
    mbps: f64,
    seconds: u64,
    keyint: u64,
    fec: FecLevel,
    congestion: CongestionControl,
    mtu: u16,
    skip: bool,
    abr: bool,
    pair_key: Option<[u8; 32]>,
    require_pairing: bool,
    impairment: Impairment,
    seed: u64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            transport: Transport::Quic,
            listen: SocketAddr::from(([0, 0, 0, 0], DEFAULT_PORT)),
            fps: 60.0,
            mbps: 20.0,
            seconds: 10,
            keyint: 120,
            fec: FecLevel::Off,
            congestion: CongestionControl::Cubic,
            mtu: 0,
            skip: true,
            abr: false,
            pair_key: None,
            require_pairing: false,
            impairment: Impairment::default(),
            seed: 1,
        }
    }
}

fn usage() -> ! {
    eprintln!(
        "usage:\n  udlink serve [--listen ADDR] [--transport quic|tcp]\n  udlink dial ADDR [options]\n  udlink loopback [options]\n\
         options: --transport quic|quic-dgram|tcp --fps N --mbps N --seconds N --keyint N --fec off|10|20|40|auto\n\
         \x20        --cc cubic|newreno|bbr --mtu N --no-skip --abr --pair-key HEX --require-pairing\n\
         \x20        --loss PCT --burst LEN --burst-enter PCT --delay MS --jitter MS --reorder PCT --rate MBPS --seed N"
    );
    std::process::exit(2);
}

fn parse_options(args: &[String]) -> Options {
    let mut options = Options::default();
    let mut index = 0;
    let value = |index: &mut usize| -> String {
        *index += 1;
        args.get(*index).cloned().unwrap_or_else(|| usage())
    };
    let number = |text: String| -> f64 { text.parse().unwrap_or_else(|_| usage()) };
    while index < args.len() {
        match args[index].as_str() {
            "--transport" => {
                options.transport = match value(&mut index).as_str() {
                    "quic" => Transport::Quic,
                    "quic-dgram" | "udp" => Transport::QuicDatagram,
                    "tcp" => Transport::Tcp,
                    _ => usage(),
                }
            }
            "--listen" => options.listen = value(&mut index).parse().unwrap_or_else(|_| usage()),
            "--fps" => options.fps = number(value(&mut index)).clamp(1.0, 1000.0),
            "--mbps" => options.mbps = number(value(&mut index)).max(0.1),
            "--seconds" => options.seconds = number(value(&mut index)) as u64,
            "--keyint" => options.keyint = (number(value(&mut index)) as u64).max(1),
            "--fec" => {
                options.fec = match value(&mut index).as_str() {
                    "off" | "0" => FecLevel::Off,
                    "10" => FecLevel::Percent10,
                    "20" => FecLevel::Percent20,
                    "40" => FecLevel::Percent40,
                    "auto" => FecLevel::Auto,
                    _ => usage(),
                }
            }
            "--cc" => {
                options.congestion = match value(&mut index).as_str() {
                    "cubic" => CongestionControl::Cubic,
                    "newreno" => CongestionControl::NewReno,
                    "bbr" => CongestionControl::Bbr,
                    _ => usage(),
                }
            }
            "--mtu" => options.mtu = number(value(&mut index)) as u16,
            "--no-skip" => options.skip = false,
            "--abr" => options.abr = true,
            "--require-pairing" => options.require_pairing = true,
            "--pair-key" => {
                let text = value(&mut index);
                if text.len() != 64 {
                    usage();
                }
                let mut key = [0u8; 32];
                for (i, byte) in key.iter_mut().enumerate() {
                    *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).unwrap_or_else(|_| usage());
                }
                options.pair_key = Some(key);
            }
            "--loss" => options.impairment.loss = number(value(&mut index)) / 100.0,
            "--burst" => options.impairment.burst_len = number(value(&mut index)).max(1.0),
            "--burst-enter" => options.impairment.burst_enter = number(value(&mut index)) / 100.0,
            "--delay" => options.impairment.delay_us = (number(value(&mut index)) * 1000.0) as u64,
            "--jitter" => options.impairment.jitter_us = (number(value(&mut index)) * 1000.0) as u64,
            "--reorder" => options.impairment.reorder = number(value(&mut index)) / 100.0,
            "--rate" => options.impairment.rate_bps = (number(value(&mut index)) * 1e6) as u64,
            "--seed" => options.seed = number(value(&mut index)) as u64,
            _ => usage(),
        }
        index += 1;
    }
    options
}

fn link_config(options: &Options) -> LinkConfig {
    LinkConfig {
        video_mode: if options.transport == Transport::QuicDatagram { VideoMode::Datagram } else { VideoMode::Stream },
        fec: options.fec,
        congestion: options.congestion,
        mtu_cap: options.mtu,
        require_pairing: options.require_pairing,
        ..Default::default()
    }
}

fn wall_clock_100ns() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64 / 100)
}

// ---------------------------------------------------------------------------
// Synthetic frames
// ---------------------------------------------------------------------------

fn fnv1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811C_9DC5u32, |hash, byte| (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193))
}

/// Pseudo-random bytes whose last four are a checksum of the rest.
fn synthetic_frame(counter: u64, len: usize) -> Vec<u8> {
    let len = len.max(8);
    let mut state = counter.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut data = Vec::with_capacity(len);
    while data.len() < len - 4 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let bytes = state.to_le_bytes();
        let take = bytes.len().min(len - 4 - data.len());
        data.extend_from_slice(&bytes[..take]);
    }
    let checksum = fnv1a(&data);
    data.extend_from_slice(&checksum.to_le_bytes());
    data
}

fn frame_is_intact(data: &[u8]) -> bool {
    data.len() >= 8 && fnv1a(&data[..data.len() - 4]).to_le_bytes() == data[data.len() - 4..]
}

/// Sizes of the frame stream for a bitrate: keyframes are eight times a
/// normal frame, and the average comes out at the bitrate.
struct FrameSizes {
    keyint: u64,
    fps: f64,
}

impl FrameSizes {
    fn size(&self, bitrate_bps: f64, keyframe: bool) -> usize {
        let per_gop = bitrate_bps / 8.0 / self.fps * self.keyint as f64;
        let normal = per_gop / (self.keyint as f64 + 7.0);
        (if keyframe { normal * 8.0 } else { normal }) as usize
    }
}

// ---------------------------------------------------------------------------
// Statistics
// ---------------------------------------------------------------------------

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() as f64) * p).ceil() as usize;
    sorted[index.clamp(1, sorted.len()) - 1]
}

#[derive(Default)]
struct ReceiveStats {
    /// Latencies of the current second and of the whole run, in ms.
    second: Vec<f64>,
    all: Vec<f64>,
    bytes_second: u64,
    bytes_all: u64,
    frames_all: u64,
    corrupt: u64,
    keyframe_requests: u64,
    min_latency_ms: f64,
    first_at: Option<Instant>,
    last_at: Option<Instant>,
}

impl ReceiveStats {
    fn on_frame(&mut self, capture_ts_100ns: u64, len: usize, intact: bool) {
        let latency_ms = (wall_clock_100ns() as i64 - capture_ts_100ns as i64) as f64 / 10_000.0;
        if self.frames_all == 0 || latency_ms < self.min_latency_ms {
            self.min_latency_ms = latency_ms;
        }
        self.second.push(latency_ms);
        self.all.push(latency_ms);
        self.bytes_second += len as u64;
        self.bytes_all += len as u64;
        self.frames_all += 1;
        if !intact {
            self.corrupt += 1;
        }
        let now = Instant::now();
        self.first_at.get_or_insert(now);
        self.last_at = Some(now);
    }

    fn second_line(&mut self) -> String {
        let mut sorted = std::mem::take(&mut self.second);
        sorted.sort_by(f64::total_cmp);
        let line = format!(
            "{:3} fps {:6.2} Mbit/s  latency ms p50 {:7.2} p95 {:7.2} p99 {:7.2} max {:7.2}  (above min: p50 {:6.2} p99 {:6.2})",
            sorted.len(),
            self.bytes_second as f64 * 8.0 / 1e6,
            percentile(&sorted, 0.50),
            percentile(&sorted, 0.95),
            percentile(&sorted, 0.99),
            sorted.last().copied().unwrap_or(0.0),
            percentile(&sorted, 0.50) - self.min_latency_ms,
            percentile(&sorted, 0.99) - self.min_latency_ms,
        );
        self.bytes_second = 0;
        line
    }

    fn summary(&self) -> String {
        let mut sorted = self.all.clone();
        sorted.sort_by(f64::total_cmp);
        let span = match (self.first_at, self.last_at) {
            (Some(first), Some(last)) if last > first => (last - first).as_secs_f64(),
            _ => 1.0,
        };
        let mean = if sorted.is_empty() { 0.0 } else { sorted.iter().sum::<f64>() / sorted.len() as f64 };
        format!(
            "frames {} ({:.1} fps, {:.2} Mbit/s), corrupt {}, keyframe requests {}\n  latency ms: min {:.2} mean {:.2} p50 {:.2} p95 {:.2} p99 {:.2} max {:.2}",
            self.frames_all,
            self.frames_all as f64 / span,
            self.bytes_all as f64 * 8.0 / 1e6 / span,
            self.corrupt,
            self.keyframe_requests,
            sorted.first().copied().unwrap_or(0.0),
            mean,
            percentile(&sorted, 0.50),
            percentile(&sorted, 0.95),
            percentile(&sorted, 0.99),
            sorted.last().copied().unwrap_or(0.0),
        )
    }
}

// ---------------------------------------------------------------------------
// Receiving side
// ---------------------------------------------------------------------------

struct KnownHost(Option<[u8; 32]>);

impl PeerDirectory for KnownHost {
    fn lookup(&self, host_id: &str) -> PeerTrust {
        match (self.0, host_id == HOST_ID) {
            (Some(key), true) => PeerTrust::paired(key),
            _ => PeerTrust::unpaired(),
        }
    }
}

/// Receives frames on one QUIC link until it closes.
fn receive_quic(link: &Link, stats: &Mutex<ReceiveStats>, verbose: bool) {
    let info = link.info();
    if verbose {
        println!(
            "serve: host {} from {} ({}, certificate {})",
            info.peer_id,
            info.remote_addr,
            if info.paired { "paired" } else { "unpaired" },
            ud_link::fingerprint_short(&info.peer_fingerprint)
        );
    }
    let mut playout = PlayoutClock::new(PlayoutConfig::default());
    let started = Instant::now();
    let mut last_print = Instant::now();
    loop {
        match link.recv(200) {
            Ok(Some(received)) => match received.class {
                ChannelClass::Video => {
                    let Some(header) = FrameHeader::decode(&received.data) else { continue };
                    let unit = &received.data[FRAME_HEADER_LEN..];
                    stats.lock().unwrap().on_frame(header.capture_ts_100ns, unit.len(), frame_is_intact(unit));
                    playout.on_frame(header.capture_ts_100ns, started.elapsed().as_micros() as u64);
                    link.report_decoder(0, playout.late_frames() as u32);
                    // `FrameDone`: data type 4 and the encoder id.
                    let mut done = vec![4u8];
                    done.extend_from_slice(&(header.epoch as i32).to_le_bytes());
                    let _ = link.send(ChannelClass::Datagram, &done);
                }
                ChannelClass::Event if received.data == [event::KEYFRAME_NEEDED] => {
                    stats.lock().unwrap().keyframe_requests += 1;
                    let _ = link.send(ChannelClass::Control, &KEYFRAME_REQUEST);
                }
                _ => {}
            },
            Ok(None) => {}
            Err(error) => {
                if verbose {
                    println!("serve: link ended: {error}");
                }
                return;
            }
        }
        if verbose && last_print.elapsed() >= Duration::from_secs(1) {
            last_print = Instant::now();
            let report = link.receiver_report();
            let line = stats.lock().unwrap().second_line();
            println!(
                "serve: {line}  dropped {} fec-rebuilt {} nacks {} playout {:.1} ms",
                report.frames_dropped,
                report.fec_recovered,
                report.nacks_sent,
                playout.delay_us() as f64 / 1000.0
            );
        }
    }
}

fn open_listener(options: &Options, addr: SocketAddr) -> Listener {
    Listener::bind(ListenerConfig {
        bind: addr,
        device_id: DEVICE_ID.into(),
        identity: Identity::generate().expect("identity"),
        link: link_config(options),
        peers: Arc::new(KnownHost(options.pair_key)),
    })
    .unwrap_or_else(|error| {
        eprintln!("cannot listen on {addr}: {error}");
        std::process::exit(1);
    })
}

/// Reads the TCP baseline: hello line, then section 7.2 framing with
/// `Frame` packets that carry a timestamp.
fn receive_tcp(mut stream: TcpStream, stats: &Mutex<ReceiveStats>, verbose: bool) {
    let _ = stream.set_nodelay(true);
    let mut hello = [0u8; wire::HELLO_LEN];
    if stream.read_exact(&mut hello).is_err() || wire::decode_hello(&hello).is_none() {
        eprintln!("serve: bad hello line");
        return;
    }
    let mut deframer = Deframer::new(wire::DEFAULT_MAX_PACKET);
    let mut buffer = vec![0u8; 64 * 1024];
    let mut last_print = Instant::now();
    loop {
        let len = match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return,
            Ok(len) => len,
        };
        let Ok(packets) = deframer.feed(&buffer[..len]) else { return };
        for packet in packets {
            // data type 3, frame_meta with bit 7, timestamp, access unit
            if packet.len() >= 10 && packet[0] == 3 && packet[1] & 0x80 != 0 {
                let capture = u64::from_le_bytes(packet[2..10].try_into().unwrap());
                let unit = &packet[10..];
                stats.lock().unwrap().on_frame(capture, unit.len(), frame_is_intact(unit));
            }
        }
        if verbose && last_print.elapsed() >= Duration::from_secs(1) {
            last_print = Instant::now();
            println!("serve: {}", stats.lock().unwrap().second_line());
        }
    }
}

fn serve(options: &Options) {
    match options.transport {
        Transport::Tcp => {
            let listener = TcpListener::bind(options.listen).unwrap_or_else(|error| {
                eprintln!("cannot listen on {}: {error}", options.listen);
                std::process::exit(1);
            });
            println!("serve: TCP baseline on {}", options.listen);
            for stream in listener.incoming().flatten() {
                let stats = Mutex::new(ReceiveStats::default());
                receive_tcp(stream, &stats, true);
                println!("serve: {}", stats.lock().unwrap().summary());
            }
        }
        _ => {
            let listener = open_listener(options, options.listen);
            println!("serve: QUIC on UDP {} (ALPN uberdisplay/1)", listener.local_addr().unwrap());
            loop {
                for rejection in listener.take_rejections() {
                    println!("serve: refused {} ({}): {}", rejection.remote_addr, rejection.peer_id, rejection.reason);
                }
                let Ok(link) = listener.accept(500) else { continue };
                let stats = Mutex::new(ReceiveStats::default());
                receive_quic(&link, &stats, true);
                println!("serve: {}", stats.lock().unwrap().summary());
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Sending side
// ---------------------------------------------------------------------------

struct Pacer {
    start: Instant,
    interval: Duration,
    frame: u64,
}

impl Pacer {
    fn new(fps: f64) -> Self {
        Self { start: Instant::now(), interval: Duration::from_secs_f64(1.0 / fps), frame: 0 }
    }

    /// Sleeps until the next frame time and returns the frame's number.
    fn wait(&mut self) -> u64 {
        let due = self.start + self.interval.mul_f64(self.frame as f64);
        let now = Instant::now();
        if due > now {
            thread::sleep(due - now);
        }
        self.frame += 1;
        self.frame - 1
    }
}

fn send_quic(link: &Link, options: &Options) {
    let info = link.info();
    println!(
        "dial: device {} at {} ({}, certificate {})",
        info.peer_id,
        info.remote_addr,
        if info.paired { "paired" } else { "unpaired" },
        ud_link::fingerprint_short(&info.peer_fingerprint)
    );
    let keyframe_wanted = Arc::new(AtomicBool::new(false));
    let frame_done = Arc::new(AtomicU64::new(0));
    {
        // Packets from the device: keyframe requests and FrameDone.
        let link = link.clone();
        let keyframe_wanted = keyframe_wanted.clone();
        let frame_done = frame_done.clone();
        thread::spawn(move || loop {
            match link.recv(500) {
                Ok(Some(received)) => {
                    if received.class == ChannelClass::Control && received.data == KEYFRAME_REQUEST {
                        keyframe_wanted.store(true, Ordering::Relaxed);
                    } else if received.class == ChannelClass::Datagram && received.data.first() == Some(&4) {
                        frame_done.fetch_add(1, Ordering::Relaxed);
                    }
                }
                Ok(None) => {}
                Err(_) => return,
            }
        });
    }

    let sizes = FrameSizes { keyint: options.keyint, fps: options.fps };
    let interval_ms = 1000.0 / options.fps as f32;
    let mut bitrate_bps = options.mbps * 1e6;
    let mut controller = BitrateController::new(AbrConfig {
        start_bps: bitrate_bps as u32,
        max_bps: bitrate_bps as u32,
        backlog_threshold_ms: (2.0 * interval_ms) as u32 + 1,
        ..Default::default()
    });
    let mut pacer = Pacer::new(options.fps);
    let run_start = Instant::now();
    let (mut sent_second, mut bytes_second, mut skipped_second) = (0u64, 0u64, 0u64);
    let (mut sent_total, mut skipped_total, mut flushed) = (0u64, 0u64, 0u64);
    let mut since_keyframe = u64::MAX;
    let mut last_print = Instant::now();
    let mut last_abr = Instant::now();
    let total_frames = (options.seconds as f64 * options.fps) as u64;

    while pacer.frame < total_frames {
        let counter = pacer.wait();
        let feedback = link.feedback();
        if options.abr && last_abr.elapsed() >= Duration::from_millis(100) {
            last_abr = Instant::now();
            bitrate_bps = f64::from(controller.update(run_start.elapsed().as_millis() as u64, &feedback));
        }
        let mut keyframe = since_keyframe >= options.keyint || keyframe_wanted.swap(false, Ordering::Relaxed);
        if options.skip && should_flush_to_keyframe(feedback.send_backlog_ms) {
            link.cancel_stale_frames();
            flushed += 1;
            keyframe = true;
        } else if options.skip && should_skip_capture(feedback.send_backlog_ms, interval_ms) {
            skipped_second += 1;
            skipped_total += 1;
            since_keyframe = since_keyframe.saturating_add(1);
            continue;
        }
        let data = synthetic_frame(counter, sizes.size(bitrate_bps, keyframe));
        let flags = if keyframe { FRAME_FLAG_KEYFRAME } else { 0 };
        match link.send_frame(flags, 1, wall_clock_100ns(), &data) {
            Ok(_) => {
                sent_second += 1;
                sent_total += 1;
                bytes_second += data.len() as u64;
                since_keyframe = if keyframe { 1 } else { since_keyframe.saturating_add(1) };
            }
            Err(ud_link::LinkError::WouldBlock) => {
                skipped_second += 1;
                skipped_total += 1;
            }
            Err(error) => {
                println!("dial: link ended: {error}");
                return;
            }
        }

        if last_print.elapsed() >= Duration::from_secs(1) {
            last_print = Instant::now();
            println!(
                "dial:  {:3} fps {:6.2} Mbit/s  rtt {:6.2} ms (var {:5.2})  loss {:5.2}%  cwnd {:5} kB  backlog {:3} ms  skipped {:3}  \
                 lost-pkts {}  retx {}  fec {}/{}  nacks {}  mtu {}  trend {:+.1} ms/s",
                sent_second,
                bytes_second as f64 * 8.0 / 1e6,
                feedback.rtt_us as f64 / 1000.0,
                feedback.rtt_var_us as f64 / 1000.0,
                feedback.loss_ratio * 100.0,
                feedback.cwnd_bytes / 1000,
                feedback.send_backlog_ms,
                skipped_second,
                feedback.lost_packets,
                feedback.retransmits,
                feedback.fec_sent,
                feedback.fec_recovered,
                feedback.nacks,
                feedback.path_mtu,
                feedback.delay_trend_ms_per_s,
            );
            sent_second = 0;
            bytes_second = 0;
            skipped_second = 0;
        }
    }

    // Let the tail arrive before closing.
    let drain_until = Instant::now() + Duration::from_secs(2);
    while link.feedback().send_backlog_bytes > 0 && Instant::now() < drain_until {
        thread::sleep(Duration::from_millis(10));
    }
    thread::sleep(Duration::from_millis(200));
    let feedback = link.feedback();
    println!(
        "dial: sent {sent_total} frames, skipped {skipped_total}, flushes {flushed}, FrameDone {}; QUIC packets {} lost {} ({:.2} %); \
         retransmitted fragments {}; parity sent {} rebuilt {}; NACKs {}; receiver delivered {} dropped {}",
        frame_done.load(Ordering::Relaxed),
        feedback.sent_packets,
        feedback.lost_packets,
        if feedback.sent_packets > 0 { feedback.lost_packets as f64 * 100.0 / feedback.sent_packets as f64 } else { 0.0 },
        feedback.retransmits,
        feedback.fec_sent,
        feedback.fec_recovered,
        feedback.nacks,
        feedback.frames_delivered,
        feedback.frames_dropped,
    );
    link.close(ud_link::close_code::NORMAL, "done");
}

/// The TCP baseline sender: the same frames in the framing the TCP
/// transport uses today, through one writer thread and a queue, as the host
/// does.
fn send_tcp(addr: SocketAddr, options: &Options) {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).unwrap_or_else(|error| {
        eprintln!("cannot connect to {addr}: {error}");
        std::process::exit(1);
    });
    let _ = stream.set_nodelay(true);
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let queued = Arc::new(AtomicU64::new(0));
    let writer_queued = queued.clone();
    let writer = thread::spawn(move || {
        if stream.write_all(&wire::encode_hello(4)).is_err() {
            return;
        }
        for bytes in rx {
            if stream.write_all(&bytes).is_err() {
                return;
            }
            writer_queued.fetch_sub(1, Ordering::Relaxed);
        }
    });

    let sizes = FrameSizes { keyint: options.keyint, fps: options.fps };
    let bitrate_bps = options.mbps * 1e6;
    let mut pacer = Pacer::new(options.fps);
    let total_frames = (options.seconds as f64 * options.fps) as u64;
    let (mut sent_second, mut bytes_second) = (0u64, 0u64);
    let mut last_print = Instant::now();
    while pacer.frame < total_frames {
        let counter = pacer.wait();
        let keyframe = counter.is_multiple_of(options.keyint);
        let data = synthetic_frame(counter, sizes.size(bitrate_bps, keyframe));
        let mut packet = Vec::with_capacity(10 + data.len());
        packet.push(3);
        packet.push(0x80 | u8::from(keyframe));
        packet.extend_from_slice(&wall_clock_100ns().to_le_bytes());
        packet.extend_from_slice(&data);
        let mut bytes = Vec::with_capacity(packet.len() + 16);
        wire::frame_control_packet(&packet, &mut bytes);
        queued.fetch_add(1, Ordering::Relaxed);
        if tx.send(bytes).is_err() {
            break;
        }
        sent_second += 1;
        bytes_second += data.len() as u64;
        if last_print.elapsed() >= Duration::from_secs(1) {
            last_print = Instant::now();
            println!("dial:  {:3} fps {:6.2} Mbit/s  queued frames {}", sent_second, bytes_second as f64 * 8.0 / 1e6, queued.load(Ordering::Relaxed));
            sent_second = 0;
            bytes_second = 0;
        }
    }
    drop(tx);
    let _ = writer.join();
    thread::sleep(Duration::from_millis(200));
}

fn open_dialer(options: &Options) -> Dialer {
    Dialer::new(DialerConfig {
        bind: SocketAddr::from(([0, 0, 0, 0], 0)),
        host_id: HOST_ID.into(),
        identity: Identity::generate().expect("identity"),
        link: link_config(options),
    })
    .unwrap_or_else(|error| {
        eprintln!("cannot open a dialer: {error}");
        std::process::exit(1);
    })
}

fn dial(addr: SocketAddr, options: &Options) {
    if options.transport == Transport::Tcp {
        if !options.impairment.is_clean() {
            eprintln!("loss, delay and the other path options need the UDP relay and do not apply to the TCP baseline");
            std::process::exit(2);
        }
        send_tcp(addr, options);
        return;
    }
    // Path impairments: a UDP relay on loopback in front of the target.
    let proxy = (!options.impairment.is_clean()).then(|| {
        let relay = LossyProxy::start(addr, options.impairment, options.impairment, options.seed).expect("relay");
        println!("dial: path through a relay at {} with {:?} in both directions", relay.local_addr(), options.impairment);
        relay
    });
    let dial_addr = proxy.as_ref().map_or(addr, LossyProxy::local_addr);
    let dialer = open_dialer(options);
    let trust = options.pair_key.map_or_else(PeerTrust::unpaired, PeerTrust::paired);
    let target = DialTarget { addr: dial_addr, device_id: if options.pair_key.is_some() { DEVICE_ID.into() } else { String::new() }, trust, link: None };
    let started = Instant::now();
    match dialer.dial(&target, 5_000) {
        Ok(link) => {
            println!("dial: connected in {:.1} ms", started.elapsed().as_secs_f64() * 1000.0);
            send_quic(&link, options);
        }
        Err(error) => {
            eprintln!("dial: {error}");
            std::process::exit(1);
        }
    }
    if let Some(proxy) = proxy {
        let stats = proxy.stats();
        println!(
            "dial: relay passed {} and dropped {} towards the device, passed {} and dropped {} back",
            stats.up_passed, stats.up_dropped, stats.down_passed, stats.down_dropped
        );
    }
}

fn loopback(options: &Options) {
    let stats = Arc::new(Mutex::new(ReceiveStats::default()));
    let local = SocketAddr::from(([127, 0, 0, 1], 0));
    println!(
        "loopback: {:?}, {} fps, {} Mbit/s, {} s, keyframe every {} frames, fec {:?}, cc {:?}, skip {}, abr {}",
        options.transport, options.fps, options.mbps, options.seconds, options.keyint, options.fec, options.congestion, options.skip, options.abr
    );
    let addr = match options.transport {
        Transport::Tcp => {
            let listener = TcpListener::bind(local).expect("listen");
            let addr = listener.local_addr().unwrap();
            let stats = stats.clone();
            thread::spawn(move || {
                if let Ok((stream, _)) = listener.accept() {
                    receive_tcp(stream, &stats, true);
                }
            });
            addr
        }
        _ => {
            let listener = open_listener(options, local);
            let addr = listener.local_addr().unwrap();
            let stats = stats.clone();
            thread::spawn(move || loop {
                match listener.accept(500) {
                    Ok(link) => receive_quic(&link, &stats, true),
                    Err(_) => continue,
                }
            });
            addr
        }
    };
    dial(addr, options);
    thread::sleep(Duration::from_millis(300));
    println!("loopback result ({:?}): {}", options.transport, stats.lock().unwrap().summary());
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("serve") => serve(&parse_options(&args[1..])),
        Some("dial") => {
            let Some(addr) = args.get(1) else { usage() };
            let addr: SocketAddr = if addr.contains(':') {
                addr.parse().unwrap_or_else(|_| usage())
            } else {
                format!("{addr}:{DEFAULT_PORT}").parse().unwrap_or_else(|_| usage())
            };
            dial(addr, &parse_options(&args[2..]));
        }
        Some("loopback") => loopback(&parse_options(&args[1..])),
        _ => usage(),
    }
}
