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
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The TCP port the client listens on, on the device.
pub const DEVICE_PORT: u16 = 1445;
/// The Android package of the UberDisplay app.
pub const APP_PACKAGE: &str = "com.supermarsx.uberdisplay";
/// The file in the app data folder that lists the forwards this app made.
pub const LEDGER_FILE: &str = "usb_forwards.json";

const ADB_TIMEOUT: Duration = Duration::from_secs(15);
/// The background checks (device list, app state) give up sooner than a user action does.
const ADB_PROBE_TIMEOUT: Duration = Duration::from_secs(6);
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
    /// `product:` of `adb devices -l`, such as `gts8uxeea`.
    #[serde(default)]
    pub product: Option<String>,
    /// `device:` of `adb devices -l`, such as `gts8u`.
    #[serde(default)]
    pub device: Option<String>,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

/// The platform tools folder the app downloaded into its data folder (`usb_components`), set
/// only after Windows confirmed Google signed its adb. Searched after every other place.
static APP_PLATFORM_TOOLS: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn set_app_platform_tools(dir: Option<PathBuf>) {
    *APP_PLATFORM_TOOLS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = dir;
}

/// Finds the adb executable.
pub fn find_adb() -> Result<PathBuf, String> {
    let var = |name: &str| std::env::var(name).ok();
    let mut candidates = adb_candidates(
        var("PATH").as_deref(),
        var("ANDROID_HOME").as_deref(),
        var("ANDROID_SDK_ROOT").as_deref(),
        var("LOCALAPPDATA").as_deref(),
    );
    if let Some(dir) = APP_PLATFORM_TOOLS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone() {
        candidates.push(dir.join(ADB_EXE));
    }
    candidates
        .into_iter()
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| {
            "adb was not found. Install Android SDK Platform-Tools and add it to PATH, set \
             ANDROID_HOME to the SDK folder, or download it on the Driver view."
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
    run_adb_within(adb, args, ADB_TIMEOUT)
}

fn run_adb_within(adb: &Path, args: &[&str], timeout: Duration) -> Result<AdbOutput, String> {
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

    let success = wait_with_timeout(&mut child, timeout, &what)?;
    Ok(AdbOutput {
        success,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

// ---------------------------------------------------------------------------------------------
// Devices
// ---------------------------------------------------------------------------------------------

/// Parses the output of `adb devices -l` (and of plain `adb devices`).
///
/// A line is `<serial> <state> [key:value ...]`, separated by any run of spaces or tabs. The
/// state is one word, except `no permissions (...); see [...]`, which is reported as
/// `no permissions`. Daemon chatter (`* daemon ...`), the heading and adb's own error lines
/// are skipped.
pub fn parse_devices(output: &str) -> Vec<AdbDevice> {
    output
        .lines()
        .map(str::trim)
        .filter(|line| {
            !line.is_empty()
                && !line.starts_with('*')
                && !line.starts_with("List of devices")
                && !line.starts_with("adb:")
                && !line.starts_with("adb.exe:")
                && !line.starts_with("error:")
        })
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let serial = fields.next()?;
            let first = fields.next()?;
            let rest: Vec<&str> = fields.collect();
            let state = if first == "no" && rest.first().is_some_and(|word| word.starts_with("permissions")) {
                "no permissions".to_string()
            } else {
                first.to_string()
            };
            let value = |key: &str| {
                rest.iter()
                    .find_map(|field| field.strip_prefix(key))
                    .filter(|value| !value.is_empty())
            };
            Some(AdbDevice {
                serial: serial.to_string(),
                state,
                model: value("model:").map(|model| model.replace('_', " ")),
                product: value("product:").map(str::to_string),
                device: value("device:").map(str::to_string),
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
// Background checks (used by `usb_discovery`)
// ---------------------------------------------------------------------------------------------

/// The TCP port of the adb server on this PC.
fn server_port() -> u16 {
    std::env::var("ANDROID_ADB_SERVER_PORT")
        .ok()
        .and_then(|port| port.trim().parse().ok())
        .unwrap_or(5037)
}

/// Whether an adb server answers on this PC. Costs one local connect and no process.
pub fn server_running() -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], server_port()));
    TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok()
}

/// One cheap look at the attached devices: `adb devices -l`, starting the adb server first
/// only when none answers. Meant to be called every couple of seconds.
pub fn poll_devices(adb: &Path) -> Result<Vec<AdbDevice>, String> {
    if !server_running() {
        start_server(adb)?;
    }
    let output = run_adb_within(adb, &["devices", "-l"], ADB_PROBE_TIMEOUT)?;
    if !output.success {
        return Err(format!("adb devices failed: {}", output.failure_text()));
    }
    Ok(parse_devices(&output.stdout))
}

/// Whether the package is installed on the device (`pm path <package>`).
pub fn app_installed(adb: &Path, serial: &str, package: &str) -> Result<bool, String> {
    let output = run_adb_within(adb, &["-s", serial, "shell", "pm", "path", package], ADB_PROBE_TIMEOUT)?;
    parse_pm_path(&output.stdout, &output.stderr, output.success)
}

/// Reads the answer of `pm path`: a `package:` line when installed, nothing (and a failing
/// exit code) when not. Anything adb itself complains about is an error, not a "no".
pub fn parse_pm_path(stdout: &str, stderr: &str, success: bool) -> Result<bool, String> {
    if stdout.lines().any(|line| line.trim().starts_with("package:")) {
        return Ok(true);
    }
    let complaint = stderr.trim();
    if complaint.starts_with("adb") || complaint.starts_with("error:") {
        return Err(complaint.to_string());
    }
    if success || stdout.trim().is_empty() {
        return Ok(false);
    }
    Err(stdout.trim().to_string())
}

/// What the app is doing on the device, as far as a shell can tell.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AppProbe {
    /// The app's process exists. `None` when the device could not say.
    pub running: Option<bool>,
    /// TCP ports something listens on, on the device. `None` when the device could not say.
    pub listening_ports: Option<Vec<u16>>,
}

impl AppProbe {
    /// Whether something listens on `port`; `None` when unknown.
    pub fn listens_on(&self, port: u16) -> Option<bool> {
        self.listening_ports.as_ref().map(|ports| ports.contains(&port))
    }
}

const PROBE_MARK: &str = "---ud-probe---";

/// Asks the device whether the app's process runs and which TCP ports are listened on. One
/// read-only shell call; nothing on the device is started or changed.
pub fn app_probe(adb: &Path, serial: &str, package: &str) -> Result<AppProbe, String> {
    let script = format!(
        "pidof {package} 2>/dev/null; echo {PROBE_MARK}; ss -ltn 2>/dev/null || netstat -ltn 2>/dev/null"
    );
    let output = run_adb_within(adb, &["-s", serial, "shell", &script], ADB_PROBE_TIMEOUT)?;
    if !output.stdout.contains(PROBE_MARK) {
        return Err(output.failure_text());
    }
    Ok(parse_app_probe(&output.stdout))
}

/// The device's IPv4 addresses on its own network interfaces (Wi-Fi, Ethernet), loopback
/// left out. One read-only shell call. Used to tell that a device on the cable is the same
/// one that announces itself on the network.
pub fn device_ipv4_addresses(adb: &Path, serial: &str) -> Result<Vec<String>, String> {
    let output = run_adb_within(adb, &["-s", serial, "shell", "ip -o -4 addr show 2>/dev/null"], ADB_PROBE_TIMEOUT)?;
    Ok(parse_ipv4_addresses(&output.stdout))
}

/// Parses `ip -o -4 addr show`: one line per address, `N: name    inet A.B.C.D/len ...`.
pub fn parse_ipv4_addresses(output: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in output.lines().take(64) {
        let mut words = line.split_whitespace();
        while let Some(word) = words.next() {
            if word != "inet" {
                continue;
            }
            let Some(address) = words.next().and_then(|text| text.split('/').next()) else { break };
            let valid = address.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| !ip.is_loopback() && !ip.is_unspecified());
            if valid && !found.iter().any(|known| known == address) {
                found.push(address.to_string());
            }
            break;
        }
    }
    found
}

/// Parses the output of the `app_probe` script: the pids of the app, a marker line, then the
/// listening sockets as `ss -ltn` or `netstat -ltn` print them.
pub fn parse_app_probe(output: &str) -> AppProbe {
    let Some((pids, sockets)) = output.split_once(PROBE_MARK) else {
        return AppProbe::default();
    };
    let running = pids
        .split_whitespace()
        .any(|word| !word.is_empty() && word.chars().all(|c| c.is_ascii_digit()));
    AppProbe {
        running: Some(running),
        listening_ports: parse_listening_ports(sockets),
    }
}

/// The TCP ports with a listening socket in `ss -ltn` / `netstat -ltn` output. `None` when
/// the output has neither a heading nor a socket, which means the tool did not run.
pub fn parse_listening_ports(output: &str) -> Option<Vec<u16>> {
    let mut seen_table = false;
    let mut seen_socket = false;
    let mut denied = false;
    let mut ports = Vec::new();
    for line in output.lines() {
        let line = line.trim();
        if line.starts_with("State") || line.starts_with("Proto") || line.starts_with("Active") {
            seen_table = true;
            continue;
        }
        // `ss` on a device that denies it netlink says so and may print no sockets at all.
        if line.contains("Permission denied") || line.starts_with("Cannot open") {
            denied = true;
            continue;
        }
        if !line.contains("LISTEN") {
            continue;
        }
        seen_table = true;
        seen_socket = true;
        // The local address is the first column that ends in `:<port>`; the peer column of a
        // listening socket ends in `:*`.
        let port = line.split_whitespace().find_map(|field| {
            let (_, port) = field.rsplit_once(':')?;
            port.parse::<u16>().ok()
        });
        if let Some(port) = port {
            if !ports.contains(&port) {
                ports.push(port);
            }
        }
    }
    // A tool that was refused and listed nothing has not answered: unknown, not "no listener".
    if denied && !seen_socket {
        return None;
    }
    seen_table.then_some(ports)
}

/// Opens the app on the device, the way tapping its launcher icon does. Only ever called for
/// an explicit request by the user.
pub fn launch_app(adb: &Path, serial: &str, package: &str) -> Result<(), String> {
    let output = run_adb_within(
        adb,
        &["-s", serial, "shell", "monkey", "-p", package, "-c", "android.intent.category.LAUNCHER", "1"],
        Duration::from_secs(10),
    )?;
    parse_launch(&output.stdout, &output.stderr)
}

/// Reads what `monkey` answered: it prints "Events injected: 1" when the app was started and
/// "No activities found to run" when the package has no launcher activity or is absent.
pub fn parse_launch(stdout: &str, stderr: &str) -> Result<(), String> {
    let all = format!("{stdout}\n{stderr}");
    if all.contains("Events injected: 1") {
        return Ok(());
    }
    if all.contains("No activities found") {
        return Err("The app could not be opened: it is not installed on the device.".to_string());
    }
    let reason = all.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or("adb gave no answer");
    Err(format!("The app could not be opened: {reason}"))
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

/// Parses `adb forward --list`: one `<serial> tcp:<local> tcp:<remote>` per line. Forwards
/// that are not TCP to TCP are not ours and are skipped.
pub fn parse_forward_list(output: &str) -> Vec<ForwardInfo> {
    output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let serial = fields.next()?;
            let local = fields.next()?.strip_prefix("tcp:")?.parse().ok()?;
            let remote = fields.next()?.strip_prefix("tcp:")?.parse().ok()?;
            Some(ForwardInfo {
                serial: serial.to_string(),
                local_port: local,
                device_port: remote,
            })
        })
        .collect()
}

