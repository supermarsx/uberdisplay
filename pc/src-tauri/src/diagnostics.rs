//! Diagnostics: what the host knows about itself and every device, as data for the view and
//! as a plain-text report that can be copied or saved, with private data taken out on request.
//!
//! Nothing here injects input or changes a connection. The two self-tests are a USB look
//! (`refresh_usb_devices`) and the loopback stream check, which runs the session code of
//! this build in a separate process against a stand-in device on 127.0.0.1.

use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::AppHandle;
use uberdisplay_pc::redact::Redactor;
use uberdisplay_pc::{device_store, event_log, session_state, stream_loop, usb_discovery};

#[cfg(windows)]
fn quiet(command: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    // CREATE_NO_WINDOW: no console window flashes up.
    command.creation_flags(0x0800_0000)
}

#[cfg(not(windows))]
fn quiet(command: &mut Command) -> &mut Command {
    command
}

fn first_line_of(program: &str, args: &[&str]) -> Option<String> {
    let output = quiet(Command::new(program).args(args).stdin(Stdio::null())).output().ok()?;
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

fn os_description() -> &'static str {
    static OS: OnceLock<String> = OnceLock::new();
    OS.get_or_init(|| {
        let detail = if cfg!(windows) { first_line_of("cmd", &["/c", "ver"]) } else { first_line_of("uname", &["-sr"]) };
        format!(
            "{} ({}, {})",
            detail.unwrap_or_else(|| std::env::consts::OS.to_string()),
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })
}

/// `adb version`'s first line for the adb at `path`, asked once per path.
fn adb_version(path: &str) -> Option<String> {
    static CACHE: Mutex<Option<(String, Option<String>)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((cached_path, version)) = cache.as_ref() {
        if cached_path == path {
            return version.clone();
        }
    }
    let version = first_line_of(path, &["version"]);
    *cache = Some((path.to_string(), version.clone()));
    version
}

/// Host-wide facts.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostDiagnostics {
    pub app_version: &'static str,
    /// `debug` or `release`.
    pub build: &'static str,
    pub protocol_version: u16,
    pub os: String,
    pub adb_state: &'static str,
    pub adb_message: Option<String>,
    pub adb_path: Option<String>,
    pub adb_version: Option<String>,
    pub usb_watching: &'static str,
    pub usb_attached: usize,
    pub driver_installed: bool,
    pub driver_active: bool,
    /// The encoder of the last stream that started, and why it was chosen.
    pub encoder: Option<String>,
    pub encoder_hardware: Option<bool>,
    pub encoder_note: Option<String>,
    pub capture_source: Option<String>,
    pub capture_scale: Option<String>,
    #[serde(skip)]
    pub stream: Option<stream_loop::StreamInfo>,
    pub stream_stats: uberdisplay_pc::app_state::SessionStats,
    pub keyframe_requests: u64,
    pub configures_sent: u64,
    pub events: usize,
}

pub fn host_diagnostics(last_stream: Option<stream_loop::StreamInfo>) -> HostDiagnostics {
    let usb = usb_discovery::status();
    let driver = crate::driver_probe::probe_driver_status();
    let counters = stream_loop::counters();
    let adb_version = usb.adb.path.as_deref().and_then(adb_version);
    HostDiagnostics {
        app_version: env!("CARGO_PKG_VERSION"),
        build: if cfg!(debug_assertions) { "debug" } else { "release" },
        protocol_version: uberdisplay_pc::app_state::AppStatus::default().protocol_version,
        os: os_description().to_string(),
        adb_state: usb.adb.state,
        adb_message: usb.adb.message.clone(),
        adb_path: usb.adb.path.clone(),
        adb_version,
        usb_watching: usb.watching,
        usb_attached: usb.devices.len(),
        driver_installed: driver.installed,
        driver_active: driver.active,
        encoder: last_stream.as_ref().map(|stream| stream.encoder.clone()),
        encoder_hardware: last_stream.as_ref().map(|stream| stream.hardware_encoder),
        encoder_note: last_stream.as_ref().map(|stream| stream.encoder_note.clone()),
        capture_source: last_stream.as_ref().map(|stream| stream.capture_path.clone()),
        capture_scale: last_stream.as_ref().map(|stream| stream.capture_scale.clone()),
        stream: last_stream,
        stream_stats: session_state::stats_snapshot(),
        keyframe_requests: counters.keyframe_requests,
        configures_sent: counters.configures_sent,
        events: event_log::list(None, 0).len(),
    }
}

