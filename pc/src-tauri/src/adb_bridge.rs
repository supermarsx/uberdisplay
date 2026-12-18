//! USB transport through `adb forward`.
//!
//! The client listens on TCP `1445` on the device. Instead of speaking AOAP, the host asks adb to
//! forward a free local port to that device port over USB and then dials `127.0.0.1:<port>` like
//! any other TCP session. The forward is removed again when the session ends.
//!
//! Several devices can be connected at once: each connection owns one forward, kept here under
//! an owner key (the device's registry id), with its own local port.
//!
//! Windows refuses to bind local port 1445 (WSAEACCES, 10013), so the local end is always an
//! ephemeral port picked by the OS.

use std::collections::HashMap;
use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

/// The TCP port the client listens on, on the device.
pub const DEVICE_PORT: u16 = 1445;

const ADB_TIMEOUT: Duration = Duration::from_secs(15);
/// Starting the adb server can take a while on a cold machine.
const ADB_START_TIMEOUT: Duration = Duration::from_secs(30);
const FORWARD_ATTEMPTS: usize = 3;

#[cfg(windows)]
const ADB_EXE: &str = "adb.exe";
#[cfg(not(windows))]
const ADB_EXE: &str = "adb";

/// Owner key of the forward made by `open_forward`, for callers with a single session.
pub const DEFAULT_OWNER: &str = "";

/// Live forwards by owner key.
static FORWARDS: OnceLock<Mutex<HashMap<String, Forward>>> = OnceLock::new();

fn forwards() -> &'static Mutex<HashMap<String, Forward>> {
    FORWARDS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// One line of `adb devices -l`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbDevice {
    pub serial: String,
    /// `device` when usable; otherwise `unauthorized`, `offline`, ...
    pub state: String,
    pub model: Option<String>,
}

impl AdbDevice {
    pub fn is_ready(&self) -> bool {
        self.state == "device"
    }

    fn label(&self) -> String {
        match &self.model {
            Some(model) => format!("{} ({model}, {})", self.serial, self.state),
            None => format!("{} ({})", self.serial, self.state),
        }
    }
}

/// A live `adb forward tcp:<local_port> tcp:<device_port>`.
#[derive(Debug, Clone)]
struct Forward {
    adb: PathBuf,
    info: ForwardInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForwardInfo {
    pub serial: String,
    pub local_port: u16,
    pub device_port: u16,
}

// ---------------------------------------------------------------------------------------------
// Locating adb
// ---------------------------------------------------------------------------------------------

/// Where adb may live, in search order: `PATH`, then `ANDROID_HOME` and `ANDROID_SDK_ROOT`
/// platform-tools, then the default Android Studio SDK under `%LOCALAPPDATA%`.
fn adb_candidates(
    path_var: Option<&str>,
    android_home: Option<&str>,
    android_sdk_root: Option<&str>,
    local_app_data: Option<&str>,
) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path_var) = path_var {
        for dir in std::env::split_paths(path_var) {
            if !dir.as_os_str().is_empty() {
                candidates.push(dir.join(ADB_EXE));
            }
        }
    }
    for sdk in [android_home, android_sdk_root].into_iter().flatten() {
        if !sdk.trim().is_empty() {
            candidates.push(Path::new(sdk).join("platform-tools").join(ADB_EXE));
        }
    }
    if let Some(local_app_data) = local_app_data {
        if !local_app_data.trim().is_empty() {
            candidates.push(
                Path::new(local_app_data)
                    .join("Android")
                    .join("Sdk")
                    .join("platform-tools")
                    .join(ADB_EXE),
            );
        }
    }
    candidates
}

/// Finds the adb executable.
pub fn find_adb() -> Result<PathBuf, String> {
    let var = |name: &str| std::env::var(name).ok();
    let candidates = adb_candidates(
        var("PATH").as_deref(),
        var("ANDROID_HOME").as_deref(),
        var("ANDROID_SDK_ROOT").as_deref(),
        var("LOCALAPPDATA").as_deref(),
    );
    candidates
        .into_iter()
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| {
            "adb was not found. Install Android SDK Platform-Tools and add it to PATH, or set \
             ANDROID_HOME to the SDK folder."
                .to_string()
        })
}

// ---------------------------------------------------------------------------------------------
// Running adb
// ---------------------------------------------------------------------------------------------

struct AdbOutput {
    success: bool,
    stdout: String,
    stderr: String,
}

impl AdbOutput {
    /// What adb said went wrong, for an error message.
    fn failure_text(&self) -> String {
        let text = if self.stderr.trim().is_empty() {
            self.stdout.trim()
        } else {
            self.stderr.trim()
        };
        if text.is_empty() {
            "adb exited with an error".to_string()
        } else {
            text.to_string()
        }
    }
}

