//! USB tethering as a cable route.
//!
//! With "USB tethering" switched on, the tablet shows up as a network
//! adapter (RNDIS, CDC-NCM or CDC-ECM) that every desktop system drives with
//! a built-in driver, and the tablet is that network's gateway. The host can
//! then dial the tablet's TCP port across the cable: no extra driver, no USB
//! debugging, no accessory mode.
//!
//! This module only finds such adapters and the tablet's address on them. It
//! never changes routes, metrics or adapter settings. Note for the UI: while
//! tethering is on, the operating system may also send its internet traffic
//! through the tablet; that is the system's doing and is left alone.

use std::fmt;
use std::net::{IpAddr, SocketAddr};

// The Linux and macOS parsers are plain text handling: they are built and
// tested on every platform; only their `detect` is platform code.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub mod linux;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub mod macos;
#[cfg(target_os = "windows")]
mod windows;

/// The tablet app's default TCP port.
pub const DEFAULT_PORT: u16 = 1445;

/// Network function the tablet presents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TetherKind {
    Rndis,
    Ncm,
    Ecm,
    /// A USB network adapter of another kind; the driver or class is given.
    Other(String),
}

impl fmt::Display for TetherKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TetherKind::Rndis => write!(f, "RNDIS"),
            TetherKind::Ncm => write!(f, "CDC-NCM"),
            TetherKind::Ecm => write!(f, "CDC-ECM"),
            TetherKind::Other(s) => write!(f, "USB network ({s})"),
        }
    }
}

/// How the tablet's address was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerSource {
    /// The adapter's gateway.
    Gateway,
    /// The DHCP server that configured the adapter.
    DhcpServer,
    /// A neighbour seen on the adapter (ARP).
    Neighbour,
}

/// A USB-backed network adapter that may lead to a tablet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TetherLink {
    /// System name of the adapter (`usb0`, `en7`, a Windows friendly name).
    pub interface: String,
    pub description: Option<String>,
    pub kind: TetherKind,
    /// The adapter is up and has a carrier.
    pub up: bool,
    /// This host's addresses on the adapter.
    pub local_addresses: Vec<IpAddr>,
    /// The tablet's address on the adapter, when it could be determined.
    pub peer: Option<(IpAddr, PeerSource)>,
    pub usb_vendor_id: Option<u16>,
    pub usb_product_id: Option<u16>,
    /// The tablet's USB serial number, to match the adapter to a device from
    /// `discover`.
    pub usb_serial: Option<String>,
    /// The platform's name for the adapter's device node.
    pub platform_id: Option<String>,
    /// The link speed the system reports for the adapter, in bits per second. RNDIS and NCM
    /// report a nominal figure, not a measured one.
    pub link_speed_bps: Option<u64>,
    /// The system's id of the network adapter (on Windows the adapter GUID, `{...}`), to
    /// look the adapter up elsewhere (its network category, for example).
    pub adapter_id: Option<String>,
}

/// A USB network function of a tablet that has no working driver on this machine, so no
/// adapter exists for it (on Windows: device manager problem code 28, "drivers not
/// installed", or another problem code).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnboundTether {
    /// The device node's instance id.
    pub instance_id: String,
    pub kind: TetherKind,
    /// The device manager problem code (28: no driver installed).
    pub problem: u32,
    /// The tablet's USB serial number, when the node or its parent has one.
    pub usb_serial: Option<String>,
    pub usb_vendor_id: Option<u16>,
    pub usb_product_id: Option<u16>,
}

/// Device manager problem code "the drivers for this device are not installed".
pub const PROBLEM_NO_DRIVER: u32 = 28;

/// Tethering functions that are on the bus without a working driver. Read-only. Empty on
/// systems where this cannot happen or cannot be seen.
pub fn detect_unbound() -> Vec<UnboundTether> {
    #[cfg(target_os = "windows")]
    {
        windows::detect_unbound()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

impl TetherLink {
    /// Where to dial the tablet over this adapter.
    pub fn dial_target(&self, port: u16) -> Option<SocketAddr> {
        if !self.up {
            return None;
        }
        self.peer.map(|(ip, _)| SocketAddr::new(ip, port))
    }
}

/// Failure to inspect the network adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TetherError(pub String);

impl fmt::Display for TetherError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "could not inspect network adapters: {}", self.0)
    }
}

