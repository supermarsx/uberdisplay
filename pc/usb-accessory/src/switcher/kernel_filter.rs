//! Client for the UberDisplay USB filter driver (`uberdisplay_usbflt`).
//!
//! The driver sits under a tablet's function driver on Windows and can send
//! the accessory requests to a tablet in normal mode with USB debugging off,
//! which no user-mode path can. This module talks to its control device.
//!
//! Written against `pc/windows-usb-driver/IOCTL.md` and
//! `include/uberdisplay_usb_ioctl.h`, ABI 1.0. The layouts below are byte-for-byte that header: packed, little
//! endian. They are encoded and decoded by hand, so they are tested on every
//! platform; only [`ControlDevice`] is Windows code.
//!
//! The driver offers no general control-transfer passthrough, only requests
//! 51, 52 and 53 through dedicated calls.

use std::fmt;
use std::time::Duration;

use crate::aoa::{self, AccessoryIdentity, ControlError, ControlPipe, SwitchReport};
use crate::discover::AndroidDevice;

use super::{Availability, SwitchError, Switcher};

/// ABI major version this client speaks.
pub const ABI_MAJOR: u16 = 1;
/// Service name of the filter driver.
pub const SERVICE_NAME: &str = "uberdisplay_usbflt";
/// Fixed name of the control device.
pub const CONTROL_DEVICE_PATH: &str = r"\\.\UberDisplayUsbFlt";
/// Device interface class of the control device.
pub const CONTROL_INTERFACE_GUID: &str = "{7F3A1C40-2B6E-4E5A-9B2D-6C1E8A4D9F01}";
/// Device interface class the driver package's WinUSB INF gives a tablet in
/// accessory mode.
pub const ACCESSORY_INTERFACE_GUID: &str = "{7F3A1C41-2B6E-4E5A-9B2D-6C1E8A4D9F02}";

const fn ctl_code(function: u32, access: u32) -> u32 {
    // CTL_CODE(0x8000, function, METHOD_BUFFERED, access)
    (0x8000 << 16) | (access << 14) | (function << 2)
}
const READ: u32 = 1;
const WRITE: u32 = 2;

pub const IOCTL_GET_VERSION: u32 = ctl_code(0x800, READ);
pub const IOCTL_ENUM_DEVICES: u32 = ctl_code(0x801, READ);
pub const IOCTL_AOA_GET_PROTOCOL: u32 = ctl_code(0x802, READ);
pub const IOCTL_AOA_SEND_STRING: u32 = ctl_code(0x803, WRITE);
pub const IOCTL_AOA_START: u32 = ctl_code(0x804, WRITE);
pub const IOCTL_AOA_LEAVE: u32 = ctl_code(0x805, WRITE);
pub const IOCTL_GET_CONFIG: u32 = ctl_code(0x806, READ);
pub const IOCTL_SET_CONFIG: u32 = ctl_code(0x807, WRITE);

pub const VERSION_STATUS_SIZE: usize = 28;
pub const ENUM_HEADER_SIZE: usize = 24;
pub const SERIAL_CHARS: usize = 64;
pub const LOCATION_CHARS: usize = 128;
pub const DEVICE_ENTRY_SIZE: usize = 8 + 2 * 8 + 2 * SERIAL_CHARS + 2 * LOCATION_CHARS;
pub const AOA_PROTOCOL_SIZE: usize = 16;
pub const STRING_DATA_SIZE: usize = 256;
pub const SEND_STRING_SIZE: usize = 8 + 4 + STRING_DATA_SIZE;
pub const LEAVE_RESULT_SIZE: usize = 16;
pub const ALLOW_LIST_MAX: usize = 16;
pub const CONFIG_SIZE: usize = 12 + 2 * ALLOW_LIST_MAX;

/// Failure talking to the driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverError {
    /// This build has no connection to a driver: not Windows.
    NotConnected,
    /// The control device does not exist: the driver is not installed or not
    /// loaded (it loads when a tablet it filters is attached).
    NotInstalled,
    /// The control device refused the open.
    AccessDenied,
    /// The driver speaks another ABI major version.
    AbiMismatch { major: u16, minor: u16 },
    /// The driver no longer knows the device (it re-enumerated or left).
    DeviceGone,
    /// A reply was shorter than its structure or inconsistent.
    BadReply(&'static str),
    /// The caller's values cannot be sent.
    InvalidInput(String),
    /// The operation is not part of ABI 1.0.
    NotInAbi(&'static str),
    /// Any other Win32 error from the call.
    Os(u32),
}

impl fmt::Display for DriverError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DriverError::NotConnected => {
                write!(f, "the USB filter driver exists on Windows only")
            }
            DriverError::NotInstalled => {
                write!(f, "the UberDisplay USB filter driver is not installed or not loaded")
            }
            DriverError::AccessDenied => {
                write!(f, "access to the USB filter driver was denied")
            }
            DriverError::AbiMismatch { major, minor } => write!(
                f,
                "the USB filter driver speaks ABI {major}.{minor}, this program speaks {ABI_MAJOR}.x"
            ),
            DriverError::DeviceGone => write!(f, "the driver no longer has that device"),
            DriverError::BadReply(what) => write!(f, "malformed driver reply: {what}"),
            DriverError::InvalidInput(what) => write!(f, "{what}"),
            DriverError::NotInAbi(what) => {
                write!(f, "not supported by this driver version: {what}")
            }
            DriverError::Os(code) => write!(f, "driver call failed with Windows error {code}"),
        }
    }
}

