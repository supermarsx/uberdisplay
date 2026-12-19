//! Finds tablets on USB by itself.
//!
//! One background thread asks adb for the attached devices (`adb devices -l`) about every two
//! seconds while the host runs. The calls never overlap: the thread makes one at a time, and
//! everyone else reads what it last found. On Windows the thread is also woken by the
//! system's USB device arrival and removal notifications (`CM_Register_Notification` for the
//! USB device interface class), so a plug or unplug is seen without waiting for the next
//! round; adb needs a moment to list a new device, so the thread looks every half second for
//! a few seconds after such a notification.
//!
//! Per attached device the thread also learns, with read-only shell calls that are cached:
//! whether the UberDisplay app is installed (`pm path`, asked once, and again every ten
//! seconds while the answer is "no") and whether it is open and listening on its port (the
//! app's process and the device's listening TCP ports, asked every few seconds while the
//! device is not connected).
//!
//! When adb is not installed the thread says so and looks again less and less often (up to
//! every 30 seconds). It never installs or downloads anything.
//!
//! What it finds is handed to `devices`: `on_usb_ready` when a device becomes usable (for
//! auto-connect and for moving a session back onto the cable), `on_usb_detached` when one
//! goes away (so its forward is cleaned up and a session can fall back to Wi-Fi), and
//! `host_transport::notify_changed` whenever anything changed, which emits `devices-changed`.
//!
//! This module also holds the host's USB settings (`usb_settings.json`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::adb_bridge::{self, AdbDevice, AppProbe};
use crate::usb_transport::{self, UsbMode, UsbModeInfo};

/// How often adb is asked for the attached devices.
pub const POLL_INTERVAL: Duration = Duration::from_millis(2_000);
/// How often it is asked right after the system reported a USB plug or unplug.
const FAST_POLL_INTERVAL: Duration = Duration::from_millis(500);
/// For how long after such a report.
const FAST_POLL_WINDOW: Duration = Duration::from_secs(8);
/// How often a device that is not connected is asked whether the app is open.
const PROBE_INTERVAL: Duration = Duration::from_secs(4);
/// How often a device without the app is asked again whether it is installed now.
const INSTALL_RECHECK: Duration = Duration::from_secs(10);
/// Failed rounds in a row before the last known devices are dropped.
const FAILURES_BEFORE_CLEAR: u32 = 2;
/// Waits between looks for a missing adb.
const MISSING_BACKOFF_SECS: [u64; 4] = [5, 10, 20, 30];

pub const SETTINGS_FILE: &str = "usb_settings.json";

pub const STATUS_READY: &str = "ready";
pub const STATUS_CHECKING: &str = "checking";
pub const STATUS_UNAUTHORIZED: &str = "unauthorized";
pub const STATUS_OFFLINE: &str = "offline";
pub const STATUS_NO_PERMISSIONS: &str = "noPermissions";
pub const STATUS_NOT_READY: &str = "notReady";
pub const STATUS_APP_NOT_INSTALLED: &str = "appNotInstalled";
/// The app is installed but its process is not running.
pub const STATUS_APP_NOT_RUNNING: &str = "appNotRunning";
/// The app is open but nothing accepts connections on its port.
pub const STATUS_NOT_LISTENING: &str = "notListening";

/// What the user is told about a device that has not authorized this PC.
pub const UNAUTHORIZED_MESSAGE: &str = "Unlock the tablet and allow USB debugging for this PC.";

// ---------------------------------------------------------------------------------------------
// Host settings
// ---------------------------------------------------------------------------------------------

fn default_true() -> bool {
    true
}

/// The host's USB settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbSettings {
    /// Connect a saved device that is set to connect automatically as soon as it is plugged
    /// in and its app is open. On by default.
    #[serde(default = "default_true")]
    pub auto_connect: bool,
    /// Also save and connect tablets this host has never seen. Off by default.
    #[serde(default)]
    pub auto_connect_new: bool,
    /// The USB mode of devices that have none of their own: `auto` (the best available mode,
    /// the default), `adb`, `accessory` or `tether`.
    #[serde(default)]
    pub default_mode: UsbMode,
    /// Which version of this file wrote it (`SETTINGS_VERSION`); 0 for files from before it
    /// was written. Files before version 2 may hold `adb` as the old default rather than as a
    /// choice, so `migrate` turns that into Automatic.
    #[serde(default)]
    pub version: u32,
}

/// The current version of `usb_settings.json`.
pub const SETTINGS_VERSION: u32 = 2;

impl Default for UsbSettings {
    fn default() -> Self {
        Self {
            auto_connect: true,
            auto_connect_new: false,
            default_mode: UsbMode::Auto,
            version: SETTINGS_VERSION,
        }
    }
}

/// Brings settings read from an older file up to date. Before version 2, `adb` was the
/// default that was written whether or not it was chosen; it becomes Automatic. A file of
/// version 2 or later keeps every choice. Answers whether anything changed.
pub fn migrate(mut settings: UsbSettings) -> (UsbSettings, bool) {
    if settings.version >= SETTINGS_VERSION {
        return (settings, false);
    }
    if settings.default_mode == UsbMode::Adb {
        settings.default_mode = UsbMode::Auto;
    }
    settings.version = SETTINGS_VERSION;
    (settings, true)
}

