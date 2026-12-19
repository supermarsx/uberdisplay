//! Carries out single macro steps on this PC: keys, text, mouse, media keys, opening
//! something, running a program or a script. `macro_engine` decides whether and in which
//! order; this module only does.
//!
//! Rules kept here:
//!
//! - Keys, text and mouse go through the host's injectors and are not sent while the process
//!   runs dry (`input_inject::injection_enabled`); in a dry run nothing is started either.
//! - A program or script is started with an argument list, never through a shell that parses
//!   a command string. The one exception is a batch file, which only `cmd.exe` can run; its
//!   path and arguments are refused when they contain a character `cmd.exe` would interpret.
//! - Nothing a device sent is part of any command line or environment: a device sends only an
//!   action id, which was looked up before this module is reached.
//! - Programs and scripts never run with administrator rights by themselves. The host app
//!   runs elevated, so every program is started with a token that has the administrator
//!   group and privileges removed and medium integrity. When such a token cannot be made, the
//!   step fails; it is never started elevated instead. "Run as administrator" starts the
//!   program from such a lowered helper with the `RunAs` verb, so Windows shows its
//!   permission prompt on this PC every time.
//! - A program that is waited for runs in a job object: when its time is up or the owner
//!   stops it, everything it started ends with it.
//! - System tools (`powershell.exe`, `cmd.exe`, `taskkill.exe`) are named by their full path
//!   in the Windows folder, not looked up on the search path.

use std::collections::{BTreeMap, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::input_inject::InputSource;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;

use crate::macro_engine::{StepEnv, StepError, StepOutput, StepRunner};
use crate::macros::{
    is_batch_file, parse_keys, ForegroundApp, Interpreter, MediaKey, MouseAction, MouseButton, ProcessOptions, ScriptSource, Step, WindowState,
    CMD_UNSAFE,
};

/// The input source macros press keys and mouse buttons as. Far from the numbers devices get.
pub const MACRO_SOURCE: InputSource = u32::MAX - 7;

/// How long opening something may take before it is given up on.
const OPEN_TIMEOUT_MS: u32 = 20_000;
/// Longest output line kept, in characters.
const MAX_LINE_CHARS: usize = 300;

static TEMP_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Sets where inline scripts are written while they run (`macro_tmp` in the app data folder)
/// and removes what an earlier run left behind.
pub fn init(dir: &Path) {
    let temp = dir.join("macro_tmp");
    let _ = std::fs::create_dir_all(&temp);
    if let Ok(entries) = std::fs::read_dir(&temp) {
        for entry in entries.flatten() {
            let old = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|modified| modified.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(24 * 3600));
            if old && entry.file_name().to_string_lossy().starts_with("ud-") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    *TEMP_DIR.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(temp);
}

fn temp_dir() -> PathBuf {
    TEMP_DIR
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
        .unwrap_or_else(std::env::temp_dir)
}

fn pause(ms: u64, env: &StepEnv<'_>) -> Result<(), String> {
    let until = Instant::now() + Duration::from_millis(ms);
    loop {
        if env.cancelled() {
            return Err("stopped".to_string());
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(Duration::from_millis(20)));
    }
}

// ---------------------------------------------------------------------------------------------
// Command lines
// ---------------------------------------------------------------------------------------------

/// One argument the way the C runtime (and so nearly every program) reads it back unchanged.
pub fn quote_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\u{b}', '"']) {
        return arg.to_string();
    }
    let mut quoted = String::with_capacity(arg.len() + 2);
    quoted.push('"');
    let mut backslashes = 0usize;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                // The backslashes before a quote are doubled, and the quote itself escaped.
                quoted.extend(std::iter::repeat('\\').take(backslashes * 2 + 1));
                backslashes = 0;
                quoted.push('"');
                continue;
            }
            _ => {
                quoted.extend(std::iter::repeat('\\').take(backslashes));
                backslashes = 0;
            }
        }
        if c != '\\' {
            quoted.push(c);
        }
    }
    // Backslashes before the closing quote are doubled so that it stays a quote.
    quoted.extend(std::iter::repeat('\\').take(backslashes * 2));
    quoted.push('"');
    quoted
}

fn join_args<'a>(args: impl IntoIterator<Item = &'a String>) -> String {
    args.into_iter().map(|arg| quote_arg(arg)).collect::<Vec<_>>().join(" ")
}

/// The arguments for `cmd.exe` that run a batch file with arguments. `cmd.exe` has no way to
/// take a `"`, `%`, `^`, `&`, `|`, `<`, `>` or `!` unchanged, so a path or argument that
/// contains one is refused instead of being passed on in some altered form.
pub fn batch_arguments(script: &str, args: &[String]) -> Result<String, String> {
    if script.contains(CMD_UNSAFE) {
        return Err("the path of the batch file contains a character cmd.exe would interpret".to_string());
    }
    let mut line = format!("/d /s /c \"\"{script}\"");
    for arg in args {
        if arg.contains(CMD_UNSAFE) {
            return Err("an argument contains a character cmd.exe would interpret".to_string());
        }
        line.push(' ');
        if arg.is_empty() || arg.contains([' ', '\t', ',', ';', '=']) {
            line.push('"');
            line.push_str(arg);
            line.push('"');
        } else {
            line.push_str(arg);
        }
    }
    line.push('"');
    Ok(line)
}

fn system32(tool: &str) -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    format!("{root}\\System32\\{tool}")
}


// ---------------------------------------------------------------------------------------------
// Interpreters on this PC
// ---------------------------------------------------------------------------------------------

/// An interpreter and where it was found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundInterpreter {
    pub kind: Interpreter,
    pub label: String,
    /// Full path of the program; `None` when it is not installed.
    pub path: Option<String>,
}

/// Where an interpreter is looked for: fixed places first, then program names on the search
/// path. `var` reads an environment variable.
pub fn interpreter_places(kind: Interpreter, var: &dyn Fn(&str) -> Option<String>) -> (Vec<PathBuf>, Vec<&'static str>) {
    let root = var("SystemRoot").unwrap_or_else(|| "C:\\Windows".to_string());
    let under = |name: &str, rest: &str| var(name).filter(|base| !base.is_empty()).map(|base| PathBuf::from(format!("{base}\\{rest}")));
    let fixed = |list: Vec<Option<PathBuf>>| list.into_iter().flatten().collect::<Vec<_>>();
    match kind {
        Interpreter::PowerShell => (vec![PathBuf::from(format!("{root}\\System32\\WindowsPowerShell\\v1.0\\powershell.exe"))], vec![]),
        Interpreter::Pwsh => (fixed(vec![under("ProgramFiles", "PowerShell\\7\\pwsh.exe"), under("ProgramW6432", "PowerShell\\7\\pwsh.exe")]), vec!["pwsh.exe"]),
        Interpreter::Cmd => (vec![PathBuf::from(format!("{root}\\System32\\cmd.exe"))], vec![]),
        // Never `bash.exe` from the search path: the one in System32 is the WSL launcher.
        Interpreter::GitBash => (
            fixed(vec![
                under("ProgramFiles", "Git\\bin\\bash.exe"),
                under("ProgramW6432", "Git\\bin\\bash.exe"),
                under("ProgramFiles(x86)", "Git\\bin\\bash.exe"),
                under("LOCALAPPDATA", "Programs\\Git\\bin\\bash.exe"),
            ]),
            vec![],
        ),
        Interpreter::Wsl => (vec![PathBuf::from(format!("{root}\\System32\\wsl.exe"))], vec![]),
        Interpreter::Python => (vec![PathBuf::from(format!("{root}\\py.exe"))], vec!["python.exe", "py.exe", "python3.exe"]),
        Interpreter::Node => (fixed(vec![under("ProgramFiles", "nodejs\\node.exe")]), vec!["node.exe"]),
        Interpreter::AutoHotkey => (
            fixed(vec![
                under("ProgramFiles", "AutoHotkey\\v2\\AutoHotkey64.exe"),
                under("ProgramFiles", "AutoHotkey\\AutoHotkey.exe"),
                under("LOCALAPPDATA", "Programs\\AutoHotkey\\v2\\AutoHotkey64.exe"),
            ]),
            vec!["AutoHotkey64.exe", "AutoHotkey.exe"],
        ),
        Interpreter::Custom => (vec![], vec![]),
    }
}

