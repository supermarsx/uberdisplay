//! Finding Android devices on the bus and following one across the
//! re-enumeration that the accessory switch causes.
//!
//! Everything here is pure logic over [`UsbDevice`] records. The operating
//! system side is [`Enumerate`], implemented by `usb::SystemUsb`.
//!
//! Selection rule: a device is only ever selected by its serial number, and,
//! when known, the physical port it sits on. Every Android device in
//! accessory mode shows the same Google vendor and product id, so those ids
//! alone never select anything.

use std::collections::BTreeMap;
use std::fmt;
use std::time::{Duration, Instant};

use crate::aoa;

/// One interface of a device, as far as enumeration shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbInterface {
    pub number: u8,
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
    pub name: Option<String>,
}

/// Negotiated bus speed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UsbSpeed {
    Low,
    Full,
    High,
    Super,
    SuperPlus,
}

impl UsbSpeed {
    /// Bulk endpoint packet size at this speed, in bytes.
    pub fn bulk_max_packet(self) -> usize {
        match self {
            UsbSpeed::Low => 8,
            UsbSpeed::Full => 64,
            UsbSpeed::High => 512,
            UsbSpeed::Super | UsbSpeed::SuperPlus => 1024,
        }
    }
}

impl fmt::Display for UsbSpeed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            UsbSpeed::Low => "low (1.5 Mbit/s)",
            UsbSpeed::Full => "full (12 Mbit/s)",
            UsbSpeed::High => "high (480 Mbit/s)",
            UsbSpeed::Super => "super (5 Gbit/s)",
            UsbSpeed::SuperPlus => "super+ (10 Gbit/s)",
        })
    }
}

/// Where a device is plugged in: the bus and the chain of hub ports.
///
/// This does not change when the device re-enumerates on the same socket.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PortLocation {
    pub bus: String,
    pub ports: Vec<u8>,
}

impl PortLocation {
    pub fn new(bus: impl Into<String>, ports: impl Into<Vec<u8>>) -> Self {
        PortLocation {
            bus: bus.into(),
            ports: ports.into(),
        }
    }

    /// False when the platform could not tell where the device is.
    pub fn is_known(&self) -> bool {
        !self.ports.is_empty()
    }
}

impl fmt::Display for PortLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.is_known() {
            return write!(f, "{}-?", self.bus);
        }
        let ports: Vec<String> = self.ports.iter().map(|p| p.to_string()).collect();
        write!(f, "{}-{}", self.bus, ports.join("."))
    }
}

/// One device on the bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbDevice {
    pub vendor_id: u16,
    pub product_id: u16,
    pub serial: Option<String>,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub port: PortLocation,
    pub address: u8,
    pub speed: Option<UsbSpeed>,
    pub device_class: u8,
    pub interfaces: Vec<UsbInterface>,
    /// The platform's own name for the node: device instance id on Windows,
    /// sysfs path on Linux, registry entry id on macOS.
    pub platform_id: String,
    /// Driver bound to the device node, where the platform reports one.
    pub driver: Option<String>,
}

/// USB mode of an Android device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceMode {
    /// Normal mode (MTP, PTP, charging, tethering), USB debugging off.
    Normal,
    /// Normal mode with the adb interface present.
    NormalDebugging,
    /// Accessory mode, `18D1:2D00`.
    Accessory,
    /// Accessory mode with the adb interface, `18D1:2D01`.
    AccessoryDebugging,
}

impl DeviceMode {
    pub fn is_accessory(self) -> bool {
        matches!(self, DeviceMode::Accessory | DeviceMode::AccessoryDebugging)
    }
    pub fn has_debugging(self) -> bool {
        matches!(
            self,
            DeviceMode::NormalDebugging | DeviceMode::AccessoryDebugging
        )
    }
}

impl fmt::Display for DeviceMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            DeviceMode::Normal => "normal",
            DeviceMode::NormalDebugging => "normal+debugging",
            DeviceMode::Accessory => "accessory",
            DeviceMode::AccessoryDebugging => "accessory+debugging",
        })
    }
}