impl std::error::Error for DriverError {}

/// `UD_VERSION_STATUS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VersionStatus {
    pub abi_major: u16,
    pub abi_minor: u16,
    pub driver_version: (u16, u16, u16),
    pub enabled: bool,
    pub auto_switch: bool,
    /// Filter instances currently attached to devices.
    pub attached_devices: u32,
    pub kmdf_version: (u32, u32),
}

/// `UD_MODE_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterMode {
    Unknown,
    Normal,
    NormalDebugging,
    Accessory,
    AccessoryDebugging,
    Other(u16),
}

/// `UD_PREFER_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreferredMode {
    Unset,
    /// Leave the tablet in normal mode and use the adb bridge.
    DebugBridge,
    /// Switch the tablet into accessory mode.
    Accessory,
    Other(u8),
}

impl PreferredMode {
    fn from_u16(v: u16) -> Self {
        match v {
            0 => PreferredMode::Unset,
            1 => PreferredMode::DebugBridge,
            2 => PreferredMode::Accessory,
            v => PreferredMode::Other(v as u8),
        }
    }
    fn to_u8(self) -> u8 {
        match self {
            PreferredMode::Unset => 0,
            PreferredMode::DebugBridge => 1,
            PreferredMode::Accessory => 2,
            PreferredMode::Other(v) => v,
        }
    }
}

/// `UD_LOG_*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Off,
    Error,
    Warn,
    Info,
    Verbose,
}

impl LogLevel {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => LogLevel::Off,
            1 => LogLevel::Error,
            2 => LogLevel::Warn,
            3 => LogLevel::Info,
            _ => LogLevel::Verbose,
        }
    }
}

/// `UD_DEVICE_ENTRY`: one device the filter is attached to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterDevice {
    /// The driver's handle for the device, valid until it re-enumerates.
    pub cookie: u64,
    pub vendor_id: u16,
    pub product_id: u16,
    pub mode: FilterMode,
    /// Preferred mode the driver resolved for this device.
    pub preferred_mode: PreferredMode,
    pub usb_address: u16,
    /// 0 unknown, 1 usbccgp, 2 dg_ssudbus, 3 other.
    pub parent_kind: u16,
    /// Last protocol version request 51 returned; 0 if never asked.
    pub aoa_protocol: u16,
    pub on_allow_list: bool,
    pub adb_interface_seen: bool,
    pub serial: String,
    pub location: String,
}

/// `UD_LEAVE_RESULT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LeaveResult {
    /// 0 nothing attempted, 1 the port was cycled.
    pub method: u32,
    /// NTSTATUS of the attempt; 0 is success.
    pub nt_status: i32,
}

/// `UD_CONFIG`: the driver's persisted settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterConfig {
    pub enabled: bool,
    /// Switch an allowed tablet to accessory mode as soon as it attaches.
    pub auto_switch_on_attach: bool,
    pub log_level: LogLevel,
    pub default_preferred_mode: PreferredMode,
    /// Vendor ids the driver may switch. At most [`ALLOW_LIST_MAX`].
    pub allow_list_vids: Vec<u16>,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}
fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}
fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}
fn utf16_at(b: &[u8], at: usize, chars: usize) -> String {
    let units: Vec<u16> = (0..chars)
        .map(|i| u16_at(b, at + 2 * i))
        .take_while(|&c| c != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

impl VersionStatus {
    pub fn decode(b: &[u8]) -> Result<Self, DriverError> {
        if b.len() < VERSION_STATUS_SIZE {
            return Err(DriverError::BadReply("version status too short"));
        }
        let flags = u32_at(b, 12);
        let kmdf = u64_at(b, 20);
        Ok(VersionStatus {
            abi_major: u16_at(b, 0),
            abi_minor: u16_at(b, 2),
            driver_version: (u16_at(b, 4), u16_at(b, 6), u16_at(b, 8)),
            enabled: flags & 1 != 0,
            auto_switch: flags & 2 != 0,
            attached_devices: u32_at(b, 16),
            kmdf_version: ((kmdf >> 32) as u32, kmdf as u32),
        })
    }
}

impl FilterDevice {
    pub fn decode(b: &[u8]) -> Result<Self, DriverError> {
        if b.len() < DEVICE_ENTRY_SIZE {
            return Err(DriverError::BadReply("device entry too short"));
        }
        let flags = u16_at(b, 22);
        Ok(FilterDevice {
            cookie: u64_at(b, 0),
            vendor_id: u16_at(b, 8),
            product_id: u16_at(b, 10),
            mode: match u16_at(b, 12) {
                0 => FilterMode::Unknown,
                1 => FilterMode::Normal,
                2 => FilterMode::NormalDebugging,
                3 => FilterMode::Accessory,
                4 => FilterMode::AccessoryDebugging,
                v => FilterMode::Other(v),
            },
            preferred_mode: PreferredMode::from_u16(u16_at(b, 14)),
            usb_address: u16_at(b, 16),
            parent_kind: u16_at(b, 18),
            aoa_protocol: u16_at(b, 20),
            on_allow_list: flags & 1 != 0,
            adb_interface_seen: flags & 2 != 0,
            serial: utf16_at(b, 24, SERIAL_CHARS),
            location: utf16_at(b, 24 + 2 * SERIAL_CHARS, LOCATION_CHARS),
        })
    }
}

impl FilterConfig {
    pub fn decode(b: &[u8]) -> Result<Self, DriverError> {
        if b.len() < CONFIG_SIZE || u32_at(b, 0) as usize != CONFIG_SIZE {
            return Err(DriverError::BadReply("configuration has the wrong size"));
        }
        let count = (u16_at(b, 8) as usize).min(ALLOW_LIST_MAX);
        Ok(FilterConfig {
            enabled: b[4] != 0,
            auto_switch_on_attach: b[5] != 0,
            log_level: LogLevel::from_u8(b[6]),
            default_preferred_mode: PreferredMode::from_u16(b[7] as u16),
            allow_list_vids: (0..count).map(|i| u16_at(b, 12 + 2 * i)).collect(),
        })
    }

    pub fn encode(&self) -> Result<[u8; CONFIG_SIZE], DriverError> {
        if self.allow_list_vids.len() > ALLOW_LIST_MAX {
            return Err(DriverError::InvalidInput(format!(
                "the allow-list holds at most {ALLOW_LIST_MAX} vendor ids"
            )));
        }
        let mut b = [0u8; CONFIG_SIZE];
        b[0..4].copy_from_slice(&(CONFIG_SIZE as u32).to_le_bytes());
        b[4] = self.enabled as u8;
        b[5] = self.auto_switch_on_attach as u8;
        b[6] = self.log_level as u8;
        b[7] = self.default_preferred_mode.to_u8();
        b[8..10].copy_from_slice(&(self.allow_list_vids.len() as u16).to_le_bytes());
        for (i, vid) in self.allow_list_vids.iter().enumerate() {
            b[12 + 2 * i..14 + 2 * i].copy_from_slice(&vid.to_le_bytes());
        }
        Ok(b)
    }
}

/// `UD_AOA_SEND_STRING`. The driver appends the terminating NUL itself.
pub fn encode_send_string(
    cookie: u64,
    index: u16,
    text: &[u8],
) -> Result<[u8; SEND_STRING_SIZE], DriverError> {
    if index > 5 {
        return Err(DriverError::InvalidInput(format!("no accessory string {index}")));
    }
    if text.len() >= STRING_DATA_SIZE || text.contains(&0) {
        return Err(DriverError::InvalidInput(
            "an accessory string must be shorter than 256 bytes and contain no NUL".into(),
        ));
    }
    let mut b = [0u8; SEND_STRING_SIZE];
    b[0..8].copy_from_slice(&cookie.to_le_bytes());
    b[8..10].copy_from_slice(&index.to_le_bytes());
    b[10..12].copy_from_slice(&(text.len() as u16).to_le_bytes());
    b[12..12 + text.len()].copy_from_slice(text);
    Ok(b)
}

/// Result of one device I/O control call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IoctlReply {
    /// Bytes the driver wrote to the output buffer.
    pub bytes: usize,
    /// The output buffer was too small for everything (`ERROR_MORE_DATA`).
    pub more_data: bool,
}

/// The raw call to the control device.
pub trait IoctlTransport {
    fn ioctl(&self, code: u32, input: &[u8], output: &mut [u8]) -> Result<IoctlReply, DriverError>;
}

/// What the filter driver can be asked to do.
pub trait DriverControl {
    /// Driver version and global state. Fails with `AbiMismatch` when the
    /// driver's ABI major version is not [`ABI_MAJOR`].
    fn version(&self) -> Result<VersionStatus, DriverError>;
    /// The devices the filter is attached to.
    fn list_devices(&self) -> Result<Vec<FilterDevice>, DriverError>;
    /// Request 51. Read-only for the tablet. 0 means no accessory support.
    fn get_protocol(&self, cookie: u64) -> Result<u16, DriverError>;
    /// Request 52 for one identity string (ids 0 to 5), without a NUL.
    fn send_string(&self, cookie: u64, index: u16, text: &str) -> Result<(), DriverError>;
    /// Request 53. Changes device state; the cookie is stale afterwards.
    fn start_accessory(&self, cookie: u64) -> Result<(), DriverError>;
    /// Tries to bring a tablet back from accessory mode. Changes device state.
    fn leave_accessory(&self, cookie: u64) -> Result<LeaveResult, DriverError>;
    fn get_config(&self) -> Result<FilterConfig, DriverError>;
    /// Persists settings: enabled, auto-switch, log level, default preferred
    /// mode and the vendor allow-list.
    fn set_config(&self, config: &FilterConfig) -> Result<(), DriverError>;
    /// ABI 1.0 has one default preferred mode and reports the resolved mode
    /// per device, but has no call to store one per device.
    fn set_device_preferred_mode(
        &self,
        _serial: &str,
        _mode: PreferredMode,
    ) -> Result<(), DriverError> {
        Err(DriverError::NotInAbi("per-device preferred mode"))
    }
}

/// [`DriverControl`] over any [`IoctlTransport`].
pub struct FilterClient<T: IoctlTransport> {
    transport: T,
}

impl<T: IoctlTransport> FilterClient<T> {
    pub fn new(transport: T) -> Self {
        FilterClient { transport }
    }

    fn call(&self, code: u32, input: &[u8], output: &mut [u8], need: usize) -> Result<(), DriverError> {
        let reply = self.transport.ioctl(code, input, output)?;
        if reply.bytes < need {
            return Err(DriverError::BadReply("reply shorter than its structure"));
        }
        Ok(())
    }
}

impl<T: IoctlTransport> DriverControl for FilterClient<T> {
    fn version(&self) -> Result<VersionStatus, DriverError> {
        let mut out = [0u8; VERSION_STATUS_SIZE];
        self.call(IOCTL_GET_VERSION, &[], &mut out, VERSION_STATUS_SIZE)?;
        let v = VersionStatus::decode(&out)?;
        if v.abi_major != ABI_MAJOR {
            return Err(DriverError::AbiMismatch {
                major: v.abi_major,
                minor: v.abi_minor,
            });
        }
        Ok(v)
    }

    fn list_devices(&self) -> Result<Vec<FilterDevice>, DriverError> {
        let mut capacity = 32usize;
        for _ in 0..4 {
            let mut out = vec![0u8; ENUM_HEADER_SIZE + capacity * DEVICE_ENTRY_SIZE];
            let reply = self.transport.ioctl(IOCTL_ENUM_DEVICES, &[], &mut out)?;
            if reply.bytes < ENUM_HEADER_SIZE {
                return Err(DriverError::BadReply("device list header too short"));
            }
            let entry_size = u32_at(&out, 4) as usize;
            let count = u32_at(&out, 8) as usize;
            let returned = u32_at(&out, 12) as usize;
            if u32_at(&out, 0) as usize != ENUM_HEADER_SIZE || entry_size < DEVICE_ENTRY_SIZE {
                return Err(DriverError::BadReply("device list has unexpected sizes"));
            }
            if returned < count || reply.more_data {
                // Devices arrived between calls, or there are more than fit.
                capacity = count.max(capacity) + 8;
                continue;
            }
            if reply.bytes < ENUM_HEADER_SIZE + returned * entry_size {
                return Err(DriverError::BadReply("device list is truncated"));
            }
            return (0..returned)
                .map(|i| FilterDevice::decode(&out[ENUM_HEADER_SIZE + i * entry_size..]))
                .collect();
        }
        Err(DriverError::BadReply("device list kept growing"))
    }

    fn get_protocol(&self, cookie: u64) -> Result<u16, DriverError> {
        let mut out = [0u8; AOA_PROTOCOL_SIZE];
        self.call(IOCTL_AOA_GET_PROTOCOL, &cookie.to_le_bytes(), &mut out, AOA_PROTOCOL_SIZE)?;
        if u64_at(&out, 0) != cookie {
            return Err(DriverError::BadReply("protocol reply is for another device"));
        }
        Ok(u16_at(&out, 8))
    }

    fn send_string(&self, cookie: u64, index: u16, text: &str) -> Result<(), DriverError> {
        let input = encode_send_string(cookie, index, text.as_bytes())?;
        self.call(IOCTL_AOA_SEND_STRING, &input, &mut [], 0)
    }

    fn start_accessory(&self, cookie: u64) -> Result<(), DriverError> {
        self.call(IOCTL_AOA_START, &cookie.to_le_bytes(), &mut [], 0)
    }

    fn leave_accessory(&self, cookie: u64) -> Result<LeaveResult, DriverError> {
        let mut out = [0u8; LEAVE_RESULT_SIZE];
        self.call(IOCTL_AOA_LEAVE, &cookie.to_le_bytes(), &mut out, LEAVE_RESULT_SIZE)?;
        Ok(LeaveResult {
            method: u32_at(&out, 8),
            nt_status: u32_at(&out, 12) as i32,
        })
    }

    fn get_config(&self) -> Result<FilterConfig, DriverError> {
        let mut out = [0u8; CONFIG_SIZE];
        self.call(IOCTL_GET_CONFIG, &[], &mut out, CONFIG_SIZE)?;
        FilterConfig::decode(&out)
    }

    fn set_config(&self, config: &FilterConfig) -> Result<(), DriverError> {
        self.call(IOCTL_SET_CONFIG, &config.encode()?, &mut [], 0)
    }
}

/// A [`DriverControl`] with no driver behind it: every call fails with
/// [`DriverError::NotConnected`]. It is what non-Windows builds get, so that
/// host code can hold a `dyn DriverControl` on every platform.
#[derive(Debug, Clone, Copy, Default)]
pub struct NotConnected;

impl DriverControl for NotConnected {
    fn version(&self) -> Result<VersionStatus, DriverError> {
        Err(DriverError::NotConnected)
    }
    fn list_devices(&self) -> Result<Vec<FilterDevice>, DriverError> {
        Err(DriverError::NotConnected)
    }
    fn get_protocol(&self, _: u64) -> Result<u16, DriverError> {
        Err(DriverError::NotConnected)
    }
    fn send_string(&self, _: u64, _: u16, _: &str) -> Result<(), DriverError> {
        Err(DriverError::NotConnected)
    }
    fn start_accessory(&self, _: u64) -> Result<(), DriverError> {
        Err(DriverError::NotConnected)
    }
    fn leave_accessory(&self, _: u64) -> Result<LeaveResult, DriverError> {
        Err(DriverError::NotConnected)
    }
    fn get_config(&self) -> Result<FilterConfig, DriverError> {
        Err(DriverError::NotConnected)
    }
    fn set_config(&self, _: &FilterConfig) -> Result<(), DriverError> {
        Err(DriverError::NotConnected)
    }
}

/// Opens the driver for queries only. On other systems than Windows this is
/// [`NotConnected`].
pub fn connect_read_only() -> Result<Box<dyn DriverControl>, DriverError> {
    #[cfg(target_os = "windows")]
    {
        Ok(Box::new(FilterClient::new(ControlDevice::open(false)?)))
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(Box::new(NotConnected))
    }
}

/// Opens the driver with the right to change device state and settings.
pub fn connect_read_write() -> Result<Box<dyn DriverControl>, DriverError> {
    #[cfg(target_os = "windows")]
    {
        Ok(Box::new(FilterClient::new(ControlDevice::open(true)?)))
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(Box::new(NotConnected))
    }
}

/// Picks the driver's entry for a tablet: same serial number, vendor and
/// product id, and exactly one such entry.
pub fn match_device<'a>(
    devices: &'a [FilterDevice],
    device: &AndroidDevice,
) -> Result<&'a FilterDevice, SwitchError> {
    let serial = device.serial().ok_or(SwitchError::NoSerial)?;
    let mut matching = devices.iter().filter(|d| {
        d.serial == serial
            && d.vendor_id == device.device.vendor_id
            && d.product_id == device.device.product_id
    });
    match (matching.next(), matching.next()) {
        (Some(d), None) => Ok(d),
        (None, _) => Err(SwitchError::Unavailable(
            "the USB filter driver is not attached to this tablet".into(),
        )),
        (Some(_), Some(_)) => Err(SwitchError::Unavailable(
            "the USB filter driver reports several devices with this serial number".into(),
        )),
    }
}

