//! Windows: control requests through the tablet's adb interface.
//!
//! In normal mode with USB debugging on, the adb interface is the one part
//! of the tablet that Windows binds to WinUSB, and a WinUSB handle can send
//! control requests to the device. That makes it the only driverless way in
//! on Windows, with two conditions:
//!
//! * USB debugging must be on (otherwise there is no adb interface).
//! * WinUSB allows one open handle and a running adb server holds it. This
//!   back end detects that and reports it. It never stops adb.
//!
//! Switching drops adb for a moment: the tablet re-enumerates as `2D01` and
//! adb forwards set up before the switch are gone.

use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::Devices::Usb::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::*;

use crate::aoa::{self, AccessoryIdentity, ControlError, ControlPipe, SwitchReport};
use crate::discover::{AndroidDevice, DeviceMode};
use crate::win::{self, DevNode, ANDROID_ADB_INTERFACE_GUID};

use super::{Availability, SwitchError, Switcher};

const ADB_COMPATIBLE_ID: &str = r"USB\Class_FF&SubClass_42&Prot_01";
const ADB_EXE: &str = "adb.exe";

/// What Windows shows of a tablet's adb interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdbInterfaceNode {
    pub instance_id: String,
    /// Function driver service; `WINUSB` when usable.
    pub service: Option<String>,
    /// Device interface path to open, when the interface is registered.
    pub path: Option<String>,
}

/// Finds the adb interface node of a device. Read-only.
pub fn find_adb_interface(device: &AndroidDevice) -> Option<AdbInterfaceNode> {
    let root = DevNode::locate(&device.device.platform_id, false)?;
    // Children first: under a composite or vendor bus driver the device node
    // itself can carry the adb class ids (a tablet whose only interface is
    // adb) while the node that WinUSB drives is its child.
    let mut nodes = root.children();
    nodes.push(root);
    let found: Vec<AdbInterfaceNode> = nodes
        .into_iter()
        .filter(|node| {
            node.compatible_ids()
                .iter()
                .any(|id| id.eq_ignore_ascii_case(ADB_COMPATIBLE_ID))
        })
        .map(|node| AdbInterfaceNode {
            instance_id: node.instance_id().unwrap_or_default(),
            service: node.service(),
            path: node
                .interface_paths(&ANDROID_ADB_INTERFACE_GUID)
                .into_iter()
                .next(),
        })
        .collect();
    let winusb = found
        .iter()
        .position(|n| n.service.as_deref().is_some_and(|s| s.eq_ignore_ascii_case("WINUSB")));
    found.into_iter().nth(winusb.unwrap_or(0))
}

/// Process ids of running adb servers (any `adb.exe`).
pub fn adb_server_pids() -> Vec<u32> {
    win::processes_named(ADB_EXE)
}

/// The adb-interface back end.
#[derive(Debug, Clone, Copy, Default)]
pub struct AdbInterfaceSwitcher;

fn usable_path(device: &AndroidDevice) -> Result<String, String> {
    if device.mode != DeviceMode::NormalDebugging {
        return Err(match device.mode {
            DeviceMode::Normal => {
                "USB debugging is off on the tablet, so it has no adb interface".to_string()
            }
            _ => "already in accessory mode".to_string(),
        });
    }
    let node = find_adb_interface(device)
        .ok_or_else(|| "Windows shows no adb interface for this device".to_string())?;
    match node.service.as_deref() {
        Some(s) if s.eq_ignore_ascii_case("WINUSB") => {}
        Some(s) => {
            return Err(format!(
                "the adb interface is bound to the `{s}` driver, not to WinUSB"
            ))
        }
        None => return Err("no driver is installed for the tablet's adb interface".to_string()),
    }
    node.path
        .ok_or_else(|| "the adb interface is not registered under the Android interface class".into())
}

impl Switcher for AdbInterfaceSwitcher {
    fn name(&self) -> &'static str {
        "adb_interface"
    }

    fn availability(&self, device: &AndroidDevice) -> Availability {
        if let Err(why) = usable_path(device) {
            return Availability::Unavailable(why);
        }
        let pids = adb_server_pids();
        if !pids.is_empty() {
            return Availability::Unavailable(SwitchError::AdbServerRunning { pids }.to_string());
        }
        Availability::Ready
    }

    fn probe(&self, device: &AndroidDevice) -> Result<u16, SwitchError> {
        Ok(aoa::get_protocol(&mut open(device)?)?)
    }

    fn switch(
        &self,
        device: &AndroidDevice,
        identity: &AccessoryIdentity,
    ) -> Result<SwitchReport, SwitchError> {
        if device.identity().is_none() {
            return Err(SwitchError::NoSerial);
        }
        Ok(aoa::switch_to_accessory(&mut open(device)?, identity)?)
    }
}

