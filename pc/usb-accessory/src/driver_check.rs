//! What this machine has in place for the accessory routes. Read-only.
//!
//! * Windows, tablet in accessory mode: is a WinUSB driver bound to the
//!   `18D1:2D00` node, or to interface 0 of `18D1:2D01`? Windows binds none
//!   by itself; an INF-only WinUSB package is needed (ours, or one a phone
//!   vendor's driver suite already installed).
//! * Windows, tablet in normal mode: is the UberDisplay USB filter driver
//!   installed, loaded and answering?
//! * Linux: is the udev rule installed?
//! * macOS: nothing is needed.

use std::fmt;

use crate::switcher::kernel_filter::VersionStatus;

/// A device node Windows created for a tablet's accessory interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessoryNode {
    pub instance_id: String,
    /// Attached right now. Windows keeps nodes of devices seen earlier.
    pub present: bool,
    /// Function driver service bound to the node.
    pub service: Option<String>,
    /// Device Manager problem code; 28 means no driver is installed.
    pub problem_code: Option<u32>,
}

impl AccessoryNode {
    pub fn winusb_bound(&self) -> bool {
        self.service
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("WINUSB"))
    }
}

/// State of the driver for the accessory interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessoryDriver {
    /// This system needs no driver (macOS, Linux).
    NotNeeded,
    /// A tablet is attached in accessory mode with WinUSB bound: ready.
    Bound { instance_id: String },
    /// A tablet is attached in accessory mode and has no usable driver.
    Missing {
        instance_id: String,
        service: Option<String>,
        problem_code: Option<u32>,
    },
    /// No tablet is in accessory mode now, but an earlier one was bound to
    /// WinUSB, so a driver package that covers it is installed.
    InstalledForEarlierDevice,
    /// No tablet in accessory mode has been seen with a driver. Whether a
    /// package is installed is unknown until one is attached.
    Unknown,
}

/// State of the filter driver's service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterService {
    /// This system has no such driver (macOS, Linux).
    NotApplicable,
    NotInstalled,
    /// Installed, not loaded. It is a demand-start driver: Windows loads it
    /// when a device it filters is attached.
    Stopped,
    Running,
    Unknown(String),
}

/// State of the filter driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterDriver {
    pub service: FilterService,
    /// The driver's own answer on its control device, or why there is none.
    pub control: Result<VersionStatus, String>,
    /// Device nodes that list the driver as a lower filter.
    pub filtered_nodes: Vec<String>,
}

/// Everything [`check`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverReport {
    pub accessory: AccessoryDriver,
    pub accessory_nodes: Vec<AccessoryNode>,
    pub filter: FilterDriver,
    /// Running adb servers. One of them blocks the `adb_interface` switcher.
    pub adb_server_pids: Vec<u32>,
    /// Linux: whether the udev rule is installed. `None` elsewhere.
    pub udev_rule_installed: Option<bool>,
}

/// Decides the accessory driver state from the nodes Windows knows.
pub fn evaluate_accessory(nodes: &[AccessoryNode]) -> AccessoryDriver {
    let present: Vec<&AccessoryNode> = nodes.iter().filter(|n| n.present).collect();
    // A present node without a driver is the thing the user has to fix, even
    // when another tablet is fine.
    if let Some(n) = present.iter().find(|n| !n.winusb_bound()) {
        return AccessoryDriver::Missing {
            instance_id: n.instance_id.clone(),
            service: n.service.clone(),
            problem_code: n.problem_code,
        };
    }
    if let Some(n) = present.first() {
        return AccessoryDriver::Bound {
            instance_id: n.instance_id.clone(),
        };
    }
    if nodes.iter().any(|n| n.winusb_bound()) {
        return AccessoryDriver::InstalledForEarlierDevice;
    }
    AccessoryDriver::Unknown
}

/// True for the instance ids of accessory interface nodes: the whole device
/// for `2D00`, interface 0 for the composite `2D01`.
pub fn is_accessory_node_id(instance_id: &str) -> bool {
    let id = instance_id.to_ascii_uppercase();
    id.starts_with(r"USB\VID_18D1&PID_2D00\") || id.starts_with(r"USB\VID_18D1&PID_2D01&MI_00\")
}

impl fmt::Display for AccessoryDriver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AccessoryDriver::NotNeeded => write!(f, "not needed on this system"),
            AccessoryDriver::Bound { instance_id } => {
                write!(f, "WinUSB is bound to the attached accessory ({instance_id})")
            }
            AccessoryDriver::Missing {
                instance_id,
                service,
                problem_code,
            } => write!(
                f,
                "MISSING for the attached accessory {instance_id} (driver: {}, problem code: {})",
                service.as_deref().unwrap_or("none"),
                problem_code.map_or("none".to_string(), |c| c.to_string())
            ),
            AccessoryDriver::InstalledForEarlierDevice => write!(
                f,
                "installed (an accessory seen earlier is bound to WinUSB; none attached now)"
            ),
            AccessoryDriver::Unknown => write!(
                f,
                "unknown (no accessory-mode device has been seen with a driver)"
            ),
        }
    }
}

impl fmt::Display for FilterService {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FilterService::NotApplicable => write!(f, "not applicable on this system"),
            FilterService::NotInstalled => write!(f, "not installed"),
            FilterService::Stopped => write!(f, "installed, not loaded"),
            FilterService::Running => write!(f, "running"),
            FilterService::Unknown(why) => write!(f, "unknown ({why})"),
        }
    }
}

/// Inspects this machine. Changes nothing.
pub fn check() -> DriverReport {
    platform::check()
}

#[cfg(target_os = "windows")]
mod platform {
    use super::*;
    use crate::switcher::kernel_filter::{self, SERVICE_NAME};
    use crate::win::{self, DevNode, ServiceQuery};

