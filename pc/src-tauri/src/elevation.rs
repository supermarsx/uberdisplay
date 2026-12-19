//! Administrator rights: whether the app has them, and running the few operations that need
//! them through one narrow path.
//!
//! By default the app runs without administrator rights. An operation that needs them (the
//! driver service, the driver itself) starts this same program again with
//! `--elevated-task <name>` through the `runas` verb, so Windows shows its own prompt. That
//! second process does the one task and exits; its exit code is the Windows error number
//! (0 for success). Only the task names listed here are accepted, none of them takes an
//! argument, and nothing else on the command line is run. No prompt is ever bypassed.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::driver_errors::{self as explain, Target, ERROR_ACCESS_DENIED, ERROR_CANCELLED, ERROR_INSTALL_FAILURE};
use crate::errors::CommandError;

/// The argument that makes the program do one task and exit.
pub const TASK_ARGUMENT: &str = "--elevated-task";
/// The argument given to a copy that was started with administrator rights on purpose, so it
/// does not try again.
pub const STARTED_ELEVATED_ARGUMENT: &str = "--started-elevated";

const ERROR_INVALID_PARAMETER: u32 = 87;

/// The operations that may run with administrator rights. Nothing else can.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Task {
    ServiceInstall,
    ServiceStart,
    ServiceStop,
    ServiceRemove,
    DriverInstall,
    DriverUninstall,
    DriverEnable,
    DriverDisable,
}

impl Task {
    pub const ALL: [Task; 8] = [
        Task::ServiceInstall,
        Task::ServiceStart,
        Task::ServiceStop,
        Task::ServiceRemove,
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
            Task::ServiceRemove => "service-remove",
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
            Task::ServiceRemove => "so the driver service was not removed",
            Task::DriverInstall => "so the virtual display driver was not installed",
            Task::DriverUninstall => "so the virtual display driver was not removed",
            Task::DriverEnable => "so the virtual display driver was not turned on",
            Task::DriverDisable => "so the virtual display driver was not turned off",
        }
    }

    fn target(self) -> Target {
        match self {
            Task::ServiceInstall | Task::ServiceStart | Task::ServiceStop | Task::ServiceRemove => Target::ServiceControl,
            _ => Target::DriverSetup,
        }
    }

    /// The task with exactly this name. Names are matched whole; anything else is refused.
    pub fn from_name(name: &str) -> Option<Task> {
        Task::ALL.into_iter().find(|task| task.name() == name)
    }
}

/// Reads the command line of a helper copy (without the program name). `None` when this is
/// not a helper copy. A helper copy with an unknown task or with anything after the task name
/// is refused: no task takes arguments.
pub fn parse_task(arguments: &[String]) -> Option<Result<Task, CommandError>> {
    if arguments.first().map(String::as_str) != Some(TASK_ARGUMENT) {
        return None;
    }
    let refuse = |why: String| {
        Err(CommandError::new(crate::errors::codes::INVALID_VALUE, why).with_hint("Only the app starts this, with a task from its fixed list."))
    };
    Some(match arguments {
        [_, name] => match Task::from_name(name) {
            Some(task) => Ok(task),
            None => refuse(format!("\"{}\" is not a task that may run with administrator rights.", name.chars().take(40).collect::<String>())),
        },
        [_] => refuse("No task was named.".to_string()),
        _ => refuse("A task takes no arguments.".to_string()),
    })
}

/// Does the task in this process. The error is the Windows error number.
fn perform(task: Task) -> Result<(), u32> {
    use crate::{driver_state, vdd_ops};
    let driver = |result: Result<(), String>| result.map_err(|text| explain::code_in(&text).unwrap_or(ERROR_INSTALL_FAILURE));
    match task {
        Task::ServiceInstall => driver_state::install_service(&driver_state::service_binary()?),
        Task::ServiceStart => driver_state::start_service(),
        Task::ServiceStop => driver_state::stop_service(),
        Task::ServiceRemove => driver_state::remove_service(),
        Task::DriverInstall => driver(vdd_ops::install_from_vendor()),
        Task::DriverUninstall => driver(vdd_ops::uninstall()),
        Task::DriverEnable => driver(vdd_ops::enable()),
        Task::DriverDisable => driver(vdd_ops::disable()),
    }
}

