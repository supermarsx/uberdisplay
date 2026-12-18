//! Headless check of the host's video path. Needs no GUI, never injects input and saves
//! nothing in the app data folder.
//!
//! ```text
//! uberdisplay_streamcheck --list
//! uberdisplay_streamcheck [--display \\.\DISPLAY1] [--width 2560 --height 1600] [--fps 120]
//!                         [--codec h264|h265] [--encoder auto|hardware|software]
//!                         [--frames 240] [--synthetic] [--bitrate KBPS] [--out stream.h264]
//! uberdisplay_streamcheck --loopback [--seconds 4] [--synthetic] [same options]
//! uberdisplay_streamcheck --device <address>[:port] [--seconds 10] [live options]
//! uberdisplay_streamcheck --usb [serial] [--device-port 1445] [--seconds 10] [live options]
//! ```
//!
//! The default mode captures (or, with `--synthetic`, generates) frames, encodes them and
//! checks the bitstream: Annex B, parameter sets plus a keyframe first, a keyframe on request.
//! `--loopback` runs the real session code against a stand-in for the tablet on 127.0.0.1:
//! handshake, capabilities, `Configure`, frames, `FrameDone`, parsed the way the tablet parses.
//! `--device` and `--usb` send the same stream to a real tablet, the way the app's session
//! start does, and report what the tablet answers; see `--help` for their options.
//! Exit code 0 means every check passed.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use uberdisplay_pc::app_state::InputPermissions;
use uberdisplay_pc::bitstream;
use uberdisplay_pc::capture::{self, CaptureStatus, ScreenCapturer, TestPattern};
use uberdisplay_pc::codec::{self, CodecId};
use uberdisplay_pc::host_transport::{self, ConnectOptions, Endpoint, ADHOC_DEVICE_ID};
use uberdisplay_pc::{adb_bridge, input_inject, pointer_inject, session};
use uberdisplay_pc::mf_encoder::{EncoderConfig, EncoderPreference, MfEncoder};
use uberdisplay_pc::protocol::client_sim::{
    capabilities_wire_bytes, frame_done_wire_bytes, ClientSim, SimPacket,
};
use uberdisplay_pc::protocol::packets::{
    build_capabilities_packet, CapabilitiesPacket, FRAME_META_KEYFRAME,
};
use uberdisplay_pc::session_state;
use uberdisplay_pc::stream_loop::{
    self, clamp_fps, default_bitrate_kbps, FrameSource, StreamParams,
};

/// Frame rate of the live mode when `--fps` is not given.
const LIVE_DEFAULT_FPS: u32 = 60;
/// Stream size of the live mode when neither the command line nor the tablet names one.
const LIVE_DEFAULT_SIZE: (u32, u32) = (1920, 1200);
/// Encoder id of the live session; the app's connection form defaults to the same.
const LIVE_ENCODER_ID: i32 = 1;

const HELP: &str = "\
Headless check of the host's video path. Never injects input, saves nothing.

  uberdisplay_streamcheck --list
      Lists the displays, the host's codecs and its encoders.

  uberdisplay_streamcheck [options]
      Captures (or generates) frames, encodes them and checks the bitstream.

  uberdisplay_streamcheck --loopback [options]
      Runs the real session code against a stand-in tablet on 127.0.0.1.

  uberdisplay_streamcheck --device <address>[:port] [options]
  uberdisplay_streamcheck --usb [serial] [--device-port N] [options]
      Live mode: connects to a real tablet, waits for its capabilities, negotiates the
      codec as the app does, sends Configure and streams. Prints one status line a second
      and a summary with checks. A session screen must be open on the tablet. Ctrl+C stops
      early and cleans up (stream stopped, socket closed, adb forward removed).

Options:
  --synthetic          generated test pattern instead of a display (live mode: the default,
                       with TL and a frame counter in the top left corner and a moving bar)
  --display NAME       display to capture, e.g. \\\\.\\DISPLAY2 (see --list). Live mode
                       captures a display only when this is given
  --width W --height H stream size. Default: the display's size; with --synthetic 2560x1600;
                       live mode: the screen size the tablet reports, else 1920x1200
  --fps N              frame rate (default 120; live mode 60)
  --codec h264|h265    codec, or in --loopback and live mode the preferred one (default h264)
  --encoder auto|hardware|software
  --bitrate KBPS       default: from the size and frame rate
  --frames N           default mode: frames to encode (default 240)
  --seconds S          how long to stream (default: --loopback 4, live mode 10)
  --out FILE           default mode and --loopback: write the bitstream to FILE
  --device ADDR[:PORT] live mode over the network (default port 1445)
  --usb [SERIAL]       live mode over USB through an adb forward; the serial may be omitted
                       when one device is attached
  --device-port N      the tablet's TCP port for --usb, and for --device without :port

Exit code 0 means every check passed. Live mode exits 1 with the reason when the tablet
turned this PC away, is not listening, never acknowledged a frame, or the connection dropped.";

/// Where the live mode finds the tablet.
#[derive(Debug, Clone, PartialEq, Eq)]
enum LiveTarget {
    /// `--device`: the address as typed, with its optional `:port`.
    Tcp(String),
    /// `--usb`: the adb serial, or `None` for the only attached device.
    Usb(Option<String>),
}

struct Options {
    list: bool,
    loopback: bool,
    live: Option<LiveTarget>,
    device_port: Option<u16>,
    synthetic: bool,
    display: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    /// `None` is the mode's default.
    fps: Option<u32>,
    codec: CodecId,
    encoder: EncoderPreference,
    frames: u32,
    /// `None` is the mode's default.
    seconds: Option<f32>,
    bitrate_kbps: Option<u32>,
    out: Option<String>,
}

