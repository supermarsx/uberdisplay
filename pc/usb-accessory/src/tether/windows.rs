//! Windows: adapters from `GetAdaptersAddresses`, tied to their device node
//! through the network class registry key. Read-only.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS};
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKET_ADDRESS};

use super::{kind_from_class, PeerSource, TetherError, TetherKind, TetherLink, UnboundTether};
use crate::win::{self, DevNode};

const NETWORK_CLASS_KEY: &str =
    r"SYSTEM\CurrentControlSet\Control\Network\{4D36E972-E325-11CE-BFC1-08002BE10318}";

/// # Safety
/// `address` must come from a live `GetAdaptersAddresses` buffer.
unsafe fn ip_of(address: &SOCKET_ADDRESS) -> Option<IpAddr> {
    let raw = address.lpSockaddr as *const u8;
    if raw.is_null() {
        return None;
    }
    let family = *(raw as *const u16);
    let len = address.iSockaddrLength as usize;
    if family == AF_INET && len >= 8 {
        // sockaddr_in: family, port, then four address bytes.
        let b = std::slice::from_raw_parts(raw.add(4), 4);
        Some(IpAddr::V4(Ipv4Addr::new(b[0], b[1], b[2], b[3])))
    } else if family == AF_INET6 && len >= 24 {
        // sockaddr_in6: family, port, flow info, then sixteen address bytes.
        let mut b = [0u8; 16];
        b.copy_from_slice(std::slice::from_raw_parts(raw.add(8), 16));
        Some(IpAddr::V6(Ipv6Addr::from(b)))
    } else {
        None
    }
}

unsafe fn pwstr(p: *const u16) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let mut len = 0;
    while *p.add(len) != 0 {
        len += 1;
    }
    Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, len)))
}

/// Parses `USB\Class_02&SubClass_0D&Prot_00` style compatible ids.
fn kind_from_compatible_ids(ids: &[String]) -> Option<TetherKind> {
    ids.iter().find_map(|id| {
        let id = id.to_ascii_uppercase();
        let field = |tag: &str| -> Option<u8> {
            let at = id.find(tag)? + tag.len();
            u8::from_str_radix(id.get(at..at + 2)?, 16).ok()
        };
        kind_from_class(
            field("CLASS_")?,
            field("SUBCLASS_").unwrap_or(0),
            field("PROT_").unwrap_or(0),
        )
    })
}

fn kind_from_service(service: &str) -> Option<TetherKind> {
    let s = service.to_ascii_lowercase();
    if s.contains("rndis") {
        Some(TetherKind::Rndis)
    } else if s.contains("ncm") {
        Some(TetherKind::Ncm)
    } else if s.contains("ecm") {
        Some(TetherKind::Ecm)
    } else {
        None
    }
}

