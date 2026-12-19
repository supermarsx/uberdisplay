//! The devices as the user sees them: registry records joined with their live connections.
//!
//! `device_store` knows what is saved, `host_transport` knows what is connected. This module
//! sits on top of both: it builds the list the GUI shows, carries out the user's actions
//! (add, rename, forget, connect, ...) and reacts to what the connections report (a device
//! naming itself, a profile arriving).

use serde::Serialize;

use crate::adb_bridge;
use crate::app_state::{HostSettings, InputPermissions, SessionLifecycle, SessionStats};
use crate::codec;
use crate::device_store::{
    self, now_ms, sanitize_name, DeviceRecord, DisplayModeSetting, RoutePreference,
    StreamOverrides, SyncMode, DEFAULT_PORT, TRANSPORT_TCP, TRANSPORT_USB,
};
use crate::input_config::{self, InputOverrides, InputSettings};
use crate::host_transport::{self, ConnectOptions, Endpoint, LinkState, LinkStats};
use crate::profile_sync::{self, SyncStatus};
use crate::protocol::device::{
    DeviceInfoPacket, DisplayCapsPacket, DEVICE_CAP_KEYBOARD, DEVICE_CAP_MACRO_PAD, DEVICE_CAP_PEN,
    DEVICE_CAP_PROFILE_SYNC, DEVICE_CAP_SET_NAME, DEVICE_CAP_TOUCH, DEVICE_CAP_VIDEO,
};
use crate::session_state;
use crate::stream_geometry;
use crate::usb_discovery::{self, UsbDeviceView, UsbMatch};
use crate::usb_transport::{self, UsbMode};

/// Ids of list entries for tablets that are attached over USB but not saved start with this,
/// followed by the adb serial. `connect_device` accepts such an id: it saves the tablet first.
pub const DISCOVERED_ID_PREFIX: &str = "usb:";

// ---------------------------------------------------------------------------------------------
// Routes
// ---------------------------------------------------------------------------------------------

/// A way of reaching a tablet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Route {
    Usb,
    Wifi,
}

/// Which ways a device can be reached at all.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutesView {
    /// The device can be dialed over USB (its adb serial is known).
    pub usb: bool,
    /// An address is saved, so it can be dialed over Wi-Fi or Ethernet.
    pub wifi: bool,
    /// The cable is attached and adb can use the device. `None` when that is not known.
    pub usb_attached: Option<bool>,
}

/// Picks the route a device is dialed over.
///
/// `usb_attached` is what USB detection says about the cable (`None`: not known). With the
/// automatic preference a device known both ways takes the cable while it is attached and
/// Wi-Fi while it is not; when the cable's state is not known, the way the device was saved
/// with decides (`saved_as_usb`). A preference for one route never falls back to the other.
/// `None` when the preferred route is not possible.
pub fn choose_route(
    preference: RoutePreference,
    has_usb: bool,
    has_address: bool,
    usb_attached: Option<bool>,
    saved_as_usb: bool,
) -> Option<Route> {
    match preference {
        RoutePreference::Usb => has_usb.then_some(Route::Usb),
        RoutePreference::Wifi => has_address.then_some(Route::Wifi),
        RoutePreference::Auto => match (has_usb, has_address) {
            (false, false) => None,
            (true, false) => Some(Route::Usb),
            (false, true) => Some(Route::Wifi),
            (true, true) => Some(match usb_attached {
                Some(true) => Route::Usb,
                Some(false) => Route::Wifi,
                None if saved_as_usb => Route::Usb,
                None => Route::Wifi,
            }),
        },
    }
}

/// What USB detection knows about this device's cable: adb's answer, or attached when
/// another USB mode can reach it (its tethering adapter is up, or the accessory mode works for
/// it) although adb does not list it (USB debugging off).
fn usb_attached(record: &DeviceRecord) -> Option<bool> {
    if !record.has_usb() {
        return None;
    }
    let adb = usb_discovery::attachment(record.adb_serial.as_deref());
    if adb != Some(true) && record.adb_serial.as_deref().is_some_and(crate::usb_cable::reachable_on_cable) {
        return Some(true);
    }
    adb
}

/// The route this device is dialed over right now, if any.
fn route_of(record: &DeviceRecord) -> Option<Route> {
    choose_route(
        record.route_preference(),
        record.has_usb(),
        record.has_address(),
        usb_attached(record),
        record.transport == TRANSPORT_USB,
    )
}

/// The USB mode this device is dialed with: its own, or the host default.
pub fn effective_usb_mode(record: &DeviceRecord) -> UsbMode {
    record
        .usb_mode_setting()
        .unwrap_or_else(|| usb_discovery::settings().default_mode)
}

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
/// frontend code keeps working. The USB fields at the end (`discovered`, `usb`, `usbMode`,
/// `usbModeSetting`, `usbModeAvailable`, `preferredRoute`, `route`, `routes`) were added
/// later; code that does not know them can ignore them, except that it should skip rows with
/// `discovered: true`, which are attached tablets that are not saved yet.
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

    /// An attached tablet that is not in the registry. Its `id` is `usb:<serial>`; everything
    /// that is saved per device shows its default. `connect_usb_device` (or `connect_device`
    /// with this id) saves and connects it.
    pub discovered: bool,
    /// The cable: what USB detection sees for this device's serial. `None` when it is not
    /// attached (or has no serial, or detection is not running).
    pub usb: Option<UsbDeviceView>,
    /// The USB mode this device is dialed with: `auto`, `adb`, `accessory` or `tether`.
    pub usb_mode: UsbMode,
    /// The concrete mode behind `usb_mode`: the mode of the device's live USB route, else the
    /// one a connect would start with now. Differs from `usb_mode` only when that is `auto`.
    pub usb_mode_resolved: UsbMode,
    /// The mode saved for this device; `None` follows the host default.
    pub usb_mode_setting: Option<UsbMode>,
    /// `usb_mode` (for `auto`: the mode it resolves to) can be used for this device right now.
    pub usb_mode_available: bool,
    /// How that mode would reach this device, or exactly what is missing.
    pub usb_mode_note: String,
    /// The USB route the device holds now (mode, where it is dialed, tethering adapter and
    /// speed), while it is connected or being dialed over the cable.
    pub usb_route: Option<usb_transport::UsbRouteView>,
    /// `auto`, `usb` or `wifi`.
    pub preferred_route: RoutePreference,
    /// The route in use while the device is connected or being dialed, otherwise the one a
    /// connect would take now: `usb` or `wifi`. `None` when the device cannot be dialed.
    pub route: Option<Route>,
    pub routes: RoutesView,
    /// This device's own stream settings (`codec`, `quality`, `refreshCapHz`,
    /// `keyframeInterval`, `width`, `height`, `encoder`); a field that is null follows the
    /// host's stream settings.
    pub stream_overrides: StreamOverrides,
    /// This device's own remote input and pen settings; a field that is null follows the
    /// host defaults.
    pub input_overrides: InputOverrides,
    /// The settings this device's input is handled with: its overrides over the defaults.
    pub input_settings: InputSettings,
    /// The device's own pen is in range right now (what palm rejection looks at).
    pub pen_in_range: bool,
    /// The mode saved for this device's display; null follows what the device reports.
    pub display_mode: Option<DisplayModeSetting>,
    /// Names of other saved devices set to the same display. Empty when there is no clash.
    pub display_conflicts: Vec<String>,
    /// `shared` or `separate`.
    pub sync_mode: SyncMode,
    /// The profile the host keeps for this device alone, when its sync mode is `separate`.
    pub own_profile: Option<profile_sync::ProfileSummary>,
    /// What the device reported about its screen and decoders; null for apps that do not.
    pub display_caps: Option<DisplayCapsPacket>,
    /// The stream a session of this device would run with now.
    pub stream_effective: EffectiveStream,
    /// Where the effective stream settings exceed what the device reports it can do.
    pub stream_warnings: Vec<String>,
}

/// The stream a session of a device runs with: its overrides over the host settings, and the
/// picture size from its stream override, else its saved display mode, else what it reports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveStream {
    pub codec: String,
    pub quality: u8,
    /// The frame rate cap in effect, after the device's limit.
    pub refresh_cap_hz: u16,
    /// What was asked for before the limit: the device's own cap, else the host default.
    pub requested_fps: u16,
    /// The most the device can show or decode at this size and codec, when it reported it.
    pub device_max_hz: Option<u16>,
    /// Where `device_max_hz` comes from: `display` (its highest refresh rate), `decoder`
    /// (its decoder for this codec at this size) or `identity` (the rate in its identity).
    pub device_max_source: Option<&'static str>,
    /// The request was above the device's limit and was lowered to it.
    pub fps_limited_by_device: bool,
    /// The cap is set manually and is used even above what the device reports. The stream
    /// layer must not clamp to the device report when this is set.
    pub manual_max_fps: bool,
    /// Automatic: the cap follows the device's maximum.
    pub refresh_auto: bool,
    pub keyframe_interval: u16,
    pub width: u16,
    pub height: u16,
    /// Where the size comes from: `stream`, `displayMode`, `device` or `default`.
    pub size_source: &'static str,
    /// `auto`, `hardware` or `software`.
    pub encoder: String,
    /// The scaling mode asked for: `fit`, `fill`, `oneToOne` or `stretch`.
    pub scaling: String,
    /// The scaling mode in effect. Fill and 1:1 run as `fit` until the stream layer can take
    /// a part of the display.
    pub scaling_effective: String,
    pub allow_upscale: bool,
    /// The display the stream captures, when the displays could be listed.
    pub source_display_id: Option<String>,
    pub source_width: Option<u32>,
    pub source_height: Option<u32>,
    /// The display saved for the device is not attached; another one is used. Its id.
    pub source_missing: Option<String>,
    /// The device shows the test pattern instead of a display.
    pub source_test_pattern: bool,
    /// The device's screen size the picture is fitted to.
    pub view_width: u16,
    pub view_height: u16,
    /// The frame and crop the scaling mode gives. `None` when the size is set by hand or the
    /// source display is not known.
    pub plan: Option<stream_geometry::Plan>,
    /// What the device ends up showing, in words.
    pub shown: Option<String>,
    /// Why the mode in effect is not the one asked for.
    pub scaling_note: Option<String>,
}

