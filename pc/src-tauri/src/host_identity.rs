//! Who this host is to a device: a stable random id and a name the owner can change.
//!
//! Kept in `host_identity.json` in the app data folder. The id is made once and never
//! changes; the name defaults to the computer's name. Both are sent to devices in `HostInfo`.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::protocol::device::MAX_HOST_NAME_BYTES;

pub const IDENTITY_FILE: &str = "host_identity.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostIdentity {
    /// 32 hexadecimal digits.
    pub host_id: String,
    pub name: String,
    /// True when the owner typed a name. Otherwise the name follows the computer's name, so
    /// renaming the computer in the system settings renames the host too.
    #[serde(default)]
    pub name_is_custom: bool,
}

impl HostIdentity {
    /// The id as the 16 bytes that go on the wire.
    pub fn id_bytes(&self) -> [u8; 16] {
        let mut bytes = [0u8; 16];
        for (at, byte) in bytes.iter_mut().enumerate() {
            *byte = self
                .host_id
                .get(at * 2..at * 2 + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .unwrap_or(0);
        }
        bytes
    }
}

fn is_host_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// 32 random hexadecimal digits, from the operating system's random number generator.
fn new_host_id() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_ok() {
        return bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    }
    fallback_host_id()
}

/// Only for a system whose random number generator fails: the id tells hosts apart and is
/// not a secret, so the randomness the standard library seeds its hash maps with will do.
fn fallback_host_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::with_capacity(32);
    for round in 0..2u64 {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(round);
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos()),
        );
        out.push_str(&format!("{:016x}", hasher.finish()));
    }
    out
}

/// A host name as it may be saved and sent: no control characters, trimmed, at most 96 bytes.
/// `None` when nothing is left.
pub fn clean_name(name: &str) -> Option<String> {
    let cleaned: String = name.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim();
    let mut end = cleaned.len().min(MAX_HOST_NAME_BYTES);
    while !cleaned.is_char_boundary(end) {
        end -= 1;
    }
    let cleaned = cleaned[..end].trim_end();
    (!cleaned.is_empty()).then(|| cleaned.to_string())
}

/// The name the old default came from: the environment, which on Windows is the upper-case
/// NetBIOS name cut to 15 characters.
fn environment_name() -> Option<String> {
    ["COMPUTERNAME", "HOSTNAME"]
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find_map(|name| clean_name(&name))
}

/// The computer's name as the system settings show it, the default host name.
pub fn computer_name() -> String {
    system_name()
        .and_then(|name| clean_name(&name))
        .or_else(environment_name)
        .unwrap_or_else(|| "This computer".to_string())
}

/// Windows: the device name from Settings > System > About, in the case it was typed.
#[cfg(windows)]
fn system_name() -> Option<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetComputerNameExW(name_type: i32, buffer: *mut u16, size: *mut u32) -> i32;
    }
    // ComputerNamePhysicalDnsHostname: the full name, not the 15-character NetBIOS one.
    const PHYSICAL_DNS_HOSTNAME: i32 = 5;
    let mut size: u32 = 0;
    unsafe { GetComputerNameExW(PHYSICAL_DNS_HOSTNAME, std::ptr::null_mut(), &mut size) };
    if size == 0 || size > 1024 {
        return None;
    }
    let mut buffer = vec![0u16; size as usize];
    let ok = unsafe { GetComputerNameExW(PHYSICAL_DNS_HOSTNAME, buffer.as_mut_ptr(), &mut size) };
    if ok == 0 {
        return None;
    }
    buffer.truncate(size as usize);
    Some(String::from_utf16_lossy(&buffer))
}

/// macOS: the name from System Settings > General > Sharing.
#[cfg(target_os = "macos")]
fn system_name() -> Option<String> {
    command_line("scutil", &["--get", "ComputerName"])
}

/// Linux and others: the pretty host name when one is set, else the host name.
#[cfg(all(not(windows), not(target_os = "macos")))]
fn system_name() -> Option<String> {
    command_line("hostnamectl", &["--pretty"])
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .or_else(|| command_line("hostname", &[]))
}

#[cfg(not(windows))]
fn command_line(program: &str, args: &[&str]) -> Option<String> {
    let output = std::process::Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// Reads the identity in `dir`. A missing or unreadable file, an id of the wrong form or an
/// empty name are replaced: a new id, the computer's name.
pub fn load_from(dir: &Path) -> HostIdentity {
    let path = dir.join(IDENTITY_FILE);
    let saved: Option<HostIdentity> = match crate::store_io::read_json(&path) {
        crate::store_io::Loaded::Value(saved) => Some(saved),
        crate::store_io::Loaded::Missing => None,
        crate::store_io::Loaded::Recovered { reason, backup } => {
            // A new id means paired devices see this PC as a new host; the owner must know.
            crate::store_io::note_recovered("This PC's identity", &path, &reason, backup.as_deref());
            None
        }
    };
    let host_id = saved
        .as_ref()
        .map(|identity| identity.host_id.to_ascii_lowercase())
        .filter(|id| is_host_id(id))
        .unwrap_or_else(new_host_id);
    let system = computer_name();
    // A saved name counts as the owner's only when it was marked so, or when it is neither
    // the system's name nor the name older versions took from the environment.
    let custom = saved.as_ref().and_then(|identity| {
        let name = clean_name(&identity.name)?;
        let followed = name.eq_ignore_ascii_case(&system)
            || environment_name().is_some_and(|old| name.eq_ignore_ascii_case(&old));
        (identity.name_is_custom || !followed).then_some(name)
    });
    HostIdentity {
        host_id,
        name_is_custom: custom.is_some(),
        name: custom.unwrap_or(system),
    }
}

/// Writes the identity: to a temporary file first, then renamed over the old one.
pub fn save_to(dir: &Path, identity: &HostIdentity) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|err| format!("Could not create {}: {err}", dir.display()))?;
    crate::store_io::save_json(&dir.join(IDENTITY_FILE), identity)
}

