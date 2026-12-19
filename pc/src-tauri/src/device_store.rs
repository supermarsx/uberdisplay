//! The device registry: every tablet the host knows, saved in the app data folder.
//!
//! One record per device, keyed by a stable host-side id. The record holds what the user set
//! (friendly name, input permissions, target display, auto-connect, sync opt-out), how to
//! reach the device (address and port and/or adb serial) and what the device last said about
//! itself. The older `paired_devices.json` is migrated on first load.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::app_state::{HostSettings, InputPermissions};
use crate::input_config::InputOverrides;
use crate::protocol::device::DisplayCapsPacket;
use crate::usb_transport::UsbMode;

/// Smallest and largest stream or display size a device may be set to, per side.
pub const MIN_SIDE: u16 = 160;
pub const MAX_SIDE: u16 = 8192;

/// A display mode saved for a device: the size and refresh rate its display should run in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayModeSetting {
    pub width: u16,
    pub height: u16,
    /// 0 follows the refresh rate the device reports.
    #[serde(default)]
    pub refresh_hz: u16,
}

impl DisplayModeSetting {
    /// The mode with its numbers in range, or `None` when it names no usable size.
    pub fn cleaned(self) -> Option<Self> {
        (self.width >= MIN_SIDE && self.height >= MIN_SIDE).then_some(Self {
            width: self.width.min(MAX_SIDE) & !1,
            height: self.height.min(MAX_SIDE) & !1,
            refresh_hz: self.refresh_hz.min(480),
        })
    }
}

/// How a device's settings profile is synced.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncMode {
    /// One profile for all devices in this mode: the newest wins and is pushed to the others.
    #[default]
    Shared,
    /// The host keeps this device's profile under the device's id. The shared profile is not
    /// pushed to it and its profile is not adopted as the shared one.
    Separate,
}

/// Stream settings a device sets for itself. Each field that is `None` follows the host's
/// stream settings, which are the defaults for every device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StreamOverrides {
    /// Preferred codec, by the names the host settings use ("H.264 High", "H.265 HEVC", ...).
    pub codec: Option<String>,
    /// Quality, 10 to 100.
    pub quality: Option<u8>,
    /// Frame rate cap in Hz.
    pub refresh_cap_hz: Option<u16>,
    /// Automatic frame rate: the device's reported maximum. Wins over `refresh_cap_hz`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_auto: Option<bool>,
    /// "Set the maximum frame rate manually": use `refresh_cap_hz` even above what the
    /// device reports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manual_max_fps: Option<bool>,
    /// Frames between keyframes.
    pub keyframe_interval: Option<u16>,
    /// Size of the encoded picture. Both set, or neither; unset follows the device's display
    /// mode (the one saved for it, else the one it reports).
    pub width: Option<u16>,
    pub height: Option<u16>,
    /// Which encoder is used: `auto`, `hardware` or `software`. Unset is `auto`.
    pub encoder: Option<String>,
    /// How the display is fitted to this device's screen: `fit`, `fill`, `oneToOne` or
    /// `stretch`. Unset follows the host setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scaling: Option<String>,
    /// Whether fit and fill may enlarge the picture on the host. Unset follows the host setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_upscale: Option<bool>,
    /// The kinds of input this device is used for ("Touch + Pen", see `input_mode`). Unset
    /// follows the host setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_mode: Option<String>,
}

/// The encoder names a device may be set to.
pub const ENCODER_CHOICES: [&str; 3] = ["auto", "hardware", "software"];

impl StreamOverrides {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Brings the values into range and drops empty ones, so what is saved can be used as is.
    pub fn cleaned(self) -> Self {
        let size = self
            .width
            .zip(self.height)
            .filter(|(width, height)| *width >= MIN_SIDE && *height >= MIN_SIDE)
            .map(|(width, height)| (width.min(MAX_SIDE) & !1, height.min(MAX_SIDE) & !1));
        Self {
            codec: self
                .codec
                .map(|codec| codec.trim().to_string())
                .filter(|codec| !codec.is_empty()),
            quality: self.quality.map(|quality| quality.clamp(10, 100)),
            refresh_cap_hz: self.refresh_cap_hz.filter(|hz| *hz > 0).map(|hz| hz.min(480)),
            refresh_auto: self.refresh_auto.filter(|on| *on),
            manual_max_fps: self.manual_max_fps.filter(|on| *on),
            keyframe_interval: self.keyframe_interval,
            width: size.map(|size| size.0),
            height: size.map(|size| size.1),
            encoder: self
                .encoder
                .map(|encoder| encoder.trim().to_ascii_lowercase())
                .filter(|encoder| ENCODER_CHOICES.contains(&encoder.as_str()) && encoder != "auto"),
            scaling: self
                .scaling
                .and_then(|name| crate::stream_geometry::ScalingMode::from_name(&name))
                .map(|mode| mode.name().to_string()),
            allow_upscale: self.allow_upscale,
            input_mode: self
                .input_mode
                .filter(|mode| !mode.trim().is_empty())
                .map(|mode| crate::input_mode::canonical(&mode)),
        }
    }

    /// The stream size set for this device, when both sides are.
    pub fn size(&self) -> Option<(u16, u16)> {
        self.width.zip(self.height)
    }

