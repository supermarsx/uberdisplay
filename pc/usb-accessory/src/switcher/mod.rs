//! Ways of sending the accessory switch to a tablet in its normal USB mode.
//!
//! | Back end | Platform | Needs |
//! |---|---|---|
//! | [`direct`] | Linux, macOS | nothing (Linux: the udev rule) |
//! | [`kernel_filter`] | Windows | the UberDisplay USB filter driver |
//! | [`adb_interface`] | Windows | USB debugging on, no adb server running |
//!
//! All of them end in the same three requests (`aoa`); they differ only in
//! how a control request reaches endpoint 0.

use std::fmt;
use std::time::Duration;

use crate::aoa::{AccessoryIdentity, AoaError, SwitchReport};
use crate::discover::{self, AndroidDevice, Enumerate, WaitError};

#[cfg(target_os = "windows")]
pub mod adb_interface;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub mod direct;
pub mod kernel_filter;

/// How long a tablet may take to come back in accessory mode.
pub const REENUMERATION_TIMEOUT: Duration = Duration::from_secs(10);
/// How often the bus is read while waiting for it.
pub const REENUMERATION_POLL: Duration = Duration::from_millis(200);

/// Whether a back end can act on a device right now. Finding out never
/// changes anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Ready,
    /// Why not, in words for the user.
    Unavailable(String),
}

/// Failure of a switch attempt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchError {
    /// The device reports no serial number, so it could not be recognised
    /// after the switch. Nothing was sent.
    NoSerial,
    /// The back end cannot act on this device; nothing was sent.
    Unavailable(String),
    /// An adb server holds the tablet's adb interface. This crate never
    /// stops it; the user has to (`adb kill-server`).
    AdbServerRunning { pids: Vec<u32> },
    /// The device could not be opened.
    Open(String),
    /// The request sequence failed.
    Aoa(AoaError),
    /// The requests went out but the tablet did not arrive in accessory mode.
    Wait(WaitError),
}

