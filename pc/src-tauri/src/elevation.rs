//! Administrator rights: whether the app has them, and running the few operations that need
//! them through one narrow path.
//!
//! By default the app runs without administrator rights. An operation that needs them (the
//! driver service, the driver itself) starts this same program again with
//! `--elevated-task <name> [<arguments>] [--result <file>]` through the `runas` verb, so
//! Windows shows its own prompt. That second process does the one task and exits; its exit
//! code is the Windows error number (0 for success), and the result file (when it could be
//! written) adds what went wrong in words. Only the task names listed here are accepted, each
//! with its own fixed set of argument values, and nothing else on the command line is run. No
//! prompt is ever bypassed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::driver_errors::{self as explain, Target, ERROR_ACCESS_DENIED, ERROR_CANCELLED, ERROR_INSTALL_FAILURE};
use crate::driver_state::{self, Recovery, Scm, ServiceAction, ServiceDetails, StartType};
use crate::errors::CommandError;

/// The argument that makes the program do one task and exit.
pub const TASK_ARGUMENT: &str = "--elevated-task";
/// Followed by the file the helper writes its result to.
pub const RESULT_ARGUMENT: &str = "--result";
/// The argument given to a copy that was started with administrator rights on purpose, so it
/// does not try again.
pub const STARTED_ELEVATED_ARGUMENT: &str = "--started-elevated";
/// Followed by the process id of the copy that started this one with administrator rights.
pub const HANDOFF_ARGUMENT: &str = "--handoff";
/// The start of a result file's name; 32 lowercase hexadecimal digits and `.json` follow.
pub const RESULT_FILE_PREFIX: &str = "uberdisplay-elevated-";

const ERROR_INVALID_PARAMETER: u32 = 87;

pub mod codes {
    /// A development build does not restart itself with administrator rights.
    pub const DEV_BUILD: &str = "elevation.devBuild";
    /// The copy with administrator rights did not come up.
    pub const RELAUNCH_FAILED: &str = "elevation.relaunchFailed";
}

/// Whether this is a development build (`cargo build` / `tauri dev`): its pages come from a
/// page server that stops with the window that started it.
pub fn is_dev_build() -> bool {
    cfg!(debug_assertions)
}

/// The operations that may run with administrator rights. Nothing else can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    ServiceInstall,
    ServiceStart,
    ServiceStop,
    ServiceRestart,
    ServiceRemove,
    ServiceSetStartType,
    ServiceSetRecovery,
    DriverInstall,
    DriverUninstall,
    DriverEnable,
    DriverDisable,
}

/// What a task takes after its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Takes {
    Nothing,
    /// `automatic`, `delayed`, `manual` or `disabled`.
    StartType,
    /// `on|off <restarts 0-3> <seconds 1-3600>`.
    Recovery,
}

impl Task {
    pub const ALL: [Task; 11] = [
        Task::ServiceInstall,
        Task::ServiceStart,
        Task::ServiceStop,
        Task::ServiceRestart,
        Task::ServiceRemove,
        Task::ServiceSetStartType,
        Task::ServiceSetRecovery,
        Task::DriverInstall,
        Task::DriverUninstall,
        Task::DriverEnable,
        Task::DriverDisable,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Task::ServiceInstall => "service-install",
            Task::ServiceStart => "service-start",
            Task::ServiceStop => "service-stop",
            Task::ServiceRestart => "service-restart",
            Task::ServiceRemove => "service-remove",
            Task::ServiceSetStartType => "service-set-start-type",
            Task::ServiceSetRecovery => "service-set-recovery",
            Task::DriverInstall => "driver-install",
            Task::DriverUninstall => "driver-uninstall",
            Task::DriverEnable => "driver-enable",
            Task::DriverDisable => "driver-disable",
        }
    }

    /// What was not done when the task fails, to finish "..., so <this>".
    pub fn consequence(self) -> &'static str {
        match self {
            Task::ServiceInstall => "so the driver service was not installed",
            Task::ServiceStart => "so the driver service was not started",
            Task::ServiceStop => "so the driver service was not stopped",
            Task::ServiceRestart => "so the driver service was not restarted",
            Task::ServiceRemove => "so the driver service was not removed",
            Task::ServiceSetStartType => "so the startup type of the driver service was not changed",
            Task::ServiceSetRecovery => "so what happens when the driver service stops unexpectedly was not changed",
            Task::DriverInstall => "so the virtual display driver was not installed",
            Task::DriverUninstall => "so the virtual display driver was not removed",
            Task::DriverEnable => "so the virtual display driver was not turned on",
            Task::DriverDisable => "so the virtual display driver was not turned off",
        }
    }

    fn target(self) -> Target {
        match self {
            Task::ServiceInstall
            | Task::ServiceStart
            | Task::ServiceStop
            | Task::ServiceRestart
            | Task::ServiceRemove
            | Task::ServiceSetStartType
            | Task::ServiceSetRecovery => Target::ServiceControl,
            _ => Target::DriverSetup,
        }
    }

    fn takes(self) -> Takes {
        match self {
            Task::ServiceSetStartType => Takes::StartType,
            Task::ServiceSetRecovery => Takes::Recovery,
            _ => Takes::Nothing,
        }
    }

    /// The task with exactly this name. Names are matched whole; anything else is refused.
    pub fn from_name(name: &str) -> Option<Task> {
        Task::ALL.into_iter().find(|task| task.name() == name)
    }
}

/// The values a task was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Params {
    None,
    StartType(StartType),
    Recovery(Recovery),
}

/// One task with its values, checked: only a call that `TaskCall::parse` accepts can be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskCall {
    pub task: Task,
    pub params: Params,
}

fn refused(why: impl Into<String>) -> CommandError {
    CommandError::new(crate::errors::codes::INVALID_VALUE, why).with_hint("Only the app starts this, with a task from its fixed list.")
}

/// A whole number of 1 to 4 decimal digits, at most `max`. Nothing else: no sign, no space.
fn small_number(text: &str, max: u32) -> Option<u32> {
    if text.is_empty() || text.len() > 4 || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u32>().ok().filter(|value| *value <= max)
}

impl TaskCall {
    /// A task that takes nothing.
    pub fn plain(task: Task) -> Result<TaskCall, CommandError> {
        match task.takes() {
            Takes::Nothing => Ok(TaskCall { task, params: Params::None }),
            _ => Err(refused(format!("The task {} needs values.", task.name()))),
        }
    }

    pub fn set_start_type(start: StartType) -> TaskCall {
        TaskCall { task: Task::ServiceSetStartType, params: Params::StartType(start) }
    }

    pub fn set_recovery(recovery: Recovery) -> Result<TaskCall, CommandError> {
        let recovery = recovery.validate().map_err(|why| CommandError::new(crate::errors::codes::INVALID_VALUE, why))?;
        Ok(TaskCall { task: Task::ServiceSetRecovery, params: Params::Recovery(recovery) })
    }

    /// The name and the values as words for the command line.
    pub fn arguments(&self) -> Vec<String> {
        let mut words = vec![self.task.name().to_string()];
        match self.params {
            Params::None => {}
            Params::StartType(start) => words.push(start.word().to_string()),
            Params::Recovery(recovery) => {
                words.push(if recovery.restart_on_failure { "on" } else { "off" }.to_string());
                words.push(recovery.retries.to_string());
                words.push(recovery.delay_seconds.to_string());
            }
        }
        words
    }

    /// Reads the name and values back. Every value is checked against its fixed set or range.
    pub fn parse(words: &[String]) -> Result<TaskCall, CommandError> {
        let Some((name, values)) = words.split_first() else {
            return Err(refused("No task was named."));
        };
        let Some(task) = Task::from_name(name) else {
            return Err(refused(format!("\"{}\" is not a task that may run with administrator rights.", name.chars().take(40).collect::<String>())));
        };
        let params = match (task.takes(), values) {
            (Takes::Nothing, []) => Params::None,
            (Takes::Nothing, _) => return Err(refused(format!("The task {} takes no values.", task.name()))),
            (Takes::StartType, [word]) => match StartType::from_word(word) {
                Some(start) => Params::StartType(start),
                None => return Err(refused("The startup type must be automatic, delayed, manual or disabled.")),
            },
            (Takes::Recovery, [switch, retries, delay]) => {
                let restart_on_failure = match switch.as_str() {
                    "on" => true,
                    "off" => false,
                    _ => return Err(refused("Restarting must be on or off.")),
                };
                let (Some(retries), Some(delay_seconds)) =
                    (small_number(retries, driver_state::MAX_RECOVERY_RETRIES), small_number(delay, driver_state::MAX_RECOVERY_DELAY_SECONDS))
                else {
                    return Err(refused("The number of restarts or the wait before one is out of range."));
                };
                let recovery = Recovery { restart_on_failure, retries, delay_seconds }.validate().map_err(refused)?;
                Params::Recovery(recovery)
            }
            _ => return Err(refused(format!("The task {} was given the wrong number of values.", task.name()))),
        };
        Ok(TaskCall { task, params })
    }
}

