//! Host-defined macros: what the owner designs on the PC for the macro pad of a device.
//!
//! A **pad** has **pages** of **buttons**. A button has steps that run on this PC when a
//! device presses it: keys, text, mouse, media keys, opening something, running a program or
//! a script, waiting, switching page, or steps that depend on the app in front. The device is
//! only ever told a button's id, label, icon, colour and place (`device_buttons`); the steps,
//! and above all commands and scripts, stay here.
//!
//! This module is the model, its validation, the saved file (`macros.json`, written
//! atomically, an unusable file moved aside), import and export of pads, and the merge of the
//! host-defined buttons into the settings profile a device syncs. Running the steps is in
//! `macro_engine`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::protocol::host_action::is_valid_action_id;

pub const MACROS_FILE: &str = "macros.json";
pub const CONFIG_VERSION: u32 = 1;
pub const EXPORT_FORMAT: &str = "uberdisplay-macro-pads";

pub const MAX_PADS: usize = 64;
pub const MAX_PAGES: usize = 32;
pub const MAX_BUTTONS_PER_PAGE: usize = 96;
pub const MAX_STEPS: usize = 64;
/// How deep "if the app in front is" steps may be nested.
pub const MAX_NESTING: usize = 3;
pub const MAX_NAME_CHARS: usize = 48;
pub const MAX_LABEL_CHARS: usize = 40;
pub const MAX_TEXT_CHARS: usize = 4000;
pub const MAX_SCRIPT_BYTES: usize = 64 * 1024;
pub const MAX_ARGS: usize = 64;
pub const MAX_ARG_CHARS: usize = 2048;
pub const MAX_ENV: usize = 32;
pub const MAX_DELAY_MS: u32 = 60_000;
pub const MIN_TIMEOUT_MS: u32 = 100;
pub const MAX_TIMEOUT_MS: u32 = 3_600_000;
pub const DEFAULT_TIMEOUT_MS: u32 = 30_000;
pub const MIN_REPEAT_MS: u32 = 50;
pub const MAX_REPEAT_MS: u32 = 5_000;
pub const MAX_CAPTURE_LINES: u8 = 50;

/// The button colours a device knows (the names of its own macro pad).
pub const COLORS: [&str; 5] = ["plain", "accent", "ok", "gold", "danger"];

/// The built-in icon names. A device draws the ones it knows and shows no icon for the rest.
pub const ICONS: [&str; 40] = [
    "play", "pause", "stop", "next", "previous", "volume-up", "volume-down", "mute", "mic", "camera",
    "record", "terminal", "script", "folder", "file", "globe", "app", "keyboard", "mouse", "copy",
    "paste", "cut", "undo", "redo", "save", "search", "lock", "power", "moon", "sun",
    "star", "heart", "home", "settings", "refresh", "screen", "brush", "eraser", "layers", "bolt",
];

fn default_true() -> bool {
    true
}

fn default_hold_ms() -> u32 {
    25
}

fn default_gap_ms() -> u32 {
    35
}

fn default_columns() -> u8 {
    4
}

fn default_cell() -> u8 {
    1
}

fn default_color() -> String {
    "plain".to_string()
}

fn default_capture_lines() -> u8 {
    5
}

fn default_timeout_ms() -> u32 {
    DEFAULT_TIMEOUT_MS
}

fn default_amount() -> i32 {
    1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MouseAction {
    #[default]
    Click,
    DoubleClick,
    /// `amount` notches away from the user (negative: toward).
    Scroll,
    /// `amount` notches to the right (negative: left).
    ScrollHorizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MediaKey {
    #[default]
    PlayPause,
    Next,
    Previous,
    Stop,
    VolumeUp,
    VolumeDown,
    Mute,
    /// Locks the PC (the lock screen).
    Lock,
    ShowDesktop,
    TaskView,
    /// The Windows snipping overlay (Win+Shift+S).
    Snip,
    PrintScreen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Interpreter {
    /// Windows PowerShell 5 (`powershell.exe`), part of Windows.
    #[default]
    PowerShell,
    /// PowerShell 7 (`pwsh.exe`), when it is installed.
    Pwsh,
    /// A batch file run by `cmd.exe`.
    Cmd,
    /// Git Bash (`bash.exe` of Git for Windows).
    GitBash,
    /// A shell script inside the Windows Subsystem for Linux (`wsl.exe -e bash`).
    Wsl,
    Python,
    Node,
    AutoHotkey,
    /// Any program the owner names (`interpreter_path`), given the script file as argument.
    Custom,
}

impl Interpreter {
    pub const ALL: [Interpreter; 9] = [
        Interpreter::PowerShell,
        Interpreter::Pwsh,
        Interpreter::Cmd,
        Interpreter::GitBash,
        Interpreter::Wsl,
        Interpreter::Python,
        Interpreter::Node,
        Interpreter::AutoHotkey,
        Interpreter::Custom,
    ];

    /// The extension an inline script is saved with for the run.
    pub fn extension(self) -> &'static str {
        match self {
            Interpreter::PowerShell | Interpreter::Pwsh => "ps1",
            Interpreter::Cmd => "cmd",
            Interpreter::GitBash | Interpreter::Wsl => "sh",
            Interpreter::Python => "py",
            Interpreter::Node => "js",
            Interpreter::AutoHotkey => "ahk",
            Interpreter::Custom => "txt",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Interpreter::PowerShell => "Windows PowerShell 5",
            Interpreter::Pwsh => "PowerShell 7",
            Interpreter::Cmd => "Command Prompt",
            Interpreter::GitBash => "Git Bash",
            Interpreter::Wsl => "WSL",
            Interpreter::Python => "Python",
            Interpreter::Node => "Node.js",
            Interpreter::AutoHotkey => "AutoHotkey",
            Interpreter::Custom => "Other program",
        }
    }
}

/// How the window of a started program is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowState {
    /// No window. The output of a run that is waited for is kept.
    #[default]
    Hidden,
    Minimized,
    Normal,
}

/// What happens when a button is pressed while it still runs from an earlier press.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Concurrency {
    /// The new press is answered "busy".
    #[default]
    Ignore,
    /// The new press waits its turn.
    Queue,
    /// The run in progress is stopped and the button starts again.
    Restart,
    /// Both run at the same time.
    Parallel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScriptSource {
    /// `text` holds the script.
    #[default]
    Inline,
    /// `file` names a script on this PC.
    File,
}

/// How a program or script is started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProcessOptions {
    /// Working directory; empty uses the user's home folder.
    pub cwd: String,
    /// Environment variables added to (or replacing) the ones the host has.
    pub env: BTreeMap<String, String>,
    /// How long it may run before it is stopped. Only applies when `wait` is on.
    pub timeout_ms: u32,
    /// Hidden, minimised or normal. A run with a window gets its own console and its output
    /// is not kept.
    pub window: WindowState,
    /// Wait for it to end before the next step. Off starts it and moves on.
    pub wait: bool,
    /// How many of its last output lines go to the log (hidden runs that are waited for).
    pub capture_lines: u8,
    /// Exit codes that count as success. Empty means 0 only.
    pub success_codes: Vec<i32>,
    /// Run as administrator. Always goes through the Windows permission prompt on this PC;
    /// the output of such a run is not kept.
    pub as_admin: bool,
}

impl ProcessOptions {
    pub fn succeeded(&self, exit_code: i64) -> bool {
        if self.success_codes.is_empty() {
            exit_code == 0
        } else {
            self.success_codes.iter().any(|code| *code as i64 == exit_code)
        }
    }
}

impl Default for ProcessOptions {
    fn default() -> Self {
        Self {
            cwd: String::new(),
            env: BTreeMap::new(),
            timeout_ms: DEFAULT_TIMEOUT_MS,
            window: WindowState::Hidden,
            wait: true,
            capture_lines: default_capture_lines(),
            success_codes: Vec::new(),
            as_admin: false,
        }
    }
}

