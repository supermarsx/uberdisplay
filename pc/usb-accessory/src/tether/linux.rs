//! Linux: USB network interfaces from sysfs, the tablet's address from the
//! routing table or the neighbour table. Read-only.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;

use super::{kind_from_class, PeerSource, TetherError, TetherKind, TetherLink};

/// The gateway of `interface` in `/proc/net/route` text.
pub fn gateway_from_routes(routes: &str, interface: &str) -> Option<Ipv4Addr> {
    const RTF_GATEWAY: u32 = 0x2;
    routes.lines().skip(1).find_map(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 4 || f[0] != interface {
            return None;
        }
        let flags = u32::from_str_radix(f[3], 16).ok()?;
        let gateway = u32::from_str_radix(f[2], 16).ok()?;
        // The kernel prints the address as a native-endian integer.
        (flags & RTF_GATEWAY != 0 && gateway != 0).then(|| Ipv4Addr::from(gateway.to_ne_bytes()))
    })
}

/// The first resolved neighbour on `interface` in `/proc/net/arp` text.
pub fn neighbour_from_arp(arp: &str, interface: &str) -> Option<Ipv4Addr> {
    arp.lines().skip(1).find_map(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 6 || f[5] != interface {
            return None;
        }
        let flags = u32::from_str_radix(f[2].trim_start_matches("0x"), 16).ok()?;
        (flags & 0x2 != 0).then(|| f[0].parse().ok())?
    })
}

fn kind_from_driver(driver: &str) -> Option<TetherKind> {
    match driver {
        "rndis_host" => Some(TetherKind::Rndis),
        "cdc_ncm" | "cdc_mbim" => Some(TetherKind::Ncm),
        "cdc_ether" => Some(TetherKind::Ecm),
        _ => None,
    }
}

fn read(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

fn hex<T: TryFrom<u32>>(path: &Path) -> Option<T> {
    T::try_from(u32::from_str_radix(&read(path)?, 16).ok()?).ok()
}

/// Walks `<sys>/class/net` for interfaces whose device is a USB interface.
pub fn scan(
    sys: &Path,
    routes: &str,
    arp: &str,
    addresses: &BTreeMap<String, Vec<IpAddr>>,
) -> Vec<TetherLink> {
    let mut links = Vec::new();
    let Ok(entries) = std::fs::read_dir(sys.join("class/net")) else {
        return links;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let device = entry.path().join("device");
        let subsystem = std::fs::read_link(device.join("subsystem"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
        if subsystem.as_deref() != Some("usb") {
            continue;
        }
        let Ok(interface_dir) = std::fs::canonicalize(&device) else {
            continue;
        };
        let driver = std::fs::read_link(device.join("driver"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let class = (
            hex::<u8>(&interface_dir.join("bInterfaceClass")),
            hex::<u8>(&interface_dir.join("bInterfaceSubClass")),
            hex::<u8>(&interface_dir.join("bInterfaceProtocol")),
        );
        let kind = match class {
            (Some(c), Some(s), Some(p)) => kind_from_class(c, s, p),
            _ => None,
        }
        .or_else(|| kind_from_driver(&driver))
        .unwrap_or(TetherKind::Other(driver));
        let usb_device = interface_dir.parent().map(Path::to_path_buf);
        let attr = |file: &str| usb_device.as_ref().map(|d| d.join(file));
        let peer = gateway_from_routes(routes, &name)
            .map(|ip| (IpAddr::V4(ip), PeerSource::Gateway))
            .or_else(|| {
                neighbour_from_arp(arp, &name).map(|ip| (IpAddr::V4(ip), PeerSource::Neighbour))
            });
        links.push(TetherLink {
            up: read(&entry.path().join("carrier")).as_deref() == Some("1"),
            description: attr("product").and_then(|p| read(&p)),
            kind,
            local_addresses: addresses.get(&name).cloned().unwrap_or_default(),
            peer,
            usb_vendor_id: attr("idVendor").and_then(|p| hex(&p)),
            usb_product_id: attr("idProduct").and_then(|p| hex(&p)),
            usb_serial: attr("serial").and_then(|p| read(&p)),
            platform_id: Some(interface_dir.display().to_string()),
            link_speed_bps: read(&entry.path().join("speed"))
                .and_then(|mbps| mbps.trim().parse::<u64>().ok())
                .filter(|mbps| *mbps > 0 && *mbps < 1_000_000)
                .map(|mbps| mbps * 1_000_000),
            adapter_id: None,
            interface: name,
        });
    }
    links
}

#[cfg(target_os = "linux")]
pub fn detect() -> Result<Vec<TetherLink>, TetherError> {
    let routes = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    let arp = std::fs::read_to_string("/proc/net/arp").unwrap_or_default();
    Ok(scan(
        Path::new("/sys"),
        &routes,
        &arp,
        &super::interface_addresses(),
    ))
}

#[allow(dead_code)]
fn _error_type_is_used(e: TetherError) -> TetherError {
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROUTES: &str = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n\
        wlan0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\t0\t0\t0\n\
        usb0\t00000000\t812AA8C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n\
        usb0\t002AA8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0\n";

    const ARP: &str = "IP address       HW type     Flags       HW address            Mask     Device\n\
        192.168.1.1      0x1         0x2         00:11:22:33:44:55     *        wlan0\n\
        192.168.42.7     0x1         0x0         00:00:00:00:00:00     *        usb0\n\
        192.168.42.129   0x1         0x2         aa:bb:cc:dd:ee:ff     *        usb0\n";

    #[test]
    #[cfg(target_endian = "little")]
    fn gateway_comes_from_the_interface_route() {
        assert_eq!(
            gateway_from_routes(ROUTES, "usb0"),
            Some(Ipv4Addr::new(192, 168, 42, 129))
        );
        assert_eq!(gateway_from_routes(ROUTES, "usb1"), None);
        // A link route without a gateway is not a gateway.
        let only_link = "h\nusb0\t002AA8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0\n";
        assert_eq!(gateway_from_routes(only_link, "usb0"), None);
    }

    #[test]
    fn neighbour_is_the_first_resolved_entry() {
        assert_eq!(
            neighbour_from_arp(ARP, "usb0"),
            Some(Ipv4Addr::new(192, 168, 42, 129))
        );
        assert_eq!(neighbour_from_arp(ARP, "eth9"), None);
    }

    #[test]
    fn drivers_name_the_function() {
        assert_eq!(kind_from_driver("rndis_host"), Some(TetherKind::Rndis));
        assert_eq!(kind_from_driver("cdc_ncm"), Some(TetherKind::Ncm));
        assert_eq!(kind_from_driver("cdc_ether"), Some(TetherKind::Ecm));
        assert_eq!(kind_from_driver("r8152"), None);
    }

    #[test]
    fn scan_of_a_missing_tree_is_empty() {
        assert!(scan(Path::new("/nonexistent-sys"), "", "", &BTreeMap::new()).is_empty());
    }
}