/// What a helper copy was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperRequest {
    pub call: TaskCall,
    /// Where to write the result, already checked for its shape.
    pub result: Option<PathBuf>,
}

/// A result file's path, when it has exactly the shape the app makes: an absolute path, no
/// `.` or `..` in it, and the name `uberdisplay-elevated-<32 lowercase hex>.json`.
pub fn parse_result_path(text: &str) -> Option<PathBuf> {
    use std::path::Component;
    let path = Path::new(text);
    if !path.is_absolute() || !path.components().all(|part| matches!(part, Component::Prefix(_) | Component::RootDir | Component::Normal(_))) {
        return None;
    }
    let name = path.file_name()?.to_str()?;
    let hex = name.strip_prefix(RESULT_FILE_PREFIX)?.strip_suffix(".json")?;
    (hex.len() == 32 && hex.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))).then(|| path.to_path_buf())
}

/// Where the helper may write its result: only straight into this account's own temporary
/// folder. A path into another folder (an administrator approving under another account has
/// another one) is not written to; the exit code still carries the result.
pub fn result_target<'a>(path: &'a Path, temp: &Path) -> Option<&'a Path> {
    (path.parent()? == temp).then_some(path)
}

/// Reads the command line of a helper copy (without the program name). `None` when this is
/// not a helper copy. A helper copy with an unknown task, a value outside its fixed set or
/// range, anything extra, or a result path of another shape is refused.
pub fn parse_task(arguments: &[String]) -> Option<Result<HelperRequest, CommandError>> {
    if arguments.first().map(String::as_str) != Some(TASK_ARGUMENT) {
        return None;
    }
    let rest = &arguments[1..];
    let (words, result) = match rest.iter().position(|word| word == RESULT_ARGUMENT) {
        None => (rest, None),
        Some(at) if at + 2 == rest.len() => match parse_result_path(&rest[at + 1]) {
            Some(path) => (&rest[..at], Some(path)),
            None => return Some(Err(refused("The result file is not one the app makes."))),
        },
        Some(_) => return Some(Err(refused("The result file must be named last, once."))),
    };
    Some(TaskCall::parse(words).map(|call| HelperRequest { call, result }))
}

/// What the helper writes to its result file, and the parent reads back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ResultFile {
    /// The same number as the exit code.
    pub exit: u32,
    /// A code from `PASSTHROUGH_CODES`, when the helper explained the failure itself.
    pub code: Option<String>,
    pub message: Option<String>,
    pub hint: Option<String>,
    /// What went wrong in the helper's own words (a tool's output, a Windows message).
    pub detail: Option<String>,
}

/// The codes a helper's own explanation may carry back to the app. Any other code falls back
/// to the explanation of the exit code.
pub const PASSTHROUGH_CODES: &[&str] = &[
    explain::codes::DRIVER_NOT_RUNNING,
    explain::codes::SERVICE_NOT_RUNNING,
    explain::codes::SERVICE_MISSING,
    explain::codes::SERVICE_STOPPED,
    explain::codes::SERVICE_EXISTS,
    explain::codes::SERVICE_FILE_MISSING,
    explain::codes::BUSY,
    explain::codes::NOT_RESPONDING,
    explain::codes::VERSION_MISMATCH,
    explain::codes::DISABLED,
    explain::codes::DEPENDENCY_FAILED,
    explain::codes::OS_UNSUPPORTED,
    explain::codes::FAILED,
    crate::errors::codes::INVALID_VALUE,
    crate::errors::codes::NOT_SUPPORTED,
];

/// Why a task failed in the helper: the Windows error number (the exit code), and the
/// explanation when the helper has one of its own.
#[derive(Debug, Clone)]
pub struct TaskFailure {
    pub exit: u32,
    pub error: Option<CommandError>,
    pub detail: Option<String>,
}

impl TaskFailure {
    pub fn code(exit: u32) -> TaskFailure {
        TaskFailure { exit: exit.max(1), error: None, detail: None }
    }

    /// A failure the helper explained itself, such as a refused pre-install check.
    pub fn from_error(exit: u32, error: CommandError) -> TaskFailure {
        TaskFailure { exit: exit.max(1), error: Some(error), detail: None }
    }

    /// A tool's failure text: its Windows error number when it names one.
    fn from_text(text: String) -> TaskFailure {
        TaskFailure { exit: explain::code_in(&text).unwrap_or(ERROR_INSTALL_FAILURE).max(1), error: None, detail: Some(text) }
    }

    pub fn to_file(&self) -> ResultFile {
        ResultFile {
            exit: self.exit,
            code: self.error.as_ref().map(|error| error.code.to_string()),
            message: self.error.as_ref().map(|error| error.message.clone()),
            hint: self.error.as_ref().and_then(|error| error.hint.clone()),
            detail: self.error.as_ref().and_then(|error| error.detail.clone()).or_else(|| self.detail.clone()),
        }
    }
}

/// Does the task in this process.
fn perform(call: TaskCall) -> Result<(), TaskFailure> {
    use crate::vdd_ops;
    let scm = driver_state::system_scm();
    let windows = |result: Result<(), u32>| result.map_err(TaskFailure::code);
    let driver = |result: Result<(), String>| result.map_err(TaskFailure::from_text);
    match (call.task, call.params) {
        (Task::ServiceInstall, _) => windows(driver_state::service_binary().and_then(|binary| driver_state::install_service(&binary))),
        (Task::ServiceStart, _) => windows(driver_state::control_with(scm, ServiceAction::Start)),
        (Task::ServiceStop, _) => windows(driver_state::control_with(scm, ServiceAction::Stop)),
        (Task::ServiceRestart, _) => windows(driver_state::control_with(scm, ServiceAction::Restart)),
        (Task::ServiceRemove, _) => windows(driver_state::remove_service()),
        (Task::ServiceSetStartType, Params::StartType(start)) => windows(driver_state::set_start_type_with(scm, start)),
        (Task::ServiceSetRecovery, Params::Recovery(recovery)) => windows(driver_state::set_recovery_with(scm, recovery)),
        (Task::ServiceSetStartType | Task::ServiceSetRecovery, _) => Err(TaskFailure::code(ERROR_INVALID_PARAMETER)),
        (Task::DriverInstall, _) => {
            // parent: call driver_signing::require_installable here
            driver(vdd_ops::install_from_vendor())
        }
        (Task::DriverUninstall, _) => driver(vdd_ops::uninstall()),
        (Task::DriverEnable, _) => driver(vdd_ops::enable()),
        (Task::DriverDisable, _) => driver(vdd_ops::disable()),
    }
}

/// Writes the result file: a new file only (an existing file or link there is not followed).
fn write_result(path: &Path, result: &ResultFile) {
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        if let Ok(text) = serde_json::to_vec(result) {
            let _ = file.write_all(&text);
        }
    }
}

/// Reads and removes a result file the helper wrote. `None` when there is none.
fn take_result(path: &Path) -> Option<ResultFile> {
    let text = std::fs::read(path).ok();
    let _ = std::fs::remove_file(path);
    serde_json::from_slice(&text?).ok()
}

