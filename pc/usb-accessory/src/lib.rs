//! Host side of UberDisplay's USB cable routes.
//!
//! * [`aoa`]: the Android Open Accessory switch (requests 51, 52, 53) and the
//!   identity strings, as pure logic over a control-pipe trait.
//! * [`discover`]: finding Android devices, their mode, serial number, port
//!   and speed, and following one device across its re-enumeration.
//! * [`link`]: the bulk IN/OUT pipes as a splittable `Read + Write` duplex
//!   that respects the accessory transfer rules.
//! * [`session`]: the resync preamble, bye packet and idle heartbeat. The
//!   bytes are specified in `PROTOCOL.md`.
//! * [`switcher`]: the per-platform ways of sending the switch.
//! * [`driver_check`]: what drivers the accessory routes find on this machine.
//! * [`tether`]: USB tethering as a driverless cable route over TCP.
//! * [`usb`]: the system USB stack behind the traits above.
//!
//! Which calls change device state: `Switcher::switch`,
//! `switcher::switch_and_wait`, the driver's `start_accessory`,
//! `leave_accessory` and `set_config`, and anything written to an open link.
//! Everything else only reads.

pub mod aoa;
pub mod discover;
pub mod driver_check;
pub mod link;
pub mod session;
pub mod switcher;
pub mod tether;
pub mod usb;
#[cfg(target_os = "windows")]
pub mod win;
