//! Keyboard injection for input received from the client.
//!
//! The `Keyboard` packet carries an Android `KeyEvent` keycode, which names a key *position*
//! (spec.md §7.5 `Keyboard`). Each keycode has a fixed set-1 scan code here and is injected
//! with `SendInput` as that scan code, so the layout active in the foreground window decides
//! the character, exactly as with a physical keyboard. Keys without a usable scan code (media
//! keys, Pause, the number pad digits, the Korean IME keys) are injected by virtual key.
//!
//! What is held is tracked per source (one per connected device). A key is released with the
//! very stroke it was pressed with, also when it is released by the host itself: when its
//! device disconnects, its keyboard permission goes off, the session stops, the app exits, or
//! the watchdog finds it held for longer than `InputSettings::key_release_after_ms` without
//! a repeat or a keep-alive from the device.
//!
//! Key repeat comes from the device only: its on-screen keyboard sends the key's down again
//! at the repeat rate, and Android does the same for a hardware keyboard attached to it. The
//! host never repeats on its own (`SendInput` does not auto-repeat an injected key); each
//! repeated down is passed on as a typematic repeat.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Identifies where input comes from: one number per connected device. Keys, touch contacts
/// and the pen are tracked per source, so a device that disconnects takes only its own input
/// with it.
pub type InputSource = u32;
/// The source used by callers that do not distinguish devices.
pub const LOCAL_SOURCE: InputSource = 0;

static HELD_KEYS: OnceLock<Mutex<HeldKeys>> = OnceLock::new();
static INJECTION_ENABLED: AtomicBool = AtomicBool::new(true);
static INJECTED_COUNT: AtomicU64 = AtomicU64::new(0);
static LAST_ERROR: OnceLock<Mutex<Option<String>>> = OnceLock::new();
/// Sources that are devices, with their registry id. Only their keys are watched.
static DEVICE_SOURCES: OnceLock<Mutex<HashMap<InputSource, String>>> = OnceLock::new();
static WATCHDOG: OnceLock<()> = OnceLock::new();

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

fn held_keys() -> &'static Mutex<HeldKeys> {
    HELD_KEYS.get_or_init(|| Mutex::new(HeldKeys::default()))
}

fn device_sources() -> &'static Mutex<HashMap<InputSource, String>> {
    DEVICE_SOURCES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Names `source` as the device `device_id`, so its keys are watched and the events about
/// them name the device. `None` forgets it.
pub fn set_source_device(source: InputSource, device_id: Option<&str>) {
    let mut sources = device_sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match device_id {
        Some(id) => {
            sources.insert(source, id.to_string());
        }
        None => {
            sources.remove(&source);
        }
    }
}

fn device_of(source: InputSource) -> Option<String> {
    device_sources().lock().ok().and_then(|sources| sources.get(&source).cloned())
}

/// Maps an Android `KeyEvent` keycode to a Windows virtual-key code.
///
/// Returns `None` for keycodes with no PC keyboard equivalent. The virtual key is what is
/// injected for the keys in `injects_by_virtual_key`; for every other key it is only a name,
/// the scan code of `key_stroke` is what goes out.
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
        // Keys a US board does not have (ISO, ABNT, JIS, Korean).
        212 => 0x19, // EISU, sent for the Korean Hanja key -> VK_HANJA
        213 => 0x1D, // MUHENKAN -> VK_NONCONVERT
        214 => 0x1C, // HENKAN -> VK_CONVERT
        215 => 0xF2, // KATAKANA_HIRAGANA -> VK_DBE_HIRAGANA
        216 => 0xDC, // YEN -> VK_OEM_5 on a Japanese layout
        217 => 0xC1, // RO -> VK_ABNT_C1 (VK_OEM_102 on a Japanese layout)
        218 => 0x15, // KANA, sent for the Korean Han/Eng key -> VK_HANGUL
        // The ISO key between the left Shift and Z, sent as 0x1000 | its scan code.
        0x1056 => 0xE2, // VK_OEM_102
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