    /// The settings a session of this device runs with: each override, else the default.
    pub fn resolve(&self, defaults: &HostSettings) -> HostSettings {
        HostSettings {
            codec: self.codec.clone().unwrap_or_else(|| defaults.codec.clone()),
            quality: self.quality.unwrap_or(defaults.quality),
            refresh_cap_hz: self.refresh_cap_hz.unwrap_or(defaults.refresh_cap_hz),
            keyframe_interval: self.keyframe_interval.unwrap_or(defaults.keyframe_interval),
            input_mode: self.input_mode.clone().unwrap_or_else(|| defaults.input_mode.clone()),
            scaling_mode: self.scaling.clone().unwrap_or_else(|| defaults.scaling_mode.clone()),
            allow_upscale: self.allow_upscale.unwrap_or(defaults.allow_upscale),
        }
    }
}

pub const REGISTRY_FILE: &str = "devices.json";
pub const LEGACY_REGISTRY_FILE: &str = "paired_devices.json";
pub const DEFAULT_PORT: u16 = 1445;
pub const TRANSPORT_TCP: &str = "tcp";
pub const TRANSPORT_USB: &str = "usb";
/// 3: a per-device USB mode `adb` written before Automatic existed is dropped on load (the
/// device then follows the host default, Automatic). Version 3 files keep every mode.
const REGISTRY_VERSION: u32 = 3;
/// The first registry version whose per-device USB modes were all chosen by the owner.
const USB_MODE_CHOSEN_SINCE: u32 = 3;
/// Longest friendly name, in characters.
pub const MAX_NAME_CHARS: usize = 48;
const DEFAULT_NAME: &str = "Tablet";

fn default_port() -> u16 {
    DEFAULT_PORT
}

fn default_true() -> bool {
    true
}

fn default_transport() -> String {
    TRANSPORT_TCP.to_string()
}

fn default_route() -> String {
    RoutePreference::Auto.as_str().to_string()
}

/// Which way a device that can be reached both over USB and over Wi-Fi is dialed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RoutePreference {
    /// USB while the cable is attached, Wi-Fi otherwise.
    #[default]
    Auto,
    /// USB only: never falls back to Wi-Fi.
    Usb,
    /// Wi-Fi only, even while the cable is attached.
    Wifi,
}

