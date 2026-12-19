//! Errors as the interface receives them from a command.
//!
//! A command error has a stable `code` the interface can act on, a `message` that says what
//! failed in plain words, an optional `hint` that says what to do about it, and an optional
//! `detail` with the original text for a report. Most of the host still reports failures as
//! text; `CommandError::from` sorts such a text into a code by what it says, so a command
//! can return `Result<_, CommandError>` and keep using `?` on those results.

use serde::Serialize;

/// Where a failure came from, for the Details of a failure and the diagnostics report. Never
/// shown as the headline.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorTrace {
    /// The failure and each cause behind it, outermost first.
    pub chain: Vec<String>,
    /// The call stack where the error was made, cut down to this app's own frames
    /// (`function` then `file:line` when the build has line tables).
    pub frames: Vec<String>,
    /// The thread the error was made on.
    pub thread: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    /// Stable, machine-readable: one of the `codes` below.
    pub code: &'static str,
    /// What failed, in plain words.
    pub message: String,
    /// What to do about it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// The original text, when `message` was reworded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Cause chain, call stack and thread, captured where the error was made.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace: Option<ErrorTrace>,
}

/// Two errors are the same failure when code, message, hint and detail agree; where they
/// were made does not matter.
impl PartialEq for CommandError {
    fn eq(&self, other: &Self) -> bool {
        self.code == other.code && self.message == other.message && self.hint == other.hint && self.detail == other.detail
    }
}

impl Eq for CommandError {}

/// The most frames kept in a trace.
const MAX_FRAMES: usize = 24;

/// This app's own frames out of a printed backtrace: the function, and its `file:line` when
/// the build has line tables. The frames of the capture itself are left out.
pub fn application_frames(backtrace: &str) -> Vec<String> {
    let mut frames = Vec::new();
    let mut lines = backtrace.lines().map(str::trim).peekable();
    while let Some(line) = lines.next() {
        let Some((index, name)) = line.split_once(": ") else { continue };
        if !index.chars().all(|c| c.is_ascii_digit()) || index.is_empty() {
            continue;
        }
        let place = match lines.peek() {
            Some(next) if next.starts_with("at ") => lines.next().map(|next| next[3..].to_string()),
            _ => None,
        };
        let ours = name.contains("uberdisplay") || name.starts_with("vdd_service");
        let capture = name.contains("errors::capture_trace") || name.contains("errors::CommandError") || name.contains("errors::impl$");
        if ours && !capture {
            frames.push(match place {
                Some(place) => format!("{name} ({place})"),
                None => name.to_string(),
            });
            if frames.len() == MAX_FRAMES {
                break;
            }
        }
    }
    frames
}

/// The call stack and thread right here, with `chain` as the causes.
pub fn capture_trace(chain: Vec<String>) -> ErrorTrace {
    let backtrace = std::backtrace::Backtrace::force_capture().to_string();
    let thread = std::thread::current();
    ErrorTrace {
        chain,
        frames: application_frames(&backtrace),
        thread: thread.name().map(str::to_string).unwrap_or_else(|| format!("{:?}", thread.id())),
    }
}