/// For `main`: when this process was started as a helper copy, does its task and gives the
/// exit code; otherwise `None` and the app starts as usual. A helper copy that is not
/// elevated does nothing and reports "access denied". It shows no window and prints nothing.
pub fn run_helper(arguments: &[String]) -> Option<i32> {
    let request = parse_task(arguments)?;
    // Not in the tests: the test runner's own output goes to the console.
    #[cfg(not(test))]
    platform::detach_console();
    let request = match request {
        Ok(request) => request,
        Err(_) => return Some(ERROR_INVALID_PARAMETER as i32),
    };
    let target = request.result.as_deref().and_then(|path| result_target(path, &std::env::temp_dir()).map(Path::to_path_buf));
    let outcome = if platform::raw_status().elevated { perform(request.call) } else { Err(TaskFailure::code(ERROR_ACCESS_DENIED)) };
    let file = match &outcome {
        Ok(()) => ResultFile::default(),
        Err(failure) => failure.to_file(),
    };
    if let Some(path) = target {
        write_result(&path, &file);
    }
    Some(file.exit as i32)
}

/// What Windows says about this process and account, before it is put into words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RawStatus {
    /// The process has administrator rights now.
    pub elevated: bool,
    /// The account has a second, full token: it is an administrator and can approve a prompt.
    pub split_token: bool,
    /// User Account Control is on (`EnableLUA`). `None` when it could not be read.
    pub uac_enabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ElevationStatus {
    pub elevated: bool,
    /// This account can approve the Windows prompt itself.
    pub can_elevate: bool,
    /// Another account's password is needed at the prompt.
    pub needs_other_account: bool,
    pub uac_enabled: Option<bool>,
    /// One line for the Driver view and the diagnostics.
    pub headline: String,
    pub explanation: String,
    /// The owner chose "Start with administrator rights".
    pub start_elevated: bool,
    /// This is a development build: the app does not restart itself with administrator rights.
    pub dev_build: bool,
    /// Why "Start with administrator rights" and "Restart as administrator now" do not apply,
    /// when they do not.
    pub restart_note: Option<String>,
}

/// The one line about development builds, for the status and the event log.
pub const DEV_BUILD_NOTE: &str = "Start with administrator rights does not apply to development builds: the setting is saved but ignored, and the app does not restart itself with administrator rights. Single driver and service actions still ask for permission one at a time.";

pub fn describe(raw: RawStatus, start_elevated: bool, dev: bool) -> ElevationStatus {
    let (headline, explanation, needs_other) = if raw.elevated {
        (
            "Administrator rights: yes",
            "The app runs with administrator rights. Driver and service actions need no further permission, and remote input reaches windows that run as administrator.".to_string(),
            false,
        )
    } else if raw.split_token {
        (
            "Administrator rights: no (asked for when needed)",
            "The app runs without administrator rights. Actions that need them show the Windows permission prompt first; nothing is changed if it is declined.".to_string(),
            false,
        )
    } else if raw.uac_enabled == Some(false) {
        (
            "Administrator rights: no, and this account cannot be given them",
            "User Account Control is off and this account is not an administrator, so Windows cannot ask for permission. Sign in with an administrator account to install or change the driver.".to_string(),
            true,
        )
    } else {
        (
            "Administrator rights: no (an administrator's password is needed)",
            "This account is not an administrator. Actions that need administrator rights show the Windows prompt, which asks for an administrator's name and password.".to_string(),
            true,
        )
    };
    ElevationStatus {
        elevated: raw.elevated,
        can_elevate: raw.elevated || raw.split_token,
        needs_other_account: needs_other,
        uac_enabled: raw.uac_enabled,
        headline: headline.to_string(),
        explanation,
        start_elevated,
        dev_build: dev,
        restart_note: dev.then(|| DEV_BUILD_NOTE.to_string()),
    }
}

pub fn status() -> ElevationStatus {
    describe(platform::raw_status(), settings().start_elevated, is_dev_build())
}

/// Starts copies of this program with administrator rights. The tests use a fake, so no test
/// ever shows the Windows prompt.
pub trait Launcher {
    /// Runs a helper copy with these arguments, hidden, and waits for its exit code. The error
    /// is the Windows error number (1223 when the prompt was declined).
    fn run_task(&self, arguments: &[String]) -> Result<u32, u32>;
    /// Starts the app again with these arguments in `directory`, and waits (at most `timeout`)
    /// until the new copy sets the event `ready_event`, or ends.
    fn relaunch(&self, arguments: &[String], directory: Option<&Path>, ready_event: &str, timeout: Duration) -> Result<Handoff, u32>;
}

/// How a relaunch went once Windows started the new copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handoff {
    /// The new copy said it is up; this one should close.
    Ready,
    /// The new copy ended before it said so, with this exit code.
    Exited(u32),
    /// The new copy did not say so in time.
    TimedOut,
}

/// The exit code of a helper copy (or the failure to start one) as a result. `can_approve`
/// says whether this account could have approved the prompt itself; `file` is what the helper
/// wrote, when it could.
pub fn outcome(task: Task, started: Result<u32, u32>, can_approve: bool, file: Option<ResultFile>) -> Result<(), CommandError> {
    match started {
        Ok(0) => Ok(()),
        Ok(ERROR_INVALID_PARAMETER) => Err(CommandError::new(crate::errors::codes::INVALID_VALUE, "The helper refused the task.")
            .with_hint("This is a fault in the app, not in the PC. Copy the details and report it.")
            .with_detail(format!("task {}", task.name()))),
        Ok(code) | Err(code) => {
            let mut error = explain::explain(task.target(), code, task.consequence());
            if started == Err(ERROR_CANCELLED) && !can_approve {
                return Err(CommandError::new(explain::codes::ELEVATION_UNAVAILABLE, "Administrator permission was not given, so nothing was changed.")
                    .with_hint("This account is not an administrator: the Windows prompt needs an administrator's name and password.")
                    .with_detail(error.detail.unwrap_or_default()));
            }
            if let Some(file) = file.filter(|file| file.exit == code && started.is_ok()) {
                let own = file.code.as_deref().and_then(|wanted| PASSTHROUGH_CODES.iter().copied().find(|known| *known == wanted));
                match (own, file.message) {
                    (Some(own), Some(message)) => {
                        let mut explained = CommandError::new(own, message);
                        explained.hint = file.hint.or(error.hint.take());
                        explained.detail = Some(match file.detail {
                            Some(detail) => format!("{} [{detail}]", error.detail.unwrap_or_default()),
                            None => error.detail.unwrap_or_default(),
                        });
                        return Err(explained);
                    }
                    _ => {
                        if let Some(detail) = file.detail {
                            error.detail = Some(format!("{} [{detail}]", error.detail.unwrap_or_default()));
                        }
                    }
                }
            }
            Err(error)
        }
    }
}

/// A new result file path in this account's temporary folder. Nothing is created here.
fn new_result_path() -> Option<PathBuf> {
    let bytes = crate::pairing::random_bytes::<16>().ok()?;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Some(std::env::temp_dir().join(format!("{RESULT_FILE_PREFIX}{hex}.json")))
}

/// Runs a task with administrator rights: here when the app already has them, otherwise in a
/// helper copy after the Windows prompt. Blocks until the task is done.
pub fn run_call(call: TaskCall) -> Result<(), CommandError> {
    run_call_with(&platform::Shell, platform::raw_status(), call)
}

/// `run_call` with the launcher and the rights passed in, for the tests.
pub fn run_call_with(launcher: &dyn Launcher, raw: RawStatus, call: TaskCall) -> Result<(), CommandError> {
    let (started, file) = if raw.elevated {
        match perform(call) {
            Ok(()) => (Ok(0), None),
            Err(failure) => (Ok(failure.exit), Some(failure.to_file())),
        }
    } else {
        let result = new_result_path();
        let mut arguments = vec![TASK_ARGUMENT.to_string()];
        arguments.extend(call.arguments());
        if let Some(path) = &result {
            arguments.push(RESULT_ARGUMENT.to_string());
            arguments.push(path.display().to_string());
        }
        let started = launcher.run_task(&arguments);
        (started, result.as_deref().and_then(take_result))
    };
    let result = outcome(call.task, started, raw.elevated || raw.split_token, file);
    match &result {
        Ok(()) => crate::event_log::info(None, "elevation.task.done", format!("{} done", call.task.name())),
        Err(error) => crate::event_log::warning(
            None,
            "elevation.task.failed",
            format!("{} failed: {} [{}]", call.task.name(), error.message, error.detail.as_deref().unwrap_or("")),
        ),
    }
    result
}

/// Runs a task that takes no values (`run_call` for the others).
pub fn run(task: Task) -> Result<(), CommandError> {
    run_call(TaskCall::plain(task)?)
}

