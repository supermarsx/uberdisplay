#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod diagnostics;
mod diagnostics_report;
mod display_probe;
mod driver_manager;
mod driver_ipc;
mod linux_vdd;
mod service_manager;
use uberdisplay_pc::errors::CommandError;
use uberdisplay_pc::driver_errors::{self, Target};
use uberdisplay_pc::elevation;
use uberdisplay_pc::{device_store, devices, net_discovery, pairing, profile_sync, usb_discovery};
mod driver_probe;
mod macro_commands;
mod host_log;
mod transport_probe;
mod settings_registry;

// Modules shared with the other binaries live in the library crate.
use uberdisplay_pc::{
    adb_bridge, app_state, codec, event_log, host_transport, input_config, session, session_state,
    stream_loop, vdd_protocol,
};

#[tauri::command]
fn app_status(app_handle: tauri::AppHandle) -> app_state::AppStatus {
    let mut status = app_state::AppStatus::default();
    status.driver = driver_probe::probe_driver_status();
    status.transport = transport_probe::probe_transport_status();
    status.devices = legacy_devices();
    status.settings = settings_registry::load_settings(&app_handle);
    status.session = app_state::SessionOverview {
        lifecycle: session_state::lifecycle_snapshot(),
    };
    status
}

#[tauri::command]
fn platform_name() -> String {
    std::env::consts::OS.to_string()
}

/// The device list in the shape `app_status` has always carried: saved devices only.
fn legacy_devices() -> Vec<app_state::PairedDevice> {
    devices::saved_views()
        .into_iter()
        .map(|device| app_state::PairedDevice {
            id: device.id,
            name: device.name,
            transport: device.transport,
            status: device.status,
            last_seen: device.last_seen,
            input_permissions: device.input_permissions,
        })
        .collect()
}

/// Every known device with its saved settings and live state, followed by the tablets that
/// are attached over USB but not saved yet (`discovered: true`, id `usb:<serial>`).
#[tauri::command]
fn list_devices() -> Vec<devices::DeviceView> {
    devices::list_views()
}

/// What USB detection sees right now: whether adb can be used, every attached Android device
/// (saved or not) with its state, the host's USB settings and the USB modes. Answers from the
/// last background look; it never waits for adb.
#[tauri::command]
fn list_usb_devices() -> usb_discovery::UsbStatus {
    usb_discovery::status()
}

/// Asks USB detection to look now instead of at its next tick, and answers like
/// `list_usb_devices` (with what is known so far; the fresh look arrives as `devices-changed`).
#[tauri::command]
fn refresh_usb_devices() -> usb_discovery::UsbStatus {
    usb_discovery::refresh_now();
    usb_discovery::status()
}

/// Opens the UberDisplay app on an attached device, as tapping its icon does. Runs only when
/// the user asks for it.
#[tauri::command(async)]
fn open_device_app(app_handle: tauri::AppHandle, serial: String) -> Result<usb_discovery::UsbStatus, String> {
    let serial = serial.trim().to_string();
    if serial.is_empty() || serial.len() > 128 || serial.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("That is not a USB serial.".to_string());
    }
    let adb = adb_bridge::find_adb()?;
    let result = adb_bridge::launch_app(&adb, &serial, adb_bridge::APP_PACKAGE);
    match &result {
        Ok(()) => event_log::info(None, "usb.appOpened", format!("Asked {serial} to open the app.")),
        Err(reason) => event_log::warning(None, "usb.appOpenFailed", format!("Opening the app on {serial} failed: {reason}")),
    }
    let _ = host_log::append_log(&app_handle, format!("Open the app on {serial}: {}", if result.is_ok() { "asked" } else { "failed" }));
    result?;
    usb_discovery::refresh_now();
    Ok(usb_discovery::status())
}

/// What `available_devices` answers.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AvailableDevices {
    /// Detected devices that are not saved yet (the `discovered: true` rows of `list_devices`).
    devices: Vec<devices::DeviceView>,
    usb: usb_discovery::UsbStatus,
    /// Network discovery: its state and settings, and under `devices` every device found on
    /// the network (the ones that are not saved are offered; saved ones carry `savedId`).
    network: net_discovery::NetworkStatus,
}

/// The devices that are detected but not added yet, with where they were looked for. Tablets
/// on USB come from USB detection; devices on the network from network discovery, which only
/// runs while its setting is on. The host never scans address ranges.
#[tauri::command]
fn available_devices() -> AvailableDevices {
    AvailableDevices {
        devices: devices::list_views()
            .into_iter()
            .filter(|device| device.discovered)
            .collect(),
        usb: usb_discovery::status(),
        network: net_discovery::status(),
    }
}

#[tauri::command]
fn get_network_settings() -> net_discovery::NetworkSettings {
    net_discovery::settings()
}

/// Switches network discovery on or off (off: no multicast traffic at all) and sets whether
/// saved devices are connected when they are found.
#[tauri::command]
fn set_network_settings(
    app_handle: tauri::AppHandle,
    settings: net_discovery::NetworkSettings,
) -> Result<net_discovery::NetworkSettings, String> {
    let saved = net_discovery::set_settings(settings)?;
    let on_off = |enabled: bool| if enabled { "on" } else { "off" };
    let _ = host_log::append_log(
        &app_handle,
        format!("Network discovery {}, connect saved devices when found {}", on_off(saved.enabled), on_off(saved.auto_connect_saved)),
    );
    Ok(saved)
}

/// Saves a device found on the network (`id`: `net:<device id>`), and with `connect` dials it
/// and waits for the first attempt. The device stays saved when the dial fails.
#[tauri::command(async)]
fn add_network_device(
    app_handle: tauri::AppHandle,
    id: String,
    connect: Option<bool>,
    auto_connect: Option<bool>,
) -> Result<Vec<devices::DeviceView>, String> {
    let record = net_discovery::add_device(&id, auto_connect)?;
    let _ = host_log::append_log(&app_handle, format!("Added {} from the network list", record.name));
    if connect.unwrap_or(false) {
        devices::connect_device(&record.id)?;
    }
    Ok(devices::list_views())
}

/// Opens the pairing listener for the "Pair a device" dialog and returns the code to show.
#[tauri::command]
fn pairing_start() -> Result<pairing::PairingStatus, String> {
    pairing::start()
}

/// The state of the pairing dialog's session. The dialog asks every second; a dialog that
/// stops asking has its listener closed.
#[tauri::command]
fn pairing_status() -> Option<pairing::PairingStatus> {
    pairing::status()
}

/// The dialog closed: the pairing listener is closed.
#[tauri::command]
fn pairing_stop() {
    pairing::stop();
}

/// The device ids (32 hexadecimal digits) of the devices this host is paired with.
#[tauri::command]
fn paired_device_ids() -> Vec<String> {
    pairing::paired_device_ids()
}

/// Saves a detected tablet without connecting it. `options` may carry a name, the tablet
/// port, a USB mode and whether it connects by itself from now on.
#[tauri::command]
fn add_usb_device(
    app_handle: tauri::AppHandle,
    serial: String,
    options: Option<devices::UsbConnectOptions>,
) -> Result<Vec<devices::DeviceView>, String> {
    let added = devices::adopt_usb_device(&serial, options.unwrap_or_default())?;
    let _ = host_log::append_log(&app_handle, format!("Added USB device {} ({serial})", added.name));
    Ok(devices::list_views())
}

/// One click on a detected tablet: saves it and connects it over the cable. Waits for the
/// first attempt and fails with the reason when the tablet does not answer; the device stays
/// saved either way.
#[tauri::command(async)]
fn connect_usb_device(
    app_handle: tauri::AppHandle,
    serial: String,
    options: Option<devices::UsbConnectOptions>,
) -> Result<Vec<devices::DeviceView>, String> {
    let _ = host_log::append_log(&app_handle, format!("Connecting USB device {serial}"));
    devices::connect_usb_device(&serial, options.unwrap_or_default())?;
    Ok(devices::list_views())
}

/// Sets the tablet port of an attached device that is not saved yet: the port its "is the app
/// listening" check looks at and a first connect goes to. `null` goes back to 1445.
#[tauri::command]
fn set_usb_device_port(serial: String, port: Option<u16>) -> usb_discovery::UsbStatus {
    usb_discovery::set_port_override(&serial, port);
    usb_discovery::refresh_now();
    usb_discovery::status()
}

/// Sets a device's USB mode (`adb`, `accessory`, or `default` for the host default) and its
/// preferred route (`auto`, `usb`, `wifi`). Arguments left out keep their saved value.
#[tauri::command]
fn set_device_usb_options(
    device_id: String,
    usb_mode: Option<String>,
    preferred_route: Option<String>,
) -> Result<Vec<devices::DeviceView>, String> {
    devices::set_usb_options(&device_id, usb_mode, preferred_route)?;
    Ok(devices::list_views())
}

/// The stream settings the next session runs with: the active device's own settings over the
/// host settings, which are the defaults for every device.
fn session_settings(app_handle: &tauri::AppHandle) -> app_state::HostSettings {
    devices::effective_stream_settings(
        host_transport::active_device().as_deref(),
        &settings_registry::load_settings(app_handle),
    )
}

