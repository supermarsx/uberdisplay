//! Remote input and pen settings: host-wide defaults and per-device overrides.
//!
//! There is one mechanism. `InputSettings` holds a value for every setting; the saved host
//! copy is the default for every device. A device's `InputOverrides` holds the same settings
//! as options: a set field replaces the default for that device, an unset one follows it.
//! `InputOverrides::resolve` gives the settings a device's packets are handled with, and
//! that is the only thing the injectors look at.
//!
//! Safe default: the master switch is on, but keyboard, touch and pen are off, so nothing a
//! device sends is injected until the owner turns a kind on (for every device, or for one).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::app_state::InputPermissions;
use crate::pointer_inject::PEN_PRESSURE_MAX;

pub const SETTINGS_FILE: &str = "input_settings.json";
/// Longest time touch stays ignored after the pen left range.
pub const MAX_PALM_LINGER_MS: u32 = 5_000;
/// How long a device's key stays held on the host with no repeat or keep-alive from it.
pub const DEFAULT_KEY_RELEASE_MS: u32 = 10_000;
/// Pressure reported for a pen in contact when pressure is switched off: half scale.
pub const FIXED_PRESSURE: u32 = PEN_PRESSURE_MAX / 2;
const MIN_CURVE: f32 = 0.25;
const MAX_CURVE: f32 = 4.0;

/// What the pen's barrel (side) button does on the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BarrelMode {
    /// Reported as the pen's barrel button (right-click in most applications).
    #[default]
    Barrel,
    /// Reported as the eraser: holding the button erases.
    Eraser,
    /// Not reported.
    Ignore,
}

/// Every remote input setting with a value. The host copy is the default for all devices.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InputSettings {
    /// Master switch over keyboard, touch and pen.
    pub enable_input: bool,
    pub keyboard: bool,
    pub touch: bool,
    /// Pen input is injected.
    pub pen: bool,
    /// Pen pressure is passed on. Off reports a fixed half-scale pressure while in contact.
    pub pen_pressure: bool,
    /// Pressure curve exponent, 0.25 to 4. 1 is linear; below 1 is softer (more pressure for
    /// a light touch), above 1 is firmer.
    pub pen_pressure_curve: f32,
    /// Output pressure range in percent of full scale.
    pub pen_pressure_min: u8,
    pub pen_pressure_max: u8,
    /// Pen tilt is passed on.
    pub pen_tilt: bool,
    /// The eraser end and the eraser button are passed on. Off treats the eraser end as the
    /// tip and ignores the eraser button.
    pub pen_eraser: bool,
    pub pen_barrel: BarrelMode,
    /// Touch from a device is ignored while that device's pen is in range.
    pub palm_rejection: bool,
    /// How long touch stays ignored after the pen left range, in milliseconds.
    pub palm_linger_ms: u32,
    /// Mouse / touchpad input (`MouseEvent`, the device's Touchpad mode).
    pub mouse: bool,
    /// Pointer speed multiplier, 0.1 to 10.
    pub mouse_speed: f32,
    /// Let Windows apply its pointer acceleration; off moves by exactly the counts sent.
    pub mouse_acceleration: bool,
    /// Scroll speed multiplier, 0.1 to 10.
    pub scroll_speed: f32,
    /// The device's left button is the host's right button and the other way round.
    pub mouse_swap_buttons: bool,
    /// A key a device holds is released by the host when the device has sent no repeat or
    /// keep-alive for it for this long, in milliseconds (modifiers included). 0 switches the
    /// watchdog off. Host-wide; 1 000 to 600 000 otherwise.
    pub key_release_after_ms: u32,
}

impl Default for InputSettings {
    fn default() -> Self {
        Self {
            enable_input: true,
            keyboard: false,
            touch: false,
            pen: false,
            pen_pressure: true,
            pen_pressure_curve: 1.0,
            pen_pressure_min: 0,
            pen_pressure_max: 100,
            pen_tilt: true,
            pen_eraser: true,
            pen_barrel: BarrelMode::Barrel,
            palm_rejection: true,
            palm_linger_ms: 300,
            mouse: false,
            mouse_speed: 1.0,
            mouse_acceleration: true,
            scroll_speed: 1.0,
            mouse_swap_buttons: false,
            key_release_after_ms: DEFAULT_KEY_RELEASE_MS,
        }
    }
}

