//! macOS: USB network interfaces from the I/O Registry (`ioreg`), the
//! tablet's address from the interface's DHCP lease (`ipconfig getoption`).
//! Read-only: both commands only print.
//!
//! macOS drives CDC-NCM and CDC-ECM itself. It has no RNDIS driver, so a
//! tablet that only offers RNDIS tethering produces no interface here.

use std::collections::BTreeMap;
use std::net::IpAddr;

use super::{PeerSource, TetherError, TetherKind, TetherLink};

/// A network interface that hangs off a USB device in the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbNetwork {
    pub bsd_name: String,
    pub kind: TetherKind,
    pub vendor_id: Option<u16>,
    pub product_id: Option<u16>,
    pub serial: Option<String>,
    pub product: Option<String>,
}

struct Node {
    depth: usize,
    class: String,
    properties: BTreeMap<String, String>,
}

fn kind_from_classes<'a>(classes: impl Iterator<Item = &'a str>) -> TetherKind {
    let mut other = String::new();
    for class in classes {
        let upper = class.to_ascii_uppercase();
        if upper.contains("NCM") {
            return TetherKind::Ncm;
        }
        if upper.contains("ECM") {
            return TetherKind::Ecm;
        }
        if upper.contains("RNDIS") {
            return TetherKind::Rndis;
        }
        if other.is_empty() && upper.contains("USB") && !upper.contains("IOUSBHOST") {
            other = class.to_string();
        }
    }
    TetherKind::Other(other)
}

/// Finds USB-backed network interfaces in the output of
/// `ioreg -p IOService -l -w 0`.
///
/// The output is a tree: a node line is `+-o Name  <class C, ...>` at some
/// indentation, followed by its `"key" = value` property lines and then its
/// children, which are indented further.
pub fn parse_ioreg(text: &str) -> Vec<UsbNetwork> {
    let mut stack: Vec<Node> = Vec::new();
    let mut found = Vec::new();
    for line in text.lines() {
        if let Some(depth) = line.find("+-o ") {
            while stack.last().is_some_and(|n| n.depth >= depth) {
                stack.pop();
            }
            let class = line
                .split("<class ")
                .nth(1)
                .and_then(|rest| rest.split([',', '>']).next())
                .unwrap_or("")
                .trim()
                .to_string();
            stack.push(Node {
                depth,
                class,
                properties: BTreeMap::new(),
            });
            continue;
        }
        let property = line.trim_start_matches(['|', ' ']);
        let Some((key, value)) = property.split_once(" = ") else {
            continue;
        };
        let key = key.trim().trim_matches('"').to_string();
        let value = value.trim().trim_matches('"').to_string();
        let Some(node) = stack.last_mut() else {
            continue;
        };
        node.properties.insert(key.clone(), value.clone());
        if key != "BSD Name" {
            continue;
        }
        let Some(usb) = stack
            .iter()
            .rev()
            .find(|n| n.class == "IOUSBHostDevice" || n.class == "IOUSBDevice")
        else {
            continue;
        };
        let number = |k: &str| usb.properties.get(k).and_then(|v| v.parse::<u16>().ok());
        found.push(UsbNetwork {
            bsd_name: value,
            kind: kind_from_classes(stack.iter().rev().map(|n| n.class.as_str())),
            vendor_id: number("idVendor"),
            product_id: number("idProduct"),
            serial: usb
                .properties
                .get("USB Serial Number")
                .or_else(|| usb.properties.get("kUSBSerialNumberString"))
                .cloned(),
            product: usb
                .properties
                .get("USB Product Name")
                .or_else(|| usb.properties.get("kUSBProductString"))
                .cloned(),
        });
    }
    found
}

/// Parses the single address `ipconfig getoption <if> <option>` prints.
pub fn parse_ipconfig_address(output: &str) -> Option<IpAddr> {
    output.trim().parse().ok().filter(|ip: &IpAddr| !ip.is_unspecified())
}

/// Combines the registry view with addresses and DHCP answers.
pub fn build(
    networks: Vec<UsbNetwork>,
    addresses: &BTreeMap<String, Vec<IpAddr>>,
    mut dhcp_option: impl FnMut(&str, &str) -> Option<IpAddr>,
) -> Vec<TetherLink> {
    networks
        .into_iter()
        .map(|n| {
            let local_addresses = addresses.get(&n.bsd_name).cloned().unwrap_or_default();
            let peer = dhcp_option(&n.bsd_name, "router")
                .map(|ip| (ip, PeerSource::Gateway))
                .or_else(|| {
                    dhcp_option(&n.bsd_name, "server_identifier")
                        .map(|ip| (ip, PeerSource::DhcpServer))
                });
            TetherLink {
                up: local_addresses.iter().any(IpAddr::is_ipv4),
                interface: n.bsd_name,
                description: n.product,
                kind: n.kind,
                local_addresses,
                peer,
                usb_vendor_id: n.vendor_id,
                usb_product_id: n.product_id,
                usb_serial: n.serial,
                platform_id: None,
                link_speed_bps: None,
                adapter_id: None,
            }
        })
        .collect()
}

