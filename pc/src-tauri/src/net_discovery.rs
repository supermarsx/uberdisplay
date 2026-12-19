//! Network discovery: finds devices that announce themselves with DNS-SD as
//! `_uberdisplay._tcp` (spec 8.1, "Network discovery") and lists them under "Available
//! devices" next to the ones USB detection finds.
//!
//! **Off by default.** While the setting "Find devices on the network automatically" is off
//! no socket is opened and nothing is sent or listened for. While it is on, one mDNS daemon
//! (`mdns-sd`) browses the service type on the local network interfaces.
//!
//! What arrives is untrusted: TXT values are length-limited and sanitised, the id must be 32
//! hexadecimal digits, the port must be 1 to 65535, addresses must be usable, and at most
//! [`MAX_ENTRIES`] devices are kept. Being listed gives a device nothing: it is only offered
//! to the user, and a saved device that is found only has its address refreshed.

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::device_store::{self, now_ms, DeviceRecord};
use crate::event_log;
use crate::usb_discovery;

/// The DNS-SD service type, as the daemon wants it.
pub const SERVICE_TYPE: &str = "_uberdisplay._tcp.local.";
pub const SETTINGS_FILE: &str = "network_settings.json";
/// Devices kept at once. Further ones are dropped until one goes away.
pub const MAX_ENTRIES: usize = 64;
pub const MAX_ADDRESSES: usize = 8;
pub const MAX_NAME_CHARS: usize = 64;
const MAX_VERSION_CHARS: usize = 32;
const MAX_TXT_VALUE_BYTES: usize = 255;
/// Ids of list entries for devices found on the network start with this, then the device id.
pub const NET_ID_PREFIX: &str = "net:";
/// An entry the daemon has not mentioned for this long is asked for again; one that does not
/// answer is removed by the daemon.
const VERIFY_AFTER: Duration = Duration::from_secs(120);

// ---------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NetworkSettings {
    /// "Find devices on the network automatically". Off unless the owner switches it on.
    pub enabled: bool,
    /// Connect a saved device when it is found on the network.
    pub auto_connect_saved: bool,
}

// ---------------------------------------------------------------------------------------------
// What a device announces
// ---------------------------------------------------------------------------------------------

/// The TXT records of one announcement, checked and cleaned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxtInfo {
    /// 32 lowercase hexadecimal digits.
    pub id: String,
    pub name: String,
    pub model: String,
    pub version: String,
    /// The handshake version the device speaks; 0 when it did not say.
    pub proto: u32,
}

/// Text from the network as it may be shown: no control or direction-override characters,
/// one line, trimmed, at most `max_chars`.
pub fn sanitize_text(text: &str, max_chars: usize) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control() && !matches!(*c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{200E}' | '\u{200F}'))
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max_chars).collect::<String>().trim().to_string()
}

pub fn is_device_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Reads the TXT records `id`, `name`, `model`, `ver` and `proto`. Unknown keys are ignored;
/// a value over 255 bytes or an id that is not 32 hexadecimal digits refuses the whole
/// announcement. A missing name falls back to the model, then to "Device".
pub fn parse_txt(records: &[(String, Vec<u8>)]) -> Result<TxtInfo, &'static str> {
    let mut values: HashMap<&str, String> = HashMap::new();
    // A flood of records is not looked through to the end.
    for (key, value) in records.iter().take(32) {
        let key = key.to_ascii_lowercase();
        let Some(known) = ["id", "name", "model", "ver", "proto"].into_iter().find(|known| *known == key) else {
            continue;
        };
        if value.len() > MAX_TXT_VALUE_BYTES {
            return Err("a TXT value is too long");
        }
        // The first one counts, as DNS-SD says.
        values.entry(known).or_insert_with(|| String::from_utf8_lossy(value).into_owned());
    }
    let id = values.get("id").map(|id| id.trim().to_ascii_lowercase()).ok_or("no device id")?;
    if !is_device_id(&id) {
        return Err("the device id is not 32 hexadecimal digits");
    }
    let model = sanitize_text(values.get("model").map_or("", String::as_str), MAX_NAME_CHARS);
    let mut name = sanitize_text(values.get("name").map_or("", String::as_str), MAX_NAME_CHARS);
    if name.is_empty() {
        name = if model.is_empty() { "Device".to_string() } else { model.clone() };
    }
    let proto = values
        .get("proto")
        .map(|text| text.trim())
        .filter(|text| !text.is_empty() && text.len() <= 4 && text.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|text| text.parse().ok())
        .unwrap_or(0);
    Ok(TxtInfo {
        id,
        name,
        model,
        version: sanitize_text(values.get("ver").map_or("", String::as_str), MAX_VERSION_CHARS),
        proto,
    })
}

/// The addresses a device can be dialed at, best first: private IPv4, other IPv4, then IPv6.
/// Loopback, unspecified, multicast and link-local addresses are left out (an IPv6 link-local
/// address is of no use without its interface). At most [`MAX_ADDRESSES`].
pub fn usable_addresses(addresses: impl IntoIterator<Item = IpAddr>) -> Vec<IpAddr> {
    let mut kept: Vec<IpAddr> = addresses
        .into_iter()
        .filter(|address| match address {
            IpAddr::V4(v4) => !(v4.is_loopback() || v4.is_unspecified() || v4.is_multicast() || v4.is_broadcast() || v4.is_link_local()),
            IpAddr::V6(v6) => !(v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() || (v6.segments()[0] & 0xffc0) == 0xfe80),
        })
        .collect();
    kept.sort_by_key(|address| match address {
        IpAddr::V4(v4) if v4.is_private() => (0, address.to_string()),
        IpAddr::V4(_) => (1, address.to_string()),
        IpAddr::V6(_) => (2, address.to_string()),
    });
    kept.dedup();
    kept.truncate(MAX_ADDRESSES);
    kept
}