// ---------------------------------------------------------------------------------------------
// The driver service: direct when allowed, else through the helper
// ---------------------------------------------------------------------------------------------

/// Starts, stops or restarts the driver service: straight away when this process may (it has
/// administrator rights, or the service lets signed-in users start and stop it), otherwise
/// through the helper after the Windows prompt. Answers with the service as it is afterwards.
pub fn control_service(action: ServiceAction) -> Result<ServiceDetails, CommandError> {
    control_service_with(driver_state::system_scm(), platform::raw_status().elevated, action, run_call)?;
    Ok(driver_state::service_details())
}

/// `control_service` with the service manager, the rights and the helper passed in.
pub fn control_service_with(
    scm: &dyn Scm,
    elevated: bool,
    action: ServiceAction,
    elevate: impl FnOnce(TaskCall) -> Result<(), CommandError>,
) -> Result<(), CommandError> {
    let task = match action {
        ServiceAction::Start => Task::ServiceStart,
        ServiceAction::Stop => Task::ServiceStop,
        ServiceAction::Restart => Task::ServiceRestart,
    };
    if elevated || scm.user_can_control() {
        match driver_state::control_with(scm, action) {
            Ok(()) => return Ok(()),
            // Allowed to open it but refused all the same: ask for permission instead.
            Err(ERROR_ACCESS_DENIED) if !elevated => {}
            Err(code) => return Err(explain::explain(Target::ServiceControl, code, task.consequence())),
        }
    }
    elevate(TaskCall::plain(task)?)
}

/// Sets how the driver service starts. Always needs administrator rights.
pub fn set_service_start_type(start: StartType) -> Result<ServiceDetails, CommandError> {
    config_with(driver_state::system_scm(), platform::raw_status().elevated, TaskCall::set_start_type(start), run_call)?;
    Ok(driver_state::service_details())
}

/// Sets whether Windows restarts the driver service when it stops unexpectedly. Always needs
/// administrator rights. Values out of range are refused before anything is asked.
pub fn set_service_recovery(recovery: Recovery) -> Result<ServiceDetails, CommandError> {
    config_with(driver_state::system_scm(), platform::raw_status().elevated, TaskCall::set_recovery(recovery)?, run_call)?;
    Ok(driver_state::service_details())
}

fn config_with(scm: &dyn Scm, elevated: bool, call: TaskCall, elevate: impl FnOnce(TaskCall) -> Result<(), CommandError>) -> Result<(), CommandError> {
    if !elevated {
        return elevate(call);
    }
    let result = match call.params {
        Params::StartType(start) => driver_state::set_start_type_with(scm, start),
        Params::Recovery(recovery) => driver_state::set_recovery_with(scm, recovery),
        Params::None => Err(ERROR_INVALID_PARAMETER),
    };
    result.map_err(|code| explain::explain(Target::ServiceControl, code, call.task.consequence()))
}

// ---------------------------------------------------------------------------------------------
// Starting the whole app again with administrator rights
// ---------------------------------------------------------------------------------------------

/// The event a relaunched copy sets once it is up, named by the process id of the copy that
/// started it.
pub fn handoff_event_name(pid: u32) -> String {
    format!(r"Local\UberDisplayElevatedUp-{pid}")
}

/// Quotes one argument for a Windows command line, so it reads back as the same one argument.
pub fn quote_argument(argument: &str) -> String {
    if !argument.is_empty() && !argument.contains([' ', '\t', '\n', '\x0b', '"']) {
        return argument.to_string();
    }
    let mut quoted = String::from("\"");
    let mut backslashes = 0usize;
    for ch in argument.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                quoted.push_str(&"\\".repeat(backslashes * 2 + 1));
                quoted.push('"');
                backslashes = 0;
            }
            _ => {
                quoted.push_str(&"\\".repeat(backslashes));
                backslashes = 0;
                quoted.push(ch);
            }
        }
    }
    quoted.push_str(&"\\".repeat(backslashes * 2));
    quoted.push('"');
    quoted
}

/// The arguments of the relaunched copy: the same as this one's, without the app's own
/// relaunch flags, then `--started-elevated --handoff <pid>`.
pub fn relaunch_arguments(current: &[String], pid: u32) -> Vec<String> {
    let mut kept = Vec::new();
    let mut words = current.iter();
    while let Some(word) = words.next() {
        if word == STARTED_ELEVATED_ARGUMENT {
            continue;
        }
        if word == HANDOFF_ARGUMENT {
            words.next();
            continue;
        }
        kept.push(word.clone());
    }
    kept.extend([STARTED_ELEVATED_ARGUMENT.to_string(), HANDOFF_ARGUMENT.to_string(), pid.to_string()]);
    kept
}

/// The process id after `--handoff`, when it is one: 1 to 10 decimal digits, not zero.
pub fn parse_handoff(arguments: &[String]) -> Option<u32> {
    let at = arguments.iter().position(|word| word == HANDOFF_ARGUMENT)?;
    let value = arguments.get(at + 1)?;
    if value.is_empty() || value.len() > 10 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    value.parse::<u32>().ok().filter(|pid| *pid != 0)
}

fn dev_build_error() -> CommandError {
    CommandError::new(
        codes::DEV_BUILD,
        "A development build cannot restart itself with administrator rights: its page server stops with the old window.",
    )
    .with_hint("Start the dev runner from a terminal opened as administrator instead. Single driver and service actions still ask for permission one at a time.")
}

/// How long the old copy waits for the new one to say it is up.
pub const HANDOFF_TIMEOUT: Duration = Duration::from_secs(60);

/// `restart_elevated` with everything passed in, for the tests.
pub fn restart_elevated_with(launcher: &dyn Launcher, dev: bool, current: &[String], pid: u32, directory: Option<&Path>) -> Result<(), CommandError> {
    if dev {
        return Err(dev_build_error());
    }
    let keeps = "This window keeps running without administrator rights.";
    match launcher.relaunch(&relaunch_arguments(current, pid), directory, &handoff_event_name(pid), HANDOFF_TIMEOUT) {
        Ok(Handoff::Ready) => Ok(()),
        Ok(Handoff::Exited(code)) => Err(CommandError::new(
            codes::RELAUNCH_FAILED,
            format!("The copy of the app with administrator rights stopped before it was ready. {keeps}"),
        )
        .with_hint("Try again. If it keeps stopping, copy the details and report it.")
        .with_detail(format!("exit code {code}"))),
        Ok(Handoff::TimedOut) => Err(CommandError::new(
            codes::RELAUNCH_FAILED,
            format!("The copy of the app with administrator rights did not report that it was ready within {} seconds. {keeps}", HANDOFF_TIMEOUT.as_secs()),
        )
        .with_hint("If a second window opened, close one of them. Then try again.")),
        Err(ERROR_CANCELLED) => Err(CommandError::new(explain::codes::ELEVATION_CANCELLED, format!("Administrator permission was not given, so nothing was changed. {keeps}"))
            .with_hint("Try again and choose Yes when Windows asks.")),
        Err(code) => Err(CommandError::new(codes::RELAUNCH_FAILED, format!("Windows could not start the app with administrator rights. {keeps}"))
            .with_hint("Try again. If it keeps failing, copy the details and report it.")
            .with_detail(format!("Windows error {code}{}", explain::os_message(code).map(|text| format!(": {text}")).unwrap_or_default()))),
    }
}

/// Starts the app again with administrator rights (after the Windows prompt) with the same
/// arguments and working folder, and waits until the new copy is up. The caller exits when
/// this succeeds. A development build refuses: its page server would stop with this window.
pub fn restart_elevated() -> Result<(), CommandError> {
    let current: Vec<String> = std::env::args().skip(1).collect();
    let directory = std::env::current_dir().ok();
    restart_elevated_with(&platform::Shell, is_dev_build(), &current, std::process::id(), directory.as_deref())
}