/// Why a device is listed as an Android candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    /// Google accessory vendor and product id.
    AccessoryIds,
    /// An adb interface (class FF, subclass 42, protocol 01).
    AdbInterface,
    /// An MTP or PTP interface.
    MtpInterface,
    /// A vendor id used by Android device makers.
    KnownAndroidVendor,
}

/// An Android device, or something that looks enough like one to be worth
/// asking with request 51. Only that request proves accessory support.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AndroidDevice {
    pub device: UsbDevice,
    pub mode: DeviceMode,
    pub evidence: Vec<Evidence>,
}

impl AndroidDevice {
    /// Serial number, if the device reports a usable one.
    pub fn serial(&self) -> Option<&str> {
        self.device.serial.as_deref().filter(|s| !s.is_empty())
    }

    /// The identity to follow across re-enumeration. `None` when the device
    /// has no serial number: such a device cannot be told apart from another
    /// one in accessory mode, so it is never switched.
    pub fn identity(&self) -> Option<DeviceIdentity> {
        Some(DeviceIdentity {
            serial: self.serial()?.to_string(),
            port: self.device.port.clone(),
        })
    }
}

const ADB_CLASS: (u8, u8, u8) = (0xFF, 0x42, 0x01);
const APPLE_VENDOR_ID: u16 = 0x05AC;

/// Vendor ids of Android device makers. Being listed only makes a device a
/// candidate; it is never proof.
const ANDROID_VENDOR_IDS: &[u16] = &[
    0x04E8, // Samsung
    0x18D1, // Google
    0x22B8, // Motorola
    0x2717, // Xiaomi
    0x12D1, // Huawei
    0x22D9, // Oppo
    0x2A70, // OnePlus
    0x0BB4, // HTC
    0x1004, // LG
    0x0FCE, // Sony
    0x2D95, // vivo
    0x17EF, // Lenovo
    0x0B05, // Asus
    0x19D2, // ZTE
    0x2A45, // Meizu
    0x05C6, // Qualcomm reference
    0x0E8D, // MediaTek reference
    0x1949, // Amazon
    0x1BBB, // TCL
    0x0502, // Acer
    0x0955, // Nvidia
    0x2AE5, // Fairphone
    0x2E04, // HMD
];

fn is_adb(i: &UsbInterface) -> bool {
    (i.class, i.subclass, i.protocol) == ADB_CLASS
}

fn is_mtp(i: &UsbInterface) -> bool {
    let named_mtp = i
        .name
        .as_deref()
        .map(|n| n.eq_ignore_ascii_case("MTP") || n.eq_ignore_ascii_case("PTP"))
        .unwrap_or(false);
    (i.class == 0x06 && i.subclass == 0x01 && i.protocol == 0x01) || named_mtp
}

/// Decides whether a device is an Android candidate and in which mode.
pub fn classify(device: &UsbDevice) -> Option<AndroidDevice> {
    let has_adb = device.interfaces.iter().any(is_adb);

    if device.vendor_id == aoa::ACCESSORY_VENDOR_ID && aoa::is_accessory_pid(device.product_id) {
        let debugging = aoa::accessory_pid_has_adb(device.product_id) || has_adb;
        let mut evidence = vec![Evidence::AccessoryIds];
        if has_adb {
            evidence.push(Evidence::AdbInterface);
        }
        return Some(AndroidDevice {
            device: device.clone(),
            mode: if debugging {
                DeviceMode::AccessoryDebugging
            } else {
                DeviceMode::Accessory
            },
            evidence,
        });
    }

    if device.vendor_id == APPLE_VENDOR_ID || device.device_class == 0x09 {
        return None;
    }

    let mut evidence = Vec::new();
    if has_adb {
        evidence.push(Evidence::AdbInterface);
    }
    if device.interfaces.iter().any(is_mtp) {
        evidence.push(Evidence::MtpInterface);
    }
    if ANDROID_VENDOR_IDS.contains(&device.vendor_id) {
        evidence.push(Evidence::KnownAndroidVendor);
    }
    if evidence.is_empty() {
        return None;
    }
    Some(AndroidDevice {
        device: device.clone(),
        mode: if has_adb {
            DeviceMode::NormalDebugging
        } else {
            DeviceMode::Normal
        },
        evidence,
    })
}