/// The accessory requests of one device, through the driver.
pub struct FilterPipe<'a> {
    pub driver: &'a dyn DriverControl,
    pub cookie: u64,
}

fn control_error(e: DriverError) -> ControlError {
    match e {
        DriverError::DeviceGone => ControlError::Disconnected,
        DriverError::AccessDenied => ControlError::AccessDenied,
        // ERROR_GEN_FAILURE is all the driver reports for a failed control
        // transfer, stall and timeout alike. For request 51 that reads as
        // "no accessory support", which is the common cause.
        DriverError::Os(31) => ControlError::Stall,
        // ERROR_SEM_TIMEOUT, ERROR_TIMEOUT
        DriverError::Os(121) | DriverError::Os(1460) => ControlError::Timeout,
        other => ControlError::Other(other.to_string()),
    }
}

impl ControlPipe for FilterPipe<'_> {
    fn control_in(
        &mut self,
        request: u8,
        _value: u16,
        _index: u16,
        buf: &mut [u8],
        _timeout: Duration,
    ) -> Result<usize, ControlError> {
        if request != aoa::REQ_GET_PROTOCOL || buf.len() < 2 {
            return Err(ControlError::Other("the driver only forwards request 51".into()));
        }
        let protocol = self.driver.get_protocol(self.cookie).map_err(control_error)?;
        buf[..2].copy_from_slice(&protocol.to_le_bytes());
        Ok(2)
    }

    fn control_out(
        &mut self,
        request: u8,
        _value: u16,
        index: u16,
        data: &[u8],
        _timeout: Duration,
    ) -> Result<(), ControlError> {
        match request {
            aoa::REQ_SEND_STRING => {
                // `aoa` hands over the NUL-terminated form; the driver adds
                // the NUL itself.
                let text = data.strip_suffix(&[0]).unwrap_or(data);
                let text = std::str::from_utf8(text)
                    .map_err(|_| ControlError::Other("string is not UTF-8".into()))?;
                self.driver.send_string(self.cookie, index, text)
            }
            aoa::REQ_START => self.driver.start_accessory(self.cookie),
            _ => return Err(ControlError::Other("the driver only forwards requests 52 and 53".into())),
        }
        .map_err(control_error)
    }
}