struct SettingsState {
    settings: UsbSettings,
    path: Option<PathBuf>,
}

static SETTINGS: Mutex<Option<SettingsState>> = Mutex::new(None);

fn with_settings<T>(action: impl FnOnce(&mut SettingsState) -> T) -> T {
    let mut guard = SETTINGS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = guard.get_or_insert_with(|| SettingsState {
        settings: UsbSettings::default(),
        path: None,
    });
    action(state)
}

/// The host's USB settings. The defaults until `start` has loaded the saved ones.
pub fn settings() -> UsbSettings {
    with_settings(|state| state.settings.clone())
}

/// Saves the host's USB settings and applies them from the next plug-in on.
pub fn set_settings(mut settings: UsbSettings) -> Result<UsbSettings, String> {
    // A choice made now is explicit, whatever it is.
    settings.version = SETTINGS_VERSION;
    let path = with_settings(|state| {
        state.settings = settings.clone();
        state.path.clone()
    });
    if let Some(path) = path {
        crate::store_io::save_json(&path, &settings)?;
    }
    crate::host_transport::notify_changed();
    Ok(settings)
}

fn load_settings(dir: &Path) {
    let path = dir.join(SETTINGS_FILE);
    let saved = match crate::store_io::read_json::<UsbSettings>(&path) {
        crate::store_io::Loaded::Value(saved) => {
            let (saved, changed) = migrate(saved);
            if changed {
                // Written back so the version marker is there next time; a failure only means
                // the same migration runs again.
                let _ = crate::store_io::save_json(&path, &saved);
                crate::event_log::info(None, "usb.settings.migrated", format!("USB settings brought to version {SETTINGS_VERSION}; default USB mode: {:?}.", saved.default_mode));
            }
            Some(saved)
        }
        crate::store_io::Loaded::Missing => None,
        crate::store_io::Loaded::Recovered { reason, backup } => {
            crate::store_io::note_recovered("USB settings", &path, &reason, backup.as_deref());
            None
        }
    };
    with_settings(|state| {
        if let Some(saved) = saved {
            state.settings = saved;
        }
        state.path = Some(path);
    });
}

// ---------------------------------------------------------------------------------------------
// What is shown
// ---------------------------------------------------------------------------------------------

/// Whether adb can be used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbStatus {
    /// `starting` (no answer yet), `ok`, `missing` (adb is not installed), `error` (adb is
    /// there but the device list failed) or `off` (detection is not running).
    pub state: &'static str,
    /// What to tell the user when the state is not `ok`.
    pub message: Option<String>,
    /// The adb executable in use.
    pub path: Option<String>,
}

impl AdbStatus {
    fn new(state: &'static str) -> Self {
        Self {
            state,
            message: None,
            path: None,
        }
    }
}

/// One attached device as the views show it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbDeviceView {
    pub serial: String,
    /// `model:` of `adb devices -l`, with spaces for underscores.
    pub model: Option<String>,
    pub product: Option<String>,
    /// adb's own state: `device`, `unauthorized`, `offline`, `no permissions`, ...
    pub adb_state: String,
    /// `ready`, `checking`, `unauthorized`, `offline`, `noPermissions`, `notReady`,
    /// `appNotInstalled`, `appNotRunning` or `notListening`.
    pub status: &'static str,
    /// What the user should do, when there is something to do.
    pub message: Option<String>,
    /// The UberDisplay app is installed. `None` until checked.
    pub app_installed: Option<bool>,
    /// The app's process runs. `None` until checked or when the device cannot say.
    pub app_running: Option<bool>,
    /// The app listens on `device_port`. `None` until checked or when the device cannot say.
    pub listening: Option<bool>,
    /// The tablet port a connection goes to.
    pub device_port: u16,
    /// The registry device with this serial, when there is one.
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    /// That registry device is connected over this cable right now.
    pub connected: bool,
}

/// What `list_usb_devices` answers.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbStatus {
    pub adb: AdbStatus,
    /// How attachment is noticed: `polling+notifications`, `polling` or `off`.
    pub watching: &'static str,
    pub poll_interval_ms: u64,
    /// Every attached device, saved or not, in adb's order.
    pub devices: Vec<UsbDeviceView>,
    pub settings: UsbSettings,
    /// The USB modes and whether this build can use them.
    pub modes: Vec<UsbModeInfo>,
    /// Forwards left behind by an earlier run that were removed when this one started.
    pub stale_forwards_cleared: usize,
    /// Devices on the cable that adb does not list (USB debugging off) or that answered over
    /// USB tethering, not saved yet, with the modes that can reach them. De-duplicated by
    /// serial with `devices`.
    pub cable_only: Vec<crate::usb_cable::CableOnlyView>,
    /// Every USB tethering adapter with what was heard on it.
    pub tethers: Vec<crate::tether_beacon::TetherPeer>,
}

/// What the registry knows about an attached serial.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UsbMatch {
    pub device_id: String,
    pub name: String,
    /// The tablet port saved for the device.
    pub port: u16,
    /// The device is connected over USB right now.
    pub connected: bool,
}