/// Sets a device's own stream settings: `{ codec, quality, refreshCapHz, keyframeInterval }`,
/// each a value or `null` to follow the host settings. They apply the next time a session is
/// configured and started for that device.
#[tauri::command]
fn set_device_stream_overrides(
    app_handle: tauri::AppHandle,
    device_id: String,
    overrides: device_store::StreamOverrides,
) -> Result<Vec<devices::DeviceView>, String> {
    if let Some(encoder) = overrides.encoder.as_deref().map(str::trim).filter(|name| !name.is_empty()) {
        if !device_store::ENCODER_CHOICES.contains(&encoder.to_ascii_lowercase().as_str()) {
            return Err(format!("Unknown encoder \"{encoder}\". Use auto, hardware or software."));
        }
    }
    if overrides.width.is_some() != overrides.height.is_some() {
        return Err("Set both the width and the height of the stream, or neither.".to_string());
    }
    if let Some(name) = overrides.codec.as_deref().filter(|name| !app_state::is_automatic_codec(name)) {
        let codec_id =
            codec::codec_id_from_name(name).ok_or_else(|| "Unsupported codec".to_string())?;
        if codec::codec_mask(codec_id) & codec::host_codec_mask() == 0 {
            return Err("Codec not available on this host".to_string());
        }
    }
    let device = devices::set_stream_overrides(&device_id, overrides)?;
    let _ = host_log::append_log(
        &app_handle,
        if device.stream.is_empty() {
            format!("{} follows the default stream settings", device.name)
        } else {
            format!("Updated stream settings for {}", device.name)
        },
    );
    Ok(devices::list_views())
}

/// The Driver view's "USB driver" section: the filter driver and the accessory WinUSB driver,
/// every attached Android device with its USB mode, the driver's settings when it answers,
/// and the USB tethering adapters. Read-only.
#[tauri::command(async)]
fn usb_driver_status() -> uberdisplay_pc::usb_cable::UsbDriverStatus {
    uberdisplay_pc::usb_cable::driver_status()
}

/// Saves the USB filter driver's settings. Fails with the reason when the driver is not
/// installed or does not answer.
#[tauri::command(async)]
fn set_usb_driver_config(
    app_handle: tauri::AppHandle,
    config: uberdisplay_pc::usb_cable::DriverConfigView,
) -> Result<uberdisplay_pc::usb_cable::DriverConfigView, String> {
    let saved = uberdisplay_pc::usb_cable::set_driver_config(&config)?;
    let _ = host_log::append_log(&app_handle, "Changed the USB filter driver settings");
    Ok(saved)
}

/// Changes the USB mode of one attached device, on an explicit click only: into accessory
/// mode (`accessory: true`) or back to normal mode (needs the filter driver).
#[tauri::command(async)]
fn usb_driver_switch(app_handle: tauri::AppHandle, serial: String, accessory: bool) -> Result<(), String> {
    let serial = serial.trim().to_string();
    if serial.is_empty() || serial.len() > 128 || serial.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("That is not a USB serial.".to_string());
    }
    let result = if accessory {
        uberdisplay_pc::usb_cable::switch_to_accessory(&serial)
    } else {
        uberdisplay_pc::usb_cable::return_to_normal(&serial)
    };
    let _ = host_log::append_log(
        &app_handle,
        format!(
            "USB mode of {serial} to {}: {}",
            if accessory { "accessory" } else { "normal" },
            if result.is_ok() { "done" } else { "failed" }
        ),
    );
    usb_discovery::refresh_now();
    result
}

#[tauri::command]
fn get_usb_settings() -> usb_discovery::UsbSettings {
    usb_discovery::settings()
}

#[tauri::command]
fn set_usb_settings(
    app_handle: tauri::AppHandle,
    settings: usb_discovery::UsbSettings,
) -> Result<usb_discovery::UsbSettings, String> {
    let saved = usb_discovery::set_settings(settings)?;
    let on_off = |enabled: bool| if enabled { "on" } else { "off" };
    let _ = host_log::append_log(
        &app_handle,
        format!(
            "USB settings: connect on plug-in {}, unknown devices {}, default mode {}",
            on_off(saved.auto_connect),
            on_off(saved.auto_connect_new),
            saved.default_mode.as_str()
        ),
    );
    Ok(saved)
}

/// What the older pairing form sends: a name, a transport and permissions. Newer callers may
/// add how to reach the device.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeviceEdit {
    #[serde(default)]
    id: String,
    name: String,
    #[serde(default)]
    transport: Option<String>,
    #[serde(default)]
    input_permissions: Option<app_state::InputPermissions>,
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    port: Option<u16>,
    #[serde(default)]
    adb_serial: Option<String>,
}

/// Older name of `add_device` plus the edit commands: adds the device, or updates the one
/// with that id.
#[tauri::command]
fn upsert_device(
    app_handle: tauri::AppHandle,
    device: DeviceEdit,
) -> Result<Vec<devices::DeviceView>, String> {
    match device_store::get(&device.id) {
        Some(current) => {
            if current.name != device.name.trim() {
                devices::rename_device(&device.id, &device.name)?;
            }
            devices::set_endpoint(
                &device.id,
                device.transport,
                device.address,
                device.port,
                device.adb_serial,
            )?;
            if let Some(permissions) = device.input_permissions {
                devices::set_input_permissions(&device.id, permissions)?;
            }
        }
        None => {
            let added = devices::add_device(devices::NewDevice {
                name: Some(device.name),
                transport: device.transport,
                address: device.address,
                port: device.port,
                adb_serial: device.adb_serial,
                input_permissions: device.input_permissions,
                ..devices::NewDevice::default()
            })?;
            let _ = host_log::append_log(&app_handle, format!("Added device {}", added.name));
        }
    }
    Ok(devices::list_views())
}

/// Adds a device to the registry. A device already known by its address and port, or by its
/// adb serial, is updated instead of being added twice.
#[tauri::command]
fn add_device(
    app_handle: tauri::AppHandle,
    device: devices::NewDevice,
) -> Result<Vec<devices::DeviceView>, String> {
    let added = devices::add_device(device)?;
    let _ = host_log::append_log(&app_handle, format!("Added device {}", added.name));
    Ok(devices::list_views())
}

/// Gives a device a friendly name. The saved name may differ from the requested one: it is
/// trimmed, capped at 48 characters and made unique.
#[tauri::command]
fn rename_device(
    app_handle: tauri::AppHandle,
    device_id: String,
    name: String,
) -> Result<Vec<devices::DeviceView>, String> {
    let renamed = devices::rename_device(&device_id, &name)?;
    let _ = host_log::append_log(&app_handle, format!("Renamed device to {}", renamed.name));
    Ok(devices::list_views())
}

/// Disconnects a device and removes it from the registry.
#[tauri::command]
fn forget_device(
    app_handle: tauri::AppHandle,
    device_id: String,
) -> Result<Vec<devices::DeviceView>, String> {
    let name = device_store::get(&device_id).map(|device| device.name);
    if devices::forget_device(&device_id)? {
        let label = name.unwrap_or_else(|| device_id.clone());
        let _ = host_log::append_log(&app_handle, format!("Removed device {label}"));
    }
    Ok(devices::list_views())
}

/// Deletes the pair key of a saved device and keeps the device and its settings. It connects
/// with a key again only after it is paired again.
#[tauri::command]
fn remove_device_pairing(app_handle: tauri::AppHandle, device_id: String) -> Result<Vec<devices::DeviceView>, CommandError> {
    let had = devices::remove_pairing(&device_id)?;
    let _ = host_log::append_log(&app_handle, if had { "Removed a device's pairing" } else { "A device had no pairing to remove" });
    event_log::info(Some(&device_id), "device.pairing.removed", if had { "The pair key was deleted." } else { "There was no pair key to delete." });
    Ok(devices::list_views())
}

/// Older name of `forget_device`.
#[tauri::command]
fn remove_device(
    app_handle: tauri::AppHandle,
    device_id: String,
) -> Result<Vec<devices::DeviceView>, String> {
    forget_device(app_handle, device_id)
}

/// Dials a device from its saved address or adb serial and waits for the first attempt. Other
/// devices stay connected. Fails with the reason when the device cannot be reached; a device
/// set to auto-connect is then left waiting and dialed again in the background.
#[tauri::command(async)]
fn connect_device(device_id: String) -> Result<Vec<devices::DeviceView>, String> {
    devices::connect_device(&device_id)?;
    Ok(devices::list_views())
}

/// Disconnects one device and stops trying to reach it. Its keys, touches and pen are
/// released; other devices are unaffected.
#[tauri::command(async)]
fn disconnect_device(device_id: String) -> Result<Vec<devices::DeviceView>, String> {
    devices::disconnect_device(&device_id)?;
    Ok(devices::list_views())
}

/// Starts connecting every saved device that is not connected. Returns at once; progress
/// arrives as `devices-changed` events.
#[tauri::command]
fn connect_all_devices() -> Vec<devices::DeviceView> {
    devices::connect_all();
    devices::list_views()
}

/// Connect this device when the host starts and keep reconnecting when its link drops.
#[tauri::command]
fn set_device_auto_connect(
    device_id: String,
    auto_connect: bool,
) -> Result<Vec<devices::DeviceView>, String> {
    devices::set_auto_connect(&device_id, auto_connect)?;
    Ok(devices::list_views())
}

/// Sets the display this device's touch and pen map onto: a display id from `list_displays`,
/// or `null` to follow the session's display target.
#[tauri::command]
fn set_device_target_display(
    device_id: String,
    display_id: Option<String>,
) -> Result<Vec<devices::DeviceView>, String> {
    devices::set_target_display(&device_id, display_id)?;
    Ok(devices::list_views())
}

/// Switches profile sync with this device on or off.
#[tauri::command]
fn set_device_sync_enabled(
    device_id: String,
    enabled: bool,
) -> Result<Vec<devices::DeviceView>, String> {
    devices::set_sync_enabled(&device_id, enabled)?;
    Ok(devices::list_views())
}

/// Changes how a device is reached. Arguments left out keep their saved value. A connected
/// device keeps its current link until it is reconnected.
#[tauri::command]
fn set_device_endpoint(
    device_id: String,
    transport: Option<String>,
    address: Option<String>,
    port: Option<u16>,
    adb_serial: Option<String>,
) -> Result<Vec<devices::DeviceView>, String> {
    devices::set_endpoint(&device_id, transport, address, port, adb_serial)?;
    Ok(devices::list_views())
}