/// One device found on the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetDevice {
    /// The DNS-SD instance name; what the daemon names when the service goes away.
    pub fullname: String,
    pub txt: TxtInfo,
    pub addresses: Vec<IpAddr>,
    pub port: u16,
    pub first_seen_ms: u64,
    pub last_seen_ms: u64,
}

impl NetDevice {
    pub fn best_address(&self) -> Option<String> {
        self.addresses.first().map(IpAddr::to_string)
    }
}

/// Checks one resolved announcement. `Err` says why it is refused.
pub fn check_announcement(
    fullname: &str,
    records: &[(String, Vec<u8>)],
    addresses: impl IntoIterator<Item = IpAddr>,
    port: u16,
    now_ms: u64,
) -> Result<NetDevice, &'static str> {
    if fullname.is_empty() || fullname.len() > 255 {
        return Err("the service name is not usable");
    }
    if port == 0 {
        return Err("the port is not usable");
    }
    let txt = parse_txt(records)?;
    let addresses = usable_addresses(addresses);
    if addresses.is_empty() {
        return Err("no usable address");
    }
    Ok(NetDevice { fullname: fullname.to_string(), txt, addresses, port, first_seen_ms: now_ms, last_seen_ms: now_ms })
}

/// The devices found, by service instance name. Bounded.
#[derive(Debug, Default)]
pub struct Table {
    entries: Vec<NetDevice>,
}

impl Table {
    /// Adds or refreshes a device. A device id that is already listed under another service
    /// name replaces that entry (the device was renamed). Returns false when the table is
    /// full and the device is new.
    pub fn upsert(&mut self, device: NetDevice) -> bool {
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|entry| entry.fullname == device.fullname || entry.txt.id == device.txt.id)
        {
            let first_seen_ms = existing.first_seen_ms;
            *existing = device;
            existing.first_seen_ms = first_seen_ms;
            return true;
        }
        if self.entries.len() >= MAX_ENTRIES {
            return false;
        }
        self.entries.push(device);
        true
    }

    /// The service went away. Returns the entry that was removed.
    pub fn remove(&mut self, fullname: &str) -> Option<NetDevice> {
        let at = self.entries.iter().position(|entry| entry.fullname == fullname)?;
        Some(self.entries.remove(at))
    }

    /// Drops every entry not seen since `now_ms - max_age_ms`. Returns what was dropped.
    pub fn expire(&mut self, now_ms: u64, max_age_ms: u64) -> Vec<NetDevice> {
        let (kept, gone): (Vec<NetDevice>, Vec<NetDevice>) =
            self.entries.drain(..).partition(|entry| now_ms.saturating_sub(entry.last_seen_ms) <= max_age_ms);
        self.entries = kept;
        gone
    }

    pub fn clear(&mut self) -> usize {
        let count = self.entries.len();
        self.entries.clear();
        count
    }

    pub fn entries(&self) -> &[NetDevice] {
        &self.entries
    }
}

// ---------------------------------------------------------------------------------------------
// One list with the saved devices and the ones on USB
// ---------------------------------------------------------------------------------------------

/// What matters of a saved device for matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedRef {
    pub record_id: String,
    /// The device's own id, once it reported one.
    pub uid: Option<String>,
    pub address: Option<String>,
    pub port: u16,
}

impl SavedRef {
    pub fn of(record: &DeviceRecord) -> Self {
        Self {
            record_id: record.id.clone(),
            uid: record.device_uid.as_ref().map(|uid| uid.to_ascii_lowercase()),
            address: record.address.as_ref().map(|address| address.trim().to_string()).filter(|address| !address.is_empty()),
            port: record.port,
        }
    }
}

/// What matters of a device that is attached over USB and not saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbRef {
    pub serial: String,
    /// The device's own id, when it is known.
    pub uid: Option<String>,
    /// The device's own network addresses, as it reports them over the cable.
    pub addresses: Vec<String>,
}

/// Where a device found on the network belongs in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    /// It is a saved device: not listed again. `refresh` is its new address and port when
    /// the saved ones no longer lead to it.
    Saved { record_id: String, refresh: Option<(String, u16)> },
    /// It is the device attached with that serial: one entry with both routes.
    WithUsb { serial: String },
    New,
}

fn same_address(known: &str, device: &NetDevice) -> bool {
    device.addresses.iter().any(|address| address.to_string().eq_ignore_ascii_case(known.trim()))
}

/// Matches a network device against the saved devices (by device id, else by address and
/// port) and against the unsaved devices on USB (by device id, else by address).
pub fn place(device: &NetDevice, saved: &[SavedRef], usb: &[UsbRef]) -> Placement {
    if let Some(known) = saved.iter().find(|known| known.uid.as_deref() == Some(device.txt.id.as_str())) {
        let leads_there = known.port == device.port && known.address.as_deref().is_some_and(|address| same_address(address, device));
        let refresh = if leads_there { None } else { device.best_address().map(|address| (address, device.port)) };
        return Placement::Saved { record_id: known.record_id.clone(), refresh };
    }
    if let Some(known) = saved
        .iter()
        .find(|known| known.port == device.port && known.address.as_deref().is_some_and(|address| same_address(address, device)))
    {
        return Placement::Saved { record_id: known.record_id.clone(), refresh: None };
    }
    if let Some(cable) = usb.iter().find(|cable| {
        cable.uid.as_deref() == Some(device.txt.id.as_str()) || cable.addresses.iter().any(|address| same_address(address, device))
    }) {
        return Placement::WithUsb { serial: cable.serial.clone() };
    }
    Placement::New
}