fn adb_command(adb: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(adb);
    command.args(args).stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: the GUI host must not flash a console for every adb call.
        command.creation_flags(0x0800_0000);
    }
    command
}

fn wait_with_timeout(
    child: &mut std::process::Child,
    timeout: Duration,
    what: &str,
) -> Result<bool, String> {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status.success()),
            Ok(None) => {}
            Err(err) => return Err(format!("Waiting for adb {what} failed: {err}")),
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "adb {what} did not finish within {} seconds",
                timeout.as_secs()
            ));
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// Makes sure the adb server runs.
///
/// Done as a separate step without pipes: the server is a daemon that inherits them, and a
/// reader waiting for end-of-file on such a pipe would never return.
fn start_server(adb: &Path) -> Result<(), String> {
    let mut child = adb_command(adb, &["start-server"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| format!("Could not run {}: {err}", adb.display()))?;
    if wait_with_timeout(&mut child, ADB_START_TIMEOUT, "start-server")? {
        Ok(())
    } else {
        Err("The adb server could not be started (adb start-server failed).".to_string())
    }
}

fn run_adb(adb: &Path, args: &[&str]) -> Result<AdbOutput, String> {
    let what = args.join(" ");
    let mut child = adb_command(adb, args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("Could not run {}: {err}", adb.display()))?;

    fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> thread::JoinHandle<String> {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            String::from_utf8_lossy(&bytes).into_owned()
        })
    }
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());

    let success = wait_with_timeout(&mut child, ADB_TIMEOUT, &what)?;
    Ok(AdbOutput {
        success,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

// ---------------------------------------------------------------------------------------------
// Devices
// ---------------------------------------------------------------------------------------------

/// Parses the output of `adb devices -l`.
pub fn parse_devices(output: &str) -> Vec<AdbDevice> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty() && !line.starts_with('*') && !line.starts_with("List of devices")
        })
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let serial = fields.next()?;
            let state = fields.next()?;
            let model = fields
                .find_map(|field| field.strip_prefix("model:"))
                .map(|model| model.replace('_', " "));
            Some(AdbDevice {
                serial: serial.to_string(),
                state: state.to_string(),
                model,
            })
        })
        .collect()
}

fn state_hint(device: &AdbDevice) -> String {
    match device.state.as_str() {
        "unauthorized" => format!(
            "Device {} has not authorized this PC. Unlock it and accept the \"Allow USB \
             debugging\" prompt.",
            device.serial
        ),
        "offline" => format!(
            "Device {} is offline. Reconnect the USB cable or toggle USB debugging.",
            device.serial
        ),
        state => format!("Device {} is not ready (adb state: {state}).", device.serial),
    }
}

/// Picks the device to use: the requested serial, or the only ready device.
pub fn select_device(devices: &[AdbDevice], serial: Option<&str>) -> Result<AdbDevice, String> {
    if let Some(serial) = serial.map(str::trim).filter(|serial| !serial.is_empty()) {
        let device = devices
            .iter()
            .find(|device| device.serial == serial)
            .ok_or_else(|| {
                if devices.is_empty() {
                    format!("Device {serial} is not attached (adb sees no devices).")
                } else {
                    let seen: Vec<String> = devices.iter().map(AdbDevice::label).collect();
                    format!(
                        "Device {serial} is not attached. adb sees: {}.",
                        seen.join(", ")
                    )
                }
            })?;
        return if device.is_ready() {
            Ok(device.clone())
        } else {
            Err(state_hint(device))
        };
    }

    let ready: Vec<&AdbDevice> = devices.iter().filter(|device| device.is_ready()).collect();
    match ready.as_slice() {
        [device] => Ok((*device).clone()),
        [] => match devices {
            [] => Err(
                "No Android device found over USB. Connect the tablet, enable USB debugging \
                 and accept the authorization prompt."
                    .to_string(),
            ),
            [device] => Err(state_hint(device)),
            _ => {
                let seen: Vec<String> = devices.iter().map(AdbDevice::label).collect();
                Err(format!("No attached device is ready: {}.", seen.join(", ")))
            }
        },
        _ => {
            let serials: Vec<&str> = ready.iter().map(|device| device.serial.as_str()).collect();
            Err(format!(
                "More than one device is attached ({}). Choose one by serial.",
                serials.join(", ")
            ))
        }
    }
}

fn list_devices_with(adb: &Path) -> Result<Vec<AdbDevice>, String> {
    start_server(adb)?;
    let output = run_adb(adb, &["devices", "-l"])?;
    if !output.success {
        return Err(format!("adb devices failed: {}", output.failure_text()));
    }
    Ok(parse_devices(&output.stdout))
}

