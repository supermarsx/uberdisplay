#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod diagnostics_report;
mod display_probe;
mod driver_manager;
mod driver_ipc;
mod linux_vdd;
mod service_manager;
use uberdisplay_pc::{device_store, devices, profile_sync, usb_discovery};
mod driver_probe;
mod host_log;
mod input_settings;
mod transport_probe;
mod settings_registry;

// Modules shared with the other binaries live in the library crate.
use uberdisplay_pc::{
    adb_bridge, app_state, codec, host_transport, session, session_state, stream_loop,
    vdd_protocol,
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

/// Whether tablets can be found on the local network.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct NetworkDiscoveryStatus {
    /// `unavailable`: the tablet app does not announce itself, so nothing is searched for.
    state: &'static str,
    message: &'static str,
}

/// What `available_devices` answers.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct AvailableDevices {
    /// Detected devices that are not saved yet (the `discovered: true` rows of `list_devices`).
    devices: Vec<devices::DeviceView>,
    usb: usb_discovery::UsbStatus,
    network: NetworkDiscoveryStatus,
}

/// The devices that are detected but not added yet, with where they were looked for. Tablets
/// on USB come from USB detection. The local network is not searched: the tablet app does not
/// announce itself yet, and the host does not scan address ranges.
#[tauri::command]
fn available_devices() -> AvailableDevices {
    AvailableDevices {
        devices: devices::list_views()
            .into_iter()
            .filter(|device| device.discovered)
            .collect(),
        usb: usb_discovery::status(),
        network: NetworkDiscoveryStatus {
            state: "unavailable",
            message: "Tablets on Wi-Fi are not found automatically yet: the tablet app does not \
                      announce itself on the network. Add one by the address it shows.",
        },
    }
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
    if let Some(name) = overrides.codec.as_deref().filter(|name| !name.trim().is_empty()) {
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
    std::thread::spawn(move || {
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
}

#[tauri::command]
fn update_settings(
    app_handle: tauri::AppHandle,
    settings: app_state::HostSettings,
) -> Result<app_state::HostSettings, String> {
    let codec_id =
        codec::codec_id_from_name(&settings.codec).ok_or_else(|| "Unsupported codec".to_string())?;
    let host_mask = codec::host_codec_mask();
    if codec::codec_mask(codec_id) & host_mask == 0 {
        return Err("Codec not available on this host".to_string());
    }
    settings_registry::save_settings(&app_handle, &settings)?;
    let _ = host_log::append_log(&app_handle, "Updated host settings");
    Ok(settings)
}

#[tauri::command]
fn reset_settings(app_handle: tauri::AppHandle) -> Result<app_state::HostSettings, String> {
    let settings = app_state::HostSettings::default();
    settings_registry::save_settings(&app_handle, &settings)?;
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

#[tauri::command]
fn virtual_driver_status(app_handle: tauri::AppHandle) -> Result<crate::vdd_protocol::DriverManagerStatus, String> {
    driver_manager::status().map_err(|err| {
        let _ = host_log::append_log(&app_handle, format!("Driver manager status failed: {err}"));
        err
    })
}

#[tauri::command]
fn virtual_driver_action(app_handle: tauri::AppHandle, action: String) -> Result<(), String> {
    driver_manager::action(&action).map_err(|err| {
        let _ = host_log::append_log(&app_handle, format!("Driver manager action failed: {err}"));
        err
    })?;
    let _ = host_log::append_log(&app_handle, format!("Driver manager action: {action}"));
    Ok(())
}

#[tauri::command]
fn set_virtual_display_count(app_handle: tauri::AppHandle, count: u32) -> Result<(), String> {
    #[cfg(windows)]
    {
        driver_ipc::set_display_count(count).map_err(|err| {
            let _ = host_log::append_log(&app_handle, format!("Driver IPC set display count failed: {err}"));
            err
        })?;
        let _ = host_log::append_log(&app_handle, format!("Requested {count} virtual displays"));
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
    Err("Virtual display management not supported on this platform.".to_string())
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

#[tauri::command]
fn driver_pipe_ping(app_handle: tauri::AppHandle) -> Result<bool, String> {
    driver_ipc::ping().map_err(|err| {
        let _ = host_log::append_log(&app_handle, format!("Driver pipe ping failed: {err}"));
        err
    })
}

#[tauri::command]
fn driver_pipe_get_settings(app_handle: tauri::AppHandle) -> Result<Option<String>, String> {
    driver_ipc::get_settings_raw().map_err(|err| {
        let _ = host_log::append_log(&app_handle, format!("Driver pipe get settings failed: {err}"));
        err
    })
}

#[tauri::command]
fn driver_pipe_set_toggle(
    app_handle: tauri::AppHandle,
    option: String,
    enabled: bool,
) -> Result<(), String> {
    let result = match option.as_str() {
        "logging" => driver_ipc::set_logging(enabled),
        "debug" => driver_ipc::set_debug_logging(enabled),
        "hdr_plus" => driver_ipc::set_hdr_plus(enabled),
        "sdr10" => driver_ipc::set_sdr10(enabled),
        "custom_edid" => driver_ipc::set_custom_edid(enabled),
        "prevent_spoof" => driver_ipc::set_prevent_spoof(enabled),
        "cea_override" => driver_ipc::set_cea_override(enabled),
        "hardware_cursor" => driver_ipc::set_hardware_cursor(enabled),
        _ => Err("Unknown driver toggle option".to_string()),
    };
    result.map_err(|err| {
        let _ = host_log::append_log(&app_handle, format!("Driver pipe toggle failed: {err}"));
        err
    })?;
    let _ = host_log::append_log(&app_handle, format!("Driver toggle {option} set to {enabled}"));
    Ok(())
}

#[tauri::command]
fn driver_pipe_set_gpu(app_handle: tauri::AppHandle, name: String) -> Result<(), String> {
    driver_ipc::set_gpu(&name).map_err(|err| {
        let _ = host_log::append_log(&app_handle, format!("Driver pipe set GPU failed: {err}"));
        err
    })?;
    let _ = host_log::append_log(&app_handle, format!("Driver GPU set: {name}"));
    Ok(())
}

#[tauri::command]
fn install_vdd_service(app_handle: tauri::AppHandle) -> Result<(), String> {
    service_manager::install_service().map_err(|err| {
        let _ = host_log::append_log(&app_handle, format!("Service install failed: {err}"));
        err
    })?;
    let _ = host_log::append_log(&app_handle, "VDD service install requested");
    Ok(())
}

#[tauri::command]
fn start_vdd_service(app_handle: tauri::AppHandle) -> Result<(), String> {
    service_manager::start_service().map_err(|err| {
        let _ = host_log::append_log(&app_handle, format!("Service start failed: {err}"));
        err
    })?;
    let _ = host_log::append_log(&app_handle, "VDD service start requested");
    Ok(())
}

#[tauri::command]
fn stop_vdd_service(app_handle: tauri::AppHandle) -> Result<(), String> {
    service_manager::stop_service().map_err(|err| {
        let _ = host_log::append_log(&app_handle, format!("Service stop failed: {err}"));
        err
    })?;
    let _ = host_log::append_log(&app_handle, "VDD service stop requested");
    Ok(())
}

#[tauri::command]
fn query_vdd_service(app_handle: tauri::AppHandle) -> Result<String, String> {
    service_manager::query_service().map_err(|err| {
        let _ = host_log::append_log(&app_handle, format!("Service query failed: {err}"));
        err
    })
}
#[tauri::command]
fn list_display_modes(_app_handle: tauri::AppHandle, display_id: String) -> Vec<app_state::DisplayMode> {
    display_probe::list_display_modes(&display_id)
}

#[tauri::command]
fn create_virtual_display(app_handle: tauri::AppHandle, label: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        let virtual_count = display_probe::list_displays()
            .into_iter()
            .filter(|display| display.is_virtual)
            .count() as u32;
        let next_count = virtual_count.saturating_add(1);
        driver_ipc::set_display_count(next_count).map_err(|err| {
            let _ = host_log::append_log(&app_handle, format!("Driver IPC set display count failed: {err}"));
            err
        })?;
        let _ = host_log::append_log(&app_handle, format!("Requested {next_count} virtual displays ({label})"));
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
    Err("Virtual display management not supported on this platform.".to_string())
}

#[tauri::command]
fn remove_virtual_display(app_handle: tauri::AppHandle, display_id: String) -> Result<(), String> {
    #[cfg(windows)]
    {
        let virtual_count = display_probe::list_displays()
            .into_iter()
            .filter(|display| display.is_virtual)
            .count() as u32;
        let next_count = virtual_count.saturating_sub(1);
        driver_ipc::set_display_count(next_count).map_err(|err| {
            let _ = host_log::append_log(&app_handle, format!("Driver IPC set display count failed: {err}"));
            err
        })?;
        let _ = host_log::append_log(&app_handle, format!("Requested {next_count} virtual displays (remove {display_id})"));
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
    Err("Virtual display management not supported on this platform.".to_string())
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

#[tauri::command]
fn start_session(app_handle: tauri::AppHandle) -> Result<(), String> {
    let state = session_state::snapshot();
    let codec_id = state.codec_id.ok_or_else(|| "No negotiated codec".to_string())?;
    let config = session_state::config_snapshot().ok_or_else(|| "No session config".to_string())?;
    let display_target_id = state.display_target_id.clone();
    let settings = session_settings(&app_handle);
    // Frame rate, bitrate and keyframe spacing come from the active device's own stream
    // settings, else from the host settings; the stream clamps the rate to what the captured
    // display can deliver.
    let params = stream_loop::StreamParams::from_settings(
        codec_id,
        config.encoder_id,
        config.width,
        config.height,
        settings.refresh_cap_hz,
        settings.quality,
        settings.keyframe_interval,
        display_target_id,
    );
    let info = stream_loop::start_streaming(params).map_err(|err| {
        session_state::update_lifecycle(app_state::SessionLifecycle::Error);
        let _ = host_log::append_log(&app_handle, format!("Session start failed: {err}"));
        err
    })?;
    session_state::update_lifecycle(app_state::SessionLifecycle::Streaming);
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
    apply_input_settings(&app_handle);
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
    apply_input_settings(&app_handle);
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

/// Older name of `set_input_settings`.
#[tauri::command]
fn set_session_input_permissions(
    app_handle: tauri::AppHandle,
    permissions: input_settings::HostInputSettings,
) -> Result<(), String> {
    set_input_settings(app_handle, permissions).map(|_| ())
}

/// What input of the active device is injected right now: the saved host switches narrowed by
/// that device's permissions. Without an active device, the host switches themselves.
fn effective_input_permissions() -> app_state::InputPermissions {
    host_transport::active_device()
        .and_then(|id| host_transport::snapshot(&id))
        .map(|link| link.effective)
        .unwrap_or_else(|| session_state::snapshot().input_permissions)
}

/// Applies the saved host switches to every device, releasing whatever a switch that is now
/// off still held down. Each device's own permissions narrow them further.
fn apply_input_settings(app_handle: &tauri::AppHandle) -> app_state::InputPermissions {
    let settings = input_settings::load_settings(app_handle);
    host_transport::apply_input_permissions(settings.effective(None));
    effective_input_permissions()
}

#[tauri::command]
fn get_input_settings(app_handle: tauri::AppHandle) -> input_settings::HostInputSettings {
    input_settings::load_settings(&app_handle)
}

#[tauri::command]
fn set_input_settings(
    app_handle: tauri::AppHandle,
    settings: input_settings::HostInputSettings,
) -> Result<input_settings::HostInputSettings, String> {
    input_settings::save_settings(&app_handle, &settings)?;
    apply_input_settings(&app_handle);
    let on_off = |enabled: bool| if enabled { "on" } else { "off" };
    let _ = host_log::append_log(
        &app_handle,
        format!(
            "Remote input: master {}, keyboard {}, touch {}, pen {}",
            on_off(settings.enable_input),
            on_off(settings.keyboard),
            on_off(settings.touch),
            on_off(settings.pen)
        ),
    );
    Ok(settings)
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct InputStatus {
    connected: bool,
    /// The saved host switches.
    settings: input_settings::HostInputSettings,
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
        settings: input_settings::load_settings(&app_handle),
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
    tauri::Builder::default()
        .setup(|app| {
            let handle = app.handle();
            let data_dir = handle
                .path_resolver()
                .app_data_dir()
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| ".".into()));
            device_store::init(&data_dir);
            profile_sync::init(&data_dir);
            // Nothing is injected until the saved switches say so.
            apply_input_settings(&handle);
            start_device_events(handle.clone());
            // Tablets on USB are looked for from here on, without the user asking.
            usb_discovery::start(&data_dir);
            // Devices set to auto-connect are dialed in the background from here on. The dial
            // waits a moment for the first look at USB, so a tablet that is known both by
            // cable and by address starts on the cable when it is plugged in.
            let auto_handle = handle.clone();
            std::thread::spawn(move || {
                usb_discovery::wait_first_round(std::time::Duration::from_secs(4));
                let started = devices::auto_connect_all();
                if started > 0 {
                    let _ = host_log::append_log(
                        &auto_handle,
                        format!("Auto-connecting {started} device(s)"),
                    );
                }
            });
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
            get_usb_settings,
            set_usb_settings,
            upsert_device,
            remove_device,
            connect_device,
            add_device,
            rename_device,
            forget_device,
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
            stop_session
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