/// One thing a button does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Step {
    /// A key combination (`Ctrl+Shift+Esc`) or several in a row separated by commas
    /// (`Ctrl+C, Alt+Tab, Ctrl+V`): each is pressed in order, held `hold_ms`, released in
    /// reverse, then `gap_ms` passes before the next.
    Keys {
        keys: String,
        #[serde(default = "default_hold_ms")]
        hold_ms: u32,
        #[serde(default = "default_gap_ms")]
        gap_ms: u32,
    },
    /// Types text, any Unicode, as if entered on the keyboard.
    Text {
        text: String,
        #[serde(default)]
        char_delay_ms: u32,
    },
    Mouse {
        #[serde(default)]
        action: MouseAction,
        #[serde(default)]
        button: MouseButton,
        #[serde(default = "default_amount")]
        amount: i32,
    },
    /// A media or system key.
    Media {
        #[serde(default)]
        key: MediaKey,
    },
    /// Opens a file, folder, app or web address the way double-clicking it would.
    Open { target: String },
    /// Runs a program with arguments.
    Run {
        program: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        options: ProcessOptions,
    },
    /// Runs a script: PowerShell, a batch file, or any interpreter the owner names.
    Script {
        #[serde(default)]
        interpreter: Interpreter,
        /// The interpreter program. Needed for `Interpreter::Custom`; for the others it
        /// replaces the one found on this PC.
        #[serde(default)]
        interpreter_path: String,
        /// PowerShell only: run the script file with `-ExecutionPolicy Bypass`, so that it
        /// runs where Windows is set not to run script files. Off leaves the policy of this
        /// PC in charge.
        #[serde(default)]
        bypass_policy: bool,
        /// Arguments for the interpreter itself, before the script file (`Custom` only).
        #[serde(default)]
        interpreter_args: Vec<String>,
        #[serde(default)]
        source: ScriptSource,
        /// The script, when `source` is inline.
        #[serde(default)]
        text: String,
        /// The script file, when `source` is a file.
        #[serde(default)]
        file: String,
        /// File extension an inline script is saved with for a custom interpreter, such as
        /// `py`. PowerShell and batch scripts use their own.
        #[serde(default)]
        extension: String,
        /// Arguments passed to the script.
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        options: ProcessOptions,
    },
    /// Waits.
    Delay { ms: u32 },
    /// Shows another page of this pad on the device.
    GoToPage { page: String },
    /// Runs `then` when the app in front matches, `otherwise` when it does not. `process` is
    /// the program's file name (`photoshop.exe`); `title_contains` a part of the window title.
    /// Both ignore case; an empty one matches anything, but not both may be empty.
    IfApp {
        #[serde(default)]
        process: String,
        #[serde(default)]
        title_contains: String,
        #[serde(default)]
        then: Vec<Step>,
        #[serde(default)]
        otherwise: Vec<Step>,
    },
}

impl Step {
    /// The step starts something that runs code of its own on this PC: a program, a script,
    /// or a file that is opened (which may be one). Web addresses and folders are not.
    pub fn runs_programs(&self) -> bool {
        match self {
            Step::Run { .. } | Step::Script { .. } => true,
            Step::Open { target } => !open_target_is_harmless(target),
            Step::IfApp { then, otherwise, .. } => then.iter().chain(otherwise).any(Step::runs_programs),
            _ => false,
        }
    }

    /// A few words for logs and the interface.
    pub fn summary(&self) -> String {
        match self {
            Step::Keys { keys, .. } => format!("keys {keys}"),
            Step::Text { text, .. } => format!("type {} character(s)", text.chars().count()),
            Step::Mouse { action, button, amount } => match action {
                MouseAction::Click => format!("{button:?} click").to_lowercase(),
                MouseAction::DoubleClick => format!("{button:?} double click").to_lowercase(),
                MouseAction::Scroll => format!("scroll {amount}"),
                MouseAction::ScrollHorizontal => format!("scroll sideways {amount}"),
            },
            Step::Media { key } => format!("{key:?} key"),
            Step::Open { target } => format!("open {target}"),
            Step::Run { program, .. } => format!("run {program}"),
            Step::Script { interpreter, source, file, .. } => match source {
                ScriptSource::Inline => format!("{interpreter:?} script"),
                ScriptSource::File => format!("{interpreter:?} script {file}"),
            },
            Step::Delay { ms } => format!("wait {ms} ms"),
            Step::GoToPage { page } => format!("go to page {page}"),
            Step::IfApp { process, title_contains, .. } => {
                format!("if the app in front is {}", if process.is_empty() { title_contains } else { process })
            }
        }
    }
}

/// A web address, or a folder that exists: opening it runs nothing of the owner's.
pub fn open_target_is_harmless(target: &str) -> bool {
    let trimmed = target.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return true;
    }
    !trimmed.is_empty() && Path::new(trimmed).is_dir()
}

/// The second state of a toggle button: what it shows and does while it is "on".
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Toggle {
    pub label: String,
    pub icon: String,
    /// Empty keeps the button's colour.
    pub color: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Button {
    /// The action id a device sends when the button is pressed. Unique among all pads.
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default = "default_color")]
    pub color: String,
    /// Width and height in grid cells.
    #[serde(default = "default_cell")]
    pub w: u8,
    #[serde(default = "default_cell")]
    pub h: u8,
    #[serde(default)]
    pub steps: Vec<Step>,
    /// Repeat while held: the device presses again this often for as long as the button is
    /// held down. `None` runs the steps once per press.
    #[serde(default)]
    pub repeat_ms: Option<u32>,
    /// A button with two states. The first press runs `steps` and shows the toggle's label;
    /// the next runs the toggle's steps and shows the button's label again.
    #[serde(default)]
    pub toggle: Option<Toggle>,
    /// What a press does while the button still runs.
    #[serde(default)]
    pub concurrency: Concurrency,
    /// "Ask on this PC before running": a press from a device waits until the owner allows
    /// it in the host app.
    #[serde(default)]
    pub confirm: bool,
}

impl Button {
    pub fn runs_programs(&self) -> bool {
        self.steps.iter().any(Step::runs_programs)
            || self.toggle.as_ref().is_some_and(|toggle| toggle.steps.iter().any(Step::runs_programs))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Page {
    pub id: String,
    pub name: String,
    pub buttons: Vec<Button>,
}

/// "While this app is in front, show this page."
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppRule {
    /// Program file name, such as `photoshop.exe`. Case is ignored.
    pub process: String,
    /// Part of the window title. Case is ignored.
    pub title_contains: String,
    /// Id of the page to show.
    pub page: String,
}

impl AppRule {
    pub fn matches(&self, app: &ForegroundApp) -> bool {
        app_matches(&self.process, &self.title_contains, app)
    }
}

/// The window in front: its program's file name and its title.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ForegroundApp {
    pub process: String,
    pub title: String,
}

/// Whether the app in front is the one a rule or an "if" step names.
pub fn app_matches(process: &str, title_contains: &str, app: &ForegroundApp) -> bool {
    let process = process.trim();
    let title = title_contains.trim();
    if process.is_empty() && title.is_empty() {
        return false;
    }
    let process_ok = process.is_empty() || {
        let wanted = process.to_lowercase();
        let actual = app.process.to_lowercase();
        actual == wanted || actual.strip_suffix(".exe") == Some(wanted.as_str())
    };
    process_ok && (title.is_empty() || app.title.to_lowercase().contains(&title.to_lowercase()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pad {
    pub id: String,
    pub name: String,
    /// Columns of the grid the pad is designed on. A hint for the device.
    #[serde(default = "default_columns")]
    pub columns: u8,
    #[serde(default)]
    pub pages: Vec<Page>,
    /// The first rule that matches the app in front decides the page a device shows.
    #[serde(default)]
    pub app_rules: Vec<AppRule>,
}

/// What one device may do, where it differs from the defaults.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DeviceMacros {
    /// "Macros / host actions" for this device. `None` follows the default.
    pub enabled: Option<bool>,
    /// The pads this device gets. `None` follows the default pads.
    pub pads: Option<Vec<String>>,
}

impl DeviceMacros {
    pub fn is_empty(&self) -> bool {
        self.enabled.is_none() && self.pads.is_none()
    }
}

/// Everything in `macros.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MacroConfig {
    pub version: u32,
    /// The remote input kind "Macros / host actions": devices may press host-defined
    /// buttons. Off until the owner turns it on. A device can have its own value.
    pub enabled: bool,
    /// "Allow devices to run scripts on this PC": buttons whose steps run a program or a
    /// script (or open a file) work from a device only while this is on.
    pub allow_scripts: bool,
    /// The pads of every device that has no list of its own.
    pub default_pads: Vec<String>,
    /// Per device (registry id): its own switch and its own pads.
    pub devices: BTreeMap<String, DeviceMacros>,
    pub pads: Vec<Pad>,
}

impl Default for MacroConfig {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            enabled: false,
            allow_scripts: false,
            default_pads: Vec::new(),
            devices: BTreeMap::new(),
            pads: Vec::new(),
        }
    }
}

/// Something wrong with a configuration: where, and what.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    /// Where, in words: `Pad "Editing", page "Main", button "Build", step 2`.
    pub place: String,
    pub message: String,
}

/// A button together with where it lives.
#[derive(Debug, Clone, Copy)]
pub struct Located<'a> {
    pub pad: &'a Pad,
    pub page: &'a Page,
    pub button: &'a Button,
}

// ---------------------------------------------------------------------------------------------
// Key names
// ---------------------------------------------------------------------------------------------