pub fn detect() -> Result<Vec<TetherLink>, TetherError> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 32 * 1024u32;
    // u64 storage keeps the buffer aligned for the adapter structures.
    let mut buffer: Vec<u64> = Vec::new();
    let mut result = ERROR_BUFFER_OVERFLOW;
    for _ in 0..4 {
        buffer = vec![0u64; (size as usize).div_ceil(8)];
        // SAFETY: the buffer is at least `size` bytes and suitably aligned.
        result = unsafe {
            GetAdaptersAddresses(
                AF_UNSPEC as u32,
                flags,
                std::ptr::null(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        if result != ERROR_BUFFER_OVERFLOW {
            break;
        }
    }
    if result != ERROR_SUCCESS {
        return Err(TetherError(format!("GetAdaptersAddresses failed with error {result}")));
    }

    let mut links = Vec::new();
    let mut cur = buffer.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    // SAFETY: the list lives in `buffer`, which outlives the loop; every
    // pointer followed comes from the list and is checked for null.
    unsafe {
        while !cur.is_null() {
            let adapter = &*cur;
            cur = adapter.Next;
            if adapter.AdapterName.is_null() {
                continue;
            }
            let guid = std::ffi::CStr::from_ptr(adapter.AdapterName.cast())
                .to_string_lossy()
                .into_owned();
            let Some(instance_id) = win::hklm_string(
                &format!(r"{NETWORK_CLASS_KEY}\{guid}\Connection"),
                "PnPInstanceId",
            ) else {
                continue;
            };
            if !instance_id.to_ascii_uppercase().starts_with(r"USB\") {
                continue;
            }
            let node = DevNode::locate(&instance_id, false);
            let service = node.and_then(|n| n.service());
            let kind = node
                .and_then(|n| kind_from_compatible_ids(&n.compatible_ids()))
                .or_else(|| service.as_deref().and_then(kind_from_service))
                .unwrap_or_else(|| TetherKind::Other(service.clone().unwrap_or_default()));

            let mut local_addresses = Vec::new();
            let mut unicast = adapter.FirstUnicastAddress;
            while !unicast.is_null() {
                local_addresses.extend(ip_of(&(*unicast).Address));
                unicast = (*unicast).Next;
            }
            let mut peer = None;
            let mut gateway = adapter.FirstGatewayAddress;
            while !gateway.is_null() && peer.is_none() {
                peer = ip_of(&(*gateway).Address)
                    .filter(IpAddr::is_ipv4)
                    .map(|ip| (ip, PeerSource::Gateway));
                gateway = (*gateway).Next;
            }
            if peer.is_none() {
                peer = ip_of(&adapter.Dhcpv4Server)
                    .filter(|ip| !ip.is_unspecified())
                    .map(|ip| (ip, PeerSource::DhcpServer));
            }

            // The serial number is on the USB device: this node, or its
            // parent when the adapter is one interface of a composite device.
            let usb_serial = win::serial_from_instance_id(&instance_id).or_else(|| {
                node.and_then(|n| n.parent())
                    .and_then(|p| p.instance_id())
                    .filter(|id| id.to_ascii_uppercase().starts_with(r"USB\VID_"))
                    .and_then(|id| win::serial_from_instance_id(&id))
            });
            let ids = win::parse_vid_pid(&instance_id);
            links.push(TetherLink {
                link_speed_bps: known_speed(adapter.TransmitLinkSpeed),
                adapter_id: Some(guid.clone()),
                interface: pwstr(adapter.FriendlyName).unwrap_or(guid),
                description: pwstr(adapter.Description),
                kind,
                up: adapter.OperStatus == IfOperStatusUp,
                local_addresses,
                peer,
                usb_vendor_id: ids.map(|i| i.0),
                usb_product_id: ids.map(|i| i.1),
                usb_serial,
                platform_id: Some(instance_id),
            });
        }
    }
    Ok(links)
}

/// A link speed as `GetAdaptersAddresses` reports it: `u64::MAX` and 0 mean unknown.
fn known_speed(bps: u64) -> Option<u64> {
    (bps != 0 && bps != u64::MAX).then_some(bps)
}

/// USB tethering functions (RNDIS, NCM, ECM by class) that are present with a device
/// manager problem, so Windows made no network adapter for them. Read-only.
pub fn detect_unbound() -> Vec<UnboundTether> {
    let mut found = Vec::new();
    for instance_id in win::instance_ids("USB") {
        // Present devices only: a node that was seen once and is unplugged has no status.
        let Some(node) = DevNode::locate(&instance_id, false) else {
            continue;
        };
        let Some((_, problem)) = node.status() else {
            continue;
        };
        if problem == 0 {
            continue;
        }
        let Some(kind) = kind_from_compatible_ids(&node.compatible_ids()) else {
            continue;
        };
        let usb_serial = win::serial_from_instance_id(&instance_id).or_else(|| {
            node.parent()
                .and_then(|p| p.instance_id())
                .filter(|id| id.to_ascii_uppercase().starts_with(r"USB\VID_"))
                .and_then(|id| win::serial_from_instance_id(&id))
        });
        let ids = win::parse_vid_pid(&instance_id);
        found.push(UnboundTether {
            instance_id,
            kind,
            problem,
            usb_serial,
            usb_vendor_id: ids.map(|i| i.0),
            usb_product_id: ids.map(|i| i.1),
        });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compatible_ids_name_the_function() {
        let ids = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            kind_from_compatible_ids(&ids(&[r"USB\Class_E0&SubClass_01&Prot_03", r"USB\Class_E0"])),
            Some(TetherKind::Rndis)
        );
        assert_eq!(
            kind_from_compatible_ids(&ids(&[r"USB\Class_02&SubClass_0d&Prot_00"])),
            Some(TetherKind::Ncm)
        );
        assert_eq!(kind_from_compatible_ids(&ids(&[r"USB\Class_FF"])), None);
        assert_eq!(kind_from_service("usbrndis6"), Some(TetherKind::Rndis));
        assert_eq!(kind_from_service("UsbNcm"), Some(TetherKind::Ncm));
        assert_eq!(kind_from_service("rtux64w10"), None);
    }

    #[test]
    fn unknown_link_speeds_are_left_out() {
        assert_eq!(known_speed(u64::MAX), None);
        assert_eq!(known_speed(0), None);
        assert_eq!(known_speed(425_984_000), Some(425_984_000));
    }

    #[test]
    fn looking_for_unbound_tethers_is_read_only_and_does_not_fail() {
        // Whatever this machine has attached: the call only reads the device tree.
        for unbound in detect_unbound() {
            assert_ne!(unbound.problem, 0);
            assert!(unbound.instance_id.to_ascii_uppercase().starts_with(r"USB\"));
        }
    }
}
