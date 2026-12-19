//! The ways a tablet is reached over a USB cable.
//!
//! The connection manager (`host_transport`) speaks the session protocol over a TCP socket. A
//! USB transport's whole job is to give it one: [`UsbTransport::open`] sets up whatever the
//! cable needs and returns a loopback address that leads to the tablet's listening port. The
//! manager then dials that address exactly as it dials a tablet on Wi-Fi, and calls
//! [`UsbTransport::close`] when the device is disconnected, forgotten or unplugged.
//!
//! The mode is chosen per device (with a host default). [`UsbMode::Auto`], the default, picks
//! at connect time the best mode whose transport reports itself available, in the order
//! accessory, tethering, debugging bridge, and falls through to the next when one fails (see
//! [`plan_auto`] and [`connect_auto`]). The concrete modes:
//!
//! - [`UsbMode::Adb`], "USB debugging bridge": `adb forward` from a free local port to the
//!   tablet's port. Implemented by [`AdbForwardTransport`] on top of `adb_bridge`. Needs USB
//!   debugging on the tablet and adb on this PC.
//! - [`UsbMode::Accessory`], "Direct USB accessory": Android Open Accessory, without USB
//!   debugging. [`AccessoryTransport`] switches the tablet to accessory mode, pumps the two
//!   bulk endpoints to and from a loopback listener, and returns that listener's address from
//!   `open` (the work is in `usb_cable`, on top of the `usb_accessory` crate).
//! - [`UsbMode::Tether`], "USB tethering": a USB-backed network adapter whose gateway is the
//!   device, dialed as plain TCP. Available while such an adapter is up.
//!
//! Each transport reports per device whether it can be used right now and why not
//! ([`UsbTransport::availability`]); the automatic mode goes by those reports alone.

use std::net::SocketAddr;

use serde::{Deserialize, Serialize};

use crate::adb_bridge;

/// `ConnectionSnapshot::reason_code` (and `UsbRouteError::code`) of a USB mode this build
/// cannot use. Final: the host does not retry it.
pub const REASON_MODE_UNAVAILABLE: &str = "usbModeUnavailable";
/// `UsbRouteError::code` of everything else: no adb, no device, an unauthorized device, ...
pub const REASON_UNREACHABLE: &str = "unreachable";

/// How a tablet is reached over the cable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UsbMode {
    /// The best mode that is available when the device is dialed.
    #[default]
    Auto,
    /// `adb forward`: needs USB debugging on the tablet.
    Adb,
    /// Android Open Accessory: needs a way to switch the tablet and, on Windows, a WinUSB
    /// driver on its accessory interface.
    Accessory,
    /// USB tethering: the device is the gateway of a USB network adapter.
    Tether,
}

impl UsbMode {
    /// The concrete modes, each carried by a transport. `Auto` is not one of them.
    pub const ALL: [UsbMode; 3] = [UsbMode::Adb, UsbMode::Accessory, UsbMode::Tether];

    /// The order `Auto` prefers the concrete modes in, best first.
    pub const AUTO_ORDER: [UsbMode; 3] = [UsbMode::Accessory, UsbMode::Tether, UsbMode::Adb];

    /// The name used in the registry, the commands and the views: `auto`, `adb`, `accessory`
    /// or `tether`.
    pub fn as_str(self) -> &'static str {
        match self {
            UsbMode::Auto => "auto",
            UsbMode::Adb => "adb",
            UsbMode::Accessory => "accessory",
            UsbMode::Tether => "tether",
        }
    }

    /// Reads a mode name. Unknown names are `None`, so a caller can keep its default.
    pub fn parse(name: &str) -> Option<UsbMode> {
        match name.trim().to_ascii_lowercase().as_str() {
            "auto" | "automatic" => Some(UsbMode::Auto),
            "adb" | "debug" | "debugging" => Some(UsbMode::Adb),
            "tether" | "tethering" => Some(UsbMode::Tether),
            "accessory" | "aoa" | "aoap" => Some(UsbMode::Accessory),
            _ => None,
        }
    }

    /// What the user sees.
    pub fn label(self) -> &'static str {
        match self {
            UsbMode::Auto => "Automatic",
            UsbMode::Adb => "USB debugging bridge",
            UsbMode::Accessory => "Direct USB accessory",
            UsbMode::Tether => "USB tethering",
        }
    }
}

