//! Linux and macOS: control requests straight to the device from user mode.
//!
//! Neither system needs a driver for this. Endpoint 0 is reachable without
//! claiming an interface, so a desktop MTP client that has the tablet open
//! does not get in the way.
//!
//! * Linux: the user needs write access to the device node under
//!   `/dev/bus/usb`. The rules file in `udev/` grants it.
//! * macOS: no setup. The system has no kernel driver for Android's MTP
//!   interface, so nothing has to be detached.

use crate::aoa::{self, AccessoryIdentity, SwitchReport};
use crate::discover::AndroidDevice;
use crate::usb::{DirectControl, OpenError};

use super::{Availability, SwitchError, Switcher};

/// The user-mode back end.
#[derive(Debug, Clone, Copy, Default)]
pub struct DirectSwitcher;

fn open(device: &AndroidDevice) -> Result<DirectControl, SwitchError> {
    DirectControl::open(&device.device).map_err(|e| match e {
        OpenError::PermissionDenied(_) if cfg!(target_os = "linux") => SwitchError::Open(format!(
            "{e}; install udev/60-uberdisplay-usb-accessory.rules and replug the tablet"
        )),
        e => SwitchError::Open(e.to_string()),
    })
}

impl Switcher for DirectSwitcher {
    fn name(&self) -> &'static str {
        "direct"
    }

    fn availability(&self, device: &AndroidDevice) -> Availability {
        if device.mode.is_accessory() {
            return Availability::Unavailable("already in accessory mode".into());
        }
        #[cfg(target_os = "linux")]
        if let Some(reason) = linux_access_problem(device) {
            return Availability::Unavailable(reason);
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

/// Checks write access to the usbfs node without opening the device.
#[cfg(target_os = "linux")]
fn linux_access_problem(device: &AndroidDevice) -> Option<String> {
    use std::ffi::CString;
    let sysfs = std::path::Path::new(&device.device.platform_id);
    let read = |name: &str| -> Option<u32> {
        std::fs::read_to_string(sysfs.join(name)).ok()?.trim().parse().ok()
    };
    let node = format!("/dev/bus/usb/{:03}/{:03}", read("busnum")?, read("devnum")?);
    let path = CString::new(node.clone()).ok()?;
    // SAFETY: `path` is a valid NUL-terminated string for the whole call.
    let writable = unsafe { libc::access(path.as_ptr(), libc::R_OK | libc::W_OK) } == 0;
    (!writable).then(|| {
        format!(
            "no write access to {node}; install udev/60-uberdisplay-usb-accessory.rules \
             and replug the tablet"
        )
    })
}
