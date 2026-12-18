//! The devices as the user sees them: registry records joined with their live connections.
//!
//! `device_store` knows what is saved, `host_transport` knows what is connected. This module
//! sits on top of both: it builds the list the GUI shows, carries out the user's actions
//! (add, rename, forget, connect, ...) and reacts to what the connections report (a device
//! naming itself, a profile arriving).

use serde::Serialize;

use crate::adb_bridge;
use crate::app_state::{InputPermissions, SessionLifecycle, SessionStats};
use crate::device_store::{
    self, now_ms, sanitize_name, DeviceRecord, DEFAULT_PORT, TRANSPORT_TCP, TRANSPORT_USB,
};
use crate::host_transport::{self, ConnectOptions, Endpoint, LinkState, LinkStats};
use crate::profile_sync::{self, SyncStatus};
use crate::protocol::device::{
    DeviceInfoPacket, DEVICE_CAP_KEYBOARD, DEVICE_CAP_MACRO_PAD, DEVICE_CAP_PEN,
    DEVICE_CAP_PROFILE_SYNC, DEVICE_CAP_SET_NAME, DEVICE_CAP_TOUCH, DEVICE_CAP_VIDEO,
};
use crate::session_state;

// ---------------------------------------------------------------------------------------------
// The list
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityView {
    /// The device accepts a friendly name from the host.
    pub set_name: bool,
    pub profile_sync: bool,
    pub touch: bool,
    pub pen: bool,
    pub keyboard: bool,
    pub macro_pad: bool,
    pub video: bool,
}