fn clean_curve(curve: f32) -> f32 {
    if curve.is_finite() {
        curve.clamp(MIN_CURVE, MAX_CURVE)
    } else {
        1.0
    }
}

/// A speed multiplier brought into 0.1 to 10; anything that is not a number is 1.
fn clean_multiplier(value: f32) -> f32 {
    if value.is_finite() { value.clamp(0.1, 10.0) } else { 1.0 }
}

impl InputSettings {
    /// Brings the numbers into range so what is saved can be used as is.
    pub fn cleaned(mut self) -> Self {
        self.pen_pressure_curve = clean_curve(self.pen_pressure_curve);
        self.pen_pressure_max = self.pen_pressure_max.clamp(1, 100);
        self.pen_pressure_min = self.pen_pressure_min.min(self.pen_pressure_max);
        self.palm_linger_ms = self.palm_linger_ms.min(MAX_PALM_LINGER_MS);
        self.mouse_speed = clean_multiplier(self.mouse_speed);
        self.scroll_speed = clean_multiplier(self.scroll_speed);
        if self.key_release_after_ms > 0 {
            self.key_release_after_ms = self.key_release_after_ms.clamp(1_000, 600_000);
        }
        self
    }

    /// What is injected: each kind under the master switch.
    pub fn permissions(&self) -> InputPermissions {
        InputPermissions {
            enable_input: self.enable_input,
            keyboard: self.enable_input && self.keyboard,
            touch: self.enable_input && self.touch,
            pen: self.enable_input && self.pen,
        }
    }

    pub fn allows_keyboard(&self) -> bool {
        self.enable_input && self.keyboard
    }

    pub fn allows_touch(&self) -> bool {
        self.enable_input && self.touch
    }

    pub fn allows_pen(&self) -> bool {
        self.enable_input && self.pen
    }

    pub fn allows_mouse(&self) -> bool {
        self.enable_input && self.mouse
    }

    /// Shapes a pen pressure (`0..=1024`, Windows units) by these settings: the curve, then
    /// the output range. With pressure off the result is `FIXED_PRESSURE`.
    pub fn shape_pressure(&self, pressure: u32) -> u32 {
        if !self.pen_pressure {
            return FIXED_PRESSURE;
        }
        let full = PEN_PRESSURE_MAX as f32;
        let unit = (pressure.min(PEN_PRESSURE_MAX) as f32 / full).powf(clean_curve(self.pen_pressure_curve));
        let high = self.pen_pressure_max.clamp(1, 100) as f32 / 100.0;
        let low = (self.pen_pressure_min as f32 / 100.0).min(high);
        (((low + (high - low) * unit) * full).round() as u32).min(PEN_PRESSURE_MAX)
    }
}

/// A device's own input settings. A field that is `None` follows the host default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct InputOverrides {
    pub enable_input: Option<bool>,
    pub keyboard: Option<bool>,
    pub touch: Option<bool>,
    pub pen: Option<bool>,
    pub pen_pressure: Option<bool>,
    pub pen_pressure_curve: Option<f32>,
    pub pen_pressure_min: Option<u8>,
    pub pen_pressure_max: Option<u8>,
    pub pen_tilt: Option<bool>,
    pub pen_eraser: Option<bool>,
    pub pen_barrel: Option<BarrelMode>,
    pub palm_rejection: Option<bool>,
    pub palm_linger_ms: Option<u32>,
    pub mouse: Option<bool>,
    pub mouse_speed: Option<f32>,
    pub mouse_acceleration: Option<bool>,
    pub scroll_speed: Option<f32>,
    pub mouse_swap_buttons: Option<bool>,
}

