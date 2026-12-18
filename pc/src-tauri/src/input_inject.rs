//! Keyboard injection for input received from the client.
//!
//! The `Keyboard` packet carries an Android `KeyEvent` keycode. It is mapped to a Windows
//! virtual key here and injected with `SendInput`, as a scan code where one exists so that
//! games and global shortcuts see it the same way as a physical keyboard.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// Identifies where input comes from: one number per connected device. Keys, touch contacts
/// and the pen are tracked per source, so a device that disconnects takes only its own input
/// with it.
pub type InputSource = u32;
/// The source used by callers that do not distinguish devices.
pub const LOCAL_SOURCE: InputSource = 0;

/// Held keys and, for each, the sources holding it down.
static HELD_KEYS: OnceLock<Mutex<HashMap<i32, Vec<InputSource>>>> = OnceLock::new();
static INJECTION_ENABLED: AtomicBool = AtomicBool::new(true);
static INJECTED_COUNT: AtomicU64 = AtomicU64::new(0);
static LAST_ERROR: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn last_error_store() -> &'static Mutex<Option<String>> {
    LAST_ERROR.get_or_init(|| Mutex::new(None))
}

/// The most recent keyboard injection failure since the last `clear_last_error`, if any.
pub fn last_error() -> Option<String> {
    last_error_store().lock().ok().and_then(|error| error.clone())
}

/// Forgets the recorded failure. Called when a new connection starts.
pub fn clear_last_error() {
    if let Ok(mut error) = last_error_store().lock() {
        *error = None;
    }
}

fn record_error(error: &str) {
    if let Ok(mut last) = last_error_store().lock() {
        // Report each distinct failure once instead of once per key.
        if last.as_deref() != Some(error) {
            eprintln!("keyboard injection: {error}");
            *last = Some(error.to_string());
        }
    }
}

fn held_keys() -> &'static Mutex<HashMap<i32, Vec<InputSource>>> {
    HELD_KEYS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Maps an Android `KeyEvent` keycode to a Windows virtual-key code.