/// The first place where the interpreter exists. Folders of the search path that hold the
/// Microsoft Store's placeholder programs (`WindowsApps`) are skipped: what is there for
/// Python opens the Store instead of running anything.
pub fn find_interpreter(fixed: &[PathBuf], names: &[&str], search_path: &str, exists: &dyn Fn(&Path) -> bool) -> Option<PathBuf> {
    if let Some(found) = fixed.iter().find(|path| exists(path)) {
        return Some(found.clone());
    }
    for dir in search_path.split(';').map(str::trim).filter(|dir| !dir.is_empty()) {
        if dir.to_ascii_lowercase().contains("\\windowsapps") {
            continue;
        }
        for name in names {
            let candidate = Path::new(dir).join(name);
            if exists(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Where an interpreter is on this PC.
pub fn detect_interpreter(kind: Interpreter) -> Option<String> {
    let var = |name: &str| std::env::var(name).ok();
    let (fixed, names) = interpreter_places(kind, &var);
    find_interpreter(&fixed, &names, &std::env::var("PATH").unwrap_or_default(), &|path| path.is_file()).map(|path| path.display().to_string())
}

/// Every interpreter the editor offers, with where it is on this PC.
pub fn detect_interpreters() -> Vec<FoundInterpreter> {
    Interpreter::ALL
        .into_iter()
        .filter(|kind| *kind != Interpreter::Custom)
        .map(|kind| FoundInterpreter { kind, label: kind.label().to_string(), path: detect_interpreter(kind) })
        .collect()
}

/// A Windows path as WSL sees it: `C:\a\b.sh` is `/mnt/c/a/b.sh`.
pub fn wsl_path(path: &str) -> Result<String, String> {
    let bytes = path.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/') {
        Ok(format!("/mnt/{}/{}", (bytes[0] as char).to_ascii_lowercase(), path[3..].replace('\\', "/")))
    } else if path.starts_with('/') {
        Ok(path.to_string())
    } else {
        Err("a script for WSL must be on a drive of this PC (such as C:\\...)".to_string())
    }
}

// ---------------------------------------------------------------------------------------------
// What is started
// ---------------------------------------------------------------------------------------------

/// Everything needed to start one program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launch {
    pub program: String,
    /// The argument string after the program, already quoted.
    pub arguments: String,
    pub cwd: Option<String>,
    pub env: BTreeMap<String, String>,
    pub window: WindowState,
    pub wait: bool,
    pub timeout_ms: u32,
    pub capture_lines: usize,
    pub success_codes: Vec<i32>,
    /// What the log shows as the command.
    pub shown: String,
}

fn shown_command(program: &str, arguments: &str) -> String {
    let name = program.rsplit(['\\', '/']).next().unwrap_or(program);
    let text = if arguments.is_empty() { name.to_string() } else { format!("{name} {arguments}") };
    text.chars().take(200).collect()
}

impl Launch {
    fn new(program: String, arguments: String, options: &ProcessOptions) -> Self {
        Self {
            shown: shown_command(&program, &arguments),
            program,
            arguments,
            cwd: Some(options.cwd.trim()).filter(|cwd| !cwd.is_empty()).map(str::to_string),
            env: options.env.clone(),
            window: options.window,
            wait: options.wait,
            timeout_ms: options.timeout_ms,
            // Output can only be kept from a run without a window that is waited for.
            capture_lines: if options.window == WindowState::Hidden && options.wait { options.capture_lines as usize } else { 0 },
            success_codes: options.success_codes.clone(),
        }
    }

    pub fn succeeded(&self, exit_code: i64) -> bool {
        if self.success_codes.is_empty() {
            exit_code == 0
        } else {
            self.success_codes.iter().any(|code| *code as i64 == exit_code)
        }
    }
}

fn powershell5() -> String {
    system32("WindowsPowerShell\\v1.0\\powershell.exe")
}

/// The same launch through the Windows permission prompt: a helper without administrator
/// rights asks Windows to start the program as administrator. The program, its arguments and
/// its folder travel in environment variables; the helper's command is fixed text.
pub fn through_permission_prompt(launch: &Launch) -> Launch {
    let mut env = launch.env.clone();
    env.insert("UBERDISPLAY_RUN_FILE".to_string(), launch.program.clone());
    env.insert("UBERDISPLAY_RUN_ARGS".to_string(), launch.arguments.clone());
    env.insert("UBERDISPLAY_RUN_DIR".to_string(), launch.cwd.clone().unwrap_or_default());
    let style = match launch.window {
        WindowState::Hidden => "Hidden",
        WindowState::Minimized => "Minimized",
        WindowState::Normal => "Normal",
    };
    let wait = if launch.wait { "$a.Wait=$true;$p=Start-Process @a;exit $p.ExitCode" } else { "Start-Process @a|Out-Null;exit 0" };
    Launch {
        program: powershell5(),
        arguments: format!(
            "-NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -Command \"$a=@{{FilePath=$env:UBERDISPLAY_RUN_FILE;Verb='RunAs';PassThru=$true;WindowStyle='{style}'}};if($env:UBERDISPLAY_RUN_ARGS){{$a.ArgumentList=$env:UBERDISPLAY_RUN_ARGS}};if($env:UBERDISPLAY_RUN_DIR){{$a.WorkingDirectory=$env:UBERDISPLAY_RUN_DIR}};{wait}\""
        ),
        cwd: None,
        env,
        window: WindowState::Hidden,
        wait: true,
        timeout_ms: launch.timeout_ms,
        capture_lines: 3,
        success_codes: launch.success_codes.clone(),
        shown: format!("{} (as administrator)", launch.shown),
    }
}

/// How a `Run` step is started.
pub fn plan_run(program: &str, args: &[String], options: &ProcessOptions) -> Result<Launch, String> {
    let program = program.trim();
    if program.is_empty() || program.contains(['"', '\0']) {
        return Err("the program path is not usable".to_string());
    }
    let launch = if is_batch_file(program) {
        Launch::new(system32("cmd.exe"), batch_arguments(program, args)?, options)
    } else {
        Launch::new(program.to_string(), join_args(args), options)
    };
    Ok(if options.as_admin { through_permission_prompt(&launch) } else { launch })
}

/// A script file to write before the launch, and to remove after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptFile {
    pub path: PathBuf,
    pub content: Vec<u8>,
}

/// How a `Script` step is started. An inline script is written to `temp_dir` under
/// `temp_name` first; the returned `ScriptFile` says where and what. `found` says where an
/// interpreter is on this PC.
pub fn plan_script(
    step: &Step,
    temp_dir: &Path,
    temp_name: &str,
    found: &dyn Fn(Interpreter) -> Option<String>,
) -> Result<(Launch, Option<ScriptFile>), String> {
    let Step::Script { interpreter, interpreter_path, bypass_policy, interpreter_args, source, text, file, extension, args, options } = step else {
        return Err("not a script step".to_string());
    };
    let kind = *interpreter;
    let extension = if kind == Interpreter::Custom && !extension.is_empty() { extension.as_str() } else { kind.extension() };
    if !extension.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("the file extension is not usable".to_string());
    }
    let (script_path, to_write) = match source {
        ScriptSource::File => (file.trim().to_string(), None),
        ScriptSource::Inline => {
            let path = temp_dir.join(format!("{temp_name}.{extension}"));
            let mut content = Vec::with_capacity(text.len() + 3);
            if kind == Interpreter::PowerShell {
                // Windows PowerShell reads a file without this mark in the system code page.
                content.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
            }
            content.extend_from_slice(text.as_bytes());
            (path.display().to_string(), Some(ScriptFile { path, content }))
        }
    };
    if script_path.is_empty() || script_path.contains(['"', '\0']) {
        return Err("the script file path is not usable".to_string());
    }
    let program = match interpreter_path.trim() {
        "" if kind == Interpreter::Custom => return Err("no interpreter program is given".to_string()),
        "" => found(kind).ok_or_else(|| format!("{} was not found on this PC", kind.label()))?,
        given => given.to_string(),
    };
    if program.contains(['"', '\0']) || is_batch_file(&program) {
        return Err("the interpreter program is not usable".to_string());
    }
    let with_args = |before: &[&str]| {
        let all: Vec<String> = before.iter().map(|part| part.to_string()).chain([script_path.clone()]).chain(args.iter().cloned()).collect();
        join_args(&all)
    };
    let arguments = match kind {
        Interpreter::PowerShell | Interpreter::Pwsh => {
            // Without the owner's tick the execution policy of this PC decides.
            let mut before = vec!["-NoLogo", "-NoProfile", "-NonInteractive"];
            if *bypass_policy {
                before.extend(["-ExecutionPolicy", "Bypass"]);
            }
            before.push("-File");
            with_args(&before)
        }
        Interpreter::Cmd => batch_arguments(&script_path, args)?,
        Interpreter::Wsl => {
            let all: Vec<String> = ["-e".to_string(), "bash".to_string(), wsl_path(&script_path)?].into_iter().chain(args.iter().cloned()).collect();
            join_args(&all)
        }
        Interpreter::GitBash | Interpreter::Python | Interpreter::Node | Interpreter::AutoHotkey => with_args(&[]),
        Interpreter::Custom => {
            let all: Vec<String> = interpreter_args.iter().cloned().chain([script_path.clone()]).chain(args.iter().cloned()).collect();
            join_args(&all)
        }
    };
    Ok((Launch::new(program, arguments, options), to_write))
}