/// A working path to one tablet over the cable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbRoute {
    pub mode: UsbMode,
    /// The device the route leads to (its adb serial, or its USB serial for an accessory).
    pub serial: String,
    /// Where the connection manager dials: a loopback address that leads to the tablet.
    pub local_addr: SocketAddr,
    /// The port the tablet's app listens on.
    pub device_port: u16,
}

/// Why a route could not be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbRouteError {
    /// A sentence for the user.
    pub message: String,
    /// `REASON_MODE_UNAVAILABLE` or `REASON_UNREACHABLE`.
    pub code: &'static str,
    /// Trying again cannot help (the mode does not exist in this build).
    pub fatal: bool,
}

impl UsbRouteError {
    fn unreachable(message: String) -> Self {
        Self {
            message,
            code: REASON_UNREACHABLE,
            fatal: false,
        }
    }
}

/// Whether a mode can be used in this build, for the views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbModeInfo {
    /// `adb` or `accessory`.
    pub mode: UsbMode,
    pub label: &'static str,
    pub available: bool,
    /// What the mode needs, or why it is not available.
    pub note: String,
}

/// Whether a mode can be used for one device right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeAvailability {
    pub available: bool,
    /// How it would work (which switcher, which adapter), or exactly what is missing.
    pub note: String,
}

/// One way of reaching tablets over USB. Implementations keep their own per-owner state; the
/// owner key is the device's registry id, so several tablets can be connected at once.
pub trait UsbTransport: Send + Sync {
    fn mode(&self) -> UsbMode;

    /// Whether the mode can be used on this host right now for any attached device, with the
    /// sentence the views show.
    fn info(&self) -> UsbModeInfo;

    /// Whether the mode can be used right now for the device with that serial (`None`: the
    /// only attached one). Read-only and quick: it answers from the last look at the bus.
    fn availability(&self, _serial: Option<&str>) -> ModeAvailability {
        let info = self.info();
        ModeAvailability { available: info.available, note: info.note }
    }

    /// Makes a route for `owner` to the tablet with that serial (`None`: the only attached
    /// one) and its `device_port`. A route the owner already holds to the same tablet and
    /// port is put back in working order and reused; any other route of the owner is closed
    /// first. Blocking; called from the dialing thread, never from the UI thread.
    fn open(&self, owner: &str, serial: Option<&str>, device_port: u16) -> Result<UsbRoute, UsbRouteError>;

    /// The route `owner` holds, if any.
    fn route_of(&self, owner: &str) -> Option<UsbRoute>;

    /// Tears down what `owner` holds. Returns whether there was something.
    fn close(&self, owner: &str) -> bool;
}

// ---------------------------------------------------------------------------------------------
// adb forward
// ---------------------------------------------------------------------------------------------

/// The "USB debugging bridge": one `adb forward` per owner (see `adb_bridge`).
pub struct AdbForwardTransport;

fn route_of_forward(forward: adb_bridge::ForwardInfo) -> UsbRoute {
    UsbRoute {
        mode: UsbMode::Adb,
        serial: forward.serial,
        local_addr: SocketAddr::from(([127, 0, 0, 1], forward.local_port)),
        device_port: forward.device_port,
    }
}

impl UsbTransport for AdbForwardTransport {
    fn mode(&self) -> UsbMode {
        UsbMode::Adb
    }