///
/// Returns `None` for keycodes with no PC keyboard equivalent.
pub fn android_keycode_to_vk(android_keycode: i32) -> Option<u16> {
    let code = android_keycode;
    let vk = match code {
        // KEYCODE_0..KEYCODE_9 -> '0'..'9'
        7..=16 => 0x30 + (code - 7),
        // KEYCODE_A..KEYCODE_Z -> 'A'..'Z'
        29..=54 => 0x41 + (code - 29),
        // KEYCODE_F1..KEYCODE_F12 -> VK_F1..VK_F12
        131..=142 => 0x70 + (code - 131),
        // KEYCODE_NUMPAD_0..KEYCODE_NUMPAD_9 -> VK_NUMPAD0..VK_NUMPAD9
        144..=153 => 0x60 + (code - 144),

        19 => 0x26,  // DPAD_UP -> VK_UP
        20 => 0x28,  // DPAD_DOWN -> VK_DOWN
        21 => 0x25,  // DPAD_LEFT -> VK_LEFT
        22 => 0x27,  // DPAD_RIGHT -> VK_RIGHT
        24 => 0xAF,  // VOLUME_UP -> VK_VOLUME_UP
        25 => 0xAE,  // VOLUME_DOWN -> VK_VOLUME_DOWN
        28 => 0x0C,  // CLEAR -> VK_CLEAR
        55 => 0xBC,  // COMMA -> VK_OEM_COMMA
        56 => 0xBE,  // PERIOD -> VK_OEM_PERIOD
        57 => 0xA4,  // ALT_LEFT -> VK_LMENU
        58 => 0xA5,  // ALT_RIGHT -> VK_RMENU
        59 => 0xA0,  // SHIFT_LEFT -> VK_LSHIFT
        60 => 0xA1,  // SHIFT_RIGHT -> VK_RSHIFT
        61 => 0x09,  // TAB -> VK_TAB
        62 => 0x20,  // SPACE -> VK_SPACE
        66 => 0x0D,  // ENTER -> VK_RETURN
        67 => 0x08,  // DEL (Backspace) -> VK_BACK
        68 => 0xC0,  // GRAVE -> VK_OEM_3
        69 => 0xBD,  // MINUS -> VK_OEM_MINUS
        70 => 0xBB,  // EQUALS -> VK_OEM_PLUS
        71 => 0xDB,  // LEFT_BRACKET -> VK_OEM_4
        72 => 0xDD,  // RIGHT_BRACKET -> VK_OEM_6
        73 => 0xDC,  // BACKSLASH -> VK_OEM_5
        74 => 0xBA,  // SEMICOLON -> VK_OEM_1
        75 => 0xDE,  // APOSTROPHE -> VK_OEM_7
        76 => 0xBF,  // SLASH -> VK_OEM_2
        82 => 0x5D,  // MENU -> VK_APPS
        85 => 0xB3,  // MEDIA_PLAY_PAUSE -> VK_MEDIA_PLAY_PAUSE
        86 => 0xB2,  // MEDIA_STOP -> VK_MEDIA_STOP
        87 => 0xB0,  // MEDIA_NEXT -> VK_MEDIA_NEXT_TRACK
        88 => 0xB1,  // MEDIA_PREVIOUS -> VK_MEDIA_PREV_TRACK
        92 => 0x21,  // PAGE_UP -> VK_PRIOR
        93 => 0x22,  // PAGE_DOWN -> VK_NEXT
        111 => 0x1B, // ESCAPE -> VK_ESCAPE
        112 => 0x2E, // FORWARD_DEL -> VK_DELETE
        113 => 0xA2, // CTRL_LEFT -> VK_LCONTROL
        114 => 0xA3, // CTRL_RIGHT -> VK_RCONTROL
        115 => 0x14, // CAPS_LOCK -> VK_CAPITAL
        116 => 0x91, // SCROLL_LOCK -> VK_SCROLL
        117 => 0x5B, // META_LEFT -> VK_LWIN
        118 => 0x5C, // META_RIGHT -> VK_RWIN
        120 => 0x2C, // SYSRQ -> VK_SNAPSHOT
        121 => 0x13, // BREAK -> VK_PAUSE
        122 => 0x24, // MOVE_HOME -> VK_HOME
        123 => 0x23, // MOVE_END -> VK_END
        124 => 0x2D, // INSERT -> VK_INSERT
        143 => 0x90, // NUM_LOCK -> VK_NUMLOCK
        154 => 0x6F, // NUMPAD_DIVIDE -> VK_DIVIDE
        155 => 0x6A, // NUMPAD_MULTIPLY -> VK_MULTIPLY
        156 => 0x6D, // NUMPAD_SUBTRACT -> VK_SUBTRACT
        157 => 0x6B, // NUMPAD_ADD -> VK_ADD
        158 => 0x6E, // NUMPAD_DOT -> VK_DECIMAL
        159 => 0x6C, // NUMPAD_COMMA -> VK_SEPARATOR
        160 => 0x0D, // NUMPAD_ENTER -> VK_RETURN (extended)
        164 => 0xAD, // VOLUME_MUTE -> VK_VOLUME_MUTE
        _ => return None,
    };
    Some(vk as u16)
}

/// Whether the key is an "extended" key on a PC keyboard (E0-prefixed scan code).
///
/// Keyed on the Android keycode rather than the virtual key because numpad Enter shares
/// `VK_RETURN` with the main Enter key and differs only by this flag.
pub fn is_extended_key(android_keycode: i32) -> bool {
    matches!(
        android_keycode,
        19..=22          // arrows
        | 58             // ALT_RIGHT
        | 82             // MENU (Apps)
        | 92 | 93        // PAGE_UP / PAGE_DOWN
        | 112            // FORWARD_DEL
        | 114            // CTRL_RIGHT
        | 117 | 118      // META_LEFT / META_RIGHT
        | 120            // SYSRQ (PrintScreen)
        | 122 | 123      // MOVE_HOME / MOVE_END
        | 124            // INSERT
        | 154            // NUMPAD_DIVIDE
        | 160 // NUMPAD_ENTER
    )
}

/// Keys that are injected by virtual key instead of by scan code.
///
/// - Media and volume keys have no usable set-1 scan code.
/// - Pause is a three-byte E1 sequence that `SendInput` cannot express as one scan code.
/// - Numpad digits and decimal share scan codes with the navigation keys, so as scan codes
///   they would depend on the host's Num Lock state.
fn prefers_vk_injection(vk: u16) -> bool {
    matches!(vk, 0xA6..=0xB7 | 0x13 | 0x60..=0x69 | 0x6C | 0x6E)
}