impl RoutePreference {
    /// The name used in the registry, the commands and the views: `auto`, `usb` or `wifi`.
    pub fn as_str(self) -> &'static str {
        match self {
            RoutePreference::Auto => "auto",
            RoutePreference::Usb => "usb",
            RoutePreference::Wifi => "wifi",
        }
    }

    /// Reads a preference name. Unknown names are `None`.
    pub fn parse(name: &str) -> Option<RoutePreference> {
        match name.trim().to_ascii_lowercase().as_str() {
            "auto" | "automatic" => Some(RoutePreference::Auto),
            "usb" => Some(RoutePreference::Usb),
            "wifi" | "wi-fi" | "tcp" | "lan" => Some(RoutePreference::Wifi),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceRecord {
    /// Host-side id; never changes for the life of the record.
    pub id: String,
    /// Friendly name. Unique among the records.
    pub name: String,
    /// The name is a placeholder the host made up ("Tablet (192.168.1.20)"), not one the user
    /// or the device chose.
    #[serde(default)]
    pub name_is_default: bool,
    /// The host renamed the device while it was not reachable; push the name when it connects.
    #[serde(default)]
    pub name_pending_push: bool,
    /// `tcp` or `usb`: how the device is dialed.
    #[serde(default = "default_transport")]
    pub transport: String,
    /// Last known IP address or host name (TCP).
    #[serde(default)]
    pub address: Option<String>,
    /// The TCP port the device listens on.
    #[serde(default = "default_port")]
    pub port: u16,
    /// adb serial (USB).
    #[serde(default)]
    pub adb_serial: Option<String>,
    /// How the device is reached over the cable: `adb` or `accessory`. `None` follows the
    /// host default.
    #[serde(default)]
    pub usb_mode: Option<String>,
    /// `auto`, `usb` or `wifi`: which way is dialed when the device is known both by its adb
    /// serial and by its address.
    #[serde(default = "default_route")]
    pub preferred_route: String,
    /// This device's own stream settings; what is not set follows the host settings.
    #[serde(default)]
    pub stream: StreamOverrides,
    /// This device's own remote input and pen settings; what is not set follows the host
    /// defaults (`input_config`).
    #[serde(default)]
    pub input: InputOverrides,
    /// The per-device permissions of older registry files. Read once and turned into
    /// `input` overrides; never written.
    #[serde(default, skip_serializing)]
    pub input_permissions: Option<InputPermissions>,
    /// GDI device name of the display this device drives, such as `\\.\DISPLAY2`: the display
    /// that is captured when the stream goes to this device and that its touch and pen map
    /// onto. `None` follows the session's display target.
    #[serde(default)]
    pub target_display_id: Option<String>,
    /// The mode saved for this device's display. `None` follows what the device reports.
    #[serde(default)]
    pub display_mode: Option<DisplayModeSetting>,
    /// Shared profile or a profile of its own. Only matters while `sync_enabled` is on.
    #[serde(default)]
    pub sync_mode: SyncMode,
    /// What the device last reported about its screen and decoders (`DisplayCaps`).
    #[serde(default)]
    pub display_caps: Option<DisplayCapsPacket>,
    /// Connect when the host starts and keep reconnecting when the link drops.
    #[serde(default)]
    pub auto_connect: bool,
    /// Profile sync with this device. Off is the per-device opt-out.
    #[serde(default = "default_true")]
    pub sync_enabled: bool,
    /// When the device was last connected, in Unix milliseconds.
    #[serde(default)]
    pub last_seen_ms: Option<u64>,
    /// The device's own stable id (32 hex digits), from its `DeviceInfo`.
    #[serde(default)]
    pub device_uid: Option<String>,
    /// The name the device reported for itself.
    #[serde(default)]
    pub reported_name: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub app_version: Option<String>,
    /// `DeviceInfo.capabilities` as last reported.
    #[serde(default)]
    pub capabilities: u32,
    #[serde(default)]
    pub screen_width: Option<u32>,
    #[serde(default)]
    pub screen_height: Option<u32>,
    #[serde(default)]
    pub refresh_hz: Option<u32>,
    /// Timestamp of the profile this device is known to hold, in Unix milliseconds.
    #[serde(default)]
    pub profile_timestamp_ms: Option<u64>,
    #[serde(default)]
    pub created_ms: u64,
}

impl DeviceRecord {
    pub fn new(name: &str, transport: &str) -> Self {
        Self {
            id: new_id(),
            name: sanitize_name(name),
            name_is_default: false,
            name_pending_push: false,
            transport: normalize_transport(transport),
            address: None,
            port: DEFAULT_PORT,
            adb_serial: None,
            usb_mode: None,
            preferred_route: default_route(),
            stream: StreamOverrides::default(),
            input: InputOverrides::default(),
            input_permissions: None,
            target_display_id: None,
            display_mode: None,
            sync_mode: SyncMode::default(),
            display_caps: None,
            auto_connect: false,
            sync_enabled: true,
            last_seen_ms: None,
            device_uid: None,
            reported_name: None,
            model: None,
            app_version: None,
            capabilities: 0,
            screen_width: None,
            screen_height: None,
            refresh_hz: None,
            profile_timestamp_ms: None,
            created_ms: now_ms(),
        }
    }

    /// Whether the record says how to dial the device with its transport.
    pub fn is_dialable(&self) -> bool {
        if self.transport == TRANSPORT_USB {
            true
        } else {
            self.has_address()
        }
    }

    /// An address is saved, so the device can be dialed over Wi-Fi.
    pub fn has_address(&self) -> bool {
        self.address.as_deref().is_some_and(|address| !address.trim().is_empty())
    }

    /// The device can be dialed over USB: its adb serial is known, or it was added as a USB
    /// device without one ("the only attached device").
    pub fn has_usb(&self) -> bool {
        self.transport == TRANSPORT_USB
            || self.adb_serial.as_deref().is_some_and(|serial| !serial.trim().is_empty())
    }

    /// The saved route preference; anything unreadable counts as automatic.
    pub fn route_preference(&self) -> RoutePreference {
        RoutePreference::parse(&self.preferred_route).unwrap_or_default()
    }

    /// The USB mode set for this device, or `None` when it follows the host default.
    pub fn usb_mode_setting(&self) -> Option<UsbMode> {
        self.usb_mode.as_deref().and_then(UsbMode::parse)
    }
}

/// Registry files before version 3 hold `adb` as a device's USB mode when the Add form sent
/// the old default, not only when the owner chose it; those devices follow the host default
/// (Automatic) from now on. Other modes were chosen and stay. Answers how many were changed.
pub fn migrate_usb_modes(devices: &mut [DeviceRecord]) -> usize {
    let mut changed = 0;
    for device in devices.iter_mut() {
        if device.usb_mode_setting() == Some(UsbMode::Adb) {
            device.usb_mode = None;
            changed += 1;
        }
    }
    changed
}

/// The record format before the registry: `paired_devices.json` was an array of these.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyDevice {
    id: String,
    name: String,
    #[serde(default)]
    transport: String,
    #[serde(default)]
    input_permissions: InputPermissions,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RegistryFile {
    version: u32,
    devices: Vec<DeviceRecord>,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

fn new_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() as u64)
        .unwrap_or(0);
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    // splitmix64 over time, a counter and the process id: unique enough for a local list.
    let mut value = nanos ^ (count << 48) ^ ((std::process::id() as u64) << 20);
    value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^= value >> 31;
    format!("dev-{:012x}", value & 0xFFFF_FFFF_FFFF)
}

/// `usb` for anything that mentions USB or adb, `tcp` otherwise (Wi-Fi, Ethernet, LAN).
pub fn normalize_transport(transport: &str) -> String {
    let lower = transport.trim().to_ascii_lowercase();
    if lower.contains("usb") || lower.contains("adb") || lower.contains("aoap") {
        TRANSPORT_USB.to_string()
    } else {
        TRANSPORT_TCP.to_string()
    }
}

/// Trims, drops control characters, collapses runs of whitespace and caps the length.
/// An empty result becomes "Tablet".
pub fn sanitize_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let capped: String = collapsed.chars().take(MAX_NAME_CHARS).collect();
    let capped = capped.trim_end().to_string();
    if capped.is_empty() {
        DEFAULT_NAME.to_string()
    } else {
        capped
    }
}