/// Which forwards from an earlier run are still set up in adb and should be removed: those
/// the ledger lists that adb still has with the same serial, local port and device port, and
/// that this run does not hold itself. Forwards made by anything else are never touched.
pub fn stale_forwards(
    ledger: &[ForwardInfo],
    listed: &[ForwardInfo],
    live: &[ForwardInfo],
) -> Vec<ForwardInfo> {
    let mut stale: Vec<ForwardInfo> = Vec::new();
    for entry in ledger {
        if listed.contains(entry) && !live.contains(entry) && !stale.contains(entry) {
            stale.push(entry.clone());
        }
    }
    stale
}

static LEDGER_PATH: Mutex<Option<PathBuf>> = Mutex::new(None);

fn live_forwards() -> Vec<ForwardInfo> {
    forwards()
        .lock()
        .map(|forwards| forwards.values().map(|forward| forward.info.clone()).collect())
        .unwrap_or_default()
}

/// Writes the forwards this process holds to the ledger, when one is set up.
fn save_ledger() {
    let Some(path) = LEDGER_PATH.lock().ok().and_then(|path| path.clone()) else {
        return;
    };
    let mut live = live_forwards();
    live.sort_by(|a, b| (&a.serial, a.local_port).cmp(&(&b.serial, b.local_port)));
    if let Err(error) = crate::store_io::save_json(&path, &live) {
        // Without the ledger a crash would leave these forwards behind; say so once per failure.
        crate::event_log::warning(None, "adb.ledger.save", format!("The list of forwarded ports could not be saved: {error}"));
    }
}