/// Scan codes that `MapVirtualKeyW` does not report the way a keyboard sends them.
fn scan_code_override(vk: u16) -> Option<u16> {
    match vk {
        // MapVirtualKeyW gives 0x54 (Alt+SysRq); a plain PrintScreen is E0 37.
        0x2C => Some(0x37),
        _ => None,
    }
}

/// When disabled, nothing is sent and nothing is tracked (dry run). This covers keyboard
/// injection here and touch and pen injection in `pointer_inject`.
pub fn set_injection_enabled(enabled: bool) {
    INJECTION_ENABLED.store(enabled, Ordering::SeqCst);
    if !enabled {
        release_all();
        crate::pointer_inject::release_all();
    }
}

pub fn injection_enabled() -> bool {
    INJECTION_ENABLED.load(Ordering::SeqCst)
}

/// Number of key events injected since the process started.
pub fn injected_count() -> u64 {
    INJECTED_COUNT.load(Ordering::Relaxed)
}

/// Whether any source currently holds this key down (as far as we injected it).
pub fn is_held(android_keycode: i32) -> bool {
    held_keys()
        .lock()
        .map(|held| held.contains_key(&android_keycode))
        .unwrap_or(false)
}

/// Whether `source` currently holds this key down.
pub fn is_held_by(source: InputSource, android_keycode: i32) -> bool {
    held_keys()
        .lock()
        .map(|held| {
            held.get(&android_keycode)
                .is_some_and(|holders| holders.contains(&source))
        })
        .unwrap_or(false)
}

/// How many keys `source` currently holds down.
pub fn held_count_of(source: InputSource) -> usize {
    held_keys()
        .lock()
        .map(|held| held.values().filter(|holders| holders.contains(&source)).count())
        .unwrap_or(0)
}

/// What a key event from one source means for the merged keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyEffect {
    /// Send the event to the system.
    Send,
    /// Another source still holds the key, so the release is only noted.
    Absorb,
}

/// Decides what to do with a key event, given who holds the key. Pure, for testing.
fn key_effect(holders: Option<&Vec<InputSource>>, source: InputSource, down: bool) -> KeyEffect {
    if down {
        return KeyEffect::Send;
    }
    match holders {
        Some(holders) if holders.iter().any(|holder| *holder != source) => KeyEffect::Absorb,
        _ => KeyEffect::Send,
    }
}

fn note_key(held: &mut HashMap<i32, Vec<InputSource>>, source: InputSource, key: i32, down: bool) {
    if down {
        let holders = held.entry(key).or_default();
        if !holders.contains(&source) {
            holders.push(source);
        }
    } else if let Some(holders) = held.get_mut(&key) {
        holders.retain(|holder| *holder != source);
        if holders.is_empty() {
            held.remove(&key);
        }
    }
}

/// Injects a key press or release for an Android keycode.
///
/// Unknown keycodes are ignored and return `Ok`.
pub fn inject_key(android_keycode: i32, down: bool) -> Result<(), String> {
    inject_key_from(LOCAL_SOURCE, android_keycode, down)
}

/// Injects a key press or release that came from `source`.
///
/// Keys from every source go to the one system keyboard. A key two sources hold is released
/// when the last of them lets go.
pub fn inject_key_from(
    source: InputSource,
    android_keycode: i32,
    down: bool,
) -> Result<(), String> {
    let Some(vk) = android_keycode_to_vk(android_keycode) else {
        return Ok(());
    };
    if !injection_enabled() {
        return Ok(());
    }

    // Hold the lock across the send so a concurrent release cannot miss this key.
    let mut held = held_keys().lock().map_err(|_| "Lock poisoned".to_string())?;
    if key_effect(held.get(&android_keycode), source, down) == KeyEffect::Send {
        if let Err(error) = send_key(vk, is_extended_key(android_keycode), down) {
            record_error(&error);
            return Err(error);
        }
        INJECTED_COUNT.fetch_add(1, Ordering::Relaxed);
    }
    note_key(&mut held, source, android_keycode, down);
    Ok(())
}