struct Store {
    dir: Option<PathBuf>,
    identity: HostIdentity,
}

fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| {
        Mutex::new(Store {
            dir: None,
            identity: HostIdentity { host_id: new_host_id(), name: computer_name(), name_is_custom: false },
        })
    })
}

/// Loads the identity from the app data folder, saving it when it was just made.
pub fn init(dir: &Path) {
    let identity = load_from(dir);
    let _ = save_to(dir, &identity);
    let mut store = store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    store.dir = Some(dir.to_path_buf());
    store.identity = identity;
}

pub fn current() -> HostIdentity {
    store().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).identity.clone()
}

/// Changes the host name and saves it. The previous name stays when it cannot be saved.
pub fn set_name(name: &str) -> Result<HostIdentity, String> {
    let name = clean_name(name).ok_or_else(|| "The host name cannot be empty.".to_string())?;
    let mut store = store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // Typing the computer's own name goes back to following it.
    let name_is_custom = !name.eq_ignore_ascii_case(&computer_name());
    let identity = HostIdentity { host_id: store.identity.host_id.clone(), name, name_is_custom };
    if let Some(dir) = store.dir.as_deref() {
        save_to(dir, &identity)?;
    }
    store.identity = identity.clone();
    Ok(identity)
}

/// Changes the name in memory only. For tools and tests.
pub fn set_name_unsaved(name: &str) {
    if let Some(name) = clean_name(name) {
        let mut store = store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        store.identity.name = name;
        store.identity.name_is_custom = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!("uberdisplay-identity-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_id_is_made_once_and_survives_a_restart() {
        let dir = temp_dir("stable");
        let first = load_from(&dir);
        assert!(is_host_id(&first.host_id), "{}", first.host_id);
        assert_eq!(first.name, computer_name());
        save_to(&dir, &first).unwrap();
        assert_eq!(load_from(&dir), first);
        // Two hosts do not get the same id.
        assert_ne!(new_host_id(), new_host_id());
        // The bytes on the wire are the id.
        let identity = HostIdentity { host_id: "ffeeddccbbaa99887766554433221100".into(), name: "x".into(), name_is_custom: true };
        assert_eq!(identity.id_bytes()[..3], [0xff, 0xee, 0xdd]);
        assert_eq!(identity.id_bytes()[15], 0x00);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_damaged_file_is_replaced_and_a_bad_id_is_not_kept() {
        let dir = temp_dir("damaged");
        std::fs::write(dir.join(IDENTITY_FILE), "{ not json").unwrap();
        assert!(is_host_id(&load_from(&dir).host_id));
        std::fs::write(dir.join(IDENTITY_FILE), r#"{"hostId":"../../x","name":"  \u0007 "}"#).unwrap();
        let identity = load_from(&dir);
        assert!(is_host_id(&identity.host_id));
        assert_eq!(identity.name, computer_name());
        // A good file keeps its id (lower case) and its name.
        std::fs::write(dir.join(IDENTITY_FILE), r#"{"hostId":"FFEEDDCCBBAA99887766554433221100","name":"Studio"}"#).unwrap();
        let identity = load_from(&dir);
        assert_eq!(identity.host_id, "ffeeddccbbaa99887766554433221100");
        assert_eq!(identity.name, "Studio");
        assert!(identity.name_is_custom);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_name_follows_the_computer_until_the_owner_types_one() {
        let dir = temp_dir("follow");
        let system = computer_name();
        assert!(!system.is_empty());
        // A name saved by an older version from the environment is not the owner's.
        if let Some(old) = environment_name() {
            let text = format!(r#"{{"hostId":"ffeeddccbbaa99887766554433221100","name":{}}}"#, serde_json::to_string(&old).unwrap());
            std::fs::write(dir.join(IDENTITY_FILE), text).unwrap();
            let identity = load_from(&dir);
            assert_eq!(identity.name, system);
            assert!(!identity.name_is_custom);
        }
        // A marked name is kept even when it matches nothing.
        std::fs::write(dir.join(IDENTITY_FILE), r#"{"hostId":"ffeeddccbbaa99887766554433221100","name":"Desk","nameIsCustom":true}"#).unwrap();
        let identity = load_from(&dir);
        assert_eq!((identity.name.as_str(), identity.name_is_custom), ("Desk", true));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn names_are_cleaned_and_limited() {
        assert_eq!(clean_name("  Studio\u{7} PC \n"), Some("Studio PC".to_string()));
        assert_eq!(clean_name(" \t "), None);
        assert_eq!(clean_name(&"é".repeat(80)).unwrap().len(), 96);
        assert_eq!(clean_name(&format!("a{}", "é".repeat(80))).unwrap().len(), 95);
    }
}