/// Failure to read the bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumerateError(pub String);

impl fmt::Display for EnumerateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "could not list USB devices: {}", self.0)
    }
}

impl std::error::Error for EnumerateError {}

/// A source of bus snapshots.
pub trait Enumerate {
    fn enumerate(&self) -> Result<Vec<UsbDevice>, EnumerateError>;
}

impl<F: Fn() -> Result<Vec<UsbDevice>, EnumerateError>> Enumerate for F {
    fn enumerate(&self) -> Result<Vec<UsbDevice>, EnumerateError> {
        self()
    }
}

/// Every Android candidate currently attached.
pub fn list_android(source: &dyn Enumerate) -> Result<Vec<AndroidDevice>, EnumerateError> {
    Ok(source.enumerate()?.iter().filter_map(classify).collect())
}

/// What identifies one physical tablet across re-enumeration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceIdentity {
    pub serial: String,
    pub port: PortLocation,
}

/// Why no device was selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectError {
    /// The request named no serial number.
    EmptySerial,
    /// No attached candidate has that serial number.
    NotFound,
    /// A candidate has the serial number but sits on another port than asked.
    WrongPort { found: PortLocation },
    /// More than one candidate has that serial number.
    Ambiguous(usize),
}

impl fmt::Display for SelectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SelectError::EmptySerial => write!(f, "a device serial number is required"),
            SelectError::NotFound => write!(f, "no attached Android device has that serial number"),
            SelectError::WrongPort { found } => {
                write!(f, "the device with that serial number is on port {found}")
            }
            SelectError::Ambiguous(n) => {
                write!(f, "{n} attached devices report that serial number")
            }
        }
    }
}

impl std::error::Error for SelectError {}

/// Picks a device by serial number and, when given, port.
///
/// A device without a serial number is never returned, whatever its ids.
pub fn select<'a>(
    devices: &'a [AndroidDevice],
    serial: &str,
    port: Option<&PortLocation>,
) -> Result<&'a AndroidDevice, SelectError> {
    if serial.is_empty() {
        return Err(SelectError::EmptySerial);
    }
    let by_serial: Vec<&AndroidDevice> = devices
        .iter()
        .filter(|d| d.serial() == Some(serial))
        .collect();
    if by_serial.is_empty() {
        return Err(SelectError::NotFound);
    }
    let matching: Vec<&AndroidDevice> = match port.filter(|p| p.is_known()) {
        Some(port) => by_serial
            .iter()
            .copied()
            .filter(|d| !d.device.port.is_known() || &d.device.port == port)
            .collect(),
        None => by_serial.clone(),
    };
    match matching.len() {
        0 => Err(SelectError::WrongPort {
            found: by_serial[0].device.port.clone(),
        }),
        1 => Ok(matching[0]),
        n => Err(SelectError::Ambiguous(n)),
    }
}

/// Where the followed device is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Correlation {
    /// It is attached in accessory mode.
    Accessory(AndroidDevice),
    /// It is attached, still (or again) in normal mode.
    StillNormal(AndroidDevice),
    /// It is not on the bus.
    Absent,
    /// A device with the serial number is in accessory mode on another port.
    /// Not accepted: it may be a different cable route than the one switched.
    Moved(AndroidDevice),
}

/// Finds the followed device in a snapshot.
///
/// A match needs the same serial number, and the same port whenever both
/// sides know their port. Accessory-mode devices that report no serial
/// number, or another one, are ignored however alone they are on the bus.
pub fn correlate(identity: &DeviceIdentity, devices: &[AndroidDevice]) -> Correlation {
    let same_serial: Vec<&AndroidDevice> = devices
        .iter()
        .filter(|d| d.serial() == Some(identity.serial.as_str()))
        .collect();
    let port_ok = |d: &AndroidDevice| {
        !identity.port.is_known() || !d.device.port.is_known() || d.device.port == identity.port
    };
    if let Some(d) = same_serial
        .iter()
        .find(|d| d.mode.is_accessory() && port_ok(d))
    {
        return Correlation::Accessory((*d).clone());
    }
    if let Some(d) = same_serial.iter().find(|d| d.mode.is_accessory()) {
        return Correlation::Moved((*d).clone());
    }
    if let Some(d) = same_serial.iter().find(|d| port_ok(d)) {
        return Correlation::StillNormal((*d).clone());
    }
    Correlation::Absent
}