/// Lists the devices adb sees, in any state.
pub fn list_devices() -> Result<Vec<AdbDevice>, String> {
    list_devices_with(&find_adb()?)
}

// ---------------------------------------------------------------------------------------------
// Forwarding
// ---------------------------------------------------------------------------------------------

fn free_local_port() -> Result<u16, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|err| format!("Could not reserve a local port: {err}"))?;
    listener
        .local_addr()
        .map(|addr| addr.port())
        .map_err(|err| format!("Could not reserve a local port: {err}"))
}

fn add_forward(adb: &Path, info: &ForwardInfo) -> Result<(), String> {
    let local = format!("tcp:{}", info.local_port);
    let remote = format!("tcp:{}", info.device_port);
    let output = run_adb(adb, &["-s", &info.serial, "forward", &local, &remote])?;
    if output.success {
        Ok(())
    } else {
        Err(format!(
            "adb forward {local} {remote} failed for {}: {}",
            info.serial,
            output.failure_text()
        ))
    }
}

fn remove_forward(forward: &Forward) -> Result<(), String> {
    let local = format!("tcp:{}", forward.info.local_port);
    let output = run_adb(
        &forward.adb,
        &["-s", &forward.info.serial, "forward", "--remove", &local],
    )?;
    if output.success {
        Ok(())
    } else {
        Err(output.failure_text())
    }
}

/// Forwards a free local port to `device_port` on the chosen device and remembers the forward
/// under the default owner. That owner's previous forward is removed first.
pub fn open_forward(serial: Option<&str>, device_port: u16) -> Result<ForwardInfo, String> {
    open_forward_for(DEFAULT_OWNER, serial, device_port)
}