/// `wanted`, or `wanted (2)`, `wanted (3)`, ... when another record already has that name.
/// Names are compared without regard to case. `exclude_id` is the record being named.
pub fn unique_name(devices: &[DeviceRecord], wanted: &str, exclude_id: Option<&str>) -> String {
    let base = sanitize_name(wanted);
    let taken = |candidate: &str| {
        devices.iter().any(|device| {
            Some(device.id.as_str()) != exclude_id
                && device.name.to_lowercase() == candidate.to_lowercase()
        })
    };
    if !taken(&base) {
        return base;
    }
    for index in 2.. {
        let suffix = format!(" ({index})");
        let keep = MAX_NAME_CHARS.saturating_sub(suffix.chars().count());
        let stem: String = base.chars().take(keep).collect();
        let candidate = format!("{}{suffix}", stem.trim_end());
        if !taken(&candidate) {
            return candidate;
        }
    }
    unreachable!("an unused suffix always exists")
}

/// The registry in memory, written back to `path` on every change.
#[derive(Debug, Default)]
pub struct Registry {
    path: Option<PathBuf>,
    devices: Vec<DeviceRecord>,
}

impl Registry {
    /// A registry that is not saved anywhere.
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Loads `devices.json` from `dir`, or migrates `paired_devices.json` when only that
    /// exists. The legacy file is left in place.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join(REGISTRY_FILE);
        let mut registry = Self {
            path: Some(path.clone()),
            devices: Vec::new(),
        };
        match crate::store_io::read_json::<RegistryFile>(&path) {
            crate::store_io::Loaded::Value(file) => {
                registry.devices = file.devices;
                registry.repair();
                if file.version < USB_MODE_CHOSEN_SINCE {
                    let dropped = migrate_usb_modes(&mut registry.devices);
                    // Written back so the version marker is there next time; a failure only
                    // means the same migration runs again.
                    let _ = registry.save();
                    if dropped > 0 {
                        crate::event_log::info(
                            None,
                            "usb.settings.migrated",
                            format!("{dropped} saved device(s) set to the old default USB mode (debugging bridge) now follow the host default (Automatic)."),
                        );
                    }
                }
                return registry;
            }
            crate::store_io::Loaded::Missing => {}
            // Unusable: the file is kept as devices.json.corrupt for inspection instead of
            // being overwritten silently, and the owner is told the list starts empty.
            crate::store_io::Loaded::Recovered { reason, backup } => {
                crate::store_io::note_recovered("Saved devices", &path, &reason, backup.as_deref());
            }
        }
        if let Ok(text) = fs::read_to_string(dir.join(LEGACY_REGISTRY_FILE)) {
            registry.devices = migrate_legacy(&text);
            if !registry.devices.is_empty() {
                let _ = registry.save();
            }
        }
        registry
    }

    /// Makes loaded records consistent: ids and names present and unique.
    fn repair(&mut self) {
        let mut repaired: Vec<DeviceRecord> = Vec::with_capacity(self.devices.len());
        for mut device in std::mem::take(&mut self.devices) {
            if device.id.trim().is_empty() || repaired.iter().any(|other| other.id == device.id)
            {
                device.id = new_id();
            }
            device.transport = normalize_transport(&device.transport);
            device.name = unique_name(&repaired, &device.name, None);
            if device.port == 0 {
                device.port = DEFAULT_PORT;
            }
            device.preferred_route = device.route_preference().as_str().to_string();
            device.usb_mode = device.usb_mode_setting().map(|mode| mode.as_str().to_string());
            // Older files carry permissions that narrowed the host switches.
            if let Some(legacy) = device.input_permissions.take() {
                if device.input.is_empty() {
                    device.input = InputOverrides::from_legacy_permissions(&legacy);
                }
            }
            device.input = device.input.cleaned();
            device.display_mode = device.display_mode.and_then(DisplayModeSetting::cleaned);
            repaired.push(device);
        }
        self.devices = repaired;
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        let file = RegistryFile {
            version: REGISTRY_VERSION,
            devices: self.devices.clone(),
        };
        // Written beside the file, flushed and renamed, so a crash cannot leave half a registry.
        crate::store_io::save_json(path, &file)
    }

    pub fn devices(&self) -> &[DeviceRecord] {
        &self.devices
    }

    pub fn get(&self, id: &str) -> Option<&DeviceRecord> {
        self.devices.iter().find(|device| device.id == id)
    }

    /// Adds a record. Its name is made unique and an id is assigned when it has none or the id
    /// is taken.
    pub fn add(&mut self, mut record: DeviceRecord) -> Result<DeviceRecord, String> {
        if record.id.trim().is_empty() || self.get(&record.id).is_some() {
            record.id = new_id();
        }
        record.transport = normalize_transport(&record.transport);
        record.name = unique_name(&self.devices, &record.name, None);
        if record.port == 0 {
            record.port = DEFAULT_PORT;
        }
        if record.created_ms == 0 {
            record.created_ms = now_ms();
        }
        self.devices.push(record.clone());
        self.save()?;
        Ok(record)
    }

    /// Changes a record in place and saves. The name stays unique whatever `change` does.
    pub fn update(
        &mut self,
        id: &str,
        change: impl FnOnce(&mut DeviceRecord),
    ) -> Result<DeviceRecord, String> {
        let index = self
            .devices
            .iter()
            .position(|device| device.id == id)
            .ok_or_else(|| format!("Unknown device {id}"))?;
        let mut record = self.devices[index].clone();
        change(&mut record);
        record.id = id.to_string();
        record.transport = normalize_transport(&record.transport);
        record.name = unique_name(&self.devices, &record.name, Some(id));
        if record.port == 0 {
            record.port = DEFAULT_PORT;
        }
        let unchanged = serde_json::to_string(&record).ok()
            == serde_json::to_string(&self.devices[index]).ok();
        if unchanged {
            return Ok(record);
        }
        self.devices[index] = record.clone();
        self.save()?;
        Ok(record)
    }

    pub fn remove(&mut self, id: &str) -> Result<bool, String> {
        let before = self.devices.len();
        self.devices.retain(|device| device.id != id);
        if self.devices.len() == before {
            return Ok(false);
        }
        self.save()?;
        Ok(true)
    }

    pub fn find_by_endpoint(&self, address: &str, port: u16) -> Option<&DeviceRecord> {
        let address = address.trim();
        self.devices.iter().find(|device| {
            device.port == port
                && device
                    .address
                    .as_deref()
                    .is_some_and(|known| known.trim().eq_ignore_ascii_case(address))
        })
    }

    pub fn find_by_serial(&self, serial: &str) -> Option<&DeviceRecord> {
        self.devices
            .iter()
            .find(|device| device.adb_serial.as_deref() == Some(serial))
    }

    pub fn find_by_uid(&self, uid: &str) -> Option<&DeviceRecord> {
        self.devices
            .iter()
            .find(|device| device.device_uid.as_deref() == Some(uid))
    }

    /// Folds `other_id` into `keep_id` when both turn out to be the same tablet: what the user
    /// set on the older record wins, and the kept record learns the other's way of dialing.
    /// Returns the merged record, or `None` when either id is unknown.
    pub fn merge(&mut self, keep_id: &str, other_id: &str) -> Result<Option<DeviceRecord>, String> {
        if keep_id == other_id {
            return Ok(None);
        }
        let Some(other) = self.get(other_id).cloned() else {
            return Ok(None);
        };
        if self.get(keep_id).is_none() {
            return Ok(None);
        }
        self.devices.retain(|device| device.id != other_id);
        let merged = self.update(keep_id, |keep| {
            if other.created_ms <= keep.created_ms {
                keep.name = other.name.clone();
                keep.name_is_default = other.name_is_default;
                keep.name_pending_push = other.name_pending_push;
                keep.input = other.input;
                keep.target_display_id = other.target_display_id.clone();
                keep.display_mode = other.display_mode;
                keep.sync_mode = other.sync_mode;
                keep.auto_connect = other.auto_connect || keep.auto_connect;
                keep.sync_enabled = other.sync_enabled;
                keep.created_ms = other.created_ms;
                keep.preferred_route = other.preferred_route.clone();
                keep.stream = other.stream.clone();
                if other.usb_mode.is_some() {
                    keep.usb_mode = other.usb_mode.clone();
                }
            }
            if keep.address.is_none() {
                keep.address = other.address.clone();
                keep.port = other.port;
            }
            if keep.adb_serial.is_none() {
                keep.adb_serial = other.adb_serial.clone();
            }
            keep.profile_timestamp_ms = keep.profile_timestamp_ms.max(other.profile_timestamp_ms);
        })?;
        Ok(Some(merged))
    }
}