/// One attached device with what the checks found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attached {
    pub device: AdbDevice,
    pub installed: Option<bool>,
    pub probe: Option<AppProbe>,
}

/// The status of an attached device and what to tell the user about it.
///
/// `listening` is about the port a connection would go to. A device that is connected is
/// ready whatever the checks last said.
pub fn classify(
    adb_state: &str,
    installed: Option<bool>,
    running: Option<bool>,
    listening: Option<bool>,
    device_port: u16,
    connected: bool,
) -> (&'static str, Option<String>) {
    match adb_state {
        "device" => {}
        "unauthorized" => return (STATUS_UNAUTHORIZED, Some(UNAUTHORIZED_MESSAGE.to_string())),
        "offline" => {
            return (
                STATUS_OFFLINE,
                Some(
                    "The tablet is attached but not answering. Unplug the cable and plug it in \
                     again, or switch USB debugging off and on."
                        .to_string(),
                ),
            )
        }
        "no permissions" => {
            return (
                STATUS_NO_PERMISSIONS,
                Some(
                    "This PC may not use the USB device. Check its USB permissions, then plug \
                     the tablet in again."
                        .to_string(),
                ),
            )
        }
        "authorizing" | "connecting" => {
            return (STATUS_NOT_READY, Some("The tablet is still connecting over USB.".to_string()))
        }
        other => {
            return (
                STATUS_NOT_READY,
                Some(format!("The tablet is not ready (adb reports: {other}).")),
            )
        }
    }
    if connected {
        return (STATUS_READY, None);
    }
    match (installed, listening) {
        (None, _) => (STATUS_CHECKING, None),
        (Some(false), _) => (
            STATUS_APP_NOT_INSTALLED,
            Some("UberDisplay is not installed on this tablet. Install the app, then open it.".to_string()),
        ),
        // The process is absent: the app is not running at all.
        (Some(true), Some(false)) if running == Some(false) => (
            STATUS_APP_NOT_RUNNING,
            Some("UberDisplay is not running on the device. Open the app on the device.".to_string()),
        ),
        // The app is open (or cannot say) and its port has no listener. The check can be
        // wrong or out of date, so connecting stays possible.
        (Some(true), Some(false)) => (
            STATUS_NOT_LISTENING,
            Some(format!(
                "UberDisplay is open on the device but is not accepting connections on port \
                 {device_port}. Open Second screen, Keyboard or Macro pad on the device."
            )),
        ),
        // Listening, or a device that cannot say: connecting will tell.
        (Some(true), _) => (STATUS_READY, None),
    }
}

/// Joins the attached devices with what the registry knows about their serials.
/// `port_override` is a tablet port the user set for a serial that is not saved yet.
pub fn build_views(
    attached: &[Attached],
    lookup: impl Fn(&str) -> Option<UsbMatch>,
    port_override: impl Fn(&str) -> Option<u16>,
) -> Vec<UsbDeviceView> {
    attached
        .iter()
        .map(|entry| {
            let known = lookup(&entry.device.serial);
            let device_port = known
                .as_ref()
                .map(|known| known.port)
                .or_else(|| port_override(&entry.device.serial))
                .filter(|port| *port != 0)
                .unwrap_or(adb_bridge::DEVICE_PORT);
            let connected = known.as_ref().is_some_and(|known| known.connected);
            let running = entry.probe.as_ref().and_then(|probe| probe.running);
            let listening = entry.probe.as_ref().and_then(|probe| probe.listens_on(device_port));
            let (status, message) = classify(
                &entry.device.state,
                entry.installed,
                running,
                listening,
                device_port,
                connected,
            );
            UsbDeviceView {
                serial: entry.device.serial.clone(),
                model: entry.device.model.clone(),
                product: entry.device.product.clone(),
                adb_state: entry.device.state.clone(),
                status,
                message,
                app_installed: entry.installed,
                app_running: running,
                listening,
                device_port,
                device_id: known.as_ref().map(|known| known.device_id.clone()),
                device_name: known.map(|known| known.name),
                connected,
            }
        })
        .collect()
}

/// What changed between two rounds.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct UsbChanges {
    /// Serials seen for the first time.
    pub attached: Vec<String>,
    /// Serials that are gone.
    pub detached: Vec<String>,
    /// Serials that are usable now and were not before (newly attached and ready at once,
    /// authorized, app opened, ...).
    pub became_ready: Vec<String>,
    /// Anything at all is different.
    pub changed: bool,
}

pub fn diff_views(before: &[UsbDeviceView], after: &[UsbDeviceView]) -> UsbChanges {
    let mut changes = UsbChanges {
        changed: before != after,
        ..UsbChanges::default()
    };
    for now in after {
        let earlier = before.iter().find(|earlier| earlier.serial == now.serial);
        if earlier.is_none() {
            changes.attached.push(now.serial.clone());
        }
        let was_ready = earlier.is_some_and(|earlier| earlier.status == STATUS_READY);
        if now.status == STATUS_READY && !was_ready {
            changes.became_ready.push(now.serial.clone());
        }
    }
    for earlier in before {
        if !after.iter().any(|now| now.serial == earlier.serial) {
            changes.detached.push(earlier.serial.clone());
        }
    }
    changes
}