    fn info(&self) -> UsbModeInfo {
        UsbModeInfo {
            mode: UsbMode::Adb,
            label: UsbMode::Adb.label(),
            available: true,
            note: "Needs USB debugging switched on on the tablet, and adb (Android SDK Platform-Tools) on this PC.".to_string(),
        }
    }

    fn open(&self, owner: &str, serial: Option<&str>, device_port: u16) -> Result<UsbRoute, UsbRouteError> {
        // adb drops a device's forwards when it goes away; put an existing one back on the
        // same local port, or make a new one.
        let existing = adb_bridge::forward_of(owner).filter(|forward| {
            serial.map_or(true, |serial| serial == forward.serial) && forward.device_port == device_port
        });
        let forward = match existing {
            Some(forward) if adb_bridge::refresh_forward_for(owner).is_ok() => forward,
            _ => adb_bridge::open_forward_for(owner, serial, device_port)
                .map_err(UsbRouteError::unreachable)?,
        };
        Ok(route_of_forward(forward))
    }

    fn route_of(&self, owner: &str) -> Option<UsbRoute> {
        adb_bridge::forward_of(owner).map(route_of_forward)
    }

    fn close(&self, owner: &str) -> bool {
        adb_bridge::close_forward_for(owner)
    }
}

// ---------------------------------------------------------------------------------------------
// Android Open Accessory
// ---------------------------------------------------------------------------------------------

/// "Direct USB accessory": see `usb_cable::open_accessory`.
pub struct AccessoryTransport;

impl UsbTransport for AccessoryTransport {
    fn mode(&self) -> UsbMode {
        UsbMode::Accessory
    }

    fn info(&self) -> UsbModeInfo {
        let overall = crate::usb_cable::accessory_overview();
        UsbModeInfo {
            mode: UsbMode::Accessory,
            label: UsbMode::Accessory.label(),
            available: overall.available,
            note: overall.note,
        }
    }

    fn availability(&self, serial: Option<&str>) -> ModeAvailability {
        crate::usb_cable::accessory_availability_for(serial)
    }

    fn open(&self, owner: &str, serial: Option<&str>, device_port: u16) -> Result<UsbRoute, UsbRouteError> {
        crate::usb_cable::open_accessory(owner, serial, device_port)
    }

    fn route_of(&self, owner: &str) -> Option<UsbRoute> {
        crate::usb_cable::accessory_route_of(owner)
    }

    fn close(&self, owner: &str) -> bool {
        crate::usb_cable::close_accessory(owner)
    }
}

// ---------------------------------------------------------------------------------------------
// USB tethering
// ---------------------------------------------------------------------------------------------

/// "USB tethering": the device's address on its USB network adapter, dialed as plain TCP. See
/// `usb_cable::open_tether`.
pub struct TetherTransport;

impl UsbTransport for TetherTransport {
    fn mode(&self) -> UsbMode {
        UsbMode::Tether
    }

    fn info(&self) -> UsbModeInfo {
        let overall = self.availability(None);
        UsbModeInfo {
            mode: UsbMode::Tether,
            label: UsbMode::Tether.label(),
            // Several adapters are still "available": each device finds its own.
            available: overall.available || overall.note.starts_with("Several"),
            note: overall.note,
        }
    }

    fn availability(&self, serial: Option<&str>) -> ModeAvailability {
        crate::usb_cable::tether_availability_for(serial, adb_bridge::DEVICE_PORT)
    }

    fn open(&self, owner: &str, serial: Option<&str>, device_port: u16) -> Result<UsbRoute, UsbRouteError> {
        crate::usb_cable::open_tether(owner, serial, device_port)
    }

    fn route_of(&self, owner: &str) -> Option<UsbRoute> {
        crate::usb_cable::tether_route_of(owner)
    }

    fn close(&self, owner: &str) -> bool {
        crate::usb_cable::close_tether(owner)
    }
}

// ---------------------------------------------------------------------------------------------
// Lookup
// ---------------------------------------------------------------------------------------------