fn migrate_legacy(text: &str) -> Vec<DeviceRecord> {
    let legacy: Vec<LegacyDevice> = serde_json::from_str(text).unwrap_or_default();
    let mut devices: Vec<DeviceRecord> = Vec::with_capacity(legacy.len());
    for old in legacy {
        let mut record = DeviceRecord::new(&old.name, &old.transport);
        if !old.id.trim().is_empty() && !devices.iter().any(|device| device.id == old.id) {
            record.id = old.id;
        }
        record.name = unique_name(&devices, &old.name, None);
        record.input = InputOverrides::from_legacy_permissions(&old.input_permissions);
        devices.push(record);
    }
    devices
}

// ---------------------------------------------------------------------------------------------
// The process-wide registry
// ---------------------------------------------------------------------------------------------

static REGISTRY: OnceLock<Mutex<Registry>> = OnceLock::new();

fn registry() -> &'static Mutex<Registry> {
    REGISTRY.get_or_init(|| Mutex::new(Registry::in_memory()))
}

/// Runs `action` on the process-wide registry.
pub fn with<T>(action: impl FnOnce(&mut Registry) -> T) -> T {
    let mut guard = registry().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action(&mut guard)
}

/// Points the process-wide registry at the app data folder and loads it. Until this runs the
/// registry lives in memory only (the command line tools never call it).
pub fn init(dir: &Path) {
    let loaded = Registry::load(dir);
    with(|registry| *registry = loaded);
}

pub fn list() -> Vec<DeviceRecord> {
    with(|registry| registry.devices().to_vec())
}

pub fn get(id: &str) -> Option<DeviceRecord> {
    with(|registry| registry.get(id).cloned())
}

