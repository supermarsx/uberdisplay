//! The PC's keyboard layout, reported to devices in `HostInfo` (spec.md §7.5 `HostInfo`).
//!
//! The layout that counts is the one of the window the owner types into: the foreground
//! window's thread (`GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow()))`).
//! `GetKeyboardLayoutNameW` cannot be used for that, as it only names the calling thread's
//! layout; the KLID is worked out from the HKL instead (`klid_from_hkl`). The layout is polled
//! once a second, and every connected device that takes `HostInfo` gets it again when the
//! layout, its language or the list of installed layouts changes.

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::protocol::device::{HostKeyboard, HOST_OS_LINUX, HOST_OS_MACOS, HOST_OS_WINDOWS, MAX_HOST_LAYOUTS};

static CURRENT: OnceLock<Mutex<Option<HostKeyboard>>> = OnceLock::new();
static POLLER: OnceLock<()> = OnceLock::new();

/// How often the foreground layout is looked at.
pub const POLL_INTERVAL: Duration = Duration::from_secs(1);

fn store() -> &'static Mutex<Option<HostKeyboard>> {
    CURRENT.get_or_init(|| Mutex::new(None))
}

/// What this PC runs, as `HostInfo` says it.
pub fn host_os() -> u8 {
    if cfg!(windows) {
        HOST_OS_WINDOWS
    } else if cfg!(target_os = "macos") {
        HOST_OS_MACOS
    } else {
        HOST_OS_LINUX
    }
}

/// The keyboard as last seen; read now when it has not been read yet.
pub fn current() -> HostKeyboard {
    let mut guard = store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.is_none() {
        *guard = Some(read().unwrap_or_else(|| HostKeyboard { os: host_os(), ..HostKeyboard::default() }));
    }
    guard.clone().unwrap_or_default()
}

/// Starts watching the layout. Runs once per process.
pub fn start() {
    POLLER.get_or_init(|| {
        let _ = std::thread::Builder::new().name("keyboard-layout".into()).spawn(|| loop {
            std::thread::sleep(POLL_INTERVAL);
            // No foreground window (the lock screen, a secure desktop): keep what was seen.
            let Some(now) = read() else { continue };
            let changed = {
                let mut guard = store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                let changed = guard.as_ref() != Some(&now);
                *guard = Some(now.clone());
                changed
            };
            if changed {
                crate::event_log::info(
                    None,
                    "host.keyboardLayout",
                    format!(
                        "The PC's keyboard layout is {} ({}); {} layouts installed.",
                        if now.klid.is_empty() { "unknown" } else { now.klid.as_str() },
                        if now.language.is_empty() { "language unknown" } else { now.language.as_str() },
                        now.installed.len()
                    ),
                );
                crate::host_transport::resend_host_info();
            }
        });
    });
}

/// The Windows layout id (KLID, eight upper-case hex digits) of a keyboard layout handle.
///
/// The low word of an HKL is the input language. The high word is the layout: `0xFnnn` is a
/// layout id (`nnn`) that the `Layout Id` value of one key under
/// `HKLM\SYSTEM\CurrentControlSet\Control\Keyboard Layouts` names (`layout_klid` looks it
/// up); `0xEnnn` is an input method whose KLID is the whole handle; anything else is the
/// language whose default layout is used, so the KLID is `0000` and that word.
pub fn klid_from_hkl(hkl: u32, layout_klid: impl Fn(u16) -> Option<String>) -> String {
    let language = hkl & 0xFFFF;
    let layout = hkl >> 16;
    match layout & 0xF000 {
        0xF000 => layout_klid((layout & 0x0FFF) as u16)
            .map(|klid| klid.to_ascii_uppercase())
            .filter(|klid| klid.len() == 8 && klid.bytes().all(|b| b.is_ascii_hexdigit()))
            .unwrap_or_else(|| format!("{language:08X}")),
        0xE000 => format!("{hkl:08X}"),
        _ if layout == 0 => format!("{language:08X}"),
        _ => format!("{layout:08X}"),
    }
}