static ADB_FORWARD: AdbForwardTransport = AdbForwardTransport;
static ACCESSORY: AccessoryTransport = AccessoryTransport;
static TETHER: TetherTransport = TetherTransport;

/// The transport that carries a mode. For `Auto`: the transport of the mode it resolves to
/// right now when no device is named (see [`resolve`]).
pub fn transport_for(mode: UsbMode) -> &'static dyn UsbTransport {
    match mode {
        UsbMode::Auto => transport_for(resolve(UsbMode::Auto, None)),
        UsbMode::Adb => &ADB_FORWARD,
        UsbMode::Accessory => &ACCESSORY,
        UsbMode::Tether => &TETHER,
    }
}

// ---------------------------------------------------------------------------------------------
// Automatic mode
// ---------------------------------------------------------------------------------------------

/// What `Auto` does with the modes as their transports report them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoPlan {
    /// The available modes, in the order they are tried.
    pub candidates: Vec<UsbMode>,
    /// The modes that are passed over, with why (the transport's own note).
    pub skipped: Vec<(UsbMode, String)>,
}

impl AutoPlan {
    /// "Direct USB accessory is not available (...)" for each mode passed over; empty when
    /// there is none.
    pub fn skipped_text(&self) -> String {
        self.skipped
            .iter()
            .map(|(mode, note)| format!("{} is not available ({})", mode.label(), note.trim_end_matches('.')))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// Sorts the reported modes into the ones `Auto` tries, best first (accessory, tethering,
/// debugging bridge), and the ones it skips because their transport is not available. Only
/// each transport's own report decides: a transport that starts reporting `available` is
/// used without a change here.
pub fn plan_auto(infos: &[UsbModeInfo]) -> AutoPlan {
    let mut plan = AutoPlan { candidates: Vec::new(), skipped: Vec::new() };
    for mode in UsbMode::AUTO_ORDER {
        match infos.iter().find(|info| info.mode == mode) {
            Some(info) if info.available => plan.candidates.push(mode),
            Some(info) => plan.skipped.push((mode, info.note.clone())),
            None => plan.skipped.push((mode, "not part of this build".to_string())),
        }
    }
    plan
}

/// The plan for the device with that serial (`None`: the only attached one), from what each
/// transport reports for it right now.
pub fn auto_plan(serial: Option<&str>) -> AutoPlan {
    let infos: Vec<UsbModeInfo> = UsbMode::ALL
        .iter()
        .map(|mode| {
            let report = transport_for(*mode).availability(serial);
            UsbModeInfo { mode: *mode, label: mode.label(), available: report.available, note: report.note }
        })
        .collect();
    plan_auto(&infos)
}

/// The concrete mode a setting means right now for that device: itself, or for `Auto` the
/// best available mode (the debugging bridge when nothing reports itself available).
pub fn resolve(mode: UsbMode, serial: Option<&str>) -> UsbMode {
    match mode {
        UsbMode::Auto => auto_plan(serial).candidates.first().copied().unwrap_or(UsbMode::Adb),
        concrete => concrete,
    }
}

/// The mode of the route `owner` holds right now, if it holds one.
pub fn mode_in_use(owner: &str) -> Option<UsbMode> {
    UsbMode::ALL
        .iter()
        .copied()
        .find(|mode| transport_for(*mode).route_of(owner).is_some())
}

/// The route a device holds, as the device page shows it ("Route in use").
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbRouteView {
    pub mode: UsbMode,
    pub label: &'static str,
    /// Where the host dials: the device's address on the tethering adapter, or a loopback
    /// address and port for the debugging bridge and the accessory link.
    pub address: String,
    pub device_port: u16,
    /// For tethering: the adapter's name and the speed it reports.
    pub interface: Option<String>,
    pub link_speed_bps: Option<u64>,
}

/// The route `owner` holds right now, if any, for the views. Never blocks.
pub fn route_view(owner: &str) -> Option<UsbRouteView> {
    let mode = mode_in_use(owner)?;
    let route = transport_for(mode).route_of(owner)?;
    let link = (mode == UsbMode::Tether)
        .then(crate::usb_cable::facts_cached)
        .flatten()
        .and_then(|facts| {
            facts
                .tethers
                .iter()
                .find(|link| link.peer.is_some_and(|(ip, _)| ip == route.local_addr.ip()))
                .map(|link| (link.interface.clone(), link.link_speed_bps))
        });
    Some(UsbRouteView {
        mode,
        label: mode.label(),
        address: route.local_addr.to_string(),
        device_port: route.device_port,
        interface: link.as_ref().map(|(name, _)| name.clone()),
        link_speed_bps: link.and_then(|(_, speed)| speed),
    })
}

/// One mode `Auto` tried and why it did not work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedAttempt {
    pub mode: UsbMode,
    pub reason: String,
}

/// Tries `candidates` in order until `attempt` succeeds. `stop` says that an error ends the
/// whole try (the user cancelled); otherwise `after_failure` runs for the failed mode and the
/// next one is tried. Returns the mode that worked with its result, or the last error; and in
/// both cases the modes that failed before, with `describe`'s text of their errors.
pub fn fall_through<T, E>(
    candidates: &[UsbMode],
    mut attempt: impl FnMut(UsbMode) -> Result<T, E>,
    stop: impl Fn(&E) -> bool,
    describe: impl Fn(&E) -> String,
    mut after_failure: impl FnMut(UsbMode),
) -> (Option<Result<(UsbMode, T), E>>, Vec<FailedAttempt>) {
    let mut failed = Vec::new();
    let mut last = None;
    for (at, mode) in candidates.iter().copied().enumerate() {
        match attempt(mode) {
            Ok(value) => return (Some(Ok((mode, value))), failed),
            Err(error) => {
                if stop(&error) {
                    return (Some(Err(error)), failed);
                }
                failed.push(FailedAttempt { mode, reason: describe(&error) });
                if at + 1 < candidates.len() {
                    after_failure(mode);
                }
                last = Some(Err(error));
            }
        }
    }
    (last, failed)
}

/// The event log line for an automatic choice: the mode in use, the better modes that were
/// skipped and why, and the ones that were tried and failed.
pub fn auto_choice_text(chosen: Option<UsbMode>, plan: &AutoPlan, failed: &[FailedAttempt]) -> String {
    let mut text = match chosen {
        Some(mode) => format!("Automatic USB mode: using {}.", mode.label()),
        None if plan.candidates.is_empty() => "Automatic USB mode: no USB mode is available.".to_string(),
        None => "Automatic USB mode: no mode could connect.".to_string(),
    };
    let skipped = plan.skipped_text();
    if !skipped.is_empty() {
        text.push_str(&format!(" Skipped: {skipped}."));
    }
    for attempt in failed {
        text.push_str(&format!(" {} failed: {}", attempt.mode.label(), attempt.reason.trim_end_matches('.')));
        text.push('.');
    }
    text
}

/// What was last written to the event log per owner, so a device that is redialed every few
/// seconds does not fill the log with the same line.
static AUTO_LOGGED: std::sync::Mutex<Option<std::collections::HashMap<String, String>>> = std::sync::Mutex::new(None);

fn log_auto_choice(owner: &str, text: String, failure: bool) {
    let mut guard = AUTO_LOGGED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let logged = guard.get_or_insert_with(Default::default);
    if logged.get(owner) == Some(&text) && failure {
        return;
    }
    if logged.len() > 256 {
        logged.clear();
    }
    logged.insert(owner.to_string(), text.clone());
    drop(guard);
    if failure {
        crate::event_log::warning(Some(owner), "usb.modeAuto", text);
    } else {
        crate::event_log::info(Some(owner), "usb.modeAuto", text);
    }
}

/// Connects `owner` with the automatic mode: `attempt` dials with one concrete mode, and the
/// modes that are available for the device with that serial are tried best first until one
/// connects. A mode that fails has its route
/// closed before the next is tried. The choice, the skipped modes and the failed ones go to
/// the event log. `none_available` makes the error for a build in which no transport reports
/// itself available.
pub fn connect_auto<T, E>(
    owner: &str,
    serial: Option<&str>,
    attempt: impl FnMut(UsbMode) -> Result<T, E>,
    stop: impl Fn(&E) -> bool,
    describe: impl Fn(&E) -> String,
    none_available: impl FnOnce(UsbRouteError) -> E,
) -> Result<(UsbMode, T), E> {
    // The transports answer from the last look at the bus; make that look a fresh one.
    crate::usb_cable::facts_now();
    let plan = auto_plan(serial);
    let (outcome, failed) = fall_through(&plan.candidates, attempt, &stop, describe, |mode| {
        transport_for(mode).close(owner);
    });
    match outcome {
        Some(Ok((mode, value))) => {
            log_auto_choice(owner, auto_choice_text(Some(mode), &plan, &failed), false);
            Ok((mode, value))
        }
        Some(Err(error)) => {
            if !stop(&error) {
                log_auto_choice(owner, auto_choice_text(None, &plan, &failed), true);
            }
            Err(error)
        }
        None => {
            log_auto_choice(owner, auto_choice_text(None, &plan, &failed), true);
            Err(none_available(UsbRouteError {
                message: "No USB mode is available in this build.".to_string(),
                code: REASON_MODE_UNAVAILABLE,
                fatal: true,
            }))
        }
    }
}

/// The error for a mode the owner chose explicitly that cannot be used now: final, so the
/// device is not redialed with a mode that cannot work ("Mode unavailable: <reason>").
pub fn mode_unavailable(mode: UsbMode, note: &str) -> UsbRouteError {
    let note = note.trim().trim_end_matches('.');
    UsbRouteError {
        message: format!(
            "Mode unavailable: {} cannot be used now ({}). Choose Automatic or another USB mode, or fix this and connect again.",
            mode.label(),
            if note.is_empty() { "no reason given" } else { note }
        ),
        code: REASON_MODE_UNAVAILABLE,
        fatal: true,
    }
}

/// Before dialing with a mode the owner chose (not Automatic): its transport's own report for
/// the device. `Ok` when it is available, else the final "mode unavailable" error. Takes a
/// fresh look at the bus and the adapters first.
pub fn check_explicit(mode: UsbMode, serial: Option<&str>) -> Result<(), UsbRouteError> {
    if mode == UsbMode::Auto {
        return Ok(());
    }
    crate::usb_cable::facts_now();
    explicit_verdict(mode, &transport_for(mode).availability(serial))
}

/// `check_explicit` on a report that is already there.
pub fn explicit_verdict(mode: UsbMode, report: &ModeAvailability) -> Result<(), UsbRouteError> {
    if report.available {
        Ok(())
    } else {
        Err(mode_unavailable(mode, &report.note))
    }
}

/// Every mode with whether this build can use it.
pub fn modes() -> Vec<UsbModeInfo> {
    UsbMode::ALL.iter().map(|mode| transport_for(*mode).info()).collect()
}

/// Tears down whatever `owner` holds on any transport. Returns whether there was something.
pub fn close_all_for(owner: &str) -> bool {
    UsbMode::ALL
        .iter()
        .fold(false, |closed, mode| transport_for(*mode).close(owner) || closed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_names_round_trip() {
        for mode in UsbMode::ALL {
            assert_eq!(UsbMode::parse(mode.as_str()), Some(mode));
            assert_eq!(serde_json::to_value(mode).unwrap(), mode.as_str());
            assert_eq!(serde_json::from_value::<UsbMode>(mode.as_str().into()).unwrap(), mode);
        }
        assert_eq!(UsbMode::parse(" AOA "), Some(UsbMode::Accessory));
        assert_eq!(UsbMode::parse("bluetooth"), None);
        // Automatic is the default and has a name of its own, but is not a concrete mode.
        assert_eq!(UsbMode::default(), UsbMode::Auto);
        assert_eq!(UsbMode::parse("auto"), Some(UsbMode::Auto));
        assert_eq!(serde_json::to_value(UsbMode::Auto).unwrap(), "auto");
        assert!(!UsbMode::ALL.contains(&UsbMode::Auto));
    }

    fn info(mode: UsbMode, available: bool) -> UsbModeInfo {
        UsbModeInfo { mode, label: mode.label(), available, note: "Needs something.".to_string() }
    }

    #[test]
    fn automatic_takes_the_best_mode_that_reports_itself_available() {
        // This build: only the debugging bridge.
        let today = plan_auto(&[info(UsbMode::Adb, true), info(UsbMode::Accessory, false), info(UsbMode::Tether, false)]);
        assert_eq!(today.candidates, vec![UsbMode::Adb]);
        assert_eq!(today.skipped.iter().map(|(mode, _)| *mode).collect::<Vec<_>>(), vec![UsbMode::Accessory, UsbMode::Tether]);
        assert_eq!(
            today.skipped_text(),
            "Direct USB accessory is not available (Needs something); USB tethering is not available (Needs something)"
        );
        // Tethering lights up: it goes first, the bridge stays as the fallback.
        let tether = plan_auto(&[info(UsbMode::Adb, true), info(UsbMode::Accessory, false), info(UsbMode::Tether, true)]);
        assert_eq!(tether.candidates, vec![UsbMode::Tether, UsbMode::Adb]);
        // Everything available: accessory, tethering, bridge.
        let all = plan_auto(&[info(UsbMode::Adb, true), info(UsbMode::Accessory, true), info(UsbMode::Tether, true)]);
        assert_eq!(all.candidates, vec![UsbMode::Accessory, UsbMode::Tether, UsbMode::Adb]);
        assert!(all.skipped.is_empty());
        // A mode nobody reports is skipped, and nothing available leaves nothing to try.
        let none = plan_auto(&[info(UsbMode::Adb, false)]);
        assert!(none.candidates.is_empty());
        assert_eq!(none.skipped.len(), 3);
    }

    #[test]
    fn a_mode_that_fails_falls_through_to_the_next() {
        let order = [UsbMode::Accessory, UsbMode::Tether, UsbMode::Adb];
        let describe = |error: &String| error.clone();
        let never = |_: &String| false;

        // The first two fail, the third connects; each failed mode is cleaned up.
        let mut cleaned = Vec::new();
        let (outcome, failed) = fall_through(
            &order,
            |mode| if mode == UsbMode::Adb { Ok(7) } else { Err(format!("{} is down.", mode.as_str())) },
            never,
            describe,
            |mode| cleaned.push(mode),
        );
        assert_eq!(outcome, Some(Ok((UsbMode::Adb, 7))));
        assert_eq!(failed.iter().map(|attempt| attempt.mode).collect::<Vec<_>>(), vec![UsbMode::Accessory, UsbMode::Tether]);
        assert_eq!(cleaned, vec![UsbMode::Accessory, UsbMode::Tether]);

        // The best one works: nothing else is tried.
        let mut tried = Vec::new();
        let (outcome, failed) = fall_through(&order, |mode| { tried.push(mode); Ok::<_, String>(()) }, never, describe, |_| {});
        assert_eq!(outcome, Some(Ok((UsbMode::Accessory, ()))));
        assert!(failed.is_empty());
        assert_eq!(tried, vec![UsbMode::Accessory]);

        // All fail: the last error is the one reported, every attempt is listed, and the
        // last mode's route is left to the caller (it is the one the error is about).
        let mut cleaned = Vec::new();
        let (outcome, failed) =
            fall_through(&order, |mode| Err::<(), _>(format!("{} is down.", mode.as_str())), never, describe, |mode| cleaned.push(mode));
        assert_eq!(outcome, Some(Err("adb is down.".to_string())));
        assert_eq!(failed.len(), 3);
        assert_eq!(cleaned, vec![UsbMode::Accessory, UsbMode::Tether]);

        // A cancelled attempt ends the whole try.
        let mut tried = Vec::new();
        let (outcome, failed) = fall_through(
            &order,
            |mode| { tried.push(mode); Err::<(), _>("cancelled".to_string()) },
            |error: &String| error == "cancelled",
            describe,
            |_| {},
        );
        assert_eq!(outcome, Some(Err("cancelled".to_string())));
        assert!(failed.is_empty());
        assert_eq!(tried, vec![UsbMode::Accessory]);

        // Nothing to try.
        let (outcome, failed) = fall_through(&[], |_| Ok::<(), String>(()), never, describe, |_| {});
        assert!(outcome.is_none() && failed.is_empty());
    }

    #[test]
    fn the_log_line_names_the_choice_the_skipped_and_the_failed() {
        let plan = plan_auto(&[info(UsbMode::Adb, true), info(UsbMode::Accessory, false), info(UsbMode::Tether, true)]);
        let failed = vec![FailedAttempt { mode: UsbMode::Tether, reason: "No tethering adapter.".into() }];
        assert_eq!(
            auto_choice_text(Some(UsbMode::Adb), &plan, &failed),
            "Automatic USB mode: using USB debugging bridge. Skipped: Direct USB accessory is not available (Needs something). \
             USB tethering failed: No tethering adapter."
        );
        assert!(auto_choice_text(None, &plan, &[]).starts_with("Automatic USB mode: no mode could connect."));
        let nothing = plan_auto(&[]);
        assert!(auto_choice_text(None, &nothing, &[]).starts_with("Automatic USB mode: no USB mode is available."));
    }

    #[test]
    fn a_device_that_is_not_attached_has_no_accessory_or_tethering_route() {
        // Read-only: looks at the bus and the adapters of this machine for a serial nobody has.
        for mode in [UsbMode::Accessory, UsbMode::Tether] {
            let transport = transport_for(mode);
            assert_eq!(transport.mode(), mode);
            let error = transport.open("dev-test", Some("NO-SUCH-SERIAL"), 1445).unwrap_err();
            assert_eq!(error.code, REASON_UNREACHABLE);
            assert!(!error.fatal);
            assert!(!error.message.is_empty());
            assert!(transport.route_of("dev-test").is_none());
            assert!(!transport.close("dev-test"));
            assert!(!transport.availability(Some("NO-SUCH-SERIAL")).available);
        }
        // So automatic leaves both out for it and keeps the debugging bridge.
        let plan = auto_plan(Some("NO-SUCH-SERIAL"));
        assert_eq!(plan.candidates, vec![UsbMode::Adb]);
        assert_eq!(plan.skipped.len(), 2);
        assert_eq!(resolve(UsbMode::Auto, Some("NO-SUCH-SERIAL")), UsbMode::Adb);
        assert_eq!(resolve(UsbMode::Accessory, Some("NO-SUCH-SERIAL")), UsbMode::Accessory);
    }

    #[test]
    fn the_adb_mode_is_the_one_that_works() {
        let transport = transport_for(UsbMode::Adb);
        assert!(transport.info().available);
        assert!(transport.route_of("nobody-holds-this").is_none());
        assert!(!close_all_for("nobody-holds-this"));
        let listed = modes();
        assert_eq!(listed.len(), 3);
        assert!(listed.iter().any(|mode| mode.mode == UsbMode::Adb && mode.available));
    }
}