/// Chooses the device the display stream and the single-session commands act on. A stream
/// running to another device is stopped.
#[tauri::command]
fn set_active_device(device_id: Option<String>) -> Result<Vec<devices::DeviceView>, String> {
    if let Some(id) = &device_id {
        if device_store::get(id).is_none() {
            return Err(format!("Unknown device {id}"));
        }
    }
    host_transport::set_active_device(device_id.as_deref());
    Ok(devices::list_views())
}

/// Runs a profile sync with a connected device now: the device is asked for its profile and
/// the newer side wins. The outcome shows in the device's `profile` once the exchange is done.
#[tauri::command]
fn sync_profile_now(device_id: String) -> Result<Vec<devices::DeviceView>, String> {
    devices::sync_profile_now(&device_id)?;
    Ok(devices::list_views())
}

/// The profile the host stores, without its contents; `null` when none has been synced yet.
#[tauri::command]
fn profile_status() -> Option<profile_sync::ProfileSummary> {
    profile_sync::summary()
}

/// Makes a connected device the active one and sends it a video session configuration, using
/// the codecs the device itself advertised. `start_session` then streams to it.
#[tauri::command(async)]
fn configure_device_session(
    app_handle: tauri::AppHandle,
    device_id: String,
    width: i32,
    height: i32,
    host_width: i32,
    host_height: i32,
    encoder_id: i32,
) -> Result<app_state::CodecSelection, String> {
    if !host_transport::is_device_connected(&device_id) {
        return Err("The device is not connected.".to_string());
    }
    // A device that sent no capabilities is an old client; those decode H.264.
    let client_codec_mask = host_transport::device_codec_mask(&device_id).unwrap_or(1);
    host_transport::set_active_device(Some(&device_id));
    configure_connected_session(
        &app_handle,
        String::new(),
        0,
        width,
        height,
        host_width,
        host_height,
        encoder_id,
        client_codec_mask,
    )
}

/// Emits `devices-changed` with the fresh device list whenever anything about a device
/// changes, and writes connection changes to the host log.
fn start_device_events(app_handle: tauri::AppHandle) {
    use std::collections::HashMap;
    use std::sync::{mpsc, Arc, Mutex};
    use tauri::Manager;

    let (tx, rx) = mpsc::channel::<()>();
    let tx = Mutex::new(tx);
    host_transport::set_change_listener(Some(Arc::new(move || {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(());
        }
    })));
    // Guarded: a panic here is recorded and the thread is started again, so the device list
    // in the window does not silently stop following the devices.
    let started = uberdisplay_pc::panic_guard::spawn("device-events", 3, move || {
        let mut logged: HashMap<String, (String, Option<String>)> = HashMap::new();
        // adb serial -> what USB detection last said about it.
        let mut cables: HashMap<String, &'static str> = HashMap::new();
        while rx.recv().is_ok() {
            // Changes come in bursts (a connect touches several things); send one event.
            std::thread::sleep(std::time::Duration::from_millis(60));
            while rx.try_recv().is_ok() {}
            let list = devices::list_views();
            for usb in list.iter().filter_map(|device| device.usb.as_ref()) {
                if cables.insert(usb.serial.clone(), usb.status) != Some(usb.status) {
                    let label = usb
                        .device_name
                        .as_deref()
                        .or(usb.model.as_deref())
                        .unwrap_or("Android device");
                    let line = match &usb.message {
                        Some(message) => format!("USB: {label} ({}) {}: {message}", usb.serial, usb.status),
                        None => format!("USB: {label} ({}) {}", usb.serial, usb.status),
                    };
                    let _ = host_log::append_log(&app_handle, line);
                }
            }
            cables.retain(|serial, _| {
                let attached = list
                    .iter()
                    .any(|device| device.usb.as_ref().is_some_and(|usb| &usb.serial == serial));
                if !attached {
                    let _ = host_log::append_log(&app_handle, format!("USB: {serial} unplugged"));
                }
                attached
            });
            for device in list.iter().filter(|device| !device.discovered) {
                let now = (device.status.clone(), device.state_reason.clone());
                let before = logged.insert(device.id.clone(), now.clone());
                let was_offline = before.is_none() && device.status == "Offline";
                if before.as_ref() != Some(&now) && !was_offline {
                    let line = match &now.1 {
                        Some(reason) => format!("{}: {} ({reason})", device.name, now.0),
                        None => format!("{}: {}", device.name, now.0),
                    };
                    let _ = host_log::append_log(&app_handle, line);
                }
            }
            logged.retain(|id, _| list.iter().any(|device| &device.id == id));
            let _ = app_handle.emit_all("devices-changed", list);
        }
    });
    if let Err(err) = started {
        event_log::error(None, "host.worker.failed", format!("The device list could not start following the devices: {err}"));
    }
}

#[tauri::command]
fn update_settings(
    app_handle: tauri::AppHandle,
    settings: app_state::HostSettings,
) -> Result<app_state::HostSettings, String> {
    // "Automatic" leaves the choice to the negotiation: the best codec both sides support.
    if !app_state::is_automatic_codec(&settings.codec) {
        let codec_id =
            codec::codec_id_from_name(&settings.codec).ok_or_else(|| "Unsupported codec".to_string())?;
        let host_mask = codec::host_codec_mask();
        if codec::codec_mask(codec_id) & host_mask == 0 {
            return Err("Codec not available on this host".to_string());
        }
    }
    settings_registry::save_settings(&app_handle, &settings)?;
    devices::set_host_stream_defaults(settings.clone());
    let _ = host_log::append_log(&app_handle, "Updated host settings");
    Ok(settings)
}

#[tauri::command]
fn reset_settings(app_handle: tauri::AppHandle) -> Result<app_state::HostSettings, String> {
    let settings = app_state::HostSettings::default();
    settings_registry::save_settings(&app_handle, &settings)?;
    devices::set_host_stream_defaults(settings.clone());
    let _ = host_log::append_log(&app_handle, "Reset host settings to defaults");
    Ok(settings)
}

#[tauri::command]
fn negotiate_codec(
    app_handle: tauri::AppHandle,
    client_mask: u32,
) -> Result<app_state::CodecSelection, String> {
    let settings = settings_registry::load_settings(&app_handle);
    let preferred = codec::codec_id_from_name(&settings.codec);
    let host_mask = codec::host_codec_mask();
    let selected = codec::select_codec(host_mask, client_mask, preferred)
        .ok_or_else(|| "No compatible codec found".to_string())?;

    let selection = app_state::CodecSelection {
        codec_id: selected as u8,
        codec_name: codec::codec_name(selected).to_string(),
        host_mask,
        client_mask,
    };
    let _ = host_log::append_log(
        &app_handle,
        format!("Negotiated codec {}", selection.codec_name),
    );
    Ok(selection)
}

#[tauri::command]
fn list_logs(app_handle: tauri::AppHandle) -> Vec<host_log::HostLogEntry> {
    host_log::load_logs(&app_handle)
}

#[tauri::command]
fn list_displays() -> Vec<app_state::DisplayInfo> {
    display_probe::list_displays()
}

#[tauri::command]
fn list_virtual_displays() -> Vec<app_state::DisplayInfo> {
    display_probe::list_displays()
        .into_iter()
        .filter(|display| display.is_virtual)
        .collect()
}

#[tauri::command]
fn virtual_display_count() -> u32 {
    #[cfg(windows)]
    {
        return display_probe::list_displays()
            .into_iter()
            .filter(|display| display.is_virtual)
            .count() as u32;
    }
    #[cfg(target_os = "linux")]
    {
        return linux_vdd::current_count();
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        0
    }
}

/// What went wrong reaching the driver's own pipe, explained, and written to the host log.
fn driver_pipe_failure(app_handle: &tauri::AppHandle, what: &str, consequence: &str, text: String) -> CommandError {
    let _ = host_log::append_log(app_handle, format!("{what} failed: {text}"));
    let error = driver_errors::explain_text(Target::DriverPipe, &text, consequence);
    event_log::warning(None, "driver.pipe.failed", format!("{what}: {} [{}]", error.message, error.detail.as_deref().unwrap_or("")));
    error
}

/// The same for the driver service's pipe.
fn driver_service_failure(app_handle: &tauri::AppHandle, what: &str, consequence: &str, text: String) -> CommandError {
    let _ = host_log::append_log(app_handle, format!("{what} failed: {text}"));
    let error = driver_errors::explain_text(Target::ServicePipe, &text, consequence);
    event_log::warning(None, "driver.service.failed", format!("{what}: {} [{}]", error.message, error.detail.as_deref().unwrap_or("")));
    error
}

/// Whether the driver and its helper service can be used now, asked from Windows without
/// changing anything. The views show it and gate their buttons on it.
#[tauri::command(async)]
fn driver_readiness() -> uberdisplay_pc::driver_state::DriverReadiness {
    uberdisplay_pc::driver_state::current()
}

/// Whether the app has administrator rights and whether this account can be given them.
#[tauri::command]
fn elevation_status() -> elevation::ElevationStatus {
    elevation::status()
}

/// "Start with administrator rights": the app starts itself again with them at launch (one
/// Windows prompt per start). Off unless the owner turns it on.
#[tauri::command]
fn set_start_elevated(enabled: bool) -> Result<elevation::ElevationStatus, CommandError> {
    let status = elevation::set_start_elevated(enabled)?;
    event_log::info(None, "elevation.start.setting", format!("Start with administrator rights: {}", if enabled { "on" } else { "off" }));
    Ok(status)
}

