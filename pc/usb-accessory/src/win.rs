//! Windows device-tree helpers shared by discovery, driver checks, the adb
//! interface switcher and tethering detection. Everything here only reads.

#![allow(clippy::missing_safety_doc)]

use std::ptr::{null, null_mut};

use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Devices::Properties::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Services::*;

/// Device interface class every adb-capable interface registers; it is how
/// adb itself finds devices.
pub const ANDROID_ADB_INTERFACE_GUID: GUID = GUID {
    data1: 0xF72F_E0D4,
    data2: 0xCBCB,
    data3: 0x407D,
    data4: [0x88, 0x14, 0x9E, 0xD6, 0x73, 0xD0, 0xDD, 0x6B],
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Splits a REG_MULTI_SZ style buffer.
pub fn multi_sz(buf: &[u16]) -> Vec<String> {
    buf.split(|&c| c == 0)
        .filter(|s| !s.is_empty())
        .map(String::from_utf16_lossy)
        .collect()
}

/// A node of the device tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DevNode(pub u32);

impl DevNode {
    /// Finds a node by instance id. With `phantom`, nodes of devices that are
    /// not attached right now are found too.
    pub fn locate(instance_id: &str, phantom: bool) -> Option<DevNode> {
        let id = wide(instance_id);
        let mut inst = 0u32;
        let flags = if phantom {
            CM_LOCATE_DEVNODE_PHANTOM
        } else {
            CM_LOCATE_DEVNODE_NORMAL
        };
        let r = unsafe { CM_Locate_DevNodeW(&mut inst, id.as_ptr(), flags) };
        (r == CR_SUCCESS).then_some(DevNode(inst))
    }

    pub fn instance_id(&self) -> Option<String> {
        let mut buf = [0u16; 512];
        let r = unsafe { CM_Get_Device_IDW(self.0, buf.as_mut_ptr(), buf.len() as u32, 0) };
        (r == CR_SUCCESS).then(|| from_wide(&buf))
    }

    /// `(status flags, problem code)`; `None` when the device is not present.
    pub fn status(&self) -> Option<(u32, u32)> {
        let (mut status, mut problem) = (0u32, 0u32);
        let r = unsafe { CM_Get_DevNode_Status(&mut status, &mut problem, self.0, 0) };
        (r == CR_SUCCESS).then_some((status, problem))
    }

    pub fn parent(&self) -> Option<DevNode> {
        let mut inst = 0u32;
        let r = unsafe { CM_Get_Parent(&mut inst, self.0, 0) };
        (r == CR_SUCCESS).then_some(DevNode(inst))
    }

    pub fn children(&self) -> Vec<DevNode> {
        let mut out = Vec::new();
        let mut inst = 0u32;
        if unsafe { CM_Get_Child(&mut inst, self.0, 0) } != CR_SUCCESS {
            return out;
        }
        out.push(DevNode(inst));
        loop {
            let mut next = 0u32;
            if unsafe { CM_Get_Sibling(&mut next, inst, 0) } != CR_SUCCESS {
                return out;
            }
            out.push(DevNode(next));
            inst = next;
        }
    }

    fn property_raw(&self, key: &DEVPROPKEY) -> Option<(u32, Vec<u8>)> {
        let mut kind = 0u32;
        let mut size = 0u32;
        let r = unsafe { CM_Get_DevNode_PropertyW(self.0, key, &mut kind, null_mut(), &mut size, 0) };
        if r != CR_BUFFER_SMALL || size == 0 {
            return None;
        }
        // u16 storage keeps the buffer aligned for string properties.
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let r = unsafe {
            CM_Get_DevNode_PropertyW(self.0, key, &mut kind, buf.as_mut_ptr().cast(), &mut size, 0)
        };
        if r != CR_SUCCESS {
            return None;
        }
        let bytes: Vec<u8> = buf.iter().flat_map(|w| w.to_le_bytes()).collect();
        Some((kind, bytes[..size as usize].to_vec()))
    }

    fn property_wide(&self, key: &DEVPROPKEY) -> Option<Vec<u16>> {
        let (_, bytes) = self.property_raw(key)?;
        Some(
            bytes
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect(),
        )
    }

    pub fn string(&self, key: &DEVPROPKEY) -> Option<String> {
        self.property_wide(key).map(|w| from_wide(&w))
    }

    pub fn strings(&self, key: &DEVPROPKEY) -> Vec<String> {
        self.property_wide(key).map(|w| multi_sz(&w)).unwrap_or_default()
    }

    /// Name of the function driver service, for example `WINUSB`.
    pub fn service(&self) -> Option<String> {
        self.string(&DEVPKEY_Device_Service).filter(|s| !s.is_empty())
    }

    pub fn compatible_ids(&self) -> Vec<String> {
        self.strings(&DEVPKEY_Device_CompatibleIds)
    }

    pub fn hardware_ids(&self) -> Vec<String> {
        self.strings(&DEVPKEY_Device_HardwareIds)
    }

    pub fn lower_filters(&self) -> Vec<String> {
        self.strings(&DEVPKEY_Device_LowerFilters)
    }

    pub fn description(&self) -> Option<String> {
        self.string(&DEVPKEY_Device_FriendlyName)
            .or_else(|| self.string(&DEVPKEY_Device_DeviceDesc))
    }

    /// Paths of the device interfaces of `class` this node exposes now.
    pub fn interface_paths(&self, class: &GUID) -> Vec<String> {
        let Some(id) = self.instance_id() else {
            return Vec::new();
        };
        let id = wide(&id);
        let mut len = 0u32;
        let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
        if unsafe { CM_Get_Device_Interface_List_SizeW(&mut len, class, id.as_ptr(), flags) }
            != CR_SUCCESS
            || len <= 1
        {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        let r = unsafe {
            CM_Get_Device_Interface_ListW(class, id.as_ptr(), buf.as_mut_ptr(), len, flags)
        };
        if r != CR_SUCCESS {
            return Vec::new();
        }
        multi_sz(&buf)
    }
}

/// Instance ids under one enumerator (`USB`), attached or not.
pub fn instance_ids(enumerator: &str) -> Vec<String> {
    let filter = wide(enumerator);
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR;
    let mut len = 0u32;
    if unsafe { CM_Get_Device_ID_List_SizeW(&mut len, filter.as_ptr(), flags) } != CR_SUCCESS
        || len <= 1
    {
        return Vec::new();
    }
    let mut buf = vec![0u16; len as usize];
    if unsafe { CM_Get_Device_ID_ListW(filter.as_ptr(), buf.as_mut_ptr(), len, flags) }
        != CR_SUCCESS
    {
        return Vec::new();
    }
    multi_sz(&buf)
}

/// `VID_xxxx` / `PID_xxxx` from an instance or hardware id.
pub fn parse_vid_pid(id: &str) -> Option<(u16, u16)> {
    let upper = id.to_ascii_uppercase();
    let field = |tag: &str| -> Option<u16> {
        let at = upper.find(tag)? + tag.len();
        u16::from_str_radix(upper.get(at..at + 4)?, 16).ok()
    };
    Some((field("VID_")?, field("PID_")?))
}

/// The serial part of a USB instance id: the last segment, unless Windows
/// made it up (generated ids contain `&`).
pub fn serial_from_instance_id(id: &str) -> Option<String> {
    let last = id.rsplit('\\').next()?;
    (!last.is_empty() && !last.contains('&') && id.matches('\\').count() == 2)
        .then(|| last.to_string())
}

/// Process ids of running programs with this executable name.
pub fn processes_named(exe: &str) -> Vec<u32> {
    let mut pids = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return pids;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut entry);
        while ok != 0 {
            if from_wide(&entry.szExeFile).eq_ignore_ascii_case(exe) {
                pids.push(entry.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut entry);
        }
        CloseHandle(snap);
    }
    pids
}

/// State of a service as the service manager reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceQuery {
    NotInstalled,
    Stopped,
    Running,
    /// Installed, in some other state (starting, stopping, paused).
    OtherState(u32),
    /// The query itself failed with this Win32 error.
    Failed(u32),
}