/// Whether the stream layer can capture a part of the display instead of all of it. Fill and
/// 1:1 need it; until it can they run as fit.
pub const STREAM_TAKES_SOURCE_CROP: bool = false;

/// Stream size used when neither the user nor the device names one.
pub const DEFAULT_STREAM_SIZE: (u16, u16) = (2560, 1600);

/// Resolves the stream of a device record against the host settings and the display the
/// device drives right now.
pub fn effective_stream(record: &DeviceRecord, defaults: &HostSettings) -> EffectiveStream {
    // Unit tests resolve without looking at the machine's displays.
    // The test pattern has no display behind it: the frame is the size named for the device.
    let pattern = crate::display_layout::is_test_pattern(record.target_display_id.as_deref());
    let target = if cfg!(test) || pattern { None } else { Some(crate::display_layout::resolve_target(record.target_display_id.as_deref())) };
    effective_stream_on(record, defaults, target.as_ref())
}

/// `effective_stream` for a given source display. Without one (`None`, or the displays cannot
/// be listed) the frame is the size named for the device, as it is.
pub fn effective_stream_on(
    record: &DeviceRecord,
    defaults: &HostSettings,
    target: Option<&crate::display_layout::ResolvedTarget>,
) -> EffectiveStream {
    let settings = record.stream.resolve(defaults);
    let reported = record
        .display_caps
        .as_ref()
        .map(|caps| (caps.current_width, caps.current_height))
        .filter(|(width, height)| *width > 0 && *height > 0)
        .or_else(|| {
            record
                .screen_width
                .zip(record.screen_height)
                .map(|(width, height)| (width.min(u16::MAX as u32) as u16, height.min(u16::MAX as u32) as u16))
                .filter(|(width, height)| *width > 0 && *height > 0)
        });
    let (named, named_source) = if let Some(size) = record.stream.size() {
        (size, "stream")
    } else if let Some(mode) = record.display_mode {
        ((mode.width, mode.height), "displayMode")
    } else if let Some(size) = reported {
        (size, "device")
    } else {
        (DEFAULT_STREAM_SIZE, "default")
    };
    let requested_mode = stream_geometry::ScalingMode::from_name(&settings.scaling_mode).unwrap_or_default();
    // The source as the desktop sees it: a display turned to portrait is taller than wide.
    let source = target
        .and_then(|target| target.display.as_ref())
        .map(|display| (display.width.max(0) as u32, display.height.max(0) as u32))
        .filter(|(width, height)| *width > 0 && *height > 0);
    // The screen the picture is fitted to: what the device reported, else the size named.
    // A device reports its panel in its natural orientation (portrait for many tablets),
    // which says nothing about how it is held, so the size is only a box: its long side goes
    // along the source's long side. The picture's shape and orientation come from the source.
    let view = reported.unwrap_or(named);
    let view = match source {
        Some((width, height)) => {
            let (long, short) = (view.0.max(view.1), view.0.min(view.1));
            if width >= height { (long, short) } else { (short, long) }
        }
        None => view,
    };
    // A size set by hand is used as it is. Otherwise the scaling mode decides it from the
    // display and the device's screen, so the picture keeps its proportions.
    let plan = source.filter(|_| named_source != "stream").map(|source| {
        stream_geometry::plan(
            source,
            (view.0 as u32, view.1 as u32),
            requested_mode,
            settings.allow_upscale,
            stream_geometry::Anchor::CENTER,
            STREAM_TAKES_SOURCE_CROP,
        )
    });
    let (size, size_source) = match &plan {
        Some(plan) => (
            (plan.frame_width.min(u16::MAX as u32 & !1) as u16, plan.frame_height.min(u16::MAX as u32 & !1) as u16),
            "scaling",
        ),
        None => (named, named_source),
    };
    let other_shape = |a: (u32, u32), b: (u32, u32)| (a.0 as u64 * b.1 as u64).abs_diff(b.0 as u64 * a.1 as u64) * 100 > a.0 as u64 * b.1 as u64;
    let mut notes: Vec<String> = Vec::new();
    match &plan {
        Some(plan) if plan.mode != plan.requested => notes.push(
            "This mode needs the stream to show a part of the display, which it cannot do yet. Fit is used until it can.".to_string(),
        ),
        None if named_source == "stream" => {
            notes.push("The stream size is set by hand, so the scaling mode is not used.".to_string());
            if let Some(source) = source.filter(|source| other_shape(*source, (named.0 as u32, named.1 as u32))) {
                notes.push(format!(
                    "{}x{} has other proportions than the display ({}x{}): this distorts the picture.",
                    named.0, named.1, source.0, source.1
                ));
            }
        }
        _ => {}
    }
    if let (Some(mode), Some(source)) = (record.display_mode, source) {
        if other_shape(source, (mode.width as u32, mode.height as u32)) {
            notes.push(if requested_mode == stream_geometry::ScalingMode::Stretch {
                format!(
                    "The display mode saved for this device ({}x{}) has other proportions than the display it shows ({}x{}).",
                    mode.width, mode.height, source.0, source.1
                )
            } else {
                format!(
                    "The display mode saved for this device ({}x{}) has other proportions than the display it shows ({}x{}). \
                     Using it as the stream size would distort the picture, so the stream follows the display.",
                    mode.width, mode.height, source.0, source.1
                )
            });
        }
    }
    let scaling_note = (!notes.is_empty()).then(|| notes.join(" "));
    let (device_max_hz, device_max_source) = device_max_fps(record, &settings.codec, size);
    let manual = record.stream.manual_max_fps == Some(true) && record.stream.refresh_cap_hz.is_some();
    let auto = !manual && record.stream.refresh_auto == Some(true);
    // Automatic asks for the device's maximum; without a report it is the host default.
    let wanted = if auto { device_max_hz.unwrap_or(settings.refresh_cap_hz) } else { settings.refresh_cap_hz }.max(1);
    // A display mode with a refresh rate also caps the frame rate.
    let mode_hz = record.display_mode.map(|mode| mode.refresh_hz).filter(|hz| *hz > 0);
    let requested = if manual { wanted } else { mode_hz.map_or(wanted, |hz| hz.min(wanted)) };
    // The device's report bounds the rate unless the maximum is set manually.
    let capped = match device_max_hz {
        Some(max) if !manual => requested.min(max.max(1)),
        _ => requested,
    };
    EffectiveStream {
        codec: settings.codec,
        quality: settings.quality,
        refresh_cap_hz: capped,
        requested_fps: requested,
        device_max_hz,
        device_max_source,
        fps_limited_by_device: capped < requested,
        manual_max_fps: manual,
        refresh_auto: auto,
        keyframe_interval: settings.keyframe_interval,
        width: size.0,
        height: size.1,
        size_source,
        encoder: record.stream.encoder.clone().unwrap_or_else(|| "auto".to_string()),
        scaling: requested_mode.name().to_string(),
        scaling_effective: plan.as_ref().map_or(requested_mode, |plan| plan.mode).name().to_string(),
        allow_upscale: settings.allow_upscale,
        source_display_id: target.and_then(|target| target.display.as_ref()).map(|display| display.id.clone()),
        source_width: source.map(|source| source.0),
        source_height: source.map(|source| source.1),
        source_missing: target.and_then(|target| target.missing.clone()),
        source_test_pattern: crate::display_layout::is_test_pattern(record.target_display_id.as_deref()),
        view_width: view.0,
        view_height: view.1,
        shown: plan.as_ref().map(stream_geometry::describe),
        plan,
        scaling_note,
    }
}