// ---------------------------------------------------------------------------------------------
// The report
// ---------------------------------------------------------------------------------------------

fn text(value: &Value) -> String {
    match value {
        Value::Null => "not known".to_string(),
        Value::String(text) => text.clone(),
        Value::Bool(flag) => if *flag { "yes" } else { "no" }.to_string(),
        other => other.to_string(),
    }
}

fn line(out: &mut String, label: &str, value: impl AsRef<str>) {
    out.push_str(&format!("  {label}: {}\n", value.as_ref()));
}

fn kind_counters(counters: &Value) -> String {
    let n = |key: &str| counters[key].as_u64().unwrap_or(0);
    format!(
        "received {}, applied {}, ignored: not allowed {}, palm rejection {}, another pen in use {}, dry run {}; failed {}",
        n("received"),
        n("applied"),
        n("ignoredNotAllowed"),
        n("ignoredPalm"),
        n("ignoredPenInUse"),
        n("ignoredDryRun"),
        n("failed")
    )
}

fn on_off_list(value: &Value, keys: &[&str]) -> String {
    let on: Vec<&str> = keys.iter().copied().filter(|key| value[*key].as_bool() == Some(true)).collect();
    if on.is_empty() { "none".to_string() } else { on.join(", ") }
}

fn timestamp(ms: u64) -> String {
    // UTC, without a date library: seconds since the epoch split into a day count and a time.
    let seconds = ms / 1000;
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Civil date from a day count (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}.{:03} UTC",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60,
        ms % 1000
    )
}