fn parse_options() -> Result<Options, String> {
    let mut options = Options {
        list: false,
        loopback: false,
        live: None,
        device_port: None,
        synthetic: false,
        display: None,
        width: None,
        height: None,
        fps: None,
        codec: CodecId::H264,
        encoder: EncoderPreference::Auto,
        frames: 240,
        seconds: None,
        bitrate_kbps: None,
        out: None,
    };
    let set_live = |options: &mut Options, target: LiveTarget| {
        if options.live.is_some() {
            return Err("give one of --device and --usb, once".to_string());
        }
        options.live = Some(target);
        Ok(())
    };
    let mut args = std::env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--list" => options.list = true,
            "--loopback" => options.loopback = true,
            "--synthetic" => options.synthetic = true,
            "--display" => options.display = Some(value("--display")?),
            "--width" => options.width = Some(number(&value("--width")?)?),
            "--height" => options.height = Some(number(&value("--height")?)?),
            "--fps" => options.fps = Some(number(&value("--fps")?)?),
            "--device" => {
                let target = LiveTarget::Tcp(value("--device")?);
                set_live(&mut options, target)?
            }
            "--usb" => {
                // The serial is optional: take the next argument unless it is another option.
                let serial = args.next_if(|next| !next.starts_with('-'));
                set_live(&mut options, LiveTarget::Usb(serial))?
            }
            "--device-port" => {
                let text = value("--device-port")?;
                options.device_port = Some(parse_port(&text)?)
            }
            "--frames" => options.frames = number(&value("--frames")?)?,
            "--bitrate" => options.bitrate_kbps = Some(number(&value("--bitrate")?)?),
            "--seconds" => {
                let seconds: f32 = value("--seconds")?
                    .parse()
                    .map_err(|_| "--seconds needs a number".to_string())?;
                if !seconds.is_finite() || seconds < 0.0 {
                    return Err("--seconds needs a number of seconds".to_string());
                }
                options.seconds = Some(seconds)
            }
            "--codec" => {
                let name = value("--codec")?;
                options.codec = match codec::codec_id_from_name(&name) {
                    Some(codec @ (CodecId::H264 | CodecId::H265)) => codec,
                    _ => return Err(format!("unsupported codec {name}")),
                }
            }
            "--encoder" => {
                let name = value("--encoder")?;
                options.encoder = EncoderPreference::from_name(&name)
                    .ok_or_else(|| format!("unknown encoder preference {name}"))?
            }
            "--out" => options.out = Some(value("--out")?),
            "--help" | "-h" => {
                println!("{HELP}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}; try --help")),
        }
    }
    if options.live.is_some() {
        if options.loopback || options.list {
            return Err("--device and --usb do not combine with --loopback or --list".to_string());
        }
        if options.synthetic && options.display.is_some() {
            return Err("give --synthetic or --display, not both".to_string());
        }
    } else if options.device_port.is_some() {
        return Err("--device-port needs --usb or --device".to_string());
    }
    Ok(options)
}

fn parse_port(text: &str) -> Result<u16, String> {
    match text.parse::<u16>() {
        Ok(port) if port > 0 => Ok(port),
        _ => Err(format!("{text} is not a port")),
    }
}

/// Splits `address[:port]`. An IPv6 address needs brackets to carry a port.
fn split_address(text: &str) -> Result<(String, Option<u16>), String> {
    let text = text.trim();
    if let Some(rest) = text.strip_prefix('[') {
        let (host, after) = rest
            .split_once(']')
            .ok_or_else(|| format!("{text}: missing ]"))?;
        let port = match after.strip_prefix(':') {
            Some(port) => Some(parse_port(port)?),
            None if after.is_empty() => None,
            None => return Err(format!("{text}: expected :port after ]")),
        };
        return Ok((host.to_string(), port));
    }
    match text.split_once(':') {
        // More than one colon is a bare IPv6 address.
        Some((host, port)) if !port.contains(':') => Ok((host.to_string(), Some(parse_port(port)?))),
        _ if text.is_empty() => Err("--device needs an address".to_string()),
        _ => Ok((text.to_string(), None)),
    }
}

fn number(text: &str) -> Result<u32, String> {
    text.parse().map_err(|_| format!("{text} is not a number"))
}

/// Collects pass/fail lines and remembers whether anything failed.
#[derive(Default)]
struct Report {
    failed: bool,
}

impl Report {
    fn check(&mut self, ok: bool, what: &str) {
        println!("  [{}] {what}", if ok { "ok" } else { "FAIL" });
        self.failed |= !ok;
    }

    fn note(&self, text: &str) {
        println!("  [--] {text}");
    }
}

fn percentile(sorted: &[f32], fraction: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = ((sorted.len() - 1) as f32 * fraction).round() as usize;
    sorted[index]
}

fn summarize(label: &str, samples: &mut [f32]) -> f32 {
    samples.sort_by(|a, b| a.total_cmp(b));
    let mean = samples.iter().sum::<f32>() / samples.len().max(1) as f32;
    println!(
        "  {label:<22} mean {mean:6.2} ms   p50 {:6.2}   p95 {:6.2}   max {:6.2}",
        percentile(samples, 0.5),
        percentile(samples, 0.95),
        samples.last().copied().unwrap_or(0.0),
    );
    mean
}

fn list_displays() {
    let outputs = capture::list_outputs();
    if outputs.is_empty() {
        println!("no displays are attached to the desktop");
    }
    for output in outputs {
        println!(
            "{:<16} {}x{} @ {} Hz{}{}  [{}]",
            output.name,
            output.width,
            output.height,
            output.refresh_hz,
            if output.primary { "  primary" } else { "" },
            if output.rotated { "  rotated" } else { "" },
            output.adapter,
        );
    }
    println!(
        "host codec mask: {:#b} (bit 0 H.264, bit 1 H.265)",
        codec::host_codec_mask()
    );
    for codec_id in [CodecId::H264, CodecId::H265] {
        for encoder in uberdisplay_pc::mf_encoder::list_encoders(codec_id) {
            println!(
                "{:<11} encoder: {} ({}{})",
                codec::codec_name(codec_id),
                encoder.name,
                if encoder.hardware { "hardware" } else { "software" },
                if encoder.vendor.is_empty() { String::new() } else { format!(", {}", encoder.vendor) },
            );
        }
    }
}

/// Picks the display to check and the stream size: the named display, else the primary.
fn resolve_target(options: &Options) -> Result<(Option<String>, u32, u32, u32), String> {
    let outputs = capture::list_outputs();
    let output = match options.display.as_deref() {
        Some(name) => outputs
            .iter()
            .find(|output| output.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("display {name} not found; try --list"))?,
        None => outputs
            .iter()
            .find(|output| output.primary)
            .or(outputs.first())
            .ok_or_else(|| "no display found".to_string())?,
    };
    let width = options.width.unwrap_or(output.width) & !1;
    let height = options.height.unwrap_or(output.height) & !1;
    Ok((Some(output.name.clone()), width, height, output.refresh_hz))
}

