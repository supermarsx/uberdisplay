//! The driver-based cable routes, on top of the `usb_accessory` crate (`pc/usb-accessory`).
//!
//! - **Direct USB accessory**: finds the device on the bus, switches it into Android Open
//!   Accessory mode with the best switcher that can act on it (the USB filter driver when it
//!   is installed and answers, else the device's adb interface, which needs USB debugging and
//!   no running adb server), follows it across the re-enumeration, opens the bulk link and
//!   the session (`UDAC`/`UDAK`, then the hello), and pumps the link to a loopback listener.
//!   The connection manager dials that listener like any other route. The pump takes the
//!   control stream `FF` (heartbeat, bye) out of what the device sends and adds the host's
//!   own, so the rest of the host sees the plain protocol.
//! - **USB tethering**: a USB-backed network adapter whose gateway is the device, dialed as
//!   plain TCP.
//! - What the **Driver view** shows about the USB drivers, and the explicit actions on it.
//!
//! Nothing here stops adb, installs a driver or changes a system setting. A device's mode is
//! changed only by `open_accessory` (a connect in accessory mode) and by the two explicit
//! actions `switch_to_accessory` and `return_to_normal`.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use usb_accessory::aoa::AccessoryIdentity;
use usb_accessory::discover::{self, AndroidDevice, DeviceMode};
use usb_accessory::driver_check::{self, AccessoryDriver, DriverReport, FilterService};
use usb_accessory::link::{BulkIn, BulkOut, LinkReader, LinkShutdown, LinkWriter};
use usb_accessory::session::{
    self, ByeReason, ControlMessage, Nonce, OpenConfig, SessionReader, CONTROL_STREAM, HEARTBEAT_IDLE,
    HELLO_LEN, HELLO_VERSION, PEER_SILENCE_LIMIT,
};
use usb_accessory::switcher::kernel_filter::{
    self, DriverControl, FilterConfig, FilterDevice, FilterMode, LogLevel, PreferredMode, ALLOW_LIST_MAX,
};
use usb_accessory::switcher::{self, Availability};
use usb_accessory::tether::{self, TetherLink, UnboundTether};
use usb_accessory::usb::{self, SystemUsb};

use crate::event_log;
use crate::usb_transport::{ModeAvailability, UsbMode, UsbRoute, UsbRouteError, REASON_UNREACHABLE};

/// What the user is told when an adb server keeps the accessory switch from the device.
pub const ADB_HOLDS_DEVICE: &str = "adb is holding the device; the debugging bridge mode is the working choice.";

/// Setting this environment variable to `1` keeps the host from ever changing a device's USB
/// mode: accessory mode then works only for a device that is already in it.
pub const NO_SWITCH_ENV: &str = "UBERDISPLAY_NO_USB_SWITCH";

/// Whether this process may change a device's USB mode. Never in unit tests, which run on
/// machines with real devices attached.
fn switching_allowed() -> Result<(), String> {
    if cfg!(test) {
        return Err("Switching a device's USB mode is disabled in tests.".to_string());
    }
    if std::env::var(NO_SWITCH_ENV).is_ok_and(|value| value.trim() == "1") {
        return Err(format!("Switching a device's USB mode is disabled ({NO_SWITCH_ENV}=1)."));
    }
    Ok(())
}

fn unreachable(message: impl Into<String>) -> UsbRouteError {
    UsbRouteError { message: message.into(), code: REASON_UNREACHABLE, fatal: false }
}

// ---------------------------------------------------------------------------------------------
// What is on the bus and which drivers are in place
// ---------------------------------------------------------------------------------------------

/// One read-only look at the USB bus, the drivers and the network adapters.
#[derive(Debug, Clone)]
pub struct Facts {
    pub devices: Vec<AndroidDevice>,
    /// Why the bus could not be read, when it could not.
    pub enumerate_error: Option<String>,
    /// Per device (same order): each switcher of this platform, best first, and whether it
    /// can act on the device now.
    pub switchers: Vec<Vec<(&'static str, Availability)>>,
    pub report: DriverReport,
    pub tethers: Vec<TetherLink>,
    /// Tethering functions on the bus with no working driver (Code 28 and the like).
    pub unbound_tethers: Vec<UnboundTether>,
}

fn gather() -> Facts {
    let (devices, enumerate_error) = match discover::list_android(&SystemUsb) {
        Ok(devices) => (devices, None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };
    let all = switcher::platform_switchers();
    let switchers = devices
        .iter()
        .map(|device| all.iter().map(|switcher| (switcher.name(), switcher.availability(device))).collect())
        .collect();
    Facts {
        devices,
        enumerate_error,
        switchers,
        report: driver_check::check(),
        tethers: tether::detect().unwrap_or_default(),
        unbound_tethers: tether::detect_unbound(),
    }
}

/// How old the cached look may be before a new one is started.
const FACTS_TTL: Duration = Duration::from_secs(3);

static FACTS: Mutex<Option<(Instant, Arc<Facts>)>> = Mutex::new(None);
static REFRESHING: AtomicBool = AtomicBool::new(false);

fn store(facts: Facts) -> Arc<Facts> {
    let facts = Arc::new(facts);
    *FACTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((Instant::now(), facts.clone()));
    facts
}

/// A fresh look, made on the calling thread. For the dialing thread and explicit commands.
pub fn facts_now() -> Arc<Facts> {
    store(gather())
}

/// The last look, without waiting: `None` until the first one is done. A look older than a
/// few seconds starts a new one in the background. For the views, which are built often.
pub fn facts_cached() -> Option<Arc<Facts>> {
    let cached = FACTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    let stale = cached.as_ref().map_or(true, |(at, _)| at.elapsed() >= FACTS_TTL);
    if stale && !REFRESHING.swap(true, Ordering::SeqCst) {
        thread::spawn(|| {
            let before = facts_cached_quiet();
            let after = store(gather());
            REFRESHING.store(false, Ordering::SeqCst);
            // The views show what is available; tell them when that changed.
            let changed = before.map_or(true, |before| {
                before.devices != after.devices
                    || before.switchers != after.switchers
                    || before.report != after.report
                    || before.tethers != after.tethers
                    || before.unbound_tethers != after.unbound_tethers
            });
            if changed {
                crate::host_transport::notify_changed();
            }
        });
    }
    cached.map(|(_, facts)| facts)
}

fn facts_cached_quiet() -> Option<Arc<Facts>> {
    FACTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref().map(|(_, facts)| facts.clone())
}

/// The device a serial means: that one, or without a serial the only Android device attached.
fn pick<'a>(devices: &'a [AndroidDevice], serial: Option<&str>) -> Result<(usize, &'a AndroidDevice), String> {
    let found = match serial.map(str::trim).filter(|serial| !serial.is_empty()) {
        Some(serial) => discover::select(devices, serial, None).map_err(|error| match error {
            discover::SelectError::NotFound => format!("No Android device with serial {serial} is attached over USB."),
            other => format!("The device {serial} could not be selected: {other}."),
        })?,
        None => {
            let mut with_serial = devices.iter().filter(|device| device.serial().is_some());
            match (with_serial.next(), with_serial.next()) {
                (Some(device), None) => device,
                (None, _) => return Err("No Android device is attached over USB.".to_string()),
                _ => return Err("Several Android devices are attached over USB; choose one.".to_string()),
            }
        }
    };
    let index = devices.iter().position(|device| std::ptr::eq(device, found)).unwrap_or(0);
    Ok((index, found))
}

fn switcher_label(name: &str) -> &'static str {
    match name {
        "kernel_filter" => "the USB filter driver",
        "adb_interface" => "the device's adb interface",
        _ => "a direct USB request",
    }
}