/// For `main`, early: in a copy that was started by `restart_elevated`, tells the old copy it
/// is up, then waits (at most 15 seconds) for the old copy to end, so its ports and files are
/// free. Does nothing in any other copy.
pub fn signal_handoff(arguments: &[String]) {
    if let Some(pid) = parse_handoff(arguments) {
        platform::signal_handoff(&handoff_event_name(pid), pid, Duration::from_secs(15));
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ElevationSettings {
    /// Start the app with administrator rights (one Windows prompt per start). Off unless the
    /// owner turns it on.
    pub start_elevated: bool,
}

/// How much the driver service writes to its log.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LogLevel {
    Error,
    Warning,
    #[default]
    Info,
    Debug,
}

/// The app's own choices about the driver service, kept in `service_preferences.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ServicePreferences {
    /// Start the service when UberDisplay opens.
    pub start_service_on_open: bool,
    /// Stop it when UberDisplay closes.
    pub stop_service_on_close: bool,
    /// Ask the driver for the virtual displays it had when the service starts.
    pub recreate_displays_on_start: bool,
    pub log_level: LogLevel,
}

impl Default for ServicePreferences {
    fn default() -> Self {
        Self { start_service_on_open: false, stop_service_on_close: false, recreate_displays_on_start: true, log_level: LogLevel::Info }
    }
}

fn data_dir() -> &'static std::sync::Mutex<Option<PathBuf>> {
    static DIR: std::sync::OnceLock<std::sync::Mutex<Option<PathBuf>>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| std::sync::Mutex::new(None))
}

fn store_path(file: &str) -> Option<PathBuf> {
    data_dir().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_ref().map(|dir| dir.join(file))
}

pub fn init(data_dir_path: &Path) {
    *data_dir().lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(data_dir_path.to_path_buf());
}

fn unknown_folder() -> CommandError {
    CommandError::new(crate::errors::codes::STORE_WRITE, "The app data folder is not known yet.")
}

pub fn settings() -> ElevationSettings {
    store_path("elevation.json").map(|path| crate::store_io::load_json("elevation settings", &path)).unwrap_or_default()
}

pub fn set_start_elevated(enabled: bool) -> Result<ElevationStatus, CommandError> {
    let path = store_path("elevation.json").ok_or_else(unknown_folder)?;
    crate::store_io::save_json(&path, &ElevationSettings { start_elevated: enabled })?;
    Ok(status())
}

pub fn service_preferences() -> ServicePreferences {
    store_path("service_preferences.json").map(|path| crate::store_io::load_json("driver service preferences", &path)).unwrap_or_default()
}

pub fn set_service_preferences(preferences: ServicePreferences) -> Result<ServicePreferences, CommandError> {
    let path = store_path("service_preferences.json").ok_or_else(unknown_folder)?;
    crate::store_io::save_json(&path, &preferences)?;
    Ok(preferences)
}

/// Whether the app should start itself again with administrator rights now: the owner asked
/// for it, it has no such rights, this copy is not already the result of such a start, and
/// this is not a development build.
pub fn should_restart(settings: ElevationSettings, raw: RawStatus, arguments: &[String], dev: bool) -> bool {
    settings.start_elevated && !dev && !raw.elevated && !arguments.iter().any(|argument| argument == STARTED_ELEVATED_ARGUMENT)
}