enum Source {
    Screen(ScreenCapturer),
    Pattern(TestPattern),
}

fn pipeline_check(options: &Options, report: &mut Report) -> Result<(), String> {
    let (target, width, height, display_hz) = if options.synthetic {
        (
            None,
            options.width.unwrap_or(2560) & !1,
            options.height.unwrap_or(1600) & !1,
            0,
        )
    } else {
        resolve_target(options)?
    };
    let fps = clamp_fps(options.fps.unwrap_or(stream_loop::DEFAULT_FPS), None);
    let bitrate_kbps = options
        .bitrate_kbps
        .unwrap_or_else(|| default_bitrate_kbps(options.codec, width as i32, height as i32, fps, 80));

    let mut source = if options.synthetic {
        println!("source: synthetic pattern {width}x{height}");
        Source::Pattern(TestPattern::new(width, height)?)
    } else {
        let capturer = ScreenCapturer::new(target.as_deref(), width, height)?;
        let stats = capturer.stats();
        let (src_w, src_h) = capturer.source_size();
        println!(
            "source: {} {src_w}x{src_h} @ {display_hz} Hz via {} ({}), stream {width}x{height}",
            target.as_deref().unwrap_or("primary"),
            stats.path,
            stats.scale,
        );
        Source::Screen(capturer)
    };

    let config = EncoderConfig {
        codec: options.codec,
        width,
        height,
        fps,
        bitrate_kbps,
        gop_frames: fps * 600,
        preference: options.encoder,
    };
    let mut encoder = MfEncoder::new(config)?;
    println!(
        "encoder: {} ({}), {} at {fps} fps, {bitrate_kbps} kbps",
        encoder.name(),
        if encoder.is_hardware() { "hardware" } else { "software" },
        codec::codec_name(options.codec),
    );
    if !encoder.selection_note().is_empty() {
        println!("encoder choice: {}", encoder.selection_note());
    }

    let frames_wanted = options.frames.max(4);
    let forced_at = frames_wanted / 2;
    let mut capture_ms = Vec::new();
    let mut encode_ms = Vec::new();
    let mut outputs = Vec::new();
    let mut new_frames = 0u32;
    let mut stream = Vec::new();
    let started = Instant::now();

    for index in 0..frames_wanted {
        let capture_started = Instant::now();
        match &mut source {
            Source::Pattern(pattern) => {
                if index > 0 {
                    pattern.advance();
                }
                new_frames += 1;
            }
            Source::Screen(capturer) => {
                // The first frame may need a moment; after that an idle desktop is re-read so
                // the conversion cost is measured for every frame.
                let timeout = if capturer.has_frame() { 0 } else { 1000 };
                match capturer.capture(timeout)? {
                    CaptureStatus::NewFrame => new_frames += 1,
                    CaptureStatus::Unchanged => capturer.reconvert()?,
                }
            }
        }
        capture_ms.push(capture_started.elapsed().as_secs_f32() * 1000.0);

        let picture = match &source {
            Source::Pattern(pattern) => pattern.frame(),
            Source::Screen(capturer) => capturer.frame(),
        };
        let timestamp = index as u64 * 10_000_000 / fps as u64;
        let encode_started = Instant::now();
        let frames = encoder.encode(picture, timestamp, index == forced_at)?;
        encode_ms.push(encode_started.elapsed().as_secs_f32() * 1000.0);
        for frame in frames {
            stream.extend_from_slice(&frame.data);
            outputs.push((index, frame));
        }
    }
    let elapsed = started.elapsed().as_secs_f32();

    println!("timing over {frames_wanted} frames ({new_frames} new pictures):");
    let capture_mean = summarize(
        if options.synthetic { "pattern" } else { "capture + convert" },
        &mut capture_ms,
    );
    let encode_mean = summarize("encode", &mut encode_ms);
    let unpaced_fps = frames_wanted as f32 / elapsed;
    println!(
        "  unpaced throughput     {unpaced_fps:6.1} fps ({:.2} ms per frame; {fps} fps needs {:.2} ms)",
        capture_mean + encode_mean,
        1000.0 / fps as f32,
    );
    let total_bytes: usize = outputs.iter().map(|(_, frame)| frame.data.len()).sum();
    println!(
        "  bitstream              {} access units, {total_bytes} bytes, {:.0} kbps at {fps} fps",
        outputs.len(),
        total_bytes as f32 * 8.0 / 1000.0 / (frames_wanted as f32 / fps as f32),
    );

    println!("checks:");
    report.check(!outputs.is_empty(), "the encoder produced output");
    if let Some((_, first)) = outputs.first() {
        let info = bitstream::inspect(options.codec, &first.data);
        report.check(
            bitstream::starts_with_start_code(&first.data),
            "the stream is Annex B (starts with a start code)",
        );
        report.check(
            first.keyframe && info.is_decoder_entry_point(options.codec),
            &format!(
                "the first access unit is a keyframe with its parameter sets ({} NAL units, {} bytes)",
                info.nal_count,
                first.data.len()
            ),
        );
        if let Some((profile, level)) = bitstream::h264_profile_level(&first.data) {
            report.note(&format!(
                "H.264 profile_idc {profile}, level_idc {level} (level {}.{})",
                level / 10,
                level % 10
            ));
        }
    }
    report.check(
        outputs.len() == frames_wanted as usize,
        &format!(
            "one access unit per frame, none held back ({} of {frames_wanted})",
            outputs.len()
        ),
    );
    let forced = outputs.iter().find(|(index, _)| *index == forced_at);
    report.check(
        forced
            .map(|(_, frame)| {
                frame.keyframe
                    && bitstream::inspect(options.codec, &frame.data)
                        .is_decoder_entry_point(options.codec)
            })
            .unwrap_or(false),
        &format!("a keyframe requested at frame {forced_at} arrives on that frame, with parameter sets"),
    );
    let keyframes = outputs.iter().filter(|(_, frame)| frame.keyframe).count();
    report.check(
        keyframes == 2,
        &format!("no keyframes other than the first and the requested one ({keyframes} seen)"),
    );
    report.check(
        outputs
            .windows(2)
            .all(|pair| pair[0].1.timestamp_100ns < pair[1].1.timestamp_100ns),
        "timestamps increase from frame to frame",
    );
    let fast_enough = capture_mean + encode_mean <= 1000.0 / fps as f32;
    if fast_enough {
        report.note(&format!("capture + encode fits the {fps} fps frame budget on this machine"));
    } else {
        report.note(&format!(
            "capture + encode does NOT fit the {fps} fps budget here: expect about {:.0} fps",
            1000.0 / (capture_mean + encode_mean)
        ));
    }

    if let Some(path) = &options.out {
        std::fs::write(path, &stream).map_err(|err| format!("writing {path}: {err}"))?;
        println!("wrote {} bytes to {path}", stream.len());
    }
    Ok(())
}