impl InputOverrides {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn cleaned(mut self) -> Self {
        self.pen_pressure_curve = self.pen_pressure_curve.map(clean_curve);
        self.pen_pressure_max = self.pen_pressure_max.map(|max| max.clamp(1, 100));
        self.pen_pressure_min = self.pen_pressure_min.map(|min| min.min(100));
        self.palm_linger_ms = self.palm_linger_ms.map(|ms| ms.min(MAX_PALM_LINGER_MS));
        self.mouse_speed = self.mouse_speed.map(clean_multiplier);
        self.scroll_speed = self.scroll_speed.map(clean_multiplier);
        self
    }

    /// The settings this device's input is handled with: each override, else the default.
    pub fn resolve(&self, defaults: &InputSettings) -> InputSettings {
        InputSettings {
            enable_input: self.enable_input.unwrap_or(defaults.enable_input),
            keyboard: self.keyboard.unwrap_or(defaults.keyboard),
            touch: self.touch.unwrap_or(defaults.touch),
            pen: self.pen.unwrap_or(defaults.pen),
            pen_pressure: self.pen_pressure.unwrap_or(defaults.pen_pressure),
            pen_pressure_curve: self.pen_pressure_curve.unwrap_or(defaults.pen_pressure_curve),
            pen_pressure_min: self.pen_pressure_min.unwrap_or(defaults.pen_pressure_min),
            pen_pressure_max: self.pen_pressure_max.unwrap_or(defaults.pen_pressure_max),
            pen_tilt: self.pen_tilt.unwrap_or(defaults.pen_tilt),
            pen_eraser: self.pen_eraser.unwrap_or(defaults.pen_eraser),
            pen_barrel: self.pen_barrel.unwrap_or(defaults.pen_barrel),
            palm_rejection: self.palm_rejection.unwrap_or(defaults.palm_rejection),
            palm_linger_ms: self.palm_linger_ms.unwrap_or(defaults.palm_linger_ms),
            mouse: self.mouse.unwrap_or(defaults.mouse),
            mouse_speed: self.mouse_speed.unwrap_or(defaults.mouse_speed),
            mouse_acceleration: self.mouse_acceleration.unwrap_or(defaults.mouse_acceleration),
            scroll_speed: self.scroll_speed.unwrap_or(defaults.scroll_speed),
            mouse_swap_buttons: self.mouse_swap_buttons.unwrap_or(defaults.mouse_swap_buttons),
            key_release_after_ms: defaults.key_release_after_ms,
        }
        .cleaned()
    }