/// How an `Open` step is started: the target travels in an environment variable and is
/// handed to the shell's "open" by a fixed command, so no part of it is parsed as a command.
pub fn plan_open(target: &str) -> Launch {
    let mut env = BTreeMap::new();
    env.insert("UBERDISPLAY_OPEN_TARGET".to_string(), target.trim().to_string());
    Launch {
        program: powershell5(),
        arguments: "-NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -Command \"Start-Process -FilePath $env:UBERDISPLAY_OPEN_TARGET\"".to_string(),
        cwd: None,
        env,
        window: WindowState::Hidden,
        wait: true,
        timeout_ms: OPEN_TIMEOUT_MS,
        capture_lines: 3,
        success_codes: Vec::new(),
        shown: format!("open {}", target.trim().chars().take(180).collect::<String>()),
    }
}

// ---------------------------------------------------------------------------------------------
// Output
// ---------------------------------------------------------------------------------------------

/// The last lines a program wrote.
#[derive(Debug, Default)]
pub struct Tail {
    keep: usize,
    lines: VecDeque<String>,
    partial: Vec<u8>,
}

impl Tail {
    pub fn new(keep: usize) -> Self {
        Self { keep, lines: VecDeque::new(), partial: Vec::new() }
    }

    fn push_line(&mut self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        let line: String = text.trim_end().chars().filter(|c| !c.is_control() || *c == '\t').take(MAX_LINE_CHARS).collect();
        if line.trim().is_empty() || self.keep == 0 {
            return;
        }
        while self.lines.len() >= self.keep {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            if byte == b'\n' {
                let line = std::mem::take(&mut self.partial);
                self.push_line(&line);
            } else if self.partial.len() < 4096 {
                self.partial.push(byte);
            }
        }
    }

    /// The lines kept so far, including one that did not end yet.
    pub fn lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self.lines.iter().cloned().collect();
        let pending = String::from_utf8_lossy(&self.partial);
        let pending: String = pending.trim_end().chars().filter(|c| !c.is_control() || *c == '\t').take(MAX_LINE_CHARS).collect();
        if !pending.trim().is_empty() && self.keep > 0 {
            lines.push(pending);
            if lines.len() > self.keep {
                lines.remove(0);
            }
        }
        lines
    }
}

fn pump(mut reader: impl Read + Send + 'static, tail: Arc<Mutex<Tail>>) {
    let _ = std::thread::Builder::new().name("macro-output".to_string()).spawn(move || {
        let mut buffer = [0u8; 2048];
        while let Ok(count) = reader.read(&mut buffer) {
            if count == 0 {
                break;
            }
            tail.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).feed(&buffer[..count]);
        }
    });
}

// ---------------------------------------------------------------------------------------------
// Waiting for a program
// ---------------------------------------------------------------------------------------------

/// A started program, as far as waiting for it goes. Tests use a stand-in.
pub trait ProcessHandle {
    /// The exit code, once it has ended.
    fn try_wait(&mut self) -> Result<Option<i64>, String>;
    /// Stops it and everything it started.
    fn kill(&mut self);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    Exited(i64),
    /// Its time was up; it was stopped.
    TimedOut,
    /// The owner stopped it.
    Cancelled,
}

/// Waits for a program to end, at most `limit`. When the time is up or `cancel` is set it is
/// stopped, with everything it started.
pub fn wait_for(child: &mut dyn ProcessHandle, limit: Duration, cancel: &AtomicBool, poll: Duration) -> Result<Ended, String> {
    let started = Instant::now();
    loop {
        if let Some(code) = child.try_wait()? {
            return Ok(Ended::Exited(code));
        }
        if cancel.load(Ordering::SeqCst) {
            child.kill();
            return Ok(Ended::Cancelled);
        }
        if started.elapsed() >= limit {
            child.kill();
            return Ok(Ended::TimedOut);
        }
        std::thread::sleep(poll);
    }
}

/// "exit 0 in 1.2 s": what a device shows for a program that ended.
pub fn exit_summary(code: i64, elapsed: Duration) -> String {
    format!("exit {code} in {:.1} s", elapsed.as_secs_f64())
}

/// How a program that ended is judged: by its exit code against the codes that count as
/// success. A failure says the code and the first line of what it wrote.
pub fn judge(launch: &Launch, code: i64, elapsed: Duration, lines: &[String]) -> Result<String, String> {
    if launch.succeeded(code) {
        return Ok(exit_summary(code, elapsed));
    }
    Err(match lines.first() {
        Some(first) => format!("exit {code}: {first}"),
        None => format!("exit {code} after {:.1} s", elapsed.as_secs_f64()),
    })
}

// ---------------------------------------------------------------------------------------------
// Starting programs
// ---------------------------------------------------------------------------------------------

/// The environment a program is started with: the host's own, with `additions` replacing or
/// adding to it (names compared without regard to case, as Windows does).
pub fn merged_environment(current: impl IntoIterator<Item = (String, String)>, additions: &BTreeMap<String, String>) -> Vec<(String, String)> {
    let mut merged: BTreeMap<String, (String, String)> = BTreeMap::new();
    for (name, value) in current {
        if !name.is_empty() {
            merged.insert(name.to_uppercase(), (name, value));
        }
    }
    for (name, value) in additions {
        merged.insert(name.to_uppercase(), (name.clone(), value.clone()));
    }
    merged.into_values().collect()
}