/// An error and every cause behind it (`source()`), outermost first.
pub fn cause_chain(error: &(dyn std::error::Error + 'static)) -> Vec<String> {
    let mut chain = vec![error.to_string()];
    let mut next = error.source();
    while let Some(cause) = next {
        chain.push(cause.to_string());
        if chain.len() >= 16 {
            break;
        }
        next = cause.source();
    }
    chain
}

pub mod codes {
    pub const UNKNOWN: &str = "unknown";
    pub const DEVICE_UNKNOWN: &str = "device.unknown";
    pub const DEVICE_NOT_CONNECTED: &str = "device.notConnected";
    pub const DEVICE_DISCONNECTED: &str = "device.disconnected";
    pub const ADB_MISSING: &str = "adb.missing";
    pub const ADB_SERVER: &str = "adb.server";
    pub const ADB_UNAUTHORIZED: &str = "adb.unauthorized";
    pub const ADB_FORWARD: &str = "adb.forward";
    pub const PORT_IN_USE: &str = "net.portInUse";
    pub const NET_REFUSED: &str = "net.refused";
    pub const NET_TIMEOUT: &str = "net.timeout";
    pub const USB_UNAVAILABLE: &str = "usb.unavailable";
    pub const CAPTURE_DISPLAY_MISSING: &str = "capture.displayMissing";
    pub const CAPTURE_ACCESS: &str = "capture.accessDenied";
    pub const CAPTURE_LOST: &str = "capture.lost";
    pub const ENCODER_FAILED: &str = "encoder.failed";
    pub const CODEC_UNSUPPORTED: &str = "codec.unsupported";
    pub const SESSION_NOT_READY: &str = "session.notReady";
    pub const DRIVER_MISSING: &str = "driver.missing";
    pub const INPUT_REFUSED: &str = "input.refused";
    pub const STORE_WRITE: &str = "store.write";
    pub const STORE_READ: &str = "store.read";
    pub const PACKET_MALFORMED: &str = "packet.malformed";
    pub const INVALID_VALUE: &str = "value.invalid";
    pub const NOT_SUPPORTED: &str = "platform.notSupported";
}

impl CommandError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        let message = message.into();
        let trace = Some(capture_trace(vec![message.clone()]));
        Self { code, message, hint: None, detail: None, trace }
    }

    /// An error made from another one: its text and every cause behind it go into the trace
    /// (outermost first), and its own text into `detail`.
    pub fn from_error(code: &'static str, message: impl Into<String>, error: &(dyn std::error::Error + 'static)) -> Self {
        let message = message.into();
        let mut chain = vec![message.clone()];
        chain.extend(cause_chain(error));
        Self { code, message, hint: None, detail: Some(error.to_string()), trace: Some(capture_trace(chain)) }
    }

    /// Adds a cause below the ones already known.
    pub fn with_cause(mut self, cause: impl Into<String>) -> Self {
        if let Some(trace) = self.trace.as_mut() {
            trace.chain.push(cause.into());
        }
        self
    }

    /// Everything about the failure as text for a report: code, message, hint, detail, the
    /// causes, the thread and the app's frames.
    pub fn report(&self) -> String {
        let mut text = format!("{}: {}", self.code, self.message);
        if let Some(hint) = &self.hint {
            text.push_str(&format!("\nWhat to do: {hint}"));
        }
        if let Some(detail) = &self.detail {
            text.push_str(&format!("\nDetail: {detail}"));
        }
        if let Some(trace) = &self.trace {
            for (depth, cause) in trace.chain.iter().enumerate().skip(1) {
                text.push_str(&format!("\nCaused by ({depth}): {cause}"));
            }
            text.push_str(&format!("\nThread: {}", trace.thread));
            for frame in &trace.frames {
                text.push_str(&format!("\n  at {frame}"));
            }
        }
        text
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// Sorts a failure reported as text into a code, and adds what to do about it.
    pub fn classify(text: &str) -> Self {
        let (code, hint) = classify(text);
        let message = text.trim().to_string();
        let trace = Some(capture_trace(vec![message.clone()]));
        Self { code, message, hint: hint.map(str::to_string), detail: None, trace }
    }
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CommandError {}

impl From<String> for CommandError {
    fn from(text: String) -> Self {
        Self::classify(&text)
    }
}

impl From<&str> for CommandError {
    fn from(text: &str) -> Self {
        Self::classify(text)
    }
}

/// The rules, first match wins. Each is a set of fragments (lower case) that must all be in
/// the text, the code, and the hint.
const RULES: &[(&[&str], &str, Option<&str>)] = &[
    (&["unknown device"], codes::DEVICE_UNKNOWN, Some("The device may have been removed. Go back to Devices and choose one from the list.")),
    (&["no device with id"], codes::DEVICE_UNKNOWN, Some("The device may have been removed. Go back to Devices and choose one from the list.")),
    (&["unauthorized"], codes::ADB_UNAUTHORIZED, Some("Unlock the device and accept the USB debugging prompt, then try again.")),
    (&["adb", "not found"], codes::ADB_MISSING, Some("Install Android platform tools, or use Wi-Fi or another USB mode for this device.")),
    (&["adb", "not installed"], codes::ADB_MISSING, Some("Install Android platform tools, or use Wi-Fi or another USB mode for this device.")),
    (&["adb", "cannot be run"], codes::ADB_MISSING, Some("Install Android platform tools, or use Wi-Fi or another USB mode for this device.")),
    (&["adb", "forward"], codes::ADB_FORWARD, Some("Unplug the device and plug it in again. If it keeps failing, restart USB debugging on the device.")),
    (&["adb", "server"], codes::ADB_SERVER, Some("Another program may hold the adb server. Close it or run `adb kill-server`, then try again.")),
    (&["adb", "daemon"], codes::ADB_SERVER, Some("Another program may hold the adb server. Close it or run `adb kill-server`, then try again.")),
    (&["address already in use"], codes::PORT_IN_USE, Some("Another program uses this port. Close it or choose another port.")),
    (&["only one usage of each socket address"], codes::PORT_IN_USE, Some("Another program uses this port. Close it or choose another port.")),
    (&["os error 10048"], codes::PORT_IN_USE, Some("Another program uses this port. Close it or choose another port.")),
    (&["connection refused"], codes::NET_REFUSED, Some("Open the app on the device and check the address and port.")),
    (&["actively refused"], codes::NET_REFUSED, Some("Open the app on the device and check the address and port.")),
    (&["os error 10061"], codes::NET_REFUSED, Some("Open the app on the device and check the address and port.")),
    (&["timed out"], codes::NET_TIMEOUT, Some("Check that the device is on, reachable and has the app open, then try again.")),
    (&["not connected"], codes::DEVICE_NOT_CONNECTED, Some("Connect the device first.")),
    (&["connection reset"], codes::DEVICE_DISCONNECTED, Some("The device closed the link. It is reconnected when it is reachable again.")),
    (&["connection aborted"], codes::DEVICE_DISCONNECTED, Some("The device closed the link. It is reconnected when it is reachable again.")),
    (&["broken pipe"], codes::DEVICE_DISCONNECTED, Some("The device closed the link. It is reconnected when it is reachable again.")),
    (&["is not attached to the desktop"], codes::CAPTURE_DISPLAY_MISSING, Some("Choose another display for this device, or attach the display again.")),
    (&["display", "not found"], codes::CAPTURE_DISPLAY_MISSING, Some("Choose another display for this device, or attach the display again.")),
    (&["access is denied"], codes::CAPTURE_ACCESS, Some("Windows refused. A secure screen or protected content may be showing; try again when it is gone.")),
    (&["access denied"], codes::CAPTURE_ACCESS, Some("Windows refused. A secure screen or protected content may be showing; try again when it is gone.")),
    (&["access lost"], codes::CAPTURE_LOST, Some("The display changed while it was captured. Start the stream again.")),
    (&["duplication"], codes::CAPTURE_LOST, Some("The display changed while it was captured. Start the stream again.")),
    (&["capture"], codes::CAPTURE_LOST, Some("Start the stream again. If it keeps failing, choose another display.")),
    (&["encoder"], codes::ENCODER_FAILED, Some("Choose another encoder or codec for this device, or lower the stream size.")),
    (&["unsupported codec"], codes::CODEC_UNSUPPORTED, Some("Choose a codec both this PC and the device support.")),
    (&["codec not available"], codes::CODEC_UNSUPPORTED, Some("Choose a codec both this PC and the device support.")),
    (&["no negotiated codec"], codes::SESSION_NOT_READY, Some("Connect the device and wait for it to finish the handshake, then start the stream.")),
    (&["no session config"], codes::SESSION_NOT_READY, Some("Connect the device and wait for it to finish the handshake, then start the stream.")),
    (&["driver", "not installed"], codes::DRIVER_MISSING, Some("Install the virtual display driver from the Driver view.")),
    (&["driver", "not found"], codes::DRIVER_MISSING, Some("Install the virtual display driver from the Driver view.")),
    (&["accessory"], codes::USB_UNAVAILABLE, Some("Plug the device in, or choose another USB mode for it.")),
    (&["over usb"], codes::USB_UNAVAILABLE, Some("Plug the device in, or choose another USB mode for it.")),
    (&["injectsyntheticpointerinput"], codes::INPUT_REFUSED, Some("Windows refused the input. An elevated or secure window may be in front.")),
    (&["sendinput"], codes::INPUT_REFUSED, Some("Windows refused the input. An elevated or secure window may be in front.")),
    (&["cannot save"], codes::STORE_WRITE, Some("Check that the app data folder can be written to and the disk is not full. The previous value is kept.")),
    (&["cannot create the folder"], codes::STORE_WRITE, Some("Check that the app data folder can be written to. The previous value is kept.")),
    (&["cannot be read"], codes::STORE_READ, None),
    (&["malformed"], codes::PACKET_MALFORMED, None),
    (&["too large"], codes::PACKET_MALFORMED, None),
    (&["invalid"], codes::INVALID_VALUE, Some("Check the value and try again.")),
    (&["out of range"], codes::INVALID_VALUE, Some("Check the value and try again.")),
    (&["not supported on this"], codes::NOT_SUPPORTED, None),
    (&["only supported on"], codes::NOT_SUPPORTED, None),
];

fn classify(text: &str) -> (&'static str, Option<&'static str>) {
    let lower = text.to_lowercase();
    RULES
        .iter()
        .find(|(fragments, _, _)| fragments.iter().all(|fragment| lower.contains(fragment)))
        .map_or((codes::UNKNOWN, None), |(_, code, hint)| (*code, *hint))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_reported_as_text_get_stable_codes() {
        for (text, code) in [
            ("Unknown device abc", codes::DEVICE_UNKNOWN),
            ("adb was not found on this PC", codes::ADB_MISSING),
            ("adb forward tcp:1445 failed: device offline", codes::ADB_FORWARD),
            ("adb: cannot connect to daemon; the server did not start", codes::ADB_SERVER),
            ("device unauthorized. Check the prompt on the device", codes::ADB_UNAUTHORIZED),
            ("Only one usage of each socket address is normally permitted. (os error 10048)", codes::PORT_IN_USE),
            ("No connection could be made because the target machine actively refused it. (os error 10061)", codes::NET_REFUSED),
            ("connection timed out", codes::NET_TIMEOUT),
            ("TCP stream not connected", codes::DEVICE_NOT_CONNECTED),
            ("An existing connection was forcibly closed: connection reset", codes::DEVICE_DISCONNECTED),
            (r"display \\.\DISPLAY9 is not attached to the desktop", codes::CAPTURE_DISPLAY_MISSING),
            ("AcquireNextFrame: access lost", codes::CAPTURE_LOST),
            ("The hardware encoder could not be started", codes::ENCODER_FAILED),
            ("Unsupported codec", codes::CODEC_UNSUPPORTED),
            ("No negotiated codec", codes::SESSION_NOT_READY),
            ("The virtual display driver is not installed", codes::DRIVER_MISSING),
            ("Direct USB accessory cannot be used: nothing attached", codes::USB_UNAVAILABLE),
            ("InjectSyntheticPointerInput failed: 0x80070005", codes::INPUT_REFUSED),
            ("Cannot save devices.json: disk full", codes::STORE_WRITE),
            ("Something nobody planned for", codes::UNKNOWN),
        ] {
            let error = CommandError::from(text.to_string());
            assert_eq!(error.code, code, "{text}");
            assert_eq!(error.message, text);
        }
    }

    #[test]
    fn a_known_failure_says_what_to_do_and_an_unknown_one_does_not_guess() {
        assert!(CommandError::classify("adb was not found").hint.unwrap().contains("platform tools"));
        assert_eq!(CommandError::classify("Something nobody planned for").hint, None);
    }

    #[test]
    fn the_interface_gets_code_message_and_only_the_optional_parts_that_are_set() {
        let plain = serde_json::to_value(CommandError::new(codes::INVALID_VALUE, "The port must be 1 to 65535.")).unwrap();
        assert_eq!(plain["code"], "value.invalid");
        assert_eq!(plain["message"], "The port must be 1 to 65535.");
        assert!(plain.get("hint").is_none() && plain.get("detail").is_none());
        let full = CommandError::new(codes::STORE_WRITE, "The setting was not saved.")
            .with_hint("Check the disk.")
            .with_detail("os error 112");
        let json = serde_json::to_value(full).unwrap();
        assert_eq!(json["hint"], "Check the disk.");
        assert_eq!(json["detail"], "os error 112");
    }

    #[test]
    fn question_mark_turns_a_text_failure_into_a_command_error() {
        fn inner() -> Result<(), String> {
            Err("Unknown device x".to_string())
        }
        fn outer() -> Result<(), CommandError> {
            inner()?;
            Ok(())
        }
        assert_eq!(outer().unwrap_err().code, codes::DEVICE_UNKNOWN);
    }

    #[derive(Debug)]
    struct Outer(std::io::Error);
    impl std::fmt::Display for Outer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("the settings file could not be written")
        }
    }
    impl std::error::Error for Outer {
        fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
            Some(&self.0)
        }
    }

    /// Stands for a command that fails: it is a function of this app, so it must be in the trace.
    #[inline(never)]
    fn a_failing_command() -> Result<(), CommandError> {
        let cause = Outer(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "disk is read-only"));
        Err(CommandError::from_error(codes::STORE_WRITE, "The setting was not saved.", &cause))
    }

    #[test]
    fn a_failing_command_carries_its_causes_and_an_application_frame() {
        let error = a_failing_command().unwrap_err();
        let trace = error.trace.as_ref().expect("a trace");
        // Outermost first: what the command says, then each cause behind it.
        assert_eq!(trace.chain, vec!["The setting was not saved.", "the settings file could not be written", "disk is read-only"]);
        assert!(!trace.thread.is_empty());
        assert!(
            trace.frames.iter().any(|frame| frame.contains("uberdisplay") && frame.contains("a_failing_command")),
            "no application frame in {:?}",
            trace.frames
        );
        // The capture's own frames are not shown.
        assert!(!trace.frames.iter().any(|frame| frame.contains("capture_trace")));
        let json = serde_json::to_value(&error).unwrap();
        assert_eq!(json["trace"]["chain"][2], "disk is read-only");
        let report = error.report();
        assert!(report.contains("Caused by (2): disk is read-only") && report.contains("  at "), "{report}");
    }

    #[test]
    fn only_the_apps_own_frames_are_kept_from_a_backtrace() {
        let printed = "   0: std::backtrace_rs::backtrace::win64::trace\n             at /rustc/abc/library/std/src/backtrace.rs:10\n   1: uberdisplay_pc::errors::capture_trace\n             at ./src/errors.rs:90\n   2: uberdisplay_pc::devices::connect\n             at ./src/devices.rs:700\n   3: uberdisplay_pc::main::connect_device\n   4: tauri::command::run\n";
        assert_eq!(
            application_frames(printed),
            vec!["uberdisplay_pc::devices::connect (./src/devices.rs:700)".to_string(), "uberdisplay_pc::main::connect_device".to_string()]
        );
    }

    #[test]
    fn redaction_applies_to_the_trace_and_the_details() {
        let error = CommandError::new(codes::NET_REFUSED, "192.168.1.50:1445 refused the connection.")
            .with_detail(r"read C:\Users\Someone\AppData\Roaming\uberdisplay\devices.json for 0123456789abcdef0123456789abcdef")
            .with_cause("dial 10.0.0.7 failed");
        let text = crate::redact::redact_shapes(&error.report());
        assert!(!text.contains("192.168.1.50") && !text.contains("10.0.0.7"), "{text}");
        assert!(!text.contains("Someone") && !text.contains("0123456789abcdef0123456789abcdef"), "{text}");
        assert!(text.contains("<address>") && text.contains("net.refused"));
    }

    #[test]
    fn two_errors_are_equal_whatever_their_traces() {
        assert_eq!(CommandError::new(codes::UNKNOWN, "x"), CommandError::classify("x"));
    }
}