/// For `main`: when this process was started as a helper copy, does its task and gives the
/// exit code; otherwise `None` and the app starts as usual. A helper copy that is not
/// elevated does nothing and reports "access denied".
pub fn run_helper(arguments: &[String]) -> Option<i32> {
    let task = match parse_task(arguments)? {
        Ok(task) => task,
        Err(_) => return Some(ERROR_INVALID_PARAMETER as i32),
    };
    if !platform::raw_status().elevated {
        return Some(ERROR_ACCESS_DENIED as i32);
    }
    Some(match perform(task) {
        Ok(()) => 0,
        Err(code) => code.max(1) as i32,
    })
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
}

pub fn describe(raw: RawStatus, start_elevated: bool) -> ElevationStatus {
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
    }
}

pub fn status() -> ElevationStatus {
    describe(platform::raw_status(), settings().start_elevated)
}

/// The exit code of a helper copy (or the failure to start one) as a result. `can_approve`
/// says whether this account could have approved the prompt itself.
pub fn outcome(task: Task, started: Result<u32, u32>, can_approve: bool) -> Result<(), CommandError> {
    match started {
        Ok(0) => Ok(()),
        Ok(ERROR_INVALID_PARAMETER) => Err(CommandError::new(crate::errors::codes::INVALID_VALUE, "The helper refused the task.")
            .with_hint("This is a fault in the app, not in the PC. Copy the details and report it.")
            .with_detail(format!("task {}", task.name()))),
        Ok(code) | Err(code) => {
            let error = explain::explain(task.target(), code, task.consequence());
            if code == ERROR_CANCELLED && !can_approve {
                return Err(CommandError::new(explain::codes::ELEVATION_UNAVAILABLE, "Administrator permission was not given, so nothing was changed.")
                    .with_hint("This account is not an administrator: the Windows prompt needs an administrator's name and password.")
                    .with_detail(error.detail.unwrap_or_default()));
            }
            Err(error)
        }
    }
}

/// Runs a task with administrator rights: here when the app already has them, otherwise in a
/// helper copy after the Windows prompt. Blocks until the task is done.
pub fn run(task: Task) -> Result<(), CommandError> {
    let raw = platform::raw_status();
    let started = if raw.elevated {
        perform(task).map(|()| 0)
    } else {
        platform::run_as_administrator(&[TASK_ARGUMENT, task.name()], true)
    };
    let result = outcome(task, started, raw.elevated || raw.split_token);
    match &result {
        Ok(()) => crate::event_log::info(None, "elevation.task.done", format!("{} done", task.name())),
        Err(error) => crate::event_log::warning(
            None,
            "elevation.task.failed",
            format!("{} failed: {} [{}]", task.name(), error.message, error.detail.as_deref().unwrap_or("")),
        ),
    }
    result
}

/// Starts the app again with administrator rights (after the Windows prompt). The caller
/// exits when this succeeds.
pub fn restart_elevated() -> Result<(), CommandError> {
    match platform::run_as_administrator(&[STARTED_ELEVATED_ARGUMENT], false) {
        Ok(_) => Ok(()),
        Err(code) => Err(explain::explain(Target::ServiceControl, code, "so the app keeps running without administrator rights")),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ElevationSettings {
    /// Start the app with administrator rights (one Windows prompt per start). Off unless the
    /// owner turns it on.
    pub start_elevated: bool,
}

fn settings_path() -> &'static std::sync::Mutex<Option<std::path::PathBuf>> {
    static PATH: std::sync::OnceLock<std::sync::Mutex<Option<std::path::PathBuf>>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| std::sync::Mutex::new(None))
}

pub fn init(data_dir: &Path) {
    *settings_path().lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(data_dir.join("elevation.json"));
}

pub fn settings() -> ElevationSettings {
    let path = settings_path().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    path.map(|path| crate::store_io::load_json("elevation settings", &path)).unwrap_or_default()
}