fn sentence(text: &str) -> String {
    let text = text.trim().trim_end_matches('.');
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => format!("{}{}.", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// Whether the accessory mode can be used for a device right now, and by which switcher, or
/// exactly what is missing. Pure: everything it looks at is passed in.
pub fn accessory_availability(
    device: Option<&AndroidDevice>,
    switchers: &[(&'static str, Availability)],
    driver: &AccessoryDriver,
    adb_server_pids: &[u32],
) -> ModeAvailability {
    let no = |note: String| ModeAvailability { available: false, note };
    let Some(device) = device else {
        return no("The device is not attached over USB.".to_string());
    };
    if device.serial().is_none() {
        return no("The device reports no serial number, so it cannot be followed into accessory mode.".to_string());
    }
    if device.mode.is_accessory() {
        return match driver {
            AccessoryDriver::Missing { .. } => no(
                "The device is in accessory mode, but no WinUSB driver is bound to its accessory interface.".to_string(),
            ),
            _ => ModeAvailability {
                available: true,
                note: "The device is already in accessory mode.".to_string(),
            },
        };
    }
    if let Some((name, _)) = switchers.iter().find(|(_, availability)| *availability == Availability::Ready) {
        if matches!(driver, AccessoryDriver::Unknown | AccessoryDriver::Missing { .. }) {
            return no(format!(
                "The device can be switched through {}, but no WinUSB driver is bound to the accessory interface on this PC.",
                switcher_label(name)
            ));
        }
        return ModeAvailability {
            available: true,
            note: format!("Switches the device into accessory mode through {}.", switcher_label(name)),
        };
    }
    // Nothing can switch it: say what each way lacks.
    let mut parts: Vec<String> = Vec::new();
    for (name, availability) in switchers {
        let Availability::Unavailable(why) = availability else { continue };
        match *name {
            "kernel_filter" => parts.push(format!("USB filter driver: {}", sentence(why))),
            "adb_interface" if device.mode.has_debugging() && !adb_server_pids.is_empty() => {
                parts.push(sentence(ADB_HOLDS_DEVICE));
            }
            "adb_interface" => parts.push(format!("adb interface: {}", sentence(why))),
            _ => parts.push(sentence(why)),
        }
    }
    if parts.is_empty() {
        parts.push("This system has no way of switching the device.".to_string());
    }
    no(parts.join(" "))
}

fn accessory_availability_in(facts: &Facts, serial: Option<&str>) -> ModeAvailability {
    if let Some(error) = &facts.enumerate_error {
        return ModeAvailability { available: false, note: format!("The USB bus could not be read: {}", sentence(error)) };
    }
    match pick(&facts.devices, serial) {
        Ok((index, device)) => accessory_availability(
            Some(device),
            facts.switchers.get(index).map_or(&[][..], Vec::as_slice),
            &facts.report.accessory,
            &facts.report.adb_server_pids,
        ),
        Err(why) => ModeAvailability { available: false, note: why },
    }
}

/// The accessory mode on this host as a whole, for the list of modes: available when it is
/// for at least one attached device; with one device attached the note is that device's.
pub fn accessory_overview() -> ModeAvailability {
    let general = "Works without USB debugging through the USB filter driver, or with USB debugging while no adb server is running.";
    let Some(facts) = facts_cached() else {
        return ModeAvailability { available: false, note: "Checking the USB bus.".to_string() };
    };
    let reports: Vec<ModeAvailability> = facts
        .devices
        .iter()
        .filter_map(|device| device.serial())
        .map(|serial| accessory_availability_in(&facts, Some(serial)))
        .collect();
    match reports.as_slice() {
        [] => ModeAvailability { available: false, note: format!("No Android device is attached over USB. {general}") },
        [only] => only.clone(),
        many => ModeAvailability {
            available: many.iter().any(|report| report.available),
            note: general.to_string(),
        },
    }
}

/// The accessory mode for the device with that serial (`None`: the only one attached), from
/// the last look at the bus. Before the first look is done it reports "checking".
pub fn accessory_availability_for(serial: Option<&str>) -> ModeAvailability {
    match facts_cached() {
        Some(facts) => accessory_availability_in(&facts, serial),
        None => ModeAvailability { available: false, note: "Checking the USB bus.".to_string() },
    }
}

// ---------------------------------------------------------------------------------------------
// The pump: accessory link <-> loopback socket
// ---------------------------------------------------------------------------------------------

/// How long the pump waits for the connection manager to dial its listener.
const ACCEPT_TIMEOUT: Duration = Duration::from_secs(10);
/// How often blocked reads look at the clock.
const POLL: Duration = Duration::from_millis(200);

/// A running pump. Dropping the handle does not stop it; `stop` does.
pub struct PumpHandle {
    /// Where the connection manager dials.
    pub local_addr: SocketAddr,
    done: Arc<AtomicBool>,
    stop: Arc<dyn Fn(ByeReason) + Send + Sync>,
}

impl PumpHandle {
    /// Ends the session on purpose: a bye to the device, then both ends are closed.
    pub fn stop(&self, reason: ByeReason) {
        (self.stop)(reason)
    }

    pub fn is_done(&self) -> bool {
        self.done.load(Ordering::SeqCst)
    }
}

const SILENT: &str = "The device was silent on the accessory link for 5 seconds.";

/// Fills `buf` from the link, looking at the clock whenever a read times out.
fn read_full<R: Read>(reader: &mut R, buf: &mut [u8], done: &AtomicBool, last_received: &mut Instant) -> Result<(), &'static str> {
    let mut at = 0;
    while at < buf.len() {
        if done.load(Ordering::SeqCst) {
            return Err("closed");
        }
        match reader.read(&mut buf[at..]) {
            Ok(0) => return Err("The accessory link closed."),
            Ok(count) => {
                at += count;
                *last_received = Instant::now();
            }
            Err(error)
                if matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) =>
            {
                if last_received.elapsed() >= PEER_SILENCE_LIMIT {
                    return Err(SILENT);
                }
            }
            Err(_) => return Err("The accessory link failed."),
        }
    }
    Ok(())
}

/// Starts pumping an opened accessory session to a new loopback listener.
///
/// Device to host: chunks on stream `00` and `01` are passed on unchanged; control chunks on
/// stream `FF` are taken out (a heartbeat is dropped, a bye ends the session); any other
/// stream id means the framing is lost and ends the session. Host to device: the hello the
/// connection manager writes first is taken out (the session start already sent it), whole
/// chunks are passed on, and a heartbeat is written between chunks whenever nothing was
/// written for a second. A device that is silent for five seconds ends the session.
/// `on_end` runs once, with the reason, when the pump stops for any reason.
pub fn start_pump<I, O>(
    mut reader: SessionReader<LinkReader<I>>,
    writer: LinkWriter<O>,
    shutdown: LinkShutdown,
    on_end: impl FnOnce(&str) + Send + 'static,
) -> io::Result<PumpHandle>
where
    I: BulkIn + 'static,
    O: BulkOut + 'static,
{
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let local_addr = listener.local_addr()?;
    listener.set_nonblocking(true)?;
    reader.get_mut().set_read_timeout(Some(POLL));

    let done = Arc::new(AtomicBool::new(false));
    let writer = Arc::new(Mutex::new(writer));
    let socket_slot: Arc<Mutex<Option<TcpStream>>> = Arc::new(Mutex::new(None));
    let on_end: Mutex<Option<Box<dyn FnOnce(&str) + Send>>> = Mutex::new(Some(Box::new(on_end)));

    let finish: Arc<dyn Fn(&str) + Send + Sync> = {
        let done = done.clone();
        let socket_slot = socket_slot.clone();
        Arc::new(move |reason: &str| {
            if done.swap(true, Ordering::SeqCst) {
                return;
            }
            shutdown.shutdown();
            if let Some(socket) = socket_slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take() {
                let _ = socket.shutdown(Shutdown::Both);
            }
            if let Some(callback) = on_end.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take() {
                callback(reason);
            }
        })
    };
    // A bye, when the link can still carry one, then the end.
    let bye_and_finish: Arc<dyn Fn(ByeReason, &str) + Send + Sync> = {
        let done = done.clone();
        let writer = writer.clone();
        let finish = finish.clone();
        Arc::new(move |bye: ByeReason, reason: &str| {
            if !done.load(Ordering::SeqCst) {
                let mut writer = writer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let _ = session::send_bye(&mut *writer, bye);
            }
            finish(reason);
        })
    };
    let stop: Arc<dyn Fn(ByeReason) + Send + Sync> = {
        let bye_and_finish = bye_and_finish.clone();
        Arc::new(move |bye: ByeReason| bye_and_finish(bye, "The host closed the route."))
    };

    let thread_done = done.clone();
    thread::spawn(move || {
        let done = thread_done;
        let heartbeat = ControlMessage::Heartbeat.encode();
        let mut last_sent = Instant::now();
        let send_heartbeat = |last_sent: &mut Instant| -> bool {
            if last_sent.elapsed() < HEARTBEAT_IDLE {
                return true;
            }
            let mut writer = writer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            *last_sent = Instant::now();
            writer.write_all(&heartbeat).is_ok()
        };

        // The connection manager dials at once; until then the session is kept alive.
        let deadline = Instant::now() + ACCEPT_TIMEOUT;
        let socket = loop {
            if done.load(Ordering::SeqCst) {
                return;
            }
            match listener.accept() {
                Ok((socket, peer)) if peer.ip().is_loopback() => break socket,
                Ok(_) => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                Err(_) => return bye_and_finish(ByeReason::Normal, "The loopback listener failed."),
            }
            if Instant::now() >= deadline {
                return bye_and_finish(ByeReason::Normal, "The route was not used.");
            }
            if !send_heartbeat(&mut last_sent) {
                return finish("The accessory link failed.");
            }
            thread::sleep(Duration::from_millis(10));
        };
        drop(listener);
        let prepared = socket
            .set_nonblocking(false)
            .and_then(|_| socket.set_nodelay(true))
            .and_then(|_| socket.set_read_timeout(Some(POLL)))
            .and_then(|_| Ok((socket.try_clone()?, socket.try_clone()?)));
        let Ok((mut to_host, for_close)) = prepared else {
            return bye_and_finish(ByeReason::Normal, "The loopback socket failed.");
        };
        *socket_slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(for_close);
        if done.load(Ordering::SeqCst) {
            let _ = socket.shutdown(Shutdown::Both);
            return;
        }

        // Device to host.
        {
            let done = done.clone();
            let finish = finish.clone();
            let bye_and_finish = bye_and_finish.clone();
            thread::spawn(move || {
                let mut last_received = Instant::now();
                loop {
                    let mut header = [0u8; 3];
                    let mut body = Vec::new();
                    let read = read_full(&mut reader, &mut header, &done, &mut last_received).and_then(|_| {
                        // A stream id the protocol does not have: do not wait for its "body".
                        if matches!(header[0], 0 | 1 | CONTROL_STREAM) {
                            body.resize(u16::from_le_bytes([header[1], header[2]]) as usize, 0);
                        }
                        read_full(&mut reader, &mut body, &done, &mut last_received)
                    });
                    match read {
                        Ok(()) => {}
                        Err(SILENT) => return bye_and_finish(ByeReason::PeerSilent, SILENT),
                        Err(reason) => return finish(reason),
                    }
                    match header[0] {
                        CONTROL_STREAM => {
                            if let Some(ControlMessage::Bye(_)) = ControlMessage::parse(CONTROL_STREAM, &body) {
                                return finish("The device ended the session.");
                            }
                        }
                        0 | 1 => {
                            if to_host.write_all(&header).and_then(|_| to_host.write_all(&body)).is_err() {
                                return bye_and_finish(ByeReason::Normal, "The host closed the route.");
                            }
                        }
                        _ => {
                            return bye_and_finish(
                                ByeReason::ProtocolError,
                                "The device sent data the host could not read on the accessory link.",
                            )
                        }
                    }
                }
            });
        }

        // Host to device.
        let mut socket = socket;
        let hello = session::encode_hello(HELLO_VERSION);
        let mut hello_seen = 0usize;
        let mut pending: Vec<u8> = Vec::new();
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            if done.load(Ordering::SeqCst) {
                return;
            }
            match socket.read(&mut buffer) {
                Ok(0) => return bye_and_finish(ByeReason::Normal, "The host closed the route."),
                Ok(count) => pending.extend_from_slice(&buffer[..count]),
                Err(error)
                    if matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
                Err(_) => return bye_and_finish(ByeReason::Normal, "The host closed the route."),
            }
            if hello_seen < HELLO_LEN && !pending.is_empty() {
                let take = pending.len().min(HELLO_LEN - hello_seen);
                if pending[..take] != hello[hello_seen..hello_seen + take] {
                    return bye_and_finish(ByeReason::ProtocolError, "The host did not start the route with its hello.");
                }
                pending.drain(..take);
                hello_seen += take;
            }
            if hello_seen == HELLO_LEN {
                // Whole chunks only, so a heartbeat never lands inside one.
                let mut whole = 0;
                while pending.len() - whole >= 3 {
                    let length = u16::from_le_bytes([pending[whole + 1], pending[whole + 2]]) as usize;
                    if pending.len() - whole < 3 + length {
                        break;
                    }
                    whole += 3 + length;
                }
                if whole > 0 {
                    let written = {
                        let mut writer = writer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        writer.write_all(&pending[..whole])
                    };
                    if written.is_err() {
                        return finish("The accessory link failed.");
                    }
                    last_sent = Instant::now();
                    pending.drain(..whole);
                }
            }
            if !send_heartbeat(&mut last_sent) {
                return finish("The accessory link failed.");
            }
        }
    });

    Ok(PumpHandle { local_addr, done, stop })
}

// ---------------------------------------------------------------------------------------------
// Direct USB accessory
// ---------------------------------------------------------------------------------------------

struct AccessoryRoute {
    route: UsbRoute,
    pump: PumpHandle,
}

static ACCESSORY_ROUTES: Mutex<Option<HashMap<String, AccessoryRoute>>> = Mutex::new(None);

fn with_accessory_routes<T>(action: impl FnOnce(&mut HashMap<String, AccessoryRoute>) -> T) -> T {
    let mut guard = ACCESSORY_ROUTES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action(guard.get_or_insert_with(HashMap::new))
}

/// The identity the device's accessory filter matches, with this host's name as the serial.
fn accessory_identity() -> AccessoryIdentity {
    let host = crate::host_identity::current();
    let named = AccessoryIdentity::uberdisplay(&host.name);
    if named.validate().is_ok() {
        named
    } else {
        AccessoryIdentity::uberdisplay(&host.host_id)
    }
}

fn open_link_patiently(device: &AndroidDevice) -> Result<usb::UsbLink, String> {
    // Windows binds the driver a moment after the device re-enumerates.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match usb::open_link(device) {
            Ok(link) => return Ok(link),
            Err(error @ (usb::OpenError::Busy(_) | usb::OpenError::PermissionDenied(_))) => {
                return Err(format!("The accessory link could not be opened: {}", sentence(&error.to_string())))
            }
            Err(error) if Instant::now() >= deadline => {
                return Err(match error {
                    usb::OpenError::NoDriver(detail) => format!(
                        "No WinUSB driver is bound to the device's accessory interface ({}).",
                        detail.trim_end_matches('.')
                    ),
                    other => format!("The accessory link could not be opened: {}", sentence(&other.to_string())),
                })
            }
            Err(_) => thread::sleep(Duration::from_millis(250)),
        }
    }
}