/// The Android keycode of a key name, as the device's own macro pad names keys. The host's
/// keyboard injector takes these codes.
pub fn key_code(name: &str) -> Option<i32> {
    let name = name.trim().to_ascii_lowercase();
    let code = match name.as_str() {
        "ctrl" | "control" => 113,
        "rctrl" => 114,
        "shift" => 59,
        "rshift" => 60,
        "alt" => 57,
        "altgr" => 58,
        "win" | "meta" | "super" => 117,
        "rwin" => 118,
        "enter" | "return" => 66,
        "tab" => 61,
        "esc" | "escape" => 111,
        "space" => 62,
        "backspace" => 67,
        "del" | "delete" => 112,
        "ins" | "insert" => 124,
        "home" => 122,
        "end" => 123,
        "pgup" | "pageup" => 92,
        "pgdn" | "pagedown" => 93,
        "up" => 19,
        "down" => 20,
        "left" => 21,
        "right" => 22,
        "prtsc" | "printscreen" => 120,
        "menu" => 82,
        "caps" | "capslock" => 115,
        "scrolllock" => 116,
        "numlock" => 143,
        "pause" => 121,
        "volup" => 24,
        "voldown" => 25,
        "mute" => 164,
        "playpause" | "play" => 85,
        "next" => 87,
        "prev" | "previous" => 88,
        "stop" => 86,
        "minus" | "-" => 69,
        "equals" | "=" | "plus" => 70,
        "comma" => 55,
        "period" | "." => 56,
        "slash" | "/" => 76,
        "backslash" | "\\" => 73,
        "semicolon" | ";" => 74,
        "quote" | "'" => 75,
        "grave" | "`" => 68,
        "[" => 71,
        "]" => 72,
        _ => {
            let bytes = name.as_bytes();
            match bytes {
                [letter @ b'a'..=b'z'] => 29 + (letter - b'a') as i32,
                [digit @ b'0'..=b'9'] => 7 + (digit - b'0') as i32,
                [b'f', rest @ ..] => match std::str::from_utf8(rest).ok()?.parse::<i32>().ok()? {
                    number @ 1..=12 => 130 + number,
                    _ => return None,
                },
                [b'n', b'u', b'm', digit @ b'0'..=b'9'] => 144 + (digit - b'0') as i32,
                _ => return None,
            }
        }
    };
    Some(code)
}

/// Reads a shortcut the way the device's macro pad does: combinations separated by commas,
/// keys inside one joined by `+`. Returns the keycodes of each combination, or which key name
/// is not known. Blank text is no combinations.
pub fn parse_keys(text: &str) -> Result<Vec<Vec<i32>>, String> {
    let mut combos = Vec::new();
    for raw_combo in text.split(',') {
        let combo = raw_combo.trim();
        if combo.is_empty() {
            continue;
        }
        let mut codes = Vec::new();
        for raw_key in combo.split('+') {
            let key = raw_key.trim();
            if key.is_empty() {
                return Err(format!("\"{combo}\" has an empty key. Write \"plus\" for the + key."));
            }
            codes.push(key_code(key).ok_or_else(|| format!("\"{key}\" is not a key name."))?);
        }
        combos.push(codes);
    }
    Ok(combos)
}

// ---------------------------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------------------------

/// Characters `cmd.exe` gives a meaning of its own. A batch file's path and arguments may not
/// contain them, because there is no way to pass them to it unchanged.
pub const CMD_UNSAFE: &[char] = &['"', '%', '^', '&', '|', '<', '>', '!', '\r', '\n'];

fn has_control(text: &str) -> bool {
    text.chars().any(|c| c.is_control() && c != '\t' && c != '\n' && c != '\r')
}

fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 64
}

/// A file path is a batch file by its extension.
pub fn is_batch_file(path: &str) -> bool {
    let lower = path.trim().to_ascii_lowercase();
    lower.ends_with(".cmd") || lower.ends_with(".bat")
}

struct Checker {
    issues: Vec<Issue>,
}

impl Checker {
    fn add(&mut self, place: &str, message: impl Into<String>) {
        // Enough to act on; a broken import cannot produce an endless list.
        if self.issues.len() < 50 {
            self.issues.push(Issue { place: place.to_string(), message: message.into() });
        }
    }

    fn name(&mut self, place: &str, what: &str, name: &str, max: usize) {
        if name.trim().is_empty() {
            self.add(place, format!("{what} needs a name."));
        } else if name.chars().count() > max {
            self.add(place, format!("{what} name is longer than {max} characters."));
        } else if has_control(name) || name.contains(['\n', '\r']) {
            self.add(place, format!("{what} name contains a character that cannot be shown."));
        }
    }

    fn process_options(&mut self, place: &str, options: &ProcessOptions) {
        if !(MIN_TIMEOUT_MS..=MAX_TIMEOUT_MS).contains(&options.timeout_ms) {
            self.add(place, format!("The time limit must be between {MIN_TIMEOUT_MS} ms and {} minutes.", MAX_TIMEOUT_MS / 60_000));
        }
        if options.capture_lines > MAX_CAPTURE_LINES {
            self.add(place, format!("At most {MAX_CAPTURE_LINES} output lines are kept."));
        }
        if options.success_codes.len() > 16 {
            self.add(place, "At most 16 exit codes can count as success.");
        }
        if options.env.len() > MAX_ENV {
            self.add(place, format!("At most {MAX_ENV} environment variables can be added."));
        }
        for (name, value) in &options.env {
            if !valid_env_name(name) {
                self.add(place, format!("\"{name}\" is not a usable environment variable name (letters, digits and _, not starting with a digit)."));
            }
            if value.contains('\0') || value.chars().count() > MAX_ARG_CHARS {
                self.add(place, format!("The value of {name} is too long or contains a character that cannot be passed."));
            }
        }
        if options.cwd.contains('\0') || options.cwd.chars().count() > MAX_ARG_CHARS {
            self.add(place, "The working folder is too long or contains a character that cannot be passed.");
        }
    }

    fn args(&mut self, place: &str, args: &[String], for_batch: bool) {
        if args.len() > MAX_ARGS {
            self.add(place, format!("At most {MAX_ARGS} arguments."));
        }
        for arg in args {
            if arg.contains('\0') || arg.chars().count() > MAX_ARG_CHARS {
                self.add(place, "An argument is too long or contains a character that cannot be passed.");
            } else if for_batch && arg.contains(CMD_UNSAFE) {
                self.add(
                    place,
                    format!("The argument \"{arg}\" contains a character a batch file cannot be given unchanged (one of \" % ^ & | < > !). Use PowerShell for this, or remove it."),
                );
            }
        }
    }