/// What the stand-in tablet saw.
#[derive(Default)]
struct TabletLog {
    handshake_version: Option<u16>,
    /// `(arrival, packet)` in arrival order.
    packets: Vec<(Duration, SimPacket)>,
    bytes: usize,
}

/// Accepts one host connection and behaves like the tablet's TCP listener until it closes.
fn run_fake_tablet(
    listener: TcpListener,
    client_mask: u32,
    started: Instant,
    done: mpsc::Sender<TabletLog>,
) {
    let mut log = TabletLog::default();
    let Ok((mut socket, _)) = listener.accept() else {
        let _ = done.send(log);
        return;
    };
    let _ = socket.set_nodelay(true);
    let mut writer: TcpStream = match socket.try_clone() {
        Ok(writer) => writer,
        Err(_) => {
            let _ = done.send(log);
            return;
        }
    };
    // The tablet announces its codecs as soon as a host connects.
    let _ = writer.write_all(&capabilities_wire_bytes(client_mask));

    let mut sim = ClientSim::new();
    let mut encoder_id = None;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = match socket.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        log.bytes += read;
        for packet in sim.feed(&buffer[..read]) {
            match &packet {
                SimPacket::Configure { encoder_id: id, .. } => encoder_id = Some(*id),
                SimPacket::Frame { .. } => {
                    // The tablet acks every frame once it has been handed to the decoder.
                    if let Some(id) = encoder_id {
                        let _ = writer.write_all(&frame_done_wire_bytes(id));
                    }
                }
                _ => {}
            }
            log.packets.push((started.elapsed(), packet));
        }
    }
    log.handshake_version = sim.handshake_version();
    let _ = done.send(log);
}