/// The set-1 make code (without its E0 prefix) of the key at the position an Android keycode
/// names on a US board; see `is_extended_key` for the prefix. Fixed, whatever layout the PC
/// uses: the layout turns the position into a character.
pub fn fixed_scan_code(android_keycode: i32) -> Option<u16> {
    const LETTERS: [u16; 26] = [
        0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, // A..M
        0x31, 0x18, 0x19, 0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C, // N..Z
    ];
    const NUMPAD: [u16; 10] = [0x52, 0x4F, 0x50, 0x51, 0x4B, 0x4C, 0x4D, 0x47, 0x48, 0x49];
    let code = android_keycode;
    let scan = match code {
        7 => 0x0B,                                    // 0
        8..=16 => 0x02 + (code - 8) as u16,           // 1..9
        29..=54 => LETTERS[(code - 29) as usize],     // A..Z
        131..=140 => 0x3B + (code - 131) as u16,      // F1..F10
        141 => 0x57,                                  // F11
        142 => 0x58,                                  // F12
        144..=153 => NUMPAD[(code - 144) as usize],   // number pad digits
        19 => 0x48,
        20 => 0x50,
        21 => 0x4B,
        22 => 0x4D,
        24 => 0x30,
        25 => 0x2E,
        28 => 0x4C,
        55 => 0x33,
        56 => 0x34,
        57 => 0x38,
        58 => 0x38,
        59 => 0x2A,
        60 => 0x36,
        61 => 0x0F,
        62 => 0x39,
        66 => 0x1C,
        67 => 0x0E,
        68 => 0x29,
        69 => 0x0C,
        70 => 0x0D,
        71 => 0x1A,
        72 => 0x1B,
        73 => 0x2B,
        74 => 0x27,
        75 => 0x28,
        76 => 0x35,
        82 => 0x5D,
        85 => 0x22,
        86 => 0x24,
        87 => 0x19,
        88 => 0x10,
        92 => 0x49,
        93 => 0x51,
        111 => 0x01,
        112 => 0x53,
        113 => 0x1D,
        114 => 0x1D,
        115 => 0x3A,
        116 => 0x46,
        117 => 0x5B,
        118 => 0x5C,
        120 => 0x37,
        121 => 0x45,
        122 => 0x47,
        123 => 0x4F,
        124 => 0x52,
        143 => 0x45,
        154 => 0x35,
        155 => 0x37,
        156 => 0x4A,
        157 => 0x4E,
        158 => 0x53,
        159 => 0x7E,
        160 => 0x1C,
        164 => 0x20,
        212 => 0x71,
        213 => 0x7B,
        214 => 0x79,
        215 => 0x70,
        216 => 0x7D,
        217 => 0x73,
        218 => 0x72,
        0x1001..=0x10FF => (code & 0xFF) as u16,
        _ => return None,
    };
    Some(scan)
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

/// Keycodes injected by virtual key besides those of `prefers_vk_injection`: Clear and Num
/// Lock (their scan codes are also number pad 5 and Pause), and the Korean Han/Eng and Hanja
/// keys, whose make codes differ between boards.
fn injects_by_virtual_key(android_keycode: i32) -> bool {
    matches!(android_keycode, 28 | 143 | 212 | 218)
}

/// How one key goes to `SendInput`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyStroke {
    /// The virtual key; sent only when `by_scan` is false.
    pub vk: u16,
    /// The set-1 make code, without the E0 prefix; 0 when the key has none.
    pub scan: u16,
    /// The E0 prefix (`KEYEVENTF_EXTENDEDKEY`).
    pub extended: bool,
    /// Sent as a scan code (`KEYEVENTF_SCANCODE`), so the active layout decides the character.
    pub by_scan: bool,
}

/// The stroke for an Android keycode; `None` for keycodes the host does not inject.
pub fn key_stroke(android_keycode: i32) -> Option<KeyStroke> {
    let vk = android_keycode_to_vk(android_keycode).unwrap_or(0);
    let scan = fixed_scan_code(android_keycode).unwrap_or(0);
    if vk == 0 && scan == 0 {
        return None;
    }
    let by_vk = vk != 0 && (prefers_vk_injection(vk) || injects_by_virtual_key(android_keycode));
    Some(KeyStroke {
        vk,
        scan,
        extended: is_extended_key(android_keycode),
        by_scan: scan != 0 && !by_vk,
    })
}

/// A short English name for a keycode, for the event log and Diagnostics.
pub fn key_name(android_keycode: i32) -> String {
    let code = android_keycode;
    let fixed = match code {
        7..=16 => return ((b'0' + (code - 7) as u8) as char).to_string(),
        29..=54 => return ((b'A' + (code - 29) as u8) as char).to_string(),
        131..=142 => return format!("F{}", code - 130),
        144..=153 => return format!("Numpad {}", code - 144),
        19 => "Up",
        20 => "Down",
        21 => "Left",
        22 => "Right",
        57 => "Left Alt",
        58 => "Right Alt (AltGr)",
        59 => "Left Shift",
        60 => "Right Shift",
        61 => "Tab",
        62 => "Space",
        66 => "Enter",
        67 => "Backspace",
        111 => "Esc",
        112 => "Delete",
        113 => "Left Ctrl",
        114 => "Right Ctrl",
        115 => "Caps Lock",
        117 => "Left Windows",
        118 => "Right Windows",
        122 => "Home",
        123 => "End",
        124 => "Insert",
        92 => "Page Up",
        93 => "Page Down",
        0x1056 => "ISO key left of Z",
        _ => return format!("key code {code}"),
    };
    fixed.to_string()
}