/// Makes the accessory route of `owner` to the device with that serial: switch if needed,
/// open the link and the session, start the pump. Blocking; runs on the dialing thread.
pub fn open_accessory(owner: &str, serial: Option<&str>, device_port: u16) -> Result<UsbRoute, UsbRouteError> {
    close_accessory(owner);
    let facts = facts_now();
    let availability = accessory_availability_in(&facts, serial);
    if !availability.available {
        return Err(unreachable(format!("Direct USB accessory cannot be used: {}", availability.note)));
    }
    let (_, device) = pick(&facts.devices, serial).map_err(unreachable)?;
    let device = device.clone();
    let device_serial = device.serial().unwrap_or_default().to_string();

    let accessory = if device.mode.is_accessory() {
        device
    } else {
        switching_allowed().map_err(unreachable)?;
        let all = switcher::platform_switchers();
        let chosen = all
            .iter()
            .find(|switcher| switcher.availability(&device) == Availability::Ready)
            .ok_or_else(|| unreachable("No way of switching the device into accessory mode is available any more."))?;
        event_log::info(
            Some(owner),
            "usb.accessorySwitch",
            format!("Switching {device_serial} into accessory mode through {}.", switcher_label(chosen.name())),
        );
        switcher::switch_and_wait(chosen.as_ref(), &SystemUsb, &device, &accessory_identity(), switcher::REENUMERATION_TIMEOUT)
            .map_err(|error| {
                unreachable(match error {
                    switcher::SwitchError::AdbServerRunning { .. } => ADB_HOLDS_DEVICE.to_string(),
                    other => format!("The device could not be switched into accessory mode: {}", sentence(&other.to_string())),
                })
            })?
    };

    let link = open_link_patiently(&accessory).map_err(unreachable)?;
    let (reader, mut writer, shutdown) = link.split();
    let nonce = Nonce::random().map_err(|error| unreachable(format!("No random numbers: {error}")))?;
    let (reader, report) = match session::open(reader, &mut writer, nonce, OpenConfig::default()) {
        Ok(opened) => opened,
        Err(failure) => {
            shutdown.shutdown();
            return Err(unreachable(format!(
                "UberDisplay on the device did not answer on the accessory link ({}). Open the app on the device.",
                failure.error.to_string().trim_end_matches('.')
            )));
        }
    };
    let end_owner = owner.to_string();
    let pump = start_pump(reader, writer, shutdown, move |reason| {
        event_log::info(Some(&end_owner), "usb.accessoryClosed", format!("The accessory route closed: {reason}"));
    })
    .map_err(|error| unreachable(format!("The loopback listener for the accessory route could not be opened: {error}")))?;
    event_log::info(
        Some(owner),
        "usb.accessoryOpen",
        format!(
            "Accessory session open with {device_serial} ({} preamble(s), {} stale byte(s) dropped).",
            report.preambles_sent, report.stale_bytes
        ),
    );
    let route = UsbRoute {
        mode: UsbMode::Accessory,
        serial: device_serial,
        local_addr: pump.local_addr,
        device_port,
    };
    with_accessory_routes(|routes| routes.insert(owner.to_string(), AccessoryRoute { route: route.clone(), pump }));
    Ok(route)
}

pub fn accessory_route_of(owner: &str) -> Option<UsbRoute> {
    with_accessory_routes(|routes| {
        if routes.get(owner).is_some_and(|held| held.pump.is_done()) {
            routes.remove(owner);
        }
        routes.get(owner).map(|held| held.route.clone())
    })
}

/// Ends the accessory session `owner` holds (a bye, then the link is closed). The device
/// stays in accessory mode: only unplugging, or the filter driver, takes it out.
pub fn close_accessory(owner: &str) -> bool {
    match with_accessory_routes(|routes| routes.remove(owner)) {
        Some(held) => {
            let was_live = !held.pump.is_done();
            held.pump.stop(ByeReason::Normal);
            was_live
        }
        None => false,
    }
}

// ---------------------------------------------------------------------------------------------
// USB tethering
// ---------------------------------------------------------------------------------------------

pub const NO_TETHER: &str = "No USB tethering adapter is up. Switch USB tethering on on the device.";

/// What is known about the device on a tethering adapter, for matching it to a saved device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Heard {
    /// The device id it announced (32 hex digits).
    pub device_id: String,
    /// The TCP port it announced.
    pub port: u16,
}

/// Where to dial a device over USB tethering, from the adapters and what was heard on each
/// (`heard`, per link). In this order: the adapter whose USB serial is the device's; the
/// adapter on which the device with `device_uid` answered; the only adapter that is up, when
/// the system cannot say whose it is and nothing heard on it says it is another device. The
/// port is the one the device announced on that adapter, else `port`. Answers the address
/// and the device's serial (or the adapter's name when no serial is known).
pub fn tether_target_for(
    links: &[TetherLink],
    heard: impl Fn(&TetherLink) -> Option<Heard>,
    serial: Option<&str>,
    device_uid: Option<&str>,
    port: u16,
) -> Result<(SocketAddr, String), String> {
    let usable: Vec<(&TetherLink, SocketAddr, Option<Heard>)> = links
        .iter()
        .filter_map(|link| link.dial_target(port).map(|target| (link, target, heard(link))))
        .collect();
    if usable.is_empty() {
        return Err(NO_TETHER.to_string());
    }
    let serial = serial.map(str::trim).filter(|serial| !serial.is_empty());
    let uid = device_uid.map(str::trim).filter(|uid| !uid.is_empty());
    let at = |target: &SocketAddr, heard: &Option<Heard>| match heard {
        Some(heard) if heard.port != 0 => SocketAddr::new(target.ip(), heard.port),
        _ => *target,
    };
    let named = |link: &TetherLink| link.usb_serial.clone().unwrap_or_else(|| link.interface.clone());
    if let Some(serial) = serial {
        if let Some((_, target, heard)) = usable.iter().find(|(link, _, _)| link.usb_serial.as_deref() == Some(serial)) {
            return Ok((at(target, heard), serial.to_string()));
        }
    }
    if let Some(uid) = uid {
        let mine = |heard: &Option<Heard>| heard.as_ref().is_some_and(|heard| heard.device_id.eq_ignore_ascii_case(uid));
        if let Some((link, target, heard)) = usable.iter().find(|(_, _, heard)| mine(heard)) {
            return Ok((at(target, heard), serial.map(str::to_string).unwrap_or_else(|| named(link))));
        }
    }
    // Another device answered on it: never dial it for this one.
    let someone_else = |heard: &Option<Heard>| match (heard, uid) {
        (Some(heard), Some(uid)) => !heard.device_id.eq_ignore_ascii_case(uid),
        _ => false,
    };
    if let Some(serial) = serial {
        // The system did not say whose adapter it is: take it only when it is the only one.
        let unnamed: Vec<_> = usable.iter().filter(|(link, _, _)| link.usb_serial.is_none()).collect();
        return match (unnamed.as_slice(), usable.len()) {
            ([(_, target, heard)], 1) if !someone_else(heard) => Ok((at(target, heard), serial.to_string())),
            _ => Err(format!("No USB tethering adapter belongs to the device {serial}.")),
        };
    }
    match usable.as_slice() {
        [(_, _, heard)] if someone_else(heard) => Err("The device on the USB tethering adapter is another device.".to_string()),
        [(link, target, heard)] => Ok((at(target, heard), named(link))),
        _ => Err("Several USB tethering adapters are up; choose the device by its serial.".to_string()),
    }
}

/// `tether_target_for` without anything heard: the adapter by serial, else the only one.
pub fn tether_target(links: &[TetherLink], serial: Option<&str>, port: u16) -> Result<(SocketAddr, String), String> {
    tether_target_for(links, |_| None, serial, None, port)
}

/// What the device announced on that link, from the announcement watch.
fn heard_on(link: &TetherLink) -> Option<Heard> {
    crate::tether_beacon::heard_on(link).map(|announcement| Heard { device_id: announcement.device_id, port: announcement.port })
}

/// "No USB tethering adapter is up" made precise when the device's tethering function is on
/// the bus without a driver (Code 28): that is the reason, and the Driver view has the fix.
pub fn unbound_note(unbound: &[UnboundTether], serial: Option<&str>) -> Option<String> {
    let serial = serial.map(str::trim).filter(|serial| !serial.is_empty());
    let hit = unbound.iter().find(|entry| match (serial, entry.usb_serial.as_deref()) {
        (Some(wanted), Some(found)) => wanted == found,
        _ => true,
    })?;
    Some(if hit.problem == tether::PROBLEM_NO_DRIVER {
        format!(
            "USB tethering is on, but Windows has no driver for the device's {} network function (Code 28). \
             Install it from the Driver view, then this mode works.",
            hit.kind
        )
    } else {
        format!(
            "USB tethering is on, but the device's {} network function does not work on this PC (device manager code {}). \
             See the Driver view.",
            hit.kind, hit.problem
        )
    })
}

/// "1.5 Gbit/s", "480 Mbit/s".
pub fn speed_text(bps: u64) -> String {
    if bps >= 1_000_000_000 {
        let tenths = bps / 100_000_000;
        if tenths % 10 == 0 { format!("{} Gbit/s", tenths / 10) } else { format!("{}.{} Gbit/s", tenths / 10, tenths % 10) }
    } else if bps >= 1_000_000 {
        format!("{} Mbit/s", bps / 1_000_000)
    } else {
        format!("{} kbit/s", (bps / 1_000).max(1))
    }
}

/// USB tethering for the device with that serial, from the last look at the adapters.
pub fn tether_availability_for(serial: Option<&str>, port: u16) -> ModeAvailability {
    let Some(facts) = facts_cached() else {
        return ModeAvailability { available: false, note: "Checking the network adapters.".to_string() };
    };
    match tether_target_for(&facts.tethers, heard_on, serial, None, port) {
        Ok((target, _)) => {
            let link = facts.tethers.iter().find(|link| link.dial_target(port).is_some_and(|at| at.ip() == target.ip()));
            let speed = link.and_then(|link| link.link_speed_bps).map(|bps| format!(", link {}", speed_text(bps))).unwrap_or_default();
            let who = link.and_then(|link| crate::tether_beacon::heard_on(link)).map(|heard| {
                if heard.name.is_empty() { " and the device answered".to_string() } else { format!(" and {} answered", heard.name) }
            });
            ModeAvailability {
                available: true,
                note: format!(
                    "A USB tethering adapter is up{}; the device is at {}, port {}{speed}.",
                    who.unwrap_or_default(),
                    target.ip(),
                    target.port()
                ),
            }
        }
        Err(why) if why == NO_TETHER => ModeAvailability {
            available: false,
            note: unbound_note(&facts.unbound_tethers, serial).unwrap_or(why),
        },
        Err(why) => ModeAvailability { available: false, note: why },
    }
}

/// Whether a USB mode other than the debugging bridge can reach the device with that serial
/// right now: its tethering adapter is up, or the accessory mode is available for it. From the
/// last look, without waiting. A device on the cable that nothing can reach (debugging off, no
/// tethering, no accessory way) does not count, so a device that is only charging keeps its
/// Wi-Fi route.
pub fn reachable_on_cable(serial: &str) -> bool {
    let Some(facts) = facts_cached() else { return false };
    reachable_in(&facts, serial)
}