fn device_section(out: &mut String, device: &Value) {
    out.push_str(&format!("\nDevice: {}\n", text(&device["name"])));
    line(out, "Host record", text(&device["id"]));
    line(out, "Device id", text(&device["deviceUid"]));
    line(out, "Model", text(&device["model"]));
    line(out, "App version", text(&device["appVersion"]));
    line(
        out,
        "State",
        format!(
            "{}{}",
            text(&device["state"]),
            match (&device["stateReasonCode"], &device["stateReason"]) {
                (Value::Null, Value::Null) => String::new(),
                (code, reason) => format!(" (reason code {}: {})", text(code), text(reason)),
            }
        ),
    );
    line(
        out,
        "Route",
        format!(
            "in use or next: {}; preferred {}; known: {}; USB mode {}",
            text(&device["route"]),
            text(&device["preferredRoute"]),
            on_off_list(&device["routes"], &["usb", "wifi"]),
            text(&device["usbMode"])
        ),
    );
    line(out, "Address", format!("{} port {}", text(&device["address"]), text(&device["port"])));
    let usb = &device["usb"];
    if usb.is_object() {
        line(
            out,
            "USB",
            format!(
                "serial {}, adb state {}, discovery status {}{}",
                text(&usb["serial"]),
                text(&usb["adbState"]),
                text(&usb["status"]),
                usb["message"].as_str().map(|message| format!(" ({message})")).unwrap_or_default()
            ),
        );
    } else {
        line(out, "USB", format!("not attached (saved serial: {})", text(&device["adbSerial"])));
    }
    let forward = &device["usbForward"];
    line(
        out,
        "Forwarded port",
        if forward.is_object() {
            format!("127.0.0.1:{} to device port {}", text(&forward["localPort"]), text(&forward["devicePort"]))
        } else {
            "none".to_string()
        },
    );
    line(
        out,
        "Capabilities",
        format!(
            "{}; reports identity: {}",
            on_off_list(&device["capabilities"], &["video", "keyboard", "touch", "pen", "macroPad", "setName", "profileSync"]),
            text(&device["reportsIdentity"])
        ),
    );
    let caps = &device["displayCaps"];
    if caps.is_object() {
        line(
            out,
            "Display",
            format!(
                "now {}x{} at {} Hz, maximum {}x{} at {} Hz, {} dpi, HDR mask 0x{:x}",
                text(&caps["currentWidth"]),
                text(&caps["currentHeight"]),
                text(&caps["currentHz"]),
                text(&caps["maxWidth"]),
                text(&caps["maxHeight"]),
                text(&caps["maxHz"]),
                text(&caps["densityDpi"]),
                caps["hdrMask"].as_u64().unwrap_or(0)
            ),
        );
        let modes: Vec<String> = caps["modes"]
            .as_array()
            .map(|modes| {
                modes
                    .iter()
                    .map(|mode| format!("{}x{}@{}", text(&mode["width"]), text(&mode["height"]), text(&mode["refreshHz"])))
                    .collect()
            })
            .unwrap_or_default();
        line(out, "Display modes", if modes.is_empty() { "none reported".to_string() } else { modes.join(", ") });
        for codec in caps["codecs"].as_array().into_iter().flatten() {
            line(
                out,
                "Decoder",
                format!(
                    "codec id {}, {}, up to {}x{} at {} fps",
                    text(&codec["codecId"]),
                    if codec["hardware"].as_bool() == Some(true) { "hardware" } else { "software" },
                    text(&codec["maxWidth"]),
                    text(&codec["maxHeight"]),
                    text(&codec["maxFpsAtMax"])
                ),
            );
        }
    } else {
        let screen = &device["screen"];
        line(
            out,
            "Display",
            if screen.is_object() {
                format!("{}x{} (display capabilities not reported)", text(&screen["width"]), text(&screen["height"]))
            } else {
                "not reported".to_string()
            },
        );
    }
    let stream = &device["streamEffective"];
    line(
        out,
        "Stream settings in effect",
        format!(
            "{}x{} (size from {}), up to {} fps (asked for {}, device maximum {}, manual maximum {}), {}, quality {}, keyframe interval {}, encoder {}",
            text(&stream["width"]),
            text(&stream["height"]),
            text(&stream["sizeSource"]),
            text(&stream["refreshCapHz"]),
            text(&stream["requestedFps"]),
            text(&stream["deviceMaxHz"]),
            text(&stream["manualMaxFps"]),
            text(&stream["codec"]),
            text(&stream["quality"]),
            text(&stream["keyframeInterval"]),
            text(&stream["encoder"])
        ),
    );
    for warning in device["streamWarnings"].as_array().into_iter().flatten() {
        line(out, "Stream warning", text(warning));
    }
    let video = &device["video"];
    if video.is_object() {
        let stats = &video["stats"];
        line(
            out,
            "Video session",
            format!(
                "{}x{}, negotiated codec {}, {}",
                text(&video["width"]),
                text(&video["height"]),
                text(&video["codec"]),
                if video["streaming"].as_bool() == Some(true) { "streaming" } else { "configured, not streaming" }
            ),
        );
        line(
            out,
            "Stream now",
            format!(
                "{} fps sent, {} kbps, frames sent {}, acknowledged {}, keyframes {}, queue depth {}, capture {} ms, encode {} ms, encoder {}",
                text(&stats["fps"]),
                text(&stats["bitrateKbps"]),
                text(&stats["framesSent"]),
                text(&stats["framesAcked"]),
                text(&stats["keyframesSent"]),
                text(&stats["queueDepth"]),
                text(&stats["captureMs"]),
                text(&stats["encodeMs"]),
                text(&stats["encoder"])
            ),
        );
    } else {
        line(out, "Video session", "none");
    }
    let stats = &device["stats"];
    if stats.is_object() {
        line(
            out,
            "Link",
            format!(
                "frames sent {}, acknowledged {}, keyframe requests {}, frame-to-acknowledgement time {}, queue depth {}, reconnects {}, bytes in {}, bytes out {}",
                text(&stats["framesSent"]),
                text(&stats["framesAcked"]),
                text(&stats["keyframeRequests"]),
                stats["ackLatencyMs"].as_f64().map_or("not measured".to_string(), |ms| format!("{ms:.1} ms")),
                text(&stats["queueDepth"]),
                text(&stats["reconnects"]),
                text(&stats["bytesIn"]),
                text(&stats["bytesOut"])
            ),
        );
        for kind in ["keyboard", "touch", "pen", "mouse"] {
            line(out, &format!("Input, {kind}"), kind_counters(&stats["input"][kind]));
        }
        if let Some(error) = stats["input"]["lastError"].as_str() {
            line(out, "Last input error", error);
        }
        let held: Vec<&str> = stats["keysHeld"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        line(out, "Keys held on the PC", if held.is_empty() { "none".to_string() } else { held.join(", ") });
    } else {
        line(out, "Link", "not connected");
    }
    let input = &device["inputSettings"];
    line(
        out,
        "Input settings in effect",
        format!(
            "allowed: {}; palm rejection {} ({} ms); overrides set: {}",
            if input["enableInput"].as_bool() == Some(true) {
                on_off_list(input, &["keyboard", "touch", "pen"])
            } else {
                "none (master switch off)".to_string()
            },
            if input["palmRejection"].as_bool() == Some(true) { "on" } else { "off" },
            text(&input["palmLingerMs"]),
            device["inputOverrides"]
                .as_object()
                .map_or(0, |overrides| overrides.values().filter(|value| !value.is_null()).count())
        ),
    );
    line(
        out,
        "Display assignment",
        format!(
            "{}{}",
            device["targetDisplayId"].as_str().unwrap_or("the session's display"),
            match device["displayConflicts"].as_array() {
                Some(others) if !others.is_empty() => format!(
                    "; also set for: {}",
                    others.iter().map(text).collect::<Vec<_>>().join(", ")
                ),
                _ => String::new(),
            }
        ),
    );
    let profile = &device["profile"];
    line(
        out,
        "Settings sync",
        format!(
            "{}, mode {}, status {}{}, up to date: {}",
            if device["syncEnabled"].as_bool() == Some(true) { "on" } else { "off" },
            text(&device["syncMode"]),
            text(&profile["status"]),
            profile["error"].as_str().map(|error| format!(" ({error})")).unwrap_or_default(),
            text(&profile["upToDate"])
        ),
    );
    line(out, "Last seen", text(&device["lastSeen"]));
}

/// The private values the host knows about: every saved and attached device's serial, ids,
/// address and names, and the user's name.
pub fn redactor_for(devices: &[Value]) -> Redactor {
    let mut redactor = Redactor::new();
    for device in devices {
        for (kind, key) in [
            ("serial", "adbSerial"),
            ("device-id", "deviceUid"),
            ("record", "id"),
            ("address", "address"),
            ("device", "name"),
            ("device", "reportedName"),
        ] {
            if let Some(value) = device[key].as_str() {
                redactor.add(kind, value);
            }
        }
        if let Some(serial) = device["usb"]["serial"].as_str() {
            redactor.add("serial", serial);
        }
        if let Some(serial) = device["usbForward"]["serial"].as_str() {
            redactor.add("serial", serial);
        }
    }
    for record in device_store::list() {
        if let Some(serial) = record.adb_serial.as_deref() {
            redactor.add("serial", serial);
        }
    }
    for device in usb_discovery::status().devices {
        redactor.add("serial", &device.serial);
    }
    for name in ["USERNAME", "USER", "COMPUTERNAME"] {
        if let Ok(value) = std::env::var(name) {
            redactor.add(if name == "COMPUTERNAME" { "computer" } else { "user" }, &value);
        }
    }
    redactor
}

/// The whole report as plain text. With `redact`, serials, addresses, ids, device names and
/// user folders are replaced by labels.
pub fn report_text(host: &HostDiagnostics, devices: &[Value], redact: bool) -> String {
    let mut out = String::new();
    out.push_str("UberDisplay host diagnostics report\n");
    out.push_str(&format!("Written: {}\n", timestamp(device_store::now_ms())));
    out.push_str(&format!(
        "Private data: {}\n",
        if redact {
            "serials, addresses, device ids, device names and user folders are replaced by labels"
        } else {
            "included as is"
        }
    ));
    out.push_str("\nHost\n");
    line(&mut out, "App version", format!("{} ({} build), protocol {}", host.app_version, host.build, host.protocol_version));
    line(&mut out, "Operating system", &host.os);
    line(
        &mut out,
        "adb",
        format!(
            "{}{}; path {}; {}",
            host.adb_state,
            host.adb_message.as_deref().map(|message| format!(" ({message})")).unwrap_or_default(),
            host.adb_path.as_deref().unwrap_or("not found"),
            host.adb_version.as_deref().unwrap_or("version not known")
        ),
    );
    line(&mut out, "USB detection", format!("{}, {} attached", host.usb_watching, host.usb_attached));
    line(
        &mut out,
        "Virtual display driver",
        format!(
            "{}, {}",
            if host.driver_installed { "installed" } else { "not installed" },
            if host.driver_active { "active" } else { "not active" }
        ),
    );
    match &host.stream {
        Some(stream) => {
            line(
                &mut out,
                "Encoder",
                format!(
                    "{} ({}). {}",
                    stream.encoder,
                    if stream.hardware_encoder { "hardware" } else { "software" },
                    stream.encoder_note
                ),
            );
            line(&mut out, "Capture source", format!("{}, {}", stream.capture_path, stream.capture_scale));
            line(
                &mut out,
                "Last stream started",
                format!("{}x{} at {} fps, {} kbps", stream.width, stream.height, stream.fps, stream.bitrate_kbps),
            );
        }
        None => line(&mut out, "Encoder", "no stream was started in this run, so none was chosen"),
    }
    let stats = &host.stream_stats;
    line(
        &mut out,
        "Stream totals",
        format!(
            "{:.1} fps, {} kbps, frames sent {}, acknowledged {}, keyframes {}, keyframe requests {}, queue depth {}, capture {:.1} ms, encode {:.1} ms, capture timeouts {}, access lost {}, failures {}",
            stats.fps,
            stats.bitrate_kbps,
            stats.frames_sent,
            stats.frames_acked,
            stats.keyframes_sent,
            host.keyframe_requests,
            stats.queue_depth,
            stats.capture_ms,
            stats.encode_ms,
            stats.dxgi_timeouts,
            stats.dxgi_access_lost,
            stats.dxgi_failures
        ),
    );

    let usb = usb_discovery::status();
    out.push_str("\nUSB devices attached\n");
    if usb.devices.is_empty() {
        out.push_str("  none\n");
    }
    for device in &usb.devices {
        let value = serde_json::to_value(device).unwrap_or(Value::Null);
        line(
            &mut out,
            &text(&value["serial"]),
            format!(
                "adb state {}, status {}{}, device port {}",
                text(&value["adbState"]),
                text(&value["status"]),
                value["message"].as_str().map(|message| format!(" ({message})")).unwrap_or_default(),
                text(&value["devicePort"])
            ),
        );
    }

    let saved: Vec<&Value> = devices.iter().filter(|device| device["discovered"].as_bool() != Some(true)).collect();
    if saved.is_empty() {
        out.push_str("\nDevices\n  none saved\n");
    }
    for device in saved {
        device_section(&mut out, device);
    }

    out.push_str("\nEvents (oldest first)\n");
    let events = event_log::list(None, 0);
    if events.is_empty() {
        out.push_str("  none\n");
    }
    let names: Vec<(String, String)> = devices
        .iter()
        .filter_map(|device| Some((device["id"].as_str()?.to_string(), device["name"].as_str()?.to_string())))
        .collect();
    for event in events {
        let device = event
            .device_id
            .as_deref()
            .map(|id| names.iter().find(|(known, _)| known == id).map_or(id, |(_, name)| name.as_str()))
            .unwrap_or("host");
        out.push_str(&format!(
            "  {} {:<7} [{}] {} {}\n",
            timestamp(event.timestamp_ms),
            event.severity.label(),
            device,
            event.code,
            event.message
        ));
    }

    if redact {
        redactor_for(devices).apply(&out)
    } else {
        out
    }
}

/// The folder saved reports go to, created when missing.
pub fn reports_dir(app_handle: &AppHandle) -> Result<PathBuf, String> {
    let dir: PathBuf = app_handle
        .path_resolver()
        .app_data_dir()
        .ok_or_else(|| "The app data folder is not available.".to_string())?
        .join("diagnostics");
    std::fs::create_dir_all(&dir).map_err(|err| format!("Could not create {}: {err}", dir.display()))?;
    Ok(dir)
}

/// `2026-12-18_2314`: the form a local time stamp for a file name must have.
pub fn is_file_stamp(stamp: &str) -> bool {
    let bytes = stamp.as_bytes();
    bytes.len() == 15
        && bytes.iter().enumerate().all(|(at, byte)| match at {
            4 | 7 => *byte == b'-',
            10 => *byte == b'_',
            _ => byte.is_ascii_digit(),
        })
}

/// The name of a report file. `local_stamp` is the local time as the interface formats it;
/// anything that is not exactly that form is replaced by the UTC time.
pub fn report_file_name(local_stamp: Option<&str>, now_ms: u64) -> String {
    let stamp = match local_stamp.filter(|stamp| is_file_stamp(stamp)) {
        Some(stamp) => stamp.to_string(),
        None => {
            let utc = timestamp(now_ms);
            format!("{}_{}{}-utc", &utc[..10], &utc[11..13], &utc[14..16])
        }
    };
    format!("uberdisplay-diagnostics-{stamp}.txt")
}

/// Writes the report into the diagnostics folder and returns the path. A second report in
/// the same minute gets a number, so none is overwritten.
pub fn save_report(app_handle: &AppHandle, report: &str, local_stamp: Option<&str>) -> Result<String, String> {
    let dir = reports_dir(app_handle)?;
    let name = report_file_name(local_stamp, device_store::now_ms());
    let mut path = dir.join(&name);
    let stem = name.trim_end_matches(".txt").to_string();
    let mut copy = 2;
    while path.exists() {
        path = dir.join(format!("{stem}-{copy}.txt"));
        copy += 1;
    }
    std::fs::write(&path, report).map_err(|err| format!("Could not write {}: {err}", path.display()))?;
    Ok(path.display().to_string())
}

/// `path` when it is a report file inside `dir`, after resolving links and `..`. Anything
/// else is refused: the interface may only point at files this app wrote there.
pub fn report_inside(dir: &std::path::Path, path: &str) -> Result<PathBuf, String> {
    let dir = dir.canonicalize().map_err(|err| format!("The diagnostics folder is not available: {err}"))?;
    let file = std::path::Path::new(path)
        .canonicalize()
        .map_err(|_| "That report file no longer exists.".to_string())?;
    let is_report = file.is_file()
        && file.parent() == Some(dir.as_path())
        && file.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("txt"));
    if is_report {
        Ok(file)
    } else {
        Err("Only report files in the app's diagnostics folder can be opened from here.".to_string())
    }
}