fn unavailable(e: DriverError) -> SwitchError {
    SwitchError::Unavailable(e.to_string())
}

/// Checks that the driver may act on `device` and returns its cookie.
pub fn prepare(driver: &dyn DriverControl, device: &AndroidDevice) -> Result<u64, SwitchError> {
    let version = driver.version().map_err(unavailable)?;
    if !version.enabled {
        return Err(SwitchError::Unavailable(
            "the USB filter driver is installed but turned off".into(),
        ));
    }
    let devices = driver.list_devices().map_err(unavailable)?;
    let entry = match_device(&devices, device)?;
    if !entry.on_allow_list {
        return Err(SwitchError::Unavailable(format!(
            "vendor {:04X} is not on the USB filter driver's allow-list",
            entry.vendor_id
        )));
    }
    Ok(entry.cookie)
}

/// The filter-driver back end.
#[derive(Debug, Clone, Copy, Default)]
pub struct FilterSwitcher;

impl Switcher for FilterSwitcher {
    fn name(&self) -> &'static str {
        "kernel_filter"
    }

    fn availability(&self, device: &AndroidDevice) -> Availability {
        if device.mode.is_accessory() {
            return Availability::Unavailable("already in accessory mode".into());
        }
        let checked = connect_read_only()
            .map_err(unavailable)
            .and_then(|driver| prepare(driver.as_ref(), device));
        match checked {
            Ok(_) => Availability::Ready,
            Err(e) => Availability::Unavailable(e.to_string()),
        }
    }

    fn probe(&self, device: &AndroidDevice) -> Result<u16, SwitchError> {
        let driver = connect_read_only().map_err(unavailable)?;
        let cookie = prepare(driver.as_ref(), device)?;
        let mut pipe = FilterPipe {
            driver: driver.as_ref(),
            cookie,
        };
        Ok(aoa::get_protocol(&mut pipe)?)
    }

    fn switch(
        &self,
        device: &AndroidDevice,
        identity: &AccessoryIdentity,
    ) -> Result<SwitchReport, SwitchError> {
        if device.identity().is_none() {
            return Err(SwitchError::NoSerial);
        }
        let driver = connect_read_write().map_err(unavailable)?;
        let cookie = prepare(driver.as_ref(), device)?;
        let mut pipe = FilterPipe {
            driver: driver.as_ref(),
            cookie,
        };
        Ok(aoa::switch_to_accessory(&mut pipe, identity)?)
    }
}