/// Why the device did not come back in accessory mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WaitError {
    /// It stayed in normal mode: the switch was refused or ignored.
    StillNormal,
    /// It left the bus and did not return in time.
    Vanished,
    /// It returned on a different port.
    Moved(PortLocation),
    Enumerate(EnumerateError),
}

impl fmt::Display for WaitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WaitError::StillNormal => {
                write!(f, "the device stayed in its normal USB mode")
            }
            WaitError::Vanished => {
                write!(f, "the device left the bus and did not come back in accessory mode")
            }
            WaitError::Moved(p) => {
                write!(f, "a device with that serial number appeared on another port ({p})")
            }
            WaitError::Enumerate(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for WaitError {}

/// Polls the bus until the followed device is attached in accessory mode.
pub fn wait_for_accessory(
    source: &dyn Enumerate,
    identity: &DeviceIdentity,
    timeout: Duration,
    poll: Duration,
) -> Result<AndroidDevice, WaitError> {
    let deadline = Instant::now() + timeout;
    loop {
        let devices = list_android(source).map_err(WaitError::Enumerate)?;
        let seen = correlate(identity, &devices);
        if let Correlation::Accessory(d) = seen {
            return Ok(d);
        }
        if Instant::now() >= deadline {
            return Err(match seen {
                Correlation::StillNormal(_) => WaitError::StillNormal,
                Correlation::Moved(d) => WaitError::Moved(d.device.port),
                _ => WaitError::Vanished,
            });
        }
        std::thread::sleep(poll);
    }
}

/// A change on the bus.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum HotplugEvent {
    Arrived(AndroidDevice),
    Left(AndroidDevice),
    /// Same node, different mode or interfaces.
    Changed {
        before: AndroidDevice,
        after: AndroidDevice,
    },
}

type NodeKey = (PortLocation, u16, u16, Option<String>, String);

fn node_key(d: &AndroidDevice) -> NodeKey {
    (
        d.device.port.clone(),
        d.device.vendor_id,
        d.device.product_id,
        d.device.serial.clone(),
        d.device.platform_id.clone(),
    )
}

/// Events that turn snapshot `before` into snapshot `after`.
///
/// A mode switch is a `Left` followed by an `Arrived`: the product id changes,
/// so it is a different node. Use [`correlate`] to tie the two together.
pub fn diff(before: &[AndroidDevice], after: &[AndroidDevice]) -> Vec<HotplugEvent> {
    let old: BTreeMap<NodeKey, &AndroidDevice> = before.iter().map(|d| (node_key(d), d)).collect();
    let new: BTreeMap<NodeKey, &AndroidDevice> = after.iter().map(|d| (node_key(d), d)).collect();
    let mut events = Vec::new();
    for (k, d) in &old {
        match new.get(k) {
            None => events.push(HotplugEvent::Left((*d).clone())),
            Some(n) if n != d => events.push(HotplugEvent::Changed {
                before: (*d).clone(),
                after: (*n).clone(),
            }),
            Some(_) => {}
        }
    }
    for (k, d) in &new {
        if !old.contains_key(k) {
            events.push(HotplugEvent::Arrived((*d).clone()));
        }
    }
    events
}