#[cfg(windows)]
mod os {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::io::FromRawHandle;
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, SetHandleInformation, BOOL, HANDLE, HANDLE_FLAGS, HANDLE_FLAG_INHERIT, PSID, WAIT_OBJECT_0};
    use windows::Win32::Security::AppLocker::{
        SaferCloseLevel, SaferComputeTokenFromLevel, SaferCreateLevel, SAFER_COMPUTE_TOKEN_FROM_LEVEL_FLAGS, SAFER_LEVELID_NORMALUSER,
        SAFER_LEVEL_OPEN, SAFER_SCOPEID_USER,
    };
    use windows::Win32::Security::{
        GetLengthSid, GetTokenInformation, SetTokenInformation, TokenElevation, TokenIntegrityLevel, SAFER_LEVEL_HANDLE, SECURITY_ATTRIBUTES, SID,
        SID_AND_ATTRIBUTES, SID_IDENTIFIER_AUTHORITY, TOKEN_ELEVATION, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
    };
    use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows::Win32::System::Pipes::CreatePipe;
    use windows::Win32::System::Threading::{
        CreateProcessAsUserW, GetCurrentProcess, GetExitCodeProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, ResumeThread,
        TerminateProcess, WaitForSingleObject, CREATE_NEW_CONSOLE, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
        PROCESS_INFORMATION, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, STARTF_USESHOWWINDOW, STARTF_USESTDHANDLES, STARTUPINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId};

    /// The integrity level of an ordinary program: `S-1-16-8192`.
    const MEDIUM_INTEGRITY_RID: u32 = 0x2000;
    const SE_GROUP_INTEGRITY: u32 = 0x20;
    const SW_SHOWMINNOACTIVE: u16 = 7;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn token_is_elevated(token: HANDLE) -> Option<bool> {
        let mut elevation = TOKEN_ELEVATION::default();
        let mut returned = 0u32;
        GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut TOKEN_ELEVATION as *mut c_void),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        )
        .ok()
        .map(|()| elevation.TokenIsElevated != 0)
    }

    /// Whether this process runs with administrator rights.
    pub fn is_elevated() -> bool {
        static ELEVATED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ELEVATED.get_or_init(|| unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
                return true;
            }
            let elevated = token_is_elevated(token);
            let _ = CloseHandle(token);
            elevated.unwrap_or(true)
        })
    }

    /// A token of the same user without the administrator group and privileges, at medium
    /// integrity: what a program started from the desktop gets.
    unsafe fn unelevated_token() -> Result<HANDLE, String> {
        let mut level = SAFER_LEVEL_HANDLE::default();
        SaferCreateLevel(SAFER_SCOPEID_USER, SAFER_LEVELID_NORMALUSER, SAFER_LEVEL_OPEN, &mut level, None)
            .map_err(|err| format!("no ordinary-user level ({err})"))?;
        let mut token = HANDLE::default();
        let computed = SaferComputeTokenFromLevel(level, HANDLE::default(), &mut token, SAFER_COMPUTE_TOKEN_FROM_LEVEL_FLAGS(0), None);
        let _ = SaferCloseLevel(level);
        computed.map_err(|err| format!("no ordinary-user token ({err})"))?;
        if is_elevated() {
            // An elevated host is at high integrity; what it starts must not be.
            let mut sid = SID {
                Revision: 1,
                SubAuthorityCount: 1,
                IdentifierAuthority: SID_IDENTIFIER_AUTHORITY { Value: [0, 0, 0, 0, 0, 16] },
                SubAuthority: [MEDIUM_INTEGRITY_RID],
            };
            let label = TOKEN_MANDATORY_LABEL {
                Label: SID_AND_ATTRIBUTES { Sid: PSID(&mut sid as *mut SID as *mut c_void), Attributes: SE_GROUP_INTEGRITY },
            };
            let size = std::mem::size_of::<TOKEN_MANDATORY_LABEL>() as u32 + GetLengthSid(label.Label.Sid);
            if let Err(err) = SetTokenInformation(token, TokenIntegrityLevel, &label as *const TOKEN_MANDATORY_LABEL as *const c_void, size) {
                let _ = CloseHandle(token);
                return Err(format!("the token could not be lowered to medium integrity ({err})"));
            }
        }
        Ok(token)
    }

    /// Whether the token programs are started with still has administrator rights. `false`
    /// is what is wanted; an error means no such token could be made.
    pub fn launch_token_is_elevated() -> Result<bool, String> {
        unsafe {
            let token = unelevated_token()?;
            let elevated = token_is_elevated(token);
            let _ = CloseHandle(token);
            elevated.ok_or_else(|| "the token could not be examined".to_string())
        }
    }

    fn environment_block(additions: &BTreeMap<String, String>) -> Vec<u16> {
        let current = std::env::vars_os().map(|(name, value)| (name.to_string_lossy().into_owned(), value.to_string_lossy().into_owned()));
        let mut block = Vec::new();
        for (name, value) in merged_environment(current, additions) {
            if name.contains('=') || name.contains('\0') || value.contains('\0') {
                continue;
            }
            block.extend(format!("{name}={value}").encode_utf16());
            block.push(0);
        }
        block.push(0);
        block
    }

    pub struct Child {
        process: HANDLE,
        /// The job everything it starts belongs to; absent for a run that is not waited for.
        job: Option<HANDLE>,
        pub pid: u32,
        pub tail: Arc<Mutex<Tail>>,
    }

    // The handles are only used through this struct.
    unsafe impl Send for Child {}

    impl ProcessHandle for Child {
        fn try_wait(&mut self) -> Result<Option<i64>, String> {
            unsafe {
                if WaitForSingleObject(self.process, 0) != WAIT_OBJECT_0 {
                    return Ok(None);
                }
                let mut code = 0u32;
                GetExitCodeProcess(self.process, &mut code).map_err(|err| format!("its exit code could not be read ({err})"))?;
                Ok(Some(code as i32 as i64))
            }
        }

        fn kill(&mut self) {
            unsafe {
                if let Some(job) = self.job {
                    let _ = TerminateJobObject(job, 1);
                }
                let _ = TerminateProcess(self.process, 1);
                // So that the exit is seen by whoever asks next.
                let _ = WaitForSingleObject(self.process, 2_000);
            }
        }
    }

    impl Drop for Child {
        fn drop(&mut self) {
            unsafe {
                if let Some(job) = self.job {
                    // Closing the job ends whatever the program left running.
                    let _ = CloseHandle(job);
                }
                let _ = CloseHandle(self.process);
            }
        }
    }

    unsafe fn kill_on_close_job() -> Option<HANDLE> {
        let job = CreateJobObjectW(None, PCWSTR::null()).ok()?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let set = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            &limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION as *const c_void,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if set.is_err() {
            let _ = CloseHandle(job);
            return None;
        }
        Some(job)
    }

    /// Starts the program as the same user without administrator rights, suspended, puts it
    /// in its job and lets it run.
    pub fn spawn(launch: &Launch) -> Result<Child, String> {
        unsafe {
            let token = unelevated_token()?;
            let capture = launch.capture_lines > 0;
            let attributes = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: std::ptr::null_mut(),
                bInheritHandle: BOOL(1),
            };
            let mut read = HANDLE::default();
            let mut write = HANDLE::default();
            let mut nul = HANDLE::default();
            if capture {
                if let Err(err) = CreatePipe(&mut read, &mut write, Some(&attributes), 0) {
                    let _ = CloseHandle(token);
                    return Err(format!("no pipe for its output ({err})"));
                }
                // Only the writing end goes to the program.
                let _ = SetHandleInformation(read, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0));
                let name = wide("NUL");
                nul = CreateFileW(
                    PCWSTR(name.as_ptr()),
                    FILE_GENERIC_READ.0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    Some(&attributes),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    HANDLE::default(),
                )
                .unwrap_or_default();
            }
            let mut startup = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..STARTUPINFOW::default() };
            if capture {
                startup.dwFlags |= STARTF_USESTDHANDLES;
                startup.hStdInput = nul;
                startup.hStdOutput = write;
                startup.hStdError = write;
            }
            if launch.window == WindowState::Minimized {
                startup.dwFlags |= STARTF_USESHOWWINDOW;
                startup.wShowWindow = SW_SHOWMINNOACTIVE;
            }
            let mut command_line = wide(&if launch.arguments.is_empty() {
                format!("\"{}\"", launch.program)
            } else {
                format!("\"{}\" {}", launch.program, launch.arguments)
            });
            let environment = environment_block(&launch.env);
            let cwd = launch.cwd.clone().or_else(|| std::env::var("USERPROFILE").ok()).map(|cwd| wide(&cwd));
            let mut info = PROCESS_INFORMATION::default();
            let window = if launch.window == WindowState::Hidden { CREATE_NO_WINDOW } else { CREATE_NEW_CONSOLE };
            let created = CreateProcessAsUserW(
                token,
                PCWSTR::null(),
                PWSTR(command_line.as_mut_ptr()),
                None,
                None,
                BOOL(i32::from(capture)),
                CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED | window,
                Some(environment.as_ptr() as *const c_void),
                cwd.as_ref().map_or(PCWSTR::null(), |cwd| PCWSTR(cwd.as_ptr())),
                &startup,
                &mut info,
            );
            let _ = CloseHandle(token);
            if capture {
                let _ = CloseHandle(write);
                if nul.0 != 0 && nul.0 != -1 {
                    let _ = CloseHandle(nul);
                }
            }
            if let Err(err) = created {
                if capture {
                    let _ = CloseHandle(read);
                }
                return Err(format!("it could not be started ({})", err.message()));
            }
            // In its job before its first instruction, so nothing it starts can slip out.
            let job = if launch.wait { kill_on_close_job() } else { None };
            let job = job.filter(|job| AssignProcessToJobObject(*job, info.hProcess).is_ok() || { let _ = CloseHandle(*job); false });
            ResumeThread(info.hThread);
            let _ = CloseHandle(info.hThread);
            let tail = Arc::new(Mutex::new(Tail::new(launch.capture_lines)));
            if capture {
                pump(std::fs::File::from_raw_handle(read.0 as *mut c_void), tail.clone());
            }
            Ok(Child { process: info.hProcess, job, pid: info.dwProcessId, tail })
        }
    }

    pub fn foreground_app() -> Option<ForegroundApp> {
        unsafe {
            let window = GetForegroundWindow();
            if window.0 == 0 {
                return None;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(window, Some(&mut pid));
            let mut title = [0u16; 512];
            let length = GetWindowTextW(window, &mut title).clamp(0, 512) as usize;
            let mut process = String::new();
            if let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut name = [0u16; 1024];
                let mut size = name.len() as u32;
                if QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(name.as_mut_ptr()), &mut size).is_ok() {
                    let path = String::from_utf16_lossy(&name[..(size as usize).min(name.len())]);
                    process = path.rsplit(['\\', '/']).next().unwrap_or_default().to_string();
                }
                let _ = CloseHandle(handle);
            }
            Some(ForegroundApp { process, title: String::from_utf16_lossy(&title[..length]) })
        }
    }

    pub fn type_text(text: &str, char_delay_ms: u32, env: &StepEnv<'_>) -> Result<(), String> {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY,
        };
        for character in text.chars() {
            if env.cancelled() {
                return Err("stopped".to_string());
            }
            match character {
                '\r' => continue,
                '\n' | '\t' => {
                    let key = if character == '\n' { 66 } else { 61 };
                    crate::input_inject::inject_key_from(MACRO_SOURCE, key, true)?;
                    crate::input_inject::inject_key_from(MACRO_SOURCE, key, false)?;
                }
                _ => {
                    let mut units = [0u16; 2];
                    let mut inputs = Vec::with_capacity(4);
                    for unit in character.encode_utf16(&mut units).iter() {
                        for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
                            inputs.push(INPUT {
                                r#type: INPUT_KEYBOARD,
                                Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0), wScan: *unit, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
                            });
                        }
                    }
                    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
                    if sent as usize != inputs.len() {
                        return Err("typing was blocked (a secure screen may be showing)".to_string());
                    }
                }
            }
            if char_delay_ms > 0 {
                pause(char_delay_ms as u64, env)?;
            }
        }
        Ok(())
    }

    pub fn lock_workstation() -> Result<(), String> {
        unsafe { windows::Win32::System::Shutdown::LockWorkStation() }.map_err(|err| format!("the PC could not be locked ({err})"))
    }
}