/// One row of "Available devices" for a device found on the network.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDeviceView {
    /// `net:<device id>`.
    pub id: String,
    pub device_id: String,
    pub name: String,
    pub model: Option<String>,
    pub app_version: Option<String>,
    /// The handshake version the device announces; 0 when it did not say.
    pub proto: u32,
    pub address: String,
    pub addresses: Vec<String>,
    pub port: u16,
    pub first_seen_ms: u64,
    pub last_seen_ms: u64,
    /// The same device is attached over USB with this adb serial: one entry, both routes.
    pub usb_serial: Option<String>,
    /// The saved device this is; such rows are in `status().devices` only, not offered.
    pub saved_id: Option<String>,
}

fn view_of(device: &NetDevice, placement: &Placement) -> NetworkDeviceView {
    let some = |text: &str| (!text.is_empty()).then(|| text.to_string());
    NetworkDeviceView {
        id: format!("{NET_ID_PREFIX}{}", device.txt.id),
        device_id: device.txt.id.clone(),
        name: device.txt.name.clone(),
        model: some(&device.txt.model),
        app_version: some(&device.txt.version),
        proto: device.txt.proto,
        address: device.best_address().unwrap_or_default(),
        addresses: device.addresses.iter().map(IpAddr::to_string).collect(),
        port: device.port,
        first_seen_ms: device.first_seen_ms,
        last_seen_ms: device.last_seen_ms,
        usb_serial: match placement {
            Placement::WithUsb { serial } => Some(serial.clone()),
            _ => None,
        },
        saved_id: match placement {
            Placement::Saved { record_id, .. } => Some(record_id.clone()),
            _ => None,
        },
    }
}

/// Every device in the table as a row, each matched against the saved and the USB devices.
pub fn rows(table: &Table, saved: &[SavedRef], usb: &[UsbRef]) -> Vec<NetworkDeviceView> {
    table.entries().iter().map(|device| view_of(device, &place(device, saved, usb))).collect()
}

// ---------------------------------------------------------------------------------------------
// The running service
// ---------------------------------------------------------------------------------------------