/// Releases the keys `source` still holds down, unless another source holds them too.
/// Returns how many key-ups were sent.
///
/// Called when a device disconnects or loses its keyboard permission, so its modifiers cannot
/// stay stuck while the other devices keep typing.
pub fn release_source(source: InputSource) -> usize {
    let Ok(mut held) = held_keys().lock() else {
        return 0;
    };
    let keys: Vec<i32> = held
        .iter()
        .filter(|(_, holders)| holders.contains(&source))
        .map(|(key, _)| *key)
        .collect();
    let mut released = 0;
    for android_keycode in keys {
        let effect = key_effect(held.get(&android_keycode), source, false);
        note_key(&mut held, source, android_keycode, false);
        if effect == KeyEffect::Send {
            if let Some(vk) = android_keycode_to_vk(android_keycode) {
                if send_key(vk, is_extended_key(android_keycode), false).is_ok() {
                    released += 1;
                }
            }
        }
    }
    released
}

/// Releases every key any source still holds down. Returns how many were released.
///
/// Called when the connection ends so a dropped link cannot leave modifiers stuck.
pub fn release_all() -> usize {
    let Ok(mut held) = held_keys().lock() else {
        return 0;
    };
    let mut released = 0;
    for (android_keycode, _) in held.drain() {
        if let Some(vk) = android_keycode_to_vk(android_keycode) {
            if send_key(vk, is_extended_key(android_keycode), false).is_ok() {
                released += 1;
            }
        }
    }
    released
}

#[cfg(windows)]
fn send_key(vk: u16, extended: bool, down: bool) -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
        KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
        MAPVK_VK_TO_VSC, VIRTUAL_KEY,
    };

    let scan = scan_code_override(vk)
        .unwrap_or_else(|| (unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } & 0xFF) as u16);
    let by_scan_code = scan != 0 && !prefers_vk_injection(vk);

    let mut flags = KEYBD_EVENT_FLAGS(0);
    if by_scan_code {
        flags |= KEYEVENTF_SCANCODE;
    }
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }

    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(if by_scan_code { 0 } else { vk }),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };

    let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    if sent == 1 {
        Ok(())
    } else {
        Err(format!(
            "SendInput was blocked for vk 0x{vk:02X} (an elevated or secure-desktop window may have focus)"
        ))
    }
}