/// Reports bus changes from a background thread until dropped.
pub struct Watcher {
    initial: Vec<AndroidDevice>,
    events: std::sync::mpsc::Receiver<HotplugEvent>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Watcher {
    /// `wait_for_change` blocks until the system reports a bus change or the
    /// given time has passed, whichever is first. After each return the bus
    /// is read again and the difference is reported.
    pub fn start<E, W>(
        source: E,
        mut wait_for_change: W,
        fallback_poll: Duration,
    ) -> Result<Watcher, EnumerateError>
    where
        E: Enumerate + Send + 'static,
        W: FnMut(Duration) + Send + 'static,
    {
        use std::sync::atomic::Ordering;
        let initial = list_android(&source)?;
        let (tx, events) = std::sync::mpsc::channel();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let thread_stop = stop.clone();
        let mut known = initial.clone();
        std::thread::Builder::new()
            .name("usb-accessory-watch".into())
            .spawn(move || {
                while !thread_stop.load(Ordering::SeqCst) {
                    wait_for_change(fallback_poll);
                    if thread_stop.load(Ordering::SeqCst) {
                        return;
                    }
                    // A failed read is retried on the next round.
                    let Ok(now) = list_android(&source) else {
                        continue;
                    };
                    for event in diff(&known, &now) {
                        if tx.send(event).is_err() {
                            return;
                        }
                    }
                    known = now;
                }
            })
            .map_err(|e| EnumerateError(e.to_string()))?;
        Ok(Watcher {
            initial,
            events,
            stop,
        })
    }

    /// The devices attached when the watcher started.
    pub fn initial(&self) -> &[AndroidDevice] {
        &self.initial
    }

    /// The next change, or `None` when none came in time.
    pub fn recv_timeout(&self, timeout: Duration) -> Option<HotplugEvent> {
        self.events.recv_timeout(timeout).ok()
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // The thread ends after its current wait, at most one poll later.
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;

    pub(crate) fn iface(class: u8, subclass: u8, protocol: u8) -> UsbInterface {
        UsbInterface {
            number: 0,
            class,
            subclass,
            protocol,
            name: None,
        }
    }

    pub(crate) fn dev(vid: u16, pid: u16, serial: Option<&str>, ports: &[u8]) -> UsbDevice {
        UsbDevice {
            vendor_id: vid,
            product_id: pid,
            serial: serial.map(str::to_string),
            manufacturer: None,
            product: None,
            port: PortLocation::new("1", ports),
            address: 1,
            speed: Some(UsbSpeed::High),
            device_class: 0,
            interfaces: Vec::new(),
            platform_id: format!("{vid:04x}:{pid:04x}:{ports:?}"),
            driver: None,
        }
    }

    fn samsung(serial: &str, ports: &[u8], adb: bool) -> UsbDevice {
        let mut d = dev(0x04E8, 0x6860, Some(serial), ports);
        d.interfaces.push(iface(0x06, 0x01, 0x01));
        if adb {
            d.interfaces.push(iface(0xFF, 0x42, 0x01));
        }
        d
    }

    fn accessory(pid: u16, serial: Option<&str>, ports: &[u8]) -> UsbDevice {
        let mut d = dev(0x18D1, pid, serial, ports);
        d.interfaces.push(iface(0xFF, 0xFF, 0x00));
        d
    }

    fn all(devs: &[UsbDevice]) -> Vec<AndroidDevice> {
        devs.iter().filter_map(classify).collect()
    }

    #[test]
    fn modes_are_reported() {
        let m = |d: &UsbDevice| classify(d).unwrap().mode;
        assert_eq!(m(&samsung("A", &[1], false)), DeviceMode::Normal);
        assert_eq!(m(&samsung("A", &[1], true)), DeviceMode::NormalDebugging);
        assert_eq!(m(&accessory(0x2D00, Some("A"), &[1])), DeviceMode::Accessory);
        assert_eq!(
            m(&accessory(0x2D01, Some("A"), &[1])),
            DeviceMode::AccessoryDebugging
        );
        assert_eq!(m(&accessory(0x2D05, None, &[1])), DeviceMode::AccessoryDebugging);
        assert_eq!(DeviceMode::NormalDebugging.to_string(), "normal+debugging");
        assert_eq!(DeviceMode::AccessoryDebugging.to_string(), "accessory+debugging");
    }

    #[test]
    fn unrelated_devices_are_not_candidates() {
        // A keyboard.
        let mut kb = dev(0x046D, 0xC31C, None, &[2]);
        kb.interfaces.push(iface(0x03, 0x01, 0x01));
        assert!(classify(&kb).is_none());
        // An iPhone exposes PTP too.
        let mut iphone = dev(0x05AC, 0x12A8, Some("X"), &[3]);
        iphone.interfaces.push(iface(0x06, 0x01, 0x01));
        assert!(classify(&iphone).is_none());
        // A hub from a known vendor.
        let mut hub = dev(0x04E8, 0x0001, None, &[4]);
        hub.device_class = 0x09;
        assert!(classify(&hub).is_none());
        // Google audio-only accessory ids carry no accessory interface.
        let audio = dev(0x18D1, 0x2D02, Some("A"), &[5]);
        assert!(!classify(&audio).unwrap().mode.is_accessory());
    }

    #[test]
    fn unknown_vendor_with_adb_interface_is_a_candidate() {
        let mut d = dev(0x1234, 0x0001, Some("Z"), &[1]);
        d.interfaces.push(iface(0xFF, 0x42, 0x01));
        let a = classify(&d).unwrap();
        assert_eq!(a.mode, DeviceMode::NormalDebugging);
        assert_eq!(a.evidence, vec![Evidence::AdbInterface]);
    }

    #[test]
    fn bare_google_ids_never_select_a_device() {
        // Two accessory-mode devices: one without a serial, one with another.
        let devices = all(&[
            accessory(0x2D00, None, &[1]),
            accessory(0x2D00, Some("OTHER"), &[2]),
        ]);
        assert_eq!(select(&devices, "", None), Err(SelectError::EmptySerial));
        assert_eq!(select(&devices, "MINE", None), Err(SelectError::NotFound));
        // Even a lone accessory device on the very port is not accepted
        // without the serial number.
        let lone = all(&[accessory(0x2D00, None, &[1])]);
        let identity = DeviceIdentity {
            serial: "MINE".into(),
            port: PortLocation::new("1", [1]),
        };
        assert_eq!(correlate(&identity, &lone), Correlation::Absent);
        let empty_serial = all(&[accessory(0x2D00, Some(""), &[1])]);
        assert_eq!(correlate(&identity, &empty_serial), Correlation::Absent);
        assert!(empty_serial[0].identity().is_none());
    }

    #[test]
    fn select_needs_serial_and_honours_port() {
        let devices = all(&[samsung("A", &[1], true), samsung("B", &[2], false)]);
        assert_eq!(select(&devices, "B", None).unwrap().serial(), Some("B"));
        let p1 = PortLocation::new("1", [1]);
        assert_eq!(
            select(&devices, "B", Some(&p1)),
            Err(SelectError::WrongPort {
                found: PortLocation::new("1", [2])
            })
        );
        let dup = all(&[samsung("A", &[1], true), samsung("A", &[2], true)]);
        assert_eq!(select(&dup, "A", None), Err(SelectError::Ambiguous(2)));
        assert_eq!(select(&dup, "A", Some(&p1)).unwrap().device.port, p1);
    }

    #[test]
    fn correlation_follows_serial_and_port() {
        let before = all(&[samsung("A", &[1, 3], true)]);
        let identity = before[0].identity().unwrap();

        assert!(matches!(
            correlate(&identity, &before),
            Correlation::StillNormal(_)
        ));
        assert_eq!(correlate(&identity, &[]), Correlation::Absent);

        let after = all(&[
            accessory(0x2D01, Some("B"), &[1, 3]),
            accessory(0x2D01, Some("A"), &[1, 3]),
        ]);
        match correlate(&identity, &after) {
            Correlation::Accessory(d) => assert_eq!(d.serial(), Some("A")),
            other => panic!("{other:?}"),
        }

        // Same serial on another port: reported, not accepted.
        let moved = all(&[accessory(0x2D00, Some("A"), &[2])]);
        assert!(matches!(correlate(&identity, &moved), Correlation::Moved(_)));

        // Port unknown on one side: the serial number decides.
        let mut unknown = accessory(0x2D00, Some("A"), &[]);
        unknown.port = PortLocation::new("1", []);
        assert!(matches!(
            correlate(&identity, &all(&[unknown])),
            Correlation::Accessory(_)
        ));
    }

    #[test]
    fn wait_sees_the_device_come_back() {
        let snapshots = RefCell::new(vec![
            vec![accessory(0x2D00, Some("A"), &[1])],
            vec![],
            vec![samsung("A", &[1], false)],
        ]);
        let source = || -> Result<Vec<UsbDevice>, EnumerateError> {
            let mut s = snapshots.borrow_mut();
            Ok(if s.len() > 1 { s.pop().unwrap() } else { s[0].clone() })
        };
        let identity = DeviceIdentity {
            serial: "A".into(),
            port: PortLocation::new("1", [1]),
        };
        let found = wait_for_accessory(
            &source,
            &identity,
            Duration::from_secs(5),
            Duration::from_millis(1),
        )
        .unwrap();
        assert_eq!(found.mode, DeviceMode::Accessory);
    }

    #[test]
    fn wait_reports_why_it_gave_up() {
        let identity = DeviceIdentity {
            serial: "A".into(),
            port: PortLocation::new("1", [1]),
        };
        let wait = |devs: Vec<UsbDevice>| {
            let source = move || -> Result<Vec<UsbDevice>, EnumerateError> { Ok(devs.clone()) };
            wait_for_accessory(&source, &identity, Duration::ZERO, Duration::from_millis(1))
        };
        assert_eq!(wait(vec![samsung("A", &[1], false)]), Err(WaitError::StillNormal));
        assert_eq!(wait(vec![]), Err(WaitError::Vanished));
        assert_eq!(
            wait(vec![accessory(0x2D00, None, &[1])]),
            Err(WaitError::Vanished)
        );
        assert_eq!(
            wait(vec![accessory(0x2D00, Some("A"), &[4])]),
            Err(WaitError::Moved(PortLocation::new("1", [4])))
        );
    }

    #[test]
    fn diff_reports_arrivals_departures_and_changes() {
        let a = all(&[samsung("A", &[1], false), samsung("B", &[2], false)]);
        let b = all(&[samsung("A", &[1], true), accessory(0x2D00, Some("B"), &[2])]);
        let events = diff(&a, &b);
        assert_eq!(events.len(), 3);
        assert!(events.iter().any(|e| matches!(e,
            HotplugEvent::Changed { after, .. } if after.mode == DeviceMode::NormalDebugging)));
        assert!(events
            .iter()
            .any(|e| matches!(e, HotplugEvent::Left(d) if d.serial() == Some("B"))));
        assert!(events
            .iter()
            .any(|e| matches!(e, HotplugEvent::Arrived(d) if d.mode == DeviceMode::Accessory)));
        assert!(diff(&a, &a).is_empty());
    }

    #[test]
    fn watcher_reports_a_mode_switch() {
        let state = std::sync::Arc::new(std::sync::Mutex::new(vec![samsung("A", &[1], true)]));
        let source = {
            let state = state.clone();
            move || -> Result<Vec<UsbDevice>, EnumerateError> { Ok(state.lock().unwrap().clone()) }
        };
        let watcher = Watcher::start(
            source,
            |_| std::thread::sleep(Duration::from_millis(5)),
            Duration::from_millis(5),
        )
        .unwrap();
        assert_eq!(watcher.initial().len(), 1);
        let identity = watcher.initial()[0].identity().unwrap();
        *state.lock().unwrap() = vec![accessory(0x2D01, Some("A"), &[1])];
        let mut arrived = None;
        for _ in 0..2 {
            match watcher.recv_timeout(Duration::from_secs(5)).expect("event") {
                HotplugEvent::Left(d) => assert_eq!(d.mode, DeviceMode::NormalDebugging),
                HotplugEvent::Arrived(d) => arrived = Some(d),
                other => panic!("{other:?}"),
            }
        }
        let arrived = arrived.unwrap();
        assert!(matches!(
            correlate(&identity, &[arrived]),
            Correlation::Accessory(d) if d.mode == DeviceMode::AccessoryDebugging
        ));
    }

    #[test]
    fn port_location_display() {
        assert_eq!(PortLocation::new("2", [1, 4]).to_string(), "2-1.4");
        assert_eq!(PortLocation::new("2", []).to_string(), "2-?");
    }
}
