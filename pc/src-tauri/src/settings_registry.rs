use std::path::PathBuf;

use crate::app_state::HostSettings;

const SETTINGS_FILE: &str = "host_settings.json";

pub fn load_settings(app_handle: &tauri::AppHandle) -> HostSettings {
    // A file that cannot be used is moved aside and reported once; the defaults are used.
    uberdisplay_pc::store_io::load_json("Stream defaults", &settings_path(app_handle))
}

pub fn save_settings(app_handle: &tauri::AppHandle, settings: &HostSettings) -> Result<(), String> {
    uberdisplay_pc::store_io::save_json(&settings_path(app_handle), settings)
}

fn settings_path(app_handle: &tauri::AppHandle) -> PathBuf {
    app_handle
        .path_resolver()
        .app_data_dir()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
        .join(SETTINGS_FILE)
}