/// When disabled, nothing is sent and nothing is tracked (dry run). This covers keyboard
/// injection here and touch and pen injection in `pointer_inject`.
pub fn set_injection_enabled(enabled: bool) {
    INJECTION_ENABLED.store(enabled, Ordering::SeqCst);
    if !enabled {
        release_all_because("input injection was switched off");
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
    held_keys().lock().map(|held| held.is_held(android_keycode)).unwrap_or(false)
}

/// Whether `source` currently holds this key down.
pub fn is_held_by(source: InputSource, android_keycode: i32) -> bool {
    held_keys().lock().map(|held| held.holds(source, android_keycode)).unwrap_or(false)
}

/// How many keys `source` currently holds down.
pub fn held_count_of(source: InputSource) -> usize {
    held_keys().lock().map(|held| held.keys_of(source).len()).unwrap_or(0)
}

/// The names of the keys `source` holds down, for Diagnostics.
pub fn held_key_names_of(source: InputSource) -> Vec<String> {
    held_keys()
        .lock()
        .map(|held| held.keys_of(source).into_iter().map(key_name).collect())
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------------
// Who holds what
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct Holder {
    source: InputSource,
    /// The last down, repeat or keep-alive of this source for the key.
    seen: Instant,
}

#[derive(Debug, Clone)]
struct HeldKey {
    /// What the key went down with; every release uses it.
    stroke: KeyStroke,
    holders: Vec<Holder>,
}

/// What to do with a key-up from one source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyUp {
    /// The source was the last holder: send the release with this stroke.
    Send(KeyStroke),
    /// Another source still holds the key: only note that this one let go.
    Absorb,
    /// The source does not hold the key: a duplicate or stray release, ignored.
    Ignore,
}

/// The keys held down on the host and, for each, the sources holding it. Pure: no input is
/// sent from here.
#[derive(Debug, Default)]
pub(crate) struct HeldKeys {
    keys: HashMap<i32, HeldKey>,
}

impl HeldKeys {
    /// The stroke to press `key` with: the one it is already held with, else `fresh`.
    pub(crate) fn stroke_for(&self, key: i32, fresh: KeyStroke) -> KeyStroke {
        self.keys.get(&key).map_or(fresh, |held| held.stroke)
    }

    /// `source` pressed `key` (first press or a repeat).
    pub(crate) fn note_down(&mut self, source: InputSource, key: i32, stroke: KeyStroke, now: Instant) {
        let held = self.keys.entry(key).or_insert(HeldKey { stroke, holders: Vec::new() });
        match held.holders.iter_mut().find(|holder| holder.source == source) {
            Some(holder) => holder.seen = now,
            None => held.holders.push(Holder { source, seen: now }),
        }
    }

    pub(crate) fn up_effect(&self, source: InputSource, key: i32) -> KeyUp {
        match self.keys.get(&key) {
            Some(held) if held.holders.iter().any(|holder| holder.source == source) => {
                if held.holders.iter().any(|holder| holder.source != source) {
                    KeyUp::Absorb
                } else {
                    KeyUp::Send(held.stroke)
                }
            }
            _ => KeyUp::Ignore,
        }
    }

    pub(crate) fn note_up(&mut self, source: InputSource, key: i32) {
        if let Some(held) = self.keys.get_mut(&key) {
            held.holders.retain(|holder| holder.source != source);
            if held.holders.is_empty() {
                self.keys.remove(&key);
            }
        }
    }

    /// A keep-alive: `source` still holds `key`. False (and nothing changes) when it does not.
    pub(crate) fn refresh(&mut self, source: InputSource, key: i32, now: Instant) -> bool {
        match self.keys.get_mut(&key).and_then(|held| held.holders.iter_mut().find(|h| h.source == source)) {
            Some(holder) => {
                holder.seen = now;
                true
            }
            None => false,
        }
    }

    pub(crate) fn holds(&self, source: InputSource, key: i32) -> bool {
        self.keys.get(&key).is_some_and(|held| held.holders.iter().any(|holder| holder.source == source))
    }

    pub(crate) fn is_held(&self, key: i32) -> bool {
        self.keys.contains_key(&key)
    }

    /// The keys `source` holds, in keycode order.
    pub(crate) fn keys_of(&self, source: InputSource) -> Vec<i32> {
        let mut keys: Vec<i32> = self
            .keys
            .iter()
            .filter(|(_, held)| held.holders.iter().any(|holder| holder.source == source))
            .map(|(key, _)| *key)
            .collect();
        keys.sort_unstable();
        keys
    }

    /// Every key and its holders, in keycode order.
    pub(crate) fn all(&self) -> Vec<(i32, Vec<InputSource>)> {
        let mut all: Vec<(i32, Vec<InputSource>)> = self
            .keys
            .iter()
            .map(|(key, held)| (*key, held.holders.iter().map(|holder| holder.source).collect()))
            .collect();
        all.sort_unstable_by_key(|(key, _)| *key);
        all
    }

    /// Holders of a watched source that have sent nothing for the key for `limit` or longer:
    /// `(source, key, held for)`.
    pub(crate) fn overdue(
        &self,
        now: Instant,
        limit: Duration,
        watched: impl Fn(InputSource) -> bool,
    ) -> Vec<(InputSource, i32, Duration)> {
        let mut out = Vec::new();
        for (key, held) in &self.keys {
            for holder in &held.holders {
                let quiet = now.saturating_duration_since(holder.seen);
                if quiet >= limit && watched(holder.source) {
                    out.push((holder.source, *key, quiet));
                }
            }
        }
        out.sort_unstable_by_key(|(source, key, _)| (*source, *key));
        out
    }
}

// ---------------------------------------------------------------------------------------------
// Injecting
// ---------------------------------------------------------------------------------------------

/// Injects a key press or release for an Android keycode.
///
/// Unknown keycodes are ignored and return `Ok`.
pub fn inject_key(android_keycode: i32, down: bool) -> Result<(), String> {
    inject_key_from(LOCAL_SOURCE, android_keycode, down)
}

/// Injects a key press or release that came from `source`.
///
/// Keys from every source go to the one system keyboard. A key two sources hold is released
/// when the last of them lets go. A release for a key `source` does not hold is ignored, so
/// a duplicate or late key-up cannot release another source's key or press anything.
pub fn inject_key_from(
    source: InputSource,
    android_keycode: i32,
    down: bool,
) -> Result<(), String> {
    let Some(fresh) = key_stroke(android_keycode) else {
        return Ok(());
    };
    if !injection_enabled() {
        return Ok(());
    }

    // Hold the lock across the send so a concurrent release cannot miss this key.
    let mut held = held_keys().lock().map_err(|_| "Lock poisoned".to_string())?;
    if down {
        let stroke = held.stroke_for(android_keycode, fresh);
        if let Err(error) = send_stroke(stroke, true) {
            record_error(&error);
            return Err(error);
        }
        INJECTED_COUNT.fetch_add(1, Ordering::Relaxed);
        held.note_down(source, android_keycode, stroke, Instant::now());
        drop(held);
        start_watchdog();
        return Ok(());
    }
    match held.up_effect(source, android_keycode) {
        KeyUp::Ignore => Ok(()),
        KeyUp::Absorb => {
            held.note_up(source, android_keycode);
            Ok(())
        }
        KeyUp::Send(stroke) => {
            if let Err(error) = send_stroke(stroke, false) {
                // Still held as far as we know: a later release (disconnect, watchdog) retries.
                record_error(&error);
                return Err(error);
            }
            INJECTED_COUNT.fetch_add(1, Ordering::Relaxed);
            held.note_up(source, android_keycode);
            Ok(())
        }
    }
}

/// A keep-alive from `source` for a key it holds (`Keyboard` with `down` = 2): nothing is
/// injected, the watchdog only learns the key is still meant to be down. Returns false when
/// the source does not hold the key; such a keep-alive is ignored and presses nothing.
pub fn refresh_key(source: InputSource, android_keycode: i32) -> bool {
    held_keys()
        .lock()
        .map(|mut held| held.refresh(source, android_keycode, Instant::now()))
        .unwrap_or(false)
}

/// Sends the releases planned for `keys` of `source`; returns the keys released.
fn release_keys(held: &mut HeldKeys, source: InputSource, keys: &[i32]) -> Vec<i32> {
    let mut released = Vec::new();
    for &key in keys {
        match held.up_effect(source, key) {
            KeyUp::Ignore => {}
            KeyUp::Absorb => held.note_up(source, key),
            KeyUp::Send(stroke) => {
                if send_stroke(stroke, false).is_ok() {
                    INJECTED_COUNT.fetch_add(1, Ordering::Relaxed);
                    held.note_up(source, key);
                    released.push(key);
                } else {
                    // Kept: the watchdog tries again.
                    record_error("A key could not be released; it is retried.");
                }
            }
        }
    }
    released
}

/// Logs keys the host let go of itself (`keys.stuck_released`).
fn log_released(source: InputSource, keys: &[i32], reason: &str) {
    if keys.is_empty() {
        return;
    }
    let names: Vec<String> = keys.iter().copied().map(key_name).collect();
    crate::event_log::warning(
        device_of(source).as_deref(),
        "keys.stuck_released",
        format!("Released {} on the PC: {reason}.", names.join(", ")),
    );
}

/// Releases the keys `source` still holds down, unless another source holds them too.
/// Returns how many key-ups were sent.
pub fn release_source(source: InputSource) -> usize {
    release_source_because(source, "the device let go of its input")
}

/// `release_source`, logging the keys released and why (`keys.stuck_released`).
///
/// Called when a device disconnects or loses its keyboard permission, so its modifiers cannot
/// stay stuck while the other devices keep typing.
pub fn release_source_because(source: InputSource, reason: &str) -> usize {
    let released = {
        let Ok(mut held) = held_keys().lock() else {
            return 0;
        };
        let keys = held.keys_of(source);
        release_keys(&mut held, source, &keys)
    };
    log_released(source, &released, reason);
    released.len()
}

/// Releases every key any source still holds down. Returns how many were released.
pub fn release_all() -> usize {
    release_all_because("the host let go of all input")
}

/// `release_all`, logging the keys released and why.
///
/// Called when the connection ends, the session stops or the app exits, so nothing is left
/// held on the PC.
pub fn release_all_because(reason: &str) -> usize {
    let mut by_source: HashMap<InputSource, Vec<i32>> = HashMap::new();
    let mut count = 0;
    if let Ok(mut held) = held_keys().lock() {
        for (key, holders) in held.all() {
            for source in holders {
                for released in release_keys(&mut held, source, &[key]) {
                    by_source.entry(source).or_default().push(released);
                    count += 1;
                }
            }
        }
    }
    for (source, keys) in by_source {
        log_released(source, &keys, reason);
    }
    count
}

/// Releases what the watched (device) sources have held for `limit` or longer without a
/// down, repeat or keep-alive. Returns how many were released.
fn release_overdue(limit: Duration) -> usize {
    let watched: HashMap<InputSource, String> =
        device_sources().lock().map(|sources| sources.clone()).unwrap_or_default();
    let mut released = Vec::new();
    if let Ok(mut held) = held_keys().lock() {
        for (source, key, quiet) in held.overdue(Instant::now(), limit, |source| watched.contains_key(&source)) {
            if !release_keys(&mut held, source, &[key]).is_empty() {
                released.push((source, key, quiet));
            }
        }
    }
    for (source, key, quiet) in &released {
        log_released(
            *source,
            &[*key],
            &format!(
                "held for {} s with no repeat or keep-alive from the device (the link may have dropped)",
                quiet.as_secs()
            ),
        );
    }
    released.len()
}

/// Starts the thread that releases keys a device left held (see `release_overdue`). Runs
/// once per process; the time comes from the host input settings, 0 switches it off.
fn start_watchdog() {
    WATCHDOG.get_or_init(|| {
        let _ = std::thread::Builder::new().name("key-watchdog".into()).spawn(|| loop {
            std::thread::sleep(Duration::from_millis(500));
            let limit_ms = crate::input_config::defaults().key_release_after_ms;
            if limit_ms > 0 && injection_enabled() {
                release_overdue(Duration::from_millis(limit_ms as u64));
            }
        });
    });
}

#[cfg(windows)]
fn send_stroke(stroke: KeyStroke, down: bool) -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, VIRTUAL_KEY,
    };

    let mut flags = KEYBD_EVENT_FLAGS(0);
    if stroke.by_scan {
        flags |= KEYEVENTF_SCANCODE;
    }
    if stroke.extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        flags |= KEYEVENTF_KEYUP;
    }

    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(if stroke.by_scan { 0 } else { stroke.vk }),
                wScan: stroke.scan,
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
            "SendInput was blocked for vk 0x{:02X} scan 0x{:02X} (an elevated or secure-desktop window may have focus)",
            stroke.vk, stroke.scan
        ))
    }
}