#[cfg(not(windows))]
fn send_key(_vk: u16, _extended: bool, _down: bool) -> Result<(), String> {
    Err("Keyboard injection is only supported on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_letters() {
        assert_eq!(android_keycode_to_vk(29), Some(0x41)); // A
        assert_eq!(android_keycode_to_vk(41), Some(0x4D)); // M
        assert_eq!(android_keycode_to_vk(54), Some(0x5A)); // Z
        for code in 29..=54 {
            let vk = android_keycode_to_vk(code).expect("letter");
            assert_eq!(vk, b'A' as u16 + (code - 29) as u16);
        }
    }

    #[test]
    fn maps_digits() {
        assert_eq!(android_keycode_to_vk(7), Some(0x30)); // 0
        assert_eq!(android_keycode_to_vk(8), Some(0x31)); // 1
        assert_eq!(android_keycode_to_vk(16), Some(0x39)); // 9
    }

    #[test]
    fn maps_modifiers() {
        assert_eq!(android_keycode_to_vk(59), Some(0xA0)); // LSHIFT
        assert_eq!(android_keycode_to_vk(60), Some(0xA1)); // RSHIFT
        assert_eq!(android_keycode_to_vk(113), Some(0xA2)); // LCONTROL
        assert_eq!(android_keycode_to_vk(114), Some(0xA3)); // RCONTROL
        assert_eq!(android_keycode_to_vk(57), Some(0xA4)); // LMENU
        assert_eq!(android_keycode_to_vk(58), Some(0xA5)); // RMENU
        assert_eq!(android_keycode_to_vk(117), Some(0x5B)); // LWIN
        assert_eq!(android_keycode_to_vk(118), Some(0x5C)); // RWIN
    }

    #[test]
    fn maps_function_keys() {
        assert_eq!(android_keycode_to_vk(131), Some(0x70)); // F1
        assert_eq!(android_keycode_to_vk(134), Some(0x73)); // F4
        assert_eq!(android_keycode_to_vk(142), Some(0x7B)); // F12
    }

    #[test]
    fn maps_arrows_and_navigation() {
        assert_eq!(android_keycode_to_vk(19), Some(0x26)); // UP
        assert_eq!(android_keycode_to_vk(20), Some(0x28)); // DOWN
        assert_eq!(android_keycode_to_vk(21), Some(0x25)); // LEFT
        assert_eq!(android_keycode_to_vk(22), Some(0x27)); // RIGHT
        assert_eq!(android_keycode_to_vk(122), Some(0x24)); // HOME
        assert_eq!(android_keycode_to_vk(123), Some(0x23)); // END
        assert_eq!(android_keycode_to_vk(92), Some(0x21)); // PAGE UP
        assert_eq!(android_keycode_to_vk(93), Some(0x22)); // PAGE DOWN
        assert_eq!(android_keycode_to_vk(124), Some(0x2D)); // INSERT
        assert_eq!(android_keycode_to_vk(112), Some(0x2E)); // DELETE
    }

    #[test]
    fn maps_editing_and_system_keys() {
        assert_eq!(android_keycode_to_vk(66), Some(0x0D)); // ENTER
        assert_eq!(android_keycode_to_vk(67), Some(0x08)); // BACKSPACE
        assert_eq!(android_keycode_to_vk(61), Some(0x09)); // TAB
        assert_eq!(android_keycode_to_vk(62), Some(0x20)); // SPACE
        assert_eq!(android_keycode_to_vk(111), Some(0x1B)); // ESCAPE
        assert_eq!(android_keycode_to_vk(115), Some(0x14)); // CAPS LOCK
        assert_eq!(android_keycode_to_vk(116), Some(0x91)); // SCROLL LOCK
        assert_eq!(android_keycode_to_vk(120), Some(0x2C)); // PRINT SCREEN
        assert_eq!(android_keycode_to_vk(121), Some(0x13)); // PAUSE
        assert_eq!(android_keycode_to_vk(82), Some(0x5D)); // APPS
    }

    #[test]
    fn maps_punctuation() {
        let expected = [
            (55, 0xBC),
            (56, 0xBE),
            (68, 0xC0),
            (69, 0xBD),
            (70, 0xBB),
            (71, 0xDB),
            (72, 0xDD),
            (73, 0xDC),
            (74, 0xBA),
            (75, 0xDE),
            (76, 0xBF),
        ];
        for (code, vk) in expected {
            assert_eq!(android_keycode_to_vk(code), Some(vk), "keycode {code}");
        }
    }

    #[test]
    fn maps_numpad() {
        assert_eq!(android_keycode_to_vk(143), Some(0x90)); // NUM LOCK
        assert_eq!(android_keycode_to_vk(144), Some(0x60)); // NUMPAD 0
        assert_eq!(android_keycode_to_vk(153), Some(0x69)); // NUMPAD 9
        assert_eq!(android_keycode_to_vk(154), Some(0x6F)); // DIVIDE
        assert_eq!(android_keycode_to_vk(155), Some(0x6A)); // MULTIPLY
        assert_eq!(android_keycode_to_vk(156), Some(0x6D)); // SUBTRACT
        assert_eq!(android_keycode_to_vk(157), Some(0x6B)); // ADD
        assert_eq!(android_keycode_to_vk(158), Some(0x6E)); // DECIMAL
        assert_eq!(android_keycode_to_vk(160), Some(0x0D)); // NUMPAD ENTER
    }

    #[test]
    fn maps_media_keys() {
        assert_eq!(android_keycode_to_vk(24), Some(0xAF)); // VOLUME UP
        assert_eq!(android_keycode_to_vk(25), Some(0xAE)); // VOLUME DOWN
        assert_eq!(android_keycode_to_vk(164), Some(0xAD)); // VOLUME MUTE
        assert_eq!(android_keycode_to_vk(85), Some(0xB3)); // PLAY/PAUSE
        assert_eq!(android_keycode_to_vk(86), Some(0xB2)); // STOP
        assert_eq!(android_keycode_to_vk(87), Some(0xB0)); // NEXT
        assert_eq!(android_keycode_to_vk(88), Some(0xB1)); // PREVIOUS
    }

    #[test]
    fn unknown_codes_are_unmapped() {
        for code in [-1, 0, 3, 4, 26, 77, 81, 96, 119, 161, 162, 163, 165, 1000, i32::MIN, i32::MAX] {
            assert_eq!(android_keycode_to_vk(code), None, "keycode {code}");
        }
    }

    #[test]
    fn every_mapping_is_a_valid_virtual_key() {
        for code in -10..400 {
            if let Some(vk) = android_keycode_to_vk(code) {
                assert!((0x08..=0xFE).contains(&vk), "keycode {code} -> {vk:#x}");
            }
        }
    }

    #[test]
    fn flags_extended_keys() {
        for code in [19, 20, 21, 22, 58, 82, 92, 93, 112, 114, 117, 118, 120, 122, 123, 124, 154, 160] {
            assert!(is_extended_key(code), "keycode {code}");
            assert!(android_keycode_to_vk(code).is_some(), "keycode {code}");
        }
        // Main Enter, left modifiers, right Shift and numpad digits are not extended.
        for code in [66, 57, 59, 60, 113, 29, 7, 144, 155, 156, 157, 0, -1] {
            assert!(!is_extended_key(code), "keycode {code}");
        }
    }

    #[test]
    fn media_pause_and_numpad_digits_use_virtual_keys() {
        for code in [24, 25, 164, 85, 86, 87, 88, 121, 144, 153, 158] {
            let vk = android_keycode_to_vk(code).expect("mapped");
            assert!(prefers_vk_injection(vk), "keycode {code}");
        }
        for code in [29, 7, 66, 59, 113, 19, 131, 154, 160] {
            let vk = android_keycode_to_vk(code).expect("mapped");
            assert!(!prefers_vk_injection(vk), "keycode {code}");
        }
    }

    #[test]
    fn a_key_two_devices_hold_is_released_by_the_last_one() {
        let mut held: HashMap<i32, Vec<InputSource>> = HashMap::new();
        const SHIFT: i32 = 59;
        // Device 1 presses, device 2 presses the same key.
        assert_eq!(key_effect(held.get(&SHIFT), 1, true), KeyEffect::Send);
        note_key(&mut held, 1, SHIFT, true);
        assert_eq!(key_effect(held.get(&SHIFT), 2, true), KeyEffect::Send);
        note_key(&mut held, 2, SHIFT, true);
        // Device 1 lets go: the key stays down for device 2.
        assert_eq!(key_effect(held.get(&SHIFT), 1, false), KeyEffect::Absorb);
        note_key(&mut held, 1, SHIFT, false);
        assert_eq!(held.get(&SHIFT), Some(&vec![2]));
        // Device 2 lets go: now it is released.
        assert_eq!(key_effect(held.get(&SHIFT), 2, false), KeyEffect::Send);
        note_key(&mut held, 2, SHIFT, false);
        assert!(held.is_empty());
    }

    #[test]
    fn a_release_from_a_device_that_does_not_hold_the_key_leaves_it_down() {
        let mut held: HashMap<i32, Vec<InputSource>> = HashMap::new();
        note_key(&mut held, 1, 29, true);
        assert_eq!(key_effect(held.get(&29), 2, false), KeyEffect::Absorb);
        note_key(&mut held, 2, 29, false);
        assert_eq!(held.get(&29), Some(&vec![1]));
        // A key nobody holds is passed through, as before.
        assert_eq!(key_effect(held.get(&30), 2, false), KeyEffect::Send);
    }

    #[test]
    fn repeated_presses_from_one_device_are_held_once() {
        let mut held: HashMap<i32, Vec<InputSource>> = HashMap::new();
        note_key(&mut held, 1, 29, true);
        note_key(&mut held, 1, 29, true);
        assert_eq!(held.get(&29), Some(&vec![1]));
        note_key(&mut held, 1, 29, false);
        assert!(held.is_empty());
    }

    #[test]
    fn unknown_keycode_is_ignored_without_injecting() {
        assert!(inject_key(-1, true).is_ok());
        assert!(inject_key(9999, true).is_ok());
        assert!(!is_held(-1));
        assert!(!is_held(9999));
    }
}