    fn steps(&mut self, place: &str, steps: &[Step], pad: &Pad, depth: usize, budget: &mut usize) {
        for (index, step) in steps.iter().enumerate() {
            let place = format!("{place}, step {}", index + 1);
            let place = place.as_str();
            if *budget == 0 {
                self.add(place, format!("A button can have at most {MAX_STEPS} steps."));
                return;
            }
            *budget -= 1;
            match step {
                Step::Keys { keys, hold_ms, gap_ms } => {
                    match parse_keys(keys) {
                        Ok(combos) if combos.is_empty() => self.add(place, "No keys are given."),
                        Ok(_) => {}
                        Err(message) => self.add(place, message),
                    }
                    if *hold_ms > 5_000 || *gap_ms > 5_000 {
                        self.add(place, "Hold and gap times are at most 5000 ms.");
                    }
                }
                Step::Text { text, char_delay_ms } => {
                    if text.is_empty() {
                        self.add(place, "No text is given.");
                    } else if text.chars().count() > MAX_TEXT_CHARS {
                        self.add(place, format!("The text is longer than {MAX_TEXT_CHARS} characters."));
                    }
                    if *char_delay_ms > 1_000 {
                        self.add(place, "The delay between characters is at most 1000 ms.");
                    }
                }
                Step::Mouse { action, amount, .. } => {
                    if matches!(action, MouseAction::Scroll | MouseAction::ScrollHorizontal) && (*amount == 0 || amount.abs() > 100) {
                        self.add(place, "Scroll by 1 to 100 notches (negative for the other direction).");
                    }
                }
                Step::Media { .. } => {}
                Step::Open { target } => {
                    if target.trim().is_empty() {
                        self.add(place, "Nothing to open is given.");
                    } else if target.chars().count() > MAX_ARG_CHARS || has_control(target) || target.contains(['\n', '\r']) {
                        self.add(place, "What to open is too long or contains a character that cannot be passed.");
                    }
                }
                Step::Run { program, args, options } => {
                    if program.trim().is_empty() {
                        self.add(place, "No program is given.");
                    } else if program.contains('\0') || program.chars().count() > MAX_ARG_CHARS {
                        self.add(place, "The program path is too long or contains a character that cannot be passed.");
                    } else if is_batch_file(program) && program.contains(CMD_UNSAFE) {
                        self.add(place, "The path of a batch file may not contain \" % ^ & | < > or !.");
                    }
                    self.args(place, args, is_batch_file(program));
                    self.process_options(place, options);
                }
                Step::Script { interpreter, interpreter_path, interpreter_args, source, text, file, extension, args, options, .. } => {
                    if options.as_admin {
                        self.add(place, "Run as administrator is for programs. Start the interpreter as a program to run a script that way.");
                    }
                    match source {
                        ScriptSource::Inline => {
                            if text.trim().is_empty() {
                                self.add(place, "The script is empty.");
                            } else if text.len() > MAX_SCRIPT_BYTES {
                                self.add(place, format!("The script is larger than {} KB. Keep it in a file instead.", MAX_SCRIPT_BYTES / 1024));
                            } else if text.contains('\0') {
                                self.add(place, "The script contains a character that cannot be saved.");
                            }
                        }
                        ScriptSource::File => {
                            if file.trim().is_empty() {
                                self.add(place, "No script file is given.");
                            } else if file.contains('\0') || file.chars().count() > MAX_ARG_CHARS {
                                self.add(place, "The script file path is too long or contains a character that cannot be passed.");
                            } else if *interpreter == Interpreter::Cmd && file.contains(CMD_UNSAFE) {
                                self.add(place, "The path of a batch file may not contain \" % ^ & | < > or !.");
                            }
                        }
                    }
                    if interpreter_path.contains(['\0', '"']) || is_batch_file(interpreter_path) {
                        self.add(place, "The interpreter must be a program, not a batch file.");
                    }
                    if *interpreter == Interpreter::Custom {
                        if interpreter_path.trim().is_empty() {
                            self.add(place, "No interpreter program is given.");
                        }
                        self.args(place, interpreter_args, false);
                        if !extension.chars().all(|c| c.is_ascii_alphanumeric()) || extension.len() > 12 {
                            self.add(place, "The file extension may only have letters and digits (for example py).");
                        }
                    }
                    self.args(place, args, *interpreter == Interpreter::Cmd);
                    self.process_options(place, options);
                }
                Step::Delay { ms } => {
                    if *ms == 0 || *ms > MAX_DELAY_MS {
                        self.add(place, format!("Wait between 1 and {MAX_DELAY_MS} ms."));
                    }
                }
                Step::GoToPage { page } => {
                    if !pad.pages.iter().any(|candidate| candidate.id == *page) {
                        self.add(place, "The page to go to does not exist in this pad.");
                    }
                }
                Step::IfApp { process, title_contains, then, otherwise } => {
                    if process.trim().is_empty() && title_contains.trim().is_empty() {
                        self.add(place, "Name the app: its program file (for example code.exe) or part of its window title.");
                    }
                    if depth + 1 > MAX_NESTING {
                        self.add(place, format!("\"If the app in front is\" can be nested {MAX_NESTING} deep at most."));
                    } else {
                        self.steps(&format!("{place} (then)"), then, pad, depth + 1, budget);
                        self.steps(&format!("{place} (otherwise)"), otherwise, pad, depth + 1, budget);
                    }
                }
            }
        }
    }
}

impl MacroConfig {
    /// Every button with its pad and page, in order.
    pub fn buttons(&self) -> impl Iterator<Item = Located<'_>> {
        self.pads.iter().flat_map(|pad| {
            pad.pages
                .iter()
                .flat_map(move |page| page.buttons.iter().map(move |button| Located { pad, page, button }))
        })
    }

    /// The button with this action id.
    pub fn find_button(&self, action_id: &str) -> Option<Located<'_>> {
        self.buttons().find(|located| located.button.id == action_id)
    }

    pub fn pad(&self, pad_id: &str) -> Option<&Pad> {
        self.pads.iter().find(|pad| pad.id == pad_id)
    }

    /// The pads a device gets: its own list, else the default pads. Only pads that exist.
    pub fn pads_for(&self, device_id: &str) -> Vec<&str> {
        let wanted = self
            .devices
            .get(device_id)
            .and_then(|device| device.pads.as_ref())
            .unwrap_or(&self.default_pads);
        let mut seen = BTreeSet::new();
        wanted
            .iter()
            .map(String::as_str)
            .filter(|id| self.pad(id).is_some() && seen.insert(*id))
            .collect()
    }

    /// "Macros / host actions" for a device: its own value, else the default. The master
    /// switch of remote input is checked by the caller.
    pub fn enabled_for(&self, device_id: &str) -> bool {
        self.devices
            .get(device_id)
            .and_then(|device| device.enabled)
            .unwrap_or(self.enabled)
    }

    /// Tidies what does not need the owner's attention: names trimmed, lists without
    /// repeats or pads that are gone, empty device entries dropped.
    pub fn cleaned(mut self) -> Self {
        self.version = CONFIG_VERSION;
        for pad in &mut self.pads {
            pad.name = pad.name.trim().to_string();
            for page in &mut pad.pages {
                page.name = page.name.trim().to_string();
                for button in &mut page.buttons {
                    button.label = button.label.trim().to_string();
                }
            }
        }
        let known: BTreeSet<String> = self.pads.iter().map(|pad| pad.id.clone()).collect();
        let tidy = |list: &mut Vec<String>| {
            let mut seen = BTreeSet::new();
            list.retain(|id| known.contains(id) && seen.insert(id.clone()));
        };
        tidy(&mut self.default_pads);
        for device in self.devices.values_mut() {
            if let Some(pads) = device.pads.as_mut() {
                tidy(pads);
            }
        }
        self.devices.retain(|_, device| !device.is_empty());
        self
    }

    /// Everything that keeps the configuration from being saved, in order. Empty when it is
    /// sound.
    pub fn validate(&self) -> Vec<Issue> {
        let mut checker = Checker { issues: Vec::new() };
        if self.pads.len() > MAX_PADS {
            checker.add("Pads", format!("At most {MAX_PADS} pads."));
        }
        let mut pad_ids = BTreeSet::new();
        let mut action_ids = BTreeSet::new();
        for pad in &self.pads {
            let pad_place = format!("Pad \"{}\"", pad.name);
            checker.name(&pad_place, "The pad", &pad.name, MAX_NAME_CHARS);
            if !is_valid_action_id(&pad.id) {
                checker.add(&pad_place, "The pad's id may only have letters, digits, _ and - (1 to 64).");
            } else if !pad_ids.insert(pad.id.as_str()) {
                checker.add(&pad_place, "Two pads have the same id.");
            }
            if !(2..=12).contains(&pad.columns) {
                checker.add(&pad_place, "A pad has 2 to 12 columns.");
            }
            if pad.pages.is_empty() {
                checker.add(&pad_place, "A pad needs at least one page.");
            }
            if pad.pages.len() > MAX_PAGES {
                checker.add(&pad_place, format!("At most {MAX_PAGES} pages in a pad."));
            }
            let mut page_ids = BTreeSet::new();
            let mut page_names = BTreeSet::new();
            for page in &pad.pages {
                let page_place = format!("{pad_place}, page \"{}\"", page.name);
                checker.name(&page_place, "The page", &page.name, MAX_NAME_CHARS);
                if !is_valid_action_id(&page.id) {
                    checker.add(&page_place, "The page's id may only have letters, digits, _ and - (1 to 64).");
                } else if !page_ids.insert(page.id.as_str()) {
                    checker.add(&page_place, "Two pages of this pad have the same id.");
                }
                if !page_names.insert(page.name.trim().to_lowercase()) {
                    checker.add(&page_place, "Two pages of this pad have the same name.");
                }
                if page.buttons.len() > MAX_BUTTONS_PER_PAGE {
                    checker.add(&page_place, format!("At most {MAX_BUTTONS_PER_PAGE} buttons on a page."));
                }
                for button in &page.buttons {
                    let place = format!("{page_place}, button \"{}\"", button.label);
                    let place = place.as_str();
                    if !is_valid_action_id(&button.id) {
                        checker.add(place, "The button's id may only have letters, digits, _ and - (1 to 64).");
                    } else if !action_ids.insert(button.id.as_str()) {
                        checker.add(place, format!("The id \"{}\" is used by more than one button.", button.id));
                    }
                    checker.name(place, "The button", &button.label, MAX_LABEL_CHARS);
                    if !button.icon.is_empty() && !ICONS.contains(&button.icon.as_str()) {
                        checker.add(place, format!("\"{}\" is not one of the built-in icons.", button.icon));
                    }
                    if !COLORS.contains(&button.color.as_str()) {
                        checker.add(place, format!("\"{}\" is not one of the button colours.", button.color));
                    }
                    if !(1..=4).contains(&button.w) || !(1..=4).contains(&button.h) {
                        checker.add(place, "A button is 1 to 4 cells wide and high.");
                    } else if button.w > pad.columns {
                        checker.add(place, "The button is wider than the pad.");
                    }
                    let mut budget = MAX_STEPS;
                    checker.steps(place, &button.steps, pad, 0, &mut budget);
                    if let Some(toggle) = &button.toggle {
                        let toggle_place = format!("{place}, second state");
                        checker.name(&toggle_place, "The second state", &toggle.label, MAX_LABEL_CHARS);
                        if !toggle.icon.is_empty() && !ICONS.contains(&toggle.icon.as_str()) {
                            checker.add(&toggle_place, format!("\"{}\" is not one of the built-in icons.", toggle.icon));
                        }
                        if !toggle.color.is_empty() && !COLORS.contains(&toggle.color.as_str()) {
                            checker.add(&toggle_place, format!("\"{}\" is not one of the button colours.", toggle.color));
                        }
                        let mut budget = MAX_STEPS;
                        checker.steps(&toggle_place, &toggle.steps, pad, 0, &mut budget);
                    }
                    if let Some(repeat_ms) = button.repeat_ms {
                        if !(MIN_REPEAT_MS..=MAX_REPEAT_MS).contains(&repeat_ms) {
                            checker.add(place, format!("Repeat while held every {MIN_REPEAT_MS} to {MAX_REPEAT_MS} ms."));
                        }
                        if button.runs_programs() {
                            checker.add(place, "Repeat while held cannot be used on a button that runs a program or a script.");
                        }
                        if button.toggle.is_some() {
                            checker.add(place, "A button either repeats while held or has two states, not both.");
                        }
                    }
                }
            }
            for (index, rule) in pad.app_rules.iter().enumerate() {
                let place = format!("{pad_place}, app rule {}", index + 1);
                if rule.process.trim().is_empty() && rule.title_contains.trim().is_empty() {
                    checker.add(&place, "Name the app: its program file (for example code.exe) or part of its window title.");
                }
                if !pad.pages.iter().any(|page| page.id == rule.page) {
                    checker.add(&place, "The page to show does not exist in this pad.");
                }
            }
            if pad.app_rules.len() > 32 {
                checker.add(&pad_place, "At most 32 app rules in a pad.");
            }
        }
        for device_id in self.devices.keys() {
            if device_id.is_empty() || device_id.len() > 128 {
                checker.add("Devices", "A device entry has no usable id.");
            }
        }
        checker.issues
    }
}