/// Starts the app again with administrator rights after the Windows prompt, then closes this
/// copy. A declined prompt changes nothing.
#[tauri::command(async)]
fn restart_as_administrator(app_handle: tauri::AppHandle) -> Result<(), CommandError> {
    elevation::restart_elevated()?;
    event_log::info(None, "elevation.restart", "Restarting with administrator rights");
    app_handle.exit(0);
    Ok(())
}

#[tauri::command(async)]
fn virtual_driver_status(app_handle: tauri::AppHandle) -> Result<crate::vdd_protocol::DriverManagerStatus, CommandError> {
    driver_manager::status()
        .map_err(|err| driver_service_failure(&app_handle, "Driver manager status", "so the driver's state cannot be read", err))
}

/// Installs, removes, turns on or turns off the virtual display driver. The driver service
/// does it when it is running; when it is not, the same step runs with administrator
/// permission after the Windows prompt.
#[tauri::command(async)]
fn virtual_driver_action(app_handle: tauri::AppHandle, action: String) -> Result<(), CommandError> {
    let (task, consequence) = match action.as_str() {
        "install" => (Some(elevation::Task::DriverInstall), "so the virtual display driver was not installed"),
        "uninstall" => (Some(elevation::Task::DriverUninstall), "so the virtual display driver was not removed"),
        "enable" => (Some(elevation::Task::DriverEnable), "so the virtual display driver was not turned on"),
        "disable" => (Some(elevation::Task::DriverDisable), "so the virtual display driver was not turned off"),
        "toggle" => (None, "so the virtual display driver was not changed"),
        other => {
            return Err(CommandError::new(uberdisplay_pc::errors::codes::INVALID_VALUE, format!("\"{other}\" is not a driver action."))
                .with_hint("This is a fault in the app. Copy the details and report it."))
        }
    };
    match driver_manager::action(&action) {
        Ok(()) => {}
        Err(text) => {
            let error = driver_service_failure(&app_handle, "Driver manager action", consequence, text);
            match task {
                // The service is not there to do it: do the same step with administrator permission.
                Some(task) if error.code == driver_errors::codes::SERVICE_NOT_RUNNING => elevation::run(task)?,
                _ => return Err(error),
            }
        }
    }
    let _ = host_log::append_log(&app_handle, format!("Driver manager action: {action}"));
    Ok(())
}