/// The highest frame rate the device reported it can take for `codec` at `size`: its highest
/// display refresh rate, lowered by its decoder's rated rate when that is less. Without
/// display capabilities, the refresh rate in its identity. `None` when it reported nothing.
fn device_max_fps(record: &DeviceRecord, codec: &str, size: (u16, u16)) -> (Option<u16>, Option<&'static str>) {
    let Some(caps) = record.display_caps.as_ref().filter(|caps| caps.max_hz > 0) else {
        let identity = record.refresh_hz.filter(|hz| *hz > 0).map(|hz| hz.min(u16::MAX as u32) as u16);
        return (identity, identity.map(|_| "identity"));
    };
    let mut limit = (caps.max_hz, "display");
    if let Some(codec_id) = codec::codec_id_from_name(codec) {
        let pixels = size.0 as u64 * size.1 as u64;
        // What a decoder rated for `maxFpsAtMax` at its largest size does at this size.
        let decoder = caps
            .codecs
            .iter()
            .filter(|decoder| decoder.codec_id == codec_id as u8 && decoder.max_fps_at_max > 0 && pixels > 0)
            .map(|decoder| {
                let rated = decoder.max_width as u64 * decoder.max_height as u64 * decoder.max_fps_at_max as u64;
                (rated / pixels).min(u16::MAX as u64) as u16
            })
            .max();
        if let Some(decoder) = decoder.filter(|fps| *fps > 0 && *fps < limit.0) {
            limit = (decoder, "decoder");
        }
    }
    (Some(limit.0), Some(limit.1))
}

/// `effective_stream` for a saved device; `None` when the id is not in the registry.
pub fn effective_stream_of(device_id: &str, defaults: &HostSettings) -> Option<EffectiveStream> {
    device_store::get(device_id).map(|record| effective_stream(&record, defaults))
}

/// The "Pointer mapping" diagnostics of a device: where its touch and pen positions land.
/// For a device that is not connected it is what would apply when it connects.
pub fn pointer_mapping_of(device_id: &str) -> Option<crate::pointer_map::PointerMappingView> {
    if let Some(view) = host_transport::pointer_mapping_view(device_id) {
        return Some(view);
    }
    let record = device_store::get(device_id)?;
    let view = record
        .display_caps
        .as_ref()
        .map(|caps| (caps.current_width as u32, caps.current_height as u32))
        .filter(|(width, height)| *width > 0 && *height > 0)
        .or_else(|| record.screen_width.zip(record.screen_height).filter(|(width, height)| *width > 0 && *height > 0));
    let resolved = crate::pointer_map::resolve(device_id, record.target_display_id.as_deref(), false, view, false);
    Some(crate::pointer_map::view_of(&resolved, None, false))
}

/// Says where a stream asks for more than the device reported it can show or decode. Sizes
/// are compared in either orientation. An empty list means nothing exceeds the report.
pub fn stream_warnings(caps: &DisplayCapsPacket, stream: &EffectiveStream) -> Vec<String> {
    let fits = |width: u16, height: u16, max_width: u16, max_height: u16| {
        (width <= max_width && height <= max_height) || (width <= max_height && height <= max_width)
    };
    let mut warnings = Vec::new();
    let (width, height, fps) = (stream.width, stream.height, stream.refresh_cap_hz);
    if caps.max_width > 0 && caps.max_height > 0 && !fits(width, height, caps.max_width, caps.max_height) {
        warnings.push(format!(
            "The stream size {width}x{height} is larger than the device's largest display mode, {}x{}. The device scales it down.",
            caps.max_width, caps.max_height
        ));
    }
    if caps.max_hz > 0 && fps > caps.max_hz {
        warnings.push(format!(
            "The frame rate of {fps} Hz is above the {} Hz this device reports; frames it cannot show are wasted.",
            caps.max_hz
        ));
    } else if caps.current_hz > 0 && fps > caps.current_hz {
        warnings.push(format!(
            "The frame rate cap of {fps} Hz is above the {} Hz the device's display runs at now (it can run at up to {} Hz).",
            caps.current_hz, caps.max_hz.max(caps.current_hz)
        ));
    }
    let codec_id = codec::codec_id_from_name(&stream.codec);
    if let (Some(codec_id), false) = (codec_id, caps.codecs.is_empty()) {
        let name = codec::codec_name(codec_id);
        let decoders: Vec<_> = caps.codecs.iter().filter(|decoder| decoder.codec_id == codec_id as u8).collect();
        if decoders.is_empty() {
            warnings.push(format!(
                "The device lists no decoder for {name}. Another codec both sides support is used instead."
            ));
        } else if !decoders.iter().any(|decoder| fits(width, height, decoder.max_width, decoder.max_height)) {
            let best = decoders.iter().max_by_key(|decoder| decoder.max_width as u32 * decoder.max_height as u32).unwrap();
            warnings.push(format!(
                "The stream size {width}x{height} is larger than the device's {name} decoder takes ({}x{}).",
                best.max_width, best.max_height
            ));
        } else {
            // A decoder keeps up when the pixels per second stay under what it does at its largest size.
            let wanted = width as u64 * height as u64 * fps as u64;
            let rated: Vec<_> = decoders.iter().filter(|decoder| decoder.max_fps_at_max > 0).collect();
            let enough = rated.is_empty()
                || rated.iter().any(|decoder| {
                    fits(width, height, decoder.max_width, decoder.max_height)
                        && wanted <= decoder.max_width as u64 * decoder.max_height as u64 * decoder.max_fps_at_max as u64
                });
            if !enough {
                let best = rated.iter().max_by_key(|decoder| decoder.max_fps_at_max).unwrap();
                warnings.push(format!(
                    "{width}x{height} at {fps} Hz is more than the device's {name} decoder is rated for ({}x{} at {} Hz).",
                    best.max_width, best.max_height, best.max_fps_at_max
                ));
            }
        }
    }
    warnings
}

/// The host stream settings the views resolve against. The app sets them at startup and on
/// every change; until then they are the built-in defaults.
static HOST_STREAM_DEFAULTS: std::sync::Mutex<Option<HostSettings>> = std::sync::Mutex::new(None);

pub fn set_host_stream_defaults(settings: HostSettings) {
    if let Ok(mut guard) = HOST_STREAM_DEFAULTS.lock() {
        *guard = Some(settings);
    }
    host_transport::notify_changed();
}

pub fn host_stream_defaults() -> HostSettings {
    HOST_STREAM_DEFAULTS
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
        .unwrap_or_default()
}

/// The other saved devices set to the same display as `record`, by name.
fn display_conflicts(record: &DeviceRecord, all: &[DeviceRecord]) -> Vec<String> {
    let Some(display) = record.target_display_id.as_deref().filter(|id| !id.trim().is_empty()) else {
        return Vec::new();
    };
    all.iter()
        .filter(|other| other.id != record.id)
        .filter(|other| {
            other
                .target_display_id
                .as_deref()
                .is_some_and(|id| id.trim().eq_ignore_ascii_case(display.trim()))
        })
        .map(|other| other.name.clone())
        .collect()
}

/// The stream settings a session of `device_id` runs with: the device's overrides over the
/// host settings. Without a device (or for one that is not saved) the host settings as is.
pub fn effective_stream_settings(device_id: Option<&str>, defaults: &HostSettings) -> HostSettings {
    device_id
        .and_then(device_store::get)
        .map_or_else(|| defaults.clone(), |record| record.stream.resolve(defaults))
}

/// Sets a device's own stream settings. Fields that are null follow the host settings again.
/// They apply from the next session configuration and stream start of that device.
pub fn set_stream_overrides(id: &str, overrides: StreamOverrides) -> Result<DeviceRecord, String> {
    let overrides = overrides.cleaned();
    let record = device_store::update(id, |device| device.stream = overrides.clone())?;
    host_transport::notify_changed();
    Ok(record)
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
    // The device's overrides over the host defaults: what its input is handled with.
    let input_settings = record.input.resolve(&input_config::defaults());
    let effective = input_settings.permissions();
    let display_caps = link
        .and_then(|link| link.display_caps.clone())
        .or_else(|| record.display_caps.clone());
    let stream_effective = effective_stream(record, &host_stream_defaults());
    let stream_warnings = display_caps
        .as_ref()
        .map(|caps| stream_warnings(caps, &stream_effective))
        .unwrap_or_default();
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
    let usb_mode = effective_usb_mode(record);
    let usb_mode_resolved = match usb_mode {
        UsbMode::Auto => usb_transport::mode_in_use(&record.id)
            .unwrap_or_else(|| usb_transport::resolve(usb_mode, record.adb_serial.as_deref())),
        concrete => concrete,
    };
    let usb_mode_report = usb_transport::transport_for(usb_mode_resolved).availability(record.adb_serial.as_deref());
    let attached = usb_attached(record);
    // A link that is up or being dialed says which route it uses; otherwise the next one.
    let live_route = link
        .filter(|link| !matches!(link.state, LinkState::Offline | LinkState::Error))
        .and_then(|link| link.endpoint.as_ref())
        .map(|endpoint| match endpoint {
            Endpoint::Usb { .. } => Route::Usb,
            Endpoint::Tcp { .. } => Route::Wifi,
        });

    DeviceView {
        id: record.id.clone(),
        name: record.name.clone(),
        transport: record.transport.clone(),
        status: status_label(state).to_string(),
        last_seen: last_seen_ms.map(|then| relative_time(then, now)),
        input_permissions: effective.clone(),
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
        discovered: false,
        usb: None,
        usb_mode,
        usb_mode_resolved,
        usb_mode_setting: record.usb_mode_setting(),
        usb_mode_available: usb_mode_report.available,
        usb_mode_note: usb_mode_report.note,
        usb_route: usb_transport::route_view(&record.id),
        preferred_route: record.route_preference(),
        route: live_route.or_else(|| route_of(record)),
        routes: RoutesView {
            usb: record.has_usb(),
            wifi: record.has_address(),
            usb_attached: attached,
        },
        stream_overrides: record.stream.clone(),
        input_overrides: record.input,
        input_settings,
        pen_in_range: link.is_some_and(|link| link.pen_in_range),
        display_mode: record.display_mode,
        display_conflicts: Vec::new(),
        sync_mode: record.sync_mode,
        own_profile: (record.sync_mode == SyncMode::Separate && !record.id.starts_with(DISCOVERED_ID_PREFIX))
            .then(|| profile_sync::device_summary(&record.id))
            .flatten(),
        display_caps,
        stream_effective,
        stream_warnings,
    }
}