fn start(program: &str, args: &[&std::ffi::OsStr]) -> Result<(), String> {
    // The exit code is not looked at: Explorer reports 1 even when it opened the window.
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|err| format!("The file manager could not be started: {err}"))
}

/// Opens the system file manager with `file` selected (the folder itself on Linux).
pub fn reveal(file: &std::path::Path) -> Result<(), String> {
    // Canonical Windows paths start with `\\?\`, which Explorer does not take.
    let shown = PathBuf::from(file.display().to_string().trim_start_matches(r"\\?\"));
    if cfg!(windows) {
        let mut argument = std::ffi::OsString::from("/select,");
        argument.push(shown.as_os_str());
        start("explorer.exe", &[argument.as_os_str()])
    } else if cfg!(target_os = "macos") {
        start("open", &["-R".as_ref(), shown.as_os_str()])
    } else {
        start("xdg-open", &[shown.parent().unwrap_or(&shown).as_os_str()])
    }
}

/// Opens a file or folder with the program the system uses for it.
pub fn open_path(path: &std::path::Path) -> Result<(), String> {
    let shown = PathBuf::from(path.display().to_string().trim_start_matches(r"\\?\"));
    let program = if cfg!(windows) { "explorer.exe" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    start(program, &[shown.as_os_str()])
}

// ---------------------------------------------------------------------------------------------
// Self-test: the loopback stream check
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelfTestResult {
    pub passed: bool,
    /// One plain sentence.
    pub summary: String,
    /// What the check printed.
    pub output: String,
    pub duration_ms: u64,
}

const LOOPBACK_TIMEOUT: Duration = Duration::from_secs(90);

/// Runs `uberdisplay_streamcheck --loopback --synthetic` from the folder this app runs from:
/// a session with a synthetic picture, encoded and sent to a stand-in device on 127.0.0.1.
/// It uses no real device, captures no screen and injects no input.
pub fn run_loopback_check() -> SelfTestResult {
    let started = Instant::now();
    let result = loopback_check();
    let duration_ms = started.elapsed().as_millis() as u64;
    match result {
        Ok((passed, output)) => SelfTestResult {
            passed,
            summary: if passed {
                "The loopback stream check passed: a session was set up, frames were encoded, sent and acknowledged.".to_string()
            } else {
                "The loopback stream check failed. The output below says at which step.".to_string()
            },
            output,
            duration_ms,
        },
        Err(reason) => SelfTestResult {
            passed: false,
            summary: reason,
            output: String::new(),
            duration_ms,
        },
    }
}

fn loopback_check() -> Result<(bool, String), String> {
    let exe = std::env::current_exe().map_err(|err| format!("The app's own path is not known: {err}"))?;
    let name = if cfg!(windows) { "uberdisplay_streamcheck.exe" } else { "uberdisplay_streamcheck" };
    let tool = exe
        .parent()
        .map(|dir| dir.join(name))
        .filter(|path| path.is_file())
        .ok_or_else(|| format!("The stream check tool ({name}) is not installed next to the app, so the check cannot run."))?;
    let mut child = quiet(
        Command::new(&tool)
            .args(["--loopback", "--synthetic", "--seconds", "2"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )
    .spawn()
    .map_err(|err| format!("The stream check tool could not be started: {err}"))?;
    // Read both pipes on their own threads, so a chatty tool cannot block on a full pipe.
    let readers: Vec<_> = [
        child.stdout.take().map(|pipe| Box::new(pipe) as Box<dyn std::io::Read + Send>),
        child.stderr.take().map(|pipe| Box::new(pipe) as Box<dyn std::io::Read + Send>),
    ]
    .into_iter()
    .flatten()
    .map(|mut pipe| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = pipe.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        })
    })
    .collect();
    let deadline = Instant::now() + LOOPBACK_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(err) => return Err(format!("Waiting for the stream check failed: {err}")),
        }
    };
    let mut output = String::new();
    for reader in readers {
        if let Ok(text) = reader.join() {
            output.push_str(&text);
        }
    }
    // Keep the end, where the verdict is, when the tool printed a lot.
    if output.len() > 16_000 {
        let cut = output.len() - 16_000;
        let cut = (cut..output.len()).find(|at| output.is_char_boundary(*at)).unwrap_or(0);
        output = format!("(earlier output left out)\n{}", &output[cut..]);
    }
    match status {
        Some(status) => Ok((status.success(), output)),
        None => Err(format!(
            "The stream check did not finish within {} seconds and was stopped.",
            LOOPBACK_TIMEOUT.as_secs()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_files_are_named_by_time_and_only_reports_in_the_folder_are_opened() {
        assert_eq!(report_file_name(Some("2026-12-18_2314"), 0), "uberdisplay-diagnostics-2026-12-18_2314.txt");
        // Anything else from the interface is not used in a file name.
        for bad in ["..\\..\\evil", "2026-12-18_23:14", "2026-12-18_2314x", ""] {
            assert_eq!(report_file_name(Some(bad), 0), "uberdisplay-diagnostics-1970-01-01_0000-utc.txt");
        }
        assert_eq!(report_file_name(None, 1_800_000_000_123), "uberdisplay-diagnostics-2027-01-15_0800-utc.txt");

        let tag = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("uberdisplay-diag-{}-{tag}", std::process::id()));
        let dir = root.join("diagnostics");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let report = dir.join("uberdisplay-diagnostics-2026-12-18_2314.txt");
        std::fs::write(&report, "x").unwrap();
        std::fs::write(root.join("outside.txt"), "x").unwrap();
        std::fs::write(dir.join("sub").join("nested.txt"), "x").unwrap();
        std::fs::write(dir.join("tool.exe"), "x").unwrap();

        assert!(report_inside(&dir, &report.display().to_string()).is_ok());
        for refused in [
            root.join("outside.txt"),
            dir.join("..").join("outside.txt"),
            dir.join("sub").join("nested.txt"),
            dir.join("tool.exe"),
            dir.clone(),
            dir.join("missing.txt"),
        ] {
            assert!(report_inside(&dir, &refused.display().to_string()).is_err(), "{}", refused.display());
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn timestamps_are_written_as_utc_dates() {
        assert_eq!(timestamp(0), "1970-01-01 00:00:00.000 UTC");
        assert_eq!(timestamp(1_800_000_000_123), "2027-01-15 08:00:00.123 UTC");
        assert_eq!(timestamp(951_782_400_000), "2000-02-29 00:00:00.000 UTC");
    }

    #[test]
    fn a_device_section_names_what_the_report_promises_and_redacts_on_request() {
        let device = serde_json::json!({
            "id": "rec-1", "name": "Sofa tablet", "deviceUid": "00112233445566778899aabbccddeeff",
            "model": "SM-X906B", "appVersion": "0.26.1", "state": "waiting",
            "stateReasonCode": "notListening", "stateReason": "Nothing answers at 192.168.1.20:1445",
            "route": "wifi", "preferredRoute": "auto", "routes": {"usb": true, "wifi": true},
            "usbMode": "adb", "address": "192.168.1.20", "port": 1445, "adbSerial": "R52N90ABCDE",
            "usb": {"serial": "R52N90ABCDE", "adbState": "device", "status": "notListening", "message": "x"},
            "usbForward": {"serial": "R52N90ABCDE", "localPort": 53001, "devicePort": 1445},
            "capabilities": {"video": true, "touch": true},
            "displayCaps": {"currentWidth": 2560, "currentHeight": 1600, "currentHz": 60, "maxWidth": 2560,
                "maxHeight": 1600, "maxHz": 120, "densityDpi": 340, "hdrMask": 3,
                "modes": [{"width": 2560, "height": 1600, "refreshHz": 120}],
                "codecs": [{"codecId": 1, "hardware": true, "maxWidth": 4096, "maxHeight": 2304, "maxFpsAtMax": 60}]},
            "streamEffective": {"width": 2560, "height": 1600, "sizeSource": "device", "refreshCapHz": 60,
                "codec": "H.264 High", "quality": 80, "keyframeInterval": 60, "encoder": "auto"},
            "streamWarnings": ["Too fast"],
            "stats": {"framesSent": 10, "framesAcked": 9, "keyframeRequests": 1, "ackLatencyMs": 12.34,
                "queueDepth": 0, "reconnects": 2, "bytesIn": 5, "bytesOut": 6,
                "input": {"touch": {"received": 4, "applied": 1, "ignoredPalm": 3}, "lastError": "Access denied"},
                "keysHeld": ["Left Shift", "A"]},
            "inputSettings": {"enableInput": true, "touch": true, "palmRejection": true, "palmLingerMs": 300},
            "inputOverrides": {"touch": true, "pen": null},
            "targetDisplayId": "\\\\.\\DISPLAY2", "displayConflicts": ["Desk tablet"],
            "syncEnabled": true, "syncMode": "separate", "profile": {"status": "idle", "upToDate": true},
            "lastSeen": "2 min ago"
        });
        let mut section = String::new();
        device_section(&mut section, &device);
        for expected in [
            "reason code notListening",
            "discovery status notListening",
            "127.0.0.1:53001 to device port 1445",
            "maximum 2560x1600 at 120 Hz",
            "2560x1600@120",
            "codec id 1, hardware, up to 4096x2304 at 60 fps",
            "Stream warning: Too fast",
            "frame-to-acknowledgement time 12.3 ms",
            "Input, touch: received 4, applied 1, ignored: not allowed 0, palm rejection 3",
            "Last input error: Access denied",
            "Keys held on the PC: Left Shift, A",
            "overrides set: 1",
            "also set for: Desk tablet",
            "mode separate",
        ] {
            assert!(section.contains(expected), "missing {expected:?} in:\n{section}");
        }

        let redacted = redactor_for(std::slice::from_ref(&device)).apply(&section);
        for secret in ["R52N90ABCDE", "192.168.1.20", "00112233445566778899aabbccddeeff", "Sofa tablet", "rec-1"] {
            assert!(!redacted.contains(secret), "{secret} left in:\n{redacted}");
        }
        // What is not private is still there.
        assert!(redacted.contains("SM-X906B") && redacted.contains("127.0.0.1:53001"));
    }
}
