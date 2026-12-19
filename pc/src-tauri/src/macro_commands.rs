//! The Macros view's commands: the owner's pads, the switches, tests, sending pads to
//! devices and the list of what devices ran.

use serde::Serialize;

use uberdisplay_pc::macro_engine::{self, Invocation};
use uberdisplay_pc::macro_run::{self, FoundInterpreter};
use uberdisplay_pc::macro_sync::{self, DeviceMacroStatus, PadSyncState};
use uberdisplay_pc::macros::{self, ImportSummary, MacroConfig};
use uberdisplay_pc::{device_store, store_io};

/// What the editor needs besides the configuration.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacrosView {
    pub config: MacroConfig,
    pub icons: Vec<&'static str>,
    pub colors: Vec<&'static str>,
    /// The interpreters the editor offers, with where each is on this PC.
    pub interpreters: Vec<FoundInterpreter>,
    /// The host runs with administrator rights. Programs and scripts are started without.
    pub host_elevated: bool,
    /// Programs and scripts can be started without administrator rights on this PC. When
    /// not, they are refused instead of being started with them.
    pub starts_unelevated: bool,
}

#[tauri::command(async)]
pub fn macros_get() -> MacrosView {
    MacrosView {
        config: macros::config(),
        icons: macros::ICONS.to_vec(),
        colors: macros::COLORS.to_vec(),
        interpreters: macro_run::detect_interpreters(),
        host_elevated: macro_run::host_is_elevated(),
        starts_unelevated: macro_run::starts_unelevated(),
    }
}

/// Checks and saves the configuration. The error says what to fix, place by place.
#[tauri::command(async)]
pub fn macros_save(config: MacroConfig) -> Result<MacroConfig, String> {
    macros::set_config(config.cleaned())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MacrosStatus {
    pub devices: Vec<DeviceMacroStatus>,
    /// Invocations newer than the caller's `afterSeq`, oldest first, and those still going.
    pub invocations: Vec<Invocation>,
    /// Presses waiting for the owner's answer.
    pub asking: Vec<Invocation>,
    pub busy: bool,
    /// Nothing is pressed or started: the host runs dry.
    pub dry_run: bool,
}

#[tauri::command(async)]
pub fn macros_status(after_seq: Option<u64>) -> MacrosStatus {
    let engine = macro_engine::engine();
    let after = after_seq.unwrap_or(0);
    MacrosStatus {
        devices: macro_sync::statuses(),
        invocations: engine
            .invocations(0)
            .into_iter()
            .filter(|entry| entry.seq > after || matches!(entry.outcome.as_str(), "asking" | "queued" | "running"))
            .collect(),
        asking: engine.asking(),
        busy: engine.busy(),
        dry_run: !uberdisplay_pc::input_inject::injection_enabled(),
    }
}

/// The presses waiting for the owner's answer; asked for often, from every view.
#[tauri::command]
pub fn macros_asking() -> Vec<Invocation> {
    macro_engine::engine().asking()
}

/// Runs a saved button on this PC. `confirm_scripts` is the owner's yes to running its
/// programs and scripts. Returns the invocation to watch.
#[tauri::command]
pub fn macros_test(action_id: String, confirm_scripts: bool) -> Result<u64, String> {
    let engine = macro_engine::engine();
    engine.start_worker();
    engine.test(&action_id, confirm_scripts, device_store::now_ms())
}

#[tauri::command]
pub fn macros_invocation(seq: u64) -> Option<Invocation> {
    macro_engine::engine().invocation(seq)
}

/// Stops one press, or everything that runs or waits. Returns how many were stopped.
#[tauri::command]
pub fn macros_stop(seq: Option<u64>) -> usize {
    let engine = macro_engine::engine();
    match seq {
        Some(seq) => usize::from(engine.cancel(seq)),
        None => engine.cancel_all(),
    }
}

/// The owner's answer to a press that asks first.
#[tauri::command]
pub fn macros_answer(seq: u64, allow: bool) -> Result<(), String> {
    macro_engine::engine().answer(seq, allow)
}

#[tauri::command]
pub fn macros_clear_log() {
    macro_engine::engine().clear_invocations();
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SendResult {
    pub state: PadSyncState,
    pub detail: String,
}

/// Puts the device's pads into the profile it syncs with and pushes it.
#[tauri::command(async)]
pub fn macros_send(device_id: String) -> Result<SendResult, String> {
    let state = macro_sync::send_to_device(&device_id)?;
    Ok(SendResult { state, detail: state.sentence().to_string() })
}

/// Writes the chosen pads to a file in the app's data folder and shows it. Returns its path.
#[tauri::command(async)]
pub fn macros_export(app_handle: tauri::AppHandle, pad_ids: Vec<String>) -> Result<String, String> {
    let text = macros::export_pads(&macros::config(), &pad_ids)?;
    let dir = app_handle
        .path_resolver()
        .app_data_dir()
        .ok_or_else(|| "The app's data folder is not known.".to_string())?
        .join("exports");
    std::fs::create_dir_all(&dir).map_err(|err| format!("The export folder could not be made: {err}"))?;
    let path = dir.join(format!("macro-pads-{}.json", device_store::now_ms() / 1000));
    store_io::write_atomic(&path, text.as_bytes())?;
    let _ = crate::diagnostics::reveal(&path);
    Ok(path.display().to_string())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub config: MacroConfig,
    pub summary: ImportSummary,
}

/// Adds the pads of an exported file and saves. Imported pads are assigned to no device.
#[tauri::command(async)]
pub fn macros_import(text: String) -> Result<ImportResult, String> {
    let (config, summary) = macros::import_pads(&macros::config(), &text)?;
    let config = macros::set_config(config)?;
    Ok(ImportResult { config, summary })
}

/// Lets the owner pick a file on this PC and returns its path; `None` when they cancel.
/// `kind` is `program`, `script` or `any`.
#[tauri::command(async)]
pub fn macros_pick_file(kind: String) -> Result<Option<String>, String> {
    pick_file(&kind)
}

#[cfg(windows)]
fn pick_file(kind: &str) -> Result<Option<String>, String> {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    // Pairs of "what it says" and "what it matches", each ended by a zero.
    let filter = match kind {
        "program" => "Programs\0*.exe;*.com;*.bat;*.cmd\0All files\0*.*\0",
        "script" => "Scripts\0*.ps1;*.bat;*.cmd;*.sh;*.py;*.js;*.ahk\0All files\0*.*\0",
        _ => "All files\0*.*\0",
    };
    let filter: Vec<u16> = filter.encode_utf16().chain(std::iter::once(0)).collect();
    let title: Vec<u16> = "Choose a file".encode_utf16().chain(std::iter::once(0)).collect();
    let mut file = vec![0u16; 4096];
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        // Over the host's own window when it is in front, which it is when this is asked for.
        hwndOwner: unsafe { GetForegroundWindow() },
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(file.as_mut_ptr()),
        nMaxFile: file.len() as u32,
        lpstrTitle: PCWSTR(title.as_ptr()),
        // The host's own folder must not change under it.
        Flags: OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR,
        ..OPENFILENAMEW::default()
    };
    if !unsafe { GetOpenFileNameW(&mut dialog) }.as_bool() {
        return Ok(None);
    }
    let length = file.iter().position(|unit| *unit == 0).unwrap_or(file.len());
    Ok(Some(String::from_utf16_lossy(&file[..length])))
}

#[cfg(not(windows))]
fn pick_file(_kind: &str) -> Result<Option<String>, String> {
    Err("Type the path: choosing a file is only available on Windows.".to_string())
}