impl CapabilityView {
    fn from_bits(bits: u32) -> Self {
        Self {
            set_name: bits & DEVICE_CAP_SET_NAME != 0,
            profile_sync: bits & DEVICE_CAP_PROFILE_SYNC != 0,
            touch: bits & DEVICE_CAP_TOUCH != 0,
            pen: bits & DEVICE_CAP_PEN != 0,
            keyboard: bits & DEVICE_CAP_KEYBOARD != 0,
            macro_pad: bits & DEVICE_CAP_MACRO_PAD != 0,
            video: bits & DEVICE_CAP_VIDEO != 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScreenView {
    pub width: u32,
    pub height: u32,
    /// 0 when the device did not say.
    pub refresh_hz: u32,
}

/// What is live between the host and the device right now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveView {
    /// The display stream is running to this device.
    pub display: bool,
    /// Input of that kind is being injected from this device (connected and permitted).
    pub keyboard: bool,
    pub touch: bool,
    pub pen: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InputView {
    /// Keys this device holds down on the host.
    pub keys_held: usize,
    /// Touch contacts of this device that are down.
    pub touch_contacts: usize,
    /// This device's stylus drives the host pen right now.
    pub owns_pen: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoView {
    pub width: i32,
    pub height: i32,
    pub codec: Option<String>,
    pub streaming: bool,
    /// Live stream numbers (frame rate, bitrate, ...) as `session_stats_snapshot` reports them.
    pub stats: SessionStats,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileView {
    /// `unsupported` when the device's app has no profile sync, otherwise the sync status:
    /// `idle`, `disabled`, `deviceDisabled`, `receiving`, `sending`, `requested`, `inSync`,
    /// `rejected`.
    pub status: String,
    pub error: Option<String>,
    /// Timestamp of the profile the device is known to hold, in Unix milliseconds.
    pub device_timestamp_ms: Option<u64>,
    /// Timestamp of the profile the host stores.
    pub host_timestamp_ms: Option<u64>,
    /// The device holds the profile the host stores.
    pub up_to_date: bool,
}

/// One row of the device list: the saved record plus its live state.
///
/// The first six fields are the shape the device list had before (`PairedDevice`), so older
/// frontend code keeps working.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceView {
    pub id: String,
    pub name: String,
    /// `tcp` or `usb`.
    pub transport: String,
    /// `Connected`, `Connecting`, `Waiting`, `Offline` or `Error`.
    pub status: String,
    /// `Just now`, `5 min ago`, ... or `None` when the device never connected.
    pub last_seen: Option<String>,
    pub input_permissions: InputPermissions,

    pub address: Option<String>,
    pub port: u16,
    pub adb_serial: Option<String>,
    pub target_display_id: Option<String>,
    pub auto_connect: bool,
    pub sync_enabled: bool,
    pub last_seen_ms: Option<u64>,
    /// The device's own stable id, once it reported one.
    pub device_uid: Option<String>,
    pub reported_name: Option<String>,
    pub model: Option<String>,
    pub app_version: Option<String>,
    /// The host's name for the device has not reached the device yet.
    pub name_pending_push: bool,
    pub capabilities: CapabilityView,
    pub screen: Option<ScreenView>,
    /// The device's display refresh rate in Hz, from its capabilities or its identity; `None`
    /// when it has not said.
    pub refresh_hz: Option<u32>,

    pub state: LinkState,
    /// Why the device is waiting or in error; `None` otherwise.
    pub state_reason: Option<String>,
    /// Kind of `state_reason`: `rejected` (the tablet turned this PC away; approve it on the
    /// tablet), `notListening` (USB: no session screen open, or turned away), `unreachable`
    /// or `lost`.
    pub state_reason_code: Option<String>,
    /// The device the display stream and the single-session commands act on.
    pub is_active: bool,
    pub connected_since_ms: Option<u64>,
    pub active: ActiveView,
    /// The device's permissions under the host-wide switches.
    pub effective_permissions: InputPermissions,
    pub input: InputView,
    /// The video session of this device. `None` unless it is the active device and configured.
    pub video: Option<VideoView>,
    /// Link counters. `None` while the device has no connection state.
    pub stats: Option<LinkStats>,
    pub usb_forward: Option<adb_bridge::ForwardInfo>,
    /// The device's app reported its identity (`DeviceInfo`). False for older apps.
    pub reports_identity: bool,
    pub profile: ProfileView,
}

fn status_label(state: LinkState) -> &'static str {
    match state {
        LinkState::Offline => "Offline",
        LinkState::Connecting => "Connecting",
        LinkState::Waiting => "Waiting",
        LinkState::Connected => "Connected",
        LinkState::Error => "Error",
    }
}

fn sync_status_label(status: SyncStatus) -> &'static str {
    match status {
        SyncStatus::Idle => "idle",
        SyncStatus::Disabled => "disabled",
        SyncStatus::DeviceDisabled => "deviceDisabled",
        SyncStatus::Receiving => "receiving",
        SyncStatus::Sending => "sending",
        SyncStatus::Requested => "requested",
        SyncStatus::InSync => "inSync",
        SyncStatus::Rejected => "rejected",
    }
}

/// "Just now", "5 min ago", "3 h ago", "2 d ago".
pub fn relative_time(then_ms: u64, now_ms: u64) -> String {
    let seconds = now_ms.saturating_sub(then_ms) / 1000;
    match seconds {
        0..=59 => "Just now".to_string(),
        60..=3_599 => format!("{} min ago", seconds / 60),
        3_600..=86_399 => format!("{} h ago", seconds / 3_600),
        _ => format!("{} d ago", seconds / 86_400),
    }
}

fn view_of(
    record: &DeviceRecord,
    link: Option<&host_transport::ConnectionSnapshot>,
    host_profile_ms: Option<u64>,
    now: u64,
) -> DeviceView {
    let state = link.map_or(LinkState::Offline, |link| link.state);
    let connected = state == LinkState::Connected;
    let is_active = link.is_some_and(|link| link.is_active);
    let effective = link.map_or_else(
        || InputPermissions {
            enable_input: false,
            touch: false,
            pen: false,
            keyboard: false,
        },
        |link| link.effective.clone(),
    );
    let session = session_state::snapshot();
    let streaming = connected && is_active && matches!(session.lifecycle, SessionLifecycle::Streaming);
    let video = match (&session.config, link) {
        (Some(config), Some(link)) if is_active && link.configured => Some(VideoView {
            width: config.width,
            height: config.height,
            codec: session
                .codec_id
                .map(|codec| crate::codec::codec_name(codec).to_string()),
            streaming,
            stats: session.stats.clone(),
        }),
        _ => None,
    };
    let live_info = link.and_then(|link| link.device_info.as_ref());
    let capability_bits = live_info.map_or(record.capabilities, |info| info.capabilities);
    let supports_sync = capability_bits & DEVICE_CAP_PROFILE_SYNC != 0;
    let last_seen_ms = if connected { Some(now) } else { record.last_seen_ms };
    let sync_status = match link {
        _ if !record.sync_enabled => "disabled",
        _ if !supports_sync => "unsupported",
        Some(link) => sync_status_label(link.sync_status),
        None => "idle",
    };

    DeviceView {
        id: record.id.clone(),
        name: record.name.clone(),
        transport: record.transport.clone(),
        status: status_label(state).to_string(),
        last_seen: last_seen_ms.map(|then| relative_time(then, now)),
        input_permissions: record.input_permissions.clone(),
        address: record.address.clone(),
        port: record.port,
        adb_serial: record.adb_serial.clone(),
        target_display_id: record.target_display_id.clone(),
        auto_connect: record.auto_connect,
        sync_enabled: record.sync_enabled,
        last_seen_ms,
        device_uid: record.device_uid.clone(),
        reported_name: record.reported_name.clone(),
        model: record.model.clone(),
        app_version: record.app_version.clone(),
        name_pending_push: record.name_pending_push,
        capabilities: CapabilityView::from_bits(capability_bits),
        screen: match (record.screen_width, record.screen_height) {
            (Some(width), Some(height)) => Some(ScreenView {
                width,
                height,
                refresh_hz: record.refresh_hz.unwrap_or(0),
            }),
            _ => None,
        },
        refresh_hz: link
            .and_then(|link| link.peer_refresh_hz)
            .map(u32::from)
            .or(record.refresh_hz),
        state,
        state_reason: link.and_then(|link| link.reason.clone()),
        state_reason_code: link.and_then(|link| link.reason_code).map(str::to_string),
        is_active,
        connected_since_ms: link.and_then(|link| link.connected_since_ms),
        active: ActiveView {
            display: streaming,
            keyboard: connected && effective.keyboard,
            touch: connected && effective.touch,
            pen: connected && effective.pen,
        },
        effective_permissions: effective,
        input: InputView {
            keys_held: link.map_or(0, |link| link.keys_held),
            touch_contacts: link.map_or(0, |link| link.touch_contacts),
            owns_pen: link.is_some_and(|link| link.owns_pen),
        },
        video,
        stats: link.map(|link| link.stats.clone()),
        usb_forward: link.and_then(|link| link.forward.clone()),
        reports_identity: live_info.is_some() || record.device_uid.is_some(),
        profile: ProfileView {
            status: sync_status.to_string(),
            error: link.and_then(|link| link.sync_error.clone()),
            device_timestamp_ms: record.profile_timestamp_ms,
            host_timestamp_ms: host_profile_ms,
            up_to_date: host_profile_ms.is_some() && record.profile_timestamp_ms == host_profile_ms,
        },
    }
}

/// Every known device with its live state, in the order they were added.
pub fn list_views() -> Vec<DeviceView> {
    let records = device_store::list();
    let links = host_transport::snapshots();
    let host_profile_ms = profile_sync::summary().map(|profile| profile.timestamp_ms);
    let now = now_ms();
    records
        .iter()
        .map(|record| {
            let link = links.iter().find(|link| link.id == record.id);
            view_of(record, link, host_profile_ms, now)
        })
        .collect()
}

pub fn view(id: &str) -> Option<DeviceView> {
    list_views().into_iter().find(|device| device.id == id)
}

// ---------------------------------------------------------------------------------------------
// User actions
// ---------------------------------------------------------------------------------------------

/// What `add_device` needs. Everything but the transport may be left out.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NewDevice {
    pub name: Option<String>,
    /// `tcp` (default) or `usb`.
    pub transport: Option<String>,
    pub address: Option<String>,
    pub port: Option<u16>,
    pub adb_serial: Option<String>,
    pub auto_connect: Option<bool>,
    pub target_display_id: Option<String>,
    pub input_permissions: Option<InputPermissions>,
    pub sync_enabled: Option<bool>,
}

fn clean(text: Option<String>) -> Option<String> {
    text.map(|text| text.trim().to_string()).filter(|text| !text.is_empty())
}

fn default_name(transport: &str, address: Option<&str>, serial: Option<&str>) -> String {
    match (transport, address, serial) {
        (TRANSPORT_USB, _, Some(serial)) => format!("Tablet (USB {serial})"),
        (TRANSPORT_USB, _, None) => "Tablet (USB)".to_string(),
        (_, Some(address), _) => format!("Tablet ({address})"),
        _ => "Tablet".to_string(),
    }
}

/// Adds a device to the registry. A device that is already known by its address and port, or
/// by its adb serial, is updated instead of being added twice. A Wi-Fi device may be added
/// without an address; it cannot be dialed until one is set.
pub fn add_device(new: NewDevice) -> Result<DeviceRecord, String> {
    let transport = device_store::normalize_transport(new.transport.as_deref().unwrap_or(TRANSPORT_TCP));
    let address = clean(new.address);
    let serial = clean(new.adb_serial);
    let port = new.port.filter(|port| *port != 0).unwrap_or(DEFAULT_PORT);
    let name = clean(new.name);
    let record = device_store::with(|registry| {
        let known = match (&address, &serial) {
            (Some(address), _) if transport == TRANSPORT_TCP => {
                registry.find_by_endpoint(address, port).map(|device| device.id.clone())
            }
            (_, Some(serial)) => registry.find_by_serial(serial).map(|device| device.id.clone()),
            _ => None,
        };
        if let Some(id) = known {
            return registry.update(&id, |device| {
                if let Some(name) = &name {
                    device.name = name.clone();
                    device.name_is_default = false;
                }
                device.transport = transport.clone();
                if let Some(auto_connect) = new.auto_connect {
                    device.auto_connect = auto_connect;
                }
            });
        }
        let mut record = DeviceRecord::new(
            name.as_deref()
                .unwrap_or(&default_name(&transport, address.as_deref(), serial.as_deref())),
            &transport,
        );
        record.name_is_default = name.is_none();
        record.address = address.clone();
        record.port = port;
        record.adb_serial = serial.clone();
        record.auto_connect = new.auto_connect.unwrap_or(false);
        record.target_display_id = clean(new.target_display_id.clone());
        record.sync_enabled = new.sync_enabled.unwrap_or(true);
        if let Some(permissions) = new.input_permissions.clone() {
            record.input_permissions = permissions;
        }
        registry.add(record)
    })?;
    host_transport::notify_changed();
    Ok(record)
}

/// Gives a device a friendly name. The name is cleaned and made unique, saved, and sent to the
/// device when it is connected and accepts names; otherwise it is sent at the next connect.
pub fn rename_device(id: &str, name: &str) -> Result<DeviceRecord, String> {
    if name.trim().is_empty() {
        return Err("Enter a name for the device.".to_string());
    }
    let record = device_store::update(id, |device| {
        device.name = sanitize_name(name);
        device.name_is_default = false;
        device.name_pending_push = true;
    })?;
    let sent = host_transport::send_device_name(id, &record.name);
    let record = if sent {
        device_store::update(id, |device| device.name_pending_push = false)?
    } else {
        record
    };
    host_transport::notify_changed();
    Ok(record)
}

/// Disconnects a device and removes it from the registry.
pub fn forget_device(id: &str) -> Result<bool, String> {
    host_transport::forget_device(id);
    let removed = device_store::with(|registry| registry.remove(id))?;
    host_transport::notify_changed();
    Ok(removed)
}

fn endpoint_of(record: &DeviceRecord) -> Result<Endpoint, String> {
    if record.transport == TRANSPORT_USB {
        return Ok(Endpoint::Usb {
            serial: record.adb_serial.clone(),
            device_port: record.port,
        });
    }
    match record.address.as_deref().map(str::trim) {
        Some(address) if !address.is_empty() => Ok(Endpoint::Tcp {
            host: address.to_string(),
            port: record.port,
        }),
        _ => Err(format!(
            "No address is saved for {}. Edit the device and enter the tablet's IP address, or \
             connect it over USB.",
            record.name
        )),
    }
}

fn options_of(record: &DeviceRecord) -> ConnectOptions {
    ConnectOptions {
        keep_trying: record.auto_connect,
        permissions: record.input_permissions.clone(),
        target_display: record.target_display_id.clone(),
        sync_enabled: record.sync_enabled,
    }
}

/// Makes `id` the active device unless another device is active and connected.
fn activate_if_free(id: &str) {
    let busy = host_transport::active_device()
        .is_some_and(|active| active != id && host_transport::is_device_connected(&active));
    if !busy {
        host_transport::set_active_device(Some(id));
    }
}

/// Dials a device from its registry record and waits for the first attempt. Devices that are
/// already connected stay as they are.
pub fn connect_device(id: &str) -> Result<(), String> {
    let record = device_store::get(id).ok_or_else(|| format!("Unknown device {id}"))?;
    if host_transport::is_device_connected(id) {
        return Ok(());
    }
    let endpoint = endpoint_of(&record)?;
    activate_if_free(id);
    host_transport::connect_endpoint(id, endpoint, options_of(&record))
}

pub fn disconnect_device(id: &str) -> Result<(), String> {
    host_transport::disconnect_device(id)
}

/// Starts connecting every device that is set to auto-connect and is not connected. Returns
/// how many were started. Runs at startup; the dialing happens in the background.
pub fn auto_connect_all() -> usize {
    connect_matching(|record| record.auto_connect)
}

/// Starts connecting every device that can be dialed and is not connected.
pub fn connect_all() -> usize {
    connect_matching(|_| true)
}

fn connect_matching(wanted: impl Fn(&DeviceRecord) -> bool) -> usize {
    let mut started = 0;
    for record in device_store::list() {
        if !wanted(&record) || host_transport::is_device_connected(&record.id) {
            continue;
        }
        let busy = host_transport::snapshot(&record.id).is_some_and(|link| {
            matches!(link.state, LinkState::Connecting | LinkState::Waiting)
        });
        if busy {
            continue;
        }
        let Ok(endpoint) = endpoint_of(&record) else {
            continue;
        };
        activate_if_free(&record.id);
        host_transport::connect_in_background(&record.id, endpoint, options_of(&record));
        started += 1;
    }
    started
}

/// Switches auto-connect for a device. Switching it on starts connecting when the device is
/// not connected; switching it off stops a wait in progress.
pub fn set_auto_connect(id: &str, auto_connect: bool) -> Result<DeviceRecord, String> {
    let record = device_store::update(id, |device| device.auto_connect = auto_connect)?;
    host_transport::set_keep_trying(id, auto_connect);
    if auto_connect {
        connect_matching(|candidate| candidate.id == id);
    }
    host_transport::notify_changed();
    Ok(record)
}

/// Sets the display a device's touch and pen map onto (a GDI device name such as
/// `\\.\DISPLAY2`); `None` follows the session's display target.
pub fn set_target_display(id: &str, display_id: Option<String>) -> Result<DeviceRecord, String> {
    let display_id = clean(display_id);
    let record = device_store::update(id, |device| device.target_display_id = display_id.clone())?;
    host_transport::set_device_target_display(id, display_id);
    host_transport::notify_changed();
    Ok(record)
}

/// Sets a device's input permissions. What a permission that is now off still held is
/// released at once.
pub fn set_input_permissions(id: &str, permissions: InputPermissions) -> Result<DeviceRecord, String> {
    let record = device_store::update(id, |device| device.input_permissions = permissions.clone())?;
    host_transport::set_device_permissions(id, permissions);
    Ok(record)
}

/// Switches profile sync with a device (the per-device opt-out).
pub fn set_sync_enabled(id: &str, enabled: bool) -> Result<DeviceRecord, String> {
    let record = device_store::update(id, |device| device.sync_enabled = enabled)?;
    host_transport::set_sync_enabled(id, enabled);
    Ok(record)
}

/// Runs a profile sync with a connected device now.
pub fn sync_profile_now(id: &str) -> Result<(), String> {
    if device_store::get(id).is_none() {
        return Err(format!("Unknown device {id}"));
    }
    host_transport::sync_now(id)
}

/// Changes how a device is reached. A connected device keeps its link until it is reconnected.
pub fn set_endpoint(
    id: &str,
    transport: Option<String>,
    address: Option<String>,
    port: Option<u16>,
    adb_serial: Option<String>,
) -> Result<DeviceRecord, String> {
    let record = device_store::update(id, |device| {
        if let Some(transport) = &transport {
            device.transport = device_store::normalize_transport(transport);
        }
        if let Some(address) = &address {
            device.address = clean(Some(address.clone()));
        }
        if let Some(port) = port.filter(|port| *port != 0) {
            device.port = port;
        }
        if let Some(serial) = &adb_serial {
            device.adb_serial = clean(Some(serial.clone()));
        }
    })?;
    host_transport::notify_changed();
    Ok(record)
}

/// Connects to `host:port` for the single-session commands: finds the device with that
/// address or adds one, makes it the active device and dials it. Returns the device id.
pub fn connect_adhoc_tcp(host: &str, port: u16) -> Result<String, String> {
    let host = host.trim();
    if host.is_empty() {
        return Err("Enter the tablet's IP address.".to_string());
    }
    let record = add_device(NewDevice {
        transport: Some(TRANSPORT_TCP.to_string()),
        address: Some(host.to_string()),
        port: Some(port),
        ..NewDevice::default()
    })?;
    host_transport::set_active_device(Some(&record.id));
    host_transport::connect_endpoint(&record.id, endpoint_of(&record)?, options_of(&record))?;
    Ok(record.id)
}

/// Connects over USB for the single-session commands: finds the device with that adb serial
/// (or the only attached one) or adds it, makes it the active device and dials it.
pub fn connect_adhoc_usb(serial: Option<&str>) -> Result<(String, adb_bridge::ForwardInfo), String> {
    // Resolve "the only attached device" first, so it maps to one registry record.
    let attached = adb_bridge::list_devices()?;
    let device = adb_bridge::select_device(&attached, serial)?;
    let record = add_device(NewDevice {
        name: None,
        transport: Some(TRANSPORT_USB.to_string()),
        adb_serial: Some(device.serial.clone()),
        port: Some(adb_bridge::DEVICE_PORT),
        ..NewDevice::default()
    })?;
    if record.model.is_none() {
        if let Some(model) = &device.model {
            let _ = device_store::update(&record.id, |saved| saved.model = Some(model.clone()));
        }
    }
    host_transport::set_active_device(Some(&record.id));
    host_transport::connect_endpoint(&record.id, endpoint_of(&record)?, options_of(&record))?;
    let forward = adb_bridge::forward_of(&record.id)
        .ok_or_else(|| "The adb forward is gone.".to_string())?;
    Ok((record.id, forward))
}

// ---------------------------------------------------------------------------------------------
// What the connections report
// ---------------------------------------------------------------------------------------------

pub(crate) fn on_connected(id: &str) {
    let _ = device_store::update(id, |device| device.last_seen_ms = Some(now_ms()));
}

pub(crate) fn on_disconnected(id: &str) {
    let _ = device_store::update(id, |device| device.last_seen_ms = Some(now_ms()));
}

pub(crate) fn on_usb_serial(id: &str, serial: &str) {
    let _ = device_store::update(id, |device| device.adb_serial = Some(serial.to_string()));
}

pub(crate) fn on_refresh_rate(id: &str, refresh_hz: u16) {
    let _ = device_store::update(id, |device| device.refresh_hz = Some(refresh_hz as u32));
}

pub(crate) fn on_profile_synced(id: &str, timestamp_ms: u64) {
    let _ = device_store::update(id, |device| device.profile_timestamp_ms = Some(timestamp_ms));
}

/// What to do about names after a device reported itself.
#[derive(Debug, PartialEq, Eq)]
struct NameDecision {
    /// The name the registry should hold.
    name: String,
    name_is_default: bool,
    /// Send the registry name to the device.
    push: bool,
}

/// Reconciles the host's name for a device with the name the device reports.
///
/// - A rename made on the host while the device was away wins and is pushed.
/// - Otherwise a name the device reports is adopted (the device was renamed on its own
///   screen, or is seen for the first time). When it clashes with another device it gets a
///   counter, and the device is told its unique name.
/// - A device without a name of its own is told the host's name, unless that name is only a
///   placeholder; a placeholder is replaced by the model.
fn decide_name(
    record: &DeviceRecord,
    others: &[DeviceRecord],
    reported_name: &str,
    model: &str,
    accepts_name: bool,
) -> NameDecision {
    let reported = reported_name.trim();
    if record.name_pending_push {
        return NameDecision {
            name: record.name.clone(),
            name_is_default: false,
            push: accepts_name && sanitize_name(reported) != record.name,
        };
    }
    if !reported.is_empty() {
        let name = device_store::unique_name(others, reported, Some(&record.id));
        let push = accepts_name && name != reported;
        return NameDecision {
            name,
            name_is_default: false,
            push,
        };
    }
    if record.name_is_default {
        let name = if model.trim().is_empty() {
            record.name.clone()
        } else {
            device_store::unique_name(others, model, Some(&record.id))
        };
        return NameDecision {
            name,
            name_is_default: true,
            push: false,
        };
    }
    NameDecision {
        name: record.name.clone(),
        name_is_default: false,
        push: accepts_name,
    }
}

/// A device said who it is: save it, settle the names, and fold in a second record that turns
/// out to be the same tablet (for example one added by USB and one by Wi-Fi).
pub(crate) fn on_device_info(id: &str, info: &DeviceInfoPacket) {
    let uid = info.device_uid();
    let has_uid = info.device_id != [0u8; 16];
    let accepts_name = info.capabilities & DEVICE_CAP_SET_NAME != 0;

    // A duplicate is merged only while it is not in use itself.
    let duplicate = if has_uid {
        device_store::with(|registry| {
            registry
                .find_by_uid(&uid)
                .filter(|other| other.id != id)
                .map(|other| other.id.clone())
        })
        .filter(|other| {
            host_transport::snapshot(other).map_or(true, |link| link.state == LinkState::Offline)
        })
    } else {
        None
    };
    if let Some(other) = &duplicate {
        host_transport::forget_device(other);
    }

    let push = device_store::with(|registry| {
        if registry.get(id).is_none() {
            return None;
        }
        if let Some(other) = &duplicate {
            let _ = registry.merge(id, other);
        }
        let record = registry.get(id)?.clone();
        let decision = decide_name(&record, registry.devices(), &info.name, &info.model, accepts_name);
        let updated = registry
            .update(id, |device| {
                if has_uid {
                    device.device_uid = Some(uid.clone());
                }
                device.reported_name = clean(Some(info.name.clone()));
                device.model = clean(Some(info.model.clone())).or(device.model.take());
                device.app_version = clean(Some(info.app_version.clone()));
                device.capabilities = info.capabilities;
                if info.screen_width > 0 && info.screen_height > 0 {
                    device.screen_width = Some(info.screen_width as u32);
                    device.screen_height = Some(info.screen_height as u32);
                    device.refresh_hz = (info.refresh_hz > 0).then_some(info.refresh_hz as u32);
                }
                device.name = decision.name.clone();
                device.name_is_default = decision.name_is_default;
                // Whatever was pending is settled by this exchange: either it is pushed now or
                // the device cannot take a name.
                device.name_pending_push = false;
            })
            .ok()?;
        decision.push.then_some(updated.name)
    });
    if let Some(name) = push {
        host_transport::send_device_name(id, &name);
    }
    if duplicate.is_some() {
        // The merged record may carry other settings than the link was opened with.
        if let Some(record) = device_store::get(id) {
            host_transport::set_device_permissions(id, record.input_permissions.clone());
            host_transport::set_device_target_display(id, record.target_display_id.clone());
            host_transport::set_sync_enabled(id, record.sync_enabled);
            host_transport::set_keep_trying(id, record.auto_connect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(name: &str) -> DeviceRecord {
        DeviceRecord::new(name, "tcp")
    }

    #[test]
    fn relative_times_read_naturally() {
        let now = 10_000_000_000;
        assert_eq!(relative_time(now, now), "Just now");
        assert_eq!(relative_time(now - 59_000, now), "Just now");
        assert_eq!(relative_time(now - 5 * 60_000, now), "5 min ago");
        assert_eq!(relative_time(now - 3 * 3_600_000, now), "3 h ago");
        assert_eq!(relative_time(now - 2 * 86_400_000, now), "2 d ago");
        // A clock that went backwards does not underflow.
        assert_eq!(relative_time(now + 5_000, now), "Just now");
    }

    #[test]
    fn a_reported_name_is_adopted() {
        let mut device = record("Tablet (192.168.1.20)");
        device.name_is_default = true;
        let decision = decide_name(&device, &[device.clone()], "Sofa tablet", "SM-X710", true);
        assert_eq!(
            decision,
            NameDecision {
                name: "Sofa tablet".to_string(),
                name_is_default: false,
                push: false,
            }
        );
    }

    #[test]
    fn a_host_rename_made_while_away_wins_and_is_pushed() {
        let mut device = record("Studio");
        device.name_pending_push = true;
        let decision = decide_name(&device, &[device.clone()], "Old name", "SM-X710", true);
        assert_eq!(decision.name, "Studio");
        assert!(decision.push);
        // Nothing to send when the device already shows that name, or cannot take one.
        assert!(!decide_name(&device, &[device.clone()], "Studio", "", true).push);
        assert!(!decide_name(&device, &[device.clone()], "Old name", "", false).push);
    }

    #[test]
    fn a_clashing_reported_name_gets_a_counter_and_the_device_is_told() {
        let taken = record("Tablet");
        let mut device = record("Tablet (USB R5)");
        device.name_is_default = true;
        let all = [taken, device.clone()];
        let decision = decide_name(&device, &all, "Tablet", "", true);
        assert_eq!(decision.name, "Tablet (2)");
        assert!(decision.push);
        // Once the device shows the unique name, things are settled.
        let mut settled = device.clone();
        settled.name = "Tablet (2)".to_string();
        settled.name_is_default = false;
        let all = [all[0].clone(), settled.clone()];
        let decision = decide_name(&settled, &all, "Tablet (2)", "", true);
        assert_eq!(decision.name, "Tablet (2)");
        assert!(!decision.push);
    }

    #[test]
    fn a_placeholder_name_becomes_the_model_and_is_not_pushed() {
        let mut device = record("Tablet (192.168.1.20)");
        device.name_is_default = true;
        let decision = decide_name(&device, &[device.clone()], "", "samsung SM-X710", true);
        assert_eq!(decision.name, "samsung SM-X710");
        assert!(decision.name_is_default);
        assert!(!decision.push);
    }

    #[test]
    fn a_name_the_user_chose_is_given_to_a_device_without_one() {
        let device = record("Kitchen");
        let decision = decide_name(&device, &[device.clone()], "", "SM-X710", true);
        assert_eq!(decision.name, "Kitchen");
        assert!(decision.push);
        assert!(!decide_name(&device, &[device.clone()], "", "SM-X710", false).push);
    }

    #[test]
    fn capability_bits_map_to_flags() {
        let view = CapabilityView::from_bits(DEVICE_CAP_SET_NAME | DEVICE_CAP_PEN);
        assert!(view.set_name && view.pen);
        assert!(!view.profile_sync && !view.touch && !view.keyboard && !view.macro_pad);
    }

    #[test]
    fn an_offline_device_shows_its_saved_state() {
        let mut device = record("Sofa");
        device.address = Some("192.168.1.20".into());
        device.last_seen_ms = Some(1_000_000);
        device.capabilities = DEVICE_CAP_PROFILE_SYNC;
        device.profile_timestamp_ms = Some(77);
        let view = view_of(&device, None, Some(77), 1_000_000 + 120_000);
        assert_eq!(view.status, "Offline");
        assert_eq!(view.state, LinkState::Offline);
        assert_eq!(view.last_seen.as_deref(), Some("2 min ago"));
        assert!(!view.active.keyboard && !view.active.display);
        assert!(!view.effective_permissions.keyboard);
        assert!(view.stats.is_none() && view.video.is_none());
        assert_eq!(view.profile.status, "idle");
        assert!(view.profile.up_to_date);

        device.sync_enabled = false;
        assert_eq!(view_of(&device, None, Some(77), 0).profile.status, "disabled");
        device.sync_enabled = true;
        device.capabilities = 0;
        assert_eq!(view_of(&device, None, None, 0).profile.status, "unsupported");
    }

    #[test]
    fn the_view_keeps_the_legacy_field_names() {
        let view = view_of(&record("Sofa"), None, None, 0);
        let json = serde_json::to_value(&view).unwrap();
        for key in ["id", "name", "transport", "status", "lastSeen", "inputPermissions"] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
        assert_eq!(json["state"], "offline");
        assert_eq!(json["inputPermissions"]["enableInput"], true);
        assert_eq!(json["profile"]["status"], "unsupported");
    }

    /// A tablet on a local socket that says who it is, like the app does after connecting.
    struct TestTablet {
        stream: std::net::TcpStream,
    }

    impl TestTablet {
        fn accept(listener: &std::net::TcpListener) -> Self {
            use std::io::Read;
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut handshake = [0u8; 18];
            stream.read_exact(&mut handshake).unwrap();
            Self { stream }
        }

        fn send_info(&mut self, id_byte: u8, name: &str) {
            use std::io::Write;
            let packet = crate::protocol::device::build_device_info_packet(&DeviceInfoPacket {
                version: 1,
                device_id: [id_byte; 16],
                capabilities: DEVICE_CAP_SET_NAME | DEVICE_CAP_KEYBOARD,
                screen_width: 2560,
                screen_height: 1600,
                refresh_hz: 120,
                name: name.to_string(),
                model: "Test Tab S9".to_string(),
                app_version: "0.4.0".to_string(),
            });
            let mut framed = (packet.len() as u32).to_le_bytes().to_vec();
            framed.extend_from_slice(&packet);
            let mut wire = Vec::new();
            crate::protocol::framing::write_stream_chunks(0, &framed, &mut wire);
            self.stream.write_all(&wire).unwrap();
        }

        /// The next packet of `data_type` from the host. Each small packet is one chunk.
        fn expect(&mut self, data_type: u8) -> Vec<u8> {
            use std::io::Read;
            loop {
                let mut header = [0u8; 3];
                self.stream.read_exact(&mut header).expect("host packet");
                let mut chunk = vec![0u8; u16::from_le_bytes([header[1], header[2]]) as usize];
                self.stream.read_exact(&mut chunk).unwrap();
                if chunk[4] == data_type {
                    return chunk[4..].to_vec();
                }
            }
        }
    }

    fn wait_for(what: &str, condition: impl Fn() -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !condition() {
            assert!(std::time::Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// A registry device on a local port whose input is never injected.
    fn local_device(listener: &std::net::TcpListener, name: Option<&str>) -> DeviceRecord {
        add_device(NewDevice {
            name: name.map(str::to_string),
            address: Some("127.0.0.1".into()),
            port: Some(listener.local_addr().unwrap().port()),
            input_permissions: Some(InputPermissions {
                enable_input: false,
                touch: false,
                pen: false,
                keyboard: false,
            }),
            ..NewDevice::default()
        })
        .unwrap()
    }

    /// Connects without touching the active device, which other tests rely on.
    fn dial(record: &DeviceRecord) {
        host_transport::connect_endpoint(&record.id, endpoint_of(record).unwrap(), options_of(record))
            .unwrap();
    }

    #[test]
    fn a_connected_tablet_names_itself_and_takes_a_new_name_from_the_host() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let record = local_device(&listener, None);
        assert!(record.name_is_default);
        dial(&record);
        let mut tablet = TestTablet::accept(&listener);
        tablet.send_info(0xD1, "Reading tablet");

        wait_for("the reported name", || {
            device_store::get(&record.id).unwrap().name == "Reading tablet"
        });
        let saved = device_store::get(&record.id).unwrap();
        assert!(!saved.name_is_default);
        assert_eq!(saved.device_uid.as_deref(), Some("d1".repeat(16).as_str()));
        assert_eq!(saved.model.as_deref(), Some("Test Tab S9"));
        assert_eq!(saved.app_version.as_deref(), Some("0.4.0"));
        assert_eq!((saved.screen_width, saved.refresh_hz), (Some(2560), Some(120)));
        assert!(saved.last_seen_ms.is_some());

        let shown = view(&record.id).unwrap();
        assert_eq!(shown.state, LinkState::Connected);
        assert_eq!(shown.status, "Connected");
        assert_eq!(shown.last_seen.as_deref(), Some("Just now"));
        assert!(shown.capabilities.set_name && shown.capabilities.keyboard);
        assert!(shown.reports_identity);
        // Permissions are off for this device, so nothing is live.
        assert!(!shown.active.keyboard && !shown.active.touch && !shown.active.pen);
        assert_eq!(shown.profile.status, "unsupported");
        assert!(shown.stats.is_some());

        // Renaming on the host reaches the tablet at once.
        let renamed = rename_device(&record.id, "Desk").unwrap();
        assert!(!renamed.name_pending_push);
        assert_eq!(tablet.expect(19), vec![19, 4, 0, b'D', b'e', b's', b'k']);
        // The tablet confirms with its new name; nothing changes and nothing loops.
        tablet.send_info(0xD1, "Desk");
        // A rename made on the tablet itself is adopted by the host.
        tablet.send_info(0xD1, "Studio");
        wait_for("the tablet's rename", || {
            device_store::get(&record.id).unwrap().name == "Studio"
        });

        forget_device(&record.id).unwrap();
        assert!(view(&record.id).is_none());
    }

    #[test]
    fn a_rename_made_while_the_tablet_was_away_is_sent_when_it_connects() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let record = local_device(&listener, Some("Away tablet"));
        let renamed = rename_device(&record.id, "Kitchen wall").unwrap();
        assert!(renamed.name_pending_push);

        dial(&renamed);
        let mut tablet = TestTablet::accept(&listener);
        tablet.send_info(0xD2, "Old name on the tablet");
        let set_name = tablet.expect(19);
        assert_eq!(&set_name[3..], b"Kitchen wall");
        let saved = device_store::get(&record.id).unwrap();
        assert_eq!(saved.name, "Kitchen wall");
        assert!(!saved.name_pending_push);
        assert_eq!(saved.reported_name.as_deref(), Some("Old name on the tablet"));
        forget_device(&record.id).unwrap();
    }

    #[test]
    fn the_same_tablet_added_twice_becomes_one_device() {
        // Known from an earlier USB session, with settings the user made.
        let mut usb = DeviceRecord::new("Drawing tablet", "usb");
        usb.adb_serial = Some("TESTSERIAL-D3".into());
        usb.device_uid = Some("d3".repeat(16));
        usb.auto_connect = false;
        usb.target_display_id = Some(r"\\.\DISPLAY7".into());
        usb.created_ms = 1;
        let usb = device_store::with(|registry| registry.add(usb)).unwrap();

        // Now it is added again by address and says who it is.
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let wifi = local_device(&listener, None);
        dial(&wifi);
        let mut tablet = TestTablet::accept(&listener);
        tablet.send_info(0xD3, "");

        wait_for("the merge", || device_store::get(&usb.id).is_none());
        let merged = device_store::get(&wifi.id).unwrap();
        assert_eq!(merged.name, "Drawing tablet");
        assert_eq!(merged.adb_serial.as_deref(), Some("TESTSERIAL-D3"));
        assert_eq!(merged.address.as_deref(), Some("127.0.0.1"));
        assert_eq!(merged.target_display_id.as_deref(), Some(r"\\.\DISPLAY7"));
        assert!(host_transport::is_device_connected(&wifi.id));
        // The name the user chose is given to the tablet, which had none.
        assert_eq!(&tablet.expect(19)[3..], b"Drawing tablet");
        forget_device(&wifi.id).unwrap();
    }

    #[test]
    fn adding_a_known_address_does_not_duplicate_it() {
        // Uses the process-wide registry with an address no other test uses.
        let first = add_device(NewDevice {
            address: Some("203.0.113.77".into()),
            ..NewDevice::default()
        })
        .unwrap();
        assert_eq!(first.name, "Tablet (203.0.113.77)");
        assert!(first.name_is_default);
        let again = add_device(NewDevice {
            address: Some(" 203.0.113.77 ".into()),
            port: Some(DEFAULT_PORT),
            name: Some("Named".into()),
            ..NewDevice::default()
        })
        .unwrap();
        assert_eq!(again.id, first.id);
        assert_eq!(again.name, "Named");
        assert!(!again.name_is_default);

        // Renaming while offline is remembered for the next connect.
        let renamed = rename_device(&first.id, "  Desk  ").unwrap();
        assert_eq!(renamed.name, "Desk");
        assert!(renamed.name_pending_push);
        assert!(rename_device(&first.id, "   ").is_err());
        assert!(forget_device(&first.id).unwrap());
        assert!(device_store::get(&first.id).is_none());
    }
}