/// At launch: starts the app again with administrator rights when the owner chose that.
/// `true` means the new copy is up and this one should exit. A declined prompt leaves this
/// copy running as it is, and says so in the event log. Development builds never restart.
pub fn restart_at_launch(arguments: &[String]) -> bool {
    let chosen = settings();
    if chosen.start_elevated && is_dev_build() {
        crate::event_log::info(None, "elevation.start.devBuild", "Start with administrator rights does not apply to development builds");
        return false;
    }
    if !should_restart(chosen, platform::raw_status(), arguments, is_dev_build()) {
        return false;
    }
    match restart_elevated() {
        Ok(()) => true,
        Err(error) => {
            crate::event_log::warning(None, "elevation.start.declined", format!("Started without administrator rights: {}", error.message));
            false
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::path::Path;
    use std::time::Duration;

    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TokenElevationType, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
    use windows::Win32::System::Threading::{
        CreateEventW, GetCurrentProcess, GetExitCodeProcess, OpenEventW, OpenProcess, OpenProcessToken, SetEvent, WaitForMultipleObjects,
        WaitForSingleObject, EVENT_MODIFY_STATE, INFINITE, PROCESS_SYNCHRONIZE,
    };
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNORMAL};

    use super::{quote_argument, Handoff, Launcher, RawStatus};

    pub fn raw_status() -> RawStatus {
        let mut raw = RawStatus::default();
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_ok() {
                let mut elevation = TOKEN_ELEVATION::default();
                let mut size = 0u32;
                if GetTokenInformation(token, TokenElevation, Some(&mut elevation as *mut _ as *mut _), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut size).is_ok() {
                    raw.elevated = elevation.TokenIsElevated != 0;
                }
                // 1 = no second token, 2 = the full token of an administrator, 3 = the limited one.
                let mut kind = 0u32;
                if GetTokenInformation(token, TokenElevationType, Some(&mut kind as *mut _ as *mut _), 4, &mut size).is_ok() {
                    raw.split_token = kind == 3 || kind == 2;
                }
                let _ = CloseHandle(token);
            }
            let mut value = 0u32;
            let mut size = 4u32;
            if RegGetValueW(
                HKEY_LOCAL_MACHINE,
                w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System"),
                w!("EnableLUA"),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut value as *mut _ as *mut _),
                Some(&mut size),
            )
            .is_ok()
            {
                raw.uac_enabled = Some(value != 0);
            }
        }
        raw
    }

    /// A helper copy shows no console window, even from a build with one.
    pub fn detach_console() {
        unsafe {
            let _ = windows::Win32::System::Console::FreeConsole();
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Starts this program through the `runas` verb, which makes Windows show its permission
    /// prompt. Gives the new process (invalid when Windows did not hand one back). The error is
    /// the Windows error number (1223 when the prompt was declined).
    fn shell_execute(arguments: &[String], directory: Option<&Path>, show: i32) -> Result<HANDLE, u32> {
        let program = std::env::current_exe().map_err(|_| 2u32)?;
        let file = wide(&program.as_os_str().to_string_lossy());
        let parameters = wide(&arguments.iter().map(|argument| quote_argument(argument)).collect::<Vec<_>>().join(" "));
        let folder = directory.map(|directory| wide(&directory.as_os_str().to_string_lossy()));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR::from_raw(file.as_ptr()),
            lpParameters: PCWSTR::from_raw(parameters.as_ptr()),
            lpDirectory: folder.as_ref().map_or(PCWSTR::null(), |folder| PCWSTR::from_raw(folder.as_ptr())),
            nShow: show,
            ..Default::default()
        };
        unsafe { ShellExecuteExW(&mut info) }.map_err(|error| (error.code().0 as u32) & 0xFFFF)?;
        Ok(info.hProcess)
    }

    pub struct Shell;

    impl Launcher for Shell {
        fn run_task(&self, arguments: &[String]) -> Result<u32, u32> {
            let process = shell_execute(arguments, None, SW_HIDE.0)?;
            if process.is_invalid() {
                return Ok(0);
            }
            let mut code = 0u32;
            unsafe {
                WaitForSingleObject(process, INFINITE);
                let _ = GetExitCodeProcess(process, &mut code);
                let _ = CloseHandle(process);
            }
            Ok(code)
        }

        fn relaunch(&self, arguments: &[String], directory: Option<&Path>, ready_event: &str, timeout: Duration) -> Result<Handoff, u32> {
            let name = wide(ready_event);
            let event = unsafe { CreateEventW(None, true, false, PCWSTR::from_raw(name.as_ptr())) }.map_err(|error| (error.code().0 as u32) & 0xFFFF)?;
            let process = match shell_execute(arguments, directory, SW_SHOWNORMAL.0) {
                Ok(process) => process,
                Err(code) => {
                    unsafe {
                        let _ = CloseHandle(event);
                    }
                    return Err(code);
                }
            };
            let millis = timeout.as_millis().min(u32::MAX as u128) as u32;
            let handoff = unsafe {
                let waited = if process.is_invalid() {
                    WaitForSingleObject(event, millis)
                } else {
                    WaitForMultipleObjects(&[event, process], false, millis)
                };
                if waited == WAIT_OBJECT_0 {
                    Handoff::Ready
                } else if waited == WAIT_TIMEOUT {
                    Handoff::TimedOut
                } else if waited.0 == WAIT_OBJECT_0.0 + 1 {
                    let mut code = 0u32;
                    let _ = GetExitCodeProcess(process, &mut code);
                    Handoff::Exited(code)
                } else {
                    let _ = GetLastError();
                    Handoff::TimedOut
                }
            };
            unsafe {
                if !process.is_invalid() {
                    let _ = CloseHandle(process);
                }
                let _ = CloseHandle(event);
            }
            Ok(handoff)
        }
    }

    pub fn signal_handoff(event_name: &str, pid: u32, wait: Duration) {
        let name = wide(event_name);
        unsafe {
            if let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, PCWSTR::from_raw(name.as_ptr())) {
                let _ = SetEvent(event);
                let _ = CloseHandle(event);
            }
            if let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                WaitForSingleObject(process, wait.as_millis().min(u32::MAX as u128) as u32);
                let _ = CloseHandle(process);
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use std::path::Path;
    use std::time::Duration;

    use super::{Handoff, Launcher, RawStatus};

    pub fn raw_status() -> RawStatus {
        RawStatus::default()
    }

    pub fn detach_console() {}

    pub struct Shell;

    impl Launcher for Shell {
        fn run_task(&self, _arguments: &[String]) -> Result<u32, u32> {
            Err(50)
        }
        fn relaunch(&self, _arguments: &[String], _directory: Option<&Path>, _ready_event: &str, _timeout: Duration) -> Result<Handoff, u32> {
            Err(50)
        }
    }

    pub fn signal_handoff(_event_name: &str, _pid: u32, _wait: Duration) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| word.to_string()).collect()
    }

    fn task_of(list: &[&str]) -> Result<TaskCall, CommandError> {
        parse_task(&words(list)).expect("a helper command line").map(|request| request.call)
    }

    fn a_result_path() -> String {
        std::env::temp_dir().join(format!("{RESULT_FILE_PREFIX}{}.json", "0123456789abcdef".repeat(2))).display().to_string()
    }

    #[test]
    fn only_the_listed_tasks_are_accepted() {
        assert_eq!(parse_task(&words(&[])), None);
        assert_eq!(parse_task(&words(&["--something-else"])), None);
        for task in Task::ALL {
            assert_eq!(Task::from_name(task.name()), Some(task));
            if task.takes() == Takes::Nothing {
                assert_eq!(task_of(&[TASK_ARGUMENT, task.name()]).unwrap(), TaskCall { task, params: Params::None });
            }
        }
        for unknown in ["", "format-disk", "service-install ", "SERVICE-INSTALL", "service-install;calc", "cmd.exe", "../service-start"] {
            assert!(task_of(&[TASK_ARGUMENT, unknown]).is_err(), "{unknown:?} was accepted");
        }
    }

    #[test]
    fn a_task_without_values_takes_none() {
        assert!(task_of(&[TASK_ARGUMENT]).is_err());
        assert!(task_of(&[TASK_ARGUMENT, "service-install", "C:\\evil.exe"]).is_err());
        assert!(task_of(&[TASK_ARGUMENT, "service-start", "--elevated-task", "driver-install"]).is_err());
        assert!(TaskCall::plain(Task::ServiceSetStartType).is_err());
    }

    #[test]
    fn the_start_type_task_takes_exactly_one_known_word() {
        for start in StartType::ALL {
            let call = task_of(&[TASK_ARGUMENT, "service-set-start-type", start.word()]).unwrap();
            assert_eq!(call, TaskCall::set_start_type(start));
            assert_eq!(TaskCall::parse(&call.arguments()).unwrap(), call, "round trip");
        }
        for bad in [&["service-set-start-type"][..], &["service-set-start-type", "Automatic"], &["service-set-start-type", "boot"], &["service-set-start-type", "manual", "manual"]] {
            let mut line = vec![TASK_ARGUMENT];
            line.extend_from_slice(bad);
            assert!(task_of(&line).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn the_recovery_task_checks_its_numbers() {
        let call = task_of(&[TASK_ARGUMENT, "service-set-recovery", "on", "3", "60"]).unwrap();
        assert_eq!(call.params, Params::Recovery(Recovery { restart_on_failure: true, retries: 3, delay_seconds: 60 }));
        assert_eq!(TaskCall::parse(&call.arguments()).unwrap(), call);
        assert!(task_of(&[TASK_ARGUMENT, "service-set-recovery", "off", "0", "60"]).is_ok());
        for bad in [
            ["on", "4", "60"],
            ["on", "1", "0"],
            ["on", "1", "3601"],
            ["on", "0", "60"],
            ["yes", "1", "60"],
            ["on", "-1", "60"],
            ["on", "+1", "60"],
            ["on", "1", "6e1"],
            ["on", "1", "00060"],
            ["on", " 1", "60"],
        ] {
            let mut line = vec![TASK_ARGUMENT, "service-set-recovery"];
            line.extend_from_slice(&bad);
            assert!(task_of(&line).is_err(), "{bad:?} was accepted");
        }
        assert!(task_of(&[TASK_ARGUMENT, "service-set-recovery", "on", "1"]).is_err());
        assert!(task_of(&[TASK_ARGUMENT, "service-set-recovery", "on", "1", "60", "extra"]).is_err());
        assert!(TaskCall::set_recovery(Recovery { restart_on_failure: true, retries: 9, delay_seconds: 60 }).is_err());
    }

    #[test]
    fn a_result_path_must_have_the_apps_shape() {
        let good = a_result_path();
        let request = parse_task(&words(&[TASK_ARGUMENT, "service-start", RESULT_ARGUMENT, &good])).unwrap().unwrap();
        assert_eq!(request.result.as_deref(), Some(Path::new(&good)));
        assert!(result_target(request.result.as_deref().unwrap(), &std::env::temp_dir()).is_some());

        let temp = std::env::temp_dir();
        let hex = "0123456789abcdef".repeat(2);
        let bad = [
            temp.join(format!("other-{hex}.json")).display().to_string(),
            temp.join(format!("{RESULT_FILE_PREFIX}{}.json", hex.to_uppercase())).display().to_string(),
            temp.join(format!("{RESULT_FILE_PREFIX}{}.json", &hex[..31])).display().to_string(),
            temp.join(format!("{RESULT_FILE_PREFIX}{hex}.txt")).display().to_string(),
            temp.join("..").join(format!("{RESULT_FILE_PREFIX}{hex}.json")).display().to_string(),
            format!("{RESULT_FILE_PREFIX}{hex}.json"),
            String::new(),
        ];
        for path in &bad {
            assert!(parse_task(&words(&[TASK_ARGUMENT, "service-start", RESULT_ARGUMENT, path])).unwrap().is_err(), "{path:?} was accepted");
        }
        // Named twice, not last, or without a value.
        assert!(parse_task(&words(&[TASK_ARGUMENT, "service-start", RESULT_ARGUMENT, &good, RESULT_ARGUMENT, &good])).unwrap().is_err());
        assert!(parse_task(&words(&[TASK_ARGUMENT, "service-start", RESULT_ARGUMENT])).unwrap().is_err());
        assert!(parse_task(&words(&[TASK_ARGUMENT, RESULT_ARGUMENT, &good, "service-start"])).unwrap().is_err());

        // Well formed but in another folder: accepted, but never written to.
        let elsewhere = Path::new(r"C:\Windows\System32").join(format!("{RESULT_FILE_PREFIX}{hex}.json"));
        let parsed = parse_result_path(&elsewhere.display().to_string()).unwrap();
        assert!(result_target(&parsed, &temp).is_none());
    }

    #[test]
    fn a_refused_helper_exits_with_invalid_parameter_and_does_nothing() {
        assert_eq!(run_helper(&words(&[TASK_ARGUMENT, "anything"])), Some(87));
        assert_eq!(run_helper(&words(&[TASK_ARGUMENT, "service-install", "extra"])), Some(87));
        assert_eq!(run_helper(&words(&[TASK_ARGUMENT, "service-set-recovery", "on", "9", "60"])), Some(87));
        assert_eq!(run_helper(&words(&["--started-elevated"])), None);
    }

    #[test]
    fn the_status_is_put_into_words_for_each_kind_of_account() {
        let elevated = describe(RawStatus { elevated: true, split_token: true, uac_enabled: Some(true) }, false, false);
        assert!(elevated.elevated && elevated.can_elevate && !elevated.needs_other_account);
        let admin = describe(RawStatus { elevated: false, split_token: true, uac_enabled: Some(true) }, true, false);
        assert!(!admin.elevated && admin.can_elevate && admin.start_elevated);
        assert!(admin.headline.contains("asked for when needed"));
        assert_eq!(admin.restart_note, None);
        let standard = describe(RawStatus { elevated: false, split_token: false, uac_enabled: Some(true) }, false, false);
        assert!(!standard.can_elevate && standard.needs_other_account);
        assert!(standard.explanation.contains("administrator's name and password"));
        let no_uac = describe(RawStatus { elevated: false, split_token: false, uac_enabled: Some(false) }, false, false);
        assert!(no_uac.explanation.contains("User Account Control is off"));
        let unread = describe(RawStatus { elevated: false, split_token: false, uac_enabled: None }, false, false);
        assert_eq!(unread.uac_enabled, None);
        let dev = describe(RawStatus { elevated: false, split_token: true, uac_enabled: Some(true) }, true, true);
        assert!(dev.dev_build && dev.restart_note.as_deref().unwrap().contains("development builds"));
    }

    #[test]
    fn a_declined_prompt_is_reported_plainly() {
        let declined = outcome(Task::ServiceInstall, Err(ERROR_CANCELLED), true, None).unwrap_err();
        assert_eq!(declined.message, "Administrator permission was not given, so nothing was changed.");
        assert_eq!(declined.code, explain::codes::ELEVATION_CANCELLED);
        // An account that cannot approve the prompt itself gets its own explanation.
        let cannot = outcome(Task::ServiceInstall, Err(ERROR_CANCELLED), false, None).unwrap_err();
        assert_eq!(cannot.code, explain::codes::ELEVATION_UNAVAILABLE);
        assert!(cannot.hint.unwrap().contains("not an administrator"));
    }

    #[test]
    fn the_helpers_exit_code_becomes_the_explained_error() {
        assert_eq!(outcome(Task::ServiceStart, Ok(0), true, None), Ok(()));
        let denied = outcome(Task::ServiceInstall, Ok(5), true, None).unwrap_err();
        assert_eq!(denied.code, explain::codes::NEEDS_ADMIN);
        assert!(denied.message.contains("so the driver service was not installed"));
        assert_eq!(outcome(Task::ServiceStart, Ok(1060), true, None).unwrap_err().code, explain::codes::SERVICE_MISSING);
        assert_eq!(outcome(Task::ServiceInstall, Ok(1073), true, None).unwrap_err().code, explain::codes::SERVICE_EXISTS);
        assert_eq!(outcome(Task::ServiceInstall, Ok(2), true, None).unwrap_err().code, explain::codes::SERVICE_FILE_MISSING);
        assert_eq!(outcome(Task::DriverInstall, Ok(1603), true, None).unwrap_err().code, explain::codes::FAILED);
        assert_eq!(outcome(Task::ServiceStop, Ok(87), true, None).unwrap_err().code, crate::errors::codes::INVALID_VALUE);
        assert!(outcome(Task::ServiceSetStartType, Ok(1072), true, None).unwrap_err().message.contains("startup type"));
    }

    #[test]
    fn the_result_file_adds_the_helpers_own_words() {
        // The tool's text goes into the details; the headline stays the explained one.
        let file = ResultFile { exit: 1603, detail: Some("pnputil: the INF is not signed".into()), ..ResultFile::default() };
        let error = outcome(Task::DriverInstall, Ok(1603), true, Some(file)).unwrap_err();
        assert_eq!(error.code, explain::codes::FAILED);
        assert!(error.detail.unwrap().contains("pnputil: the INF is not signed"));
        // The helper's own explanation, with a known code, is used as it is.
        let own = TaskFailure::from_error(1603, CommandError::new(explain::codes::FAILED, "The driver package will not load on this PC.").with_hint("Turn on test mode first."));
        let error = outcome(Task::DriverInstall, Ok(1603), true, Some(own.to_file())).unwrap_err();
        assert_eq!(error.message, "The driver package will not load on this PC.");
        assert_eq!(error.hint.as_deref(), Some("Turn on test mode first."));
        // An unknown code, or a file for another exit code, falls back to the exit code.
        let odd = ResultFile { exit: 1603, code: Some("made.up".into()), message: Some("Nope".into()), ..ResultFile::default() };
        assert_ne!(outcome(Task::DriverInstall, Ok(1603), true, Some(odd)).unwrap_err().message, "Nope");
        let other = ResultFile { exit: 5, code: Some(explain::codes::FAILED.into()), message: Some("Nope".into()), ..ResultFile::default() };
        assert_ne!(outcome(Task::DriverInstall, Ok(1603), true, Some(other)).unwrap_err().message, "Nope");
    }

    /// Stands for Windows starting copies with administrator rights: records what it was asked
    /// and answers as told. Never shows a prompt.
    struct FakeLauncher {
        task_answer: Result<u32, u32>,
        /// Written to the result file named on the command line, like a helper would.
        writes: Option<ResultFile>,
        relaunch_answer: Result<Handoff, u32>,
        seen: RefCell<Vec<Vec<String>>>,
        event: RefCell<Option<String>>,
    }

    impl FakeLauncher {
        fn new(task_answer: Result<u32, u32>) -> FakeLauncher {
            FakeLauncher { task_answer, writes: None, relaunch_answer: Ok(Handoff::Ready), seen: RefCell::new(Vec::new()), event: RefCell::new(None) }
        }
    }

    impl Launcher for FakeLauncher {
        fn run_task(&self, arguments: &[String]) -> Result<u32, u32> {
            self.seen.borrow_mut().push(arguments.to_vec());
            // The helper's side: the command line must be one it accepts.
            let request = parse_task(arguments).expect("a helper line").expect("accepted");
            if let (Some(file), Some(path)) = (&self.writes, request.result) {
                write_result(&path, file);
            }
            self.task_answer
        }
        fn relaunch(&self, arguments: &[String], _directory: Option<&Path>, ready_event: &str, _timeout: Duration) -> Result<Handoff, u32> {
            self.seen.borrow_mut().push(arguments.to_vec());
            *self.event.borrow_mut() = Some(ready_event.to_string());
            self.relaunch_answer
        }
    }

    const NOT_ELEVATED: RawStatus = RawStatus { elevated: false, split_token: true, uac_enabled: Some(true) };

    #[test]
    fn a_task_is_handed_to_the_helper_with_a_result_file_that_is_read_and_removed() {
        let mut launcher = FakeLauncher::new(Ok(1603));
        launcher.writes = Some(ResultFile { exit: 1603, detail: Some("the driver store refused the package".into()), ..ResultFile::default() });
        let error = run_call_with(&launcher, NOT_ELEVATED, TaskCall::plain(Task::DriverInstall).unwrap()).unwrap_err();
        assert!(error.detail.unwrap().contains("the driver store refused the package"));
        let line = launcher.seen.borrow()[0].clone();
        assert_eq!(&line[..2], &[TASK_ARGUMENT.to_string(), "driver-install".to_string()]);
        assert_eq!(line[2], RESULT_ARGUMENT);
        assert!(!Path::new(&line[3]).exists(), "the result file is removed after reading");

        let start_type = FakeLauncher::new(Ok(0));
        run_call_with(&start_type, NOT_ELEVATED, TaskCall::set_start_type(StartType::AutomaticDelayed)).unwrap();
        assert_eq!(&start_type.seen.borrow()[0][1..3], &["service-set-start-type".to_string(), "delayed".to_string()]);
    }

    #[test]
    fn a_declined_prompt_changes_nothing_and_says_so() {
        let launcher = FakeLauncher { task_answer: Err(ERROR_CANCELLED), ..FakeLauncher::new(Ok(0)) };
        let error = run_call_with(&launcher, NOT_ELEVATED, TaskCall::plain(Task::ServiceStart).unwrap()).unwrap_err();
        assert_eq!(error.code, explain::codes::ELEVATION_CANCELLED);
        assert_eq!(error.message, "Administrator permission was not given, so nothing was changed.");
    }

    struct NoScm;
    impl Scm for NoScm {
        fn query(&self) -> Result<driver_state::RawService, u32> {
            Ok(driver_state::RawService { current_state: 1, start_type: 3, ..Default::default() })
        }
        fn user_can_control(&self) -> bool {
            false
        }
        fn start(&self) -> Result<(), u32> {
            panic!("must not be called without the right to")
        }
        fn stop(&self) -> Result<(), u32> {
            panic!("must not be called without the right to")
        }
        fn set_start_type(&self, _start: StartType) -> Result<(), u32> {
            panic!("needs administrator rights")
        }
        fn set_recovery(&self, _recovery: Recovery) -> Result<(), u32> {
            panic!("needs administrator rights")
        }
    }

    struct OpenScm(RefCell<Vec<&'static str>>, Result<(), u32>);
    impl Scm for OpenScm {
        fn query(&self) -> Result<driver_state::RawService, u32> {
            Ok(driver_state::RawService { current_state: 1, start_type: 3, ..Default::default() })
        }
        fn user_can_control(&self) -> bool {
            true
        }
        fn start(&self) -> Result<(), u32> {
            self.0.borrow_mut().push("start");
            self.1
        }
        fn stop(&self) -> Result<(), u32> {
            self.0.borrow_mut().push("stop");
            self.1
        }
        fn set_start_type(&self, _start: StartType) -> Result<(), u32> {
            self.0.borrow_mut().push("start-type");
            Ok(())
        }
        fn set_recovery(&self, _recovery: Recovery) -> Result<(), u32> {
            self.0.borrow_mut().push("recovery");
            Ok(())
        }
    }

    #[test]
    fn start_and_stop_skip_the_prompt_when_the_service_allows_it() {
        let open = OpenScm(RefCell::new(Vec::new()), Ok(()));
        let mut asked = false;
        control_service_with(&open, false, ServiceAction::Start, |_| {
            asked = true;
            Ok(())
        })
        .unwrap();
        assert!(!asked && open.0.borrow().as_slice() == ["start"]);

        // Without the right, the helper is asked, with the matching task.
        let mut handed = None;
        control_service_with(&NoScm, false, ServiceAction::Restart, |call| {
            handed = Some(call);
            Ok(())
        })
        .unwrap();
        assert_eq!(handed, Some(TaskCall::plain(Task::ServiceRestart).unwrap()));

        // Allowed to open it but refused: falls back to the prompt.
        let refused = OpenScm(RefCell::new(Vec::new()), Err(ERROR_ACCESS_DENIED));
        let mut fallback = false;
        control_service_with(&refused, false, ServiceAction::Stop, |_| {
            fallback = true;
            Ok(())
        })
        .unwrap();
        assert!(fallback);

        // Any other refusal is explained, not retried.
        let running = OpenScm(RefCell::new(Vec::new()), Err(explain::ERROR_SERVICE_ALREADY_RUNNING));
        let error = control_service_with(&running, false, ServiceAction::Start, |_| panic!("not retried")).unwrap_err();
        assert_eq!(error.message, "The UberDisplay driver service is already running.");
    }

    #[test]
    fn configuration_changes_ask_for_permission_unless_elevated() {
        let mut handed = None;
        config_with(&NoScm, false, TaskCall::set_start_type(StartType::Automatic), |call| {
            handed = Some(call);
            Ok(())
        })
        .unwrap();
        assert_eq!(handed, Some(TaskCall::set_start_type(StartType::Automatic)));
        let open = OpenScm(RefCell::new(Vec::new()), Ok(()));
        config_with(&open, true, TaskCall::set_recovery(Recovery { restart_on_failure: true, retries: 1, delay_seconds: 10 }).unwrap(), |_| panic!("no prompt when elevated"))
            .unwrap();
        assert_eq!(open.0.borrow().as_slice(), ["recovery"]);
    }

    #[test]
    fn the_app_restarts_elevated_only_when_asked_only_once_and_not_in_development() {
        let on = ElevationSettings { start_elevated: true };
        let off = ElevationSettings::default();
        let plain = RawStatus::default();
        let elevated = RawStatus { elevated: true, ..RawStatus::default() };
        assert!(!off.start_elevated, "off unless the owner turns it on");
        assert!(should_restart(on, plain, &[], false));
        assert!(!should_restart(off, plain, &[], false));
        assert!(!should_restart(on, elevated, &[], false));
        // A copy that was started this way does not try again, even if it has no rights.
        assert!(!should_restart(on, plain, &words(&[STARTED_ELEVATED_ARGUMENT]), false));
        // A development build ignores the setting.
        assert!(!should_restart(on, plain, &[], true));
    }

    #[test]
    fn a_development_build_refuses_to_restart_itself() {
        let launcher = FakeLauncher::new(Ok(0));
        let error = restart_elevated_with(&launcher, true, &[], 42, None).unwrap_err();
        assert_eq!(error.code, codes::DEV_BUILD);
        assert!(error.hint.unwrap().contains("terminal opened as administrator"));
        assert!(launcher.seen.borrow().is_empty(), "nothing was started");
    }

    #[test]
    fn a_release_relaunch_passes_the_arguments_on_and_waits_for_the_new_copy() {
        let launcher = FakeLauncher::new(Ok(0));
        restart_elevated_with(&launcher, false, &words(&["--minimized", STARTED_ELEVATED_ARGUMENT, HANDOFF_ARGUMENT, "7"]), 4242, None).unwrap();
        assert_eq!(launcher.seen.borrow()[0], words(&["--minimized", STARTED_ELEVATED_ARGUMENT, HANDOFF_ARGUMENT, "4242"]));
        assert_eq!(launcher.event.borrow().as_deref(), Some(r"Local\UberDisplayElevatedUp-4242"));

        for (answer, code) in [
            (Err(ERROR_CANCELLED), explain::codes::ELEVATION_CANCELLED),
            (Ok(Handoff::TimedOut), codes::RELAUNCH_FAILED),
            (Ok(Handoff::Exited(3)), codes::RELAUNCH_FAILED),
            (Err(2), codes::RELAUNCH_FAILED),
        ] {
            let launcher = FakeLauncher { relaunch_answer: answer, ..FakeLauncher::new(Ok(0)) };
            let error = restart_elevated_with(&launcher, false, &[], 1, None).unwrap_err();
            assert_eq!(error.code, code, "{answer:?}");
            assert!(error.message.contains("keeps running") || error.message.contains("nothing was changed"));
        }
    }

    #[test]
    fn the_handoff_id_is_checked() {
        assert_eq!(parse_handoff(&words(&[STARTED_ELEVATED_ARGUMENT, HANDOFF_ARGUMENT, "1234"])), Some(1234));
        for bad in ["", "0", "-1", "12a", "99999999999", "4294967296", " 12"] {
            assert_eq!(parse_handoff(&words(&[HANDOFF_ARGUMENT, bad])), None, "{bad:?}");
        }
        assert_eq!(parse_handoff(&words(&[HANDOFF_ARGUMENT])), None);
        assert_eq!(parse_handoff(&words(&["--other", "12"])), None);
    }

    #[test]
    fn arguments_are_quoted_so_they_read_back_the_same() {
        assert_eq!(quote_argument("plain"), "plain");
        assert_eq!(quote_argument(""), "\"\"");
        assert_eq!(quote_argument(r"C:\Users\A Person\AppData\Local\Temp\x.json"), r#""C:\Users\A Person\AppData\Local\Temp\x.json""#);
        assert_eq!(quote_argument(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote_argument(r"trailing\ slash\"), r#""trailing\ slash\\""#);
    }

    #[test]
    fn service_preferences_have_their_defaults() {
        let defaults = ServicePreferences::default();
        assert!(!defaults.start_service_on_open && !defaults.stop_service_on_close && defaults.recreate_displays_on_start);
        assert_eq!(defaults.log_level, LogLevel::Info);
        let partial: ServicePreferences = serde_json::from_str(r#"{"logLevel":"debug"}"#).unwrap();
        assert_eq!(partial.log_level, LogLevel::Debug);
        assert!(partial.recreate_displays_on_start);
        assert_eq!(serde_json::to_value(defaults).unwrap()["startServiceOnOpen"], false);
    }

    /// Reads the real token of the test process. Read-only: nothing is started.
    #[test]
    fn the_real_status_can_be_read() {
        let now = status();
        assert!(!now.headline.is_empty());
        assert!(now.can_elevate || now.needs_other_account);
    }
}