impl fmt::Display for SwitchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SwitchError::NoSerial => write!(
                f,
                "the device reports no serial number and cannot be followed across the switch"
            ),
            SwitchError::Unavailable(why) => write!(f, "{why}"),
            SwitchError::AdbServerRunning { pids } => write!(
                f,
                "an adb server is running (process {pids:?}) and holds the tablet's adb interface; \
                 stop it with `adb kill-server` and try again"
            ),
            SwitchError::Open(e) => write!(f, "could not open the device: {e}"),
            SwitchError::Aoa(e) => write!(f, "{e}"),
            SwitchError::Wait(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SwitchError {}

impl From<AoaError> for SwitchError {
    fn from(e: AoaError) -> Self {
        SwitchError::Aoa(e)
    }
}

/// One way of reaching endpoint 0 of a normal-mode tablet.
pub trait Switcher {
    /// Short name for logs and the UI.
    fn name(&self) -> &'static str;

    /// Read-only: can this back end act on `device` now?
    fn availability(&self, device: &AndroidDevice) -> Availability;

    /// Request 51 only. Read-only for the tablet: asks whether it supports
    /// accessory mode and returns the protocol version.
    fn probe(&self, device: &AndroidDevice) -> Result<u16, SwitchError>;

    /// Changes device state: sends 51, the identity strings and 53. The
    /// tablet then leaves the bus; see [`switch_and_wait`].
    fn switch(
        &self,
        device: &AndroidDevice,
        identity: &AccessoryIdentity,
    ) -> Result<SwitchReport, SwitchError>;
}

/// The back ends of this platform, most preferred first.
pub fn platform_switchers() -> Vec<Box<dyn Switcher>> {
    #[cfg(target_os = "windows")]
    {
        vec![
            Box::new(kernel_filter::FilterSwitcher),
            Box::new(adb_interface::AdbInterfaceSwitcher),
        ]
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        vec![Box::new(direct::DirectSwitcher)]
    }
}

/// Switches a tablet and waits for the same tablet, by serial number and
/// port, to come back in accessory mode. Changes device state.
///
/// A tablet that is already in accessory mode is returned as it is: the mode
/// lasts until the cable is pulled, so a restarted host finds it that way.
pub fn switch_and_wait(
    switcher: &dyn Switcher,
    source: &dyn Enumerate,
    device: &AndroidDevice,
    identity: &AccessoryIdentity,
    timeout: Duration,
) -> Result<AndroidDevice, SwitchError> {
    let followed = device.identity().ok_or(SwitchError::NoSerial)?;
    if device.mode.is_accessory() {
        return Ok(device.clone());
    }
    switcher.switch(device, identity)?;
    discover::wait_for_accessory(source, &followed, timeout, REENUMERATION_POLL)
        .map_err(SwitchError::Wait)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discover::tests::{dev, iface};
    use crate::discover::{classify, EnumerateError, UsbDevice};
    use std::cell::{Cell, RefCell};

    struct Fake<'a> {
        bus: &'a RefCell<Vec<UsbDevice>>,
        switched: Cell<u32>,
        after: Vec<UsbDevice>,
    }

    impl Switcher for Fake<'_> {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn availability(&self, _: &AndroidDevice) -> Availability {
            Availability::Ready
        }
        fn probe(&self, _: &AndroidDevice) -> Result<u16, SwitchError> {
            Ok(2)
        }
        fn switch(
            &self,
            _: &AndroidDevice,
            _: &AccessoryIdentity,
        ) -> Result<SwitchReport, SwitchError> {
            self.switched.set(self.switched.get() + 1);
            *self.bus.borrow_mut() = self.after.clone();
            Ok(SwitchReport {
                protocol: 2,
                start_acknowledged: true,
            })
        }
    }

    fn normal(serial: Option<&str>) -> UsbDevice {
        let mut d = dev(0x04E8, 0x6860, serial, &[3]);
        d.interfaces.push(iface(0x06, 0x01, 0x01));
        d
    }

    fn run(
        before: UsbDevice,
        after: Vec<UsbDevice>,
    ) -> (Result<AndroidDevice, SwitchError>, u32) {
        let bus = RefCell::new(vec![before.clone()]);
        let fake = Fake {
            bus: &bus,
            switched: Cell::new(0),
            after,
        };
        let source = || -> Result<Vec<UsbDevice>, EnumerateError> { Ok(bus.borrow().clone()) };
        let result = switch_and_wait(
            &fake,
            &source,
            &classify(&before).unwrap(),
            &AccessoryIdentity::uberdisplay("h"),
            Duration::from_millis(20),
        );
        (result, fake.switched.get())
    }

    #[test]
    fn follows_the_tablet_into_accessory_mode() {
        let (result, switched) = run(
            normal(Some("A")),
            vec![
                dev(0x18D1, 0x2D00, Some("B"), &[4]),
                dev(0x18D1, 0x2D00, Some("A"), &[3]),
            ],
        );
        assert_eq!(switched, 1);
        let found = result.unwrap();
        assert_eq!(found.serial(), Some("A"));
        assert!(found.mode.is_accessory());
    }

    #[test]
    fn a_device_without_serial_is_never_switched() {
        let (result, switched) = run(normal(None), vec![dev(0x18D1, 0x2D00, None, &[3])]);
        assert_eq!(result, Err(SwitchError::NoSerial));
        assert_eq!(switched, 0);
    }

    #[test]
    fn someone_elses_accessory_is_not_accepted() {
        let (result, _) = run(normal(Some("A")), vec![dev(0x18D1, 0x2D00, Some("B"), &[3])]);
        assert_eq!(result, Err(SwitchError::Wait(WaitError::Vanished)));
    }

    #[test]
    fn already_in_accessory_mode_sends_nothing() {
        let (result, switched) = run(dev(0x18D1, 0x2D01, Some("A"), &[3]), vec![]);
        assert_eq!(switched, 0);
        assert!(result.unwrap().mode.is_accessory());
    }
}