#[cfg(target_os = "windows")]
pub use windows_impl::ControlDevice;

#[cfg(target_os = "windows")]
mod windows_impl {
    use super::{DriverError, IoctlReply, IoctlTransport, CONTROL_DEVICE_PATH};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::*;
    use windows_sys::Win32::Storage::FileSystem::*;
    use windows_sys::Win32::System::IO::DeviceIoControl;

    /// An open handle to the driver's control device.
    pub struct ControlDevice(HANDLE);

    // SAFETY: the handle is only used for synchronous DeviceIoControl calls,
    // which Windows allows from any thread.
    unsafe impl Send for ControlDevice {}

    impl ControlDevice {
        /// `write` asks for the access the state-changing calls need.
        pub fn open(write: bool) -> Result<Self, DriverError> {
            let path = crate::win::wide(CONTROL_DEVICE_PATH);
            let access = if write {
                GENERIC_READ | GENERIC_WRITE
            } else {
                GENERIC_READ
            };
            // SAFETY: `path` is NUL-terminated and outlives the call.
            let handle = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    access,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    null(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    null_mut(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return Err(match unsafe { GetLastError() } {
                    ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => DriverError::NotInstalled,
                    ERROR_ACCESS_DENIED => DriverError::AccessDenied,
                    code => DriverError::Os(code),
                });
            }
            Ok(ControlDevice(handle))
        }
    }

    impl Drop for ControlDevice {
        fn drop(&mut self) {
            // SAFETY: the handle is valid and closed exactly once.
            unsafe { CloseHandle(self.0) };
        }
    }