#[tauri::command(async)]
fn set_virtual_display_count(app_handle: tauri::AppHandle, count: u32) -> Result<(), CommandError> {
    if count > MAX_VIRTUAL_DISPLAYS {
        return Err(driver_errors::limit_reached(MAX_VIRTUAL_DISPLAYS));
    }
    #[cfg(windows)]
    {
        driver_ipc::set_display_count(count).map_err(|err| {
            driver_pipe_failure(&app_handle, "Driver IPC set display count", "so the number of virtual displays was not changed", err)
        })?;
        let _ = host_log::append_log(&app_handle, format!("Requested {count} virtual displays"));
        uberdisplay_pc::display_layout::invalidate();
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        linux_vdd::ensure_display_count(count).map_err(|err| {
            let _ = host_log::append_log(&app_handle, format!("Linux VDD set display count failed: {err}"));
            err
        })?;
        let _ = host_log::append_log(&app_handle, format!("Requested {count} virtual displays"));
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err("Virtual display management not supported on this platform.".into())
}

#[tauri::command]
fn set_linux_vdd_config(
    app_handle: tauri::AppHandle,
    base_display: u32,
    width: u32,
    height: u32,
    depth: u32,
) -> Result<(), String> {
    linux_vdd::set_config(base_display, width, height, depth).map_err(|err| {
        let _ = host_log::append_log(&app_handle, format!("Linux VDD config failed: {err}"));
        err
    })?;
    let _ = host_log::append_log(
        &app_handle,
        format!("Linux VDD config set: :{base_display} {width}x{height}x{depth}"),
    );
    Ok(())
}

#[tauri::command(async)]
fn driver_pipe_ping(app_handle: tauri::AppHandle) -> Result<bool, CommandError> {
    driver_ipc::ping().map_err(|err| driver_pipe_failure(&app_handle, "Driver pipe ping", "so it cannot be asked whether it is running", err))
}

#[tauri::command(async)]
fn driver_pipe_get_settings(app_handle: tauri::AppHandle) -> Result<Option<String>, CommandError> {
    driver_ipc::get_settings_raw()
        .map_err(|err| driver_pipe_failure(&app_handle, "Driver pipe get settings", "so its options cannot be read", err))
}

#[tauri::command(async)]
fn driver_pipe_set_toggle(
    app_handle: tauri::AppHandle,
    option: String,
    enabled: bool,
) -> Result<(), CommandError> {
    let result = match option.as_str() {
        "logging" => driver_ipc::set_logging(enabled),
        "debug" => driver_ipc::set_debug_logging(enabled),
        "hdr_plus" => driver_ipc::set_hdr_plus(enabled),
        "sdr10" => driver_ipc::set_sdr10(enabled),
        "custom_edid" => driver_ipc::set_custom_edid(enabled),
        "prevent_spoof" => driver_ipc::set_prevent_spoof(enabled),
        "cea_override" => driver_ipc::set_cea_override(enabled),
        "hardware_cursor" => driver_ipc::set_hardware_cursor(enabled),
        other => {
            return Err(CommandError::new(uberdisplay_pc::errors::codes::INVALID_VALUE, format!("\"{other}\" is not a driver option."))
                .with_hint("This is a fault in the app. Copy the details and report it."))
        }
    };
    result.map_err(|err| driver_pipe_failure(&app_handle, "Driver pipe toggle", "so the driver option was not changed", err))?;
    let _ = host_log::append_log(&app_handle, format!("Driver toggle {option} set to {enabled}"));
    Ok(())
}

#[tauri::command(async)]
fn driver_pipe_set_gpu(app_handle: tauri::AppHandle, name: String) -> Result<(), CommandError> {
    driver_ipc::set_gpu(&name)
        .map_err(|err| driver_pipe_failure(&app_handle, "Driver pipe set GPU", "so the graphics adapter of the driver was not changed", err))?;
    let _ = host_log::append_log(&app_handle, format!("Driver GPU set: {name}"));
    Ok(())
}

/// Installs the driver service. Needs administrator permission: Windows asks first.
#[tauri::command(async)]
fn install_vdd_service(app_handle: tauri::AppHandle) -> Result<(), CommandError> {
    elevation::run(elevation::Task::ServiceInstall)?;
    let _ = host_log::append_log(&app_handle, "VDD service installed");
    Ok(())
}

/// Starts the driver service. Needs administrator permission: Windows asks first.
#[tauri::command(async)]
fn start_vdd_service(app_handle: tauri::AppHandle) -> Result<(), CommandError> {
    elevation::run(elevation::Task::ServiceStart)?;
    let _ = host_log::append_log(&app_handle, "VDD service started");
    Ok(())
}

/// Stops the driver service. Needs administrator permission: Windows asks first.
#[tauri::command(async)]
fn stop_vdd_service(app_handle: tauri::AppHandle) -> Result<(), CommandError> {
    elevation::run(elevation::Task::ServiceStop)?;
    let _ = host_log::append_log(&app_handle, "VDD service stopped");
    Ok(())
}

/// What Windows' own `sc query` prints for the service. Read-only.
#[tauri::command(async)]
fn query_vdd_service(app_handle: tauri::AppHandle) -> Result<String, CommandError> {
    service_manager::query_service().map_err(|err| {
        let _ = host_log::append_log(&app_handle, format!("Service query failed: {err}"));
        // 1060: the service is not installed.
        driver_errors::explain_text(Target::ServiceControl, &err, "so its state cannot be shown")
    })
}

#[tauri::command]
fn list_display_modes(_app_handle: tauri::AppHandle, display_id: String) -> Vec<app_state::DisplayMode> {
    display_probe::list_display_modes(&display_id)
}

/// Asks the driver for one more virtual display. Fails with the explained reason when the
/// driver is not installed or not running (its pipe is absent).
#[tauri::command(async)]
fn create_virtual_display(app_handle: tauri::AppHandle, label: String) -> Result<(), CommandError> {
    #[cfg(windows)]
    {
        let virtual_count = display_probe::list_displays()
            .into_iter()
            .filter(|display| display.is_virtual)
            .count() as u32;
        let next_count = virtual_count.saturating_add(1);
        create_virtual_display_with(next_count, driver_ipc::set_display_count).map_err(|err| {
            let _ = host_log::append_log(&app_handle, format!("Driver IPC set display count failed: {}", err.detail.as_deref().unwrap_or(&err.message)));
            event_log::warning(None, "display.virtual.createFailed", format!("{} [{}]", err.message, err.detail.as_deref().unwrap_or("")));
            err
        })?;
        let _ = host_log::append_log(&app_handle, format!("Requested {next_count} virtual displays ({label})"));
        uberdisplay_pc::display_layout::invalidate();
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        let next_count = linux_vdd::current_count().saturating_add(1);
        linux_vdd::ensure_display_count(next_count).map_err(|err| {
            let _ = host_log::append_log(&app_handle, format!("Linux VDD start failed: {err}"));
            err
        })?;
        let _ = host_log::append_log(&app_handle, format!("Requested {next_count} virtual displays ({label})"));
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err("Virtual display management not supported on this platform.".into())
}

/// The create step with the driver call passed in, so the failure wording can be tested
/// without a driver.
fn create_virtual_display_with(count: u32, set_count: impl Fn(u32) -> Result<(), String>) -> Result<(), CommandError> {
    // The Display view offers 1 to MAX_VIRTUAL_DISPLAYS; the driver is not asked for more.
    if count > MAX_VIRTUAL_DISPLAYS {
        return Err(driver_errors::limit_reached(MAX_VIRTUAL_DISPLAYS));
    }
    set_count(count).map_err(|text| driver_errors::explain_text(Target::DriverPipe, &text, "so a virtual display cannot be created"))
}

/// The most virtual displays the app asks the driver for (the Display view's count field).
const MAX_VIRTUAL_DISPLAYS: u32 = 12;

#[tauri::command(async)]
fn remove_virtual_display(app_handle: tauri::AppHandle, display_id: String) -> Result<(), CommandError> {
    #[cfg(windows)]
    {
        let displays = display_probe::list_displays();
        let short = display_id.trim_start_matches(r"\\.\").to_string();
        if !displays.iter().any(|display| display.id.eq_ignore_ascii_case(&display_id)) {
            return Err(driver_errors::display_vanished(&short));
        }
        // A display that a device is being sent right now is left alone.
        if let Some(user) = devices::list_views().into_iter().find(|device| {
            device.active.display
                && device.stream_effective.source_display_id.as_deref().is_some_and(|id| id.eq_ignore_ascii_case(&display_id))
        }) {
            return Err(driver_errors::display_in_use(&short, &user.name));
        }
        let virtual_count = displays.iter().filter(|display| display.is_virtual).count() as u32;
        let next_count = virtual_count.saturating_sub(1);
        driver_ipc::set_display_count(next_count).map_err(|err| {
            driver_pipe_failure(&app_handle, "Driver IPC set display count", "so the virtual display was not removed", err)
        })?;
        let _ = host_log::append_log(&app_handle, format!("Requested {next_count} virtual displays (remove {display_id})"));
        uberdisplay_pc::display_layout::invalidate();
        return Ok(());
    }
    #[cfg(target_os = "linux")]
    {
        let next_count = linux_vdd::current_count().saturating_sub(1);
        linux_vdd::ensure_display_count(next_count).map_err(|err| {
            let _ = host_log::append_log(&app_handle, format!("Linux VDD stop failed: {err}"));
            err
        })?;
        let _ = host_log::append_log(&app_handle, format!("Requested {next_count} virtual displays (remove {display_id})"));
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err("Virtual display management not supported on this platform.".into())
}

#[tauri::command]
fn set_session_display_target(app_handle: tauri::AppHandle, display_id: Option<String>) -> Result<(), String> {
    session_state::update_display_target(display_id.clone());
    let label = display_id.unwrap_or_else(|| "Auto".to_string());
    let _ = host_log::append_log(&app_handle, format!("Display target set: {label}"));
    Ok(())
}

#[tauri::command]
fn export_logs(app_handle: tauri::AppHandle) -> Result<String, String> {
    let path = host_log::export_logs(&app_handle)?;
    let _ = host_log::append_log(&app_handle, "Exported logs");
    Ok(path)
}

#[tauri::command]
fn clear_logs(app_handle: tauri::AppHandle) -> Result<(), String> {
    host_log::clear_logs(&app_handle)?;
    let _ = host_log::append_log(&app_handle, "Cleared logs");
    Ok(())
}

#[tauri::command]
fn export_diagnostics(app_handle: tauri::AppHandle) -> Result<String, String> {
    let status = app_status(app_handle.clone());
    let stats = session_state::stats_snapshot();
    let path = diagnostics_report::export_report(&app_handle, status, stats)?;
    let _ = host_log::append_log(&app_handle, "Exported diagnostics report");
    Ok(path)
}

/// This host's id and name, as devices see them.
#[tauri::command]
fn get_host_identity() -> uberdisplay_pc::host_identity::HostIdentity {
    uberdisplay_pc::host_identity::current()
}

/// Changes the name this host shows to devices, saves it and sends it to every connected
/// device that understands `HostInfo`. An empty name puts the computer's name back.
#[tauri::command]
fn set_host_name(app_handle: tauri::AppHandle, name: String) -> Result<uberdisplay_pc::host_identity::HostIdentity, String> {
    let name = if name.trim().is_empty() { uberdisplay_pc::host_identity::computer_name() } else { name };
    let identity = uberdisplay_pc::host_identity::set_name(&name)?;
    host_transport::resend_host_info();
    event_log::info(None, "settings.hostName", "The host name was changed.");
    let _ = host_log::append_log(&app_handle, "Changed the host name");
    Ok(identity)
}

fn last_stream() -> Option<stream_loop::StreamInfo> {
    LAST_STREAM.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

fn device_values() -> Vec<serde_json::Value> {
    devices::list_views()
        .iter()
        .filter_map(|view| serde_json::to_value(view).ok())
        .collect()
}

/// Host-wide diagnostics: app, OS, adb, driver, the encoder chosen and why, capture source
/// and stream totals. Per-device data is in `list_devices`.
#[tauri::command(async)]
fn diagnostics_snapshot() -> diagnostics::HostDiagnostics {
    diagnostics::host_diagnostics(last_stream())
}

/// The event log: at most 1000 entries kept in memory, oldest first. `deviceId` keeps the
/// entries of one device; `afterSeq` only those newer than a sequence number already shown.
#[tauri::command]
fn list_events(device_id: Option<String>, after_seq: Option<u64>) -> Vec<event_log::Event> {
    event_log::list(device_id.as_deref(), after_seq.unwrap_or(0))
}

#[tauri::command]
fn clear_events() {
    event_log::clear();
}

/// Lets the interface add to the event log (a failed command, an unhandled error). The text
/// is length-limited; nothing else is done with it.
#[tauri::command]
fn record_event(severity: String, code: String, message: String, device_id: Option<String>) {
    let severity = match severity.as_str() {
        "error" => event_log::Severity::Error,
        "warning" => event_log::Severity::Warning,
        _ => event_log::Severity::Info,
    };
    let code: String = code.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')).take(64).collect();
    let message: String = message.chars().filter(|c| !c.is_control() || *c == '\n').take(6000).collect();
    // What the interface sends may hold addresses and folders; the log is kept without them.
    let message = uberdisplay_pc::redact::redact_shapes(&message);
    event_log::record(severity, device_id.as_deref(), &format!("ui.{code}"), message);
}

/// The guarded background workers and the panics recorded since the app started.
#[tauri::command]
fn worker_status() -> serde_json::Value {
    serde_json::json!({
        "workers": uberdisplay_pc::panic_guard::worker_statuses(),
        "panics": uberdisplay_pc::panic_guard::recorded(),
    })
}

/// Text with private values taken out the way the diagnostics report does it: the serials,
/// addresses, ids and names of the saved devices, then anything shaped like an address, an
/// id or a user folder. Used for "Copy details" of a failure.
#[tauri::command]
fn redact_text(text: String) -> String {
    let text: String = text.chars().take(20_000).collect();
    diagnostics::redactor_for(&device_values()).apply(&text)
}

/// The diagnostics report as plain text. `redact` (default true) replaces serials,
/// addresses, device ids, device names and user folders by labels.
#[tauri::command(async)]
fn diagnostics_report(redact: Option<bool>) -> String {
    let redact = redact.unwrap_or(true);
    let mut report = diagnostics::report_text(&diagnostics::host_diagnostics(last_stream()), &device_values(), redact);
    report.push('\n');
    report.push_str(&net_discovery::report_section(redact));
    report.push_str(&format!("Pairing listener: {}\n", if pairing::is_open() { "open" } else { "closed" }));
    report
}

/// Writes the report into the app's data folder and returns the path of the file.
#[tauri::command(async)]
fn save_diagnostics_report(
    app_handle: tauri::AppHandle,
    redact: Option<bool>,
    local_stamp: Option<String>,
) -> Result<String, String> {
    let report = diagnostics_report(redact);
    let path = diagnostics::save_report(&app_handle, &report, local_stamp.as_deref())?;
    let _ = host_log::append_log(&app_handle, "Saved a diagnostics report");
    Ok(path)
}

/// Shows a saved report in the system file manager (`reveal`, the file selected) or opens it
/// with the system's text viewer. `path` must be a report file inside the app's own
/// diagnostics folder; anything else is refused.
#[tauri::command]
fn open_diagnostics_report(app_handle: tauri::AppHandle, path: String, reveal: bool) -> Result<(), String> {
    let file = diagnostics::report_inside(&diagnostics::reports_dir(&app_handle)?, &path)?;
    if reveal { diagnostics::reveal(&file) } else { diagnostics::open_path(&file) }
}

/// Opens the folder saved reports go to and answers with its path.
#[tauri::command]
fn open_diagnostics_folder(app_handle: tauri::AppHandle) -> Result<String, String> {
    let dir = diagnostics::reports_dir(&app_handle)?;
    diagnostics::open_path(&dir)?;
    Ok(dir.display().to_string())
}

/// Self-test: runs the loopback stream check in a separate process and answers with its
/// result. Uses no device, captures no screen, injects no input.
#[tauri::command(async)]
fn run_loopback_check() -> diagnostics::SelfTestResult {
    let result = diagnostics::run_loopback_check();
    event_log::record(
        if result.passed { event_log::Severity::Info } else { event_log::Severity::Error },
        None,
        if result.passed { "selftest.loopback.passed" } else { "selftest.loopback.failed" },
        result.summary.clone(),
    );
    result
}

/// What the last stream that started settled on, for diagnostics.
static LAST_STREAM: std::sync::Mutex<Option<stream_loop::StreamInfo>> = std::sync::Mutex::new(None);

/// What `stream_to_device` answers.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct StreamStart {
    codec_name: String,
    width: u16,
    height: u16,
    /// Where the size came from: `stream`, `displayMode`, `device` or `default`.
    size_source: &'static str,
}

/// Makes a connected device the active one, configures a video session at the device's
/// effective stream size (its stream override, else its saved display mode, else the size it
/// reports) and starts streaming to it.
#[tauri::command(async)]
fn stream_to_device(app_handle: tauri::AppHandle, device_id: String) -> Result<StreamStart, CommandError> {
    let stream = devices::effective_stream_of(&device_id, &settings_registry::load_settings(&app_handle))
        .ok_or_else(|| format!("Unknown device {device_id}"))?;
    let (width, height) = (stream.width as i32, stream.height as i32);
    let selection =
        configure_device_session(app_handle.clone(), device_id, width, height, width, height, 1)?;
    start_session(app_handle)?;
    Ok(StreamStart {
        codec_name: selection.codec_name,
        width: stream.width,
        height: stream.height,
        size_source: stream.size_source,
    })
}

/// Where a device's touch and pen positions land: the display, the mapping rectangle, the
/// picture's place on the device and the last few mapped positions.
#[tauri::command]
fn device_pointer_mapping(device_id: String) -> Result<uberdisplay_pc::pointer_map::PointerMappingView, CommandError> {
    devices::pointer_mapping_of(&device_id).ok_or_else(|| CommandError::classify(&format!("Unknown device {device_id}")))
}

/// The stores that could not be read at startup and were replaced with defaults.
#[tauri::command]
fn store_notices() -> Vec<uberdisplay_pc::store_io::StoreNotice> {
    uberdisplay_pc::store_io::notices()
}

/// Forgets the store notices once the owner has read them.
#[tauri::command]
fn dismiss_store_notices() {
    uberdisplay_pc::store_io::clear_notices();
}

/// Every display with its place on the desktop, for the screen picker and its diagram.
#[tauri::command]
fn display_layout() -> Vec<uberdisplay_pc::display_layout::DisplayLayout> {
    uberdisplay_pc::display_layout::displays()
}

/// A small picture of one display for the screen picker. Taken when asked and only then: the
/// picker asks once or twice a second while it is open. The picture stays on this PC.
#[tauri::command(async)]
fn display_thumbnail(display_id: String, width: Option<u32>) -> Result<uberdisplay_pc::display_preview::Thumbnail, CommandError> {
    uberdisplay_pc::display_preview::thumbnail(&display_id, width)
}

/// Shows a label on every attached display for a moment, so the owner can tell them apart.
/// The labels take no focus and no input is injected. Answers with how many were labelled.
#[tauri::command]
fn identify_displays() -> Result<usize, CommandError> {
    let count = uberdisplay_pc::display_preview::identify(2500)?;
    event_log::info(None, "display.identify", format!("Labelled {count} display(s)."));
    Ok(count)
}

#[tauri::command]
fn start_session(app_handle: tauri::AppHandle) -> Result<(), CommandError> {
    let state = session_state::snapshot();
    let codec_id = state.codec_id.ok_or_else(|| "No negotiated codec".to_string())?;
    let config = session_state::config_snapshot().ok_or_else(|| "No session config".to_string())?;
    // Frame rate, bitrate, keyframe spacing and encoder come from the active device's own
    // stream settings, else from the host settings; the stream clamps the rate to what the
    // captured display can deliver. The display that is captured is the one the device is
    // set to drive, else the session's.
    let active = host_transport::active_device().and_then(|id| device_store::get(&id));
    let settings = session_settings(&app_handle);
    let stream = active
        .as_ref()
        .map(|record| devices::effective_stream(record, &settings_registry::load_settings(&app_handle)));
    // The same resolution pointer input uses, so the picture and the place touch and pen
    // land cannot differ. A display that is no longer attached falls back instead of failing.
    let target = uberdisplay_pc::display_layout::resolve_in(
        &uberdisplay_pc::display_layout::displays(),
        active.as_ref().and_then(|record| record.target_display_id.as_deref()),
        state.display_target_id.as_deref(),
    );
    if let Some(missing) = &target.missing {
        event_log::warning(
            host_transport::active_device().as_deref(),
            "stream.display.missing",
            format!(
                "The display chosen for this stream ({missing}) is not attached. Showing {} instead.",
                target.display.as_ref().map_or("the primary display".to_string(), |display| display.id.clone())
            ),
        );
    }
    let display_target_id = target.capture_id.clone();
    if let Some(device_id) = host_transport::active_device() {
        uberdisplay_pc::pointer_map::bind_stream(uberdisplay_pc::pointer_map::StreamBinding {
            device_id,
            capture_id: target.capture_id.clone(),
            // The plan applies only when the session runs at the size it gave.
            plan: stream.as_ref().and_then(|stream| stream.plan).filter(|plan| {
                (plan.frame_width as i32, plan.frame_height as i32) == (config.width, config.height)
            }),
        });
    }
    let mut params = stream_loop::StreamParams::from_settings(
        codec_id,
        config.encoder_id,
        config.width,
        config.height,
        stream.as_ref().map_or(settings.refresh_cap_hz, |stream| stream.refresh_cap_hz),
        settings.quality,
        settings.keyframe_interval,
        display_target_id,
    );
    if let Some(preference) = stream
        .as_ref()
        .filter(|stream| stream.encoder != "auto")
        .and_then(|stream| uberdisplay_pc::mf_encoder::EncoderPreference::from_name(&stream.encoder))
    {
        params.encoder_preference = preference;
    }
    // A device set to the test pattern is sent that instead of a display.
    if uberdisplay_pc::display_layout::is_test_pattern(active.as_ref().and_then(|record| record.target_display_id.as_deref())) {
        params.source = stream_loop::FrameSource::LabelledTestPattern;
    }
    let info = stream_loop::start_streaming(params).map_err(|err| {
        uberdisplay_pc::pointer_map::unbind_stream();
        session_state::update_lifecycle(app_state::SessionLifecycle::Error);
        let _ = host_log::append_log(&app_handle, format!("Session start failed: {err}"));
        err
    })?;
    session_state::update_lifecycle(app_state::SessionLifecycle::Streaming);
    event_log::info(
        host_transport::active_device().as_deref(),
        "stream.started",
        format!(
            "Stream started: {}x{} at {} fps, {} kbps, encoder {} ({}). {} Capture: {}, {}.",
            info.width,
            info.height,
            info.fps,
            info.bitrate_kbps,
            info.encoder,
            if info.hardware_encoder { "hardware" } else { "software" },
            info.encoder_note,
            info.capture_path,
            info.capture_scale
        ),
    );
    if let Ok(mut last) = LAST_STREAM.lock() {
        *last = Some(info.clone());
    }
    let _ = host_log::append_log(
        &app_handle,
        format!(
            "Streaming {}x{} at {} fps, {} kbps, {} ({} capture, {})",
            info.width,
            info.height,
            info.fps,
            info.bitrate_kbps,
            info.encoder,
            info.capture_path,
            info.capture_scale
        ),
    );
    Ok(())
}

#[tauri::command]
fn prepare_session(
    app_handle: tauri::AppHandle,
    width: i32,
    height: i32,
    host_width: i32,
    host_height: i32,
    encoder_id: i32,
    client_codec_mask: u32,
) -> Result<(app_state::CodecSelection, Vec<u8>), String> {
    let settings = settings_registry::load_settings(&app_handle);
    let preferred = codec::codec_id_from_name(&settings.codec);
    let result = session::prepare_session(session::SessionConfig {
        width,
        height,
        host_width,
        host_height,
        encoder_id,
        client_codec_mask,
        preferred_codec: preferred,
    })
    .map_err(|err| {
        session_state::update_lifecycle(app_state::SessionLifecycle::Error);
        err
    })?;
    if let Some(codec_id) = codec::codec_id_from_name(&result.selection.codec_name) {
        session_state::update_codec(codec_id);
    }
    session_state::update_config(width, height, encoder_id);
    session_state::update_lifecycle(app_state::SessionLifecycle::Configured);
    let _ = host_log::append_log(
        &app_handle,
        format!("Prepared session codec {}", result.selection.codec_name),
    );
    Ok((result.selection, result.configure_bytes))
}

#[tauri::command]
fn tcp_connect_and_configure(
    app_handle: tauri::AppHandle,
    host: String,
    port: u16,
    width: i32,
    height: i32,
    host_width: i32,
    host_height: i32,
    encoder_id: i32,
    client_codec_mask: u32,
) -> Result<app_state::CodecSelection, String> {
    session_state::update_lifecycle(app_state::SessionLifecycle::Connecting);
    apply_input_settings();
    if let Err(err) = devices::connect_adhoc_tcp(&host, port) {
        session_state::update_lifecycle(app_state::SessionLifecycle::Error);
        return Err(err);
    }
    configure_connected_session(
        &app_handle,
        host,
        port,
        width,
        height,
        host_width,
        host_height,
        encoder_id,
        client_codec_mask,
    )
}

/// Same as `tcp_connect_and_configure`, but reaches the device over USB through an adb forward
/// to its port 1445. `serial` may be omitted when a single device is attached.
#[tauri::command]
fn usb_connect_and_configure(
    app_handle: tauri::AppHandle,
    serial: Option<String>,
    width: i32,
    height: i32,
    host_width: i32,
    host_height: i32,
    encoder_id: i32,
    client_codec_mask: u32,
) -> Result<app_state::CodecSelection, String> {
    session_state::update_lifecycle(app_state::SessionLifecycle::Connecting);
    apply_input_settings();
    let forward = match devices::connect_adhoc_usb(serial.as_deref()) {
        Ok((_, forward)) => forward,
        Err(err) => {
            session_state::update_lifecycle(app_state::SessionLifecycle::Error);
            let _ = host_log::append_log(&app_handle, format!("USB connect failed: {err}"));
            return Err(err);
        }
    };
    let _ = host_log::append_log(
        &app_handle,
        format!(
            "USB session via adb forward 127.0.0.1:{} -> {} tcp:{}",
            forward.local_port, forward.serial, forward.device_port
        ),
    );
    configure_connected_session(
        &app_handle,
        "127.0.0.1".to_string(),
        forward.local_port,
        width,
        height,
        host_width,
        host_height,
        encoder_id,
        client_codec_mask,
    )
}

/// Sends capabilities and the session configuration over the connection just made to
/// `host:port`, and remembers them for reconnecting.
fn configure_connected_session(
    app_handle: &tauri::AppHandle,
    host: String,
    port: u16,
    width: i32,
    height: i32,
    host_width: i32,
    host_height: i32,
    encoder_id: i32,
    client_codec_mask: u32,
) -> Result<app_state::CodecSelection, String> {
    // The negotiation itself is shared with the headless stream check. The preferred codec is
    // the active device's own, else the host's.
    let settings = session_settings(app_handle);
    session::configure_connected_session(
        host,
        port,
        session::SessionConfig {
            width,
            height,
            host_width,
            host_height,
            encoder_id,
            client_codec_mask,
            preferred_codec: codec::codec_id_from_name(&settings.codec),
        },
    )
}

#[tauri::command]
fn tcp_disconnect() -> Result<(), String> {
    host_transport::disconnect()?;
    session_state::update_lifecycle(app_state::SessionLifecycle::Idle);
    Ok(())
}

#[tauri::command]
fn tcp_poll_status() -> (Option<u32>, Option<i32>) {
    (
        host_transport::take_last_client_codec_mask(),
        host_transport::take_last_frame_done(),
    )
}

#[tauri::command]
fn session_state_snapshot() -> (Option<u8>, Option<String>) {
    let snapshot = session_state::snapshot();
    let codec_id = snapshot.codec_id.map(|codec| codec as u8);
    let backend = snapshot.encoder_backend.map(|backend| format!("{backend:?}"));
    (codec_id, backend)
}

#[tauri::command]
fn session_stats_snapshot() -> app_state::SessionStats {
    session_state::stats_snapshot()
}

#[tauri::command]
fn add_virtual_display(app_handle: tauri::AppHandle) -> Result<(), String> {
    let _ = host_log::append_log(&app_handle, "Add virtual display requested");
    Ok(())
}

#[tauri::command]
fn record_action(app_handle: tauri::AppHandle, message: String) -> Result<(), String> {
    let _ = host_log::append_log(&app_handle, message);
    Ok(())
}

#[tauri::command]
fn set_device_input_permissions(
    app_handle: tauri::AppHandle,
    device_id: String,
    permissions: app_state::InputPermissions,
) -> Result<Vec<devices::DeviceView>, String> {
    let device = devices::set_input_permissions(&device_id, permissions)?;
    let _ = host_log::append_log(&app_handle, format!("Updated input permissions for {}", device.name));
    Ok(devices::list_views())
}

/// Sets a device's own remote input and pen settings. Every field is a value or `null`;
/// `null` follows the host default again. Applies at once, also to a connected device.
#[tauri::command]
fn set_device_input_overrides(
    app_handle: tauri::AppHandle,
    device_id: String,
    overrides: input_config::InputOverrides,
) -> Result<Vec<devices::DeviceView>, String> {
    let device = devices::set_input_overrides(&device_id, overrides)?;
    let line = if device.input.is_empty() {
        format!("{} follows the default input settings", device.name)
    } else {
        format!("Updated input settings for {}", device.name)
    };
    event_log::info(Some(&device.id), "settings.input", line.clone());
    let _ = host_log::append_log(&app_handle, line);
    Ok(devices::list_views())
}

/// Sets the display a device drives (`displayId` from `list_displays`, or `null` for the
/// session's display) and the mode saved for it (`{ width, height, refreshHz }`, or `null` to
/// follow what the device reports).
#[tauri::command]
fn set_device_display(
    app_handle: tauri::AppHandle,
    device_id: String,
    display_id: Option<String>,
    mode: Option<device_store::DisplayModeSetting>,
) -> Result<Vec<devices::DeviceView>, String> {
    let device = devices::set_display(&device_id, display_id, mode)?;
    let line = format!(
        "{} display: {}, mode {}",
        device.name,
        device.target_display_id.as_deref().unwrap_or("the session's display"),
        device.display_mode.map_or_else(
            || "as the device reports".to_string(),
            |mode| format!("{}x{} at {} Hz", mode.width, mode.height, mode.refresh_hz)
        )
    );
    event_log::info(Some(&device.id), "settings.display", line.clone());
    let _ = host_log::append_log(&app_handle, line);
    Ok(devices::list_views())
}

/// Sets how a device's settings profile is synced: `shared` (one profile for all devices in
/// that mode) or `separate` (the host keeps this device's profile under its id).
#[tauri::command]
fn set_device_sync_mode(
    app_handle: tauri::AppHandle,
    device_id: String,
    mode: String,
) -> Result<Vec<devices::DeviceView>, String> {
    let mode = match mode.trim().to_ascii_lowercase().as_str() {
        "shared" => device_store::SyncMode::Shared,
        "separate" => device_store::SyncMode::Separate,
        other => return Err(format!("Unknown sync mode \"{other}\". Use shared or separate.")),
    };
    let device = devices::set_sync_mode(&device_id, mode)?;
    let line = format!(
        "{}: settings are {}",
        device.name,
        if mode == device_store::SyncMode::Shared { "shared with the other devices" } else { "kept separate" }
    );
    event_log::info(Some(&device.id), "settings.sync", line.clone());
    let _ = host_log::append_log(&app_handle, line);
    Ok(devices::list_views())
}

/// Older name of `set_input_settings`.
#[tauri::command]
fn set_session_input_permissions(
    app_handle: tauri::AppHandle,
    permissions: serde_json::Value,
) -> Result<(), String> {
    set_input_settings(app_handle, permissions).map(|_| ())
}

/// What input of the active device is injected right now: that device's effective settings.
/// Without an active device, the host defaults.
fn effective_input_permissions() -> app_state::InputPermissions {
    host_transport::active_device()
        .and_then(|id| host_transport::snapshot(&id))
        .map(|link| link.effective)
        .unwrap_or_else(|| input_config::defaults().permissions())
}

/// Applies the host defaults to every device, releasing whatever a kind that is now off for
/// a device still held down.
fn apply_input_settings() -> app_state::InputPermissions {
    host_transport::refresh_permissions();
    effective_input_permissions()
}

/// The host defaults for remote input and the pen. Every device follows them except where it
/// has an override of its own.
#[tauri::command]
fn get_input_settings() -> input_config::InputSettings {
    input_config::defaults()
}

/// Changes the host defaults. `settings` may carry all fields or only the ones to change;
/// the rest keep their saved value.
#[tauri::command]
fn set_input_settings(
    app_handle: tauri::AppHandle,
    settings: serde_json::Value,
) -> Result<input_config::InputSettings, String> {
    let mut merged = serde_json::to_value(input_config::defaults()).map_err(|err| err.to_string())?;
    match (merged.as_object_mut(), settings.as_object()) {
        (Some(current), Some(changes)) => {
            for (key, value) in changes {
                current.insert(key.clone(), value.clone());
            }
        }
        _ => return Err("The input settings must be an object.".to_string()),
    }
    let settings: input_config::InputSettings =
        serde_json::from_value(merged).map_err(|err| format!("The input settings are not valid: {err}"))?;
    let settings = input_config::set_defaults(settings)?;
    apply_input_settings();
    let on_off = |enabled: bool| if enabled { "on" } else { "off" };
    let line = format!(
        "Default remote input: master {}, keyboard {}, touch {}, pen {}, palm rejection {} ({} ms)",
        on_off(settings.enable_input),
        on_off(settings.keyboard),
        on_off(settings.touch),
        on_off(settings.pen),
        on_off(settings.palm_rejection),
        settings.palm_linger_ms
    );
    event_log::info(None, "settings.input", line.clone());
    let _ = host_log::append_log(&app_handle, line);
    Ok(settings)
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct InputStatus {
    connected: bool,
    /// The host defaults.
    settings: input_config::InputSettings,
    /// What is injected right now, after the active device's permissions.
    effective: app_state::InputPermissions,
    keys_injected: u64,
    pointer_frames: u64,
    /// Last keyboard injection failure of the current connection.
    keyboard_error: Option<String>,
    /// Last touch or pen injection failure of the current connection.
    pointer_error: Option<String>,
    /// The adb forward of a USB session.
    usb: Option<adb_bridge::ForwardInfo>,
}

#[tauri::command]
fn input_status(app_handle: tauri::AppHandle) -> InputStatus {
    use std::sync::Mutex;
    // Errors already written to the host log, so each one is logged once.
    static LOGGED: Mutex<(Option<String>, Option<String>)> = Mutex::new((None, None));

    let keyboard_error = uberdisplay_pc::input_inject::last_error();
    let pointer_error = uberdisplay_pc::pointer_inject::last_error();
    if let Ok(mut logged) = LOGGED.lock() {
        if logged.0 != keyboard_error {
            if let Some(error) = &keyboard_error {
                let _ = host_log::append_log(&app_handle, format!("Keyboard injection failed: {error}"));
            }
            logged.0 = keyboard_error.clone();
        }
        if logged.1 != pointer_error {
            if let Some(error) = &pointer_error {
                let _ = host_log::append_log(&app_handle, format!("Touch/pen injection failed: {error}"));
            }
            logged.1 = pointer_error.clone();
        }
    }

    InputStatus {
        connected: host_transport::is_connected(),
        settings: input_config::defaults(),
        effective: effective_input_permissions(),
        keys_injected: uberdisplay_pc::input_inject::injected_count(),
        pointer_frames: uberdisplay_pc::pointer_inject::injected_frames(),
        keyboard_error,
        pointer_error,
        usb: host_transport::active_forward(),
    }
}

/// Android devices adb sees over USB, in any state. Older name; `list_usb_devices` says more.
/// Answers from USB detection when it has looked, so the two never run adb at the same time.
#[tauri::command(async)]
fn usb_list_devices() -> Result<Vec<adb_bridge::AdbDevice>, String> {
    let status = usb_discovery::status();
    match status.adb.state {
        "ok" => Ok(status
            .devices
            .into_iter()
            .map(|device| adb_bridge::AdbDevice {
                serial: device.serial,
                state: device.adb_state,
                model: device.model,
                product: device.product,
                device: None,
            })
            .collect()),
        "missing" | "error" => Err(status
            .adb
            .message
            .unwrap_or_else(|| "adb could not list the attached devices.".to_string())),
        _ => adb_bridge::list_devices(),
    }
}

#[tauri::command]
fn stop_session(app_handle: tauri::AppHandle) -> Result<(), String> {
    stream_loop::stop_streaming();
    uberdisplay_pc::pointer_map::unbind_stream();
    // Nothing a device pressed stays held once the session is stopped.
    uberdisplay_pc::input_inject::release_all_because("the session was stopped");
    let lifecycle = if host_transport::is_connected() {
        app_state::SessionLifecycle::Configured
    } else {
        app_state::SessionLifecycle::Idle
    };
    session_state::update_lifecycle(lifecycle);
    let _ = host_log::append_log(&app_handle, "Stop session requested");
    Ok(())
}

fn main() {
    // A copy started to do one task with administrator rights does that task and exits.
    // Every panic, on any thread, is recorded with its place and call stack.
    uberdisplay_pc::panic_guard::install();
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = elevation::run_helper(&arguments) {
        std::process::exit(code);
    }
    tauri::Builder::default()
        .setup(|app| {
            let handle = app.handle();
            let data_dir = handle
                .path_resolver()
                .app_data_dir()
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| ".".into()));
            // "Start with administrator rights": hand over to an elevated copy before anything
            // else is started. A declined prompt leaves this copy running as it is.
            elevation::init(&data_dir);
            if elevation::restart_at_launch(&std::env::args().skip(1).collect::<Vec<_>>()) {
                std::process::exit(0);
            }
            device_store::init(&data_dir);
            profile_sync::init(&data_dir);
            // Nothing is injected until the saved settings say so.
            uberdisplay_pc::host_identity::init(&data_dir);
            input_config::init(&data_dir);
            // The owner's macro pads; nothing runs for a device until its switch is on.
            uberdisplay_pc::macros::init(&data_dir);
            uberdisplay_pc::macro_run::init(&data_dir);
            uberdisplay_pc::macro_engine::start();
            apply_input_settings();
            devices::set_host_stream_defaults(settings_registry::load_settings(&handle));
            event_log::info(
                None,
                "host.started",
                format!("UberDisplay host {} started", env!("CARGO_PKG_VERSION")),
            );
            start_device_events(handle.clone());
            // The PC's keyboard layout goes to the devices in HostInfo, and again on a change.
            uberdisplay_pc::host_keyboard::start();
            // Tablets on USB are looked for from here on, without the user asking.
            usb_discovery::start(&data_dir);
            // Network discovery starts only when the owner switched it on; pairing only
            // listens while its dialog is open.
            pairing::init(&data_dir);
            net_discovery::init(&data_dir);
            // Devices set to auto-connect are dialed in the background from here on. The dial
            // waits a moment for the first look at USB, so a tablet that is known both by
            // cable and by address starts on the cable when it is plugged in.
            let auto_handle = handle.clone();
            let auto_started = uberdisplay_pc::panic_guard::spawn("auto-connect", 0, move || {
                usb_discovery::wait_first_round(std::time::Duration::from_secs(4));
                let started = devices::auto_connect_all();
                if started > 0 {
                    let _ = host_log::append_log(
                        &auto_handle,
                        format!("Auto-connecting {started} device(s)"),
                    );
                }
            });
            if let Err(err) = auto_started {
                event_log::error(None, "host.worker.failed", format!("Automatic connection could not be started: {err}"));
            }
            Ok(())
        })
        .on_window_event(|event| {
            // Leave nothing behind: sockets closed, injected input released, adb forwards removed.
            let closing = matches!(event.event(), tauri::WindowEvent::Destroyed);
            if closing && event.window().label() == "main" {
                host_transport::disconnect_all();
            }
        })
        .invoke_handler(tauri::generate_handler![
            app_status,
            platform_name,
            list_devices,
            list_usb_devices,
            refresh_usb_devices,
            available_devices,
            add_usb_device,
            connect_usb_device,
            set_usb_device_port,
            set_device_usb_options,
            set_device_stream_overrides,
            open_device_app,
            get_host_identity,
            set_host_name,
            diagnostics_snapshot,
            list_events,
            clear_events,
            record_event,
            diagnostics_report,
            save_diagnostics_report,
            open_diagnostics_report,
            open_diagnostics_folder,
            run_loopback_check,
            set_device_input_overrides,
            set_device_display,
            set_device_sync_mode,
            stream_to_device,
            device_pointer_mapping,
            display_layout,
            display_thumbnail,
            driver_readiness,
            redact_text,
            worker_status,
            elevation_status,
            set_start_elevated,
            restart_as_administrator,
            identify_displays,
            store_notices,
            dismiss_store_notices,
            get_usb_settings,
            set_usb_settings,
            get_network_settings,
            set_network_settings,
            add_network_device,
            pairing_start,
            pairing_status,
            pairing_stop,
            paired_device_ids,
            usb_driver_status,
            set_usb_driver_config,
            usb_driver_switch,
            upsert_device,
            remove_device,
            connect_device,
            add_device,
            rename_device,
            forget_device,
            remove_device_pairing,
            disconnect_device,
            connect_all_devices,
            set_device_auto_connect,
            set_device_target_display,
            set_device_sync_enabled,
            set_device_endpoint,
            set_active_device,
            sync_profile_now,
            profile_status,
            configure_device_session,
            update_settings,
            reset_settings,
            negotiate_codec,
            list_logs,
            export_logs,
            clear_logs,
            export_diagnostics,
            list_displays,
            list_virtual_displays,
            list_display_modes,
            virtual_driver_status,
            virtual_driver_action,
            virtual_display_count,
            set_virtual_display_count,
            set_linux_vdd_config,
            driver_pipe_ping,
            driver_pipe_get_settings,
            driver_pipe_set_toggle,
            driver_pipe_set_gpu,
            install_vdd_service,
            start_vdd_service,
            stop_vdd_service,
            query_vdd_service,
            create_virtual_display,
            remove_virtual_display,
            set_session_display_target,
            start_session,
            prepare_session,
            tcp_connect_and_configure,
            tcp_disconnect,
            tcp_poll_status,
            session_state_snapshot,
            session_stats_snapshot,
            add_virtual_display,
            record_action,
            set_device_input_permissions,
            set_session_input_permissions,
            get_input_settings,
            set_input_settings,
            input_status,
            usb_list_devices,
            usb_connect_and_configure,
            macro_commands::macros_get,
            macro_commands::macros_save,
            macro_commands::macros_status,
            macro_commands::macros_asking,
            macro_commands::macros_test,
            macro_commands::macros_invocation,
            macro_commands::macros_stop,
            macro_commands::macros_answer,
            macro_commands::macros_clear_log,
            macro_commands::macros_send,
            macro_commands::macros_export,
            macro_commands::macros_import,
            macro_commands::macros_pick_file,
            stop_session
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|_, event| {
            // However the app ends (the window, the tray, an exit call), no key stays held.
            if let tauri::RunEvent::Exit = event {
                uberdisplay_pc::input_inject::release_all_because("the UberDisplay host is closing");
                uberdisplay_pc::pointer_inject::release_all();
            }
        });
}

#[cfg(test)]
mod driver_command_tests {
    use super::*;

    #[test]
    fn creating_a_virtual_display_without_the_driver_says_it_is_not_installed() {
        // What the driver call reports when its pipe does not exist.
        let error = create_virtual_display_with(1, |_| Err("Driver IPC pipe unavailable: 0x80070002".to_string())).unwrap_err();
        assert_eq!(error.code, driver_errors::codes::DRIVER_NOT_RUNNING);
        assert_eq!(
            error.message,
            "The virtual display driver is not installed or not running on this PC, so a virtual display cannot be created."
        );
        assert!(error.hint.as_deref().unwrap().contains("Driver view"));
        assert!(error.detail.as_deref().unwrap().contains("0x80070002"));
        assert!(create_virtual_display_with(1, |_| Ok(())).is_ok());
        // One more than the most the app makes is explained, and the driver is not asked.
        let limit = create_virtual_display_with(MAX_VIRTUAL_DISPLAYS + 1, |_| panic!("the driver must not be asked")).unwrap_err();
        assert_eq!(limit.code, driver_errors::codes::LIMIT_REACHED);
    }

    /// The real driver call on a PC without the driver: the pipe is absent, and the command
    /// must say so. Skipped when a driver is present, so nothing is ever created by a test.
    #[cfg(windows)]
    #[test]
    fn the_real_pipe_being_absent_gives_the_not_installed_error() {
        if uberdisplay_pc::driver_state::current().driver_pipe {
            return;
        }
        let error = create_virtual_display_with(1, driver_ipc::set_display_count).unwrap_err();
        assert_eq!(error.code, driver_errors::codes::DRIVER_NOT_RUNNING);
    }
}