impl std::error::Error for TetherError {}

/// Network function from USB interface class codes.
pub fn kind_from_class(class: u8, subclass: u8, protocol: u8) -> Option<TetherKind> {
    match (class, subclass, protocol) {
        (0xE0, 0x01, 0x03) | (0xEF, 0x04, 0x01) | (0x02, 0x02, 0xFF) => Some(TetherKind::Rndis),
        (0x02, 0x0D, _) => Some(TetherKind::Ncm),
        (0x02, 0x06, _) => Some(TetherKind::Ecm),
        _ => None,
    }
}

/// USB-backed network adapters of this machine. Read-only.
pub fn detect() -> Result<Vec<TetherLink>, TetherError> {
    #[cfg(target_os = "windows")]
    {
        windows::detect()
    }
    #[cfg(target_os = "linux")]
    {
        linux::detect()
    }
    #[cfg(target_os = "macos")]
    {
        macos::detect()
    }
}

/// Addresses per interface name, from `getifaddrs`.
#[cfg(unix)]
fn interface_addresses() -> std::collections::BTreeMap<String, Vec<IpAddr>> {
    use std::net::{Ipv4Addr, Ipv6Addr};
    let mut map: std::collections::BTreeMap<String, Vec<IpAddr>> = Default::default();
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `list` with a linked list that stays valid
    // until freeifaddrs; every pointer read below comes from that list and
    // is checked for null, and the address family selects the struct type.
    unsafe {
        if libc::getifaddrs(&mut list) != 0 {
            return map;
        }
        let mut cur = list;
        while !cur.is_null() {
            let entry = &*cur;
            cur = entry.ifa_next;
            if entry.ifa_addr.is_null() || entry.ifa_name.is_null() {
                continue;
            }
            let name = std::ffi::CStr::from_ptr(entry.ifa_name)
                .to_string_lossy()
                .into_owned();
            let ip = match (*entry.ifa_addr).sa_family as i32 {
                libc::AF_INET => {
                    let a = &*(entry.ifa_addr as *const libc::sockaddr_in);
                    IpAddr::V4(Ipv4Addr::from(u32::from_be(a.sin_addr.s_addr)))
                }
                libc::AF_INET6 => {
                    let a = &*(entry.ifa_addr as *const libc::sockaddr_in6);
                    IpAddr::V6(Ipv6Addr::from(a.sin6_addr.s6_addr))
                }
                _ => continue,
            };
            map.entry(name).or_default().push(ip);
        }
        libc::freeifaddrs(list);
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_codes_name_the_function() {
        assert_eq!(kind_from_class(0xE0, 0x01, 0x03), Some(TetherKind::Rndis));
        assert_eq!(kind_from_class(0xEF, 0x04, 0x01), Some(TetherKind::Rndis));
        assert_eq!(kind_from_class(0x02, 0x0D, 0x00), Some(TetherKind::Ncm));
        assert_eq!(kind_from_class(0x02, 0x06, 0x00), Some(TetherKind::Ecm));
        assert_eq!(kind_from_class(0xFF, 0x42, 0x01), None);
    }

    #[test]
    fn dial_target_needs_an_up_link_and_a_peer() {
        let mut link = TetherLink {
            interface: "usb0".into(),
            description: None,
            kind: TetherKind::Ncm,
            up: true,
            local_addresses: vec!["192.168.42.10".parse().unwrap()],
            peer: Some(("192.168.42.129".parse().unwrap(), PeerSource::Gateway)),
            usb_vendor_id: Some(0x04E8),
            usb_product_id: Some(0x6863),
            usb_serial: None,
            platform_id: None,
            link_speed_bps: None,
            adapter_id: None,
        };
        assert_eq!(
            link.dial_target(DEFAULT_PORT),
            Some("192.168.42.129:1445".parse().unwrap())
        );
        link.up = false;
        assert_eq!(link.dial_target(DEFAULT_PORT), None);
        link.up = true;
        link.peer = None;
        assert_eq!(link.dial_target(DEFAULT_PORT), None);
    }
}