/// Issues as one text, for a command error.
pub fn issues_text(issues: &[Issue]) -> String {
    issues
        .iter()
        .map(|issue| format!("{}: {}", issue.place, issue.message))
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------------------------------
// Ids
// ---------------------------------------------------------------------------------------------

/// A new random id of ten characters from `[A-Za-z0-9]`, with a prefix that says what it
/// names (`b` button, `p` pad, `g` page).
pub fn new_id(prefix: char) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let mut bytes = [0u8; 10];
    if getrandom::fill(&mut bytes).is_err() {
        // No system randomness: time and a counter are unique enough for a local list.
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let mut value = crate::device_store::now_ms()
            ^ (COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed) << 40)
            ^ ((std::process::id() as u64) << 20);
        for byte in &mut bytes {
            value = value.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(23) ^ 0xBF58_476D_1CE4_E5B9;
            *byte = (value >> 32) as u8;
        }
    }
    let mut id = String::with_capacity(12);
    id.push(prefix);
    id.push('_');
    id.extend(bytes.iter().map(|byte| ALPHABET[*byte as usize % ALPHABET.len()] as char));
    id
}

// ---------------------------------------------------------------------------------------------
// Import and export
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PadFile {
    format: String,
    version: u32,
    pads: Vec<Pad>,
}

/// Pads as a JSON file others can import. Assignments and switches are not part of it.
pub fn export_pads(config: &MacroConfig, pad_ids: &[String]) -> Result<String, String> {
    let pads: Vec<Pad> = config
        .pads
        .iter()
        .filter(|pad| pad_ids.is_empty() || pad_ids.contains(&pad.id))
        .cloned()
        .collect();
    if pads.is_empty() {
        return Err("There is no pad to export.".to_string());
    }
    serde_json::to_string_pretty(&PadFile { format: EXPORT_FORMAT.to_string(), version: CONFIG_VERSION, pads })
        .map_err(|err| format!("The pads could not be prepared for export: {err}"))
}

/// What an import added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    /// Ids of the pads that were added, as they are now.
    pub pad_ids: Vec<String>,
    pub buttons: usize,
    /// Buttons among them that run a program or a script.
    pub buttons_running_programs: usize,
}

/// Adds the pads of an exported file to `config`. Ids that are already in use (pads, pages
/// across the file, buttons) get new ones, and a name that is taken gets a number. Imported
/// pads are not assigned to any device: the owner looks at them first.
pub fn import_pads(config: &MacroConfig, text: &str) -> Result<(MacroConfig, ImportSummary), String> {
    let file: PadFile = serde_json::from_str(text).map_err(|err| format!("This is not a macro pad file: {err}"))?;
    if file.format != EXPORT_FORMAT {
        return Err("This is not a macro pad file (its format is not known).".to_string());
    }
    if file.version > CONFIG_VERSION {
        return Err("This macro pad file was written by a newer version of UberDisplay.".to_string());
    }
    if file.pads.is_empty() {
        return Err("The file has no pads.".to_string());
    }
    let mut next = config.clone();
    let mut pad_ids: BTreeSet<String> = next.pads.iter().map(|pad| pad.id.clone()).collect();
    let mut action_ids: BTreeSet<String> = next.buttons().map(|located| located.button.id.clone()).collect();
    let mut summary = ImportSummary { pad_ids: Vec::new(), buttons: 0, buttons_running_programs: 0 };
    for mut pad in file.pads {
        if !is_valid_action_id(&pad.id) || !pad_ids.insert(pad.id.clone()) {
            pad.id = new_id('p');
            pad_ids.insert(pad.id.clone());
        }
        let base = pad.name.trim().to_string();
        let mut number = 2;
        while next.pads.iter().any(|existing| existing.name.eq_ignore_ascii_case(pad.name.trim())) {
            pad.name = format!("{base} ({number})");
            number += 1;
        }
        for page in &mut pad.pages {
            for button in &mut page.buttons {
                if !is_valid_action_id(&button.id) || !action_ids.insert(button.id.clone()) {
                    button.id = new_id('b');
                    action_ids.insert(button.id.clone());
                }
                summary.buttons += 1;
                if button.runs_programs() {
                    summary.buttons_running_programs += 1;
                }
            }
        }
        summary.pad_ids.push(pad.id.clone());
        next.pads.push(pad);
    }
    let next = next.cleaned();
    let issues = next.validate();
    if !issues.is_empty() {
        return Err(format!("The file cannot be imported. {}", issues_text(&issues)));
    }
    Ok((next, summary))
}

// ---------------------------------------------------------------------------------------------
// What a device is told
// ---------------------------------------------------------------------------------------------

/// The device's own default pad, as its app ships it. Used only when a profile has to be
/// made for a device that has none yet, so that its pad keeps the buttons it already shows.
const DEVICE_DEFAULT_PAD: [(&str, &str, &str); 18] = [
    ("Copy", "Ctrl+C", "accent"),
    ("Paste", "Ctrl+V", "accent"),
    ("Cut", "Ctrl+X", "accent"),
    ("Undo", "Ctrl+Z", "gold"),
    ("Redo", "Ctrl+Y", "gold"),
    ("Save", "Ctrl+S", "ok"),
    ("Select all", "Ctrl+A", "plain"),
    ("Find", "Ctrl+F", "plain"),
    ("Switch app", "Alt+Tab", "plain"),
    ("Desktop", "Win+D", "plain"),
    ("Snip", "Win+Shift+S", "plain"),
    ("Lock", "Win+L", "danger"),
    ("Play / pause", "PlayPause", "plain"),
    ("Previous", "Prev", "plain"),
    ("Next", "Next", "plain"),
    ("Mute", "Mute", "plain"),
    ("Volume \u{2212}", "VolDown", "plain"),
    ("Volume +", "VolUp", "plain"),
];

/// One pad as a device is to receive it: `devices` restricts it to those device ids
/// (`DeviceInfo.deviceId` as 32 hex digits) when the profile it travels in is shared with
/// devices that do not get the pad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PadForDevices<'a> {
    pub pad_id: &'a str,
    pub devices: Option<Vec<String>>,
}