fn reachable_in(facts: &Facts, serial: &str) -> bool {
    let tethered = facts.tethers.iter().any(|link| link.usb_serial.as_deref() == Some(serial) && link.dial_target(1).is_some());
    tethered || (facts.devices.iter().any(|device| device.serial() == Some(serial)) && accessory_availability_in(facts, Some(serial)).available)
}

/// How one USB mode can reach a device listed under Available devices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeReach {
    pub mode: UsbMode,
    pub label: &'static str,
    pub available: bool,
    pub note: String,
}

/// A device on the cable that adb does not list (USB debugging off, or adb missing), or that
/// answered over USB tethering, and is not saved yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CableOnlyView {
    /// `cable:<serial>`, or `tether:<device id>` when the system gave no serial.
    pub id: String,
    /// The USB serial: what Add saves, as the debugging bridge would.
    pub serial: Option<String>,
    pub name: String,
    /// `04e8:6860`, when the device is seen on the bus.
    pub usb_id: Option<String>,
    /// `normal`, `normalDebugging`, `accessory` or `accessoryDebugging`, when on the bus.
    pub usb_state: Option<&'static str>,
    /// The device id it announced over tethering, when it did.
    pub announced_device_id: Option<String>,
    /// Where it answered over tethering.
    pub tether_address: Option<String>,
    pub tether_port: Option<u16>,
    pub link_speed_bps: Option<u64>,
    /// Accessory, tethering, debugging bridge: which can reach it now and why not.
    pub modes: Vec<ModeReach>,
    /// One plain line: which modes can reach it.
    pub status: String,
    /// At least one mode can reach it now.
    pub reachable: bool,
}

/// One announcement heard over tethering, as `cable_only_views` needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TetherHeard {
    pub serial: Option<String>,
    pub device_id: String,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub link_speed_bps: Option<u64>,
}

fn reach_status(modes: &[ModeReach]) -> String {
    let can: Vec<&str> = modes.iter().filter(|mode| mode.available).map(|mode| mode.label).collect();
    if can.is_empty() {
        "No USB mode can reach it yet: switch on USB tethering or USB debugging on the device, or set up the direct accessory mode in the Driver view.".to_string()
    } else {
        format!("Can connect with: {}.", can.join(", "))
    }
}

/// The devices to offer under Available devices that adb does not list. `adb_serials` are
/// the serials adb lists (offered by the debugging bridge's own rows); `saved` says whether a
/// serial or a device id belongs to a saved device (not offered again). Pure.
pub fn cable_only_views(
    facts: &Facts,
    heard: &[TetherHeard],
    adb_serials: &[String],
    saved: impl Fn(Option<&str>, Option<&str>) -> bool,
) -> Vec<CableOnlyView> {
    let mut views: Vec<CableOnlyView> = Vec::new();
    let adb_note = "USB debugging is off, or adb does not list the device.".to_string();
    for (index, device) in facts.devices.iter().enumerate() {
        let Some(serial) = device.serial() else { continue };
        if adb_serials.iter().any(|listed| listed == serial) {
            continue;
        }
        let heard_here = heard.iter().find(|entry| entry.serial.as_deref() == Some(serial));
        if saved(Some(serial), heard_here.map(|entry| entry.device_id.as_str())) {
            continue;
        }
        let accessory = accessory_availability(
            Some(device),
            facts.switchers.get(index).map_or(&[][..], Vec::as_slice),
            &facts.report.accessory,
            &facts.report.adb_server_pids,
        );
        let tether = match tether_target_for(&facts.tethers, |_| None, Some(serial), None, 1445) {
            Ok((target, _)) if facts.tethers.iter().any(|link| link.usb_serial.as_deref() == Some(serial)) => ModeAvailability {
                available: true,
                note: format!("The device's tethering adapter is up; it is at {}.", target.ip()),
            },
            _ => ModeAvailability {
                available: false,
                note: unbound_note(&facts.unbound_tethers, Some(serial)).unwrap_or_else(|| "USB tethering is off on the device.".to_string()),
            },
        };
        let modes = vec![
            ModeReach { mode: UsbMode::Accessory, label: UsbMode::Accessory.label(), available: accessory.available, note: accessory.note },
            ModeReach { mode: UsbMode::Tether, label: UsbMode::Tether.label(), available: tether.available, note: tether.note },
            ModeReach { mode: UsbMode::Adb, label: UsbMode::Adb.label(), available: false, note: adb_note.clone() },
        ];
        let name = heard_here
            .map(|entry| entry.name.clone())
            .filter(|name| !name.is_empty())
            .or_else(|| device.device.product.clone())
            .or_else(|| device.device.manufacturer.clone())
            .unwrap_or_else(|| format!("Device {serial}"));
        views.push(CableOnlyView {
            id: format!("cable:{serial}"),
            serial: Some(serial.to_string()),
            name,
            usb_id: Some(format!("{:04x}:{:04x}", device.device.vendor_id, device.device.product_id)),
            usb_state: Some(mode_names(device.mode).0),
            announced_device_id: heard_here.map(|entry| entry.device_id.clone()),
            tether_address: heard_here.map(|entry| entry.address.clone()),
            tether_port: heard_here.map(|entry| entry.port),
            link_speed_bps: heard_here.and_then(|entry| entry.link_speed_bps),
            status: reach_status(&modes),
            reachable: modes.iter().any(|mode| mode.available),
            modes,
        });
    }
    // Answered over tethering but not seen on the bus as an Android device (another vendor
    // id, or a serial the system did not give).
    for entry in heard {
        let known = entry.serial.as_deref().is_some_and(|serial| {
            adb_serials.iter().any(|listed| listed == serial) || views.iter().any(|view| view.serial.as_deref() == Some(serial))
        });
        if known || saved(entry.serial.as_deref(), Some(&entry.device_id)) {
            continue;
        }
        let modes = vec![
            ModeReach { mode: UsbMode::Accessory, label: UsbMode::Accessory.label(), available: false, note: "The device is not seen on the USB bus.".to_string() },
            ModeReach {
                mode: UsbMode::Tether,
                label: UsbMode::Tether.label(),
                available: true,
                note: format!("The device answered over USB tethering at {}, port {}.", entry.address, entry.port),
            },
            ModeReach { mode: UsbMode::Adb, label: UsbMode::Adb.label(), available: false, note: adb_note.clone() },
        ];
        views.push(CableOnlyView {
            id: entry.serial.as_ref().map_or_else(|| format!("tether:{}", entry.device_id), |serial| format!("cable:{serial}")),
            serial: entry.serial.clone(),
            name: if entry.name.is_empty() { "Device on USB tethering".to_string() } else { entry.name.clone() },
            usb_id: None,
            usb_state: None,
            announced_device_id: Some(entry.device_id.clone()),
            tether_address: Some(entry.address.clone()),
            tether_port: Some(entry.port),
            link_speed_bps: entry.link_speed_bps,
            status: reach_status(&modes),
            reachable: true,
            modes,
        });
    }
    views
}

/// What was heard over tethering right now, for `cable_only_views`.
pub fn tether_heard() -> Vec<TetherHeard> {
    crate::tether_beacon::peers()
        .into_iter()
        .filter_map(|peer| {
            let announcement = peer.announcement?;
            Some(TetherHeard {
                serial: peer.usb_serial,
                device_id: announcement.device_id,
                name: announcement.name,
                address: peer.device_address?,
                port: announcement.port,
                link_speed_bps: peer.link_speed_bps,
            })
        })
        .collect()
}

static TETHER_ROUTES: Mutex<Option<HashMap<String, UsbRoute>>> = Mutex::new(None);

fn with_tether_routes<T>(action: impl FnOnce(&mut HashMap<String, UsbRoute>) -> T) -> T {
    let mut guard = TETHER_ROUTES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action(guard.get_or_insert_with(HashMap::new))
}

/// The tethering route of `owner`: nothing is set up, the device's address on the adapter is
/// simply where the connection manager dials.
pub fn open_tether(owner: &str, serial: Option<&str>, device_port: u16) -> Result<UsbRoute, UsbRouteError> {
    let facts = facts_now();
    // The device's own id, so the adapter it answered on is found without a serial.
    let uid = crate::device_store::get(owner).and_then(|record| record.device_uid);
    let (target, serial) = tether_target_for(&facts.tethers, heard_on, serial, uid.as_deref(), device_port).map_err(|why| {
        with_tether_routes(|routes| routes.remove(owner));
        if why == NO_TETHER {
            unreachable(unbound_note(&facts.unbound_tethers, serial).unwrap_or(why))
        } else {
            unreachable(why)
        }
    })?;
    // The port the device announced on the adapter is where it listens.
    let route = UsbRoute { mode: UsbMode::Tether, serial, local_addr: target, device_port: target.port() };
    with_tether_routes(|routes| routes.insert(owner.to_string(), route.clone()));
    Ok(route)
}

pub fn tether_route_of(owner: &str) -> Option<UsbRoute> {
    with_tether_routes(|routes| routes.get(owner).cloned())
}

pub fn close_tether(owner: &str) -> bool {
    with_tether_routes(|routes| routes.remove(owner)).is_some()
}

// ---------------------------------------------------------------------------------------------
// The Driver view
// ---------------------------------------------------------------------------------------------

pub const INSTALL_NOTE: &str = "The USB filter driver switches a device into accessory mode without USB debugging and can \
     return it to normal mode. This build cannot install it: the driver is not signed, so installing it needs Windows \
     test-signing mode and a restart. Without it, accessory mode works for a device with USB debugging on while no adb \
     server is running, and the debugging bridge and USB tethering work as they are.";

pub const SWITCH_NOTE: &str = "The device disconnects and connects again when its mode changes; adb loses it for a moment.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterDriverView {
    /// `notApplicable`, `notInstalled`, `stopped`, `running` or `unknown`.
    pub service: &'static str,
    pub service_detail: Option<String>,
    /// The driver answers on its control device.
    pub answering: bool,
    pub version: Option<String>,
    pub abi: Option<String>,
    pub enabled: Option<bool>,
    pub auto_switch: Option<bool>,
    pub attached_devices: Option<u32>,
    /// Why the driver does not answer, when it does not.
    pub control_error: Option<String>,
    pub filtered_nodes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessoryDriverView {
    /// `notNeeded`, `bound`, `missing`, `installedEarlier` or `unknown`.
    pub state: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CableDeviceView {
    pub serial: Option<String>,
    /// `04e8:6860`.
    pub usb_id: String,
    pub name: Option<String>,
    /// `normal`, `normalDebugging`, `accessory` or `accessoryDebugging`.
    pub mode: &'static str,
    pub mode_label: &'static str,
    /// The filter driver is attached to this device.
    pub filtered: bool,
    /// "Switch to accessory mode" can act on it now, and through what.
    pub can_switch: bool,
    pub switch_note: String,
    /// "Return to normal mode" can act on it now (needs the filter driver).
    pub can_return: bool,
    pub accessory: ModeAvailability,
}

/// The filter driver's settings as the Driver view edits them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverConfigView {
    pub enabled: bool,
    pub auto_switch_on_attach: bool,
    /// Four hexadecimal digits each, at most 16.
    pub allowed_vendor_ids: Vec<String>,
    /// `unset`, `debugBridge` or `accessory`.
    pub default_mode: String,
    /// `off`, `error`, `warn`, `info` or `verbose`.
    pub log_level: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TetherView {
    pub interface: String,
    pub kind: String,
    pub up: bool,
    pub device_address: Option<String>,
    pub usb_serial: Option<String>,
    /// The link speed the adapter reports, in bits per second.
    pub link_speed_bps: Option<u64>,
}

/// A tethering function on the bus without a working driver, for the Driver view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnboundTetherView {
    pub instance_id: String,
    pub kind: String,
    /// Device manager problem code; 28 is "no driver installed".
    pub problem: u32,
    pub usb_serial: Option<String>,
    pub message: String,
}