fn loopback_check(options: &Options, report: &mut Report) -> Result<(), String> {
    let (target, width, height) = if options.synthetic {
        (
            None,
            options.width.unwrap_or(2560) & !1,
            options.height.unwrap_or(1600) & !1,
        )
    } else {
        let (target, width, height, _) = resolve_target(options)?;
        (target, width, height)
    };

    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|err| err.to_string())?;
    let port = listener.local_addr().map_err(|err| err.to_string())?.port();
    let client_mask = codec::CODEC_MASK_H264 | codec::CODEC_MASK_H265;
    let (done_tx, done_rx) = mpsc::channel();
    // One clock for both sides, so arrivals can be compared with what the host did when.
    let started = Instant::now();
    let tablet =
        std::thread::spawn(move || run_fake_tablet(listener, client_mask, started, done_tx));

    // From here on this is what the app does when the user connects and starts a session.
    host_transport::connect("127.0.0.1", port)?;
    host_transport::send_framed_packet(&build_capabilities_packet(CapabilitiesPacket {
        codec_mask: codec::host_codec_mask(),
        flags: 0,
    }))?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let mut announced = None;
    while announced.is_none() && Instant::now() < deadline {
        announced = host_transport::take_last_client_codec_mask();
        std::thread::sleep(Duration::from_millis(5));
    }
    let selected = announced
        .and_then(|mask| codec::select_codec(codec::host_codec_mask(), mask, Some(options.codec)));
    let codec_id = selected.unwrap_or(options.codec);
    session_state::update_codec(codec_id);

    let fps = clamp_fps(options.fps.unwrap_or(stream_loop::DEFAULT_FPS), None);
    let encoder_id = 7;
    let params = StreamParams {
        codec_id,
        encoder_id,
        width: width as i32,
        height: height as i32,
        fps,
        bitrate_kbps: options.bitrate_kbps.unwrap_or_else(|| {
            default_bitrate_kbps(codec_id, width as i32, height as i32, fps, 80)
        }),
        keyframe_interval: 60,
        display_target_id: target.clone(),
        encoder_preference: options.encoder,
        source: if options.synthetic {
            FrameSource::TestPattern
        } else {
            FrameSource::Display
        },
    };
    let info = match stream_loop::start_streaming(params) {
        Ok(info) => info,
        Err(err) => {
            let _ = host_transport::disconnect();
            let _ = tablet.join();
            return Err(format!("start_streaming: {err}"));
        }
    };
    println!(
        "stream: {}x{} at {} fps (display {} Hz), {} kbps, encoder {} ({}), capture {} ({})",
        info.width,
        info.height,
        info.fps,
        info.display_refresh_hz,
        info.bitrate_kbps,
        info.encoder,
        if info.hardware_encoder { "hardware" } else { "software" },
        info.capture_path,
        info.capture_scale,
    );
    if !info.encoder_note.is_empty() {
        println!("encoder choice: {}", info.encoder_note);
    }

    let run_for = Duration::from_secs_f32(options.seconds.unwrap_or(4.0).max(2.5));
    let request_at = run_for / 2;
    std::thread::sleep(request_at);
    // What the host does when the tablet sends Command(REQUEST_KEYFRAME).
    stream_loop::handle_client_command(
        uberdisplay_pc::protocol::packets::COMMAND_REQUEST_KEYFRAME,
    );
    let requested_at = started.elapsed();
    std::thread::sleep(run_for - request_at);
    let stats = session_state::stats_snapshot();
    let still_streaming = stream_loop::is_streaming();
    stream_loop::stop_streaming();
    std::thread::sleep(Duration::from_millis(300));
    host_transport::disconnect()?;
    let log = done_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "the stand-in tablet did not finish".to_string())?;
    let _ = tablet.join();

    let frames: Vec<(Duration, u8, Option<u64>, &Vec<u8>)> = log
        .packets
        .iter()
        .filter_map(|(at, packet)| match packet {
            SimPacket::Frame { meta, timestamp_100ns, data } => {
                Some((*at, *meta, *timestamp_100ns, data))
            }
            _ => None,
        })
        .collect();
    let span = frames
        .last()
        .zip(frames.first())
        .map(|(last, first)| (last.0 - first.0).as_secs_f32())
        .unwrap_or(0.0);
    let received_fps = if span > 0.0 { (frames.len() - 1) as f32 / span } else { 0.0 };
    let bytes: usize = frames.iter().map(|frame| frame.3.len()).sum();
    println!(
        "tablet side: {} frames in {span:.2} s = {received_fps:.1} fps, {:.0} kbps, {} bytes on the wire",
        frames.len(),
        if span > 0.0 { bytes as f32 * 8.0 / 1000.0 / span } else { 0.0 },
        log.bytes,
    );
    let keyframe_times: Vec<String> = frames
        .iter()
        .filter(|frame| frame.1 & FRAME_META_KEYFRAME != 0)
        .map(|frame| format!("{:.2}", frame.0.as_secs_f32()))
        .collect();
    println!(
        "  keyframes at (s)       {}   (requested one at {:.2})",
        keyframe_times.join(" "),
        requested_at.as_secs_f32()
    );
    let mut gaps: Vec<f32> = frames
        .windows(2)
        .map(|pair| (pair[1].0 - pair[0].0).as_secs_f32() * 1000.0)
        .collect();
    if !gaps.is_empty() {
        summarize("frame arrival gap", &mut gaps);
    }
    println!(
        "host stats: {} fps, {} kbps, sent {}, acks seen {}, keyframes {}, convert {} ms, encode {} ms",
        stats.fps,
        stats.bitrate_kbps,
        stats.frames_sent,
        stats.frames_acked,
        stats.keyframes_sent,
        stats.capture_ms,
        stats.encode_ms,
    );

    println!("checks:");
    report.check(log.handshake_version == Some(4), "the tablet accepts the handshake (version 4)");
    report.check(
        announced == Some(client_mask),
        "the host received the tablet's capabilities",
    );
    report.check(still_streaming, "the stream was still running at the end of the run");
    let first_configure = log.packets.iter().position(|(_, packet)| {
        matches!(packet, SimPacket::Configure { .. })
    });
    let first_frame = log
        .packets
        .iter()
        .position(|(_, packet)| matches!(packet, SimPacket::Frame { .. }));
    report.check(
        matches!((first_configure, first_frame), (Some(configure), Some(frame)) if configure < frame),
        "Configure arrives before the first Frame",
    );
    let configure_ok = log.packets.iter().any(|(_, packet)| {
        matches!(packet, SimPacket::Configure { width: w, height: h, encoder_id: id, codec_id: Some(codec), .. }
            if *w == info.width as i32 && *h == info.height as i32 && *id == encoder_id && *codec == codec_id as u8)
    });
    report.check(
        configure_ok,
        &format!(
            "Configure carries the stream size {}x{}, the encoder id and codec {}",
            info.width, info.height, codec_id as u8
        ),
    );
    if let Some(first) = frames.first() {
        let unit = bitstream::inspect(codec_id, first.3);
        report.check(
            first.1 & FRAME_META_KEYFRAME != 0 && unit.is_decoder_entry_point(codec_id),
            &format!(
                "the first Frame is a keyframe with parameter sets ({} bytes)",
                first.3.len()
            ),
        );
    } else {
        report.check(false, "the tablet received frames");
    }
    report.check(
        frames.iter().all(|frame| {
            !frame.3.is_empty() && bitstream::starts_with_start_code(frame.3)
        }),
        "every Frame payload is a non-empty Annex B access unit",
    );
    report.check(
        frames.iter().all(|frame| {
            let unit = bitstream::inspect(codec_id, frame.3);
            (frame.1 & FRAME_META_KEYFRAME != 0) == unit.is_keyframe
                && (!unit.is_keyframe || unit.is_decoder_entry_point(codec_id))
        }),
        "the keyframe flag matches the bitstream and every keyframe carries parameter sets",
    );
    report.check(
        frames
            .windows(2)
            .all(|pair| pair[0].2.is_some() && pair[0].2 < pair[1].2),
        "frame timestamps are present and strictly increasing",
    );
    let after_request = frames
        .iter()
        .find(|frame| frame.0 >= requested_at && frame.1 & FRAME_META_KEYFRAME != 0)
        .map(|frame| frame.0 - requested_at);
    let request_window = Duration::from_millis(450);
    report.check(
        after_request.map(|delay| delay <= request_window).unwrap_or(false),
        &format!(
            "a requested keyframe arrives within {} ms ({})",
            request_window.as_millis(),
            after_request
                .map(|delay| format!("{} ms", delay.as_millis()))
                .unwrap_or_else(|| "never".to_string())
        ),
    );
    report.check(stats.frames_acked > 0, "the host saw FrameDone acks");
    if options.synthetic {
        report.check(
            received_fps >= info.fps as f32 * 0.95,
            &format!(
                "the paced stream holds the session rate ({received_fps:.1} of {} fps)",
                info.fps
            ),
        );
    } else {
        report.note(&format!(
            "display capture sends a frame per desktop change, so {received_fps:.1} fps reflects \
             how busy the screen was; use --synthetic to check the pacing at {} fps",
            info.fps
        ));
    }

    if let Some(path) = &options.out {
        let mut stream = Vec::new();
        for frame in &frames {
            stream.extend_from_slice(frame.3);
        }
        std::fs::write(path, &stream).map_err(|err| format!("writing {path}: {err}"))?;
        println!("wrote {} bytes to {path}", stream.len());
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Live mode: the same stream, to a real tablet
// ---------------------------------------------------------------------------------------------

/// Set by Ctrl+C; the live run then ends early and cleans up.
static STOP: AtomicBool = AtomicBool::new(false);

const INPUT_OFF: InputPermissions = InputPermissions {
    enable_input: false,
    touch: false,
    pen: false,
    keyboard: false,
};

/// Makes sure nothing a tablet sends is injected into this PC, whatever the app's saved input
/// settings say (this tool never reads them): the injectors are put in dry-run mode and the
/// host-wide switches, which every connection's permissions are narrowed by, are all off.
fn lock_input_off() {
    input_inject::set_injection_enabled(false);
    host_transport::apply_input_permissions(INPUT_OFF);
}

/// Stops the stream, closes every socket and removes every adb forward this process made.
fn shut_down_live() {
    stream_loop::stop_streaming();
    host_transport::disconnect_all();
}

#[cfg(windows)]
fn install_ctrl_handler() {
    use windows::Win32::Foundation::BOOL;
    use windows::Win32::System::Console::{
        SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT,
    };

    unsafe extern "system" fn handler(ctrl_type: u32) -> BOOL {
        STOP.store(true, Ordering::SeqCst);
        if ctrl_type != CTRL_C_EVENT && ctrl_type != CTRL_BREAK_EVENT {
            // The console is closing: the process dies as soon as this returns, so clean up
            // here instead of in the main thread.
            shut_down_live();
        }
        BOOL(1)
    }

    if let Err(err) = unsafe { SetConsoleCtrlHandler(Some(handler), true) } {
        eprintln!("warning: could not install the Ctrl+C handler: {err}");
    }
}

#[cfg(not(windows))]
fn install_ctrl_handler() {}

/// Sleeps in short steps so Ctrl+C is noticed. Returns false when the run should end.
fn wait_unless_stopped(duration: Duration) -> bool {
    let deadline = Instant::now() + duration;
    while Instant::now() < deadline {
        if STOP.load(Ordering::SeqCst) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    !STOP.load(Ordering::SeqCst)
}

/// A failed connect in plain words, by the connection manager's reason code.
fn connect_failure(reason_code: Option<&str>, detail: &str) -> String {
    let kind = match reason_code {
        Some(host_transport::REASON_REJECTED) => "turned away by the tablet",
        Some(host_transport::REASON_NOT_LISTENING) => "the tablet is not listening",
        Some(host_transport::REASON_UNREACHABLE) => "the tablet could not be reached",
        Some(host_transport::REASON_LOST) => "the connection was lost",
        _ => "could not connect",
    };
    format!("{kind}: {detail}")
}

fn codec_mask_names(mask: u32) -> String {
    let names: Vec<&str> = [
        CodecId::H264,
        CodecId::H265,
        CodecId::Av1,
        CodecId::Vp9,
        CodecId::H266,
        CodecId::Evc,
        CodecId::Lcevc,
    ]
    .into_iter()
    .filter(|codec_id| mask & codec::codec_mask(*codec_id) != 0)
    .map(codec::codec_name)
    .collect();
    if names.is_empty() {
        "none".to_string()
    } else {
        names.join(", ")
    }
}

/// What the live run has counted so far.
#[derive(Clone, Copy)]
struct LiveSample {
    at: Instant,
    frames_sent: u64,
    keyframes_sent: u64,
    keyframe_requests: u64,
    /// `FrameDone` packets this device sent, as counted by its connection.
    frames_acked: u64,
    bytes_out: u64,
    queue_depth: usize,
}

fn live_sample(baseline: &stream_loop::StreamCounters) -> LiveSample {
    let counters = stream_loop::counters();
    let stats = host_transport::snapshot(ADHOC_DEVICE_ID)
        .map(|link| link.stats)
        .unwrap_or_default();
    LiveSample {
        at: Instant::now(),
        frames_sent: counters.frames_sent - baseline.frames_sent,
        keyframes_sent: counters.keyframes_sent - baseline.keyframes_sent,
        keyframe_requests: counters.keyframe_requests - baseline.keyframe_requests,
        frames_acked: stats.frames_acked,
        bytes_out: stats.bytes_out,
        queue_depth: stats.queue_depth,
    }
}

fn byte_rate(bytes_per_second: f32) -> String {
    if bytes_per_second >= 1_000_000.0 {
        format!("{:.2} MB/s", bytes_per_second / 1_000_000.0)
    } else {
        format!("{:.1} kB/s", bytes_per_second / 1000.0)
    }
}

fn live_check(target: &LiveTarget, options: &Options, report: &mut Report) -> Result<(), String> {
    let default_port = options.device_port.unwrap_or(adb_bridge::DEVICE_PORT);
    let endpoint = match target {
        LiveTarget::Tcp(address) => {
            let (host, port) = split_address(address)?;
            Endpoint::Tcp { host, port: port.unwrap_or(default_port) }
        }
        LiveTarget::Usb(serial) => Endpoint::Usb {
            serial: serial.clone(),
            device_port: default_port,
        },
    };
    // Checked before dialing, so a typo does not cost the tablet a connection.
    let display = match options.display.as_deref() {
        Some(name) => Some(
            capture::list_outputs()
                .into_iter()
                .find(|output| output.name.eq_ignore_ascii_case(name))
                .ok_or_else(|| format!("display {name} not found; try --list"))?,
        ),
        None => None,
    };

    install_ctrl_handler();
    match &endpoint {
        Endpoint::Tcp { host, port } => println!("connecting to {host}:{port} ..."),
        Endpoint::Usb { serial, device_port } => println!(
            "connecting over USB to {} (device port {device_port}) ...",
            serial.as_deref().unwrap_or("the attached device"),
        ),
    }
    let result = run_live(endpoint, display, options, report);
    // Whatever happened: stream stopped, socket closed, adb forward removed.
    shut_down_live();
    result
}

fn run_live(
    endpoint: Endpoint,
    display: Option<capture::OutputInfo>,
    options: &Options,
    report: &mut Report,
) -> Result<(), String> {
    // The connection manager's ad-hoc device: it has no registry record, and this process
    // never points the registry or the profile store at a folder, so nothing is saved.
    host_transport::set_active_device(Some(ADHOC_DEVICE_ID));
    let connect_options = ConnectOptions {
        keep_trying: false,
        input: uberdisplay_pc::input_config::InputOverrides {
            enable_input: Some(false),
            keyboard: Some(false),
            touch: Some(false),
            pen: Some(false),
            ..Default::default()
        },
        target_display: None,
        sync_enabled: false,
        sync_mode: uberdisplay_pc::device_store::SyncMode::Shared,
    };
    let baseline = stream_loop::counters();
    if let Err(err) = host_transport::connect_endpoint(ADHOC_DEVICE_ID, endpoint, connect_options) {
        let code = host_transport::snapshot(ADHOC_DEVICE_ID).and_then(|link| link.reason_code);
        return Err(connect_failure(code, &err));
    }
    let (host, port) = match host_transport::snapshot(ADHOC_DEVICE_ID) {
        Some(link) => match (link.forward, link.endpoint) {
            (Some(forward), _) => {
                println!(
                    "adb forward: 127.0.0.1:{} -> {} tcp:{}",
                    forward.local_port, forward.serial, forward.device_port
                );
                ("127.0.0.1".to_string(), forward.local_port)
            }
            (None, Some(Endpoint::Tcp { host, port })) => (host, port),
            _ => (String::new(), 0),
        },
        None => (String::new(), 0),
    };
    println!("connected");

    // The tablet announces its codecs as soon as it admits the host, and says who it is
    // right after seeing the host's capabilities.
    let caps_deadline = Instant::now() + Duration::from_secs(3);
    let mut link = host_transport::snapshot(ADHOC_DEVICE_ID);
    while link.as_ref().is_some_and(|link| link.peer_codec_mask.is_none())
        && Instant::now() < caps_deadline
        && host_transport::is_device_connected(ADHOC_DEVICE_ID)
        && wait_unless_stopped(Duration::from_millis(20))
    {
        link = host_transport::snapshot(ADHOC_DEVICE_ID);
    }
    let announces_info = link
        .as_ref()
        .is_some_and(|link| host_transport::peer_feature_flags(link).0);
    let info_deadline =
        Instant::now() + Duration::from_millis(if announces_info { 2000 } else { 300 });
    while link.as_ref().is_some_and(|link| link.device_info.is_none())
        && Instant::now() < info_deadline
        && host_transport::is_device_connected(ADHOC_DEVICE_ID)
        && wait_unless_stopped(Duration::from_millis(20))
    {
        link = host_transport::snapshot(ADHOC_DEVICE_ID);
    }
    let link = link.ok_or_else(|| "the connection is gone".to_string())?;
    let capabilities = link.peer_codec_mask;
    match capabilities {
        Some(mask) => println!(
            "tablet capabilities: codec mask {mask:#b} ({}), flags {:#x}, refresh {}",
            codec_mask_names(mask),
            link.peer_flags,
            link.peer_refresh_hz
                .map(|hz| format!("{hz} Hz"))
                .unwrap_or_else(|| "not reported".to_string()),
        ),
        None => println!("tablet capabilities: none received; treating it as an H.264-only client"),
    }
    match &link.device_info {
        Some(info) => println!(
            "tablet device info: model \"{}\", name \"{}\", app {}, screen {}x{} @ {} Hz, \
             capabilities {:#x}, id {}",
            info.model,
            info.name,
            info.app_version,
            info.screen_width,
            info.screen_height,
            info.refresh_hz,
            info.capabilities,
            info.device_uid(),
        ),
        None => println!("tablet device info: none received"),
    }
    if STOP.load(Ordering::SeqCst) {
        return Err("stopped by Ctrl+C before the stream started".to_string());
    }
    if !host_transport::is_device_connected(ADHOC_DEVICE_ID) {
        return Err(dropped_reason(Duration::ZERO, 0, 0));
    }

    let reported_size = link
        .device_info
        .as_ref()
        .filter(|info| info.screen_width > 0 && info.screen_height > 0)
        .map(|info| (info.screen_width as u32, info.screen_height as u32));
    let (default_width, default_height) = reported_size.unwrap_or(LIVE_DEFAULT_SIZE);
    let width = options.width.unwrap_or(default_width) & !1;
    let height = options.height.unwrap_or(default_height) & !1;
    let size_from = match (options.width.is_some() || options.height.is_some(), reported_size) {
        (true, _) => "the command line",
        (false, Some(_)) => "the tablet's reported screen",
        (false, None) => "the default",
    };
    let (host_width, host_height) = match &display {
        Some(output) => (output.width, output.height),
        None => (width, height),
    };

    // From here on this is what the app does when the user starts a session: the shared
    // negotiation picks the codec and sends Configure, then the stream is started.
    let selection = session::configure_connected_session(
        host,
        port,
        session::SessionConfig {
            width: width as i32,
            height: height as i32,
            host_width: host_width as i32,
            host_height: host_height as i32,
            encoder_id: LIVE_ENCODER_ID,
            // A device that sent no capabilities is an old client; those decode H.264.
            client_codec_mask: host_transport::device_codec_mask(ADHOC_DEVICE_ID).unwrap_or(1),
            preferred_codec: Some(options.codec),
        },
    )
    .map_err(|err| {
        if host_transport::is_device_connected(ADHOC_DEVICE_ID) {
            format!("codec negotiation failed: {err}")
        } else {
            dropped_reason(Duration::ZERO, 0, 0)
        }
    })?;
    let codec_id = session_state::snapshot()
        .codec_id
        .ok_or_else(|| "no codec was negotiated".to_string())?;
    println!(
        "negotiated {} (host mask {:#b}, tablet mask {:#b}, preferred {}); Configure sent: \
         {width}x{height} ({size_from}), encoder id {LIVE_ENCODER_ID}",
        selection.codec_name,
        selection.host_mask,
        selection.client_mask,
        codec::codec_name(options.codec),
    );

    let fps = clamp_fps(options.fps.unwrap_or(LIVE_DEFAULT_FPS), None);
    let params = StreamParams {
        codec_id,
        encoder_id: LIVE_ENCODER_ID,
        width: width as i32,
        height: height as i32,
        fps,
        bitrate_kbps: options.bitrate_kbps.unwrap_or_else(|| {
            default_bitrate_kbps(codec_id, width as i32, height as i32, fps, 80)
        }),
        keyframe_interval: 60,
        display_target_id: display.as_ref().map(|output| output.name.clone()),
        encoder_preference: options.encoder,
        source: if display.is_some() {
            FrameSource::Display
        } else {
            FrameSource::LabelledTestPattern
        },
    };
    let info = stream_loop::start_streaming(params).map_err(|err| format!("start_streaming: {err}"))?;
    println!(
        "stream: {} {}x{} at {} fps, {} kbps, encoder {} ({}), capture {} ({})",
        match &display {
            Some(output) => format!("display {}", output.name),
            None => "synthetic pattern (TL + frame counter top left, bar moving right)".to_string(),
        },
        info.width,
        info.height,
        info.fps,
        info.bitrate_kbps,
        info.encoder,
        if info.hardware_encoder { "hardware" } else { "software" },
        info.capture_path,
        info.capture_scale,
    );
    if !info.encoder_note.is_empty() {
        println!("encoder choice: {}", info.encoder_note);
    }

    let run_for = Duration::from_secs_f32(options.seconds.unwrap_or(10.0).max(1.0));
    println!("streaming for {:.0} s; Ctrl+C stops early", run_for.as_secs_f32());
    let started = Instant::now();
    let first = live_sample(&baseline);
    let mut previous = first;
    let mut next_line = started + Duration::from_secs(1);
    let mut dropped = false;
    let mut stream_error = None;
    while started.elapsed() < run_for && wait_unless_stopped(Duration::from_millis(40)) {
        if !stream_loop::is_streaming() || !host_transport::is_device_connected(ADHOC_DEVICE_ID) {
            // A lost link stops the stream; give the connection a moment to notice which it was.
            std::thread::sleep(Duration::from_millis(300));
            dropped = !host_transport::is_device_connected(ADHOC_DEVICE_ID);
            if !dropped {
                stream_error = Some(
                    stream_loop::last_error()
                        .unwrap_or_else(|| "the stream stopped on its own".to_string()),
                );
            }
            break;
        }
        if Instant::now() < next_line {
            continue;
        }
        let now = live_sample(&baseline);
        let elapsed = (now.at - previous.at).as_secs_f32().max(0.001);
        println!(
            "[{:>3.0} s] sent {:>6}  acked {:>6}  keyframes {:>3}  keyframe requests {:>3}  \
             queue {:>3}  {:>5.1} fps  {}",
            (now.at - started).as_secs_f32(),
            now.frames_sent,
            now.frames_acked,
            now.keyframes_sent,
            now.keyframe_requests,
            now.queue_depth,
            (now.frames_sent - previous.frames_sent) as f32 / elapsed,
            byte_rate((now.bytes_out - previous.bytes_out) as f32 / elapsed),
        );
        previous = now;
        next_line += Duration::from_secs(1);
    }
    let interrupted = STOP.load(Ordering::SeqCst);
    let sent = live_sample(&baseline);
    let order = stream_loop::counters().configure_before_first_frame;
    let effective = host_transport::snapshot(ADHOC_DEVICE_ID).map(|link| (link.effective, link.stats));
    stream_loop::stop_streaming();
    // Acknowledgements of the last frames are still on their way.
    if !dropped {
        std::thread::sleep(Duration::from_millis(400));
    }
    let last = live_sample(&baseline);
    let streamed = (sent.at - first.at).as_secs_f32().max(0.001);
    let frames = sent.frames_sent - first.frames_sent;
    let acked = last.frames_acked.max(sent.frames_acked);
    let bytes = sent.bytes_out - first.bytes_out;

    let send_rate = frames as f32 / streamed;
    let ack_rate = acked as f32 / streamed;
    println!(
        "summary: {streamed:.1} s{}, {frames} frames sent ({send_rate:.1} fps), {acked} acked \
         ({ack_rate:.1} per s), {} keyframes sent, {} keyframe requests received, {} bytes \
         sent ({})",
        if interrupted { " (stopped by Ctrl+C)" } else { "" },
        sent.keyframes_sent,
        last.keyframe_requests,
        bytes,
        byte_rate(bytes as f32 / streamed),
    );

    println!("checks:");
    report.check(
        capabilities.is_some(),
        "the tablet's capabilities were received before the session was configured",
    );
    report.check(
        order == Some(true),
        match order {
            Some(true) => "Configure was sent before the first Frame",
            Some(false) => "Configure was sent before the first Frame (a Frame went out first)",
            None => "Configure was sent before the first Frame (no Frame was sent)",
        },
    );
    report.check(frames > 0, &format!("frames were sent ({frames})"));
    report.check(acked > 0, &format!("the tablet acknowledged frames ({acked} FrameDone)"));
    if frames > 0 {
        report.note(&format!(
            "ack rate {ack_rate:.1} per s against a send rate of {send_rate:.1} fps: {:.1}% of \
             the frames sent were acknowledged",
            acked as f32 * 100.0 / frames as f32,
        ));
    }
    report.note(&format!(
        "the tablet asked for a keyframe {} time(s) (Command 1){}",
        last.keyframe_requests,
        if last.keyframe_requests > 3 {
            "; repeated requests mean its decoder keeps losing the stream"
        } else {
            ""
        },
    ));
    report.check(!dropped, "the connection stayed up until the stream was stopped");
    if let Some(error) = &stream_error {
        report.check(false, &format!("the stream kept running ({error})"));
    }
    let injected = (input_inject::injected_count(), pointer_inject::injected_frames());
    let input_off = effective.as_ref().map_or(true, |(permissions, _)| {
        !permissions.keyboard && !permissions.touch && !permissions.pen
    });
    let input_seen = effective
        .as_ref()
        .map_or(0, |(_, stats)| stats.key_events + stats.touch_packets + stats.pen_packets);
    report.check(
        injected == (0, 0) && input_off,
        &format!(
            "no input was injected (keyboard, touch and pen off; {input_seen} input packet(s) \
             from the tablet ignored)"
        ),
    );

    if dropped {
        return Err(dropped_reason(sent.at - started, frames, acked));
    }
    if let Some(error) = stream_error {
        return Err(format!("the stream stopped on its own: {error}"));
    }
    if acked == 0 {
        return Err(format!(
            "the tablet never acknowledged a frame ({frames} sent in {streamed:.1} s)"
        ));
    }
    Ok(())
}

/// Why the link went away, from the connection manager's reason for it.
fn dropped_reason(after: Duration, frames: u64, acked: u64) -> String {
    let link = host_transport::snapshot(ADHOC_DEVICE_ID);
    let code = link.as_ref().and_then(|link| link.reason_code);
    let detail = link.and_then(|link| link.reason);
    let progress = format!(
        "after {:.1} s, {frames} frames sent, {acked} acknowledged",
        after.as_secs_f32()
    );
    match code {
        Some(host_transport::REASON_REJECTED) | Some(host_transport::REASON_NOT_LISTENING) => {
            connect_failure(code, &format!("{} ({progress})", detail.unwrap_or_default()))
        }
        _ => format!("the connection dropped {progress}"),
    }
}

fn main() {
    let options = match parse_options() {
        Ok(options) => options,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    // No mode of this tool injects input, whatever a peer sends.
    lock_input_off();
    if options.list {
        list_displays();
        return;
    }
    let mut report = Report::default();
    let result = if let Some(target) = &options.live {
        live_check(target, &options, &mut report)
    } else if options.loopback {
        loopback_check(&options, &mut report)
    } else {
        pipeline_check(&options, &mut report)
    };
    if let Err(err) = result {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
    if report.failed {
        eprintln!("stream check FAILED");
        std::process::exit(1);
    }
    println!("stream check passed");
}