    /// The overrides that reproduce the older per-device permissions, which could only narrow
    /// the host switches: a kind that was off stays off for the device, a kind that was on
    /// follows the default.
    pub fn from_legacy_permissions(permissions: &InputPermissions) -> Self {
        let off = |allowed: bool| (!allowed).then_some(false);
        Self {
            enable_input: off(permissions.enable_input),
            keyboard: off(permissions.keyboard),
            touch: off(permissions.touch),
            pen: off(permissions.pen),
            ..Self::default()
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The host defaults
// ---------------------------------------------------------------------------------------------

struct Store {
    path: Option<PathBuf>,
    settings: InputSettings,
}

static STORE: OnceLock<Mutex<Store>> = OnceLock::new();

fn store() -> &'static Mutex<Store> {
    STORE.get_or_init(|| {
        Mutex::new(Store {
            path: None,
            settings: InputSettings::default(),
        })
    })
}

/// Reads the saved defaults from `dir`. A missing file gives the safe defaults (remote input
/// off); so does one that cannot be used, which is moved aside and reported. Fields an older
/// file does not have take their default.
pub fn load_from(dir: &Path) -> InputSettings {
    crate::store_io::load_json::<InputSettings>("Remote input defaults", &dir.join(SETTINGS_FILE)).cleaned()
}

/// Points the defaults at the app data folder and loads them. Until this runs they are the
/// safe defaults and live in memory only (the command line tools never call it).
pub fn init(dir: &Path) {
    let settings = load_from(dir);
    let mut guard = store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.path = Some(dir.join(SETTINGS_FILE));
    guard.settings = settings;
}

/// The host defaults.
pub fn defaults() -> InputSettings {
    store()
        .lock()
        .map(|guard| guard.settings)
        .unwrap_or_else(|poisoned| poisoned.into_inner().settings)
}

/// Replaces the host defaults and saves them. Returns what was saved.
pub fn set_defaults(settings: InputSettings) -> Result<InputSettings, String> {
    let settings = settings.cleaned();
    let mut guard = store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(path) = &guard.path {
        // Saved first: when the save fails the settings in use stay what they were.
        crate::store_io::save_json(path, &settings)?;
    }
    guard.settings = settings;
    Ok(settings)
}

/// Replaces the host defaults in memory only. For the command line tools and tests.
pub fn set_defaults_unsaved(settings: InputSettings) {
    let mut guard = store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.settings = settings.cleaned();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const ALL_ON: InputSettings = InputSettings {
        enable_input: true,
        keyboard: true,
        touch: true,
        pen: true,
        pen_pressure: true,
        pen_pressure_curve: 1.0,
        pen_pressure_min: 0,
        pen_pressure_max: 100,
        pen_tilt: true,
        pen_eraser: true,
        pen_barrel: BarrelMode::Barrel,
        palm_rejection: true,
        palm_linger_ms: 300,
        mouse: true,
        mouse_speed: 1.0,
        mouse_acceleration: true,
        scroll_speed: 1.0,
        mouse_swap_buttons: false,
        key_release_after_ms: DEFAULT_KEY_RELEASE_MS,
    };

    #[test]
    fn the_key_watchdog_defaults_to_ten_seconds_and_stays_in_range() {
        assert_eq!(InputSettings::default().key_release_after_ms, 10_000);
        let older: InputSettings = serde_json::from_str(r#"{"keyboard":true}"#).unwrap();
        assert_eq!(older.key_release_after_ms, 10_000);
        let off = InputSettings { key_release_after_ms: 0, ..ALL_ON }.cleaned();
        assert_eq!(off.key_release_after_ms, 0);
        assert_eq!(InputSettings { key_release_after_ms: 5, ..ALL_ON }.cleaned().key_release_after_ms, 1_000);
        assert_eq!(InputSettings { key_release_after_ms: u32::MAX, ..ALL_ON }.cleaned().key_release_after_ms, 600_000);
    }

    #[test]
    fn nothing_is_injected_by_default() {
        let effective = InputOverrides::default().resolve(&InputSettings::default());
        assert!(!effective.allows_keyboard() && !effective.allows_touch() && !effective.allows_pen());
        let permissions = effective.permissions();
        assert!(!permissions.keyboard && !permissions.touch && !permissions.pen);
    }

    #[test]
    fn an_older_settings_file_keeps_its_switches_and_gets_pen_defaults() {
        let settings: InputSettings = serde_json::from_str(r#"{"keyboard":true,"pen":true}"#).unwrap();
        assert!(settings.keyboard && settings.pen && !settings.touch && settings.enable_input);
        assert!(settings.palm_rejection && settings.pen_tilt && settings.pen_pressure);
        assert_eq!(settings.palm_linger_ms, 300);
        assert_eq!(settings.pen_barrel, BarrelMode::Barrel);
    }

    #[test]
    fn a_device_overrides_single_settings_and_follows_the_rest() {
        let overrides = InputOverrides {
            keyboard: Some(false),
            palm_linger_ms: Some(900),
            ..InputOverrides::default()
        };
        let effective = overrides.resolve(&ALL_ON);
        assert!(!effective.keyboard && effective.touch && effective.pen);
        assert_eq!(effective.palm_linger_ms, 900);
        // The defaults change: the device follows them, except where it overrides.
        let later = InputSettings { touch: false, keyboard: true, palm_linger_ms: 50, ..ALL_ON };
        let effective = overrides.resolve(&later);
        assert!(!effective.keyboard && !effective.touch);
        assert_eq!(effective.palm_linger_ms, 900);
        // Reset: the device follows the default again.
        assert_eq!(InputOverrides::default().resolve(&later), later);
    }

    #[test]
    fn a_device_can_be_allowed_while_the_default_is_off() {
        let overrides = InputOverrides { touch: Some(true), ..InputOverrides::default() };
        let effective = overrides.resolve(&InputSettings::default());
        assert!(effective.allows_touch() && !effective.allows_keyboard() && !effective.allows_pen());
        // The device's own master switch still gates it.
        let muted = InputOverrides { enable_input: Some(false), ..overrides };
        assert!(!muted.resolve(&ALL_ON).allows_touch());
        assert!(!muted.resolve(&ALL_ON).permissions().keyboard);
    }

    #[test]
    fn legacy_permissions_become_overrides_that_only_switch_off() {
        let legacy = InputPermissions { enable_input: true, touch: true, pen: false, keyboard: true };
        let overrides = InputOverrides::from_legacy_permissions(&legacy);
        assert_eq!(overrides.pen, Some(false));
        assert_eq!((overrides.enable_input, overrides.touch, overrides.keyboard), (None, None, None));
        assert!(InputOverrides::from_legacy_permissions(&InputPermissions::default()).is_empty());
    }

    #[test]
    fn pressure_is_shaped_by_curve_and_range() {
        assert_eq!(ALL_ON.shape_pressure(0), 0);
        assert_eq!(ALL_ON.shape_pressure(512), 512);
        assert_eq!(ALL_ON.shape_pressure(1024), 1024);
        assert_eq!(ALL_ON.shape_pressure(5000), 1024);

        let soft = InputSettings { pen_pressure_curve: 0.5, ..ALL_ON };
        let firm = InputSettings { pen_pressure_curve: 2.0, ..ALL_ON };
        assert!(soft.shape_pressure(256) > 256);
        assert_eq!(firm.shape_pressure(512), 256);
        assert_eq!(soft.shape_pressure(1024), 1024);

        let ranged = InputSettings { pen_pressure_min: 25, pen_pressure_max: 75, ..ALL_ON };
        assert_eq!(ranged.shape_pressure(0), 256);
        assert_eq!(ranged.shape_pressure(1024), 768);
        assert_eq!(ranged.shape_pressure(512), 512);

        let off = InputSettings { pen_pressure: false, ..ALL_ON };
        assert_eq!(off.shape_pressure(3), FIXED_PRESSURE);
        assert_eq!(off.shape_pressure(1024), FIXED_PRESSURE);
    }

    #[test]
    fn out_of_range_values_are_tidied() {
        let cleaned = InputSettings {
            pen_pressure_curve: f32::NAN,
            pen_pressure_min: 90,
            pen_pressure_max: 40,
            palm_linger_ms: 60_000,
            ..ALL_ON
        }
        .cleaned();
        assert_eq!(cleaned.pen_pressure_curve, 1.0);
        assert_eq!((cleaned.pen_pressure_min, cleaned.pen_pressure_max), (40, 40));
        assert_eq!(cleaned.palm_linger_ms, MAX_PALM_LINGER_MS);
        let overrides = InputOverrides { pen_pressure_curve: Some(99.0), palm_linger_ms: Some(1 << 30), ..InputOverrides::default() }.cleaned();
        assert_eq!(overrides.pen_pressure_curve, Some(4.0));
        assert_eq!(overrides.palm_linger_ms, Some(MAX_PALM_LINGER_MS));
    }

    #[test]
    fn the_defaults_survive_a_reload() {
        let dir = std::env::temp_dir().join(format!("uberdisplay-input-{}-{:p}", std::process::id(), &ALL_ON));
        fs::create_dir_all(&dir).unwrap();
        let saved = InputSettings { pen: true, palm_linger_ms: 750, pen_barrel: BarrelMode::Eraser, ..InputSettings::default() };
        fs::write(dir.join(SETTINGS_FILE), serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(load_from(&dir), saved);
        fs::write(dir.join(SETTINGS_FILE), "not json").unwrap();
        assert_eq!(load_from(&dir), InputSettings::default());
        let _ = fs::remove_dir_all(dir);
    }
}