/// The host-defined buttons of the given pads in the shape they have inside the `macros`
/// array of a device's settings profile. Nothing a button does is in here: no steps, no
/// command, no script, no path.
pub fn device_buttons(config: &MacroConfig, pads: &[PadForDevices<'_>]) -> Vec<Value> {
    let mut out = Vec::new();
    for entry in pads {
        let Some(pad) = config.pad(entry.pad_id) else {
            continue;
        };
        for page in &pad.pages {
            for button in &page.buttons {
                let mut item = json!({
                    "label": button.label,
                    // Empty on purpose: an app that does not know host actions drops a
                    // button without keys instead of showing one it cannot run.
                    "keys": "",
                    "color": button.color,
                    "hostAction": button.id,
                    "icon": button.icon,
                    "group": pad.name,
                    "page": page.name,
                    "w": button.w,
                    "h": button.h,
                    "columns": pad.columns,
                });
                if let Some(repeat_ms) = button.repeat_ms {
                    item["repeatMs"] = json!(repeat_ms);
                }
                if let Some(toggle) = &button.toggle {
                    item["altLabel"] = json!(toggle.label);
                    item["altIcon"] = json!(if toggle.icon.is_empty() { &button.icon } else { &toggle.icon });
                    item["altColor"] = json!(if toggle.color.is_empty() { &button.color } else { &toggle.color });
                }
                if let Some(devices) = &entry.devices {
                    item["devices"] = json!(devices);
                }
                out.push(item);
            }
        }
    }
    out
}

fn is_host_button(item: &Value) -> bool {
    item.get("hostAction").and_then(Value::as_str).is_some_and(|id| !id.is_empty())
}

/// The host-defined buttons a profile document carries, in order.
pub fn host_buttons_in_profile(blob: &str) -> Vec<Value> {
    serde_json::from_str::<Value>(blob)
        .ok()
        .and_then(|document| document.get("macros").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(is_host_button)
        .collect()
}

/// A profile document with its host-defined buttons replaced by `host_buttons`. Everything
/// else in it is kept as it is: the settings, and the buttons the device's owner made on the
/// device (they come first, the host-defined ones after them). Without a document one is
/// made that changes no setting and holds the device app's default pad.
pub fn merge_into_profile(blob: Option<&str>, host_buttons: &[Value]) -> Result<String, String> {
    let mut document = match blob {
        Some(blob) => serde_json::from_str::<Value>(blob).map_err(|err| format!("The stored settings profile is not readable: {err}"))?,
        None => json!({
            "format": "uberdisplay-settings",
            "version": 1,
            "settings": {},
            "macros": DEVICE_DEFAULT_PAD
                .iter()
                .map(|(label, keys, color)| json!({ "label": label, "keys": keys, "color": color }))
                .collect::<Vec<_>>(),
        }),
    };
    let root = document
        .as_object_mut()
        .ok_or_else(|| "The stored settings profile is not a settings document.".to_string())?;
    let mut macros: Vec<Value> = match root.get("macros") {
        Some(Value::Array(items)) => items.iter().filter(|item| !is_host_button(item)).cloned().collect(),
        // A document without a pad leaves the device's pad alone; so the host cannot add to it.
        _ if blob.is_some() && !host_buttons.is_empty() => {
            return Err("The stored settings profile has no macro pad to add the buttons to. Change the macro pad on the device once, then send again.".to_string())
        }
        _ => Vec::new(),
    };
    macros.extend(host_buttons.iter().cloned());
    root.insert("macros".to_string(), Value::Array(macros));
    serde_json::to_string(&document).map_err(|err| format!("The settings profile could not be written: {err}"))
}

// ---------------------------------------------------------------------------------------------
// The saved configuration
// ---------------------------------------------------------------------------------------------

struct Store {
    path: Option<PathBuf>,
    config: MacroConfig,
    /// Grows with every change, so readers can tell whether what they hold is current.
    revision: u64,
}

static STORE: OnceLock<Mutex<Store>> = OnceLock::new();

fn store() -> &'static Mutex<Store> {
    STORE.get_or_init(|| Mutex::new(Store { path: None, config: MacroConfig::default(), revision: 0 }))
}

/// Reads `macros.json` from `dir`. A missing file is an empty configuration with everything
/// off; so is one that cannot be read, which is moved aside (`macros.json.corrupt`) and
/// reported.
pub fn load_from(dir: &Path) -> MacroConfig {
    crate::store_io::load_json::<MacroConfig>("Macros", &dir.join(MACROS_FILE)).cleaned()
}

/// Points the configuration at the app data folder and loads it. Until this runs it is empty
/// and lives in memory only (the command line tools never call it).
pub fn init(dir: &Path) {
    let config = load_from(dir);
    let mut guard = store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.path = Some(dir.join(MACROS_FILE));
    guard.config = config;
    guard.revision += 1;
}

/// The configuration in use.
pub fn config() -> MacroConfig {
    store().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).config.clone()
}

pub fn revision() -> u64 {
    store().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).revision
}

/// Checks, saves and adopts a configuration. Nothing changes when it is not sound or cannot
/// be saved.
pub fn set_config(config: MacroConfig) -> Result<MacroConfig, String> {
    let config = config.cleaned();
    let issues = config.validate();
    if !issues.is_empty() {
        return Err(format!("Invalid macros. {}", issues_text(&issues)));
    }
    let mut guard = store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(path) = &guard.path {
        // Saved first: when the save fails the configuration in use stays what it was.
        crate::store_io::save_json(path, &config)?;
    }
    guard.config = config.clone();
    guard.revision += 1;
    Ok(config)
}