fn open(device: &AndroidDevice) -> Result<WinUsbControl, SwitchError> {
    let path = usable_path(device).map_err(SwitchError::Unavailable)?;
    WinUsbControl::open(&path).map_err(|code| {
        let pids = adb_server_pids();
        if code == ERROR_ACCESS_DENIED && !pids.is_empty() {
            SwitchError::AdbServerRunning { pids }
        } else if code == ERROR_ACCESS_DENIED {
            SwitchError::Open(
                "access denied: another program holds the tablet's adb interface".to_string(),
            )
        } else {
            SwitchError::Open(format!("Windows error {code}"))
        }
    })
}

/// A WinUSB handle used for endpoint-0 vendor requests only.
struct WinUsbControl {
    file: HANDLE,
    winusb: WINUSB_INTERFACE_HANDLE,
}

impl WinUsbControl {
    fn open(path: &str) -> Result<Self, u32> {
        let wide_path = win::wide(path);
        // SAFETY: the path is NUL-terminated and outlives the call; the
        // handles are owned by the returned value and closed in `drop`.
        unsafe {
            let file = CreateFileW(
                wide_path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                null_mut(),
            );
            if file == INVALID_HANDLE_VALUE {
                return Err(GetLastError());
            }
            let mut winusb: WINUSB_INTERFACE_HANDLE = null_mut();
            if WinUsb_Initialize(file, &mut winusb) == 0 {
                let code = GetLastError();
                CloseHandle(file);
                return Err(code);
            }
            Ok(WinUsbControl { file, winusb })
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn transfer(
        &mut self,
        request_type: u8,
        request: u8,
        value: u16,
        index: u16,
        buffer: *mut u8,
        length: usize,
        timeout: Duration,
    ) -> Result<usize, ControlError> {
        let setup = WINUSB_SETUP_PACKET {
            RequestType: request_type,
            Request: request,
            Value: value,
            Index: index,
            Length: length as u16,
        };
        let millis = timeout.as_millis().min(u32::MAX as u128) as u32;
        let mut done = 0u32;
        // SAFETY: `buffer` is valid for `length` bytes for the whole call,
        // which is synchronous because no OVERLAPPED is passed.
        let ok = unsafe {
            WinUsb_SetPipePolicy(
                self.winusb,
                0,
                PIPE_TRANSFER_TIMEOUT,
                4,
                (&millis as *const u32).cast(),
            );
            WinUsb_ControlTransfer(self.winusb, setup, buffer, length as u32, &mut done, null())
        };
        if ok != 0 {
            return Ok(done as usize);
        }
        Err(match unsafe { GetLastError() } {
            ERROR_GEN_FAILURE => ControlError::Stall,
            ERROR_SEM_TIMEOUT | ERROR_TIMEOUT => ControlError::Timeout,
            ERROR_DEVICE_NOT_CONNECTED
            | ERROR_NO_SUCH_DEVICE
            | ERROR_FILE_NOT_FOUND
            | ERROR_BAD_COMMAND
            | ERROR_OPERATION_ABORTED => ControlError::Disconnected,
            ERROR_ACCESS_DENIED => ControlError::AccessDenied,
            code => ControlError::Other(format!("Windows error {code}")),
        })
    }
}

impl Drop for WinUsbControl {
    fn drop(&mut self) {
        // SAFETY: both handles are valid and closed exactly once.
        unsafe {
            WinUsb_Free(self.winusb);
            CloseHandle(self.file);
        }
    }
}

impl ControlPipe for WinUsbControl {
    fn control_in(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        buf: &mut [u8],
        timeout: Duration,
    ) -> Result<usize, ControlError> {
        self.transfer(
            aoa::REQUEST_TYPE_IN,
            request,
            value,
            index,
            buf.as_mut_ptr(),
            buf.len(),
            timeout,
        )
    }

    fn control_out(
        &mut self,
        request: u8,
        value: u16,
        index: u16,
        data: &[u8],
        timeout: Duration,
    ) -> Result<(), ControlError> {
        // WinUSB takes a mutable pointer but only reads for an OUT request.
        let mut copy = data.to_vec();
        self.transfer(
            aoa::REQUEST_TYPE_OUT,
            request,
            value,
            index,
            copy.as_mut_ptr(),
            copy.len(),
            timeout,
        )
        .map(|_| ())
    }
}