#[cfg(not(windows))]
mod os {
    use super::*;

    pub struct Child {
        pub pid: u32,
        pub tail: Arc<Mutex<Tail>>,
    }

    impl ProcessHandle for Child {
        fn try_wait(&mut self) -> Result<Option<i64>, String> {
            Ok(Some(0))
        }
        fn kill(&mut self) {}
    }

    pub fn is_elevated() -> bool {
        false
    }

    pub fn launch_token_is_elevated() -> Result<bool, String> {
        Ok(false)
    }

    pub fn spawn(_launch: &Launch) -> Result<Child, String> {
        Err("programs and scripts are only run on Windows".to_string())
    }

    pub fn foreground_app() -> Option<ForegroundApp> {
        None
    }

    pub fn type_text(_text: &str, _char_delay_ms: u32, _env: &StepEnv<'_>) -> Result<(), String> {
        Err("typing text is only available on Windows".to_string())
    }

    pub fn lock_workstation() -> Result<(), String> {
        Err("locking is only available on Windows".to_string())
    }
}

/// The app whose window is in front, when there is one.
pub fn foreground_app() -> Option<ForegroundApp> {
    os::foreground_app()
}

/// Whether the host process has administrator rights.
pub fn host_is_elevated() -> bool {
    os::is_elevated()
}

/// Whether programs and scripts can be started without administrator rights here. They are
/// refused when not.
pub fn starts_unelevated() -> bool {
    os::launch_token_is_elevated() == Ok(false)
}

/// Starts what `launch` describes, waits for it when asked to, and reports how it ended.
/// While it runs, the lines it writes are also handed to `env.live`.
pub fn execute(launch: &Launch, env: &StepEnv<'_>) -> Result<StepOutput, StepError> {
    let command = Some(launch.shown.clone());
    let mut child = os::spawn(launch).map_err(|message| StepError { message, output: StepOutput { command: command.clone(), ..StepOutput::default() } })?;
    if !launch.wait {
        return Ok(StepOutput { note: Some(format!("started, process {}", child.pid)), command, ..StepOutput::default() });
    }
    let started = Instant::now();
    let tail = child.tail.clone();
    let lines_now = || tail.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).lines();
    // Each look at the program also hands what it wrote so far to whoever watches.
    struct Watched<'a, 'b> {
        child: &'a mut os::Child,
        live: Option<&'b dyn Fn(&[String])>,
        seen: Vec<String>,
    }
    impl ProcessHandle for Watched<'_, '_> {
        fn try_wait(&mut self) -> Result<Option<i64>, String> {
            if let Some(live) = self.live {
                let lines = self.child.tail.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).lines();
                if lines != self.seen {
                    live(&lines);
                    self.seen = lines;
                }
            }
            self.child.try_wait()
        }
        fn kill(&mut self) {
            self.child.kill();
        }
    }
    let ended = wait_for(
        &mut Watched { child: &mut child, live: env.live, seen: Vec::new() },
        Duration::from_millis(launch.timeout_ms as u64),
        env.cancel,
        Duration::from_millis(20),
    );
    let elapsed = started.elapsed();
    // The last of its output may still be on its way through the pipe.
    if launch.capture_lines > 0 {
        std::thread::sleep(Duration::from_millis(40));
    }
    let lines = lines_now();
    let fail = |message: String, exit_code: Option<i64>| StepError {
        message,
        output: StepOutput { lines: lines.clone(), exit_code, command: command.clone(), ..StepOutput::default() },
    };
    match ended {
        Err(message) => Err(fail(message, None)),
        Ok(Ended::Cancelled) => Err(fail("stopped".to_string(), None)),
        Ok(Ended::TimedOut) => Err(fail(format!("stopped after {} s (its time limit)", launch.timeout_ms.div_ceil(1000)), None)),
        Ok(Ended::Exited(code)) => match judge(launch, code, elapsed, &lines) {
            Ok(summary) => Ok(StepOutput { note: None, lines, exit_code: Some(code), command, summary: Some(summary) }),
            Err(message) => Err(fail(message, Some(code))),
        },
    }
}

fn with_identity(mut launch: Launch, env: &StepEnv<'_>) -> Launch {
    // Both values are the host's own: the id was looked up, the device id is the registry's.
    let safe = |text: &str| text.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(64).collect::<String>();
    launch.env.insert("UBERDISPLAY_ACTION_ID".to_string(), safe(env.action_id));
    launch.env.insert("UBERDISPLAY_DEVICE_ID".to_string(), env.device_id.map(safe).unwrap_or_else(|| "local".to_string()));
    launch
}

fn tap(code: i32) -> Result<(), String> {
    let pressed = crate::input_inject::inject_key_from(MACRO_SOURCE, code, true);
    let released = crate::input_inject::inject_key_from(MACRO_SOURCE, code, false);
    pressed.and(released)
}

fn press_combos(combos: &[Vec<i32>], hold_ms: u32, gap_ms: u32, env: &StepEnv<'_>) -> Result<(), String> {
    for (index, combo) in combos.iter().enumerate() {
        let held = (|| {
            for code in combo {
                crate::input_inject::inject_key_from(MACRO_SOURCE, *code, true)?;
            }
            pause(hold_ms as u64, env)
        })();
        // Released whatever happened, so no key stays down.
        for code in combo.iter().rev() {
            let _ = crate::input_inject::inject_key_from(MACRO_SOURCE, *code, false);
        }
        held?;
        if index + 1 < combos.len() {
            pause(gap_ms as u64, env)?;
        }
    }
    Ok(())
}

fn mouse(action: MouseAction, button: MouseButton, amount: i32, env: &StepEnv<'_>) -> Result<(), String> {
    use crate::mouse_inject::{inject_mouse_with, MouseEventPacket, BUTTON_BACK, BUTTON_FORWARD, BUTTON_LEFT, BUTTON_MIDDLE, BUTTON_RIGHT, MOUSE_EVENT_VERSION};
    let settings = crate::input_config::InputSettings {
        enable_input: true,
        mouse: true,
        mouse_speed: 1.0,
        scroll_speed: 1.0,
        mouse_swap_buttons: false,
        ..crate::input_config::InputSettings::default()
    };
    let send = |packet: MouseEventPacket| inject_mouse_with(MACRO_SOURCE, &packet, &settings).map(|_| ());
    let base = MouseEventPacket { version: MOUSE_EVENT_VERSION, ..MouseEventPacket::default() };
    match action {
        MouseAction::Click | MouseAction::DoubleClick => {
            let mask = match button {
                MouseButton::Left => BUTTON_LEFT,
                MouseButton::Right => BUTTON_RIGHT,
                MouseButton::Middle => BUTTON_MIDDLE,
                MouseButton::Back => BUTTON_BACK,
                MouseButton::Forward => BUTTON_FORWARD,
            };
            let clicks = if action == MouseAction::DoubleClick { 2 } else { 1 };
            for click in 0..clicks {
                let pressed = send(MouseEventPacket { buttons: mask, ..base }).and_then(|()| pause(25, env));
                // Released whatever happened, so no button stays down.
                let released = send(base);
                pressed.and(released)?;
                if click + 1 < clicks {
                    pause(60, env)?;
                }
            }
            Ok(())
        }
        MouseAction::Scroll | MouseAction::ScrollHorizontal => {
            let notch = amount.signum() as i16 * 120;
            for _ in 0..amount.unsigned_abs().min(100) {
                send(if action == MouseAction::Scroll { MouseEventPacket { wheel_v: notch, ..base } } else { MouseEventPacket { wheel_h: notch, ..base } })?;
                pause(8, env)?;
            }
            Ok(())
        }
    }
}

fn media(key: MediaKey, env: &StepEnv<'_>) -> Result<(), String> {
    let combo: &[i32] = match key {
        MediaKey::PlayPause => &[85],
        MediaKey::Next => &[87],
        MediaKey::Previous => &[88],
        MediaKey::Stop => &[86],
        MediaKey::VolumeUp => &[24],
        MediaKey::VolumeDown => &[25],
        MediaKey::Mute => &[164],
        MediaKey::PrintScreen => &[120],
        MediaKey::ShowDesktop => &[117, 32],
        MediaKey::TaskView => &[117, 61],
        MediaKey::Snip => &[117, 59, 47],
        // Windows does not take Win+L from injected keys; it has a call for it.
        MediaKey::Lock => return os::lock_workstation(),
    };
    if let [code] = combo {
        return tap(*code);
    }
    press_combos(&[combo.to_vec()], 30, 0, env)
}