/// Starts keeping the forward ledger in `dir` and removes the forwards an earlier run of this
/// app left behind (after a crash, for example). Only forwards the ledger lists are removed.
/// Returns the ones that were removed. The command line tools never call this.
pub fn init_ledger(dir: &Path) -> Vec<ForwardInfo> {
    let path = dir.join(LEDGER_FILE);
    let earlier: Vec<ForwardInfo> = crate::store_io::load_json("Forwarded ports list", &path);
    if let Ok(mut guard) = LEDGER_PATH.lock() {
        *guard = Some(path);
    }
    let mut removed = Vec::new();
    // Without a running server adb holds no forwards at all, so there is nothing to clear.
    if !earlier.is_empty() && server_running() {
        if let Ok(adb) = find_adb() {
            if let Ok(output) = run_adb_within(&adb, &["forward", "--list"], ADB_PROBE_TIMEOUT) {
                let listed = parse_forward_list(&output.stdout);
                for info in stale_forwards(&earlier, &listed, &live_forwards()) {
                    let forward = Forward { adb: adb.clone(), info };
                    if remove_forward(&forward).is_ok() {
                        removed.push(forward.info);
                    }
                }
            }
        }
    }
    save_ledger();
    removed
}

/// Every forward this process holds, with its owner key.
pub fn owned_forwards() -> Vec<(String, ForwardInfo)> {
    forwards()
        .lock()
        .map(|forwards| {
            forwards
                .iter()
                .map(|(owner, forward)| (owner.clone(), forward.info.clone()))
                .collect()
        })
        .unwrap_or_default()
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
                save_ledger();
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
            save_ledger();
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
    save_ledger();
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
            product: None,
            device: None,
        }
    }

    #[test]
    fn parses_several_devices_in_every_state() {
        let output = "List of devices attached\r\n\
            R52T10C0JHF            device product:gts8uxeea model:SM_X906B device:gts8u transport_id:1\r\n\
            R9TT20AAAAA\tunauthorized usb:1-4 transport_id:3\r\n\
            HT7A1BBBBBB     offline   transport_id:5\r\n\
            0a1b2c3d   no permissions (user in plugdev group; are your udev rules wrong?); see [http://developer.android.com/tools/device.html] usb:1-2 transport_id:7\r\n\
            192.168.1.20:5555      device product:gts9 model:SM_X710 device:gts9 transport_id:9\r\n\
            emulator-5554\tdevice\r\n";
        let devices = parse_devices(output);
        let states: Vec<(&str, &str)> = devices
            .iter()
            .map(|device| (device.serial.as_str(), device.state.as_str()))
            .collect();
        assert_eq!(
            states,
            [
                ("R52T10C0JHF", "device"),
                ("R9TT20AAAAA", "unauthorized"),
                ("HT7A1BBBBBB", "offline"),
                ("0a1b2c3d", "no permissions"),
                ("192.168.1.20:5555", "device"),
                ("emulator-5554", "device"),
            ]
        );
        assert_eq!(devices[0].model.as_deref(), Some("SM X906B"));
        assert_eq!(devices[0].product.as_deref(), Some("gts8uxeea"));
        assert_eq!(devices[0].device.as_deref(), Some("gts8u"));
        assert_eq!(devices[1].model, None);
        assert_eq!(devices[3].model, None);
        assert!(!devices[3].is_ready());
        assert_eq!(devices[5].product, None);
    }

    #[test]
    fn skips_adb_chatter_and_odd_spacing() {
        let output = "* daemon not running; starting now at tcp:5037\n\
            * daemon started successfully\n\
            adb.exe: failed to check server version: cannot connect to daemon\n\
            error: protocol fault (couldn't read status)\n\
            List of devices attached\n\
            \n   \n\
            \t  ABC123   \t  device   \t model:Pixel_Tablet   product:   \n";
        let devices = parse_devices(output);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].serial, "ABC123");
        assert_eq!(devices[0].state, "device");
        assert_eq!(devices[0].model.as_deref(), Some("Pixel Tablet"));
        // An empty value is no value.
        assert_eq!(devices[0].product, None);
    }

    #[test]
    fn reads_pm_path_answers() {
        assert_eq!(
            parse_pm_path("package:/data/app/~~x==/com.supermarsx.uberdisplay-y==/base.apk\n", "", true),
            Ok(true)
        );
        assert_eq!(parse_pm_path("", "", false), Ok(false));
        assert_eq!(parse_pm_path("\r\n", "", true), Ok(false));
        assert!(parse_pm_path("", "adb.exe: device 'X' not found\n", false).is_err());
        assert!(parse_pm_path("", "error: device unauthorized.\n", false).is_err());
    }

    #[test]
    fn reads_the_app_probe() {
        let listening = "21716\n---ud-probe---\n\
            State       Recv-Q Send-Q Local Address:Port               Peer Address:Port\n\
            Cannot open netlink socket: Permission denied\n\
            LISTEN      0      0        [::ffff:10.10.10.247]:53601                    *:*\n\
            LISTEN      0      50           *:1445                     *:*\n\
            LISTEN      0      0            [::]:40885                    [::]:*\n";
        let probe = parse_app_probe(listening);
        assert_eq!(probe.running, Some(true));
        assert_eq!(probe.listening_ports, Some(vec![53601, 1445, 40885]));
        assert_eq!(probe.listens_on(1445), Some(true));
        assert_eq!(probe.listens_on(1446), Some(false));

        // `ss` was refused and listed nothing: unknown, not "nothing listens".
        let refused = "21716\n---ud-probe---\nCannot open netlink socket: Permission denied\n\
            State       Recv-Q Send-Q Local Address:Port               Peer Address:Port\n";
        let probe = parse_app_probe(refused);
        assert_eq!(probe.running, Some(true));
        assert_eq!(probe.listens_on(1445), None);
        assert!(parse_launch("Events injected: 1\n## Network stats: elapsed time=20ms\n", "").is_ok());
        assert!(parse_launch("", "** No activities found to run, monkey aborted.\n").unwrap_err().contains("not installed"));
        assert!(parse_launch("", "").is_err());

        // The app is not running and nothing of interest listens.
        let idle = "---ud-probe---\nState Recv-Q Send-Q Local Address:Port Peer Address:Port\n";
        let probe = parse_app_probe(idle);
        assert_eq!(probe.running, Some(false));
        assert_eq!(probe.listens_on(1445), Some(false));

        // netstat's layout.
        let netstat = "1234 5678\n---ud-probe---\n\
            Active Internet connections (only servers)\n\
            Proto Recv-Q Send-Q Local Address           Foreign Address         State\n\
            tcp6       0      0 :::1445                 :::*                    LISTEN\n\
            tcp        0      0 127.0.0.1:5037          0.0.0.0:*               LISTEN\n";
        let probe = parse_app_probe(netstat);
        assert_eq!(probe.running, Some(true));
        assert_eq!(probe.listening_ports, Some(vec![1445, 5037]));

        // Neither tool ran: the ports are unknown rather than "none".
        let blind = parse_app_probe("21716\n---ud-probe---\n");
        assert_eq!(blind.running, Some(true));
        assert_eq!(blind.listens_on(1445), None);
        assert_eq!(parse_app_probe("garbage"), AppProbe::default());
    }

    fn forward(serial: &str, local_port: u16, device_port: u16) -> ForwardInfo {
        ForwardInfo {
            serial: serial.to_string(),
            local_port,
            device_port,
        }
    }

    #[test]
    fn parses_the_forward_list() {
        let output = "R52T10C0JHF tcp:53211 tcp:1445\n\
            R9TT20AAAAA tcp:53999 tcp:1500\r\n\
            R52T10C0JHF tcp:6100 localabstract:scrcpy\n\
            \n\
            nonsense\n";
        assert_eq!(
            parse_forward_list(output),
            vec![forward("R52T10C0JHF", 53211, 1445), forward("R9TT20AAAAA", 53999, 1500)]
        );
        assert!(parse_forward_list("").is_empty());
    }

    #[test]
    fn only_this_apps_leftover_forwards_are_stale() {
        let ledger = [
            forward("A", 50001, 1445),
            forward("B", 50002, 1445),
            forward("C", 50003, 1500),
            forward("A", 50001, 1445),
        ];
        let listed = [
            // Ours from the earlier run, still set up.
            forward("A", 50001, 1445),
            // Someone else's forward to the same device port.
            forward("A", 60000, 1445),
            // Same local port as a ledger entry, but it now leads elsewhere: not ours any more.
            forward("C", 50003, 8080),
            // Ours, and held again by this run.
            forward("B", 50002, 1445),
        ];
        let live = [forward("B", 50002, 1445)];
        assert_eq!(stale_forwards(&ledger, &listed, &live), vec![forward("A", 50001, 1445)]);
        assert!(stale_forwards(&[], &listed, &[]).is_empty());
        assert!(stale_forwards(&ledger, &[], &[]).is_empty());
    }

    #[test]
    fn the_ledger_follows_the_forwards_of_this_process() {
        let dir = std::env::temp_dir().join(format!("uberdisplay-ledger-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(LEDGER_FILE);
        // A ledger that names forwards adb does not have: nothing is removed, the file is reset.
        std::fs::write(&path, r#"[{"serial":"NOPE-NOT-ATTACHED","localPort":1,"devicePort":1445}]"#).unwrap();
        let removed = init_ledger(&dir);
        assert!(removed.is_empty());
        let saved: Vec<ForwardInfo> = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(saved.iter().all(|info| info.serial != "NOPE-NOT-ATTACHED"));
        if let Ok(mut guard) = LEDGER_PATH.lock() {
            *guard = None;
        }
        let _ = std::fs::remove_dir_all(dir);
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