#[cfg(not(windows))]
fn send_stroke(_stroke: KeyStroke, _down: bool) -> Result<(), String> {
    Err("Keyboard injection is only supported on Windows".to_string())
}

// ---------------------------------------------------------------------------------------------
// Text (`TextInput`)
// ---------------------------------------------------------------------------------------------

/// Most UTF-8 bytes of one `TextInput`.
pub const MAX_TEXT_BYTES: usize = 1024;

/// The UTF-16 code units `TextInput` types for `text`: control characters (below U+0020 and
/// U+007F) are dropped, characters outside the Basic Multilingual Plane become their two
/// surrogates in order.
pub fn text_units(text: &str) -> Vec<u16> {
    let mut units = Vec::with_capacity(text.len());
    let mut buffer = [0u16; 2];
    for ch in text.chars() {
        if (ch as u32) < 0x20 || ch == '\u{7F}' {
            continue;
        }
        units.extend_from_slice(ch.encode_utf16(&mut buffer));
    }
    units
}

/// The keystrokes for `units`: each unit down, then up (`KEYEVENTF_UNICODE`). Nothing stays
/// held. `(unit, down)` pairs, in order.
pub fn unicode_events(units: &[u16]) -> Vec<(u16, bool)> {
    units.iter().flat_map(|&unit| [(unit, true), (unit, false)]).collect()
}