/// Carries steps out on this PC.
#[derive(Default)]
pub struct RealRunner;

impl StepRunner for RealRunner {
    fn run_step(&self, step: &Step, env: &StepEnv<'_>) -> Result<StepOutput, StepError> {
        if env.dry_run {
            // Waiting is harmless, but a dry run should not take the time either.
            return Ok(StepOutput { note: Some("dry run: not carried out".to_string()), ..StepOutput::default() });
        }
        let done = |result: Result<(), String>| result.map(|()| StepOutput::default()).map_err(StepError::from);
        match step {
            Step::Keys { keys, hold_ms, gap_ms } => done(parse_keys(keys).and_then(|combos| press_combos(&combos, *hold_ms, *gap_ms, env))),
            Step::Text { text, char_delay_ms } => done(os::type_text(text, *char_delay_ms, env)),
            Step::Mouse { action, button, amount } => done(mouse(*action, *button, *amount, env)),
            Step::Media { key } => done(media(*key, env)),
            Step::Delay { ms } => done(pause(*ms as u64, env)),
            Step::Open { target } => execute(&plan_open(target), env).map(|output| StepOutput { lines: Vec::new(), summary: None, exit_code: None, ..output }),
            Step::Run { program, args, options } => execute(&with_identity(plan_run(program, args, options)?, env), env),
            Step::Script { options, .. } => {
                let name = format!("ud-{}", crate::macros::new_id('s'));
                let (launch, file) = plan_script(step, &temp_dir(), &name, &detect_interpreter)?;
                if let Some(file) = &file {
                    if let Some(parent) = file.path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    std::fs::write(&file.path, &file.content).map_err(|err| format!("the script could not be written ({err})"))?;
                }
                let result = execute(&with_identity(launch, env), env);
                // A script that was started and not waited for still needs its file; it is
                // removed the next time the host starts.
                if let (Some(file), true) = (&file, options.wait || result.is_err()) {
                    let _ = std::fs::remove_file(&file.path);
                }
                result
            }
            Step::GoToPage { .. } | Step::IfApp { .. } => Err("this step is not one that is carried out here".to_string().into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macros::tests::script;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|arg| arg.to_string()).collect()
    }

    fn found(kind: Interpreter) -> Option<String> {
        Some(format!("C:\\found\\{:?}.exe", kind).to_lowercase())
    }

    /// Splits a command line the way the C runtime does, to check that quoting round-trips.
    fn split(line: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut current = String::new();
        let mut in_quotes = false;
        let mut started = false;
        let chars: Vec<char> = line.chars().collect();
        let mut index = 0;
        while index < chars.len() {
            let c = chars[index];
            if c == '\\' {
                let mut count = 0;
                while index < chars.len() && chars[index] == '\\' {
                    count += 1;
                    index += 1;
                }
                if index < chars.len() && chars[index] == '"' {
                    current.extend(std::iter::repeat('\\').take(count / 2));
                    if count % 2 == 1 {
                        current.push('"');
                        index += 1;
                    }
                } else {
                    current.extend(std::iter::repeat('\\').take(count));
                }
                started = true;
                continue;
            }
            if c == '"' {
                in_quotes = !in_quotes;
                started = true;
            } else if (c == ' ' || c == '\t') && !in_quotes {
                if started {
                    out.push(std::mem::take(&mut current));
                    started = false;
                }
            } else {
                current.push(c);
                started = true;
            }
            index += 1;
        }
        if started {
            out.push(current);
        }
        out
    }

    fn script_step(interpreter: Interpreter, source: ScriptSource, text: &str, file: &str, script_args: &[&str]) -> Step {
        Step::Script {
            interpreter,
            interpreter_path: String::new(),
            bypass_policy: false,
            interpreter_args: Vec::new(),
            source,
            text: text.into(),
            file: file.into(),
            extension: String::new(),
            args: args(script_args),
            options: ProcessOptions::default(),
        }
    }

    #[test]
    fn arguments_reach_a_program_unchanged() {
        let tricky = args(&[
            "plain", "", "two words", "quote\"inside", "ends with backslash\\", "C:\\Program Files\\App\\", "a\\\"b", "& calc.exe", "%PATH%",
            "$(whoami)", "; rm -rf /", "| more", "`id`", "ünïcödé ✓",
        ]);
        assert_eq!(split(&join_args(&tricky)), tricky);
        assert_eq!(quote_arg("plain"), "plain");
        assert_eq!(quote_arg("two words"), "\"two words\"");
        assert_eq!(quote_arg("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote_arg("dir\\"), "dir\\");
        assert_eq!(quote_arg("my dir\\"), "\"my dir\\\\\"");
        assert_eq!(quote_arg(""), "\"\"");
    }

    #[test]
    fn a_program_is_started_with_its_arguments_and_options() {
        let options = ProcessOptions { cwd: " C:\\work ".into(), timeout_ms: 5_000, capture_lines: 7, success_codes: vec![0, 3], ..ProcessOptions::default() };
        let launch = plan_run("C:\\tools\\build.exe", &args(&["--target", "my app", "x&y"]), &options).unwrap();
        assert_eq!(launch.program, "C:\\tools\\build.exe");
        assert_eq!(launch.arguments, "--target \"my app\" x&y");
        assert_eq!(launch.shown, "build.exe --target \"my app\" x&y");
        assert_eq!(launch.cwd.as_deref(), Some("C:\\work"));
        assert_eq!((launch.window, launch.wait, launch.timeout_ms, launch.capture_lines), (WindowState::Hidden, true, 5_000, 7));
        assert!(launch.succeeded(3) && launch.succeeded(0) && !launch.succeeded(1));
        // A run with a window, or one that is not waited for, keeps no output.
        for window in [WindowState::Normal, WindowState::Minimized] {
            assert_eq!(plan_run("a.exe", &[], &ProcessOptions { window, ..ProcessOptions::default() }).unwrap().capture_lines, 0);
        }
        assert_eq!(plan_run("a.exe", &[], &ProcessOptions { wait: false, ..ProcessOptions::default() }).unwrap().capture_lines, 0);
        assert!(plan_run("  ", &[], &options).is_err());
        assert!(plan_run("a\".exe", &[], &options).is_err());
    }

    #[test]
    fn run_as_administrator_goes_through_a_helper_and_the_permission_prompt() {
        let options = ProcessOptions { as_admin: true, cwd: "C:\\work".into(), window: WindowState::Normal, ..ProcessOptions::default() };
        let launch = plan_run("C:\\tools\\fix it.exe", &args(&["--all", "a b'; calc"]), &options).unwrap();
        assert!(launch.program.to_lowercase().ends_with("powershell.exe"));
        // The helper's command is fixed text; program, arguments and folder are not in it.
        assert!(launch.arguments.contains("Verb='RunAs'") && launch.arguments.contains("WindowStyle='Normal'"));
        assert!(!launch.arguments.contains("fix it") && !launch.arguments.contains("calc") && !launch.arguments.contains("work"));
        assert_eq!(launch.env["UBERDISPLAY_RUN_FILE"], "C:\\tools\\fix it.exe");
        assert_eq!(launch.env["UBERDISPLAY_RUN_ARGS"], "--all \"a b'; calc\"");
        assert_eq!(launch.env["UBERDISPLAY_RUN_DIR"], "C:\\work");
        assert_eq!(launch.window, WindowState::Hidden);
        assert!(launch.shown.ends_with("(as administrator)"));
    }

    #[test]
    fn a_batch_file_goes_through_cmd_and_refuses_what_cmd_would_interpret() {
        let launch = plan_run("C:\\tools\\deploy.cmd", &args(&["prod", "two words", ""]), &ProcessOptions::default()).unwrap();
        assert!(launch.program.to_lowercase().ends_with("\\system32\\cmd.exe"));
        assert_eq!(launch.arguments, "/d /s /c \"\"C:\\tools\\deploy.cmd\" prod \"two words\" \"\"\"");
        for bad in ["a&calc", "%COMSPEC%", "x|y", "a>b", "a<b", "^", "say \"hi\"", "!x!", "line\nbreak"] {
            assert!(plan_run("deploy.cmd", &args(&[bad]), &ProcessOptions::default()).is_err(), "{bad}");
        }
        assert!(batch_arguments("C:\\R&D\\x.cmd", &[]).is_err());
    }

    #[test]
    fn scripts_are_started_through_their_interpreter() {
        let dir = Path::new("C:\\data\\macro_tmp");
        // Windows PowerShell, inline: a file with a byte order mark, run with -File. The
        // execution policy is only bypassed when the owner ticked it.
        let (launch, file) = plan_script(&script("Write-Output 'ü'"), dir, "ud-1", &found).unwrap();
        assert_eq!(launch.program, "c:\\found\\powershell.exe");
        assert_eq!(launch.arguments, "-NoLogo -NoProfile -NonInteractive -File C:\\data\\macro_tmp\\ud-1.ps1");
        let file = file.unwrap();
        assert_eq!(file.path, dir.join("ud-1.ps1"));
        assert_eq!(&file.content[..3], &[0xEF, 0xBB, 0xBF]);
        assert_eq!(&file.content[3..], "Write-Output 'ü'".as_bytes());
        let mut ticked = script("Get-Date");
        if let Step::Script { bypass_policy, interpreter, .. } = &mut ticked {
            *bypass_policy = true;
            *interpreter = Interpreter::Pwsh;
        }
        let (launch, file) = plan_script(&ticked, dir, "ud-1", &found).unwrap();
        assert_eq!(launch.program, "c:\\found\\pwsh.exe");
        assert_eq!(launch.arguments, "-NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File C:\\data\\macro_tmp\\ud-1.ps1");
        assert_eq!(file.unwrap().content, b"Get-Date", "PowerShell 7 reads UTF-8 without a mark");

        // A script file with arguments: nothing is written, the arguments stay arguments.
        let step = script_step(Interpreter::PowerShell, ScriptSource::File, "", "C:\\My Scripts\\build.ps1", &["-Name", "a b; Remove-Item x"]);
        let (launch, file) = plan_script(&step, dir, "ud-2", &found).unwrap();
        assert!(file.is_none());
        assert_eq!(split(&launch.arguments), args(&["-NoLogo", "-NoProfile", "-NonInteractive", "-File", "C:\\My Scripts\\build.ps1", "-Name", "a b; Remove-Item x"]));

        let batch = script_step(Interpreter::Cmd, ScriptSource::Inline, "@echo off\r\necho %1", "", &["hello"]);
        let (launch, file) = plan_script(&batch, dir, "ud-3", &found).unwrap();
        assert_eq!(launch.arguments, "/d /s /c \"\"C:\\data\\macro_tmp\\ud-3.cmd\" hello\"");
        assert_eq!(file.unwrap().content, b"@echo off\r\necho %1");

        for (kind, extension) in [(Interpreter::GitBash, "sh"), (Interpreter::Python, "py"), (Interpreter::Node, "js"), (Interpreter::AutoHotkey, "ahk")] {
            let (launch, file) = plan_script(&script_step(kind, ScriptSource::Inline, "x", "", &["one two"]), dir, "ud-4", &found).unwrap();
            assert_eq!(split(&launch.arguments), args(&[&format!("C:\\data\\macro_tmp\\ud-4.{extension}"), "one two"]), "{kind:?}");
            assert_eq!(file.unwrap().path, dir.join(format!("ud-4.{extension}")));
        }
        let (launch, _) = plan_script(&script_step(Interpreter::Wsl, ScriptSource::File, "", "D:\\scripts\\up date.sh", &["now"]), dir, "ud-5", &found).unwrap();
        assert_eq!(split(&launch.arguments), args(&["-e", "bash", "/mnt/d/scripts/up date.sh", "now"]));
        assert!(wsl_path("\\\\server\\share\\x.sh").is_err());

        // Any program: its own arguments, then the script, then the script's arguments.
        let mut custom = script_step(Interpreter::Custom, ScriptSource::Inline, "print('hi')", "", &["one two"]);
        if let Step::Script { interpreter_path, interpreter_args, extension, .. } = &mut custom {
            *interpreter_path = "C:\\Tools\\lua.exe".into();
            *interpreter_args = args(&["-W", "--"]);
            *extension = "lua".into();
        }
        let (launch, file) = plan_script(&custom, dir, "ud-6", &found).unwrap();
        assert_eq!(launch.program, "C:\\Tools\\lua.exe");
        assert_eq!(split(&launch.arguments), args(&["-W", "--", "C:\\data\\macro_tmp\\ud-6.lua", "one two"]));
        assert_eq!(file.unwrap().path, dir.join("ud-6.lua"));
        // An interpreter that is not installed is said plainly.
        let missing = plan_script(&script_step(Interpreter::Node, ScriptSource::Inline, "x", "", &[]), dir, "ud-7", &|_| None).unwrap_err();
        assert_eq!(missing, "Node.js was not found on this PC");
    }

    #[test]
    fn interpreters_are_found_in_fixed_places_then_on_the_search_path() {
        let var = |name: &str| match name {
            "SystemRoot" => Some("C:\\Windows".to_string()),
            "ProgramFiles" => Some("C:\\Program Files".to_string()),
            "LOCALAPPDATA" => Some("C:\\Users\\me\\AppData\\Local".to_string()),
            _ => None,
        };
        let (fixed, names) = interpreter_places(Interpreter::Pwsh, &var);
        assert_eq!(fixed, vec![PathBuf::from("C:\\Program Files\\PowerShell\\7\\pwsh.exe")]);
        assert_eq!(names, vec!["pwsh.exe"]);
        let search = "C:\\Windows\\System32; C:\\Users\\me\\AppData\\Local\\Microsoft\\WindowsApps ;D:\\tools;;";
        let on_disk = |present: &'static [&'static str]| move |path: &Path| present.contains(&path.to_string_lossy().as_ref());
        // The fixed place wins over the search path.
        assert_eq!(
            find_interpreter(&fixed, &names, search, &on_disk(&["C:\\Program Files\\PowerShell\\7\\pwsh.exe", "D:\\tools\\pwsh.exe"])),
            Some(PathBuf::from("C:\\Program Files\\PowerShell\\7\\pwsh.exe"))
        );
        assert_eq!(find_interpreter(&fixed, &names, search, &on_disk(&["D:\\tools\\pwsh.exe"])), Some(PathBuf::from("D:\\tools\\pwsh.exe")));
        assert_eq!(find_interpreter(&fixed, &names, search, &on_disk(&[])), None);
        // The Store's placeholder python is not Python.
        let (fixed, names) = interpreter_places(Interpreter::Python, &var);
        const STUB: &str = "C:\\Users\\me\\AppData\\Local\\Microsoft\\WindowsApps\\python.exe";
        assert_eq!(find_interpreter(&fixed, &names, search, &on_disk(&[STUB])), None);
        assert_eq!(find_interpreter(&fixed, &names, search, &on_disk(&[STUB, "D:\\tools\\python.exe"])), Some(PathBuf::from("D:\\tools\\python.exe")));
        // Git Bash is never taken from the search path, where bash.exe is the WSL launcher.
        let (fixed, names) = interpreter_places(Interpreter::GitBash, &var);
        assert!(names.is_empty());
        assert!(fixed.contains(&PathBuf::from("C:\\Program Files\\Git\\bin\\bash.exe")));
        assert_eq!(interpreter_places(Interpreter::Wsl, &var).0, vec![PathBuf::from("C:\\Windows\\System32\\wsl.exe")]);
        // The list for the editor names every kind but "other program".
        let all = detect_interpreters();
        assert_eq!(all.len(), 8);
        assert!(all.iter().all(|entry| entry.kind != Interpreter::Custom && !entry.label.is_empty()));
    }

    #[test]
    fn what_is_opened_is_never_part_of_a_command() {
        let target = "https://example.org/?a=1&b=\"x\"; calc.exe $(whoami)";
        let launch = plan_open(target);
        assert!(!launch.arguments.contains("example.org") && !launch.arguments.contains("calc"));
        assert_eq!(launch.env["UBERDISPLAY_OPEN_TARGET"], target);
        assert!(launch.arguments.ends_with("-Command \"Start-Process -FilePath $env:UBERDISPLAY_OPEN_TARGET\""));
    }

    #[test]
    fn a_launch_is_told_which_button_it_is_for_in_safe_characters() {
        let cancel = AtomicBool::new(false);
        let env = StepEnv { cancel: &cancel, dry_run: false, action_id: "build-1", device_id: Some("dev%PATH%&x"), live: None };
        let launch = with_identity(plan_run("a.exe", &[], &ProcessOptions::default()).unwrap(), &env);
        assert_eq!(launch.env["UBERDISPLAY_ACTION_ID"], "build-1");
        assert_eq!(launch.env["UBERDISPLAY_DEVICE_ID"], "devPATHx");
    }

    #[test]
    fn environment_additions_replace_without_regard_to_case() {
        let current = vec![("Path".to_string(), "C:\\Windows".to_string()), ("TEMP".to_string(), "C:\\t".to_string())];
        let mut additions = BTreeMap::new();
        additions.insert("PATH".to_string(), "C:\\mine".to_string());
        additions.insert("NEW_ONE".to_string(), "1".to_string());
        assert_eq!(
            merged_environment(current, &additions),
            vec![("NEW_ONE".to_string(), "1".to_string()), ("PATH".to_string(), "C:\\mine".to_string()), ("TEMP".to_string(), "C:\\t".to_string())]
        );
    }

    #[test]
    fn the_last_lines_of_output_are_kept() {
        let mut tail = Tail::new(3);
        tail.feed(b"one\r\ntwo\r\n\r\nthr");
        assert_eq!(tail.lines(), vec!["one".to_string(), "two".to_string(), "thr".to_string()]);
        tail.feed(b"ee\nfour\nfive without end");
        assert_eq!(tail.lines(), vec!["three".to_string(), "four".to_string(), "five without end".to_string()]);
        let mut long = Tail::new(2);
        long.feed(format!("{}\n\u{1b}[31mred\u{7}\n", "x".repeat(1000)).as_bytes());
        assert_eq!(long.lines()[0].len(), MAX_LINE_CHARS);
        assert_eq!(long.lines()[1], "[31mred");
        let mut none = Tail::new(0);
        none.feed(b"a\nb\n");
        assert!(none.lines().is_empty());
    }

    /// A program that never ends by itself, or ends after a number of looks.
    struct FakeProcess {
        ends_after: Option<u32>,
        code: i64,
        looks: u32,
        killed: u32,
    }

    impl ProcessHandle for FakeProcess {
        fn try_wait(&mut self) -> Result<Option<i64>, String> {
            self.looks += 1;
            Ok(self.ends_after.filter(|after| self.looks > *after).map(|_| self.code))
        }
        fn kill(&mut self) {
            self.killed += 1;
        }
    }

    #[test]
    fn a_program_past_its_time_is_stopped_and_one_that_ends_is_not() {
        let cancel = AtomicBool::new(false);
        let mut stuck = FakeProcess { ends_after: None, code: 0, looks: 0, killed: 0 };
        let started = Instant::now();
        assert_eq!(wait_for(&mut stuck, Duration::from_millis(60), &cancel, Duration::from_millis(5)).unwrap(), Ended::TimedOut);
        assert_eq!(stuck.killed, 1);
        assert!(started.elapsed() >= Duration::from_millis(60) && started.elapsed() < Duration::from_secs(3));

        let mut quick = FakeProcess { ends_after: Some(3), code: 3, looks: 0, killed: 0 };
        assert_eq!(wait_for(&mut quick, Duration::from_secs(5), &cancel, Duration::from_millis(1)).unwrap(), Ended::Exited(3));
        assert_eq!(quick.killed, 0);

        // The owner stops it: stopped at once, whatever time is left.
        cancel.store(true, Ordering::SeqCst);
        let mut stopped = FakeProcess { ends_after: None, code: 0, looks: 0, killed: 0 };
        assert_eq!(wait_for(&mut stopped, Duration::from_secs(60), &cancel, Duration::from_millis(1)).unwrap(), Ended::Cancelled);
        assert_eq!(stopped.killed, 1);
    }

    #[test]
    fn exit_codes_are_judged_by_what_counts_as_success() {
        let plain = plan_run("a.exe", &[], &ProcessOptions::default()).unwrap();
        let lenient = plan_run("a.exe", &[], &ProcessOptions { success_codes: vec![0, 3], ..ProcessOptions::default() }).unwrap();
        let lines = vec!["error CS1002: ; expected".to_string(), "Build FAILED.".to_string()];
        assert_eq!(judge(&plain, 0, Duration::from_millis(1234), &[]).unwrap(), "exit 0 in 1.2 s");
        assert_eq!(judge(&plain, 3, Duration::from_millis(10), &lines).unwrap_err(), "exit 3: error CS1002: ; expected");
        assert_eq!(judge(&plain, -1, Duration::from_millis(2500), &[]).unwrap_err(), "exit -1 after 2.5 s");
        assert_eq!(judge(&lenient, 3, Duration::from_millis(100), &lines).unwrap(), "exit 3 in 0.1 s");
        assert!(judge(&lenient, 1, Duration::from_millis(100), &[]).is_err());
    }

    #[test]
    fn a_dry_run_carries_nothing_out() {
        let cancel = AtomicBool::new(false);
        let env = StepEnv { cancel: &cancel, dry_run: true, action_id: "x", device_id: None, live: None };
        let started = Instant::now();
        for step in [
            script("exit 1"),
            Step::Keys { keys: "Ctrl+C".into(), hold_ms: 25, gap_ms: 35 },
            Step::Text { text: "hello".into(), char_delay_ms: 0 },
            Step::Open { target: "https://example.org".into() },
            Step::Run { program: "definitely-not-a-program.exe".into(), args: Vec::new(), options: ProcessOptions::default() },
            Step::Delay { ms: 30_000 },
            Step::Media { key: MediaKey::Lock },
        ] {
            assert_eq!(RealRunner.run_step(&step, &env).unwrap().note.as_deref(), Some("dry run: not carried out"));
        }
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn waiting_stops_when_asked_to() {
        let cancel = AtomicBool::new(true);
        let env = StepEnv { cancel: &cancel, dry_run: false, action_id: "x", device_id: None, live: None };
        let started = Instant::now();
        assert!(pause(30_000, &env).is_err());
        assert!(started.elapsed() < Duration::from_secs(2));
        cancel.store(false, Ordering::SeqCst);
        assert!(pause(15, &env).is_ok());
    }

    // The tests below start real programs, and only ones that are part of Windows and change
    // nothing: `cmd /c exit`, `cmd /c echo`, and `ping` to this PC itself as a way to wait.

    #[cfg(windows)]
    fn cmd(arguments: &str, options: &ProcessOptions) -> Launch {
        let mut launch = Launch::new(system32("cmd.exe"), arguments.to_string(), options);
        launch.cwd = Some(std::env::temp_dir().display().to_string());
        launch
    }

    #[cfg(windows)]
    #[test]
    fn live_a_harmless_program_reports_its_exit_code_and_output_without_administrator_rights() {
        // Whoever runs the tests, what is started has no administrator rights.
        assert_eq!(os::launch_token_is_elevated(), Ok(false));
        let cancel = AtomicBool::new(false);
        let env = StepEnv { cancel: &cancel, dry_run: false, action_id: "x", device_id: None, live: None };
        let failed = execute(&cmd("/d /c exit 3", &ProcessOptions::default()), &env).unwrap_err();
        assert_eq!(failed.output.exit_code, Some(3));
        assert!(failed.message.starts_with("exit 3 after"), "{}", failed.message);
        let lenient = ProcessOptions { success_codes: vec![3], ..ProcessOptions::default() };
        let passed = execute(&cmd("/d /c exit 3", &lenient), &env).unwrap();
        assert_eq!(passed.exit_code, Some(3));
        assert!(passed.summary.unwrap().starts_with("exit 3 in "));

        let mut launch = cmd("/d /c echo one& echo %UBERDISPLAY_TEST_VALUE%& echo three", &ProcessOptions { capture_lines: 2, ..ProcessOptions::default() });
        launch.env.insert("UBERDISPLAY_TEST_VALUE".to_string(), "two words".to_string());
        let output = execute(&launch, &env).unwrap();
        assert_eq!(output.lines, vec!["two words".to_string(), "three".to_string()]);
        assert_eq!(output.exit_code, Some(0));
        assert_eq!(output.command.as_deref(), Some("cmd.exe /d /c echo one& echo %UBERDISPLAY_TEST_VALUE%& echo three"));

        let missing = execute(&Launch::new("C:\\no-such-folder\\no-such-program.exe".into(), String::new(), &ProcessOptions::default()), &env).unwrap_err();
        assert!(missing.message.starts_with("it could not be started"), "{}", missing.message);
    }

    #[cfg(windows)]
    #[test]
    fn live_a_program_past_its_time_limit_is_stopped_with_what_it_started() {
        let cancel = AtomicBool::new(false);
        let env = StepEnv { cancel: &cancel, dry_run: false, action_id: "x", device_id: None, live: None };
        // cmd starts ping, which would take about 30 s.
        let options = ProcessOptions { timeout_ms: 400, capture_lines: 0, ..ProcessOptions::default() };
        let started = Instant::now();
        let error = execute(&cmd("/d /c ping -n 30 127.0.0.1", &options), &env).unwrap_err();
        assert_eq!(error.message, "stopped after 1 s (its time limit)");
        assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
        // Stopped by the owner: the same, at once.
        let cancel = AtomicBool::new(false);
        let env = StepEnv { cancel: &cancel, dry_run: false, action_id: "x", device_id: None, live: None };
        let options = ProcessOptions { timeout_ms: 30_000, ..ProcessOptions::default() };
        let started = Instant::now();
        let error = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                cancel.store(true, Ordering::SeqCst);
            });
            execute(&cmd("/d /c ping -n 30 127.0.0.1", &options), &env).unwrap_err()
        });
        assert_eq!(error.message, "stopped");
        assert!(started.elapsed() < Duration::from_secs(8));
    }
}