/// The list entry of an attached tablet that is not saved: what it would look like once it
/// is, with nothing of it stored anywhere.
fn discovered_view(usb: &UsbDeviceView, host_profile_ms: Option<u64>, now: u64) -> DeviceView {
    let name = usb
        .model
        .clone()
        .unwrap_or_else(|| default_name(TRANSPORT_USB, None, Some(&usb.serial)));
    let mut record = DeviceRecord::new(&name, TRANSPORT_USB);
    record.id = format!("{DISCOVERED_ID_PREFIX}{}", usb.serial);
    record.name_is_default = true;
    record.adb_serial = Some(usb.serial.clone());
    record.port = usb.device_port;
    record.model = usb.model.clone();
    // What a one-click connect would save.
    record.auto_connect = true;
    let mut view = view_of(&record, None, host_profile_ms, now);
    view.discovered = true;
    view.usb = Some(usb.clone());
    view.route = Some(Route::Usb);
    view.routes.usb_attached = Some(usb.adb_state == "device");
    view
}

/// Every saved device with its live state, in the order they were added, followed by the
/// tablets that are attached over USB but not saved (`discovered: true`).
pub fn list_views() -> Vec<DeviceView> {
    let records = device_store::list();
    let links = host_transport::snapshots();
    let host_profile_ms = profile_sync::summary().map(|profile| profile.timestamp_ms);
    let now = now_ms();
    let attached = usb_discovery::views();
    let mut list: Vec<DeviceView> = records
        .iter()
        .map(|record| {
            let link = links.iter().find(|link| link.id == record.id);
            let mut view = view_of(record, link, host_profile_ms, now);
            view.display_conflicts = display_conflicts(record, &records);
            view.usb = record
                .adb_serial
                .as_deref()
                .and_then(|serial| attached.iter().find(|usb| usb.serial == serial))
                .cloned();
            view
        })
        .collect();
    list.extend(
        attached
            .iter()
            .filter(|usb| !records.iter().any(|record| record.adb_serial.as_deref() == Some(usb.serial.as_str())))
            .map(|usb| discovered_view(usb, host_profile_ms, now)),
    );
    list
}

/// The saved devices only: `list_views` without the discovered entries.
pub fn saved_views() -> Vec<DeviceView> {
    list_views().into_iter().filter(|device| !device.discovered).collect()
}

/// What the registry knows about an attached adb serial, for USB detection.
pub fn usb_match(serial: &str) -> Option<UsbMatch> {
    let record = device_store::with(|registry| registry.find_by_serial(serial).cloned())?;
    let connected = host_transport::snapshot(&record.id).is_some_and(|link| {
        link.state == LinkState::Connected && matches!(link.endpoint, Some(Endpoint::Usb { .. }))
    });
    Some(UsbMatch {
        device_id: record.id,
        name: record.name,
        port: record.port,
        connected,
    })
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
    /// `adb` or `accessory`; left out, the device follows the host default.
    pub usb_mode: Option<String>,
    /// `auto` (default), `usb` or `wifi`.
    pub preferred_route: Option<String>,
}

/// Reads a USB mode argument: `auto`, `adb`, `accessory`, `tether`, or `default` / empty for
/// "follow the host default".
fn parse_usb_mode_setting(name: &str) -> Result<Option<UsbMode>, String> {
    let name = name.trim();
    if name.is_empty() || name.eq_ignore_ascii_case("default") {
        return Ok(None);
    }
    UsbMode::parse(name)
        .map(Some)
        .ok_or_else(|| format!("Unknown USB mode \"{name}\". Use auto, adb, accessory, tether or default."))
}

fn parse_route_preference(name: &str) -> Result<RoutePreference, String> {
    RoutePreference::parse(name)
        .ok_or_else(|| format!("Unknown route \"{}\". Use auto, usb or wifi.", name.trim()))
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
    let usb_mode = new.usb_mode.as_deref().map(parse_usb_mode_setting).transpose()?;
    let preferred_route = new.preferred_route.as_deref().map(parse_route_preference).transpose()?;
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
                if let Some(mode) = usb_mode {
                    device.usb_mode = mode.map(|mode| mode.as_str().to_string());
                }
                if let Some(route) = preferred_route {
                    device.preferred_route = route.as_str().to_string();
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
            record.input = InputOverrides::from_legacy_permissions(&permissions);
        }
        record.usb_mode = usb_mode.flatten().map(|mode| mode.as_str().to_string());
        if let Some(route) = preferred_route {
            record.preferred_route = route.as_str().to_string();
        }
        registry.add(record)
    })?;
    host_transport::notify_changed();
    Ok(record)
}

/// What a one-click add or connect of a detected tablet may override. Everything is optional.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UsbConnectOptions {
    /// A friendly name. Left out, the tablet's model is used until the tablet reports its
    /// own name.
    pub name: Option<String>,
    /// The port the tablet's app listens on, when it is not the default 1445.
    pub device_port: Option<u16>,
    /// `adb` or `accessory`; left out, the host default.
    pub usb_mode: Option<String>,
    /// Connect this tablet by itself from now on (default: yes).
    pub auto_connect: Option<bool>,
}

/// Saves the attached tablet with that adb serial, or returns the device that already has
/// it. A new device is named after its model until it reports a name of its own, is set to
/// connect automatically unless told otherwise, and takes the tablet port the user set for
/// it. For a device that is already saved only the options that are given are applied.
pub fn adopt_usb_device(serial: &str, options: UsbConnectOptions) -> Result<DeviceRecord, String> {
    let serial = serial.trim();
    if serial.is_empty() {
        return Err("No USB device was chosen.".to_string());
    }
    let seen = usb_discovery::attached_device(serial);
    let port = options
        .device_port
        .filter(|port| *port != 0)
        .or_else(|| usb_discovery::port_override(serial));
    let name = clean(options.name.clone());
    let usb_mode = options.usb_mode.as_deref().map(parse_usb_mode_setting).transpose()?;
    let model = seen.as_ref().and_then(|device| device.model.clone());

    let record = device_store::with(|registry| {
        if let Some(id) = registry.find_by_serial(serial).map(|device| device.id.clone()) {
            return registry.update(&id, |device| {
                if let Some(name) = &name {
                    device.name = name.clone();
                    device.name_is_default = false;
                }
                if let Some(port) = port {
                    device.port = port;
                }
                if let Some(mode) = usb_mode {
                    device.usb_mode = mode.map(|mode| mode.as_str().to_string());
                }
                if let Some(auto_connect) = options.auto_connect {
                    device.auto_connect = auto_connect;
                }
                if device.model.is_none() {
                    device.model = model.clone();
                }
            });
        }
        let placeholder = model
            .clone()
            .unwrap_or_else(|| default_name(TRANSPORT_USB, None, Some(serial)));
        let mut record = DeviceRecord::new(name.as_deref().unwrap_or(&placeholder), TRANSPORT_USB);
        record.name_is_default = name.is_none();
        record.adb_serial = Some(serial.to_string());
        record.port = port.unwrap_or(DEFAULT_PORT);
        record.model = model.clone();
        record.auto_connect = options.auto_connect.unwrap_or(true);
        record.usb_mode = usb_mode.flatten().map(|mode| mode.as_str().to_string());
        registry.add(record)
    })?;
    // The port now lives in the registry.
    if usb_discovery::port_override(serial).is_some() {
        usb_discovery::set_port_override(serial, None);
    }
    host_transport::notify_changed();
    Ok(record)
}

/// One click on a detected tablet: saves it (see `adopt_usb_device`) and connects it over the
/// cable, waiting for the first attempt. Returns the device's registry id.
pub fn connect_usb_device(serial: &str, options: UsbConnectOptions) -> Result<String, String> {
    let record = adopt_usb_device(serial, options)?;
    if host_transport::is_device_connected(&record.id) {
        return Ok(record.id);
    }
    let options = options_of(&record);
    host_transport::set_device_usb_mode(&record.id, effective_usb_mode(&record));
    activate_if_free(&record.id);
    // The user chose the cable, whatever route the device would take by itself.
    let endpoint = Endpoint::Usb {
        serial: record.adb_serial.clone(),
        device_port: record.port,
    };
    host_transport::connect_endpoint(&record.id, endpoint, options)?;
    Ok(record.id)
}