#[cfg(target_os = "macos")]
pub fn detect() -> Result<Vec<TetherLink>, TetherError> {
    use std::process::Command;
    let output = Command::new("/usr/sbin/ioreg")
        .args(["-p", "IOService", "-l", "-w", "0"])
        .output()
        .map_err(|e| TetherError(format!("ioreg: {e}")))?;
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(build(
        parse_ioreg(&text),
        &super::interface_addresses(),
        |interface, option| {
            let out = Command::new("/usr/sbin/ipconfig")
                .args(["getoption", interface, option])
                .output()
                .ok()?;
            parse_ipconfig_address(&String::from_utf8_lossy(&out.stdout))
        },
    ))
}

#[allow(dead_code)]
fn _error_type_is_used(e: TetherError) -> TetherError {
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    // Shaped like `ioreg -p IOService -l -w 0` output; written by hand, not
    // captured from a Mac.
    const IOREG: &str = r#"
+-o Root  <class IORegistryEntry, id 0x100000100, retain 20>
  +-o J314sAP  <class IOPlatformExpertDevice, id 0x100000110, registered, matched, active, busy 0 (1 ms), retain 40>
    | {
    |   "manufacturer" = <"Apple Inc.">
    | }
    +-o AppleT8112USBXHCI@01000000  <class AppleT8112USBXHCI, id 0x1000004a0, registered, matched, active, busy 0 (3 ms), retain 60>
    | +-o Pixel 7@01100000  <class IOUSBHostDevice, id 0x100000a3c, registered, matched, active, busy 0 (5 ms), retain 30>
    | | | {
    | | |   "idVendor" = 6353
    | | |   "idProduct" = 20203
    | | |   "USB Serial Number" = "28071FDH2000AB"
    | | |   "USB Product Name" = "Pixel 7"
    | | | }
    | | +-o IOUSBHostInterface@1  <class IOUSBHostInterface, id 0x100000a44, registered, matched, active, busy 0 (2 ms), retain 9>
    | |   | {
    | |   |   "bInterfaceClass" = 10
    | |   | }
    | |   +-o AppleUSBNCMData  <class AppleUSBNCMData, id 0x100000a50, registered, matched, active, busy 0 (1 ms), retain 8>
    | |     +-o en7  <class IOEthernetInterface, id 0x100000a58, registered, matched, active, busy 0 (0 ms), retain 10>
    | |       | {
    | |       |   "BSD Name" = "en7"
    | |       |   "IOInterfaceUnit" = 7
    | |       | }
    | |       +-o IONetworkStack  <class IONetworkStack, id 0x100000300, registered, matched, active, busy 0 (0 ms), retain 12>
    | +-o USB Drive@01200000  <class IOUSBHostDevice, id 0x100000b00, registered, matched, active, busy 0 (5 ms), retain 30>
    |   | {
    |   |   "idVendor" = 1921
    |   | }
    |   +-o disk4  <class IOMedia, id 0x100000b10, registered, matched, active, busy 0 (0 ms), retain 10>
    |       {
    |         "BSD Name" = "disk4"
    |       }
    +-o en0  <class IOEthernetInterface, id 0x100000200, registered, matched, active, busy 0 (0 ms), retain 10>
        {
          "BSD Name" = "en0"
        }
"#;

    #[test]
    fn usb_network_interfaces_are_found_with_their_device() {
        let found = parse_ioreg(IOREG);
        let net: Vec<&UsbNetwork> = found.iter().filter(|n| n.bsd_name.starts_with("en")).collect();
        assert_eq!(net.len(), 1, "{found:?}");
        assert_eq!(
            net[0],
            &UsbNetwork {
                bsd_name: "en7".into(),
                kind: TetherKind::Ncm,
                vendor_id: Some(0x18D1),
                product_id: Some(20203),
                serial: Some("28071FDH2000AB".into()),
                product: Some("Pixel 7".into()),
            }
        );
        // The built-in en0 has no USB ancestor.
        assert!(!found.iter().any(|n| n.bsd_name == "en0"));
    }

    #[test]
    fn links_take_the_router_then_the_dhcp_server() {
        let networks: Vec<UsbNetwork> = parse_ioreg(IOREG)
            .into_iter()
            .filter(|n| n.bsd_name == "en7")
            .collect();
        let mut addresses = BTreeMap::new();
        addresses.insert("en7".to_string(), vec!["192.168.42.20".parse().unwrap()]);
        let links = build(networks.clone(), &addresses, |_, option| {
            (option == "server_identifier").then(|| "192.168.42.129".parse().unwrap())
        });
        assert_eq!(
            links[0].peer,
            Some(("192.168.42.129".parse().unwrap(), PeerSource::DhcpServer))
        );
        assert!(links[0].up);
        assert_eq!(links[0].dial_target(1445), Some("192.168.42.129:1445".parse().unwrap()));

        let links = build(networks, &BTreeMap::new(), |_, _| None);
        assert!(!links[0].up);
        assert_eq!(links[0].peer, None);
    }

    #[test]
    fn ipconfig_output() {
        assert_eq!(
            parse_ipconfig_address("192.168.42.129\n"),
            Some("192.168.42.129".parse().unwrap())
        );
        assert_eq!(parse_ipconfig_address(""), None);
        assert_eq!(parse_ipconfig_address("0.0.0.0\n"), None);
    }
}