/// A BCP-47 tag in its usual case: `pt-pt` becomes `pt-PT`, `sr-latn-rs` `sr-Latn-RS`.
pub fn normalize_tag(tag: &str) -> String {
    let tag = tag.split(';').next().unwrap_or("").trim();
    tag.split(['-', '_'])
        .filter(|part| !part.is_empty())
        .enumerate()
        .map(|(index, part)| match (index, part.len()) {
            (0, _) => part.to_ascii_lowercase(),
            (_, 2) => part.to_ascii_uppercase(),
            (_, 4) => {
                let lower = part.to_ascii_lowercase();
                lower[..1].to_ascii_uppercase() + &lower[1..]
            }
            _ => part.to_ascii_lowercase(),
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// The BCP-47 tag of a Windows language id, from the system's table (`registry`, the
/// `MIME\Database\Rfc1766` list) or, without it, a small built-in one. Empty when unknown.
pub fn language_tag(langid: u16, registry: impl Fn(u16) -> Option<String>) -> String {
    if let Some(tag) = registry(langid).map(|tag| normalize_tag(&tag)).filter(|tag| !tag.is_empty()) {
        return tag;
    }
    let known = match langid {
        0x0409 => "en-US",
        0x0809 => "en-GB",
        0x1009 => "en-CA",
        0x0407 => "de-DE",
        0x0807 => "de-CH",
        0x040C => "fr-FR",
        0x080C => "fr-BE",
        0x0C0C => "fr-CA",
        0x100C => "fr-CH",
        0x0C0A => "es-ES",
        0x080A => "es-MX",
        0x0816 => "pt-PT",
        0x0416 => "pt-BR",
        0x0410 => "it-IT",
        0x0413 => "nl-NL",
        0x0406 => "da-DK",
        0x0414 => "nb-NO",
        0x041D => "sv-SE",
        0x040B => "fi-FI",
        0x0415 => "pl-PL",
        0x0405 => "cs-CZ",
        0x0419 => "ru-RU",
        0x0422 => "uk-UA",
        0x0408 => "el-GR",
        0x041F => "tr-TR",
        0x040D => "he-IL",
        0x0401 => "ar-SA",
        0x0411 => "ja-JP",
        0x0412 => "ko-KR",
        0x0804 => "zh-CN",
        0x0404 => "zh-TW",
        _ => "",
    };
    known.to_string()
}

/// The keyboard of the foreground window now, with the installed layouts. `None` when there
/// is no foreground window to ask.
#[cfg(windows)]
fn read() -> Option<HostKeyboard> {
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    // Declared here: the `windows` crate puts these behind a feature this app does not need
    // otherwise. user32 is linked anyway.
    #[link(name = "user32")]
    extern "system" {
        fn GetKeyboardLayout(thread: u32) -> isize;
        fn GetKeyboardLayoutList(count: i32, list: *mut isize) -> i32;
    }

    let hkl = unsafe {
        let window = GetForegroundWindow();
        if window.0 == 0 {
            return None;
        }
        let thread = GetWindowThreadProcessId(window, None);
        if thread == 0 {
            return None;
        }
        GetKeyboardLayout(thread) as usize as u32
    };
    if hkl == 0 {
        return None;
    }
    let installed: Vec<String> = unsafe {
        let count = GetKeyboardLayoutList(0, std::ptr::null_mut());
        let mut list = vec![0isize; count.clamp(0, 64) as usize];
        let filled = if list.is_empty() { 0 } else { GetKeyboardLayoutList(list.len() as i32, list.as_mut_ptr()) };
        list.truncate(filled.clamp(0, list.len() as i32) as usize);
        let mut klids: Vec<String> = Vec::new();
        for handle in list {
            let klid = klid_from_hkl(handle as usize as u32, registry::layout_klid);
            if !klids.contains(&klid) {
                klids.push(klid);
            }
        }
        klids.truncate(MAX_HOST_LAYOUTS);
        klids
    };
    Some(HostKeyboard {
        klid: klid_from_hkl(hkl, registry::layout_klid),
        os: HOST_OS_WINDOWS,
        language: language_tag((hkl & 0xFFFF) as u16, registry::rfc1766_tag),
        installed,
    })
}

#[cfg(not(windows))]
fn read() -> Option<HostKeyboard> {
    Some(HostKeyboard { os: host_os(), ..HostKeyboard::default() })
}

#[cfg(windows)]
mod registry {
    use std::collections::HashMap;
    use std::sync::OnceLock;

    use windows::core::{w, PCWSTR, PWSTR};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CLASSES_ROOT, HKEY_LOCAL_MACHINE,
        KEY_READ, RRF_RT_REG_SZ,
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// A REG_SZ value, or `None`.
    unsafe fn string_value(root: HKEY, subkey: &[u16], value: &[u16]) -> Option<String> {
        let mut buffer = [0u16; 128];
        let mut size = (buffer.len() * 2) as u32;
        RegGetValueW(
            root,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
        .ok()
        .ok()?;
        let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
        Some(String::from_utf16_lossy(&buffer[..len]))
    }

    /// Layout id -> KLID, from every installed layout's `Layout Id` value. Read once.
    fn layout_ids() -> &'static HashMap<u16, String> {
        static IDS: OnceLock<HashMap<u16, String>> = OnceLock::new();
        IDS.get_or_init(|| {
            let mut ids = HashMap::new();
            unsafe {
                let mut key = HKEY::default();
                let path = w!(r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts");
                if RegOpenKeyExW(HKEY_LOCAL_MACHINE, path, 0, KEY_READ, &mut key).is_err() {
                    return ids;
                }
                let base = r"SYSTEM\CurrentControlSet\Control\Keyboard Layouts\";
                let mut index = 0;
                loop {
                    let mut name = [0u16; 64];
                    let mut len = name.len() as u32;
                    if RegEnumKeyExW(key, index, PWSTR(name.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None)
                        .is_err()
                    {
                        break;
                    }
                    index += 1;
                    let klid = String::from_utf16_lossy(&name[..len as usize]);
                    if let Some(id) = string_value(HKEY_LOCAL_MACHINE, &wide(&format!("{base}{klid}")), &wide("Layout Id"))
                        .and_then(|id| u16::from_str_radix(id.trim(), 16).ok())
                    {
                        ids.insert(id & 0x0FFF, klid);
                    }
                }
                let _ = RegCloseKey(key);
            }
            ids
        })
    }

    pub fn layout_klid(id: u16) -> Option<String> {
        layout_ids().get(&id).cloned()
    }

    /// `pt-pt;Portuguese (Portugal)` for 0x0816, from `HKCR\MIME\Database\Rfc1766`.
    pub fn rfc1766_tag(langid: u16) -> Option<String> {
        unsafe {
            string_value(HKEY_CLASSES_ROOT, &wide(r"MIME\Database\Rfc1766"), &wide(&format!("{langid:04X}")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layouts(id: u16) -> Option<String> {
        match id {
            1 => Some("00020409".to_string()), // US-International
            2 => Some("00010409".to_string()), // US Dvorak
            _ => None,
        }
    }

    #[test]
    fn a_layout_handle_gives_its_windows_layout_id() {
        assert_eq!(klid_from_hkl(0x0409_0409, layouts), "00000409");
        assert_eq!(klid_from_hkl(0x0816_0816, layouts), "00000816");
        // A German layout used with the English (US) language.
        assert_eq!(klid_from_hkl(0x0407_0409, layouts), "00000407");
        // Layout ids name a variant through the registry.
        assert_eq!(klid_from_hkl(0xF001_0409, layouts), "00020409");
        assert_eq!(klid_from_hkl(0xF002_0409, layouts), "00010409");
        // An unknown layout id falls back to the language's own layout.
        assert_eq!(klid_from_hkl(0xF0FF_040C, layouts), "0000040C");
        // A legacy input method is named by the whole handle.
        assert_eq!(klid_from_hkl(0xE001_0411, layouts), "E0010411");
        assert_eq!(klid_from_hkl(0x0000_0412, layouts), "00000412");
    }

    #[test]
    fn language_ids_become_bcp47_tags() {
        let none = |_: u16| None;
        assert_eq!(language_tag(0x0816, none), "pt-PT");
        assert_eq!(language_tag(0x0416, none), "pt-BR");
        assert_eq!(language_tag(0x7777, none), "");
        // The system's table wins and is put into the usual case.
        assert_eq!(language_tag(0x0816, |_| Some("pt-pt;Portuguese (Portugal)".into())), "pt-PT");
        assert_eq!(normalize_tag("sr-latn-rs"), "sr-Latn-RS");
        assert_eq!(normalize_tag("EN_us"), "en-US");
        assert_eq!(normalize_tag(""), "");
    }

    #[test]
    fn the_os_is_reported() {
        assert_eq!(host_os(), if cfg!(windows) { HOST_OS_WINDOWS } else { host_os() });
        assert_eq!(current().os, host_os());
    }
}