pub fn set_start_elevated(enabled: bool) -> Result<ElevationStatus, CommandError> {
    let path = settings_path().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    let path = path.ok_or_else(|| CommandError::new(crate::errors::codes::STORE_WRITE, "The app data folder is not known yet."))?;
    crate::store_io::save_json(&path, &ElevationSettings { start_elevated: enabled })?;
    Ok(status())
}

/// Whether the app should start itself again with administrator rights now: the owner asked
/// for it, it has no such rights, and this copy is not already the result of such a start.
pub fn should_restart(settings: ElevationSettings, raw: RawStatus, arguments: &[String]) -> bool {
    settings.start_elevated && !raw.elevated && !arguments.iter().any(|argument| argument == STARTED_ELEVATED_ARGUMENT)
}

/// At launch: starts the app again with administrator rights when the owner chose that.
/// `true` means the new copy was started and this one should exit. A declined prompt leaves
/// this copy running as it is, and says so in the event log.
pub fn restart_at_launch(arguments: &[String]) -> bool {
    if !should_restart(settings(), platform::raw_status(), arguments) {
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
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TokenElevationType, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetExitCodeProcess, OpenProcessToken, WaitForSingleObject, INFINITE};
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};

    use super::RawStatus;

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

    /// Starts this program again through the `runas` verb with the given arguments, which
    /// makes Windows show its permission prompt. With `wait`, gives the exit code. The error
    /// is the Windows error number (1223 when the prompt was declined).
    pub fn run_as_administrator(arguments: &[&str], wait: bool) -> Result<u32, u32> {
        let program = std::env::current_exe().map_err(|_| 2u32)?;
        let file: Vec<u16> = program.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
        // Fixed words from this module only; none contains a space or a quote.
        let parameters: Vec<u16> = arguments.join(" ").encode_utf16().chain(std::iter::once(0)).collect();
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR::from_raw(file.as_ptr()),
            lpParameters: PCWSTR::from_raw(parameters.as_ptr()),
            nShow: if wait { 0 } else { 1 },
            ..Default::default()
        };
        unsafe {
            ShellExecuteExW(&mut info).map_err(|error| (error.code().0 as u32) & 0xFFFF)?;
            if info.hProcess.is_invalid() {
                return Ok(0);
            }
            let mut code = 0u32;
            if wait {
                WaitForSingleObject(info.hProcess, INFINITE);
                let _ = GetExitCodeProcess(info.hProcess, &mut code);
            }
            let _ = CloseHandle(info.hProcess);
            Ok(code)
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::RawStatus;

    pub fn raw_status() -> RawStatus {
        RawStatus::default()
    }

    pub fn run_as_administrator(_arguments: &[&str], _wait: bool) -> Result<u32, u32> {
        Err(50)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn only_the_listed_tasks_are_accepted() {
        assert_eq!(parse_task(&words(&[])), None);
        assert_eq!(parse_task(&words(&["--something-else"])), None);
        for task in Task::ALL {
            assert_eq!(parse_task(&words(&[TASK_ARGUMENT, task.name()])).unwrap().unwrap(), task);
            assert_eq!(Task::from_name(task.name()), Some(task));
        }
        for unknown in ["", "format-disk", "service-install ", "SERVICE-INSTALL", "service-install;calc", "cmd.exe", "../service-start"] {
            assert!(parse_task(&words(&[TASK_ARGUMENT, unknown])).unwrap().is_err(), "{unknown:?} was accepted");
        }
    }

    #[test]
    fn a_task_takes_no_arguments() {
        assert!(parse_task(&words(&[TASK_ARGUMENT])).unwrap().is_err());
        assert!(parse_task(&words(&[TASK_ARGUMENT, "service-install", "C:\\evil.exe"])).unwrap().is_err());
        assert!(parse_task(&words(&[TASK_ARGUMENT, "service-start", "--elevated-task", "driver-install"])).unwrap().is_err());
    }

    #[test]
    fn a_refused_helper_exits_with_invalid_parameter_and_does_nothing() {
        assert_eq!(run_helper(&words(&[TASK_ARGUMENT, "anything"])), Some(87));
        assert_eq!(run_helper(&words(&[TASK_ARGUMENT, "service-install", "extra"])), Some(87));
        assert_eq!(run_helper(&words(&["--started-elevated"])), None);
    }

    #[test]
    fn the_status_is_put_into_words_for_each_kind_of_account() {
        let elevated = describe(RawStatus { elevated: true, split_token: true, uac_enabled: Some(true) }, false);
        assert!(elevated.elevated && elevated.can_elevate && !elevated.needs_other_account);
        let admin = describe(RawStatus { elevated: false, split_token: true, uac_enabled: Some(true) }, true);
        assert!(!admin.elevated && admin.can_elevate && admin.start_elevated);
        assert!(admin.headline.contains("asked for when needed"));
        let standard = describe(RawStatus { elevated: false, split_token: false, uac_enabled: Some(true) }, false);
        assert!(!standard.can_elevate && standard.needs_other_account);
        assert!(standard.explanation.contains("administrator's name and password"));
        let no_uac = describe(RawStatus { elevated: false, split_token: false, uac_enabled: Some(false) }, false);
        assert!(no_uac.explanation.contains("User Account Control is off"));
        let unread = describe(RawStatus { elevated: false, split_token: false, uac_enabled: None }, false);
        assert_eq!(unread.uac_enabled, None);
    }

    #[test]
    fn a_declined_prompt_is_reported_plainly() {
        let declined = outcome(Task::ServiceInstall, Err(ERROR_CANCELLED), true).unwrap_err();
        assert_eq!(declined.message, "Administrator permission was not given, so nothing was changed.");
        assert_eq!(declined.code, explain::codes::ELEVATION_CANCELLED);
        // An account that cannot approve the prompt itself gets its own explanation.
        let cannot = outcome(Task::ServiceInstall, Err(ERROR_CANCELLED), false).unwrap_err();
        assert_eq!(cannot.code, explain::codes::ELEVATION_UNAVAILABLE);
        assert!(cannot.hint.unwrap().contains("not an administrator"));
    }

    #[test]
    fn the_helpers_exit_code_becomes_the_explained_error() {
        assert_eq!(outcome(Task::ServiceStart, Ok(0), true), Ok(()));
        let denied = outcome(Task::ServiceInstall, Ok(5), true).unwrap_err();
        assert_eq!(denied.code, explain::codes::NEEDS_ADMIN);
        assert!(denied.message.contains("so the driver service was not installed"));
        assert_eq!(outcome(Task::ServiceStart, Ok(1060), true).unwrap_err().code, explain::codes::SERVICE_MISSING);
        assert_eq!(outcome(Task::ServiceInstall, Ok(1073), true).unwrap_err().code, explain::codes::SERVICE_EXISTS);
        assert_eq!(outcome(Task::ServiceInstall, Ok(2), true).unwrap_err().code, explain::codes::SERVICE_FILE_MISSING);
        assert_eq!(outcome(Task::DriverInstall, Ok(1603), true).unwrap_err().code, explain::codes::FAILED);
        assert_eq!(outcome(Task::ServiceStop, Ok(87), true).unwrap_err().code, crate::errors::codes::INVALID_VALUE);
    }

    #[test]
    fn the_app_restarts_elevated_only_when_asked_and_only_once() {
        let on = ElevationSettings { start_elevated: true };
        let off = ElevationSettings::default();
        let plain = RawStatus::default();
        let elevated = RawStatus { elevated: true, ..RawStatus::default() };
        assert!(!off.start_elevated, "off unless the owner turns it on");
        assert!(should_restart(on, plain, &[]));
        assert!(!should_restart(off, plain, &[]));
        assert!(!should_restart(on, elevated, &[]));
        // A copy that was started this way does not try again, even if it has no rights.
        assert!(!should_restart(on, plain, &words(&[STARTED_ELEVATED_ARGUMENT])));
    }

    /// Reads the real token of the test process. Read-only: nothing is started.
    #[test]
    fn the_real_status_can_be_read() {
        let now = status();
        assert!(!now.headline.is_empty());
        assert!(now.can_elevate || now.needs_other_account);
    }
}