/// Types `text` as Unicode characters, whatever layout the PC uses. Returns the number of
/// UTF-16 units typed. Nothing is typed in a dry run.
pub fn inject_text(text: &str) -> Result<usize, String> {
    let units = text_units(text);
    if units.is_empty() || !injection_enabled() {
        return Ok(0);
    }
    let events = unicode_events(&units);
    if let Err(error) = send_unicode(&events) {
        record_error(&error);
        return Err(error);
    }
    INJECTED_COUNT.fetch_add(events.len() as u64, Ordering::Relaxed);
    Ok(units.len())
}

#[cfg(windows)]
fn send_unicode(events: &[(u16, bool)]) -> Result<(), String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
        VIRTUAL_KEY,
    };
    let inputs: Vec<INPUT> = events
        .iter()
        .map(|&(unit, down)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: if down { KEYEVENTF_UNICODE } else { KEYEVENTF_UNICODE | KEYEVENTF_KEYUP },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        })
        .collect();
    // One call, so no other input lands between the characters.
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err(format!(
            "SendInput typed {sent} of {} text events (an elevated or secure-desktop window may have focus)",
            inputs.len()
        ))
    }
}

#[cfg(not(windows))]
fn send_unicode(_events: &[(u16, bool)]) -> Result<(), String> {
    Err("Text injection is only supported on Windows".to_string())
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
        for code in [-1, 0, 3, 4, 26, 77, 81, 96, 119, 161, 162, 163, 165, 1000, 0x1000, 0x1100, i32::MIN, i32::MAX] {
            assert_eq!(android_keycode_to_vk(code), None, "keycode {code}");
            assert_eq!(key_stroke(code), None, "keycode {code}");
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
            assert!(!key_stroke(code).unwrap().by_scan, "keycode {code}");
        }
        for code in [29, 7, 66, 59, 113, 19, 131, 154, 160] {
            let vk = android_keycode_to_vk(code).expect("mapped");
            assert!(!prefers_vk_injection(vk), "keycode {code}");
            assert!(key_stroke(code).unwrap().by_scan, "keycode {code}");
        }
        // Clear and Num Lock share scan codes with number pad 5 and Pause; the Korean keys
        // have board-dependent codes.
        for code in [28, 143, 212, 218] {
            assert!(!key_stroke(code).unwrap().by_scan, "keycode {code}");
        }
    }

    #[test]
    fn positions_have_fixed_set_one_scan_codes_whatever_the_layout() {
        // The key right of Tab is always 0x10, whether it types q, a (AZERTY) or й.
        let expected = [
            (45, 0x10, false), // Q
            (29, 0x1E, false), // A
            (54, 0x2C, false), // Z
            (51, 0x11, false), // W
            (68, 0x29, false), // GRAVE
            (73, 0x2B, false), // BACKSLASH
            (8, 0x02, false),  // 1
            (7, 0x0B, false),  // 0
            (113, 0x1D, false),
            (114, 0x1D, true),  // right Ctrl
            (58, 0x38, true),   // right Alt
            (117, 0x5B, true),  // left Windows
            (160, 0x1C, true),  // number pad Enter
            (120, 0x37, true),  // Print Screen
            (141, 0x57, false), // F11
        ];
        for (code, scan, extended) in expected {
            let stroke = key_stroke(code).expect("mapped");
            assert_eq!((stroke.scan, stroke.extended, stroke.by_scan), (scan, extended, true), "keycode {code}");
        }
        // Every key with a scan code has its own position.
        let mut seen = HashMap::new();
        for code in -10..400 {
            if let Some(stroke) = key_stroke(code).filter(|s| s.by_scan) {
                if let Some(other) = seen.insert((stroke.scan, stroke.extended), code) {
                    panic!("keycodes {other} and {code} share scan 0x{:02X}", stroke.scan);
                }
            }
        }
    }

    #[test]
    fn keys_beyond_a_us_board_have_their_scan_codes() {
        let expected = [
            (0x1056, 0x56), // ISO key between the left Shift and Z
            (217, 0x73),    // RO (ABNT / JIS)
            (216, 0x7D),    // YEN
            (214, 0x79),    // HENKAN
            (213, 0x7B),    // MUHENKAN
            (215, 0x70),    // KATAKANA_HIRAGANA
        ];
        for (code, scan) in expected {
            let stroke = key_stroke(code).expect("mapped");
            assert_eq!((stroke.scan, stroke.by_scan, stroke.extended), (scan, true, false), "keycode {code}");
        }
        // Any other 0x1000 | scan code is passed on as that scan code.
        assert_eq!(key_stroke(0x1059).map(|s| (s.scan, s.by_scan)), Some((0x59, true)));
        // The Korean keys go out as VK_HANGUL and VK_HANJA.
        assert_eq!(key_stroke(218).map(|s| (s.vk, s.by_scan)), Some((0x15, false)));
        assert_eq!(key_stroke(212).map(|s| (s.vk, s.by_scan)), Some((0x19, false)));
    }

    fn stroke(code: i32) -> KeyStroke {
        key_stroke(code).unwrap()
    }

    #[test]
    fn a_key_two_devices_hold_is_released_by_the_last_one() {
        let mut held = HeldKeys::default();
        let now = Instant::now();
        const SHIFT: i32 = 59;
        held.note_down(1, SHIFT, stroke(SHIFT), now);
        held.note_down(2, SHIFT, stroke(SHIFT), now);
        // Device 1 lets go: the key stays down for device 2.
        assert_eq!(held.up_effect(1, SHIFT), KeyUp::Absorb);
        held.note_up(1, SHIFT);
        assert!(held.holds(2, SHIFT) && !held.holds(1, SHIFT));
        // Device 2 lets go: now it is released.
        assert_eq!(held.up_effect(2, SHIFT), KeyUp::Send(stroke(SHIFT)));
        held.note_up(2, SHIFT);
        assert!(!held.is_held(SHIFT));
    }

    #[test]
    fn a_release_for_a_key_not_held_is_ignored() {
        // Changed on purpose: a key-up nobody pressed used to be passed on to Windows. Now a
        // duplicate, late or stray key-up neither releases another device's key nor sends
        // anything.
        let mut held = HeldKeys::default();
        held.note_down(1, 29, stroke(29), Instant::now());
        assert_eq!(held.up_effect(2, 29), KeyUp::Ignore);
        assert_eq!(held.up_effect(2, 30), KeyUp::Ignore);
        assert!(held.holds(1, 29));
    }

    #[test]
    fn duplicate_and_out_of_order_key_ups_are_ignored() {
        let mut held = HeldKeys::default();
        let now = Instant::now();
        // An up that arrives before its down (reordered) is ignored, and the down that follows
        // is held as usual.
        assert_eq!(held.up_effect(1, 29), KeyUp::Ignore);
        held.note_down(1, 29, stroke(29), now);
        assert_eq!(held.up_effect(1, 29), KeyUp::Send(stroke(29)));
        held.note_up(1, 29);
        // The same up again sends nothing.
        assert_eq!(held.up_effect(1, 29), KeyUp::Ignore);
    }

    #[test]
    fn repeated_presses_from_one_device_are_held_once() {
        let mut held = HeldKeys::default();
        let now = Instant::now();
        held.note_down(1, 29, stroke(29), now);
        held.note_down(1, 29, stroke(29), now);
        assert_eq!(held.keys_of(1), vec![29]);
        assert_eq!(held.up_effect(1, 29), KeyUp::Send(stroke(29)));
        held.note_up(1, 29);
        assert!(held.keys_of(1).is_empty());
    }

    #[test]
    fn a_key_is_released_with_the_stroke_it_was_pressed_with() {
        let mut held = HeldKeys::default();
        let pressed = KeyStroke { vk: 0x41, scan: 0x1E, extended: false, by_scan: true };
        held.note_down(1, 29, pressed, Instant::now());
        // Whatever the table would say now, the release and a second press reuse the first.
        let other = KeyStroke { vk: 0x51, scan: 0x10, extended: false, by_scan: true };
        assert_eq!(held.stroke_for(29, other), pressed);
        assert_eq!(held.up_effect(1, 29), KeyUp::Send(pressed));
    }

    #[test]
    fn releasing_a_source_lets_go_of_its_keys_only() {
        let mut held = HeldKeys::default();
        let now = Instant::now();
        held.note_down(1, 59, stroke(59), now);
        held.note_down(1, 29, stroke(29), now);
        held.note_down(2, 59, stroke(59), now);
        held.note_down(2, 30, stroke(30), now);
        // Device 1 disconnects: A goes up, Shift stays down for device 2.
        let plan: Vec<KeyUp> = held.keys_of(1).iter().map(|key| held.up_effect(1, *key)).collect();
        assert_eq!(plan, vec![KeyUp::Send(stroke(29)), KeyUp::Absorb]);
        for key in held.keys_of(1) {
            held.note_up(1, key);
        }
        assert!(held.keys_of(1).is_empty());
        assert_eq!(held.keys_of(2), vec![30, 59]);
    }

    #[test]
    fn the_watchdog_finds_keys_held_without_a_repeat_or_keep_alive() {
        let mut held = HeldKeys::default();
        let start = Instant::now();
        let limit = Duration::from_secs(10);
        let watched = |source: InputSource| source != 99;
        held.note_down(1, 59, stroke(59), start); // Shift, latched on the device
        held.note_down(1, 29, stroke(29), start); // A, repeating
        held.note_down(99, 113, stroke(113), start); // a macro's Ctrl: not watched
        // A repeats; Shift gets a keep-alive at 6 s.
        held.note_down(1, 29, stroke(29), start + Duration::from_secs(9));
        assert!(held.refresh(1, 59, start + Duration::from_secs(6)));
        assert!(held.overdue(start + Duration::from_secs(12), limit, watched).is_empty());
        // Then the device goes quiet: both are overdue 10 s after their last sign.
        assert_eq!(
            held.overdue(start + Duration::from_secs(16), limit, watched),
            vec![(1, 59, Duration::from_secs(10))]
        );
        let overdue = held.overdue(start + Duration::from_secs(19), limit, watched);
        assert_eq!(overdue.iter().map(|(s, k, _)| (*s, *k)).collect::<Vec<_>>(), vec![(1, 29), (1, 59)]);
        // Modifiers are included; the macro's key never is.
        assert!(overdue.iter().all(|(source, _, _)| *source == 1));
    }

    #[test]
    fn a_keep_alive_for_a_key_not_held_presses_nothing() {
        let mut held = HeldKeys::default();
        assert!(!held.refresh(1, 59, Instant::now()));
        assert!(!held.is_held(59));
        held.note_down(2, 59, stroke(59), Instant::now());
        assert!(!held.refresh(1, 59, Instant::now()), "another device's key is not refreshed");
    }

    #[test]
    fn text_is_typed_as_utf16_units_without_control_characters() {
        assert_eq!(text_units("a\u{e9}"), vec![0x61, 0xE9]);
        assert_eq!(text_units("a\nb\t\u{7F}\u{1B}c"), vec![0x61, 0x62, 0x63]);
        // U+1F600 is a surrogate pair, in order.
        assert_eq!(text_units("\u{1F600}"), vec![0xD83D, 0xDE00]);
        assert_eq!(
            unicode_events(&[0xD83D, 0xDE00]),
            vec![(0xD83D, true), (0xD83D, false), (0xDE00, true), (0xDE00, false)]
        );
        assert!(text_units("\r\n").is_empty());
    }

    #[test]
    fn keys_have_names_for_the_log() {
        assert_eq!(key_name(29), "A");
        assert_eq!(key_name(8), "1");
        assert_eq!(key_name(59), "Left Shift");
        assert_eq!(key_name(131), "F1");
        assert_eq!(key_name(4242), "key code 4242");
    }

    #[test]
    fn unknown_keycode_is_ignored_without_injecting() {
        assert!(inject_key(-1, true).is_ok());
        assert!(inject_key(9999, true).is_ok());
        assert!(!is_held(-1));
        assert!(!is_held(9999));
    }
}
