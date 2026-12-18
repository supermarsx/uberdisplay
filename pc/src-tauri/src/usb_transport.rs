//! The ways a tablet is reached over a USB cable.
//!
//! The connection manager (`host_transport`) speaks the session protocol over a TCP socket. A
//! USB transport's whole job is to give it one: [`UsbTransport::open`] sets up whatever the
//! cable needs and returns a loopback address that leads to the tablet's listening port. The
//! manager then dials that address exactly as it dials a tablet on Wi-Fi, and calls
//! [`UsbTransport::close`] when the device is disconnected, forgotten or unplugged.
//!
//! Two modes exist, chosen per device (with a host default):
//!
//! - [`UsbMode::Adb`], "USB debugging bridge": `adb forward` from a free local port to the
//!   tablet's port. Implemented by [`AdbForwardTransport`] on top of `adb_bridge`. Needs USB
//!   debugging on the tablet and adb on this PC.
//! - [`UsbMode::Accessory`], "Direct USB accessory": Android Open Accessory, without USB
//!   debugging, with a USB driver on Windows. **Not implemented in this build.**
//!   [`AccessoryTransport`] answers every `open` with [`REASON_MODE_UNAVAILABLE`] and a plain
//!   message; it never pretends to connect. The real transport replaces that one `impl`: it
//!   switches the tablet to accessory mode, pumps the two bulk endpoints to and from a
//!   loopback listener, and returns that listener's address from `open`.

use std::net::SocketAddr;

use serde::{Deserialize, Serialize};

use crate::adb_bridge;

/// `ConnectionSnapshot::reason_code` (and `UsbRouteError::code`) of a USB mode this build
/// cannot use. Final: the host does not retry it.
pub const REASON_MODE_UNAVAILABLE: &str = "usbModeUnavailable";
/// `UsbRouteError::code` of everything else: no adb, no device, an unauthorized device, ...
pub const REASON_UNREACHABLE: &str = "unreachable";

/// How a tablet is reached over the cable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UsbMode {
    /// `adb forward`: needs USB debugging on the tablet.
    #[default]
    Adb,
    /// Android Open Accessory: needs a USB driver on Windows. Not available yet.
    Accessory,
}

impl UsbMode {
    pub const ALL: [UsbMode; 2] = [UsbMode::Adb, UsbMode::Accessory];

    /// The name used in the registry, the commands and the views: `adb` or `accessory`.
    pub fn as_str(self) -> &'static str {
        match self {
            UsbMode::Adb => "adb",
            UsbMode::Accessory => "accessory",
        }
    }

    /// Reads a mode name. Unknown names are `None`, so a caller can keep its default.
    pub fn parse(name: &str) -> Option<UsbMode> {
        match name.trim().to_ascii_lowercase().as_str() {
            "adb" | "debug" | "debugging" => Some(UsbMode::Adb),
            "accessory" | "aoa" | "aoap" => Some(UsbMode::Accessory),
            _ => None,
        }
    }

    /// What the user sees.
    pub fn label(self) -> &'static str {
        match self {
            UsbMode::Adb => "USB debugging bridge",
            UsbMode::Accessory => "Direct USB accessory",
        }
    }
}

/// A working path to one tablet over the cable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbRoute {
    pub mode: UsbMode,
    /// The device the route leads to (its adb serial, or its USB serial for an accessory).
    pub serial: String,
    /// Where the connection manager dials: a loopback address that leads to the tablet.
    pub local_addr: SocketAddr,
    /// The port the tablet's app listens on.
    pub device_port: u16,
}

/// Why a route could not be opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbRouteError {
    /// A sentence for the user.
    pub message: String,
    /// `REASON_MODE_UNAVAILABLE` or `REASON_UNREACHABLE`.
    pub code: &'static str,
    /// Trying again cannot help (the mode does not exist in this build).
    pub fatal: bool,
}

impl UsbRouteError {
    fn unreachable(message: String) -> Self {
        Self {
            message,
            code: REASON_UNREACHABLE,
            fatal: false,
        }
    }
}

/// Whether a mode can be used in this build, for the views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsbModeInfo {
    /// `adb` or `accessory`.
    pub mode: UsbMode,
    pub label: &'static str,
    pub available: bool,
    /// What the mode needs, or why it is not available.
    pub note: &'static str,
}

/// One way of reaching tablets over USB. Implementations keep their own per-owner state; the
/// owner key is the device's registry id, so several tablets can be connected at once.
pub trait UsbTransport: Send + Sync {
    fn mode(&self) -> UsbMode;

    /// Whether this build can use the mode at all, with the sentence the views show.
    fn info(&self) -> UsbModeInfo;

    /// Makes a route for `owner` to the tablet with that serial (`None`: the only attached
    /// one) and its `device_port`. A route the owner already holds to the same tablet and
    /// port is put back in working order and reused; any other route of the owner is closed
    /// first. Blocking; called from the dialing thread, never from the UI thread.
    fn open(&self, owner: &str, serial: Option<&str>, device_port: u16) -> Result<UsbRoute, UsbRouteError>;

    /// The route `owner` holds, if any.
    fn route_of(&self, owner: &str) -> Option<UsbRoute>;

    /// Tears down what `owner` holds. Returns whether there was something.
    fn close(&self, owner: &str) -> bool;
}

// ---------------------------------------------------------------------------------------------
// adb forward
// ---------------------------------------------------------------------------------------------

/// The "USB debugging bridge": one `adb forward` per owner (see `adb_bridge`).
pub struct AdbForwardTransport;