// ---------------------------------------------------------------------------------------------
// The service
// ---------------------------------------------------------------------------------------------

#[derive(Clone)]
struct Seen {
    device: AdbDevice,
    installed: Option<bool>,
    installed_checked: Option<Instant>,
    probe: Option<AppProbe>,
    probe_checked: Option<Instant>,
}

impl Seen {
    fn new(device: AdbDevice) -> Self {
        Self {
            device,
            installed: None,
            installed_checked: None,
            probe: None,
            probe_checked: None,
        }
    }

    fn attached(&self) -> Attached {
        Attached {
            device: self.device.clone(),
            installed: self.installed,
            probe: self.probe.clone(),
        }
    }
}

struct State {
    adb: AdbStatus,
    /// At least one round has produced an answer.
    has_data: bool,
    seen: Vec<Seen>,
    /// What the views last showed, to tell what changed.
    shown: Vec<UsbDeviceView>,
    port_overrides: HashMap<String, u16>,
    failures: u32,
    stale_forwards_cleared: usize,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static RUNNING: AtomicBool = AtomicBool::new(false);
static NOTIFICATIONS: AtomicBool = AtomicBool::new(false);
/// The first round is over, including what it set in motion.
static FIRST_ROUND_DONE: AtomicBool = AtomicBool::new(false);

struct Wake {
    /// Someone asked for a round now.
    requested: bool,
    /// The system reported a USB plug or unplug.
    usb_event: bool,
}

static WAKE: Mutex<Wake> = Mutex::new(Wake {
    requested: false,
    usb_event: false,
});
static WAKE_SIGNAL: Condvar = Condvar::new();

fn state() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with_state<T>(action: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = state();
    let state = guard.get_or_insert_with(|| State {
        adb: AdbStatus::new("off"),
        has_data: false,
        seen: Vec::new(),
        shown: Vec::new(),
        port_overrides: HashMap::new(),
        failures: 0,
        stale_forwards_cleared: 0,
    });
    action(state)
}

fn wake(usb_event: bool) {
    if let Ok(mut wake) = WAKE.lock() {
        wake.requested = true;
        wake.usb_event |= usb_event;
    }
    WAKE_SIGNAL.notify_all();
}

/// Starts watching for USB devices. Loads the USB settings from `data_dir` and keeps the
/// forward ledger there. Does nothing when already started. Returns at once; the first look
/// happens on the background thread.
pub fn start(data_dir: &Path) {
    load_settings(data_dir);
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    with_state(|state| state.adb = AdbStatus::new("starting"));
    NOTIFICATIONS.store(notifications::register(), Ordering::SeqCst);
    // Devices on USB tethering are found by their announcement, without adb.
    crate::tether_beacon::start();
    let data_dir = data_dir.to_path_buf();
    let spawned = thread::Builder::new()
        .name("usb-discovery".to_string())
        .spawn(move || run(&data_dir));
    if spawned.is_err() {
        RUNNING.store(false, Ordering::SeqCst);
        with_state(|state| state.adb = AdbStatus::new("off"));
        FIRST_ROUND_DONE.store(true, Ordering::SeqCst);
    }
}

/// Whether the background thread runs (it does not in the command line tools and in tests).
pub fn is_running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

/// Asks for a round now instead of at the next tick. Returns at once.
pub fn refresh_now() {
    wake(false);
}

/// Waits until the first round is over, or `timeout`. Returns whether it is. True at once
/// when detection is not running.
pub fn wait_first_round(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while is_running() && !FIRST_ROUND_DONE.load(Ordering::SeqCst) {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(25));
    }
    true
}

fn run(data_dir: &Path) {
    // Forwards an earlier run left behind (a crash, a killed process) are cleared first.
    let cleared = adb_bridge::init_ledger(data_dir).len();
    with_state(|state| state.stale_forwards_cleared = cleared);

    let mut fast_until: Option<Instant> = None;
    let mut missing_rounds = 0usize;
    loop {
        let adb_state = round();
        FIRST_ROUND_DONE.store(true, Ordering::SeqCst);

        let now = Instant::now();
        let pause = if adb_state == "missing" {
            let index = missing_rounds.min(MISSING_BACKOFF_SECS.len() - 1);
            missing_rounds += 1;
            Duration::from_secs(MISSING_BACKOFF_SECS[index])
        } else {
            missing_rounds = 0;
            if fast_until.is_some_and(|until| now < until) {
                FAST_POLL_INTERVAL
            } else {
                POLL_INTERVAL
            }
        };

        let mut wake = WAKE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !wake.requested {
            wake = WAKE_SIGNAL
                .wait_timeout_while(wake, pause, |wake| !wake.requested)
                .map(|(wake, _)| wake)
                .unwrap_or_else(|poisoned| poisoned.into_inner().0);
        }
        if wake.usb_event {
            fast_until = Some(Instant::now() + FAST_POLL_WINDOW);
        }
        let woken_by_usb = wake.usb_event;
        wake.requested = false;
        wake.usb_event = false;
        drop(wake);
        if woken_by_usb {
            // Windows reports the plug before adb has the device; a breath avoids an empty look.
            thread::sleep(Duration::from_millis(150));
        }
    }
}