/// Forwards a free local port to `device_port` on the chosen device for `owner`. The owner's
/// previous forward is removed first; other owners' forwards are left alone.
pub fn open_forward_for(
    owner: &str,
    serial: Option<&str>,
    device_port: u16,
) -> Result<ForwardInfo, String> {
    close_forward_for(owner);

    let adb = find_adb()?;
    let devices = list_devices_with(&adb)?;
    let device = select_device(&devices, serial)?;

    let mut last_error = String::new();
    for _ in 0..FORWARD_ATTEMPTS {
        // The port is free only until someone else takes it, so retry with a fresh one.
        let info = ForwardInfo {
            serial: device.serial.clone(),
            local_port: free_local_port()?,
            device_port,
        };
        match add_forward(&adb, &info) {
            Ok(()) => {
                if let Ok(mut forwards) = forwards().lock() {
                    forwards.insert(
                        owner.to_string(),
                        Forward {
                            adb: adb.clone(),
                            info: info.clone(),
                        },
                    );
                }
                return Ok(info);
            }
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

/// The forward of the default owner, if any.
pub fn active_forward() -> Option<ForwardInfo> {
    forward_of(DEFAULT_OWNER)
}

/// The forward `owner` currently holds, if any.
pub fn forward_of(owner: &str) -> Option<ForwardInfo> {
    forwards()
        .lock()
        .ok()
        .and_then(|forwards| forwards.get(owner).map(|forward| forward.info.clone()))
}

/// Re-creates the default owner's forward on the same local port.
pub fn refresh_forward() -> Result<(), String> {
    refresh_forward_for(DEFAULT_OWNER)
}

/// Re-creates `owner`'s forward on the same local port.
///
/// adb drops a device's forwards when the device goes away, so this runs before a reconnect.
/// Does nothing when the owner has no forward.
pub fn refresh_forward_for(owner: &str) -> Result<(), String> {
    let forward = forwards()
        .lock()
        .ok()
        .and_then(|forwards| forwards.get(owner).cloned());
    match forward {
        Some(forward) => add_forward(&forward.adb, &forward.info),
        None => Ok(()),
    }
}

/// Removes the default owner's forward. Returns whether there was one.
pub fn close_forward() -> bool {
    close_forward_for(DEFAULT_OWNER)
}

/// Removes `owner`'s forward. Returns whether there was one.
pub fn close_forward_for(owner: &str) -> bool {
    let forward = forwards()
        .lock()
        .ok()
        .and_then(|mut forwards| forwards.remove(owner));
    match forward {
        Some(forward) => {
            // Already gone when the device was unplugged; nothing useful to report then.
            let _ = remove_forward(&forward);
            true
        }
        None => false,
    }
}

/// Removes every forward this process made. Called when the host exits.
pub fn close_all_forwards() -> usize {
    let all: Vec<Forward> = forwards()
        .lock()
        .map(|mut forwards| forwards.drain().map(|(_, forward)| forward).collect())
        .unwrap_or_default();
    for forward in &all {
        let _ = remove_forward(forward);
    }
    all.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(serial: &str, state: &str) -> AdbDevice {
        AdbDevice {
            serial: serial.to_string(),
            state: state.to_string(),
            model: None,
        }
    }

    #[test]
    fn parses_device_list() {
        let output = "* daemon not running; starting now at tcp:5037\n\
                      * daemon started successfully\n\
                      List of devices attached\n\
                      R52T10C0JHF            device product:gts8wifi model:SM_X700 device:gts8wifi transport_id:1\n\
                      emulator-5554          offline\n\
                      0123456789ABCDEF       unauthorized usb:1-4 transport_id:3\n\
                      \n";
        let devices = parse_devices(output);
        assert_eq!(devices.len(), 3);
        assert_eq!(devices[0].serial, "R52T10C0JHF");
        assert_eq!(devices[0].state, "device");
        assert_eq!(devices[0].model.as_deref(), Some("SM X700"));
        assert!(devices[0].is_ready());
        assert_eq!(devices[1], device("emulator-5554", "offline"));
        assert_eq!(devices[2], device("0123456789ABCDEF", "unauthorized"));
    }

    #[test]
    fn parses_empty_device_list() {
        assert!(parse_devices("List of devices attached\n\n").is_empty());
        assert!(parse_devices("").is_empty());
    }

    #[test]
    fn selects_the_only_ready_device() {
        let devices = [device("A", "offline"), device("B", "device")];
        assert_eq!(select_device(&devices, None).unwrap().serial, "B");
        assert_eq!(select_device(&devices, Some("  ")).unwrap().serial, "B");
    }

    #[test]
    fn selects_by_serial() {
        let devices = [device("A", "device"), device("B", "device")];
        assert_eq!(select_device(&devices, Some("B")).unwrap().serial, "B");
        let error = select_device(&devices, Some("C")).unwrap_err();
        assert!(error.contains("C is not attached"), "{error}");
        assert!(error.contains("A (device)"), "{error}");
    }

    #[test]
    fn explains_why_no_device_is_usable() {
        let error = select_device(&[], None).unwrap_err();
        assert!(error.contains("No Android device found"), "{error}");

        let error = select_device(&[], Some("A")).unwrap_err();
        assert!(error.contains("adb sees no devices"), "{error}");

        let error = select_device(&[device("A", "unauthorized")], None).unwrap_err();
        assert!(error.contains("Allow USB debugging"), "{error}");

        let error = select_device(&[device("A", "offline")], Some("A")).unwrap_err();
        assert!(error.contains("offline"), "{error}");

        let error =
            select_device(&[device("A", "offline"), device("B", "unauthorized")], None).unwrap_err();
        assert!(error.contains("No attached device is ready"), "{error}");
    }

    #[test]
    fn refuses_to_guess_between_ready_devices() {
        let devices = [device("A", "device"), device("B", "device")];
        let error = select_device(&devices, None).unwrap_err();
        assert!(error.contains("More than one device"), "{error}");
        assert!(error.contains("A, B"), "{error}");
    }

    #[test]
    fn searches_path_then_sdk_locations() {
        let path_var = std::env::join_paths([Path::new("first"), Path::new("second")]).unwrap();
        let candidates = adb_candidates(
            path_var.to_str(),
            Some("home-sdk"),
            Some("root-sdk"),
            Some("local"),
        );
        let expected = vec![
            Path::new("first").join(ADB_EXE),
            Path::new("second").join(ADB_EXE),
            Path::new("home-sdk").join("platform-tools").join(ADB_EXE),
            Path::new("root-sdk").join("platform-tools").join(ADB_EXE),
            Path::new("local")
                .join("Android")
                .join("Sdk")
                .join("platform-tools")
                .join(ADB_EXE),
        ];
        assert_eq!(candidates, expected);
    }

    #[test]
    fn skips_unset_locations() {
        assert!(adb_candidates(None, None, None, None).is_empty());
        assert!(adb_candidates(Some(""), Some(" "), Some(""), Some("")).is_empty());
    }

    #[test]
    fn reserves_an_ephemeral_local_port() {
        let port = free_local_port().expect("port");
        assert_ne!(port, 0);
        assert_ne!(port, DEVICE_PORT);
    }

    #[test]
    fn closing_without_a_forward_is_a_no_op() {
        assert!(active_forward().is_none());
        assert!(!close_forward());
        assert!(refresh_forward().is_ok());
    }
}