fn route_of_forward(forward: adb_bridge::ForwardInfo) -> UsbRoute {
    UsbRoute {
        mode: UsbMode::Adb,
        serial: forward.serial,
        local_addr: SocketAddr::from(([127, 0, 0, 1], forward.local_port)),
        device_port: forward.device_port,
    }
}

impl UsbTransport for AdbForwardTransport {
    fn mode(&self) -> UsbMode {
        UsbMode::Adb
    }

    fn info(&self) -> UsbModeInfo {
        UsbModeInfo {
            mode: UsbMode::Adb,
            label: UsbMode::Adb.label(),
            available: true,
            note: "Needs USB debugging switched on on the tablet, and adb (Android SDK Platform-Tools) on this PC.",
        }
    }

    fn open(&self, owner: &str, serial: Option<&str>, device_port: u16) -> Result<UsbRoute, UsbRouteError> {
        // adb drops a device's forwards when it goes away; put an existing one back on the
        // same local port, or make a new one.
        let existing = adb_bridge::forward_of(owner).filter(|forward| {
            serial.map_or(true, |serial| serial == forward.serial) && forward.device_port == device_port
        });
        let forward = match existing {
            Some(forward) if adb_bridge::refresh_forward_for(owner).is_ok() => forward,
            _ => adb_bridge::open_forward_for(owner, serial, device_port)
                .map_err(UsbRouteError::unreachable)?,
        };
        Ok(route_of_forward(forward))
    }

    fn route_of(&self, owner: &str) -> Option<UsbRoute> {
        adb_bridge::forward_of(owner).map(route_of_forward)
    }

    fn close(&self, owner: &str) -> bool {
        adb_bridge::close_forward_for(owner)
    }
}

// ---------------------------------------------------------------------------------------------
// Android Open Accessory (not in this build)
// ---------------------------------------------------------------------------------------------

/// What the user is told when a device is set to the accessory mode.
pub const ACCESSORY_UNAVAILABLE: &str = "Direct USB accessory mode is not available yet in this build. Set this \
     device's USB mode to \"USB debugging bridge\" to connect over the cable.";

/// The place where the Android Open Accessory transport goes. Until it exists every `open`
/// fails with [`REASON_MODE_UNAVAILABLE`]; nothing is opened and nothing is faked.
pub struct AccessoryTransport;

impl UsbTransport for AccessoryTransport {
    fn mode(&self) -> UsbMode {
        UsbMode::Accessory
    }

    fn info(&self) -> UsbModeInfo {
        UsbModeInfo {
            mode: UsbMode::Accessory,
            label: UsbMode::Accessory.label(),
            available: false,
            note: "Coming in a later build. Works without USB debugging; needs a USB driver on Windows.",
        }
    }

    fn open(&self, _owner: &str, _serial: Option<&str>, _device_port: u16) -> Result<UsbRoute, UsbRouteError> {
        Err(UsbRouteError {
            message: ACCESSORY_UNAVAILABLE.to_string(),
            code: REASON_MODE_UNAVAILABLE,
            fatal: true,
        })
    }

    fn route_of(&self, _owner: &str) -> Option<UsbRoute> {
        None
    }

    fn close(&self, _owner: &str) -> bool {
        false
    }
}

// ---------------------------------------------------------------------------------------------
// Lookup
// ---------------------------------------------------------------------------------------------

static ADB_FORWARD: AdbForwardTransport = AdbForwardTransport;
static ACCESSORY: AccessoryTransport = AccessoryTransport;

/// The transport that carries a mode.
pub fn transport_for(mode: UsbMode) -> &'static dyn UsbTransport {
    match mode {
        UsbMode::Adb => &ADB_FORWARD,
        UsbMode::Accessory => &ACCESSORY,
    }
}

/// Every mode with whether this build can use it.
pub fn modes() -> Vec<UsbModeInfo> {
    UsbMode::ALL.iter().map(|mode| transport_for(*mode).info()).collect()
}

/// Tears down whatever `owner` holds on any transport. Returns whether there was something.
pub fn close_all_for(owner: &str) -> bool {
    UsbMode::ALL
        .iter()
        .fold(false, |closed, mode| transport_for(*mode).close(owner) || closed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_names_round_trip() {
        for mode in UsbMode::ALL {
            assert_eq!(UsbMode::parse(mode.as_str()), Some(mode));
            assert_eq!(serde_json::to_value(mode).unwrap(), mode.as_str());
            assert_eq!(serde_json::from_value::<UsbMode>(mode.as_str().into()).unwrap(), mode);
        }
        assert_eq!(UsbMode::parse(" AOA "), Some(UsbMode::Accessory));
        assert_eq!(UsbMode::parse("bluetooth"), None);
        assert_eq!(UsbMode::default(), UsbMode::Adb);
    }

    #[test]
    fn accessory_mode_says_it_is_not_available_and_opens_nothing() {
        let transport = transport_for(UsbMode::Accessory);
        assert_eq!(transport.mode(), UsbMode::Accessory);
        assert!(!transport.info().available);
        let error = transport.open("dev-test", Some("SERIAL"), 1445).unwrap_err();
        assert_eq!(error.code, REASON_MODE_UNAVAILABLE);
        assert!(error.fatal);
        assert!(error.message.contains("not available yet in this build"), "{}", error.message);
        assert!(transport.route_of("dev-test").is_none());
        assert!(!transport.close("dev-test"));
    }

    #[test]
    fn the_adb_mode_is_the_one_that_works() {
        let transport = transport_for(UsbMode::Adb);
        assert!(transport.info().available);
        assert!(transport.route_of("nobody-holds-this").is_none());
        assert!(!close_all_for("nobody-holds-this"));
        let listed = modes();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed.iter().filter(|mode| mode.available).count(), 1);
    }
}