/// One look at the attached devices and at what their apps are doing. Returns the adb state.
fn round() -> &'static str {
    let adb = match adb_bridge::find_adb() {
        Ok(adb) => adb,
        Err(message) => {
            finish_round(
                AdbStatus {
                    state: "missing",
                    message: Some(format!(
                        "{message} Tablets on USB cannot be detected until adb is installed."
                    )),
                    path: None,
                },
                Some(Vec::new()),
            );
            return "missing";
        }
    };
    let path = Some(adb.display().to_string());
    let devices = match adb_bridge::poll_devices(&adb) {
        Ok(devices) => devices,
        Err(message) => {
            // One failed look is not an unplug: keep what was known for a round or two.
            let clear = with_state(|state| {
                state.failures += 1;
                state.failures >= FAILURES_BEFORE_CLEAR
            });
            finish_round(
                AdbStatus {
                    state: "error",
                    message: Some(message),
                    path,
                },
                clear.then(Vec::new),
            );
            return "error";
        }
    };

    // Carry what is already known about the devices that are still there.
    let mut seen: Vec<Seen> = with_state(|state| {
        state.failures = 0;
        // The earlier list stays in place while this round runs, so the views never go empty.
        let mut earlier = state.seen.clone();
        devices
            .into_iter()
            .map(|device| {
                match earlier.iter().position(|known| known.device.serial == device.serial) {
                    Some(index) if earlier[index].device.state == device.state => {
                        let mut known = earlier.swap_remove(index);
                        known.device = device;
                        known
                    }
                    _ => Seen::new(device),
                }
            })
            .collect()
    });

    let now = Instant::now();
    for entry in seen.iter_mut().filter(|entry| entry.device.is_ready()) {
        let serial = entry.device.serial.clone();
        let install_due = match (entry.installed, entry.installed_checked) {
            (None, _) => true,
            (Some(false), Some(checked)) => now.duration_since(checked) >= INSTALL_RECHECK,
            _ => false,
        };
        if install_due {
            if let Ok(installed) = adb_bridge::app_installed(&adb, &serial, adb_bridge::APP_PACKAGE) {
                entry.installed = Some(installed);
            }
            entry.installed_checked = Some(now);
        }
        if entry.installed != Some(true) {
            entry.probe = None;
            continue;
        }
        // A connected device is not asked: the link itself says the app is there.
        let connected = crate::devices::usb_match(&serial).is_some_and(|known| known.connected);
        let probe_due = entry
            .probe_checked
            .map_or(true, |checked| now.duration_since(checked) >= PROBE_INTERVAL);
        if !connected && probe_due {
            entry.probe = adb_bridge::app_probe(&adb, &serial, adb_bridge::APP_PACKAGE).ok();
            entry.probe_checked = Some(now);
        }
    }

    finish_round(
        AdbStatus {
            state: "ok",
            message: None,
            path,
        },
        Some(seen),
    );
    "ok"
}

/// Stores the outcome of a round and passes on what changed. `seen` is `None` when the round
/// failed and the earlier devices are kept.
fn finish_round(adb: AdbStatus, seen: Option<Vec<Seen>>) {
    let (attached, overrides, before, adb_changed) = with_state(|state| {
        let adb_changed = state.adb != adb;
        state.adb = adb;
        state.has_data = true;
        if let Some(seen) = seen {
            state.seen = seen;
        }
        // An override belongs to a device that is plugged in.
        let present: Vec<String> = state.seen.iter().map(|entry| entry.device.serial.clone()).collect();
        state.port_overrides.retain(|serial, _| present.contains(serial));
        (
            state.seen.iter().map(Seen::attached).collect::<Vec<_>>(),
            state.port_overrides.clone(),
            state.shown.clone(),
            adb_changed,
        )
    });
    // The registry is read without holding this module's lock.
    let after = build_views(&attached, crate::devices::usb_match, |serial| overrides.get(serial).copied());
    let changes = diff_views(&before, &after);
    with_state(|state| state.shown = after);

    for serial in &changes.detached {
        crate::devices::on_usb_detached(serial);
    }
    for serial in &changes.became_ready {
        crate::devices::on_usb_ready(serial);
    }
    if changes.changed || adb_changed {
        crate::host_transport::notify_changed();
    }
}

// ---------------------------------------------------------------------------------------------
// Reading what was found
// ---------------------------------------------------------------------------------------------

/// Every attached device as the views show it, from the last round. Never blocks on adb.
pub fn views() -> Vec<UsbDeviceView> {
    let (attached, overrides) = with_state(|state| {
        (
            state.seen.iter().map(Seen::attached).collect::<Vec<_>>(),
            state.port_overrides.clone(),
        )
    });
    build_views(&attached, crate::devices::usb_match, |serial| overrides.get(serial).copied())
}

