//! Host-wide switches for injecting client input, saved across runs.
//!
//! Nothing from the client is injected until the user turns the matching switch on. A paired
//! device's own permissions can only narrow what these allow.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::app_state::InputPermissions;

const SETTINGS_FILE: &str = "input_settings.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HostInputSettings {
    /// Master switch over the three below.
    pub enable_input: bool,
    pub touch: bool,
    pub pen: bool,
    pub keyboard: bool,
}

impl Default for HostInputSettings {
    fn default() -> Self {
        Self {
            enable_input: true,
            touch: false,
            pen: false,
            keyboard: false,
        }
    }
}

impl HostInputSettings {
    /// What may be injected: these switches, narrowed by the active device's permissions.
    pub fn effective(&self, device: Option<&InputPermissions>) -> InputPermissions {
        let allows = |pick: fn(&InputPermissions) -> bool| device.map_or(true, pick);
        InputPermissions {
            enable_input: self.enable_input && allows(|device| device.enable_input),
            touch: self.touch && allows(|device| device.touch),
            pen: self.pen && allows(|device| device.pen),
            keyboard: self.keyboard && allows(|device| device.keyboard),
        }
    }
}

pub fn load_settings(app_handle: &tauri::AppHandle) -> HostInputSettings {
    fs::read_to_string(settings_path(app_handle))
        .ok()
        .and_then(|data| serde_json::from_str(&data).ok())
        .unwrap_or_default()
}

pub fn save_settings(
    app_handle: &tauri::AppHandle,
    settings: &HostInputSettings,
) -> Result<(), String> {
    let path = settings_path(app_handle);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
    }
    let payload = serde_json::to_string_pretty(settings).map_err(|err| err.to_string())?;
    fs::write(path, payload).map_err(|err| err.to_string())
}

fn settings_path(app_handle: &tauri::AppHandle) -> PathBuf {
    app_handle
        .path_resolver()
        .app_data_dir()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
        .join(SETTINGS_FILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_ON: HostInputSettings = HostInputSettings {
        enable_input: true,
        touch: true,
        pen: true,
        keyboard: true,
    };

    #[test]
    fn injects_nothing_by_default() {
        let effective = HostInputSettings::default().effective(None);
        assert!(!effective.touch && !effective.pen && !effective.keyboard);
    }

    #[test]
    fn missing_fields_stay_off() {
        let settings: HostInputSettings = serde_json::from_str(r#"{"keyboard":true}"#).unwrap();
        assert!(settings.keyboard);
        assert!(!settings.touch && !settings.pen);
        assert!(settings.enable_input);
    }

    #[test]
    fn device_permissions_only_narrow() {
        let device = InputPermissions {
            enable_input: true,
            touch: true,
            pen: false,
            keyboard: true,
        };
        let effective = ALL_ON.effective(Some(&device));
        assert!(effective.enable_input && effective.touch && effective.keyboard);
        assert!(!effective.pen);

        let host = HostInputSettings {
            keyboard: false,
            ..ALL_ON
        };
        let effective = host.effective(Some(&device));
        assert!(!effective.keyboard && !effective.pen && effective.touch);
    }

    #[test]
    fn master_switch_is_carried_through() {
        let host = HostInputSettings {
            enable_input: false,
            ..ALL_ON
        };
        assert!(!host.effective(None).enable_input);
    }
}