    pub fn check() -> DriverReport {
        let ids = win::instance_ids("USB");
        let mut accessory_nodes = Vec::new();
        let mut filtered_nodes = Vec::new();
        for id in &ids {
            let Some(node) = DevNode::locate(id, true) else {
                continue;
            };
            let status = node.status();
            if is_accessory_node_id(id) {
                accessory_nodes.push(AccessoryNode {
                    instance_id: id.clone(),
                    present: status.is_some(),
                    service: node.service(),
                    problem_code: status.map(|(_, problem)| problem).filter(|&p| p != 0),
                });
            }
            if node
                .lower_filters()
                .iter()
                .any(|f| f.eq_ignore_ascii_case(SERVICE_NAME))
            {
                filtered_nodes.push(id.clone());
            }
        }
        let service = match win::query_service(SERVICE_NAME) {
            ServiceQuery::NotInstalled => FilterService::NotInstalled,
            ServiceQuery::Stopped => FilterService::Stopped,
            ServiceQuery::Running => FilterService::Running,
            ServiceQuery::OtherState(s) => FilterService::Unknown(format!("service state {s}")),
            ServiceQuery::Failed(e) => FilterService::Unknown(format!("Windows error {e}")),
        };
        let control = kernel_filter::connect_read_only()
            .and_then(|driver| driver.version())
            .map_err(|e| e.to_string());
        DriverReport {
            accessory: evaluate_accessory(&accessory_nodes),
            accessory_nodes,
            filter: FilterDriver {
                service,
                control,
                filtered_nodes,
            },
            adb_server_pids: crate::switcher::adb_interface::adb_server_pids(),
            udev_rule_installed: None,
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::*;
    use crate::switcher::kernel_filter::DriverError;

    pub fn check() -> DriverReport {
        DriverReport {
            accessory: AccessoryDriver::NotNeeded,
            accessory_nodes: Vec::new(),
            filter: FilterDriver {
                service: FilterService::NotApplicable,
                control: Err(DriverError::NotConnected.to_string()),
                filtered_nodes: Vec::new(),
            },
            adb_server_pids: Vec::new(),
            udev_rule_installed: udev_rule_installed(),
        }
    }

    #[cfg(target_os = "linux")]
    fn udev_rule_installed() -> Option<bool> {
        let dirs = [
            "/etc/udev/rules.d",
            "/run/udev/rules.d",
            "/usr/local/lib/udev/rules.d",
            "/usr/lib/udev/rules.d",
            "/lib/udev/rules.d",
        ];
        let found = dirs.iter().any(|dir| {
            std::fs::read_dir(dir).into_iter().flatten().flatten().any(|entry| {
                std::fs::read_to_string(entry.path())
                    .map(|text| super::rule_text_covers_accessory(&text))
                    .unwrap_or(false)
            })
        });
        Some(found)
    }

    #[cfg(not(target_os = "linux"))]
    fn udev_rule_installed() -> Option<bool> {
        None
    }
}

/// True when udev rule text has a rule for the accessory ids.
pub fn rule_text_covers_accessory(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim().to_ascii_lowercase();
        !line.starts_with('#') && line.contains("18d1") && line.contains("2d0")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: &str, present: bool, service: Option<&str>, problem: Option<u32>) -> AccessoryNode {
        AccessoryNode {
            instance_id: id.into(),
            present,
            service: service.map(str::to_string),
            problem_code: problem,
        }
    }

    #[test]
    fn accessory_node_ids() {
        assert!(is_accessory_node_id(r"USB\VID_18D1&PID_2D00\R58R44L6M2L"));
        assert!(is_accessory_node_id(r"usb\vid_18d1&pid_2d01&mi_00\7&abc&0&0000"));
        // The composite parent and the adb interface are not the accessory.
        assert!(!is_accessory_node_id(r"USB\VID_18D1&PID_2D01\R58R44L6M2L"));
        assert!(!is_accessory_node_id(r"USB\VID_18D1&PID_2D01&MI_01\7&abc&0&0001"));
        assert!(!is_accessory_node_id(r"USB\VID_04E8&PID_6860\R52T10C0JHF"));
    }

    #[test]
    fn accessory_driver_states() {
        assert_eq!(evaluate_accessory(&[]), AccessoryDriver::Unknown);
        assert_eq!(
            evaluate_accessory(&[node("old", false, Some("WINUSB"), None)]),
            AccessoryDriver::InstalledForEarlierDevice
        );
        assert_eq!(
            evaluate_accessory(&[node("old", false, None, None)]),
            AccessoryDriver::Unknown
        );
        assert_eq!(
            evaluate_accessory(&[
                node("old", false, Some("WINUSB"), None),
                node("now", true, Some("WinUSB"), None)
            ]),
            AccessoryDriver::Bound {
                instance_id: "now".into()
            }
        );
        // An attached node without a driver wins over everything else.
        assert_eq!(
            evaluate_accessory(&[
                node("ok", true, Some("WINUSB"), None),
                node("bad", true, None, Some(28)),
                node("old", false, Some("WINUSB"), None),
            ]),
            AccessoryDriver::Missing {
                instance_id: "bad".into(),
                service: None,
                problem_code: Some(28)
            }
        );
    }

    #[test]
    fn udev_rule_text() {
        assert!(rule_text_covers_accessory(
            "SUBSYSTEM==\"usb\", ATTR{idVendor}==\"18d1\", ATTR{idProduct}==\"2d00\", TAG+=\"uaccess\""
        ));
        assert!(!rule_text_covers_accessory("# 18d1 2d00 mentioned in a comment only"));
        assert!(!rule_text_covers_accessory("ATTR{idVendor}==\"04e8\""));
    }
}