/// What `list_usb_devices` answers. Never blocks on adb.
pub fn status() -> UsbStatus {
    let (adb, cleared) = with_state(|state| (state.adb.clone(), state.stale_forwards_cleared));
    UsbStatus {
        adb,
        watching: if !is_running() {
            "off"
        } else if NOTIFICATIONS.load(Ordering::SeqCst) {
            "polling+notifications"
        } else {
            "polling"
        },
        poll_interval_ms: POLL_INTERVAL.as_millis() as u64,
        devices: views(),
        settings: settings(),
        modes: usb_transport::modes(),
        stale_forwards_cleared: cleared,
        cable_only: cable_only(),
        tethers: crate::tether_beacon::peers(),
    }
}

/// `UsbStatus::cable_only` from the last look at the bus and what was heard over tethering.
fn cable_only() -> Vec<crate::usb_cable::CableOnlyView> {
    let Some(facts) = crate::usb_cable::facts_cached() else {
        return Vec::new();
    };
    let adb_serials: Vec<String> = with_state(|state| state.seen.iter().map(|entry| entry.device.serial.clone()).collect());
    let saved = |serial: Option<&str>, uid: Option<&str>| {
        crate::device_store::with(|registry| {
            serial.is_some_and(|serial| registry.find_by_serial(serial).is_some())
                || uid.is_some_and(|uid| registry.find_by_uid(uid).is_some())
        })
    };
    crate::usb_cable::cable_only_views(&facts, &crate::usb_cable::tether_heard(), &adb_serials, saved)
}

/// Whether the device with that serial is attached and usable by adb (`None` serial: any
/// device). `None` when that is not known: detection is not running, has no answer yet, or
/// adb is missing or failing.
pub fn attachment(serial: Option<&str>) -> Option<bool> {
    if !is_running() {
        return None;
    }
    with_state(|state| {
        if !state.has_data || state.adb.state != "ok" {
            return None;
        }
        Some(state.seen.iter().any(|entry| {
            entry.device.is_ready() && serial.map_or(true, |serial| serial == entry.device.serial)
        }))
    })
}

/// The attached device with that serial, as last seen.
pub fn attached_device(serial: &str) -> Option<AdbDevice> {
    with_state(|state| {
        state
            .seen
            .iter()
            .find(|entry| entry.device.serial == serial)
            .map(|entry| entry.device.clone())
    })
}

/// The tablet port the user set for an attached serial that is not saved yet.
pub fn port_override(serial: &str) -> Option<u16> {
    with_state(|state| state.port_overrides.get(serial).copied())
}

/// Sets the tablet port used for an attached device that is not saved yet: the port its
/// "listening" check looks at and the port a first connect goes to. `None` or 0 goes back to
/// the default. Saved devices keep their port in the registry instead.
pub fn set_port_override(serial: &str, port: Option<u16>) {
    with_state(|state| match port.filter(|port| *port != 0) {
        Some(port) => {
            state.port_overrides.insert(serial.to_string(), port);
        }
        None => {
            state.port_overrides.remove(serial);
        }
    });
    crate::host_transport::notify_changed();
}

// ---------------------------------------------------------------------------------------------
// Plug and unplug notifications
// ---------------------------------------------------------------------------------------------

#[cfg(windows)]
mod notifications {
    use std::ffi::c_void;

    use windows::core::GUID;
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Register_Notification, CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL,
        CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER,
        CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CR_SUCCESS, HCMNOTIFICATION,
    };

    /// `GUID_DEVINTERFACE_USB_DEVICE`: every USB device, whatever its driver.
    const USB_DEVICE_INTERFACE: GUID = GUID::from_u128(0xa5dcbf10_6530_11d2_901f_00c04fb951ed);

    /// Runs on a system thread pool thread; it only wakes the discovery thread.
    unsafe extern "system" fn on_notification(
        _notify: HCMNOTIFICATION,
        _context: *const c_void,
        action: CM_NOTIFY_ACTION,
        _data: *const CM_NOTIFY_EVENT_DATA,
        _size: u32,
    ) -> u32 {
        if action == CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL
            || action == CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL
        {
            super::wake(true);
        }
        0
    }

    /// Asks Windows to report USB device arrivals and removals for the life of the process.
    /// Returns whether that worked; polling goes on either way.
    pub fn register() -> bool {
        let mut filter = CM_NOTIFY_FILTER::default();
        filter.cbSize = std::mem::size_of::<CM_NOTIFY_FILTER>() as u32;
        filter.FilterType = CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE;
        filter.u.DeviceInterface.ClassGuid = USB_DEVICE_INTERFACE;
        let mut handle = HCMNOTIFICATION::default();
        // The registration is never undone: it lives as long as the host does.
        let result = unsafe { CM_Register_Notification(&filter, None, Some(on_notification), &mut handle) };
        result == CR_SUCCESS
    }
}

#[cfg(not(windows))]
mod notifications {
    pub fn register() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(serial: &str, state: &str) -> AdbDevice {
        AdbDevice {
            serial: serial.to_string(),
            state: state.to_string(),
            model: Some("SM X906B".to_string()),
            product: Some("gts8uxeea".to_string()),
            device: None,
        }
    }