pub fn query_service(name: &str) -> ServiceQuery {
    unsafe {
        let scm = OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT);
        if scm.is_null() {
            return ServiceQuery::Failed(GetLastError());
        }
        let name = wide(name);
        let svc = OpenServiceW(scm, name.as_ptr(), SERVICE_QUERY_STATUS);
        let result = if svc.is_null() {
            match GetLastError() {
                ERROR_SERVICE_DOES_NOT_EXIST => ServiceQuery::NotInstalled,
                e => ServiceQuery::Failed(e),
            }
        } else {
            let mut status: SERVICE_STATUS = std::mem::zeroed();
            let r = if QueryServiceStatus(svc, &mut status) == 0 {
                ServiceQuery::Failed(GetLastError())
            } else {
                match status.dwCurrentState {
                    SERVICE_RUNNING => ServiceQuery::Running,
                    SERVICE_STOPPED => ServiceQuery::Stopped,
                    other => ServiceQuery::OtherState(other),
                }
            };
            CloseServiceHandle(svc);
            r
        };
        CloseServiceHandle(scm);
        result
    }
}

/// A string value under `HKEY_LOCAL_MACHINE`.
pub fn hklm_string(subkey: &str, value: &str) -> Option<String> {
    let (subkey, value) = (wide(subkey), wide(value));
    let mut buf = vec![0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (r == ERROR_SUCCESS).then(|| from_wide(&buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_parsed() {
        assert_eq!(
            parse_vid_pid(r"USB\VID_04E8&PID_6860\R52T10C0JHF"),
            Some((0x04E8, 0x6860))
        );
        assert_eq!(parse_vid_pid(r"usb\vid_18d1&pid_2d01&mi_00\7&1&0"), Some((0x18D1, 0x2D01)));
        assert_eq!(parse_vid_pid(r"ROOT\NET\0000"), None);
        assert_eq!(
            serial_from_instance_id(r"USB\VID_04E8&PID_6860\R52T10C0JHF").as_deref(),
            Some("R52T10C0JHF")
        );
        assert_eq!(serial_from_instance_id(r"USB\VID_04E8&PID_6860&MI_03\7&2A&0&0003"), None);
    }

    #[test]
    fn multi_sz_splits() {
        let buf: Vec<u16> = "a\0bc\0\0".encode_utf16().collect();
        assert_eq!(multi_sz(&buf), vec!["a", "bc"]);
    }
}