/// Replaces the configuration in memory only, unchecked. For the command line tools and tests.
pub fn set_config_unsaved(config: MacroConfig) {
    let mut guard = store().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.config = config;
    guard.revision += 1;
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    pub(crate) fn button(id: &str, label: &str, steps: Vec<Step>) -> Button {
        Button {
            id: id.to_string(),
            label: label.to_string(),
            icon: String::new(),
            color: "plain".to_string(),
            w: 1,
            h: 1,
            steps,
            repeat_ms: None,
            toggle: None,
            concurrency: Concurrency::Ignore,
            confirm: false,
        }
    }

    pub(crate) fn pad(id: &str, name: &str, buttons: Vec<Button>) -> Pad {
        Pad {
            id: id.to_string(),
            name: name.to_string(),
            columns: 4,
            pages: vec![Page { id: format!("{id}-main"), name: "Main".to_string(), buttons }],
            app_rules: Vec::new(),
        }
    }

    pub(crate) fn keys(text: &str) -> Step {
        Step::Keys { keys: text.to_string(), hold_ms: 25, gap_ms: 35 }
    }

    pub(crate) fn script(text: &str) -> Step {
        Step::Script {
            interpreter: Interpreter::PowerShell,
            interpreter_path: String::new(),
            bypass_policy: false,
            interpreter_args: Vec::new(),
            source: ScriptSource::Inline,
            text: text.to_string(),
            file: String::new(),
            extension: String::new(),
            args: Vec::new(),
            options: ProcessOptions::default(),
        }
    }

    pub(crate) fn sample() -> MacroConfig {
        MacroConfig {
            enabled: true,
            default_pads: vec!["edit".into()],
            pads: vec![
                pad("edit", "Editing", vec![button("copy", "Copy", vec![keys("Ctrl+C")]), button("build", "Build", vec![script("dotnet build")])]),
                pad("media", "Media", vec![button("play", "Play", vec![Step::Media { key: MediaKey::PlayPause }])]),
            ],
            ..MacroConfig::default()
        }
    }

    fn messages(config: &MacroConfig) -> String {
        issues_text(&config.validate())
    }

    #[test]
    fn nothing_is_allowed_by_default() {
        let config = MacroConfig::default();
        assert!(!config.enabled && !config.allow_scripts);
        assert!(!config.enabled_for("any"));
        assert!(config.pads_for("any").is_empty());
        // A file from before a field existed takes the safe value for it.
        let older: MacroConfig = serde_json::from_str(r#"{"pads":[]}"#).unwrap();
        assert!(!older.enabled && !older.allow_scripts);
    }

    #[test]
    fn key_names_follow_the_device_pad() {
        assert_eq!(parse_keys("Ctrl+Shift+Esc").unwrap(), vec![vec![113, 59, 111]]);
        assert_eq!(parse_keys("Ctrl+C, Alt+Tab ,Ctrl+V").unwrap(), vec![vec![113, 31], vec![57, 61], vec![113, 50]]);
        assert_eq!(parse_keys(" win + d ").unwrap(), vec![vec![117, 32]]);
        assert_eq!(parse_keys("F1,F12,0,9,z").unwrap(), vec![vec![131], vec![142], vec![7], vec![16], vec![54]]);
        assert_eq!(parse_keys("VolUp, PlayPause, plus").unwrap(), vec![vec![24], vec![85], vec![70]]);
        assert!(parse_keys("").unwrap().is_empty());
        assert!(parse_keys("Ctrl+").is_err());
        assert!(parse_keys("Ctrl+Nope").unwrap_err().contains("Nope"));
        assert!(parse_keys("F13").is_err());
        // Every key name maps to a key the injector can press.
        for name in ["ctrl", "shift", "alt", "win", "enter", "tab", "esc", "space", "del", "home", "pgdn", "up", "prtsc", "mute", "next", "[", "`", "a", "5", "f7", "num3"] {
            let code = key_code(name).unwrap();
            assert!(crate::input_inject::android_keycode_to_vk(code).is_some(), "{name}");
        }
    }

    #[test]
    fn a_sound_configuration_has_no_issues() {
        assert_eq!(sample().validate(), Vec::new());
        let mut config = sample();
        config.pads[0].pages.push(Page { id: "more".into(), name: "More".into(), buttons: Vec::new() });
        config.pads[0].pages[0].buttons[0].steps = vec![
            Step::IfApp {
                process: "code.exe".into(),
                title_contains: String::new(),
                then: vec![keys("Ctrl+Shift+B"), Step::GoToPage { page: "more".into() }],
                otherwise: vec![Step::Text { text: "héllo ✓".into(), char_delay_ms: 0 }, Step::Delay { ms: 20 }],
            },
            Step::Mouse { action: MouseAction::Scroll, button: MouseButton::Left, amount: -3 },
            Step::Open { target: "https://example.org".into() },
            Step::Run { program: "notepad.exe".into(), args: vec!["a file.txt".into()], options: ProcessOptions::default() },
        ];
        config.pads[0].app_rules.push(AppRule { process: "krita".into(), title_contains: String::new(), page: "more".into() });
        assert_eq!(config.validate(), Vec::new());
    }

    #[test]
    fn ids_must_be_wire_safe_and_unique() {
        let mut config = sample();
        config.pads[1].pages[0].buttons[0].id = "copy".into();
        assert!(messages(&config).contains("used by more than one button"));
        for bad in ["", "has space", "ä", "a/b", &"x".repeat(65)] {
            let mut config = sample();
            config.pads[0].pages[0].buttons[0].id = bad.to_string();
            assert!(messages(&config).contains("button's id"), "{bad:?}");
        }
        let mut config = sample();
        config.pads[1].id = "edit".into();
        assert!(messages(&config).contains("same id"));
    }

    #[test]
    fn steps_are_checked() {
        let with = |step: Step| {
            let mut config = sample();
            config.pads[0].pages[0].buttons[0].steps = vec![step];
            messages(&config)
        };
        assert!(with(keys("Ctrl+Banana")).contains("Banana"));
        assert!(with(keys(" , ")).contains("No keys"));
        assert!(with(Step::Text { text: String::new(), char_delay_ms: 0 }).contains("No text"));
        assert!(with(Step::Delay { ms: 0 }).contains("Wait between"));
        assert!(with(Step::Delay { ms: 61_000 }).contains("Wait between"));
        assert!(with(Step::GoToPage { page: "nowhere".into() }).contains("does not exist"));
        assert!(with(Step::Open { target: "  ".into() }).contains("Nothing to open"));
        assert!(with(script("  ")).contains("script is empty"));
        assert!(with(Step::Run { program: String::new(), args: Vec::new(), options: ProcessOptions::default() }).contains("No program"));
        assert!(with(Step::IfApp { process: String::new(), title_contains: String::new(), then: Vec::new(), otherwise: Vec::new() }).contains("Name the app"));
        let slow = ProcessOptions { timeout_ms: 5, ..ProcessOptions::default() };
        assert!(with(Step::Run { program: "x.exe".into(), args: Vec::new(), options: slow }).contains("time limit"));
        let mut env = BTreeMap::new();
        env.insert("1BAD=".to_string(), "x".to_string());
        let options = ProcessOptions { env, ..ProcessOptions::default() };
        assert!(with(Step::Run { program: "x.exe".into(), args: Vec::new(), options }).contains("environment variable name"));
        // Nesting has a limit.
        let mut nested = Step::Delay { ms: 1 };
        for _ in 0..=MAX_NESTING {
            nested = Step::IfApp { process: "a".into(), title_contains: String::new(), then: vec![nested], otherwise: Vec::new() };
        }
        assert!(with(nested).contains("nested"));
        // So has the number of steps.
        let mut config = sample();
        config.pads[0].pages[0].buttons[0].steps = vec![Step::Delay { ms: 1 }; MAX_STEPS + 1];
        assert!(messages(&config).contains("at most 64 steps"));
    }

    #[test]
    fn a_batch_file_is_not_given_what_cmd_would_reinterpret() {
        let run = |program: &str, arg: &str| {
            let mut config = sample();
            config.pads[0].pages[0].buttons[0].steps =
                vec![Step::Run { program: program.into(), args: vec![arg.into()], options: ProcessOptions::default() }];
            messages(&config)
        };
        assert!(run("deploy.cmd", "a&calc").contains("batch file"));
        assert!(run("deploy.BAT", "%PATH%").contains("batch file"));
        assert_eq!(run("deploy.cmd", "plain value"), "");
        // The same argument is fine for a program, which gets it unchanged.
        assert_eq!(run("deploy.exe", "a&calc \"quoted\" %PATH%"), "");
    }

    #[test]
    fn repeat_and_toggle_have_rules() {
        let mut config = sample();
        config.pads[0].pages[0].buttons[0].repeat_ms = Some(10);
        assert!(messages(&config).contains("Repeat while held every"));
        let mut config = sample();
        config.pads[0].pages[0].buttons[1].repeat_ms = Some(200);
        assert!(messages(&config).contains("cannot be used on a button that runs"));
        let mut config = sample();
        config.pads[0].pages[0].buttons[0].toggle = Some(Toggle { label: String::new(), ..Toggle::default() });
        assert!(messages(&config).contains("second state needs a name"));
    }

    #[test]
    fn what_runs_programs_is_recognised() {
        assert!(script("x").runs_programs());
        assert!(Step::Run { program: "a".into(), args: Vec::new(), options: ProcessOptions::default() }.runs_programs());
        assert!(Step::Open { target: "C:\\tools\\thing.lnk".into() }.runs_programs());
        assert!(!Step::Open { target: "https://example.org/a?b=1".into() }.runs_programs());
        assert!(!Step::Open { target: std::env::temp_dir().display().to_string() }.runs_programs());
        assert!(!keys("Ctrl+C").runs_programs());
        let nested = Step::IfApp { process: "a".into(), title_contains: String::new(), then: Vec::new(), otherwise: vec![script("x")] };
        assert!(nested.runs_programs());
        let mut toggled = button("t", "T", vec![keys("a")]);
        assert!(!toggled.runs_programs());
        toggled.toggle = Some(Toggle { label: "Off".into(), steps: vec![script("x")], ..Toggle::default() });
        assert!(toggled.runs_programs());
    }

    #[test]
    fn pads_are_assigned_by_default_or_per_device() {
        let mut config = sample();
        assert_eq!(config.pads_for("dev-a"), vec!["edit"]);
        config.devices.insert("dev-a".into(), DeviceMacros { enabled: None, pads: Some(vec!["media".into(), "gone".into(), "media".into()]) });
        assert_eq!(config.pads_for("dev-a"), vec!["media"]);
        assert_eq!(config.pads_for("dev-b"), vec!["edit"]);
        // A device can have no pads at all while the others follow the default.
        config.devices.insert("dev-c".into(), DeviceMacros { enabled: Some(false), pads: Some(Vec::new()) });
        assert!(config.pads_for("dev-c").is_empty());
        assert!(!config.enabled_for("dev-c") && config.enabled_for("dev-a"));
        // Cleaning drops what points nowhere and entries that say nothing.
        config.devices.insert("dev-d".into(), DeviceMacros::default());
        let cleaned = config.cleaned();
        assert_eq!(cleaned.devices["dev-a"].pads, Some(vec!["media".to_string()]));
        assert!(!cleaned.devices.contains_key("dev-d"));
    }

    #[test]
    fn app_matching_ignores_case_and_the_exe_suffix() {
        let app = ForegroundApp { process: "Photoshop.exe".into(), title: "Untitled-1 @ 100%".into() };
        assert!(app_matches("photoshop.exe", "", &app));
        assert!(app_matches("PHOTOSHOP", "", &app));
        assert!(app_matches("", "untitled", &app));
        assert!(app_matches("photoshop", "100%", &app));
        assert!(!app_matches("photoshop", "nope", &app));
        assert!(!app_matches("shop", "", &app));
        assert!(!app_matches("", "", &app));
    }

    #[test]
    fn the_configuration_survives_a_reload_and_a_broken_file_is_set_aside() {
        let dir = std::env::temp_dir().join(format!("uberdisplay-macros-{}-{}", std::process::id(), new_id('t')));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(MACROS_FILE);
        let mut saved = sample();
        saved.allow_scripts = true;
        saved.devices.insert("dev-a".into(), DeviceMacros { enabled: Some(false), pads: Some(vec!["media".into()]) });
        saved.pads[0].pages[0].buttons[0].toggle = Some(Toggle { label: "Paste".into(), icon: "paste".into(), color: String::new(), steps: vec![keys("Ctrl+V")] });
        crate::store_io::save_json(&path, &saved).unwrap();
        assert_eq!(load_from(&dir), saved);
        // Nothing but the file itself is left by an atomic save.
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

        fs::write(&path, "{\"pads\": [ {\"id\": ").unwrap();
        assert_eq!(load_from(&dir), MacroConfig::default());
        assert!(!path.exists());
        assert!(crate::store_io::backup_path(&path).exists());
        assert!(crate::store_io::notices().iter().any(|notice| notice.file == MACROS_FILE));
        // The way is free for the next save.
        crate::store_io::save_json(&path, &sample()).unwrap();
        assert_eq!(load_from(&dir), sample());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn steps_have_a_stable_json_shape() {
        let step: Step = serde_json::from_str(r#"{"type":"keys","keys":"Ctrl+C"}"#).unwrap();
        assert_eq!(step, keys("Ctrl+C"));
        let step: Step = serde_json::from_str(r#"{"type":"script","interpreter":"powerShell","text":"Get-Date"}"#).unwrap();
        assert_eq!(step, script("Get-Date"));
        let text = serde_json::to_string(&Step::IfApp { process: "a".into(), title_contains: "b".into(), then: vec![Step::Delay { ms: 5 }], otherwise: Vec::new() }).unwrap();
        assert_eq!(text, r#"{"type":"ifApp","process":"a","titleContains":"b","then":[{"type":"delay","ms":5}],"otherwise":[]}"#);
        let step: Step = serde_json::from_str(r#"{"type":"run","program":"a.exe","options":{"timeoutMs":500,"window":"normal","successCodes":[0,3]}}"#).unwrap();
        assert!(matches!(step, Step::Run { options: ProcessOptions { timeout_ms: 500, window: WindowState::Normal, wait: true, .. }, .. }));
        let Step::Run { options, .. } = step else { unreachable!() };
        assert!(options.succeeded(3) && options.succeeded(0) && !options.succeeded(1));
        assert!(ProcessOptions::default().succeeded(0) && !ProcessOptions::default().succeeded(3));
    }

    #[test]
    fn export_and_import_round_trip_and_never_assign() {
        let config = sample();
        let text = export_pads(&config, &["media".to_string()]).unwrap();
        assert!(text.contains(EXPORT_FORMAT) && !text.contains("\"Editing\""));
        // Importing into the configuration it came from: the ids are taken, so new ones are made.
        let (next, summary) = import_pads(&config, &export_pads(&config, &[]).unwrap()).unwrap();
        assert_eq!(next.pads.len(), 4);
        assert_eq!(summary.buttons, 3);
        assert_eq!(summary.buttons_running_programs, 1);
        assert_eq!(next.validate(), Vec::new());
        assert_eq!(next.pads[2].name, "Editing (2)");
        assert!(summary.pad_ids.iter().all(|id| id != "edit" && id != "media"));
        // What was imported is not handed to any device.
        assert_eq!(next.default_pads, vec!["edit".to_string()]);
        assert!(summary.pad_ids.iter().all(|id| !next.pads_for("dev").contains(&id.as_str())));
        // Into an empty configuration the ids are kept.
        let (fresh, summary) = import_pads(&MacroConfig::default(), &text).unwrap();
        assert_eq!(summary.pad_ids, vec!["media".to_string()]);
        assert_eq!(fresh.pads[0], config.pads[1]);
        assert!(fresh.default_pads.is_empty() && !fresh.enabled);

        assert!(import_pads(&config, "{}").is_err());
        assert!(import_pads(&config, r#"{"format":"other","version":1,"pads":[]}"#).is_err());
        let broken = text.replace("\"playPause\"", "\"playPause\"").replace("\"Play\"", "\"\"");
        assert!(import_pads(&MacroConfig::default(), &broken).unwrap_err().contains("needs a name"));
    }

    #[test]
    fn a_device_is_told_the_button_but_never_what_it_does() {
        let mut config = sample();
        config.pads[0].pages[0].buttons[1].icon = "terminal".into();
        config.pads[0].pages[0].buttons[1].color = "danger".into();
        config.pads[0].pages[0].buttons[0].repeat_ms = Some(150);
        let buttons = device_buttons(&config, &[PadForDevices { pad_id: "edit", devices: None }]);
        assert_eq!(buttons.len(), 2);
        assert_eq!(
            buttons[1],
            json!({
                "label": "Build", "keys": "", "color": "danger", "hostAction": "build", "icon": "terminal",
                "group": "Editing", "page": "Main", "w": 1, "h": 1, "columns": 4
            })
        );
        assert_eq!(buttons[0]["repeatMs"], json!(150));
        let text = serde_json::to_string(&buttons).unwrap();
        assert!(!text.contains("dotnet") && !text.contains("steps") && !text.contains("Ctrl+C"));

        config.pads[1].pages[0].buttons[0].toggle = Some(Toggle { label: "Pause".into(), icon: "pause".into(), color: String::new(), steps: Vec::new() });
        let tagged = device_buttons(&config, &[PadForDevices { pad_id: "media", devices: Some(vec!["ab".repeat(16)]) }]);
        assert_eq!(tagged[0]["altLabel"], json!("Pause"));
        assert_eq!(tagged[0]["altIcon"], json!("pause"));
        assert_eq!(tagged[0]["altColor"], json!("plain"));
        assert_eq!(tagged[0]["devices"], json!(["ab".repeat(16)]));
    }

    #[test]
    fn host_buttons_are_merged_into_a_profile_without_touching_the_rest() {
        let config = sample();
        let host = device_buttons(&config, &[PadForDevices { pad_id: "media", devices: None }]);
        let profile = r#"{"format":"uberdisplay-settings","version":1,"settings":{"pen_hover":true,"macro_size":3},
            "macros":[{"label":"Copy","keys":"Ctrl+C","color":"accent"},{"label":"Old","keys":"","hostAction":"gone"}],"future":[1,2]}"#;
        let merged = merge_into_profile(Some(profile), &host).unwrap();
        let document: Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(document["settings"], json!({"pen_hover": true, "macro_size": 3}));
        assert_eq!(document["future"], json!([1, 2]));
        assert_eq!(document["format"], json!("uberdisplay-settings"));
        let macros = document["macros"].as_array().unwrap();
        assert_eq!(macros.len(), 2);
        assert_eq!(macros[0], json!({"label": "Copy", "keys": "Ctrl+C", "color": "accent"}));
        assert_eq!(macros[1]["hostAction"], json!("play"));
        assert_eq!(host_buttons_in_profile(&merged), host);
        // Merging again changes nothing; merging none removes them and keeps the device's own.
        assert_eq!(merge_into_profile(Some(&merged), &host).unwrap(), merged);
        let cleared = merge_into_profile(Some(&merged), &[]).unwrap();
        assert!(host_buttons_in_profile(&cleared).is_empty());
        assert_eq!(serde_json::from_str::<Value>(&cleared).unwrap()["macros"].as_array().unwrap().len(), 1);
        // No profile yet: the device app's own default pad, then the host buttons.
        let made = merge_into_profile(None, &host).unwrap();
        let document: Value = serde_json::from_str(&made).unwrap();
        assert_eq!(document["macros"].as_array().unwrap().len(), 19);
        assert_eq!(document["macros"][0], json!({"label": "Copy", "keys": "Ctrl+C", "color": "accent"}));
        assert_eq!(document["settings"], json!({}));
        // A profile that leaves the pad alone cannot take buttons; nor can something that is no document.
        assert!(merge_into_profile(Some(r#"{"format":"uberdisplay-settings","version":1,"settings":{}}"#), &host).is_err());
        assert!(merge_into_profile(Some("[1]"), &host).is_err());
        assert!(host_buttons_in_profile("not json").is_empty());
    }

    #[test]
    fn new_ids_are_valid_and_differ() {
        let ids: BTreeSet<String> = (0..200).map(|_| new_id('b')).collect();
        assert_eq!(ids.len(), 200);
        assert!(ids.iter().all(|id| is_valid_action_id(id) && id.starts_with("b_") && id.len() == 12));
    }
}