    fn attached(serial: &str, state: &str, installed: Option<bool>, probe: Option<AppProbe>) -> Attached {
        Attached {
            device: device(serial, state),
            installed,
            probe,
        }
    }

    fn probe(running: bool, ports: &[u16]) -> Option<AppProbe> {
        Some(AppProbe {
            running: Some(running),
            listening_ports: Some(ports.to_vec()),
        })
    }

    #[test]
    fn unauthorized_devices_get_the_plain_instruction() {
        let (status, message) = classify("unauthorized", None, None, None, 1445, false);
        assert_eq!(status, STATUS_UNAUTHORIZED);
        assert_eq!(message.as_deref(), Some("Unlock the tablet and allow USB debugging for this PC."));
    }

    #[test]
    fn every_adb_state_has_a_status() {
        assert_eq!(classify("offline", None, None, None, 1445, false).0, STATUS_OFFLINE);
        assert_eq!(classify("no permissions", None, None, None, 1445, false).0, STATUS_NO_PERMISSIONS);
        assert_eq!(classify("authorizing", None, None, None, 1445, false).0, STATUS_NOT_READY);
        let (status, message) = classify("recovery", Some(true), Some(true), Some(true), 1445, false);
        assert_eq!(status, STATUS_NOT_READY);
        assert!(message.unwrap().contains("recovery"));
        // A state adb is unhappy with wins over a link that is still winding down.
        assert_eq!(classify("offline", Some(true), None, None, 1445, true).0, STATUS_OFFLINE);
    }

    #[test]
    fn a_ready_device_is_classified_by_what_its_app_does() {
        assert_eq!(classify("device", None, None, None, 1445, false), (STATUS_CHECKING, None));
        let (status, message) = classify("device", Some(false), None, None, 1445, false);
        assert_eq!(status, STATUS_APP_NOT_INSTALLED);
        assert!(message.unwrap().contains("not installed"));

        let (status, message) = classify("device", Some(true), Some(false), Some(false), 1445, false);
        assert_eq!(status, STATUS_APP_NOT_RUNNING);
        assert!(message.unwrap().contains("not running"));
        // The app is open on its Home screen: it runs, but nothing listens yet.
        let (status, message) = classify("device", Some(true), Some(true), Some(false), 1500, false);
        assert_eq!(status, STATUS_NOT_LISTENING);
        let message = message.unwrap();
        assert!(message.contains("is open on the device") && message.contains("port 1500"), "{message}");
        // Whether the process runs is unknown: still "not listening", never "not running".
        assert_eq!(classify("device", Some(true), None, Some(false), 1445, false).0, STATUS_NOT_LISTENING);
        // The port list could not be read: unknown, so the device counts as ready to try.
        assert_eq!(classify("device", Some(true), Some(true), None, 1445, false), (STATUS_READY, None));

        assert_eq!(classify("device", Some(true), Some(true), Some(true), 1445, false), (STATUS_READY, None));
        // A device that cannot say what listens is tried rather than held back.
        assert_eq!(classify("device", Some(true), None, None, 1445, false), (STATUS_READY, None));
        // Connected: ready whatever the last check said.
        assert_eq!(classify("device", Some(true), Some(true), Some(false), 1445, true), (STATUS_READY, None));
        assert_eq!(classify("device", None, None, None, 1445, true), (STATUS_READY, None));
    }

    #[test]
    fn attached_devices_are_matched_to_the_registry_by_serial() {
        let found = [
            attached("SAVED", "device", Some(true), probe(true, &[1500])),
            attached("NEW", "device", Some(true), probe(true, &[1445])),
            attached("LOCKED", "unauthorized", None, None),
            attached("MOVED", "device", Some(true), probe(true, &[1445])),
        ];
        let lookup = |serial: &str| {
            (serial == "SAVED").then(|| UsbMatch {
                device_id: "dev-1".to_string(),
                name: "Studio".to_string(),
                port: 1500,
                connected: false,
            })
        };
        let overrides = |serial: &str| (serial == "MOVED").then_some(2000u16);
        let views = build_views(&found, lookup, overrides);
        assert_eq!(views.len(), 4);

        // The saved device is checked on the port the registry holds for it.
        assert_eq!(views[0].device_id.as_deref(), Some("dev-1"));
        assert_eq!(views[0].device_name.as_deref(), Some("Studio"));
        assert_eq!(views[0].device_port, 1500);
        assert_eq!(views[0].listening, Some(true));
        assert_eq!(views[0].status, STATUS_READY);

        // An unknown device uses the default port.
        assert_eq!(views[1].device_id, None);
        assert_eq!(views[1].device_port, 1445);
        assert_eq!(views[1].status, STATUS_READY);
        assert_eq!(views[1].model.as_deref(), Some("SM X906B"));

        assert_eq!(views[2].status, STATUS_UNAUTHORIZED);
        assert_eq!(views[2].adb_state, "unauthorized");
        assert_eq!(views[2].app_installed, None);

        // The port the user set for an unsaved device is the one that is checked.
        assert_eq!(views[3].device_port, 2000);
        assert_eq!(views[3].listening, Some(false));
        assert_eq!(views[3].status, STATUS_NOT_LISTENING);
    }