/// Sets a device's USB mode and preferred route. `usb_mode`: `adb`, `accessory`, or `default`
/// to follow the host default; `preferred_route`: `auto`, `usb` or `wifi`. Arguments left
/// out keep their saved value. A connected device keeps its link until it is reconnected.
pub fn set_usb_options(
    id: &str,
    usb_mode: Option<String>,
    preferred_route: Option<String>,
) -> Result<DeviceRecord, String> {
    let usb_mode = usb_mode.as_deref().map(parse_usb_mode_setting).transpose()?;
    let preferred_route = preferred_route.as_deref().map(parse_route_preference).transpose()?;
    let record = device_store::update(id, |device| {
        if let Some(mode) = usb_mode {
            device.usb_mode = mode.map(|mode| mode.as_str().to_string());
        }
        if let Some(route) = preferred_route {
            device.preferred_route = route.as_str().to_string();
        }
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
    let uid = device_store::get(id).and_then(|record| record.device_uid);
    host_transport::forget_device(id);
    let removed = device_store::with(|registry| registry.remove(id))?;
    // The pair key goes with the device, unless another saved entry is the same device.
    if let Some(uid) = uid.filter(|uid| pair_key_unused(uid, &device_store::list())) {
        crate::pairing::forget_key(uid.as_str());
    }
    host_transport::notify_changed();
    Ok(removed)
}

/// No saved device other than the one being forgotten is this device (same `device_uid`).
fn pair_key_unused(uid: &str, remaining: &[DeviceRecord]) -> bool {
    !remaining.iter().any(|record| record.device_uid.as_deref().is_some_and(|other| other.eq_ignore_ascii_case(uid)))
}

/// Deletes the pair key of a saved device and keeps the device. It must be paired again
/// (QR code or approval on the device) before it connects with a key next time.
pub fn remove_pairing(id: &str) -> Result<bool, String> {
    let record = device_store::get(id).ok_or_else(|| format!("Unknown device {id}"))?;
    let Some(uid) = record.device_uid else {
        return Ok(false);
    };
    let had = crate::pairing::paired_device_ids().iter().any(|paired| paired.eq_ignore_ascii_case(&uid));
    crate::pairing::forget_key(&uid);
    host_transport::notify_changed();
    Ok(had)
}

/// Where a device is dialed right now: over the cable or at its address, by its preferred
/// route and by whether the cable is attached (see `choose_route`).
fn endpoint_of(record: &DeviceRecord) -> Result<Endpoint, String> {
    match route_of(record) {
        Some(Route::Usb) => Ok(Endpoint::Usb {
            serial: record.adb_serial.clone(),
            device_port: record.port,
        }),
        Some(Route::Wifi) => Ok(Endpoint::Tcp {
            host: record.address.as_deref().unwrap_or_default().trim().to_string(),
            port: record.port,
        }),
        None if record.route_preference() == RoutePreference::Usb => Err(format!(
            "{} is set to connect over USB only, but no USB connection is known for it. Plug \
             the tablet in, or set its preferred route to automatic.",
            record.name
        )),
        None => Err(format!(
            "No address is saved for {}. Edit the device and enter the tablet's IP address, or \
             connect it over USB.",
            record.name
        )),
    }
}

/// Everything a dial needs, with the device's USB mode handed to the connection manager.
fn prepare_dial(record: &DeviceRecord) -> Result<(Endpoint, ConnectOptions), String> {
    let endpoint = endpoint_of(record)?;
    host_transport::set_device_usb_mode(&record.id, effective_usb_mode(record));
    Ok((endpoint, options_of(record)))
}

fn options_of(record: &DeviceRecord) -> ConnectOptions {
    ConnectOptions {
        keep_trying: record.auto_connect,
        input: record.input,
        target_display: record.target_display_id.clone(),
        sync_enabled: record.sync_enabled,
        sync_mode: record.sync_mode,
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
    if let Some(serial) = id.strip_prefix(DISCOVERED_ID_PREFIX) {
        // An attached tablet that is not saved yet: save it, then connect it.
        return connect_usb_device(serial, UsbConnectOptions::default()).map(|_| ());
    }
    let record = device_store::get(id).ok_or_else(|| format!("Unknown device {id}"))?;
    if host_transport::is_device_connected(id) {
        return Ok(());
    }
    let (endpoint, options) = prepare_dial(&record)?;
    activate_if_free(id);
    host_transport::connect_endpoint(id, endpoint, options)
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
        let Ok((endpoint, options)) = prepare_dial(&record) else {
            continue;
        };
        activate_if_free(&record.id);
        host_transport::connect_in_background(&record.id, endpoint, options);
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

/// Sets a device's own remote input and pen settings. A field that is null follows the host
/// default again. What a kind that is now off still held is released at once.
pub fn set_input_overrides(id: &str, overrides: InputOverrides) -> Result<DeviceRecord, String> {
    let overrides = overrides.cleaned();
    let record = device_store::update(id, |device| device.input = overrides)?;
    host_transport::set_device_input(id, record.input);
    Ok(record)
}

/// Older form of `set_input_overrides`: the four switches, each set for this device.
pub fn set_input_permissions(id: &str, permissions: InputPermissions) -> Result<DeviceRecord, String> {
    let current = device_store::get(id).ok_or_else(|| format!("Unknown device {id}"))?;
    set_input_overrides(
        id,
        InputOverrides {
            enable_input: Some(permissions.enable_input),
            keyboard: Some(permissions.keyboard),
            touch: Some(permissions.touch),
            pen: Some(permissions.pen),
            ..current.input
        },
    )
}

/// Sets the display a device drives and the mode saved for it. `display_id` is a display id
/// from `list_displays` or `None` for the session's display; `mode` is the size and refresh
/// rate, or `None` to follow what the device reports. Two devices may be set to the same
/// display; the views then list the clash (`displayConflicts`).
pub fn set_display(
    id: &str,
    display_id: Option<String>,
    mode: Option<DisplayModeSetting>,
) -> Result<DeviceRecord, String> {
    let display_id = clean(display_id);
    let mode = match mode {
        Some(mode) => Some(mode.cleaned().ok_or_else(|| {
            format!(
                "A display mode needs a width and a height of at least {} pixels.",
                device_store::MIN_SIDE
            )
        })?),
        None => None,
    };
    let record = device_store::update(id, |device| {
        device.target_display_id = display_id.clone();
        device.display_mode = mode;
    })?;
    host_transport::set_device_target_display(id, display_id);
    host_transport::notify_changed();
    Ok(record)
}

/// Sets whether a device shares the common profile (`shared`) or has the host keep its
/// profile under its own id (`separate`).
pub fn set_sync_mode(id: &str, mode: SyncMode) -> Result<DeviceRecord, String> {
    let record = device_store::update(id, |device| device.sync_mode = mode)?;
    host_transport::set_sync_mode(id, mode);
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
    // The caller asked for this address, whatever route the device would take by itself.
    let endpoint = Endpoint::Tcp {
        host: host.to_string(),
        port: record.port,
    };
    host_transport::connect_endpoint(&record.id, endpoint, options_of(&record))?;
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
    host_transport::set_device_usb_mode(&record.id, effective_usb_mode(&record));
    // The caller asked for the cable, whatever route the device would take by itself.
    let endpoint = Endpoint::Usb {
        serial: record.adb_serial.clone(),
        device_port: record.port,
    };
    host_transport::connect_endpoint(&record.id, endpoint, options_of(&record))?;
    let forward = adb_bridge::forward_of(&record.id)
        .ok_or_else(|| "The adb forward is gone.".to_string())?;
    Ok((record.id, forward))
}

// ---------------------------------------------------------------------------------------------
// What USB detection reports
// ---------------------------------------------------------------------------------------------

/// Dials a device again over the route it takes now, in the background, keeping its session.
fn redial(record: &DeviceRecord) -> bool {
    let Ok((endpoint, options)) = prepare_dial(record) else {
        return false;
    };
    activate_if_free(&record.id);
    host_transport::switch_route(&record.id, endpoint, options);
    true
}

/// A tablet on USB became usable: it was plugged in, authorized, or its app was opened.
///
/// - A saved device the host is waiting for is dialed at once, over the cable when that is
///   its route now (a device waiting on Wi-Fi moves to the cable).
/// - A saved device that is set to connect automatically is connected, when the host setting
///   "connect USB devices when they are plugged in" is on.
/// - A tablet the host has never seen is saved and connected only when the host setting for
///   unknown devices is on.
///
/// A device that is connected (over either route) is left alone: a working session is not
/// interrupted to move it onto the cable.
pub(crate) fn on_usb_ready(serial: &str) {
    let settings = usb_discovery::settings();
    let saved = device_store::with(|registry| registry.find_by_serial(serial).cloned());
    let (record, fresh) = match saved {
        Some(record) => (record, false),
        None => {
            if !settings.auto_connect_new {
                return;
            }
            match adopt_usb_device(serial, UsbConnectOptions::default()) {
                Ok(record) => (record, true),
                Err(_) => return,
            }
        }
    };
    let state = host_transport::snapshot(&record.id).map_or(LinkState::Offline, |link| link.state);
    let wanted = match state {
        LinkState::Connected | LinkState::Connecting => false,
        LinkState::Waiting => true,
        LinkState::Offline | LinkState::Error => fresh || (record.auto_connect && settings.auto_connect),
    };
    if wanted && route_of(&record) == Some(Route::Usb) {
        redial(&record);
    }
}

/// A device answered over USB tethering (`tether_beacon`) on the adapter with that USB serial.
/// A saved device (by serial, else by its device id) learns the serial when it had none and is
/// then treated like a device that became ready on the cable; an unknown one is handled like
/// any new device on the cable (saved and connected only with "connect new devices").
pub(crate) fn on_tether_found(serial: Option<&str>, device_uid: &str) {
    let Some(serial) = serial.map(str::trim).filter(|serial| !serial.is_empty()) else {
        return;
    };
    let by_uid = device_store::with(|registry| {
        registry
            .find_by_serial(serial)
            .is_none()
            .then(|| registry.find_by_uid(device_uid).cloned())
            .flatten()
    });
    if let Some(record) = by_uid {
        if record.adb_serial.is_none() {
            on_usb_serial(&record.id, serial);
        } else {
            // Known under another serial: dial it the way it is saved.
            return;
        }
    }
    on_usb_ready(serial);
}

/// A tablet was unplugged. Whatever the USB transport held for it is removed, and a session
/// that ran over the cable moves to Wi-Fi when the device's route allows it; otherwise the
/// usual reconnect rules apply and the device is dialed again when it comes back.
pub(crate) fn on_usb_detached(serial: &str) {
    let Some(record) = device_store::with(|registry| registry.find_by_serial(serial).cloned()) else {
        return;
    };
    usb_transport::close_all_for(&record.id);
    let Some(link) = host_transport::snapshot(&record.id) else {
        return;
    };
    let over_usb = matches!(link.endpoint, Some(Endpoint::Usb { .. }));
    let wanted = matches!(
        link.state,
        LinkState::Connected | LinkState::Connecting | LinkState::Waiting
    );
    if over_usb && wanted && route_of(&record) == Some(Route::Wifi) {
        redial(&record);
    }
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

pub(crate) fn on_display_caps(id: &str, caps: &DisplayCapsPacket) {
    let _ = device_store::update(id, |device| {
        device.display_caps = Some(caps.clone());
        if caps.current_width > 0 && caps.current_height > 0 {
            device.screen_width = Some(caps.current_width as u32);
            device.screen_height = Some(caps.current_height as u32);
        }
        if caps.current_hz > 0 {
            device.refresh_hz = Some(caps.current_hz as u32);
        }
    });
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
            host_transport::set_device_input(id, record.input);
            host_transport::set_sync_mode(id, record.sync_mode);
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
    fn forgetting_a_device_frees_its_pair_key_unless_another_entry_is_the_same_device() {
        let uid = "ab".repeat(16);
        let mut other = record("Other");
        other.device_uid = Some("cd".repeat(16));
        assert!(pair_key_unused(&uid, &[other.clone()]));
        assert!(pair_key_unused(&uid, &[]));
        let mut same = record("Same device over USB");
        same.device_uid = Some(uid.to_uppercase());
        assert!(!pair_key_unused(&uid, &[other, same]));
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
    fn the_route_follows_the_preference_and_the_cable() {
        use RoutePreference::{Auto, Usb, Wifi};
        // Known both ways, automatic: the cable while it is attached, Wi-Fi when it is not.
        assert_eq!(choose_route(Auto, true, true, Some(true), false), Some(Route::Usb));
        assert_eq!(choose_route(Auto, true, true, Some(false), true), Some(Route::Wifi));
        // The cable's state is not known: the way the device was saved decides.
        assert_eq!(choose_route(Auto, true, true, None, true), Some(Route::Usb));
        assert_eq!(choose_route(Auto, true, true, None, false), Some(Route::Wifi));
        // Known one way only: that way, attached or not.
        assert_eq!(choose_route(Auto, true, false, Some(false), true), Some(Route::Usb));
        assert_eq!(choose_route(Auto, false, true, Some(true), false), Some(Route::Wifi));
        assert_eq!(choose_route(Auto, false, false, None, false), None);
        // A fixed preference never falls back.
        assert_eq!(choose_route(Usb, true, true, Some(false), false), Some(Route::Usb));
        assert_eq!(choose_route(Usb, false, true, Some(true), false), None);
        assert_eq!(choose_route(Wifi, true, true, Some(true), true), Some(Route::Wifi));
        assert_eq!(choose_route(Wifi, true, false, Some(true), true), None);
    }

    #[test]
    fn a_device_known_both_ways_is_dialed_by_its_preferred_route() {
        let mut device = record("Both ways");
        device.address = Some(" 192.168.1.30 ".into());
        device.adb_serial = Some("SERIAL-BOTH".into());
        device.port = 1500;
        // Detection does not run in tests, so the saved transport decides for "automatic".
        assert_eq!(
            endpoint_of(&device).unwrap(),
            Endpoint::Tcp { host: "192.168.1.30".into(), port: 1500 }
        );
        device.transport = "usb".into();
        let usb = Endpoint::Usb { serial: Some("SERIAL-BOTH".into()), device_port: 1500 };
        assert_eq!(endpoint_of(&device).unwrap(), usb);
        device.preferred_route = "wifi".into();
        assert!(matches!(endpoint_of(&device).unwrap(), Endpoint::Tcp { .. }));
        device.transport = "tcp".into();
        device.preferred_route = "usb".into();
        assert_eq!(endpoint_of(&device).unwrap(), usb);

        let view = view_of(&device, None, None, 0);
        assert_eq!(view.route, Some(Route::Usb));
        assert_eq!(view.preferred_route, RoutePreference::Usb);
        assert!(view.routes.usb && view.routes.wifi);
        assert_eq!(view.routes.usb_attached, None);

        // A fixed route that is not possible says so instead of taking the other one.
        device.adb_serial = None;
        let error = endpoint_of(&device).unwrap_err();
        assert!(error.contains("over USB only"), "{error}");
        device.preferred_route = "wifi".into();
        device.address = None;
        assert!(endpoint_of(&device).unwrap_err().contains("No address is saved"));
        assert_eq!(view_of(&device, None, None, 0).route, None);
    }

    #[test]
    fn each_device_streams_with_its_own_effective_settings() {
        let defaults = HostSettings::default();
        let plain = device_store::with(|registry| registry.add(record("Stream plain"))).unwrap();
        let tuned = device_store::with(|registry| registry.add(record("Stream tuned"))).unwrap();
        let saved = set_stream_overrides(
            &tuned.id,
            StreamOverrides {
                codec: Some(" H.265 HEVC ".into()),
                quality: Some(200),
                ..StreamOverrides::default()
            },
        )
        .unwrap();
        assert_eq!(saved.stream.codec.as_deref(), Some("H.265 HEVC"));
        assert_eq!(saved.stream.quality, Some(100));

        let effective = effective_stream_settings(Some(&tuned.id), &defaults);
        assert_eq!(effective.codec, "H.265 HEVC");
        assert_eq!(effective.quality, 100);
        assert_eq!(effective.refresh_cap_hz, defaults.refresh_cap_hz);
        // The other device, no device and an unknown device all get the defaults.
        for id in [Some(plain.id.as_str()), None, Some("dev-unknown")] {
            let effective = effective_stream_settings(id, &defaults);
            assert_eq!(effective.codec, defaults.codec);
            assert_eq!(effective.quality, defaults.quality);
        }
        let json = serde_json::to_value(view(&tuned.id).unwrap()).unwrap();
        assert_eq!(json["streamOverrides"]["codec"], "H.265 HEVC");
        assert_eq!(json["streamOverrides"]["refreshCapHz"], serde_json::Value::Null);

        // Resetting everything goes back to the defaults.
        set_stream_overrides(&tuned.id, StreamOverrides::default()).unwrap();
        assert_eq!(effective_stream_settings(Some(&tuned.id), &defaults).codec, defaults.codec);
        forget_device(&plain.id).unwrap();
        forget_device(&tuned.id).unwrap();
    }

    #[test]
    fn the_view_carries_the_usb_fields() {
        let mut device = record("Sofa");
        device.adb_serial = Some("SERIAL-VIEW".into());
        device.usb_mode = Some("accessory".into());
        let json = serde_json::to_value(view_of(&device, None, None, 0)).unwrap();
        assert_eq!(json["discovered"], false);
        assert_eq!(json["usb"], serde_json::Value::Null);
        assert_eq!(json["usbMode"], "accessory");
        assert_eq!(json["usbModeSetting"], "accessory");
        assert_eq!(json["usbModeAvailable"], false);
        assert_eq!(json["preferredRoute"], "auto");
        assert_eq!(json["route"], "usb");
        assert_eq!(json["routes"]["usb"], true);
        assert_eq!(json["routes"]["wifi"], false);

        assert_eq!(json["usbModeResolved"], "accessory");

        // Without a mode of its own a device follows the host default: automatic, which
        // resolves to the one mode this build can use.
        device.usb_mode = None;
        let json = serde_json::to_value(view_of(&device, None, None, 0)).unwrap();
        assert_eq!(json["usbMode"], "auto");
        assert_eq!(json["usbModeResolved"], "adb");
        assert_eq!(json["usbModeSetting"], serde_json::Value::Null);
        assert_eq!(json["usbModeAvailable"], true);
    }

    fn caps() -> DisplayCapsPacket {
        crate::protocol::client_sim::sample_display_caps()
    }

    fn showing(width: i32, height: i32, rotation: u16) -> crate::display_layout::ResolvedTarget {
        crate::display_layout::ResolvedTarget {
            capture_id: Some(r"\\.\DISPLAY4".to_string()),
            display: Some(crate::display_layout::DisplayLayout {
                id: r"\\.\DISPLAY4".to_string(),
                name: "Test".to_string(),
                active: true,
                primary: false,
                is_virtual: false,
                left: 347,
                top: -1080,
                width,
                height,
                refresh_hz: 60,
                rotation,
            }),
            source: "device",
            missing: None,
        }
    }

    fn sized(width: u32, height: u32) -> DeviceRecord {
        let mut device = record("Shaped");
        device.screen_width = Some(width);
        device.screen_height = Some(height);
        device
    }

    fn frame_of(device: &DeviceRecord, defaults: &HostSettings, source: (i32, i32)) -> (u16, u16) {
        let stream = effective_stream_on(device, defaults, Some(&showing(source.0, source.1, 0)));
        (stream.width, stream.height)
    }

    #[test]
    fn the_frame_has_the_sources_shape_and_the_device_size_is_only_a_box() {
        let defaults = HostSettings::default();
        let upscaling = HostSettings { allow_upscale: true, ..HostSettings::default() };
        // The reported case: a tablet whose panel is portrait by nature (1752x2800) showing a
        // landscape 1920x1080 display. The frame was 1752x2800; it is the display's shape.
        let tablet = sized(1752, 2800);
        let stream = effective_stream_on(&tablet, &defaults, Some(&showing(1920, 1080, 0)));
        assert_eq!((stream.width, stream.height, stream.size_source), (1920, 1080, "scaling"));
        assert_eq!((stream.view_width, stream.view_height), (2800, 1752));
        assert_eq!((stream.source_width, stream.source_height), (Some(1920), Some(1080)));
        assert_eq!(stream.shown.as_deref(), Some("1920x1080 -> 2800x1575 on the device (sent as 1920x1080), bars top and bottom"));
        assert_eq!(frame_of(&tablet, &upscaling, (1920, 1080)), (2800, 1574));
        // The same device reporting itself landscape gives the same frames.
        assert_eq!(frame_of(&sized(2800, 1752), &defaults, (1920, 1080)), (1920, 1080));
        assert_eq!(frame_of(&sized(2800, 1752), &upscaling, (1920, 1080)), (2800, 1574));
        // A device that is landscape by nature showing a display turned to portrait: the box
        // is turned with the source, never the frame squeezed into the other orientation.
        let rotated = effective_stream_on(&sized(2800, 1752), &defaults, Some(&showing(1080, 1920, 90)));
        assert_eq!((rotated.width, rotated.height), (1080, 1920));
        assert_eq!((rotated.view_width, rotated.view_height), (1752, 2800));
        assert_eq!(frame_of(&sized(2800, 1752), &upscaling, (1080, 1920)), (1574, 2800));
        // A larger source is scaled down into the box in its own shape.
        assert_eq!(frame_of(&tablet, &defaults, (3840, 2160)), (2800, 1574));
        assert_eq!(frame_of(&tablet, &defaults, (2560, 1440)), (2560, 1440));
        // Square-ish: a square source on the tablet, and a wide source on a square device.
        assert_eq!(frame_of(&tablet, &defaults, (1600, 1600)), (1600, 1600));
        assert_eq!(frame_of(&tablet, &upscaling, (1600, 1600)), (1752, 1752));
        assert_eq!(frame_of(&sized(1200, 1200), &defaults, (1920, 1080)), (1200, 674));
        // Stretch is the only mode that takes the device's shape.
        let stretch = HostSettings { scaling_mode: "stretch".into(), ..HostSettings::default() };
        assert_eq!(frame_of(&tablet, &stretch, (1920, 1080)), (2800, 1752));
        // Fill and 1:1 run as fit for now, and say so.
        let mut filled = sized(1752, 2800);
        filled.stream = StreamOverrides { scaling: Some("fill".into()), ..StreamOverrides::default() };
        let stream = effective_stream_on(&filled, &defaults, Some(&showing(1920, 1080, 0)));
        assert_eq!((stream.scaling.as_str(), stream.scaling_effective.as_str()), ("fill", "fit"));
        assert_eq!((stream.width, stream.height), (1920, 1080));
        assert!(stream.scaling_note.unwrap().contains("Fit is used"));
    }

    #[test]
    fn a_hand_set_size_or_display_mode_of_another_shape_is_called_out() {
        let defaults = HostSettings::default();
        // A stream size set by hand is used as it is, and a distorting one is named.
        let mut device = sized(1752, 2800);
        device.stream = StreamOverrides { width: Some(1752), height: Some(2800), ..StreamOverrides::default() };
        let stream = effective_stream_on(&device, &defaults, Some(&showing(1920, 1080, 0)));
        assert_eq!((stream.width, stream.height, stream.size_source), (1752, 2800, "stream"));
        assert!(stream.scaling_note.unwrap().contains("distorts the picture"));
        // A saved display mode of another shape no longer sets the frame; the note says why.
        let mut device = sized(1752, 2800);
        device.display_mode = Some(DisplayModeSetting { width: 2800, height: 1752, refresh_hz: 60 });
        let stream = effective_stream_on(&device, &defaults, Some(&showing(1920, 1080, 0)));
        assert_eq!((stream.width, stream.height), (1920, 1080));
        assert!(stream.scaling_note.unwrap().contains("would distort the picture"));
        // The same shape: nothing to say.
        device.display_mode = Some(DisplayModeSetting { width: 3840, height: 2160, refresh_hz: 60 });
        assert_eq!(effective_stream_on(&device, &defaults, Some(&showing(1920, 1080, 0))).scaling_note, None);
        // Without a known source the size named for the device is used as before.
        let unknown = effective_stream_on(&sized(1752, 2800), &defaults, None);
        assert_eq!((unknown.width, unknown.height, unknown.size_source), (1752, 2800, "device"));
    }

    #[test]
    fn the_stream_size_comes_from_the_override_then_the_display_mode_then_the_device() {
        let defaults = HostSettings::default();
        let mut device = record("Sized");
        assert_eq!(effective_stream(&device, &defaults).size_source, "default");
        assert_eq!(
            (effective_stream(&device, &defaults).width, effective_stream(&device, &defaults).height),
            DEFAULT_STREAM_SIZE
        );
        // What the device reports is the default.
        device.screen_width = Some(1920);
        device.screen_height = Some(1200);
        let stream = effective_stream(&device, &defaults);
        assert_eq!((stream.width, stream.height, stream.size_source), (1920, 1200, "device"));
        device.display_caps = Some(caps());
        let stream = effective_stream(&device, &defaults);
        assert_eq!((stream.width, stream.height, stream.size_source), (2560, 1600, "device"));
        // A display mode saved for the device wins over the report and caps the frame rate.
        device.display_mode = Some(DisplayModeSetting { width: 1280, height: 800, refresh_hz: 90 });
        let stream = effective_stream(&device, &defaults);
        assert_eq!((stream.width, stream.height, stream.size_source), (1280, 800, "displayMode"));
        assert_eq!(stream.refresh_cap_hz, 90);
        // A stream size and encoder set for the device win over both.
        device.stream = StreamOverrides {
            width: Some(1600),
            height: Some(1000),
            encoder: Some("software".into()),
            refresh_cap_hz: Some(60),
            ..StreamOverrides::default()
        };
        let stream = effective_stream(&device, &defaults);
        assert_eq!((stream.width, stream.height, stream.size_source), (1600, 1000, "stream"));
        assert_eq!(stream.encoder, "software");
        assert_eq!(stream.refresh_cap_hz, 60);
        assert_eq!(effective_stream(&record("Plain"), &defaults).encoder, "auto");
    }

    #[test]
    fn settings_beyond_what_the_device_reports_are_warned_about() {
        let defaults = HostSettings { codec: "H.264 High".into(), refresh_cap_hz: 60, ..HostSettings::default() };
        let mut device = record("Limits");
        device.display_caps = Some(caps());
        // The device's own mode at its current rate: nothing to warn about.
        assert!(stream_warnings(&caps(), &effective_stream(&device, &defaults)).is_empty());

        // Above the current refresh rate but within the maximum: one note, naming both.
        let fast = HostSettings { refresh_cap_hz: 120, codec: "H.265 HEVC".into(), ..defaults.clone() };
        let warnings = stream_warnings(&caps(), &effective_stream(&device, &fast));
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("60 Hz") && warnings[0].contains("120 Hz"));

        // Above the maximum refresh rate, and more than the H.264 decoder is rated for.
        // A default above the device's maximum is lowered to it for this device, and says so.
        let too_fast = HostSettings { refresh_cap_hz: 240, ..defaults.clone() };
        let stream = effective_stream(&device, &too_fast);
        assert_eq!((stream.requested_fps, stream.refresh_cap_hz, stream.fps_limited_by_device), (240, 120, true));
        assert_eq!((stream.device_max_hz, stream.device_max_source), (Some(120), Some("display")));
        assert!(!stream_warnings(&caps(), &stream).iter().any(|warning| warning.contains("this device reports")));
        // Automatic follows the device's maximum whatever the default says.
        device.stream = StreamOverrides { refresh_auto: Some(true), ..StreamOverrides::default() };
        let stream = effective_stream(&device, &defaults);
        assert_eq!((stream.refresh_cap_hz, stream.refresh_auto, stream.fps_limited_by_device), (120, true, false));
        // A maximum set manually is used as it is, with a plain note.
        device.stream = StreamOverrides { refresh_cap_hz: Some(240), manual_max_fps: Some(true), ..StreamOverrides::default() };
        let stream = effective_stream(&device, &defaults);
        assert_eq!((stream.refresh_cap_hz, stream.manual_max_fps, stream.fps_limited_by_device), (240, true, false));
        let warnings = stream_warnings(&caps(), &stream);
        assert!(warnings.iter().any(|warning| warning.contains("above the 120 Hz this device reports")), "{warnings:?}");
        // The same value without the manual switch is limited by the device.
        device.stream = StreamOverrides { refresh_cap_hz: Some(240), ..StreamOverrides::default() };
        assert_eq!(effective_stream(&device, &defaults).refresh_cap_hz, 120);
        // A decoder rated for less than the display at this size is the limit.
        let mut weak = device.clone();
        if let Some(caps) = weak.display_caps.as_mut() {
            for decoder in &mut caps.codecs {
                decoder.max_width = 2560;
                decoder.max_height = 1600;
                decoder.max_fps_at_max = 90;
            }
        }
        let stream = effective_stream(&weak, &defaults);
        assert_eq!((stream.refresh_cap_hz, stream.device_max_source), (90, Some("decoder")));
        // A device that reported nothing is not limited: up to 480 is kept.
        let mut silent = record("Silent");
        silent.stream = StreamOverrides { refresh_cap_hz: Some(480), ..StreamOverrides::default() }.cleaned();
        let stream = effective_stream(&silent, &defaults);
        assert_eq!((stream.refresh_cap_hz, stream.device_max_hz), (480, None));
        device.stream = StreamOverrides::default();

        // Larger than the screen and than the decoder takes.
        device.stream = StreamOverrides { width: Some(7680), height: Some(4320), ..StreamOverrides::default() };
        let warnings = stream_warnings(&caps(), &effective_stream(&device, &defaults));
        assert!(warnings.iter().any(|warning| warning.contains("largest display mode, 2560x1600")), "{warnings:?}");
        assert!(warnings.iter().any(|warning| warning.contains("decoder takes (4096x2304)")), "{warnings:?}");

        // A portrait size that fits the landscape maximum is not a problem.
        device.stream = StreamOverrides { width: Some(1600), height: Some(2560), ..StreamOverrides::default() };
        assert!(stream_warnings(&caps(), &effective_stream(&device, &defaults)).is_empty());

        // A codec the device lists no decoder for.
        device.stream = StreamOverrides { codec: Some("AV1".into()), ..StreamOverrides::default() };
        let warnings = stream_warnings(&caps(), &effective_stream(&device, &defaults));
        assert!(warnings.iter().any(|warning| warning.contains("no decoder for AV1")), "{warnings:?}");

        // The view carries the caps and the warnings.
        let view = view_of(&device, None, None, 0);
        assert_eq!(view.display_caps, Some(caps()));
        assert!(view.stream_warnings.iter().any(|warning| warning.contains("no decoder for AV1")));
    }

    #[test]
    fn two_devices_set_to_the_same_display_are_reported_to_both() {
        let mut first = record("Left");
        let mut second = record("Right");
        let third = record("Free");
        first.target_display_id = Some(r"\\.\DISPLAY2".into());
        second.target_display_id = Some(r"\\.\display2 ".into());
        let all = vec![first.clone(), second.clone(), third.clone()];
        assert_eq!(display_conflicts(&first, &all), vec!["Right".to_string()]);
        assert_eq!(display_conflicts(&second, &all), vec!["Left".to_string()]);
        // A device on the session's display clashes with nobody.
        assert!(display_conflicts(&third, &all).is_empty());
        second.target_display_id = Some(r"\\.\DISPLAY3".into());
        assert!(display_conflicts(&first, &[first.clone(), second]).is_empty());
    }

    #[test]
    fn the_view_shows_a_devices_effective_input_settings() {
        let mut device = record("Pen tablet");
        device.input = InputOverrides {
            pen: Some(true),
            palm_linger_ms: Some(900),
            ..InputOverrides::default()
        };
        device.sync_mode = SyncMode::Separate;
        let view = view_of(&device, None, None, 0);
        // The override wins for this device; what it does not set follows the defaults.
        assert!(view.input_settings.pen);
        assert_eq!(view.input_settings.palm_linger_ms, 900);
        assert_eq!(view.input_settings.keyboard, input_config::defaults().keyboard);
        assert_eq!(view.input_overrides.pen, Some(true));
        assert_eq!(view.input_overrides.keyboard, None);
        assert_eq!(view.sync_mode, SyncMode::Separate);
        assert_eq!(view.input_permissions.pen, view.input_settings.allows_pen());
        // Another device with no overrides is not affected.
        let other = view_of(&record("Other"), None, None, 0);
        assert_eq!(other.input_settings, input_config::defaults());
    }

    #[test]
    fn a_detected_tablet_is_listed_as_a_discovered_entry() {
        let usb = usb_discovery::build_views(
            &[usb_discovery::Attached {
                device: adb_bridge::AdbDevice {
                    serial: "SERIAL-FOUND".into(),
                    state: "device".into(),
                    model: Some("SM X906B".into()),
                    product: None,
                    device: None,
                },
                installed: Some(true),
                probe: None,
            }],
            |_| None,
            |_| Some(1500),
        )
        .remove(0);
        let view = discovered_view(&usb, None, 0);
        assert!(view.discovered);
        assert_eq!(view.id, "usb:SERIAL-FOUND");
        assert_eq!(view.name, "SM X906B");
        assert_eq!(view.transport, "usb");
        assert_eq!(view.state, LinkState::Offline);
        assert_eq!(view.adb_serial.as_deref(), Some("SERIAL-FOUND"));
        assert_eq!(view.port, 1500);
        assert_eq!(view.route, Some(Route::Usb));
        assert_eq!(view.usb.as_ref().map(|usb| usb.status), Some("ready"));
        // The legacy keys are all there, so older list code can render the row.
        let json = serde_json::to_value(&view).unwrap();
        for key in ["id", "name", "transport", "status", "lastSeen", "inputPermissions"] {
            assert!(json.get(key).is_some(), "missing {key}");
        }
        assert_eq!(json["usb"]["serial"], "SERIAL-FOUND");
        assert_eq!(json["usb"]["adbState"], "device");
    }

    #[test]
    fn a_detected_tablet_is_saved_once_with_what_the_user_chose() {
        let first = adopt_usb_device(
            " SERIAL-ADOPT ",
            UsbConnectOptions {
                device_port: Some(1500),
                ..UsbConnectOptions::default()
            },
        )
        .unwrap();
        assert_eq!(first.adb_serial.as_deref(), Some("SERIAL-ADOPT"));
        assert_eq!(first.transport, "usb");
        assert_eq!(first.port, 1500);
        assert_eq!(first.name, "Tablet (USB SERIAL-ADOPT)");
        // A placeholder: the tablet's own name replaces it when it connects.
        assert!(first.name_is_default);
        assert!(first.auto_connect);
        assert_eq!(first.usb_mode, None);
        assert_eq!(usb_match("SERIAL-ADOPT").unwrap().device_id, first.id);
        assert!(!usb_match("SERIAL-ADOPT").unwrap().connected);

        // A second click updates the same device instead of adding another.
        let again = adopt_usb_device(
            "SERIAL-ADOPT",
            UsbConnectOptions {
                name: Some("Drawing".into()),
                usb_mode: Some("accessory".into()),
                auto_connect: Some(false),
                ..UsbConnectOptions::default()
            },
        )
        .unwrap();
        assert_eq!(again.id, first.id);
        assert_eq!(again.name, "Drawing");
        assert_eq!(again.port, 1500);
        assert_eq!(again.usb_mode.as_deref(), Some("accessory"));
        assert!(!again.auto_connect);
        assert!(adopt_usb_device("  ", UsbConnectOptions::default()).is_err());
        assert!(adopt_usb_device(
            "SERIAL-ADOPT",
            UsbConnectOptions { usb_mode: Some("smoke signals".into()), ..UsbConnectOptions::default() }
        )
        .is_err());

        // Accessory mode for a device that is not on the bus: connecting says what is missing.
        let error = connect_device(&first.id).unwrap_err();
        assert!(error.contains("Direct USB accessory cannot be used"), "{error}");
        let shown = view(&first.id).unwrap();
        assert_eq!(shown.state, LinkState::Error);
        assert_eq!(shown.state_reason_code.as_deref(), Some("unreachable"));
        assert!(!shown.usb_mode_available);
        assert!(!shown.usb_mode_note.is_empty());
        assert!(shown.usb_forward.is_none());

        // The mode and the route can be changed afterwards.
        let changed = set_usb_options(&first.id, Some("default".into()), Some("wifi".into())).unwrap();
        assert_eq!(changed.usb_mode, None);
        assert_eq!(changed.preferred_route, "wifi");
        assert!(set_usb_options(&first.id, None, Some("teleport".into())).is_err());
        assert!(forget_device(&first.id).unwrap());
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