    impl IoctlTransport for ControlDevice {
        fn ioctl(
            &self,
            code: u32,
            input: &[u8],
            output: &mut [u8],
        ) -> Result<IoctlReply, DriverError> {
            let mut bytes = 0u32;
            // SAFETY: both buffers are valid for their stated lengths for
            // the whole synchronous call.
            let ok = unsafe {
                DeviceIoControl(
                    self.0,
                    code,
                    if input.is_empty() { null() } else { input.as_ptr().cast() },
                    input.len() as u32,
                    if output.is_empty() { null_mut() } else { output.as_mut_ptr().cast() },
                    output.len() as u32,
                    &mut bytes,
                    null_mut(),
                )
            };
            if ok != 0 {
                return Ok(IoctlReply {
                    bytes: bytes as usize,
                    more_data: false,
                });
            }
            match unsafe { GetLastError() } {
                ERROR_MORE_DATA => Ok(IoctlReply {
                    bytes: bytes as usize,
                    more_data: true,
                }),
                ERROR_NOT_FOUND => Err(DriverError::DeviceGone),
                ERROR_ACCESS_DENIED => Err(DriverError::AccessDenied),
                code => Err(DriverError::Os(code)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discover::tests::dev;
    use crate::discover::classify;
    use std::cell::RefCell;

    #[test]
    fn ioctl_codes_match_the_header() {
        assert_eq!(IOCTL_GET_VERSION, 0x8000_6000);
        assert_eq!(IOCTL_ENUM_DEVICES, 0x8000_6004);
        assert_eq!(IOCTL_AOA_GET_PROTOCOL, 0x8000_6008);
        assert_eq!(IOCTL_AOA_SEND_STRING, 0x8000_A00C);
        assert_eq!(IOCTL_AOA_START, 0x8000_A010);
        assert_eq!(IOCTL_AOA_LEAVE, 0x8000_A014);
        assert_eq!(IOCTL_GET_CONFIG, 0x8000_6018);
        assert_eq!(IOCTL_SET_CONFIG, 0x8000_A01C);
    }

    #[test]
    fn structure_sizes_match_the_header() {
        assert_eq!(VERSION_STATUS_SIZE, 28);
        assert_eq!(ENUM_HEADER_SIZE, 24);
        assert_eq!(DEVICE_ENTRY_SIZE, 408);
        assert_eq!(AOA_PROTOCOL_SIZE, 16);
        assert_eq!(LEAVE_RESULT_SIZE, 16);
        assert_eq!(SEND_STRING_SIZE, 268);
        assert_eq!(CONFIG_SIZE, 44);
    }

    fn entry(cookie: u64, vid: u16, pid: u16, mode: u16, flags: u16, serial: &str) -> Vec<u8> {
        let mut b = vec![0u8; DEVICE_ENTRY_SIZE];
        b[0..8].copy_from_slice(&cookie.to_le_bytes());
        b[8..10].copy_from_slice(&vid.to_le_bytes());
        b[10..12].copy_from_slice(&pid.to_le_bytes());
        b[12..14].copy_from_slice(&mode.to_le_bytes());
        b[14..16].copy_from_slice(&2u16.to_le_bytes());
        b[18..20].copy_from_slice(&2u16.to_le_bytes());
        b[22..24].copy_from_slice(&flags.to_le_bytes());
        for (i, c) in serial.encode_utf16().enumerate() {
            b[24 + 2 * i..26 + 2 * i].copy_from_slice(&c.to_le_bytes());
        }
        for (i, c) in "Port_#0003.Hub_#0001".encode_utf16().enumerate() {
            let at = 24 + 2 * SERIAL_CHARS + 2 * i;
            b[at..at + 2].copy_from_slice(&c.to_le_bytes());
        }
        b
    }

    /// A driver in software: answers the calls the way the header says.
    #[derive(Default)]
    struct FakeDriver {
        abi_major: u16,
        flags: u32,
        entries: Vec<Vec<u8>>,
        config: RefCell<Vec<u8>>,
        calls: RefCell<Vec<(u32, Vec<u8>)>>,
        /// Largest number of entries the fake copies per call, to exercise
        /// the buffer-overflow path.
        truncate_first: RefCell<Option<usize>>,
    }

    impl IoctlTransport for &FakeDriver {
        fn ioctl(&self, code: u32, input: &[u8], output: &mut [u8]) -> Result<IoctlReply, DriverError> {
            self.calls.borrow_mut().push((code, input.to_vec()));
            let done = |bytes| Ok(IoctlReply { bytes, more_data: false });
            match code {
                IOCTL_GET_VERSION => {
                    output[0..2].copy_from_slice(&self.abi_major.to_le_bytes());
                    output[4..6].copy_from_slice(&7u16.to_le_bytes());
                    output[12..16].copy_from_slice(&self.flags.to_le_bytes());
                    output[16..20].copy_from_slice(&(self.entries.len() as u32).to_le_bytes());
                    output[20..28].copy_from_slice(&((1u64 << 32) | 33).to_le_bytes());
                    done(VERSION_STATUS_SIZE)
                }
                IOCTL_ENUM_DEVICES => {
                    let fit = (output.len() - ENUM_HEADER_SIZE) / DEVICE_ENTRY_SIZE;
                    let limit = self.truncate_first.borrow_mut().take().unwrap_or(usize::MAX);
                    let returned = self.entries.len().min(fit).min(limit);
                    let total = ENUM_HEADER_SIZE + self.entries.len() * DEVICE_ENTRY_SIZE;
                    for (i, v) in [
                        ENUM_HEADER_SIZE,
                        DEVICE_ENTRY_SIZE,
                        self.entries.len(),
                        returned,
                        total,
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        output[4 * i..4 * i + 4].copy_from_slice(&(v as u32).to_le_bytes());
                    }
                    for (i, e) in self.entries.iter().take(returned).enumerate() {
                        let at = ENUM_HEADER_SIZE + i * DEVICE_ENTRY_SIZE;
                        output[at..at + DEVICE_ENTRY_SIZE].copy_from_slice(e);
                    }
                    Ok(IoctlReply {
                        bytes: ENUM_HEADER_SIZE + returned * DEVICE_ENTRY_SIZE,
                        more_data: returned < self.entries.len(),
                    })
                }
                IOCTL_AOA_GET_PROTOCOL => {
                    if input != 11u64.to_le_bytes() {
                        return Err(DriverError::DeviceGone);
                    }
                    output[0..8].copy_from_slice(input);
                    output[8..10].copy_from_slice(&2u16.to_le_bytes());
                    done(AOA_PROTOCOL_SIZE)
                }
                IOCTL_AOA_SEND_STRING | IOCTL_AOA_START => done(0),
                IOCTL_AOA_LEAVE => {
                    output[0..8].copy_from_slice(input);
                    output[8..12].copy_from_slice(&1u32.to_le_bytes());
                    output[12..16].copy_from_slice(&(-1073741823i32).to_le_bytes());
                    done(LEAVE_RESULT_SIZE)
                }
                IOCTL_GET_CONFIG => {
                    let c = self.config.borrow();
                    output[..c.len()].copy_from_slice(&c);
                    done(c.len())
                }
                IOCTL_SET_CONFIG => {
                    *self.config.borrow_mut() = input.to_vec();
                    done(0)
                }
                _ => Err(DriverError::Os(1)),
            }
        }
    }

    fn fake() -> FakeDriver {
        FakeDriver {
            abi_major: 1,
            flags: 1,
            entries: vec![
                entry(10, 0x04E8, 0x6860, 1, 1, "OTHER"),
                entry(11, 0x04E8, 0x6860, 1, 1, "R52T10C0JHF"),
            ],
            ..Default::default()
        }
    }

    #[test]
    fn version_is_decoded_and_abi_checked() {
        let f = fake();
        let v = FilterClient::new(&f).version().unwrap();
        assert_eq!(v.driver_version, (7, 0, 0));
        assert!(v.enabled && !v.auto_switch);
        assert_eq!(v.attached_devices, 2);
        assert_eq!(v.kmdf_version, (1, 33));

        let mut f = fake();
        f.abi_major = 2;
        assert_eq!(
            FilterClient::new(&f).version(),
            Err(DriverError::AbiMismatch { major: 2, minor: 0 })
        );
    }

    #[test]
    fn devices_are_decoded() {
        let f = fake();
        let devices = FilterClient::new(&f).list_devices().unwrap();
        assert_eq!(devices.len(), 2);
        let d = &devices[1];
        assert_eq!(d.cookie, 11);
        assert_eq!((d.vendor_id, d.product_id), (0x04E8, 0x6860));
        assert_eq!(d.mode, FilterMode::Normal);
        assert_eq!(d.preferred_mode, PreferredMode::Accessory);
        assert_eq!(d.parent_kind, 2);
        assert!(d.on_allow_list && !d.adb_interface_seen);
        assert_eq!(d.serial, "R52T10C0JHF");
        assert_eq!(d.location, "Port_#0003.Hub_#0001");
    }

    #[test]
    fn a_truncated_device_list_is_asked_for_again() {
        let f = fake();
        *f.truncate_first.borrow_mut() = Some(1);
        let devices = FilterClient::new(&f).list_devices().unwrap();
        assert_eq!(devices.len(), 2);
        assert_eq!(f.calls.borrow().len(), 2);
    }

    #[test]
    fn config_round_trips_through_the_exact_layout() {
        let config = FilterConfig {
            enabled: true,
            auto_switch_on_attach: false,
            log_level: LogLevel::Info,
            default_preferred_mode: PreferredMode::Accessory,
            allow_list_vids: vec![0x04E8, 0x18D1],
        };
        let bytes = config.encode().unwrap();
        assert_eq!(
            &bytes[..16],
            &[44, 0, 0, 0, 1, 0, 3, 2, 2, 0, 0, 0, 0xE8, 0x04, 0xD1, 0x18]
        );
        assert!(bytes[16..].iter().all(|&b| b == 0));

        let f = fake();
        let client = FilterClient::new(&f);
        client.set_config(&config).unwrap();
        assert_eq!(client.get_config().unwrap(), config);

        let mut too_many = config.clone();
        too_many.allow_list_vids = vec![1; 17];
        assert!(matches!(too_many.encode(), Err(DriverError::InvalidInput(_))));
        assert_eq!(
            client.set_device_preferred_mode("X", PreferredMode::Accessory),
            Err(DriverError::NotInAbi("per-device preferred mode"))
        );
    }

    #[test]
    fn send_string_layout_has_no_nul_and_a_byte_count() {
        let b = encode_send_string(0x0102_0304_0506_0708, 1, b"AOAP").unwrap();
        assert_eq!(&b[..8], &[8, 7, 6, 5, 4, 3, 2, 1]);
        assert_eq!(&b[8..12], &[1, 0, 4, 0]);
        assert_eq!(&b[12..16], b"AOAP");
        assert!(b[16..].iter().all(|&x| x == 0));
        assert!(encode_send_string(1, 6, b"x").is_err());
        assert!(encode_send_string(1, 0, &[b'x'; 256]).is_err());
        assert!(encode_send_string(1, 0, &[b'x'; 255]).is_ok());
    }

    #[test]
    fn the_switch_sequence_runs_through_the_driver() {
        let f = fake();
        let client = FilterClient::new(&f);
        let tablet = classify(&dev(0x04E8, 0x6860, Some("R52T10C0JHF"), &[3])).unwrap();
        let cookie = prepare(&client, &tablet).unwrap();
        assert_eq!(cookie, 11);
        f.calls.borrow_mut().clear();
        let mut pipe = FilterPipe { driver: &client, cookie };
        let report =
            aoa::switch_to_accessory(&mut pipe, &AccessoryIdentity::uberdisplay("HOST")).unwrap();
        assert_eq!(report.protocol, 2);
        let calls = f.calls.borrow();
        let codes: Vec<u32> = calls.iter().map(|c| c.0).collect();
        assert_eq!(codes[0], IOCTL_AOA_GET_PROTOCOL);
        assert!(codes[1..7].iter().all(|&c| c == IOCTL_AOA_SEND_STRING));
        assert_eq!(codes[7], IOCTL_AOA_START);
        assert_eq!(codes.len(), 8);
        // Manufacturer: index 0, eleven bytes, no NUL counted.
        assert_eq!(&calls[1].1[8..12], &[0, 0, 11, 0]);
        assert_eq!(&calls[1].1[12..23], b"UberDisplay");
        assert_eq!(calls[7].1, 11u64.to_le_bytes());
    }

    #[test]
    fn prepare_refuses_what_the_driver_may_not_switch() {
        let tablet = |serial| classify(&dev(0x04E8, 0x6860, serial, &[3])).unwrap();

        let f = fake();
        let client = FilterClient::new(&f);
        assert_eq!(prepare(&client, &tablet(None)), Err(SwitchError::NoSerial));
        assert!(matches!(
            prepare(&client, &tablet(Some("NOBODY"))),
            Err(SwitchError::Unavailable(_))
        ));

        let mut off = fake();
        off.flags = 0;
        assert!(matches!(
            prepare(&FilterClient::new(&off), &tablet(Some("R52T10C0JHF"))),
            Err(SwitchError::Unavailable(m)) if m.contains("turned off")
        ));

        let mut blocked = fake();
        blocked.entries[1] = entry(11, 0x04E8, 0x6860, 1, 0, "R52T10C0JHF");
        assert!(matches!(
            prepare(&FilterClient::new(&blocked), &tablet(Some("R52T10C0JHF"))),
            Err(SwitchError::Unavailable(m)) if m.contains("allow-list")
        ));

        let mut twins = fake();
        twins.entries[0] = entry(10, 0x04E8, 0x6860, 1, 1, "R52T10C0JHF");
        assert!(matches!(
            prepare(&FilterClient::new(&twins), &tablet(Some("R52T10C0JHF"))),
            Err(SwitchError::Unavailable(m)) if m.contains("several")
        ));
    }

    #[test]
    fn leave_result_is_decoded() {
        let f = fake();
        let r = FilterClient::new(&f).leave_accessory(11).unwrap();
        assert_eq!(r.method, 1);
        assert_eq!(r.nt_status, -1073741823);
    }

    #[test]
    fn not_connected_fails_every_call() {
        let d = NotConnected;
        assert_eq!(d.version(), Err(DriverError::NotConnected));
        assert_eq!(d.list_devices(), Err(DriverError::NotConnected));
        assert_eq!(d.get_protocol(1), Err(DriverError::NotConnected));
        assert_eq!(d.start_accessory(1), Err(DriverError::NotConnected));
        assert_eq!(d.get_config(), Err(DriverError::NotConnected));
    }
}