/// `usb_driver_status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbDriverStatus {
    pub filter: FilterDriverView,
    pub accessory_driver: AccessoryDriverView,
    /// Running adb servers; one keeps the adb-interface switch from the device.
    pub adb_server_pids: Vec<u32>,
    pub devices: Vec<CableDeviceView>,
    /// The driver's settings, when it answers.
    pub config: Option<DriverConfigView>,
    pub config_error: Option<String>,
    pub tethers: Vec<TetherView>,
    /// Tethering functions with no driver: the Driver view offers to install one.
    pub unbound_tethers: Vec<UnboundTetherView>,
    pub bus_error: Option<String>,
    pub install_note: &'static str,
    pub switch_note: &'static str,
}

fn mode_names(mode: DeviceMode) -> (&'static str, &'static str) {
    match mode {
        DeviceMode::Normal => ("normal", "Normal"),
        DeviceMode::NormalDebugging => ("normalDebugging", "Normal, USB debugging on"),
        DeviceMode::Accessory => ("accessory", "Accessory"),
        DeviceMode::AccessoryDebugging => ("accessoryDebugging", "Accessory, USB debugging on"),
    }
}

pub fn config_view(config: &FilterConfig) -> DriverConfigView {
    DriverConfigView {
        enabled: config.enabled,
        auto_switch_on_attach: config.auto_switch_on_attach,
        allowed_vendor_ids: config.allow_list_vids.iter().map(|vid| format!("{vid:04x}")).collect(),
        default_mode: match config.default_preferred_mode {
            PreferredMode::DebugBridge => "debugBridge",
            PreferredMode::Accessory => "accessory",
            _ => "unset",
        }
        .to_string(),
        log_level: match config.log_level {
            LogLevel::Off => "off",
            LogLevel::Error => "error",
            LogLevel::Warn => "warn",
            LogLevel::Info => "info",
            LogLevel::Verbose => "verbose",
        }
        .to_string(),
    }
}

/// Reads what the Driver view sends back. Everything is checked: vendor ids are four
/// hexadecimal digits (an optional `0x` is accepted), at most 16, without repeats.
pub fn parse_config(view: &DriverConfigView) -> Result<FilterConfig, String> {
    let mut vids: Vec<u16> = Vec::new();
    for text in &view.allowed_vendor_ids {
        let digits = text.trim().trim_start_matches("0x").trim_start_matches("0X");
        if digits.is_empty() {
            continue;
        }
        if digits.len() > 4 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(format!("\"{}\" is not a USB vendor id. Use four hexadecimal digits, such as 04e8.", text.trim()));
        }
        let vid = u16::from_str_radix(digits, 16).map_err(|_| "That is not a USB vendor id.".to_string())?;
        if !vids.contains(&vid) {
            vids.push(vid);
        }
    }
    if vids.len() > ALLOW_LIST_MAX {
        return Err(format!("The driver keeps at most {ALLOW_LIST_MAX} vendor ids."));
    }
    Ok(FilterConfig {
        enabled: view.enabled,
        auto_switch_on_attach: view.auto_switch_on_attach,
        log_level: match view.log_level.as_str() {
            "off" => LogLevel::Off,
            "error" => LogLevel::Error,
            "warn" => LogLevel::Warn,
            "info" => LogLevel::Info,
            "verbose" => LogLevel::Verbose,
            other => return Err(format!("Unknown log level \"{other}\".")),
        },
        default_preferred_mode: match view.default_mode.as_str() {
            "unset" => PreferredMode::Unset,
            "debugBridge" => PreferredMode::DebugBridge,
            "accessory" => PreferredMode::Accessory,
            other => return Err(format!("Unknown default mode \"{other}\".")),
        },
        allow_list_vids: vids,
    })
}

/// Builds the Driver view's status from one look and the driver's answers.
pub fn driver_status_from(
    facts: &Facts,
    config: Option<Result<FilterConfig, String>>,
    filter_devices: &[FilterDevice],
) -> UsbDriverStatus {
    let report = &facts.report;
    let version = report.filter.control.as_ref().ok();
    let (service, service_detail) = match &report.filter.service {
        FilterService::NotApplicable => ("notApplicable", None),
        FilterService::NotInstalled => ("notInstalled", None),
        FilterService::Stopped => ("stopped", None),
        FilterService::Running => ("running", None),
        FilterService::Unknown(detail) => ("unknown", Some(detail.clone())),
    };
    let filter = FilterDriverView {
        service,
        service_detail,
        answering: version.is_some(),
        version: version.map(|v| format!("{}.{}.{}", v.driver_version.0, v.driver_version.1, v.driver_version.2)),
        abi: version.map(|v| format!("{}.{}", v.abi_major, v.abi_minor)),
        enabled: version.map(|v| v.enabled),
        auto_switch: version.map(|v| v.auto_switch),
        attached_devices: version.map(|v| v.attached_devices),
        control_error: report.filter.control.as_ref().err().map(|error| sentence(error)),
        filtered_nodes: report.filter.filtered_nodes.len(),
    };
    let accessory_driver = AccessoryDriverView {
        state: match &report.accessory {
            AccessoryDriver::NotNeeded => "notNeeded",
            AccessoryDriver::Bound { .. } => "bound",
            AccessoryDriver::Missing { .. } => "missing",
            AccessoryDriver::InstalledForEarlierDevice => "installedEarlier",
            AccessoryDriver::Unknown => "unknown",
        },
        message: sentence(&report.accessory.to_string()),
    };
    let devices = facts
        .devices
        .iter()
        .enumerate()
        .map(|(index, device)| {
            let switchers = facts.switchers.get(index).map_or(&[][..], Vec::as_slice);
            let ready = switchers.iter().find(|(_, availability)| *availability == Availability::Ready);
            let (mode, mode_label) = mode_names(device.mode);
            let filtered = device.serial().is_some_and(|serial| filter_devices.iter().any(|entry| entry.serial == serial));
            let accessory = accessory_availability(Some(device), switchers, &report.accessory, &report.adb_server_pids);
            CableDeviceView {
                serial: device.serial().map(str::to_string),
                usb_id: format!("{:04x}:{:04x}", device.device.vendor_id, device.device.product_id),
                name: device.device.product.clone().or_else(|| device.device.manufacturer.clone()),
                mode,
                mode_label,
                filtered,
                can_switch: !device.mode.is_accessory() && ready.is_some() && device.serial().is_some(),
                switch_note: match ready {
                    _ if device.mode.is_accessory() => "The device is in accessory mode.".to_string(),
                    Some((name, _)) => format!("Through {}.", switcher_label(name)),
                    None => accessory.note.clone(),
                },
                can_return: device.mode.is_accessory() && version.is_some() && filtered,
                accessory,
            }
        })
        .collect();
    let (config, config_error) = match config {
        Some(Ok(config)) => (Some(config_view(&config)), None),
        Some(Err(error)) => (None, Some(sentence(&error))),
        None => (None, None),
    };
    UsbDriverStatus {
        filter,
        accessory_driver,
        adb_server_pids: report.adb_server_pids.clone(),
        devices,
        config,
        config_error,
        tethers: facts
            .tethers
            .iter()
            .map(|link| TetherView {
                interface: link.interface.clone(),
                kind: link.kind.to_string(),
                up: link.up,
                device_address: link.peer.map(|(address, _)| address.to_string()),
                usb_serial: link.usb_serial.clone(),
                link_speed_bps: link.link_speed_bps,
            })
            .collect(),
        unbound_tethers: facts
            .unbound_tethers
            .iter()
            .map(|entry| UnboundTetherView {
                instance_id: entry.instance_id.clone(),
                kind: entry.kind.to_string(),
                problem: entry.problem,
                usb_serial: entry.usb_serial.clone(),
                message: unbound_note(std::slice::from_ref(entry), None).unwrap_or_default(),
            })
            .collect(),
        bus_error: facts.enumerate_error.clone(),
        install_note: INSTALL_NOTE,
        switch_note: SWITCH_NOTE,
    }
}

/// What the Driver view shows: a fresh look, and the driver's settings when it answers.
/// Read-only.
pub fn driver_status() -> UsbDriverStatus {
    let facts = facts_now();
    let (config, filter_devices) = if facts.report.filter.control.is_ok() {
        match kernel_filter::connect_read_only() {
            Ok(driver) => (
                Some(driver.get_config().map_err(|error| error.to_string())),
                driver.list_devices().unwrap_or_default(),
            ),
            Err(error) => (Some(Err(error.to_string())), Vec::new()),
        }
    } else {
        (None, Vec::new())
    };
    driver_status_from(&facts, config, &filter_devices)
}

/// Saves the filter driver's settings through `driver`.
pub fn set_driver_config_with(driver: &dyn DriverControl, view: &DriverConfigView) -> Result<DriverConfigView, String> {
    let config = parse_config(view)?;
    driver.set_config(&config).map_err(|error| format!("The driver did not take the settings: {}", sentence(&error.to_string())))?;
    let saved = driver.get_config().unwrap_or(config);
    Ok(config_view(&saved))
}

/// Saves the filter driver's settings. Only works while the driver is installed and answers.
pub fn set_driver_config(view: &DriverConfigView) -> Result<DriverConfigView, String> {
    let driver = kernel_filter::connect_read_write()
        .map_err(|error| format!("The USB filter driver cannot be reached: {}", sentence(&error.to_string())))?;
    let saved = set_driver_config_with(driver.as_ref(), view)?;
    event_log::info(None, "usb.driverConfig", "The USB filter driver's settings were changed.");
    Ok(saved)
}

/// Takes the device with that serial out of accessory mode, through `driver`.
pub fn return_to_normal_with(driver: &dyn DriverControl, serial: &str) -> Result<(), String> {
    let devices = driver
        .list_devices()
        .map_err(|error| format!("The USB filter driver did not list its devices: {}", sentence(&error.to_string())))?;
    let mut matching = devices.iter().filter(|entry| entry.serial == serial);
    let entry = match (matching.next(), matching.next()) {
        (Some(entry), None) => entry,
        (None, _) => return Err(format!("The USB filter driver is not attached to the device {serial}.")),
        _ => return Err(format!("The USB filter driver reports several devices with the serial {serial}.")),
    };
    if !matches!(entry.mode, FilterMode::Accessory | FilterMode::AccessoryDebugging) {
        return Err("The device is not in accessory mode.".to_string());
    }
    let result = driver
        .leave_accessory(entry.cookie)
        .map_err(|error| format!("The driver could not return the device to normal mode: {}", sentence(&error.to_string())))?;
    if result.method == 0 || result.nt_status != 0 {
        return Err(format!(
            "The driver could not return the device to normal mode (status 0x{:08x}). Unplug the cable and plug it in again.",
            result.nt_status as u32
        ));
    }
    Ok(())
}