struct State {
    settings: NetworkSettings,
    path: Option<PathBuf>,
    /// Set to stop the browsing thread; `None` while off.
    stop: Option<Arc<AtomicBool>>,
    /// `off`, `starting`, `browsing` or `error`.
    state: &'static str,
    error: Option<String>,
    since_ms: Option<u64>,
    table: Table,
    /// adb serial of an unsaved device on USB -> its own network addresses.
    usb_addresses: HashMap<String, Vec<String>>,
    /// Device ids an automatic connect was started for since they appeared.
    auto_tried: Vec<String>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static REJECTED: AtomicU64 = AtomicU64::new(0);

fn with_state<T>(action: impl FnOnce(&mut State) -> T) -> T {
    let mut guard = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action(guard.get_or_insert_with(|| State {
        settings: NetworkSettings::default(),
        path: None,
        stop: None,
        state: "off",
        error: None,
        since_ms: None,
        table: Table::default(),
        usb_addresses: HashMap::new(),
        auto_tried: Vec::new(),
    }))
}

pub fn load_settings_from(dir: &Path) -> NetworkSettings {
    std::fs::read_to_string(dir.join(SETTINGS_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Loads the saved settings and, only when discovery is switched on, starts browsing.
pub fn init(dir: &Path) {
    let settings = load_settings_from(dir);
    with_state(|state| {
        state.settings = settings;
        state.path = Some(dir.join(SETTINGS_FILE));
    });
    apply();
}

pub fn settings() -> NetworkSettings {
    with_state(|state| state.settings)
}

/// Saves the settings and starts or stops browsing to match.
pub fn set_settings(settings: NetworkSettings) -> Result<NetworkSettings, String> {
    let path = with_state(|state| {
        state.settings = settings;
        state.path.clone()
    });
    if let Some(path) = path {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        let text = serde_json::to_string_pretty(&settings).map_err(|err| err.to_string())?;
        std::fs::write(&path, text).map_err(|err| format!("Could not write {}: {err}", path.display()))?;
    }
    apply();
    crate::host_transport::notify_changed();
    Ok(settings)
}

/// Starts the browsing thread when the setting is on and none runs; stops it when it is off.
fn apply() {
    let start = with_state(|state| {
        match (state.settings.enabled, state.stop.is_some()) {
            (true, false) => {
                let stop = Arc::new(AtomicBool::new(false));
                state.stop = Some(stop.clone());
                state.state = "starting";
                state.error = None;
                state.since_ms = Some(now_ms());
                Some(stop)
            }
            (false, true) => {
                if let Some(stop) = state.stop.take() {
                    stop.store(true, Ordering::SeqCst);
                }
                let dropped = state.table.clear();
                state.state = "off";
                state.error = None;
                state.since_ms = None;
                state.usb_addresses.clear();
                state.auto_tried.clear();
                event_log::info(None, "discovery.stopped", format!("Network discovery was switched off ({dropped} device(s) dropped from the list)."));
                None
            }
            _ => None,
        }
    });
    if let Some(stop) = start {
        thread::spawn(move || browse(stop));
    }
}

fn fail(stop: &Arc<AtomicBool>, message: String) {
    event_log::error(None, "discovery.failed", format!("Network discovery could not start: {message}"));
    with_state(|state| {
        // Only when this thread is still the current one.
        if state.stop.as_ref().is_some_and(|current| Arc::ptr_eq(current, stop)) {
            state.state = "error";
            state.error = Some(message);
        }
    });
    crate::host_transport::notify_changed();
}

fn browse(stop: Arc<AtomicBool>) {
    let daemon = match mdns_sd::ServiceDaemon::new() {
        Ok(daemon) => daemon,
        Err(error) => return fail(&stop, error.to_string()),
    };
    let receiver = match daemon.browse(SERVICE_TYPE) {
        Ok(receiver) => receiver,
        Err(error) => {
            let _ = daemon.shutdown();
            return fail(&stop, error.to_string());
        }
    };
    with_state(|state| {
        if state.stop.as_ref().is_some_and(|current| Arc::ptr_eq(current, &stop)) {
            state.state = "browsing";
        }
    });
    event_log::info(None, "discovery.started", "Network discovery is on: browsing for devices on the local network.");
    crate::host_transport::notify_changed();

    let mut heard: HashMap<String, Instant> = HashMap::new();
    let mut last_housekeeping = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        match receiver.recv_timeout(Duration::from_millis(400)) {
            Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                let fullname = info.get_fullname().to_string();
                heard.insert(fullname.clone(), Instant::now());
                let records: Vec<(String, Vec<u8>)> = info
                    .get_properties()
                    .iter()
                    .take(32)
                    .map(|property| (property.key().to_string(), property.val().map(<[u8]>::to_vec).unwrap_or_default()))
                    .collect();
                let addresses: Vec<IpAddr> = info.get_addresses().iter().copied().collect();
                match check_announcement(&fullname, &records, addresses, info.get_port(), now_ms()) {
                    Ok(device) => on_found(device),
                    Err(why) => {
                        // Counted, and logged for the first few only: anyone on the network can send these.
                        if REJECTED.fetch_add(1, Ordering::Relaxed) < 20 {
                            event_log::warning(None, "discovery.rejected", format!("An announcement on the network was ignored: {why}."));
                        }
                    }
                }
            }
            Ok(mdns_sd::ServiceEvent::ServiceRemoved(_, fullname)) => {
                heard.remove(&fullname);
                on_lost(&fullname);
            }
            Ok(mdns_sd::ServiceEvent::ServiceFound(_, fullname)) => {
                if heard.len() < MAX_ENTRIES * 4 {
                    heard.insert(fullname, Instant::now());
                }
            }
            Ok(_) => {}
            Err(_) => {}
        }
        if last_housekeeping.elapsed() >= Duration::from_secs(5) {
            last_housekeeping = Instant::now();
            refresh_usb_addresses();
            // Ask again for the ones not heard of for a while; the daemon removes a service
            // that no longer answers, which arrives here as `ServiceRemoved`.
            let listed: Vec<String> = with_state(|state| state.table.entries().iter().map(|entry| entry.fullname.clone()).collect());
            for fullname in listed {
                let quiet = heard.get(&fullname).map_or(true, |at| at.elapsed() >= VERIFY_AFTER);
                if quiet {
                    heard.insert(fullname.clone(), Instant::now());
                    let _ = daemon.verify(fullname, Duration::from_secs(3));
                }
            }
        }
    }
    let _ = daemon.stop_browse(SERVICE_TYPE);
    if let Ok(done) = daemon.shutdown() {
        let _ = done.recv_timeout(Duration::from_secs(2));
    }
}

fn saved_refs() -> Vec<SavedRef> {
    device_store::list().iter().map(SavedRef::of).collect()
}

fn usb_refs() -> Vec<UsbRef> {
    let addresses = with_state(|state| state.usb_addresses.clone());
    usb_discovery::views()
        .into_iter()
        .filter(|usb| usb.device_id.is_none())
        .map(|usb| UsbRef { addresses: addresses.get(&usb.serial).cloned().unwrap_or_default(), serial: usb.serial, uid: None })
        .collect()
}

/// Asks each unsaved device on USB for its own network addresses, once, so that it and its
/// announcement on the network become one entry. Runs on the browsing thread only.
fn refresh_usb_addresses() {
    let attached: Vec<String> = usb_discovery::views()
        .into_iter()
        .filter(|usb| usb.device_id.is_none() && usb.adb_state == "device")
        .map(|usb| usb.serial)
        .collect();
    let missing: Vec<String> = with_state(|state| {
        state.usb_addresses.retain(|serial, _| attached.contains(serial));
        attached.iter().filter(|serial| !state.usb_addresses.contains_key(*serial)).cloned().collect()
    });
    if missing.is_empty() {
        return;
    }
    let Ok(adb) = crate::adb_bridge::find_adb() else { return };
    let mut changed = false;
    for serial in missing {
        if let Ok(addresses) = crate::adb_bridge::device_ipv4_addresses(&adb, &serial) {
            changed |= !addresses.is_empty();
            with_state(|state| state.usb_addresses.insert(serial, addresses));
        }
    }
    if changed {
        crate::host_transport::notify_changed();
    }
}

fn on_found(device: NetDevice) {
    let placement = place(&device, &saved_refs(), &usb_refs());
    let (is_new, kept) = with_state(|state| {
        let is_new = !state.table.entries().iter().any(|entry| entry.txt.id == device.txt.id);
        (is_new, state.table.upsert(device.clone()))
    });
    if !kept {
        if REJECTED.fetch_add(1, Ordering::Relaxed) < 20 {
            event_log::warning(None, "discovery.full", format!("More than {MAX_ENTRIES} devices announce themselves; further ones are not listed."));
        }
        return;
    }
    let saved_id = match &placement {
        Placement::Saved { record_id, .. } => Some(record_id.as_str()),
        _ => None,
    };
    if is_new {
        event_log::info(
            saved_id,
            "discovery.found",
            format!(
                "Found {} on the network at {}:{}{}.",
                device.txt.name,
                device.best_address().unwrap_or_default(),
                device.port,
                if saved_id.is_some() { " (a saved device)" } else { "" }
            ),
        );
    }
    if let Placement::Saved { record_id, refresh } = &placement {
        if let Some((address, port)) = refresh {
            let updated = device_store::update(record_id, |record| {
                record.address = Some(address.clone());
                record.port = *port;
            });
            if updated.is_ok() {
                event_log::info(Some(record_id), "discovery.addressRefreshed", format!("The saved Wi-Fi address was updated to {address}:{port}."));
            }
        }
        let wanted = with_state(|state| {
            let fresh = !state.auto_tried.contains(&device.txt.id);
            if state.settings.auto_connect_saved && fresh {
                state.auto_tried.push(device.txt.id.clone());
            }
            state.settings.auto_connect_saved && fresh
        });
        let idle = crate::host_transport::snapshot(record_id).map_or(true, |link| {
            matches!(link.state, crate::host_transport::LinkState::Offline | crate::host_transport::LinkState::Error)
        });
        if wanted && idle {
            let record_id = record_id.clone();
            event_log::info(Some(&record_id), "discovery.autoConnect", "Connecting the saved device that was found on the network.");
            thread::spawn(move || {
                let _ = crate::devices::connect_device(&record_id);
            });
        }
    }
    crate::host_transport::notify_changed();
}

fn on_lost(fullname: &str) {
    let gone = with_state(|state| {
        let gone = state.table.remove(fullname);
        if let Some(device) = &gone {
            state.auto_tried.retain(|id| id != &device.txt.id);
        }
        gone
    });
    if let Some(device) = gone {
        event_log::info(None, "discovery.lost", format!("{} is no longer announced on the network.", device.txt.name));
        crate::host_transport::notify_changed();
    }
}

// ---------------------------------------------------------------------------------------------
// What is shown
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InterfaceView {
    pub name: String,
    pub addresses: Vec<String>,
}

/// `network` of `available_devices`, and the Diagnostics view's "Network discovery".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkStatus {
    /// `off`, `starting`, `browsing` or `error`.
    pub state: &'static str,
    pub message: String,
    pub settings: NetworkSettings,
    /// When browsing started, in Unix milliseconds.
    pub since_ms: Option<u64>,
    /// The network interfaces of this PC while browsing; empty while off.
    pub interfaces: Vec<InterfaceView>,
    /// Every device found, saved ones included (they carry `savedId`).
    pub devices: Vec<NetworkDeviceView>,
    /// Announcements that were ignored because they were malformed.
    pub rejected: u64,
}

fn interfaces() -> Vec<InterfaceView> {
    let mut list: Vec<InterfaceView> = Vec::new();
    for interface in if_addrs::get_if_addrs().unwrap_or_default() {
        if interface.is_loopback() {
            continue;
        }
        let address = interface.ip().to_string();
        match list.iter_mut().find(|known| known.name == interface.name) {
            Some(known) => known.addresses.push(address),
            None => list.push(InterfaceView { name: interface.name.clone(), addresses: vec![address] }),
        }
    }
    list.truncate(32);
    list
}

pub fn status() -> NetworkStatus {
    let saved = saved_refs();
    let usb = usb_refs();
    let (state, error, settings, since_ms, devices) =
        with_state(|state| (state.state, state.error.clone(), state.settings, state.since_ms, rows(&state.table, &saved, &usb)));
    let message = match state {
        "off" => "Network discovery is off. Switch on \"Find devices on the network automatically\" in Settings, and \
                  \"Announce this device on the network\" on the device, or pair the device with a QR code."
            .to_string(),
        "starting" => "Starting to look for devices on the network.".to_string(),
        "browsing" => "Looking for devices that announce themselves on the local network.".to_string(),
        _ => format!("Network discovery could not start: {}", error.unwrap_or_default()),
    };
    NetworkStatus {
        state,
        message,
        settings,
        since_ms,
        interfaces: if state == "off" { Vec::new() } else { interfaces() },
        devices,
        rejected: REJECTED.load(Ordering::Relaxed),
    }
}

/// The rows offered under "Available devices": found on the network and not saved.
pub fn available() -> Vec<NetworkDeviceView> {
    status().devices.into_iter().filter(|device| device.saved_id.is_none()).collect()
}

/// Saves the device found on the network with that list id (`net:<device id>`): its address,
/// port, device id, name and model, and, when the same device is attached over USB, its adb
/// serial too, so the one saved device has both routes. Returns the registry record.
pub fn add_device(list_id: &str, auto_connect: Option<bool>) -> Result<DeviceRecord, String> {
    let wanted = list_id.strip_prefix(NET_ID_PREFIX).unwrap_or(list_id).to_ascii_lowercase();
    let row = status()
        .devices
        .into_iter()
        .find(|device| device.device_id == wanted)
        .ok_or_else(|| "That device is no longer announced on the network.".to_string())?;
    if let Some(saved) = &row.saved_id {
        return device_store::get(saved).ok_or_else(|| "The saved device is gone.".to_string());
    }
    let record = crate::devices::add_device(crate::devices::NewDevice {
        name: Some(row.name.clone()),
        transport: Some(device_store::TRANSPORT_TCP.to_string()),
        address: Some(row.address.clone()),
        port: Some(row.port),
        auto_connect,
        ..Default::default()
    })?;
    let record = device_store::update(&record.id, |saved| {
        saved.device_uid = Some(row.device_id.clone());
        if saved.model.is_none() {
            saved.model = row.model.clone();
        }
        if saved.app_version.is_none() {
            saved.app_version = row.app_version.clone();
        }
        if saved.adb_serial.is_none() {
            saved.adb_serial = row.usb_serial.clone();
        }
    })?;
    event_log::info(Some(&record.id), "discovery.added", format!("{} was added from the network list.", record.name));
    crate::host_transport::notify_changed();
    Ok(record)
}

/// The "Network discovery" section of the diagnostics report. With `redact`, names and ids
/// are left out and addresses are replaced.
pub fn report_section(redact: bool) -> String {
    let status = status();
    let mut out = String::from("Network discovery\n");
    out.push_str(&format!("  State: {}\n", status.state));
    out.push_str(&format!("  Connect saved devices when found: {}\n", if status.settings.auto_connect_saved { "on" } else { "off" }));
    if status.state == "error" {
        out.push_str(&format!("  Error: {}\n", status.message));
    }
    out.push_str(&format!("  Interfaces: {}\n", status.interfaces.len()));
    for interface in &status.interfaces {
        let addresses = if redact { format!("{} address(es)", interface.addresses.len()) } else { interface.addresses.join(", ") };
        out.push_str(&format!("    {}: {addresses}\n", interface.name));
    }
    out.push_str(&format!("  Devices found: {}, announcements ignored: {}\n", status.devices.len(), status.rejected));
    let now = now_ms();
    for (index, device) in status.devices.iter().enumerate() {
        let seen = crate::devices::relative_time(device.last_seen_ms, now);
        let kind = match (&device.saved_id, &device.usb_serial) {
            (Some(_), _) => "saved",
            (None, Some(_)) => "also on USB",
            _ => "not saved",
        };
        if redact {
            out.push_str(&format!("    Device {}: {kind}, last seen {seen}\n", index + 1));
        } else {
            out.push_str(&format!("    {} at {}:{}: {kind}, last seen {seen}\n", device.name, device.address, device.port));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "00112233445566778899aabbccddeeff";

    fn txt(pairs: &[(&str, &str)]) -> Vec<(String, Vec<u8>)> {
        pairs.iter().map(|(key, value)| (key.to_string(), value.as_bytes().to_vec())).collect()
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn device(id: &str, name: &str, address: &str, port: u16, seen_ms: u64) -> NetDevice {
        check_announcement(
            &format!("{name}.{SERVICE_TYPE}"),
            &txt(&[("id", id), ("name", name), ("model", "Maker Slate"), ("ver", "0.26.1"), ("proto", "4")]),
            [ip(address)],
            port,
            seen_ms,
        )
        .unwrap()
    }

    #[test]
    fn txt_records_are_read_as_the_device_app_sends_them() {
        let info = parse_txt(&txt(&[("id", ID), ("name", "Studio slate"), ("model", "Maker Slate"), ("ver", "0.26.1"), ("proto", "4")])).unwrap();
        assert_eq!(info, TxtInfo { id: ID.into(), name: "Studio slate".into(), model: "Maker Slate".into(), version: "0.26.1".into(), proto: 4 });
        // Upper case ids and keys are accepted and written lower case; unknown keys are ignored.
        let upper = parse_txt(&txt(&[("ID", &ID.to_uppercase()), ("extra", "x"), ("name", "A")])).unwrap();
        assert_eq!(upper.id, ID);
        assert_eq!(upper.proto, 0);
        // No name: the model, then a plain word.
        assert_eq!(parse_txt(&txt(&[("id", ID), ("model", "Maker Slate")])).unwrap().name, "Maker Slate");
        assert_eq!(parse_txt(&txt(&[("id", ID)])).unwrap().name, "Device");
        // The first of a repeated key counts.
        assert_eq!(parse_txt(&txt(&[("id", ID), ("name", "First"), ("name", "Second")])).unwrap().name, "First");
    }

    #[test]
    fn txt_records_from_the_network_are_not_trusted() {
        // The id must be 32 hexadecimal digits.
        for bad in ["", "1234", "zz112233445566778899aabbccddeeff", "00112233445566778899aabbccddeeff00", "../../../../../../../../etc/passwd"] {
            assert!(parse_txt(&txt(&[("id", bad), ("name", "x")])).is_err(), "{bad}");
        }
        assert!(parse_txt(&txt(&[("name", "No id")])).is_err());
        // Names lose control and direction-override characters and are cut.
        let info = parse_txt(&txt(&[("id", ID), ("name", "  Evil\u{7}\n\u{202E}name\t here  "), ("model", &"m".repeat(200)), ("ver", &"9".repeat(200)), ("proto", "4; DROP")])).unwrap();
        assert_eq!(info.name, "Evil name here");
        assert_eq!(info.model.chars().count(), MAX_NAME_CHARS);
        assert_eq!(info.version.chars().count(), 32);
        assert_eq!(info.proto, 0);
        // Bytes that are not UTF-8 do not break anything.
        let raw = vec![("id".to_string(), ID.as_bytes().to_vec()), ("name".to_string(), vec![0xff, 0xfe, b'A'])];
        assert!(parse_txt(&raw).unwrap().name.ends_with('A'));
        // A value over 255 bytes refuses the announcement.
        assert!(parse_txt(&txt(&[("id", ID), ("name", &"n".repeat(256))])).is_err());
        assert_eq!(sanitize_text("\u{0}\u{1b}[31m", 10), "[31m");
    }

    #[test]
    fn announcements_need_a_usable_port_and_address() {
        let records = txt(&[("id", ID), ("name", "Slate")]);
        assert!(check_announcement("Slate._uberdisplay._tcp.local.", &records, [ip("192.168.1.20")], 0, 1).is_err());
        assert!(check_announcement("", &records, [ip("192.168.1.20")], 1445, 1).is_err());
        assert!(check_announcement(&"x".repeat(300), &records, [ip("192.168.1.20")], 1445, 1).is_err());
        // Loopback, unspecified, multicast and link-local addresses are of no use.
        for useless in ["127.0.0.1", "0.0.0.0", "224.0.0.251", "169.254.3.4", "::1", "fe80::1", "ff02::fb"] {
            assert!(check_announcement("a.b", &records, [ip(useless)], 1445, 1).is_err(), "{useless}");
        }
        // The best address comes first: private IPv4 before public before IPv6; at most 8.
        let found = check_announcement("a.b", &records, [ip("2001:db8::7"), ip("8.8.8.8"), ip("192.168.1.20"), ip("127.0.0.1")], 65535, 7).unwrap();
        assert_eq!(found.addresses, vec![ip("192.168.1.20"), ip("8.8.8.8"), ip("2001:db8::7")]);
        assert_eq!(found.best_address().as_deref(), Some("192.168.1.20"));
        assert_eq!(found.port, 65535);
        let many = (1..=40u8).map(|last| ip(&format!("10.0.0.{last}")));
        assert_eq!(usable_addresses(many).len(), MAX_ADDRESSES);
    }

    #[test]
    fn a_saved_device_is_not_listed_twice_and_gets_its_address_refreshed() {
        let found = device(ID, "Slate", "192.168.1.50", 1445, 10);
        let other_id = "ffeeddccbbaa99887766554433221100";
        // Known by its device id, saved with an older address: refreshed, not offered.
        let moved = SavedRef { record_id: "dev-1".into(), uid: Some(ID.into()), address: Some("192.168.1.20".into()), port: 1445 };
        assert_eq!(
            place(&found, &[moved.clone()], &[]),
            Placement::Saved { record_id: "dev-1".into(), refresh: Some(("192.168.1.50".into(), 1445)) }
        );
        // Same id, same address, another port: the port is refreshed too.
        let other_port = SavedRef { port: 1500, address: Some("192.168.1.50".into()), ..moved.clone() };
        assert!(matches!(place(&found, &[other_port], &[]), Placement::Saved { refresh: Some((_, 1445)), .. }));
        // Known by its id and already at that address: nothing to do.
        let current = SavedRef { address: Some("192.168.1.50".into()), ..moved.clone() };
        assert_eq!(place(&found, &[current], &[]), Placement::Saved { record_id: "dev-1".into(), refresh: None });
        // Saved over USB only (no address yet): it learns its Wi-Fi address.
        let cable_only = SavedRef { address: None, ..moved.clone() };
        assert!(matches!(place(&found, &[cable_only], &[]), Placement::Saved { refresh: Some(_), .. }));
        // Never reported an id, but saved with this address and port: the same device.
        let by_address = SavedRef { record_id: "dev-2".into(), uid: None, address: Some(" 192.168.1.50 ".into()), port: 1445 };
        assert_eq!(place(&found, &[by_address.clone()], &[]), Placement::Saved { record_id: "dev-2".into(), refresh: None });
        // The id wins over an address match with another record.
        assert!(matches!(place(&found, &[by_address, moved], &[]), Placement::Saved { record_id, .. } if record_id == "dev-1"));
        // Another device at another address, or the same address on another port: new.
        let stranger = SavedRef { record_id: "dev-3".into(), uid: Some(other_id.into()), address: Some("192.168.1.50".into()), port: 1500 };
        assert_eq!(place(&found, &[stranger], &[]), Placement::New);

        // The rows carry it: saved rows have `savedId` and are not offered.
        let mut table = Table::default();
        table.upsert(found.clone());
        table.upsert(device(other_id, "Second", "192.168.1.60", 1445, 11));
        let saved = [SavedRef { record_id: "dev-1".into(), uid: Some(ID.into()), address: Some("192.168.1.50".into()), port: 1445 }];
        let all = rows(&table, &saved, &[]);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].saved_id.as_deref(), Some("dev-1"));
        let offered: Vec<_> = all.iter().filter(|row| row.saved_id.is_none()).collect();
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].id, format!("net:{other_id}"));
        assert_eq!(offered[0].name, "Second");
        assert_eq!(offered[0].model.as_deref(), Some("Maker Slate"));
        assert_eq!((offered[0].address.as_str(), offered[0].port), ("192.168.1.60", 1445));
        let json = serde_json::to_value(offered[0]).unwrap();
        assert_eq!(json["deviceId"], other_id);
        assert_eq!(json["appVersion"], "0.26.1");
        assert_eq!(json["usbSerial"], serde_json::Value::Null);
    }

