//! Headless check of the host's video path. Needs neither the tablet nor the GUI, and never
//! injects input.
//!
//! ```text
//! uberdisplay_streamcheck --list
//! uberdisplay_streamcheck [--display \\.\DISPLAY1] [--width 2560 --height 1600] [--fps 120]
//!                         [--codec h264|h265] [--encoder auto|hardware|software]
//!                         [--frames 240] [--synthetic] [--bitrate KBPS] [--out stream.h264]
//! uberdisplay_streamcheck --loopback [--seconds 4] [--synthetic] [same options]
//! ```
//!
//! The default mode captures (or, with `--synthetic`, generates) frames, encodes them and
//! checks the bitstream: Annex B, parameter sets plus a keyframe first, a keyframe on request.
//! `--loopback` runs the real session code against a stand-in for the tablet on 127.0.0.1:
//! handshake, capabilities, `Configure`, frames, `FrameDone`, parsed the way the tablet parses.
//! Exit code 0 means every check passed.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use uberdisplay_pc::bitstream;
use uberdisplay_pc::capture::{self, CaptureStatus, ScreenCapturer, TestPattern};
use uberdisplay_pc::codec::{self, CodecId};
use uberdisplay_pc::host_transport;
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

struct Options {
    list: bool,
    loopback: bool,
    synthetic: bool,
    display: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    fps: u32,
    codec: CodecId,
    encoder: EncoderPreference,
    frames: u32,
    seconds: f32,
    bitrate_kbps: Option<u32>,
    out: Option<String>,
}

fn parse_options() -> Result<Options, String> {
    let mut options = Options {
        list: false,
        loopback: false,
        synthetic: false,
        display: None,
        width: None,
        height: None,
        fps: stream_loop::DEFAULT_FPS,
        codec: CodecId::H264,
        encoder: EncoderPreference::Auto,
        frames: 240,
        seconds: 4.0,
        bitrate_kbps: None,
        out: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--list" => options.list = true,
            "--loopback" => options.loopback = true,
            "--synthetic" => options.synthetic = true,
            "--display" => options.display = Some(value("--display")?),
            "--width" => options.width = Some(number(&value("--width")?)?),
            "--height" => options.height = Some(number(&value("--height")?)?),
            "--fps" => options.fps = number(&value("--fps")?)?,
            "--frames" => options.frames = number(&value("--frames")?)?,
            "--bitrate" => options.bitrate_kbps = Some(number(&value("--bitrate")?)?),
            "--seconds" => {
                options.seconds = value("--seconds")?
                    .parse()
                    .map_err(|_| "--seconds needs a number".to_string())?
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
                println!(
                    "usage: uberdisplay_streamcheck [--list] [--loopback] [--synthetic] \
                     [--display NAME] [--width W] [--height H] [--fps N] [--codec h264|h265] \
                     [--encoder auto|hardware|software] [--frames N] [--seconds S] \
                     [--bitrate KBPS] [--out FILE]"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(options)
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
    let fps = clamp_fps(options.fps, None);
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

    let fps = clamp_fps(options.fps, None);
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

    let run_for = Duration::from_secs_f32(options.seconds.max(2.5));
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

fn main() {
    let options = match parse_options() {
        Ok(options) => options,
        Err(err) => {
            eprintln!("{err}");
            std::process::exit(2);
        }
    };
    if options.list {
        list_displays();
        return;
    }
    let mut report = Report::default();
    let result = if options.loopback {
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