/// The explicit "Return to normal mode" of the Driver view. Changes the device's USB mode.
pub fn return_to_normal(serial: &str) -> Result<(), String> {
    switching_allowed()?;
    let driver = kernel_filter::connect_read_write()
        .map_err(|error| format!("The USB filter driver cannot be reached: {}", sentence(&error.to_string())))?;
    return_to_normal_with(driver.as_ref(), serial)?;
    event_log::info(None, "usb.modeNormal", format!("{serial} was returned to normal USB mode on request."));
    Ok(())
}

/// The explicit "Switch to accessory mode" of the Driver view. Changes the device's USB
/// mode; it waits for the device to come back in accessory mode.
pub fn switch_to_accessory(serial: &str) -> Result<(), String> {
    switching_allowed()?;
    let facts = facts_now();
    let (_, device) = pick(&facts.devices, Some(serial))?;
    if device.mode.is_accessory() {
        return Ok(());
    }
    let all = switcher::platform_switchers();
    let chosen = all.iter().find(|switcher| switcher.availability(device) == Availability::Ready).ok_or_else(|| {
        accessory_availability_in(&facts, Some(serial)).note
    })?;
    switcher::switch_and_wait(chosen.as_ref(), &SystemUsb, device, &accessory_identity(), switcher::REENUMERATION_TIMEOUT).map_err(
        |error| match error {
            switcher::SwitchError::AdbServerRunning { .. } => ADB_HOLDS_DEVICE.to_string(),
            other => format!("The device could not be switched into accessory mode: {}", sentence(&other.to_string())),
        },
    )?;
    event_log::info(
        None,
        "usb.modeAccessory",
        format!("{serial} was switched into accessory mode on request, through {}.", switcher_label(chosen.name())),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;
    use usb_accessory::aoa::{self, ControlError, ControlPipe};
    use usb_accessory::discover::{PortLocation, UsbDevice, UsbInterface};
    use usb_accessory::link::sim;
    use usb_accessory::session::{PreambleEvent, PreambleScanner};
    use usb_accessory::switcher::kernel_filter::{DriverError, LeaveResult, VersionStatus};
    use usb_accessory::tether::{PeerSource, TetherKind};

    fn usb_device(vendor: u16, product: u16, serial: Option<&str>, adb: bool) -> UsbDevice {
        UsbDevice {
            vendor_id: vendor,
            product_id: product,
            serial: serial.map(str::to_string),
            manufacturer: Some("Maker".into()),
            product: Some("Slate".into()),
            port: PortLocation::new("bus", vec![1u8]),
            address: 4,
            speed: None,
            device_class: 0,
            interfaces: if adb {
                vec![UsbInterface { number: 0, class: 0xFF, subclass: 0x42, protocol: 0x01, name: None }]
            } else {
                vec![UsbInterface { number: 0, class: 0x06, subclass: 0x01, protocol: 0x01, name: Some("MTP".into()) }]
            },
            platform_id: format!("USB\\VID_{vendor:04X}&PID_{product:04X}\\{}", serial.unwrap_or("x")),
            driver: None,
        }
    }

    fn android(serial: Option<&str>, adb: bool) -> AndroidDevice {
        discover::classify(&usb_device(0x04E8, 0x6860, serial, adb)).expect("an Android candidate")
    }

    fn in_accessory_mode(serial: &str) -> AndroidDevice {
        discover::classify(&usb_device(0x18D1, 0x2D00, Some(serial), false)).expect("an accessory")
    }

    fn off(why: &str) -> Availability {
        Availability::Unavailable(why.to_string())
    }

    #[test]
    fn accessory_availability_names_the_switcher_or_what_is_missing() {
        let debugging = android(Some("S1"), true);
        assert_eq!(debugging.mode, DeviceMode::NormalDebugging);
        let plain = android(Some("S1"), false);
        assert_eq!(plain.mode, DeviceMode::Normal);
        let installed = AccessoryDriver::InstalledForEarlierDevice;

        // This machine today: no filter driver, an adb server holds the interface.
        let today = accessory_availability(
            Some(&debugging),
            &[("kernel_filter", off("the UberDisplay USB filter driver is not installed or not loaded")), ("adb_interface", off("an adb server is running"))],
            &installed,
            &[20068],
        );
        assert!(!today.available);
        assert_eq!(
            today.note,
            "USB filter driver: The UberDisplay USB filter driver is not installed or not loaded. \
             Adb is holding the device; the debugging bridge mode is the working choice."
        );

        // The filter driver answers: it is the one used, before the adb interface.
        let filter = accessory_availability(
            Some(&plain),
            &[("kernel_filter", Availability::Ready), ("adb_interface", off("USB debugging is off"))],
            &installed,
            &[],
        );
        assert!(filter.available);
        assert_eq!(filter.note, "Switches the device into accessory mode through the USB filter driver.");

        // No filter driver, debugging on, no adb server: the adb interface.
        let adb = accessory_availability(
            Some(&debugging),
            &[("kernel_filter", off("not installed")), ("adb_interface", Availability::Ready)],
            &AccessoryDriver::NotNeeded,
            &[],
        );
        assert!(adb.available);
        assert!(adb.note.contains("the device's adb interface"), "{}", adb.note);

        // A switch would leave the device without a driver: not offered.
        let no_driver = accessory_availability(Some(&debugging), &[("adb_interface", Availability::Ready)], &AccessoryDriver::Unknown, &[]);
        assert!(!no_driver.available);
        assert!(no_driver.note.contains("no WinUSB driver is bound"), "{}", no_driver.note);

        // Debugging off and no filter driver: both reasons, and adb is not blamed.
        let nothing = accessory_availability(
            Some(&plain),
            &[("kernel_filter", off("not installed")), ("adb_interface", off("USB debugging is off on the tablet"))],
            &installed,
            &[20068],
        );
        assert!(!nothing.available);
        assert_eq!(nothing.note, "USB filter driver: Not installed. adb interface: USB debugging is off on the tablet.");

        // Already in accessory mode: usable when the driver is bound, and not when it is missing.
        let accessory = in_accessory_mode("S1");
        assert!(accessory.mode.is_accessory());
        assert!(accessory_availability(Some(&accessory), &[], &AccessoryDriver::Bound { instance_id: "x".into() }, &[]).available);
        let unbound = accessory_availability(
            Some(&accessory),
            &[],
            &AccessoryDriver::Missing { instance_id: "x".into(), service: None, problem_code: Some(28) },
            &[],
        );
        assert!(!unbound.available);

        // Not attached, or without a serial number.
        assert!(!accessory_availability(None, &[], &installed, &[]).available);
        assert!(!accessory_availability(Some(&android(None, true)), &[("adb_interface", Availability::Ready)], &installed, &[]).available);
    }

    #[test]
    fn a_device_is_picked_by_serial_or_as_the_only_one() {
        let devices = vec![android(Some("S1"), true), android(Some("S2"), false)];
        assert_eq!(pick(&devices, Some("S2")).unwrap().0, 1);
        assert!(pick(&devices, Some("S9")).unwrap_err().contains("S9"));
        assert!(pick(&devices, None).unwrap_err().contains("Several"));
        assert_eq!(pick(&devices[..1], None).unwrap().0, 0);
        assert!(pick(&[], None).is_err());
    }

    /// A control pipe that records the requests of the switch, as a device would see them.
    #[derive(Default)]
    struct RecordingPipe {
        requests: Vec<(u8, u16, Vec<u8>)>,
    }

    impl ControlPipe for RecordingPipe {
        fn control_in(&mut self, request: u8, _value: u16, index: u16, buf: &mut [u8], _timeout: Duration) -> Result<usize, ControlError> {
            self.requests.push((request, index, Vec::new()));
            buf[..2].copy_from_slice(&2u16.to_le_bytes());
            Ok(2)
        }

        fn control_out(&mut self, request: u8, _value: u16, index: u16, data: &[u8], _timeout: Duration) -> Result<(), ControlError> {
            self.requests.push((request, index, data.to_vec()));
            Ok(())
        }
    }

    #[test]
    fn the_switch_sends_the_identity_the_device_app_matches() {
        crate::host_identity::set_name_unsaved("Studio PC");
        let identity = accessory_identity();
        let mut pipe = RecordingPipe::default();
        let report = aoa::switch_to_accessory(&mut pipe, &identity).unwrap();
        assert_eq!(report.protocol, 2);
        assert!(report.start_acknowledged);
        let requests: Vec<u8> = pipe.requests.iter().map(|(request, _, _)| *request).collect();
        assert_eq!(requests, vec![51, 52, 52, 52, 52, 52, 52, 53]);
        assert_eq!(pipe.requests[1].2, b"UberDisplay\0");
        assert_eq!(pipe.requests[2].2, b"AOAP\0");
        // The serial string names this host, not the device.
        assert_eq!(pipe.requests[6].1, 5);
        assert!(pipe.requests[6].2.ends_with(b"\0") && pipe.requests[6].2.len() > 1);
        // And a real switch is refused inside tests, whatever is attached.
        assert!(switching_allowed().is_err());
        assert!(switch_to_accessory("ANY").is_err());
        assert!(return_to_normal("ANY").is_err());
    }

    /// The device end of a simulated cable: answers the preamble, then hands out what the
    /// host wrote after it.
    struct SimDevice {
        tablet: sim::SimTablet,
        scanner: PreambleScanner,
        acked: bool,
        received: Vec<u8>,
    }

    impl SimDevice {
        fn new(tablet: sim::SimTablet) -> Self {
            Self { tablet, scanner: PreambleScanner::new(), acked: false, received: Vec::new() }
        }

        fn poll(&mut self) {
            for byte in self.tablet.read_all() {
                if self.acked {
                    self.received.push(byte);
                } else if let Some(PreambleEvent::Preamble(nonce)) = self.scanner.push(byte) {
                    self.tablet.write(&session::encode_ack(&nonce));
                    self.acked = true;
                }
            }
        }

        fn wait_for(&mut self, what: &str, length: usize) {
            let deadline = Instant::now() + Duration::from_secs(5);
            while self.received.len() < length {
                assert!(Instant::now() < deadline, "{what}: only {:02x?}", self.received);
                self.poll();
                thread::sleep(Duration::from_millis(5));
            }
        }

        /// What arrived after the hello, split into the data chunks' bytes and the number of
        /// heartbeats between them.
        fn chunks(&mut self) -> (Vec<u8>, usize) {
            self.poll();
            let bytes = &self.received[HELLO_LEN.min(self.received.len())..];
            let (mut data, mut heartbeats, mut at) = (Vec::new(), 0, 0);
            while bytes.len() - at >= 3 {
                let length = u16::from_le_bytes([bytes[at + 1], bytes[at + 2]]) as usize;
                if bytes.len() - at < 3 + length {
                    break;
                }
                if bytes[at] == 0xFF {
                    heartbeats += usize::from(bytes[at + 3..at + 3 + length] == [1]);
                } else {
                    data.extend_from_slice(&bytes[at..at + 3 + length]);
                }
                at += 3 + length;
            }
            (data, heartbeats)
        }

        fn wait_until(&mut self, what: &str, ready: impl Fn(&(Vec<u8>, usize)) -> bool) -> (Vec<u8>, usize) {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let seen = self.chunks();
                if ready(&seen) {
                    return seen;
                }
                assert!(Instant::now() < deadline, "{what}: only {:02x?}", self.received);
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    fn open_simulated() -> (PumpHandle, SimDevice, std::sync::mpsc::Receiver<String>, thread::JoinHandle<SimDevice>) {
        let (link, tablet) = sim::pair(512);
        let mut device = SimDevice::new(tablet.clone());
        // The device answers the preamble while the host waits for the ack.
        let answering = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !device.acked && Instant::now() < deadline {
                device.poll();
                thread::sleep(Duration::from_millis(5));
            }
            device
        });
        let (reader, mut writer, shutdown) = link.split();
        let (reader, report) = session::open(reader, &mut writer, Nonce::random().unwrap(), OpenConfig::default()).expect("the session opens");
        assert_eq!(report.preambles_sent, 1);
        let (ended_tx, ended_rx) = std::sync::mpsc::channel();
        let pump = start_pump(reader, writer, shutdown, move |reason| {
            let _ = ended_tx.send(reason.to_string());
        })
        .unwrap();
        (pump, SimDevice::new(tablet), ended_rx, answering)
    }

    #[test]
    fn the_pump_carries_the_plain_protocol_and_keeps_the_control_stream_to_itself() {
        let (pump, _, ended, answering) = open_simulated();
        let mut device = answering.join().unwrap();
        assert!(pump.local_addr.ip().is_loopback());
        let hello = session::encode_hello(HELLO_VERSION);
        assert_eq!(hello.to_vec(), crate::protocol::handshake::build_host_handshake(4).unwrap());
        // The session start has already put the hello on the cable.
        device.wait_for("the hello", HELLO_LEN);
        assert_eq!(device.received[..HELLO_LEN], hello);

        // The connection manager dials, writes its hello (taken out) and a chunk split in two.
        let mut host = TcpStream::connect(pump.local_addr).unwrap();
        host.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        host.write_all(&hello).unwrap();
        host.write_all(&[0, 4, 0, 0xAA]).unwrap();
        thread::sleep(Duration::from_millis(300));
        assert!(device.chunks().0.is_empty(), "half a chunk must not reach the cable: {:02x?}", device.received);
        assert!(!device.received[HELLO_LEN..].contains(&0xAA));
        host.write_all(&[0xBB, 0xCC, 0xDD]).unwrap();
        let (data, _) = device.wait_until("the chunk", |(data, _)| data.len() >= 7);
        // The hello went over the cable once, and the chunk arrived whole.
        assert_eq!(data, [0, 4, 0, 0xAA, 0xBB, 0xCC, 0xDD]);

        // Device to host: a heartbeat is dropped, an unknown control message too, data passes.
        device.tablet.write(&[0xFF, 1, 0, 1]);
        device.tablet.write(&[0, 2, 0, 7, 8]);
        device.tablet.write(&[0xFF, 2, 0, 0x7E, 0]);
        device.tablet.write(&[1, 1, 0, 9, 0, 0, 0]);
        let mut got = [0u8; 12];
        host.read_exact(&mut got).unwrap();
        assert_eq!(got, [0, 2, 0, 7, 8, 1, 1, 0, 9, 0, 0, 0]);

        // An idle host side sends a heartbeat of its own within about a second.
        device.wait_until("the heartbeat", |(_, heartbeats)| *heartbeats >= 1);
        assert!(!pump.is_done());

        // The device says bye: the session ends and the host's socket closes.
        device.tablet.write(&[0xFF, 1, 0, 2]);
        assert_eq!(ended.recv_timeout(Duration::from_secs(5)).unwrap(), "The device ended the session.");
        let mut rest = Vec::new();
        let _ = host.read_to_end(&mut rest);
        assert!(rest.is_empty());
        assert!(pump.is_done());
    }

    #[test]
    fn closing_the_route_says_bye_and_lost_framing_ends_the_session() {
        // The host closes: the device gets a bye with the reason "normal".
        let (pump, _, ended, answering) = open_simulated();
        let mut device = answering.join().unwrap();
        device.wait_for("the hello", HELLO_LEN);
        let mut host = TcpStream::connect(pump.local_addr).unwrap();
        host.write_all(&session::encode_hello(HELLO_VERSION)).unwrap();
        thread::sleep(Duration::from_millis(100));
        pump.stop(ByeReason::Normal);
        assert_eq!(ended.recv_timeout(Duration::from_secs(5)).unwrap(), "The host closed the route.");
        device.wait_for("the bye", HELLO_LEN + 5);
        assert_eq!(device.received[device.received.len() - 5..], [0xFF, 2, 0, 2, 0]);

        // A stream id that is none of 00, 01, FF: the framing is lost.
        let (pump, _, ended, answering) = open_simulated();
        let mut device = answering.join().unwrap();
        let mut host = TcpStream::connect(pump.local_addr).unwrap();
        host.write_all(&session::encode_hello(HELLO_VERSION)).unwrap();
        device.tablet.write(&[0x55, 0x44, 0x41, 0x43]);
        assert!(ended.recv_timeout(Duration::from_secs(5)).unwrap().contains("could not read"));
        assert!(pump.is_done());

        // A caller that does not start with the hello is not a host: the route is closed.
        let (pump, _, ended, answering) = open_simulated();
        let _device = answering.join().unwrap();
        let mut host = TcpStream::connect(pump.local_addr).unwrap();
        host.write_all(b"GET / HTTP/1.1\r\n").unwrap();
        assert!(ended.recv_timeout(Duration::from_secs(5)).unwrap().contains("hello"));
    }

    fn tether(interface: &str, up: bool, peer: Option<&str>, serial: Option<&str>) -> TetherLink {
        TetherLink {
            interface: interface.into(),
            description: None,
            kind: TetherKind::Rndis,
            up,
            local_addresses: Vec::new(),
            peer: peer.map(|address| (address.parse::<IpAddr>().unwrap(), PeerSource::Gateway)),
            usb_vendor_id: None,
            usb_product_id: None,
            usb_serial: serial.map(str::to_string),
            platform_id: None,
            link_speed_bps: None,
            adapter_id: None,
        }
    }

    #[test]
    fn tethering_dials_the_gateway_of_the_adapter_that_belongs_to_the_device() {
        // Nothing, an adapter that is down, an adapter without a known device address.
        assert_eq!(tether_target(&[], Some("S1"), 1445).unwrap_err(), NO_TETHER);
        assert!(tether_target(&[tether("usb0", false, Some("192.168.42.129"), Some("S1"))], Some("S1"), 1445).is_err());
        assert!(tether_target(&[tether("usb0", true, None, Some("S1"))], Some("S1"), 1445).is_err());

        let links = [
            tether("usb0", true, Some("192.168.42.129"), Some("S1")),
            tether("usb1", true, Some("192.168.43.129"), Some("S2")),
        ];
        let (target, serial) = tether_target(&links, Some("S2"), 1500).unwrap();
        assert_eq!(target.to_string(), "192.168.43.129:1500");
        assert_eq!(serial, "S2");
        // Another device's adapter is never used, and two adapters need a serial.
        assert!(tether_target(&links, Some("S3"), 1445).unwrap_err().contains("S3"));
        assert!(tether_target(&links, None, 1445).is_err());
        // One adapter the system cannot attribute: taken for the device asked for.
        let unnamed = [tether("Ethernet 5", true, Some("192.168.42.129"), None)];
        assert_eq!(tether_target(&unnamed, Some("S1"), 1445).unwrap().0.to_string(), "192.168.42.129:1445");
        assert_eq!(tether_target(&unnamed, None, 1445).unwrap().1, "Ethernet 5");
    }

    #[test]
    fn the_device_that_answered_on_an_adapter_is_matched_by_its_id_and_port() {
        let uid = "00112233445566778899aabbccddeeff";
        let other = "ffeeddccbbaa99887766554433221100";
        let heard_by = |map: Vec<(&'static str, &'static str, u16)>| {
            move |link: &TetherLink| {
                map.iter()
                    .find(|(interface, _, _)| *interface == link.interface)
                    .map(|(_, id, port)| Heard { device_id: id.to_string(), port: *port })
            }
        };
        let links = [
            tether("Ethernet 5", true, Some("192.168.42.129"), None),
            tether("Ethernet 6", true, Some("192.168.43.129"), None),
        ];
        // No serial from the system: the adapter the device answered on, at its announced port.
        let (target, name) = tether_target_for(&links, heard_by(vec![("Ethernet 6", uid, 1500)]), None, Some(uid), 1445).unwrap();
        assert_eq!(target.to_string(), "192.168.43.129:1500");
        assert_eq!(name, "Ethernet 6");
        // With the serial of the saved device it is kept.
        let (_, serial) = tether_target_for(&links, heard_by(vec![("Ethernet 6", uid, 1500)]), Some("S1"), Some(uid), 1445).unwrap();
        assert_eq!(serial, "S1");
        // The serial wins over what was heard; the announced port still applies.
        let named = [tether("usb0", true, Some("192.168.42.129"), Some("S1"))];
        let (target, _) = tether_target_for(&named, heard_by(vec![("usb0", uid, 1600)]), Some("S1"), None, 1445).unwrap();
        assert_eq!(target.port(), 1600);
        // The only adapter, but another device answered on it: not dialed for this one.
        let only = [tether("Ethernet 5", true, Some("192.168.42.129"), None)];
        assert!(tether_target_for(&only, heard_by(vec![("Ethernet 5", other, 1445)]), Some("S1"), Some(uid), 1445).is_err());
        assert!(tether_target_for(&only, heard_by(vec![("Ethernet 5", other, 1445)]), None, Some(uid), 1445)
            .unwrap_err()
            .contains("another device"));
        // Nothing heard: the only adapter is still taken, at the saved port.
        assert_eq!(tether_target_for(&only, |_| None, None, Some(uid), 1445).unwrap().0.port(), 1445);
    }

    #[test]
    fn tethering_without_a_driver_says_so_and_points_to_the_driver_view() {
        let unbound = |serial: Option<&str>, problem: u32| UnboundTether {
            instance_id: "USB\\VID_04E8&PID_6863&MI_00\\7&1&0&0000".into(),
            kind: TetherKind::Rndis,
            problem,
            usb_serial: serial.map(str::to_string),
            usb_vendor_id: Some(0x04E8),
            usb_product_id: Some(0x6863),
        };
        let note = unbound_note(&[unbound(Some("S1"), 28)], Some("S1")).unwrap();
        assert!(note.contains("Code 28") && note.contains("Driver view"), "{note}");
        assert!(unbound_note(&[unbound(Some("S1"), 10)], Some("S1")).unwrap().contains("code 10"));
        // Another device's function is not this device's reason.
        assert_eq!(unbound_note(&[unbound(Some("S2"), 28)], Some("S1")), None);
        // Unknown serial on either side: it is the likely reason.
        assert!(unbound_note(&[unbound(None, 28)], Some("S1")).is_some());
        assert_eq!(unbound_note(&[], Some("S1")), None);
    }

    #[test]
    fn devices_adb_does_not_list_are_offered_with_the_modes_that_reach_them() {
        let facts = Facts {
            devices: vec![android(Some("ADB1"), true), android(Some("OFF1"), false), android(Some("SAVED"), false)],
            enumerate_error: None,
            switchers: vec![Vec::new(), Vec::new(), Vec::new()],
            report: DriverReport {
                accessory: AccessoryDriver::Unknown,
                accessory_nodes: Vec::new(),
                filter: driver_check::FilterDriver {
                    service: FilterService::NotInstalled,
                    control: Err("not installed".into()),
                    filtered_nodes: Vec::new(),
                },
                adb_server_pids: Vec::new(),
                udev_rule_installed: None,
            },
            tethers: vec![tether("Ethernet 5", true, Some("192.168.42.129"), Some("OFF1"))],
            unbound_tethers: Vec::new(),
        };
        let heard = vec![
            TetherHeard { serial: Some("OFF1".into()), device_id: "ab".repeat(16), name: "Studio tab".into(), address: "192.168.42.129".into(), port: 1445, link_speed_bps: Some(425_984_000) },
            TetherHeard { serial: None, device_id: "cd".repeat(16), name: String::new(), address: "192.168.44.1".into(), port: 1500, link_speed_bps: None },
        ];
        let views = cable_only_views(&facts, &heard, &["ADB1".to_string()], |serial, _| serial == Some("SAVED"));
        // adb's own row covers ADB1; SAVED is saved: neither is offered here.
        assert_eq!(views.iter().map(|view| view.id.as_str()).collect::<Vec<_>>(), vec!["cable:OFF1", &format!("tether:{}", "cd".repeat(16))]);
        let off = &views[0];
        assert_eq!(off.name, "Studio tab");
        assert!(off.reachable);
        assert_eq!(off.status, "Can connect with: USB tethering.");
        assert!(!off.modes.iter().find(|mode| mode.mode == UsbMode::Adb).unwrap().available);
        assert_eq!(off.tether_port, Some(1445));
        let far = &views[1];
        assert_eq!(far.serial, None);
        assert_eq!(far.name, "Device on USB tethering");
        assert_eq!(far.tether_port, Some(1500));
        // Nothing reaches a device that is only charging; it is listed with what to do.
        let mut charging = facts.clone();
        charging.tethers.clear();
        let views = cable_only_views(&charging, &[], &["ADB1".to_string()], |serial, _| serial == Some("SAVED"));
        assert_eq!(views.len(), 1);
        assert!(!views[0].reachable && views[0].status.starts_with("No USB mode"));
        assert!(!reachable_in(&charging, "OFF1"));
        assert!(reachable_in(&facts, "OFF1"));
        // A saved device found by its announced id is not offered either.
        let by_id = cable_only_views(&facts, &heard, &["ADB1".to_string()], |serial, id| serial == Some("SAVED") || id == Some(&*"cd".repeat(16)));
        assert_eq!(by_id.len(), 1);
    }

    #[test]
    fn link_speeds_read_naturally() {
        assert_eq!(speed_text(425_984_000), "425 Mbit/s");
        assert_eq!(speed_text(1_000_000_000), "1 Gbit/s");
        assert_eq!(speed_text(1_500_000_000), "1.5 Gbit/s");
        assert_eq!(speed_text(9_600), "9 kbit/s");
    }

    /// A software filter driver.
    struct FakeDriver {
        devices: Vec<FilterDevice>,
        config: Mutex<FilterConfig>,
        left: Mutex<Vec<u64>>,
        leave_status: i32,
    }

    fn filter_device(serial: &str, mode: FilterMode, cookie: u64) -> FilterDevice {
        FilterDevice {
            cookie,
            vendor_id: 0x04E8,
            product_id: 0x6860,
            mode,
            preferred_mode: PreferredMode::Unset,
            usb_address: 4,
            parent_kind: 0,
            aoa_protocol: 2,
            on_allow_list: true,
            adb_interface_seen: false,
            serial: serial.to_string(),
            location: String::new(),
        }
    }

    fn fake_driver(devices: Vec<FilterDevice>) -> FakeDriver {
        FakeDriver {
            devices,
            config: Mutex::new(FilterConfig {
                enabled: true,
                auto_switch_on_attach: false,
                log_level: LogLevel::Warn,
                default_preferred_mode: PreferredMode::DebugBridge,
                allow_list_vids: vec![0x04E8, 0x18D1],
            }),
            left: Mutex::new(Vec::new()),
            leave_status: 0,
        }
    }

    impl DriverControl for FakeDriver {
        fn version(&self) -> Result<VersionStatus, DriverError> {
            Ok(VersionStatus {
                abi_major: 1,
                abi_minor: 0,
                driver_version: (0, 26, 1),
                enabled: true,
                auto_switch: false,
                attached_devices: self.devices.len() as u32,
                kmdf_version: (1, 33),
            })
        }
        fn list_devices(&self) -> Result<Vec<FilterDevice>, DriverError> {
            Ok(self.devices.clone())
        }
        fn get_protocol(&self, _: u64) -> Result<u16, DriverError> {
            Ok(2)
        }
        fn send_string(&self, _: u64, _: u16, _: &str) -> Result<(), DriverError> {
            Ok(())
        }
        fn start_accessory(&self, _: u64) -> Result<(), DriverError> {
            Ok(())
        }
        fn leave_accessory(&self, cookie: u64) -> Result<LeaveResult, DriverError> {
            self.left.lock().unwrap().push(cookie);
            Ok(LeaveResult { method: 1, nt_status: self.leave_status })
        }
        fn get_config(&self) -> Result<FilterConfig, DriverError> {
            Ok(self.config.lock().unwrap().clone())
        }
        fn set_config(&self, config: &FilterConfig) -> Result<(), DriverError> {
            *self.config.lock().unwrap() = config.clone();
            Ok(())
        }
    }

    #[test]
    fn the_driver_settings_round_trip_and_are_checked() {
        let driver = fake_driver(Vec::new());
        let shown = config_view(&driver.get_config().unwrap());
        assert_eq!(shown.allowed_vendor_ids, vec!["04e8", "18d1"]);
        assert_eq!(shown.default_mode, "debugBridge");
        assert_eq!(shown.log_level, "warn");
        assert_eq!(parse_config(&shown).unwrap(), driver.get_config().unwrap());

        let edited = DriverConfigView {
            enabled: false,
            auto_switch_on_attach: true,
            allowed_vendor_ids: vec!["0x22B8".into(), " 04e8 ".into(), "04E8".into(), "".into()],
            default_mode: "accessory".into(),
            log_level: "verbose".into(),
        };
        let saved = set_driver_config_with(&driver, &edited).unwrap();
        assert_eq!(saved.allowed_vendor_ids, vec!["22b8", "04e8"]);
        assert!(!saved.enabled && saved.auto_switch_on_attach);
        assert_eq!(driver.get_config().unwrap().default_preferred_mode, PreferredMode::Accessory);

        let bad = |change: fn(&mut DriverConfigView)| {
            let mut view = config_view(&driver.get_config().unwrap());
            change(&mut view);
            parse_config(&view).unwrap_err()
        };
        assert!(bad(|view| view.allowed_vendor_ids = vec!["samsung".into()]).contains("vendor id"));
        assert!(bad(|view| view.allowed_vendor_ids = vec!["12345".into()]).contains("vendor id"));
        assert!(bad(|view| view.allowed_vendor_ids = (0..17).map(|vid| format!("{vid:04x}")).collect()).contains("at most 16"));
        assert!(bad(|view| view.log_level = "loud".into()).contains("log level"));
        assert!(bad(|view| view.default_mode = "tether".into()).contains("default mode"));
    }

    #[test]
    fn returning_to_normal_mode_goes_through_the_driver_for_that_device_only() {
        let driver = fake_driver(vec![
            filter_device("S1", FilterMode::Accessory, 11),
            filter_device("S2", FilterMode::NormalDebugging, 22),
        ]);
        return_to_normal_with(&driver, "S1").unwrap();
        assert_eq!(*driver.left.lock().unwrap(), vec![11]);
        assert!(return_to_normal_with(&driver, "S2").unwrap_err().contains("not in accessory mode"));
        assert!(return_to_normal_with(&driver, "S9").unwrap_err().contains("not attached"));
        assert_eq!(driver.left.lock().unwrap().len(), 1);
        // A driver that could not cycle the port says so.
        let mut failing = fake_driver(vec![filter_device("S1", FilterMode::AccessoryDebugging, 5)]);
        failing.leave_status = -1073741823;
        assert!(return_to_normal_with(&failing, "S1").unwrap_err().contains("0xc0000001"));
    }

    #[test]
    fn the_driver_view_reports_drivers_devices_and_what_each_can_do() {
        let facts = Facts {
            devices: vec![android(Some("S1"), true), in_accessory_mode("S2")],
            enumerate_error: None,
            switchers: vec![
                vec![("kernel_filter", off("the UberDisplay USB filter driver is not installed or not loaded")), ("adb_interface", off("an adb server is running"))],
                vec![("kernel_filter", off("already in accessory mode")), ("adb_interface", off("already in accessory mode"))],
            ],
            report: DriverReport {
                accessory: AccessoryDriver::Bound { instance_id: "USB\\VID_18D1&PID_2D00\\S2".into() },
                accessory_nodes: Vec::new(),
                filter: driver_check::FilterDriver {
                    service: FilterService::NotInstalled,
                    control: Err("the UberDisplay USB filter driver is not installed or not loaded".into()),
                    filtered_nodes: Vec::new(),
                },
                adb_server_pids: vec![4242],
                udev_rule_installed: None,
            },
            tethers: vec![tether("usb0", true, Some("192.168.42.129"), Some("S1"))],
            unbound_tethers: Vec::new(),
        };
        // Without the driver: status and explanation only, nothing to edit or to return.
        let status = driver_status_from(&facts, None, &[]);
        assert_eq!(status.filter.service, "notInstalled");
        assert!(!status.filter.answering && status.filter.version.is_none());
        assert!(status.config.is_none());
        assert_eq!(status.accessory_driver.state, "bound");
        assert_eq!(status.devices.len(), 2);
        assert_eq!(status.devices[0].mode, "normalDebugging");
        assert!(!status.devices[0].can_switch && !status.devices[0].can_return);
        assert!(status.devices[0].switch_note.contains("debugging bridge mode is the working choice"), "{}", status.devices[0].switch_note);
        assert_eq!(status.devices[1].mode, "accessory");
        assert!(status.devices[1].accessory.available);
        assert!(!status.devices[1].can_return, "returning needs the filter driver");
        assert_eq!(status.tethers[0].device_address.as_deref(), Some("192.168.42.129"));
        assert!(status.install_note.contains("test-signing"));
        let json = serde_json::to_value(&status).unwrap();
        assert_eq!(json["filter"]["service"], "notInstalled");
        assert_eq!(json["devices"][0]["usbId"], "04e8:6860");
        assert_eq!(json["adbServerPids"][0], 4242);

        // With the driver answering: version, settings, and the actions per device.
        let driver = fake_driver(vec![filter_device("S1", FilterMode::NormalDebugging, 1), filter_device("S2", FilterMode::Accessory, 2)]);
        let mut with_driver = facts.clone();
        with_driver.report.filter.service = FilterService::Running;
        with_driver.report.filter.control = driver.version().map_err(|error| error.to_string());
        with_driver.switchers[0][0].1 = Availability::Ready;
        let status = driver_status_from(&with_driver, Some(driver.get_config().map_err(|error| error.to_string())), &driver.list_devices().unwrap());
        assert_eq!(status.filter.service, "running");
        assert_eq!(status.filter.version.as_deref(), Some("0.26.1"));
        assert_eq!(status.filter.abi.as_deref(), Some("1.0"));
        assert_eq!(status.filter.enabled, Some(true));
        assert_eq!(status.config.as_ref().unwrap().allowed_vendor_ids.len(), 2);
        assert!(status.devices[0].can_switch && status.devices[0].filtered);
        assert_eq!(status.devices[0].switch_note, "Through the USB filter driver.");
        assert!(status.devices[1].can_return);
    }
}