    #[test]
    fn a_device_on_usb_and_on_the_network_is_one_entry_with_both_routes() {
        let found = device(ID, "Slate", "192.168.1.50", 1445, 10);
        // The cable says the device's own address is the announced one.
        let cable = UsbRef { serial: "R52T".into(), uid: None, addresses: vec!["10.0.0.9".into(), "192.168.1.50".into()] };
        assert_eq!(place(&found, &[], &[cable.clone()]), Placement::WithUsb { serial: "R52T".into() });
        // Or its device id is known.
        let by_id = UsbRef { serial: "R58R".into(), uid: Some(ID.into()), addresses: Vec::new() };
        assert_eq!(place(&found, &[], &[by_id]), Placement::WithUsb { serial: "R58R".into() });
        // Another device on the cable is not it.
        let other = UsbRef { serial: "ZZZ".into(), uid: None, addresses: vec!["192.168.1.77".into()] };
        assert_eq!(place(&found, &[], &[other.clone()]), Placement::New);
        // A saved device stays a saved device even while it is also on USB.
        let saved = SavedRef { record_id: "dev-1".into(), uid: Some(ID.into()), address: Some("192.168.1.50".into()), port: 1445 };
        assert!(matches!(place(&found, &[saved], &[cable.clone()]), Placement::Saved { .. }));

        let mut table = Table::default();
        table.upsert(found);
        let all = rows(&table, &[], &[other, cable]);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].usb_serial.as_deref(), Some("R52T"));
        assert_eq!(all[0].saved_id, None);
    }

    #[test]
    fn entries_go_when_the_service_goes_and_the_list_is_bounded() {
        let mut table = Table::default();
        assert!(table.upsert(device(ID, "Slate", "192.168.1.50", 1445, 1_000)));
        // The same service again refreshes it: one entry, newer address and time, first seen kept.
        assert!(table.upsert(device(ID, "Slate", "192.168.1.51", 1445, 5_000)));
        assert_eq!(table.entries().len(), 1);
        assert_eq!(table.entries()[0].best_address().as_deref(), Some("192.168.1.51"));
        assert_eq!((table.entries()[0].first_seen_ms, table.entries()[0].last_seen_ms), (1_000, 5_000));
        // The same device under a new service name (it was renamed) replaces its old entry.
        assert!(table.upsert(device(ID, "Renamed", "192.168.1.51", 1445, 6_000)));
        assert_eq!(table.entries().len(), 1);
        assert_eq!(table.entries()[0].txt.name, "Renamed");

        // The service goes away: the entry goes, by its service name.
        assert!(table.remove("Slate._uberdisplay._tcp.local.").is_none());
        let gone = table.remove("Renamed._uberdisplay._tcp.local.").unwrap();
        assert_eq!(gone.txt.id, ID);
        assert!(table.entries().is_empty());

        // Entries that were not seen for too long expire; fresher ones stay.
        table.upsert(device(ID, "Old", "192.168.1.50", 1445, 1_000));
        table.upsert(device("ffeeddccbbaa99887766554433221100", "Fresh", "192.168.1.60", 1445, 100_000));
        let expired = table.expire(130_000, 120_000);
        assert_eq!(expired.len(), 1);
        assert_eq!(expired[0].txt.name, "Old");
        assert_eq!(table.entries().len(), 1);
        assert!(table.expire(130_000, 120_000).is_empty());
        assert_eq!(table.clear(), 1);

        // No more than the cap, however many announce themselves.
        for index in 0..(MAX_ENTRIES as u32 + 10) {
            let kept = table.upsert(device(&format!("{index:032x}"), &format!("Device {index}"), "192.168.1.50", 1445, 1));
            assert_eq!(kept, (index as usize) < MAX_ENTRIES);
        }
        assert_eq!(table.entries().len(), MAX_ENTRIES);
        // One that is already listed is still refreshed when the table is full.
        assert!(table.upsert(device(&format!("{:032x}", 3), "Device 3", "192.168.1.99", 1445, 2)));
    }

    #[test]
    fn discovery_is_off_unless_the_owner_switched_it_on() {
        assert_eq!(NetworkSettings::default(), NetworkSettings { enabled: false, auto_connect_saved: false });
        let dir = std::env::temp_dir().join(format!("uberdisplay-netdisc-{}-{}", std::process::id(), now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        // No file, a damaged file, a partial file.
        assert!(!load_settings_from(&dir).enabled);
        std::fs::write(dir.join(SETTINGS_FILE), "{ not json").unwrap();
        assert!(!load_settings_from(&dir).enabled);
        std::fs::write(dir.join(SETTINGS_FILE), r#"{"autoConnectSaved":true}"#).unwrap();
        assert_eq!(load_settings_from(&dir), NetworkSettings { enabled: false, auto_connect_saved: true });
        std::fs::write(dir.join(SETTINGS_FILE), r#"{"enabled":true}"#).unwrap();
        assert!(load_settings_from(&dir).enabled);
        let _ = std::fs::remove_dir_all(dir);
        // Nothing runs in this process: off, no interfaces listed, a message that says how.
        let status = status();
        assert_eq!(status.state, "off");
        assert!(status.interfaces.is_empty() && status.devices.is_empty());
        assert!(status.message.contains("Find devices on the network automatically"));
        assert!(report_section(true).contains("State: off"));
    }
}