pub fn update(id: &str, change: impl FnOnce(&mut DeviceRecord)) -> Result<DeviceRecord, String> {
    with(|registry| registry.update(id, change))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "uberdisplay-registry-{tag}-{}-{}",
            std::process::id(),
            new_id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn names_are_cleaned_and_capped() {
        assert_eq!(sanitize_name("  Desk \t tablet\n"), "Desk tablet");
        assert_eq!(sanitize_name("\u{0007}"), "Tablet");
        assert_eq!(sanitize_name(&"x".repeat(200)).chars().count(), MAX_NAME_CHARS);
    }

    #[test]
    fn duplicate_names_get_a_counter() {
        let mut registry = Registry::in_memory();
        let first = registry.add(DeviceRecord::new("Tablet", "tcp")).unwrap();
        let second = registry.add(DeviceRecord::new("tablet", "usb")).unwrap();
        let third = registry.add(DeviceRecord::new("Tablet", "usb")).unwrap();
        assert_eq!(first.name, "Tablet");
        assert_eq!(second.name, "tablet (2)");
        assert_eq!(third.name, "Tablet (3)");
        assert_ne!(first.id, second.id);

        // Renaming onto a taken name is made unique; keeping the own name is not a clash.
        let renamed = registry.update(&third.id, |device| device.name = "TABLET".into()).unwrap();
        assert_eq!(renamed.name, "TABLET (3)");
        let same = registry.update(&first.id, |device| device.name = "Tablet".into()).unwrap();
        assert_eq!(same.name, "Tablet");
    }

    #[test]
    fn a_long_duplicate_name_keeps_room_for_the_counter() {
        let mut registry = Registry::in_memory();
        let long = "n".repeat(MAX_NAME_CHARS);
        registry.add(DeviceRecord::new(&long, "tcp")).unwrap();
        let second = registry.add(DeviceRecord::new(&long, "tcp")).unwrap();
        assert!(second.name.ends_with(" (2)"));
        assert_eq!(second.name.chars().count(), MAX_NAME_CHARS);
    }

    #[test]
    fn transport_names_are_normalized() {
        assert_eq!(normalize_transport("USB"), "usb");
        assert_eq!(normalize_transport("usb (adb)"), "usb");
        assert_eq!(normalize_transport("Wi-Fi"), "tcp");
        assert_eq!(normalize_transport(""), "tcp");
    }

    #[test]
    fn registry_survives_a_reload() {
        let dir = temp_dir("reload");
        let id = {
            let mut registry = Registry::load(&dir);
            let mut record = DeviceRecord::new("Sofa", "tcp");
            record.address = Some("192.168.1.20".into());
            record.auto_connect = true;
            record.target_display_id = Some(r"\\.\DISPLAY2".into());
            registry.add(record).unwrap().id
        };
        let registry = Registry::load(&dir);
        let record = registry.get(&id).expect("record is saved");
        assert_eq!(record.name, "Sofa");
        assert_eq!(record.address.as_deref(), Some("192.168.1.20"));
        assert_eq!(record.port, DEFAULT_PORT);
        assert!(record.auto_connect);
        assert!(record.sync_enabled);
        assert_eq!(record.target_display_id.as_deref(), Some(r"\\.\DISPLAY2"));
        assert!(registry.find_by_endpoint("192.168.1.20", 1445).is_some());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn legacy_paired_devices_are_migrated() {
        let dir = temp_dir("legacy");
        fs::write(
            dir.join(LEGACY_REGISTRY_FILE),
            r#"[
              {"id":"abc","name":"Galaxy Tab","transport":"USB","status":"Connected",
               "lastSeen":"Just now",
               "inputPermissions":{"enableInput":true,"touch":true,"pen":false,"keyboard":true}},
              {"id":"abc","name":"Galaxy Tab","transport":"Wi-Fi","status":"Paired","lastSeen":null}
            ]"#,
        )
        .unwrap();
        let registry = Registry::load(&dir);
        let devices = registry.devices();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].id, "abc");
        assert_eq!(devices[0].transport, "usb");
        // The old per-device permissions narrowed the host switches: "pen off" stays off.
        assert_eq!(devices[0].input.pen, Some(false));
        assert_eq!(devices[0].input.touch, None);
        assert!(devices[1].input.is_empty());
        assert_ne!(devices[1].id, "abc");
        assert_eq!(devices[1].name, "Galaxy Tab (2)");
        assert_eq!(devices[1].transport, "tcp");
        assert!(!devices[1].is_dialable());
        // Migrated once: the new file now exists and the old one is untouched.
        assert!(dir.join(REGISTRY_FILE).is_file());
        assert!(dir.join(LEGACY_REGISTRY_FILE).is_file());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn older_records_without_new_fields_still_load() {
        let dir = temp_dir("fields");
        fs::write(
            dir.join(REGISTRY_FILE),
            r#"{"version":2,"devices":[{"id":"dev-1","name":"Old"}]}"#,
        )
        .unwrap();
        let registry = Registry::load(&dir);
        let record = registry.get("dev-1").unwrap();
        assert_eq!(record.transport, "tcp");
        assert_eq!(record.port, DEFAULT_PORT);
        assert!(record.sync_enabled);
        assert!(!record.auto_connect);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn merging_keeps_the_user_settings_of_the_older_record() {
        let mut registry = Registry::in_memory();
        let mut old = DeviceRecord::new("Studio", "usb");
        old.adb_serial = Some("SERIAL1".into());
        old.auto_connect = true;
        old.created_ms = 100;
        let old = registry.add(old).unwrap();
        let mut fresh = DeviceRecord::new("Tablet (192.168.1.9)", "tcp");
        fresh.address = Some("192.168.1.9".into());
        fresh.created_ms = 200;
        let fresh = registry.add(fresh).unwrap();

        let merged = registry.merge(&fresh.id, &old.id).unwrap().unwrap();
        assert_eq!(registry.devices().len(), 1);
        assert_eq!(merged.id, fresh.id);
        assert_eq!(merged.name, "Studio");
        assert!(merged.auto_connect);
        assert_eq!(merged.transport, "tcp");
        assert_eq!(merged.address.as_deref(), Some("192.168.1.9"));
        assert_eq!(merged.adb_serial.as_deref(), Some("SERIAL1"));
        // One device now, reachable both ways.
        assert!(merged.has_usb() && merged.has_address());
    }

    #[test]
    fn a_device_uses_its_own_stream_settings_and_the_defaults_for_the_rest() {
        let defaults = HostSettings {
            codec: "H.264 High".into(),
            quality: 80,
            refresh_cap_hz: 120,
            keyframe_interval: 60,
            input_mode: "Touch + Pen".into(),
            ..HostSettings::default()
        };
        // No overrides: exactly the defaults.
        let none = StreamOverrides::default();
        assert!(none.is_empty());
        let resolved = none.resolve(&defaults);
        assert_eq!(
            (resolved.codec.as_str(), resolved.quality, resolved.refresh_cap_hz, resolved.keyframe_interval),
            ("H.264 High", 80, 120, 60)
        );

        // Some overrides: those win, the rest still follows the defaults, also when they change.
        let some = StreamOverrides {
            codec: Some("H.265 HEVC".into()),
            refresh_cap_hz: Some(60),
            ..StreamOverrides::default()
        };
        let resolved = some.resolve(&defaults);
        assert_eq!(
            (resolved.codec.as_str(), resolved.quality, resolved.refresh_cap_hz, resolved.keyframe_interval),
            ("H.265 HEVC", 80, 60, 60)
        );
        let later = HostSettings { quality: 55, refresh_cap_hz: 144, ..defaults.clone() };
        let resolved = some.resolve(&later);
        assert_eq!((resolved.quality, resolved.refresh_cap_hz), (55, 60));

        // Two devices with different overrides do not see each other's.
        let other = StreamOverrides { quality: Some(30), ..StreamOverrides::default() };
        assert_eq!(other.resolve(&defaults).codec, "H.264 High");
        assert_eq!(other.resolve(&defaults).quality, 30);
        assert_eq!(some.resolve(&defaults).quality, 80);

        // Out-of-range and empty values are tidied before they are saved.
        let cleaned = StreamOverrides {
            codec: Some("  ".into()),
            quality: Some(3),
            refresh_cap_hz: Some(0),
            keyframe_interval: Some(0),
            width: Some(1921),
            height: Some(1081),
            encoder: Some(" Hardware ".into()),
            refresh_auto: Some(false),
            manual_max_fps: None,
            scaling: Some(" Fill ".into()),
            allow_upscale: Some(true),
            input_mode: Some("pen+touch".into()),
        }
        .cleaned();
        assert_eq!(cleaned.scaling.as_deref(), Some("fill"));
        // An input mode of its own is kept in the stored form and used for the device's session.
        assert_eq!(cleaned.input_mode.as_deref(), Some("Touch + Pen"));
        let keyboard = StreamOverrides { input_mode: Some("Keyboard".into()), ..StreamOverrides::default() };
        assert_eq!(keyboard.resolve(&HostSettings::default()).input_mode, "Keyboard");
        assert_eq!(StreamOverrides::default().resolve(&HostSettings::default()).input_mode, "Touch + Pen");
        assert!(StreamOverrides { input_mode: Some("  ".into()), ..StreamOverrides::default() }.cleaned().is_empty());
        assert_eq!(cleaned.allow_upscale, Some(true));
        let unknown = StreamOverrides { scaling: Some("zoom".into()), ..StreamOverrides::default() }.cleaned();
        assert_eq!(unknown.scaling, None);
        assert_eq!(cleaned.size(), Some((1920, 1080)));
        assert_eq!(cleaned.encoder.as_deref(), Some("hardware"));
        // Half a size, a size that is too small and an unknown or automatic encoder are dropped.
        let dropped = StreamOverrides { width: Some(1920), encoder: Some("auto".into()), ..StreamOverrides::default() }.cleaned();
        assert!(dropped.is_empty());
        let dropped = StreamOverrides { width: Some(8), height: Some(8), encoder: Some("gpu9".into()), ..StreamOverrides::default() }.cleaned();
        assert!(dropped.is_empty());
        assert_eq!(cleaned.codec, None);
        assert_eq!(cleaned.quality, Some(10));
        assert_eq!(cleaned.refresh_cap_hz, None);
        assert_eq!(cleaned.keyframe_interval, Some(0));
    }

    #[test]
    fn stream_overrides_are_saved_with_the_device_and_old_files_have_none() {
        let dir = temp_dir("stream");
        fs::write(
            dir.join(REGISTRY_FILE),
            r#"{"version":2,"devices":[{"id":"dev-1","name":"Old"}]}"#,
        )
        .unwrap();
        let mut registry = Registry::load(&dir);
        assert!(registry.get("dev-1").unwrap().stream.is_empty());
        registry
            .update("dev-1", |device| device.stream.quality = Some(42))
            .unwrap();
        let reloaded = Registry::load(&dir);
        assert_eq!(reloaded.get("dev-1").unwrap().stream.quality, Some(42));
        assert_eq!(reloaded.get("dev-1").unwrap().stream.codec, None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn per_device_settings_are_saved_and_older_permissions_are_migrated() {
        let dir = temp_dir("perdevice");
        fs::write(
            dir.join(REGISTRY_FILE),
            r#"{"version":2,"devices":[
                {"id":"dev-1","name":"Old",
                 "inputPermissions":{"enableInput":true,"touch":false,"pen":true,"keyboard":true}},
                {"id":"dev-2","name":"New","input":{"pen":true,"palmLingerMs":900},
                 "inputPermissions":{"enableInput":false,"touch":false,"pen":false,"keyboard":false}}
            ]}"#,
        )
        .unwrap();
        let mut registry = Registry::load(&dir);
        // Migrated: what was switched off stays off, the rest follows the defaults.
        let old = registry.get("dev-1").unwrap();
        assert_eq!(old.input.touch, Some(false));
        assert_eq!((old.input.pen, old.input.keyboard, old.input.enable_input), (None, None, None));
        // A record that already has overrides keeps them; the stale permissions are dropped.
        let new = registry.get("dev-2").unwrap();
        assert_eq!(new.input.pen, Some(true));
        assert_eq!(new.input.enable_input, None);
        assert_eq!(new.sync_mode, SyncMode::Shared);
        assert_eq!(new.display_mode, None);

        registry
            .update("dev-2", |device| {
                device.input.palm_rejection = Some(false);
                device.sync_mode = SyncMode::Separate;
                device.display_mode = DisplayModeSetting { width: 1920, height: 1200, refresh_hz: 90 }.cleaned();
                device.target_display_id = Some(r"\\.\DISPLAY3".into());
            })
            .unwrap();
        let text = fs::read_to_string(dir.join(REGISTRY_FILE)).unwrap();
        assert!(!text.contains("inputPermissions"), "the legacy field is not written back");
        let reloaded = Registry::load(&dir);
        let saved = reloaded.get("dev-2").unwrap();
        assert_eq!(saved.input.palm_rejection, Some(false));
        assert_eq!(saved.input.palm_linger_ms, Some(900));
        assert_eq!(saved.sync_mode, SyncMode::Separate);
        assert_eq!(saved.display_mode, Some(DisplayModeSetting { width: 1920, height: 1200, refresh_hz: 90 }));
        assert_eq!(reloaded.get("dev-1").unwrap().input.touch, Some(false));
        assert_eq!(DisplayModeSetting { width: 10, height: 10, refresh_hz: 60 }.cleaned(), None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn route_and_usb_mode_settings_survive_and_tolerate_junk() {
        let dir = temp_dir("routes");
        fs::write(
            dir.join(REGISTRY_FILE),
            r#"{"version":2,"devices":[
                {"id":"dev-1","name":"Old"},
                {"id":"dev-2","name":"Set","adbSerial":"S2","usbMode":"accessory","preferredRoute":"wifi"},
                {"id":"dev-3","name":"Junk","usbMode":"carrier pigeon","preferredRoute":"??"}
            ]}"#,
        )
        .unwrap();
        let registry = Registry::load(&dir);
        let old = registry.get("dev-1").unwrap();
        assert_eq!(old.route_preference(), RoutePreference::Auto);
        assert_eq!(old.usb_mode_setting(), None);
        assert!(!old.has_usb() && !old.has_address());
        let set = registry.get("dev-2").unwrap();
        assert_eq!(set.route_preference(), RoutePreference::Wifi);
        assert_eq!(set.usb_mode_setting(), Some(UsbMode::Accessory));
        assert!(set.has_usb());
        let junk = registry.get("dev-3").unwrap();
        assert_eq!(junk.preferred_route, "auto");
        assert_eq!(junk.usb_mode, None);
        assert_eq!(RoutePreference::parse("Wi-Fi"), Some(RoutePreference::Wifi));
        assert_eq!(RoutePreference::parse("usb"), Some(RoutePreference::Usb));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn an_old_adb_mode_follows_the_host_default_but_a_chosen_one_stays() {
        let dir = temp_dir("usb-modes");
        fs::write(
            dir.join(REGISTRY_FILE),
            r#"{"version":2,"devices":[
                {"id":"dev-1","name":"Old default","adbSerial":"S1","usbMode":"adb"},
                {"id":"dev-2","name":"Accessory","adbSerial":"S2","usbMode":"accessory"},
                {"id":"dev-3","name":"Nothing","adbSerial":"S3"}
            ]}"#,
        )
        .unwrap();
        let registry = Registry::load(&dir);
        assert_eq!(registry.get("dev-1").unwrap().usb_mode_setting(), None);
        assert_eq!(registry.get("dev-2").unwrap().usb_mode_setting(), Some(UsbMode::Accessory));
        assert_eq!(registry.get("dev-3").unwrap().usb_mode_setting(), None);
        // Written back with the new version: a later explicit adb is kept.
        let text = fs::read_to_string(dir.join(REGISTRY_FILE)).unwrap();
        assert!(text.contains(&format!("\"version\": {REGISTRY_VERSION}")) || text.contains(&format!("\"version\":{REGISTRY_VERSION}")));
        let mut chosen = Registry::load(&dir);
        chosen.update("dev-1", |device| device.usb_mode = Some("adb".into())).unwrap();
        let again = Registry::load(&dir);
        assert_eq!(again.get("dev-1").unwrap().usb_mode_setting(), Some(UsbMode::Adb));
        let _ = fs::remove_dir_all(dir);
    }
}