    #[test]
    fn a_connected_device_stays_ready_without_being_asked() {
        let found = [attached("SAVED", "device", Some(true), probe(true, &[]))];
        let lookup = |_: &str| {
            Some(UsbMatch {
                device_id: "dev-1".to_string(),
                name: "Studio".to_string(),
                port: 1445,
                connected: true,
            })
        };
        let views = build_views(&found, lookup, |_| None);
        assert!(views[0].connected);
        assert_eq!(views[0].status, STATUS_READY);
    }

    #[test]
    fn changes_between_rounds_are_told_apart() {
        let none = |_: &str| None;
        let no_port = |_: &str| None;
        let empty: Vec<UsbDeviceView> = Vec::new();

        // Plugged in, app not open yet.
        let first = build_views(&[attached("A", "device", Some(true), probe(false, &[]))], none, no_port);
        let changes = diff_views(&empty, &first);
        assert_eq!(changes.attached, ["A"]);
        assert!(changes.became_ready.is_empty() && changes.detached.is_empty());
        assert!(changes.changed);

        // Nothing new: no event.
        assert_eq!(diff_views(&first, &first), UsbChanges::default());

        // The app opens: ready, but not "attached" again.
        let second = build_views(&[attached("A", "device", Some(true), probe(true, &[1445]))], none, no_port);
        let changes = diff_views(&first, &second);
        assert!(changes.attached.is_empty());
        assert_eq!(changes.became_ready, ["A"]);
        assert!(changes.changed);

        // A second tablet arrives ready; the first one stays as it is.
        let third = build_views(
            &[
                attached("A", "device", Some(true), probe(true, &[1445])),
                attached("B", "device", Some(true), probe(true, &[1445])),
            ],
            none,
            no_port,
        );
        let changes = diff_views(&second, &third);
        assert_eq!(changes.attached, ["B"]);
        assert_eq!(changes.became_ready, ["B"]);

        // The first one is unplugged.
        let fourth = build_views(&[attached("B", "device", Some(true), probe(true, &[1445]))], none, no_port);
        let changes = diff_views(&third, &fourth);
        assert_eq!(changes.detached, ["A"]);
        assert!(changes.attached.is_empty() && changes.became_ready.is_empty());
        assert!(changes.changed);

        // Authorizing an unauthorized device makes it ready once its app is known to listen.
        let locked = build_views(&[attached("C", "unauthorized", None, None)], none, no_port);
        let unlocked = build_views(&[attached("C", "device", None, None)], none, no_port);
        let changes = diff_views(&locked, &unlocked);
        assert!(changes.changed && changes.became_ready.is_empty());
    }

    #[test]
    fn settings_default_to_known_devices_only() {
        let defaults = UsbSettings::default();
        assert!(defaults.auto_connect);
        assert!(!defaults.auto_connect_new);
        assert_eq!(defaults.default_mode, UsbMode::Auto);
        // Older or partial files load with the defaults for what they lack.
        let partial: UsbSettings = serde_json::from_str(r#"{"defaultMode":"accessory"}"#).unwrap();
        assert!(partial.auto_connect && !partial.auto_connect_new);
        assert_eq!(partial.default_mode, UsbMode::Accessory);
        let json = serde_json::to_value(&defaults).unwrap();
        assert_eq!(json["autoConnect"], true);
        assert_eq!(json["autoConnectNew"], false);
        assert_eq!(json["defaultMode"], "auto");
        // A file that names a mode keeps it as read.
        let explicit: UsbSettings = serde_json::from_str(r#"{"defaultMode":"adb"}"#).unwrap();
        assert_eq!(explicit.default_mode, UsbMode::Adb);
        assert_eq!(json["version"], SETTINGS_VERSION);
    }

    #[test]
    fn an_old_adb_default_becomes_automatic_but_a_chosen_one_stays() {
        // Before the version marker `adb` was written as the default, chosen or not.
        let old: UsbSettings = serde_json::from_str(r#"{"autoConnect":true,"defaultMode":"adb"}"#).unwrap();
        assert_eq!(old.version, 0);
        let (migrated, changed) = migrate(old);
        assert!(changed);
        assert_eq!(migrated.default_mode, UsbMode::Auto);
        assert_eq!(migrated.version, SETTINGS_VERSION);
        // Another old choice is kept; only the version is added.
        let (accessory, changed) = migrate(serde_json::from_str(r#"{"defaultMode":"accessory"}"#).unwrap());
        assert!(changed && accessory.default_mode == UsbMode::Accessory);
        // A file written with the marker keeps adb: it was chosen.
        let chosen: UsbSettings = serde_json::from_str(r#"{"defaultMode":"adb","version":2}"#).unwrap();
        let (kept, changed) = migrate(chosen);
        assert!(!changed);
        assert_eq!(kept.default_mode, UsbMode::Adb);
    }

    #[test]
    fn nothing_is_known_while_detection_is_not_running() {
        assert!(!is_running());
        assert_eq!(attachment(Some("ANY")), None);
        assert_eq!(attachment(None), None);
        assert!(wait_first_round(Duration::from_millis(1)));
        assert_eq!(status().watching, "off");
    }
}
