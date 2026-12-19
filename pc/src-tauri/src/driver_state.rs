//! Whether the virtual display driver and its helper service can be used, found by asking
//! Windows (read-only) before an action is tried, so a button can say why it is unavailable
//! instead of failing when pressed.
//!
//! Three things are looked at: the UberDisplay driver service in the service control manager
//! (missing, stopped, running), the service's pipe, and the driver's own pipe. Nothing is
//! installed, started or changed from here except by the explicit functions at the end, which
//! the elevated helper calls.

use serde::Serialize;

use crate::driver_errors::WORKS_WITHOUT;

pub const SERVICE_NAME: &str = "UberDisplayVddService";
pub const SERVICE_DISPLAY_NAME: &str = "UberDisplay VDD Service";
pub const SERVICE_PIPE: &str = r"\\.\pipe\UberDisplayVddService";
pub const DRIVER_PIPE: &str = r"\\.\pipe\MTTVirtualDisplayPipe";

/// What the service control manager says about the service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceState {
    Missing,
    Stopped,
    /// Starting or stopping.
    Changing,
    Running,
    /// It is installed but set to never start.
    Disabled,
    /// Windows would not say; the Windows error number.
    Unknown(u32),
}

/// Where the answers come from. The tests use a fake.
pub trait Probe {
    fn service(&self) -> ServiceState;
    fn pipe_exists(&self, pipe: &str) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Readiness {
    /// The service is not installed.
    ServiceMissing,
    /// The service is installed but not running.
    ServiceStopped,
    /// The service is installed but set to never start.
    ServiceDisabled,
    /// The service runs, the driver is not installed or not turned on.
    DriverMissing,
    /// The driver answers but the service does not: displays can be made, the driver cannot be managed.
    DriverOnly,
    /// Both answer.
    Ready,
    /// Windows would not say.
    Unknown,
}

/// What the Driver view and the display pages show and gate their buttons on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DriverReadiness {
    pub state: Readiness,
    /// `missing`, `stopped`, `changing`, `running`, `disabled` or `unknown`.
    pub service: &'static str,
    pub service_pipe: bool,
    pub driver_pipe: bool,
    /// One line: "Virtual display driver: not installed or not running".
    pub headline: String,
    /// What that means and what to do.
    pub explanation: String,
    /// Why a virtual display cannot be created, removed or configured now; `None` when it can.
    pub display_blocked: Option<String>,
    /// Why the driver cannot be installed, turned on or turned off now; `None` when it can.
    pub manage_blocked: Option<String>,
    /// Which service buttons make sense now.
    pub can_install_service: bool,
    pub can_start_service: bool,
    pub can_stop_service: bool,
}

pub fn detect(probe: &dyn Probe) -> DriverReadiness {
    let service = probe.service();
    let service_pipe = probe.pipe_exists(SERVICE_PIPE);
    let driver_pipe = probe.pipe_exists(DRIVER_PIPE);
    let no_driver = format!(
        "The virtual display driver is not installed or not running, so virtual displays cannot be created or changed. {WORKS_WITHOUT}"
    );
    let (state, headline, explanation, manage_blocked): (Readiness, &str, String, Option<String>) = match (&service, driver_pipe) {
        (ServiceState::Running, true) if service_pipe => (
            Readiness::Ready,
            "Virtual display driver: ready",
            "The driver and its helper service are running.".to_string(),
            None,
        ),
        (ServiceState::Running, false) if service_pipe => (
            Readiness::DriverMissing,
            "Virtual display driver: not installed or not turned on",
            format!("The helper service is running, but the driver itself does not answer. Install it or turn it on below. {WORKS_WITHOUT}"),
            None,
        ),
        (ServiceState::Running | ServiceState::Changing, _) => (
            if driver_pipe { Readiness::DriverOnly } else { Readiness::ServiceStopped },
            "Driver service: starting or not answering",
            "The UberDisplay driver service is installed but does not answer yet. Wait a moment and check again; if it stays like this, stop and start it.".to_string(),
            Some("The driver service does not answer yet.".to_string()),
        ),
        (ServiceState::Missing, true) => (
            Readiness::DriverOnly,
            "Virtual display driver: running, helper service not installed",
            "Virtual displays can be created. Installing, turning on or turning off the driver from here needs the UberDisplay driver service: install it below (Windows asks for administrator permission).".to_string(),
            Some("The UberDisplay driver service is not installed. Install it first.".to_string()),
        ),
        (ServiceState::Missing, false) => (
            Readiness::ServiceMissing,
            "Driver service: not installed",
            format!("The UberDisplay driver service is the helper that installs and turns on the virtual display driver. It is not installed, so driver actions cannot be carried out. Install it below (Windows asks for administrator permission). {WORKS_WITHOUT}"),
            Some("The UberDisplay driver service is not installed. Install it first.".to_string()),
        ),
        (ServiceState::Stopped, _) => (
            if driver_pipe { Readiness::DriverOnly } else { Readiness::ServiceStopped },
            "Driver service: installed, not running",
            format!("The UberDisplay driver service is installed but stopped, so driver actions cannot be carried out. Start it below (Windows asks for administrator permission). {WORKS_WITHOUT}"),
            Some("The UberDisplay driver service is not running. Start it first.".to_string()),
        ),
        (ServiceState::Disabled, _) => (
            if driver_pipe { Readiness::DriverOnly } else { Readiness::ServiceDisabled },
            "Driver service: turned off in Windows",
            "The UberDisplay driver service is installed but set to never start. Set its start type to automatic in Windows Services, then start it.".to_string(),
            Some("The UberDisplay driver service is turned off in Windows Services.".to_string()),
        ),
        (ServiceState::Unknown(code), _) => (
            if driver_pipe { Readiness::DriverOnly } else { Readiness::Unknown },
            "Driver service: state unknown",
            format!("Windows did not say whether the UberDisplay driver service is installed (Windows error {code}). Driver actions are still offered and explain themselves if they fail."),
            None,
        ),
    };
    DriverReadiness {
        state,
        service: match service {
            ServiceState::Missing => "missing",
            ServiceState::Stopped => "stopped",
            ServiceState::Changing => "changing",
            ServiceState::Running => "running",
            ServiceState::Disabled => "disabled",
            ServiceState::Unknown(_) => "unknown",
        },
        service_pipe,
        driver_pipe,
        headline: headline.to_string(),
        explanation,
        display_blocked: if driver_pipe { None } else { Some(no_driver) },
        manage_blocked,
        can_install_service: matches!(service, ServiceState::Missing | ServiceState::Unknown(_)),
        can_start_service: matches!(service, ServiceState::Stopped | ServiceState::Unknown(_)),
        can_stop_service: matches!(service, ServiceState::Running | ServiceState::Changing | ServiceState::Unknown(_)),
    }
}

/// `detect` over this PC as it is now. Read-only.
pub fn current() -> DriverReadiness {
    detect(&platform::System)
}

/// Creates the service for `binary` (the service program next to the app), started by hand
/// (the app starts it when it is needed; the owner can make it automatic on the Driver view).
/// Needs administrator rights. The error is the Windows error number.
///
/// The new service also lets signed-in users start and stop it, so routine start and stop
/// need no Windows prompt (`INTERACTIVE_CONTROL_ACE`).
pub fn install_service(binary: &std::path::Path) -> Result<(), u32> {
    platform::install_service(binary)
}

pub fn start_service() -> Result<(), u32> {
    platform::System.start()
}

pub fn stop_service() -> Result<(), u32> {
    platform::System.stop()
}

pub fn remove_service() -> Result<(), u32> {
    platform::remove_service()
}

// ---------------------------------------------------------------------------------------------
// The service in detail, and its controls
// ---------------------------------------------------------------------------------------------

const STATE_STOPPED: u32 = 1;
const STATE_START_PENDING: u32 = 2;
const STATE_STOP_PENDING: u32 = 3;
const STATE_RUNNING: u32 = 4;
const STATE_CONTINUE_PENDING: u32 = 5;
const STATE_PAUSE_PENDING: u32 = 6;
const STATE_PAUSED: u32 = 7;
const START_AUTO: u32 = 2;
const START_DEMAND: u32 = 3;
const START_DISABLED: u32 = 4;
const ACTION_RESTART: u32 = 1;
/// The service stopped with its own exit code (in `service_exit_code`).
pub const ERROR_SERVICE_SPECIFIC_ERROR: u32 = 1066;
/// The service was never started since Windows started: not a failure.
pub const ERROR_SERVICE_NEVER_STARTED: u32 = 1077;
const ERROR_INVALID_PARAMETER: u32 = 87;

/// The access right for each SDDL letter of a service: CC query config (0x1), LC query status
/// (0x4), RP start (0x10), WP stop (0x20), LO interrogate (0x80), RC read the permissions.
///
/// Signed-in (interactive) users may query, start, stop and interrogate the service, and
/// nothing more: they cannot change its program, its account, its start type, its recovery or
/// its permissions, which stay with administrators. This lets the app start the service when
/// a virtual display is needed and stop it again without a Windows prompt each time. The
/// cost: any signed-in user of this PC can start or stop it, which at worst stops virtual
/// displays for a moment; it gives no one more rights, because what the service runs cannot
/// be changed without administrator rights (as long as the app is installed in a folder only
/// administrators can write to, such as Program Files).
pub const INTERACTIVE_CONTROL_ACE: &str = "(A;;CCLCRPWPLORC;;;IU)";

/// The service's permissions (SDDL) with `INTERACTIVE_CONTROL_ACE` added to its access list,
/// once. Pure, for the tests.
pub fn grant_interactive_control(sddl: &str) -> String {
    if sddl.contains(INTERACTIVE_CONTROL_ACE) {
        return sddl.to_string();
    }
    let Some(dacl) = sddl.find("D:") else {
        return format!("D:{INTERACTIVE_CONTROL_ACE}{sddl}");
    };
    // The access list runs from "D:" to the audit list ("S:") or the end.
    let end = sddl[dacl..].find("S:").map_or(sddl.len(), |at| dacl + at);
    format!("{}{INTERACTIVE_CONTROL_ACE}{}", &sddl[..end], &sddl[end..])
}

/// How the service starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StartType {
    /// With Windows.
    Automatic,
    /// With Windows, a little after the other automatic services.
    AutomaticDelayed,
    /// When something starts it: the app does, when it needs it. The default.
    Manual,
    /// Never.
    Disabled,
}

impl StartType {
    pub const ALL: [StartType; 4] = [StartType::Automatic, StartType::AutomaticDelayed, StartType::Manual, StartType::Disabled];

    /// The word on the command line of the elevated helper.
    pub fn word(self) -> &'static str {
        match self {
            StartType::Automatic => "automatic",
            StartType::AutomaticDelayed => "delayed",
            StartType::Manual => "manual",
            StartType::Disabled => "disabled",
        }
    }

    pub fn from_word(word: &str) -> Option<StartType> {
        StartType::ALL.into_iter().find(|start| start.word() == word)
    }

    pub fn label(self) -> &'static str {
        match self {
            StartType::Automatic => "Automatic",
            StartType::AutomaticDelayed => "Automatic (delayed start)",
            StartType::Manual => "Manual",
            StartType::Disabled => "Disabled",
        }
    }

    /// The service control manager's start type and its "delayed" flag.
    pub fn to_scm(self) -> (u32, bool) {
        match self {
            StartType::Automatic => (START_AUTO, false),
            StartType::AutomaticDelayed => (START_AUTO, true),
            StartType::Manual => (START_DEMAND, false),
            StartType::Disabled => (START_DISABLED, false),
        }
    }

    /// The other way; `None` for the start types of drivers (boot, system).
    pub fn from_scm(start: u32, delayed: bool) -> Option<StartType> {
        match start {
            START_AUTO if delayed => Some(StartType::AutomaticDelayed),
            START_AUTO => Some(StartType::Automatic),
            START_DEMAND => Some(StartType::Manual),
            START_DISABLED => Some(StartType::Disabled),
            _ => None,
        }
    }
}

pub const MAX_RECOVERY_RETRIES: u32 = 3;
pub const MAX_RECOVERY_DELAY_SECONDS: u32 = 3600;
/// After a day without failures the count of restarts starts again.
pub const RECOVERY_RESET_SECONDS: u32 = 86_400;

/// "Restart the service if it stops unexpectedly".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recovery {
    pub restart_on_failure: bool,
    /// How many times in a row it is restarted, 0 to 3 (a restart for each failure, then nothing).
    pub retries: u32,
    /// How long Windows waits before each restart, 1 to 3600 seconds.
    pub delay_seconds: u32,
}

impl Default for Recovery {
    fn default() -> Self {
        Self { restart_on_failure: false, retries: 0, delay_seconds: 60 }
    }
}

impl Recovery {
    /// The values the controls accept; anything else is refused before Windows is asked.
    pub fn validate(self) -> Result<Recovery, String> {
        if self.retries > MAX_RECOVERY_RETRIES {
            return Err(format!("The service can be restarted at most {MAX_RECOVERY_RETRIES} times in a row."));
        }
        if !(1..=MAX_RECOVERY_DELAY_SECONDS).contains(&self.delay_seconds) {
            return Err(format!("The wait before a restart must be 1 to {MAX_RECOVERY_DELAY_SECONDS} seconds."));
        }
        if self.restart_on_failure && self.retries == 0 {
            return Err("Choose at least one restart, or turn restarting off.".to_string());
        }
        Ok(self)
    }

    /// The failure actions Windows is given: (action, delay in milliseconds), one per restart.
    pub fn to_actions(self) -> Vec<(u32, u32)> {
        if !self.restart_on_failure {
            return Vec::new();
        }
        vec![(ACTION_RESTART, self.delay_seconds.saturating_mul(1000)); self.retries as usize]
    }

    /// What Windows' failure actions mean, read back.
    pub fn from_actions(actions: &[(u32, u32)]) -> Recovery {
        let restarts: Vec<u32> = actions.iter().filter(|(kind, _)| *kind == ACTION_RESTART).map(|(_, delay)| *delay).collect();
        Recovery {
            restart_on_failure: !restarts.is_empty(),
            retries: restarts.len() as u32,
            delay_seconds: restarts.first().map_or(60, |delay| (delay / 1000).max(1)),
        }
    }
}

/// What the service control manager says about the service, before it is put into words.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RawService {
    pub current_state: u32,
    pub win32_exit_code: u32,
    pub service_exit_code: u32,
    pub pid: u32,
    pub start_type: u32,
    pub delayed: bool,
    /// (action, delay in milliseconds); `None` when Windows would not say.
    pub actions: Option<Vec<(u32, u32)>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RunState {
    NotInstalled,
    Stopped,
    StartPending,
    StopPending,
    Running,
    ContinuePending,
    PausePending,
    Paused,
    /// Stopped with an error; the code is in `exit_code` (and `service_exit_code`).
    Failed,
    /// Windows would not say.
    Unknown,
}

/// The service for the Driver view's "Driver service" card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceDetails {
    pub state: RunState,
    /// "Running", "Stopped", "Stopped after a failure (exit code 1066, service code 3)".
    pub state_text: String,
    pub start_type: Option<StartType>,
    pub recovery: Option<Recovery>,
    pub pid: Option<u32>,
    pub exit_code: Option<u32>,
    pub service_exit_code: Option<u32>,
    /// This process can start and stop the service without a Windows prompt.
    pub user_can_control: bool,
    pub can_start: bool,
    pub can_stop: bool,
    pub can_restart: bool,
    /// The Windows error number when the service could not be read.
    pub query_error: Option<u32>,
}

/// Puts what the service control manager says into words. Pure, for the tests.
pub fn describe_service(raw: Result<RawService, u32>, user_can_control: bool) -> ServiceDetails {
    let raw = match raw {
        Ok(raw) => raw,
        Err(code) => {
            let missing = code == crate::driver_errors::ERROR_SERVICE_DOES_NOT_EXIST;
            return ServiceDetails {
                state: if missing { RunState::NotInstalled } else { RunState::Unknown },
                state_text: if missing { "Not installed".to_string() } else { format!("Not known (Windows error {code})") },
                start_type: None,
                recovery: None,
                pid: None,
                exit_code: None,
                service_exit_code: None,
                user_can_control: false,
                can_start: false,
                can_stop: false,
                can_restart: false,
                query_error: if missing { None } else { Some(code) },
            };
        }
    };
    let failed_code = match raw.win32_exit_code {
        0 | ERROR_SERVICE_NEVER_STARTED => None,
        code => Some(code),
    };
    let start_type = StartType::from_scm(raw.start_type, raw.delayed);
    let (state, state_text) = match raw.current_state {
        STATE_STOPPED => match failed_code {
            Some(ERROR_SERVICE_SPECIFIC_ERROR) => (RunState::Failed, format!("Stopped after a failure (service code {})", raw.service_exit_code)),
            Some(code) => (RunState::Failed, format!("Stopped after a failure (exit code {code})")),
            None => (RunState::Stopped, "Stopped".to_string()),
        },
        STATE_START_PENDING => (RunState::StartPending, "Starting".to_string()),
        STATE_STOP_PENDING => (RunState::StopPending, "Stopping".to_string()),
        STATE_RUNNING => (RunState::Running, "Running".to_string()),
        STATE_CONTINUE_PENDING => (RunState::ContinuePending, "Resuming".to_string()),
        STATE_PAUSE_PENDING => (RunState::PausePending, "Pausing".to_string()),
        STATE_PAUSED => (RunState::Paused, "Paused".to_string()),
        other => (RunState::Unknown, format!("Not known (state {other})")),
    };
    let stopped = matches!(state, RunState::Stopped | RunState::Failed);
    let disabled = start_type == Some(StartType::Disabled);
    let running = matches!(state, RunState::Running | RunState::Paused | RunState::StartPending);
    ServiceDetails {
        state,
        state_text,
        start_type,
        recovery: raw.actions.as_deref().map(Recovery::from_actions),
        pid: (raw.pid != 0).then_some(raw.pid),
        exit_code: failed_code,
        service_exit_code: (failed_code == Some(ERROR_SERVICE_SPECIFIC_ERROR)).then_some(raw.service_exit_code),
        user_can_control,
        can_start: stopped && !disabled,
        can_stop: running,
        can_restart: (running || stopped) && !disabled,
        query_error: None,
    }
}

/// The service control manager, as far as the service is concerned. The tests use a fake, so
/// nothing in a test reaches the real service.
pub trait Scm {
    /// `Err(1060)` when the service is not installed.
    fn query(&self) -> Result<RawService, u32>;
    /// Whether this process may start and stop the service without more rights.
    fn user_can_control(&self) -> bool;
    fn start(&self) -> Result<(), u32>;
    fn stop(&self) -> Result<(), u32>;
    fn set_start_type(&self, start: StartType) -> Result<(), u32>;
    fn set_recovery(&self, recovery: Recovery) -> Result<(), u32>;
}

/// Start, stop or restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
}

impl ServiceAction {
    pub fn from_word(word: &str) -> Option<ServiceAction> {
        match word {
            "start" => Some(ServiceAction::Start),
            "stop" => Some(ServiceAction::Stop),
            "restart" => Some(ServiceAction::Restart),
            _ => None,
        }
    }
}

pub fn details_with(scm: &dyn Scm) -> ServiceDetails {
    let raw = scm.query();
    let can = raw.is_ok() && scm.user_can_control();
    describe_service(raw, can)
}

/// Stops the service, waits until Windows says it stopped (at most `timeout`), and starts it.
/// A service that was stopped is just started.
pub fn restart_with(scm: &dyn Scm, timeout: std::time::Duration, poll: std::time::Duration) -> Result<(), u32> {
    let raw = scm.query()?;
    if raw.current_state != STATE_STOPPED {
        match scm.stop() {
            Ok(()) | Err(crate::driver_errors::ERROR_SERVICE_NOT_ACTIVE) => {}
            Err(code) => return Err(code),
        }
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if scm.query()?.current_state == STATE_STOPPED {
                break;
            }
            if std::time::Instant::now() >= deadline {
                return Err(crate::driver_errors::ERROR_SERVICE_REQUEST_TIMEOUT);
            }
            std::thread::sleep(poll);
        }
    }
    scm.start()
}

/// Carries out one action on `scm`. The error is the Windows error number.
pub fn control_with(scm: &dyn Scm, action: ServiceAction) -> Result<(), u32> {
    match action {
        ServiceAction::Start => scm.start(),
        ServiceAction::Stop => scm.stop(),
        ServiceAction::Restart => restart_with(scm, std::time::Duration::from_secs(20), std::time::Duration::from_millis(250)),
    }
}

pub fn set_start_type_with(scm: &dyn Scm, start: StartType) -> Result<(), u32> {
    scm.query()?;
    scm.set_start_type(start)
}

pub fn set_recovery_with(scm: &dyn Scm, recovery: Recovery) -> Result<(), u32> {
    let recovery = recovery.validate().map_err(|_| ERROR_INVALID_PARAMETER)?;
    scm.query()?;
    scm.set_recovery(recovery)
}

/// The real service control manager of this PC.
pub fn system_scm() -> &'static dyn Scm {
    &platform::System
}

/// The service in detail, asked from Windows. Read-only.
pub fn service_details() -> ServiceDetails {
    details_with(system_scm())
}

/// The service's state as text for the Driver view's "Show Windows' report". Read-only.
pub fn service_report(details: &ServiceDetails) -> String {
    let mut lines = vec![
        format!("Service: {SERVICE_NAME} ({SERVICE_DISPLAY_NAME})"),
        format!("State: {}", details.state_text),
    ];
    if let Some(start) = details.start_type {
        lines.push(format!("Startup type: {}", start.label()));
    }
    if let Some(recovery) = details.recovery {
        lines.push(if recovery.restart_on_failure {
            format!("Restarted after a failure: up to {} times, after {} s", recovery.retries, recovery.delay_seconds)
        } else {
            "Restarted after a failure: no".to_string()
        });
    }
    if let Some(pid) = details.pid {
        lines.push(format!("Process id: {pid}"));
    }
    lines.push(format!(
        "Start and stop without a prompt: {}",
        if details.user_can_control { "yes" } else { "no (administrator permission is asked for)" }
    ));
    lines.join("\n")
}

/// The service program that ships next to the app.
pub fn service_binary() -> Result<std::path::PathBuf, u32> {
    let current = std::env::current_exe().map_err(|_| crate::driver_errors::ERROR_FILE_NOT_FOUND)?;
    let candidate = current.parent().map(|parent| parent.join("vdd_service.exe"));
    candidate.filter(|path| path.is_file()).ok_or(crate::driver_errors::ERROR_FILE_NOT_FOUND)
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;

    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{GetLastError, BOOL, ERROR_FILE_NOT_FOUND};
    use windows::Win32::Security::{DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SC_HANDLE};
    use windows::Win32::System::Pipes::WaitNamedPipeW;
    use windows::Win32::System::Services::{
        ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService, CreateServiceW, DeleteService, OpenSCManagerW,
        OpenServiceW, QueryServiceConfig2W, QueryServiceConfigW, QueryServiceObjectSecurity, QueryServiceStatus, QueryServiceStatusEx,
        SetServiceObjectSecurity, StartServiceW, ENUM_SERVICE_TYPE, QUERY_SERVICE_CONFIGW, SC_ACTION, SC_ACTION_NONE, SC_ACTION_TYPE,
        SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE, SC_STATUS_PROCESS_INFO, SERVICE_CHANGE_CONFIG,
        SERVICE_CONFIG_DELAYED_AUTO_START_INFO, SERVICE_CONFIG_FAILURE_ACTIONS, SERVICE_CONFIG_FAILURE_ACTIONS_FLAG,
        SERVICE_CONTROL_STOP, SERVICE_DELAYED_AUTO_START_INFO, SERVICE_DEMAND_START, SERVICE_DISABLED, SERVICE_ERROR,
        SERVICE_ERROR_NORMAL, SERVICE_FAILURE_ACTIONSW, SERVICE_FAILURE_ACTIONS_FLAG, SERVICE_NO_CHANGE, SERVICE_QUERY_CONFIG,
        SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_START_TYPE, SERVICE_STATUS, SERVICE_STATUS_PROCESS,
        SERVICE_STOP, SERVICE_STOPPED, SERVICE_WIN32_OWN_PROCESS,
    };

    use super::{Probe, RawService, Recovery, Scm, ServiceState, StartType, RECOVERY_RESET_SECONDS, SERVICE_DISPLAY_NAME, SERVICE_NAME};

    const DELETE: u32 = 0x0001_0000;
    const READ_CONTROL: u32 = 0x0002_0000;
    const WRITE_DAC: u32 = 0x0004_0000;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn number(error: windows::core::Error) -> u32 {
        (error.code().0 as u32) & 0xFFFF
    }

    struct Handle(SC_HANDLE);
    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseServiceHandle(self.0);
            }
        }
    }

    fn manager(access: u32) -> Result<Handle, u32> {
        unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access) }.map(Handle).map_err(number)
    }

    fn service(manager: &Handle, access: u32) -> Result<Handle, u32> {
        let name = wide(SERVICE_NAME);
        unsafe { OpenServiceW(manager.0, PCWSTR::from_raw(name.as_ptr()), access) }.map(Handle).map_err(number)
    }

    pub struct System;

    impl Probe for System {
        fn service(&self) -> ServiceState {
            let manager = match manager(SC_MANAGER_CONNECT) {
                Ok(manager) => manager,
                Err(code) => return ServiceState::Unknown(code),
            };
            let handle = match service(&manager, SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG) {
                Ok(handle) => handle,
                Err(code) if code == crate::driver_errors::ERROR_SERVICE_DOES_NOT_EXIST => return ServiceState::Missing,
                Err(code) => return ServiceState::Unknown(code),
            };
            let mut status = SERVICE_STATUS::default();
            if let Err(error) = unsafe { QueryServiceStatus(handle.0, &mut status) } {
                return ServiceState::Unknown(number(error));
            }
            if status.dwCurrentState == SERVICE_RUNNING {
                return ServiceState::Running;
            }
            if status.dwCurrentState != SERVICE_STOPPED {
                return ServiceState::Changing;
            }
            // Stopped: say so, unless it is set to never start.
            let mut buffer = vec![0u64; 1024];
            let mut needed = 0u32;
            let config = buffer.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW;
            if unsafe { QueryServiceConfigW(handle.0, Some(config), (buffer.len() * 8) as u32, &mut needed) }.is_ok()
                && unsafe { (*config).dwStartType } == SERVICE_DISABLED
            {
                return ServiceState::Disabled;
            }
            ServiceState::Stopped
        }

        fn pipe_exists(&self, pipe: &str) -> bool {
            let name = wide(pipe);
            // Asks whether an instance could be waited for; nothing is opened. A pipe that
            // exists answers at once or reports a timeout, one that does not reports "not found".
            if unsafe { WaitNamedPipeW(PCWSTR::from_raw(name.as_ptr()), 1) }.as_bool() {
                return true;
            }
            let last = unsafe { GetLastError() };
            last != ERROR_FILE_NOT_FOUND
        }
    }

    pub fn install_service(binary: &std::path::Path) -> Result<(), u32> {
        let manager = manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
        let name = wide(SERVICE_NAME);
        let display = wide(SERVICE_DISPLAY_NAME);
        // Quoted, so a path with spaces is one program and not a program with arguments.
        let path = wide(&format!("\"{}\"", binary.display()));
        let handle = unsafe {
            CreateServiceW(
                manager.0,
                PCWSTR::from_raw(name.as_ptr()),
                PCWSTR::from_raw(display.as_ptr()),
                SERVICE_QUERY_STATUS | SERVICE_START | READ_CONTROL | WRITE_DAC,
                SERVICE_WIN32_OWN_PROCESS,
                // Started by the app when it is needed; the owner can make it automatic.
                SERVICE_DEMAND_START,
                SERVICE_ERROR_NORMAL,
                PCWSTR::from_raw(path.as_ptr()),
                PCWSTR::null(),
                None,
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
            )
        }
        .map(Handle)
        .map_err(number)?;
        // The service is there even if this step fails; start and stop then ask for permission.
        if let Err(code) = grant_interactive_control(&handle) {
            crate::event_log::warning(
                None,
                "driver.service.acl",
                format!("Signed-in users could not be allowed to start and stop the driver service (Windows error {code}); each start and stop asks for administrator permission."),
            );
        }
        Ok(())
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor: *const c_void,
            revision: u32,
            information: u32,
            text: *mut *mut u16,
            length: *mut u32,
        ) -> i32;
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(text: *const u16, revision: u32, descriptor: *mut *mut c_void, length: *mut u32) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    /// Adds `INTERACTIVE_CONTROL_ACE` to the service's access list.
    fn grant_interactive_control(handle: &Handle) -> Result<(), u32> {
        const SDDL_REVISION_1: u32 = 1;
        unsafe {
            let mut needed = 0u32;
            let _ = QueryServiceObjectSecurity(handle.0, DACL_SECURITY_INFORMATION.0, PSECURITY_DESCRIPTOR(std::ptr::null_mut()), 0, &mut needed);
            if needed == 0 {
                return Err(GetLastError().0);
            }
            let mut buffer = vec![0u8; needed as usize];
            QueryServiceObjectSecurity(handle.0, DACL_SECURITY_INFORMATION.0, PSECURITY_DESCRIPTOR(buffer.as_mut_ptr() as *mut c_void), needed, &mut needed)
                .map_err(number)?;
            let mut text: *mut u16 = std::ptr::null_mut();
            if ConvertSecurityDescriptorToStringSecurityDescriptorW(buffer.as_ptr() as *const c_void, SDDL_REVISION_1, DACL_SECURITY_INFORMATION.0, &mut text, std::ptr::null_mut()) == 0 {
                return Err(GetLastError().0);
            }
            let current = PCWSTR::from_raw(text).to_string().unwrap_or_default();
            LocalFree(text as *mut c_void);
            let granted = wide(&super::grant_interactive_control(&current));
            let mut descriptor: *mut c_void = std::ptr::null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(granted.as_ptr(), SDDL_REVISION_1, &mut descriptor, std::ptr::null_mut()) == 0 {
                return Err(GetLastError().0);
            }
            let result = SetServiceObjectSecurity(handle.0, DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR(descriptor)).map_err(number);
            LocalFree(descriptor);
            result
        }
    }

    fn buffer_of(query: impl Fn(Option<&mut [u8]>, *mut u32) -> windows::core::Result<()>) -> Option<Vec<u8>> {
        let mut needed = 0u32;
        let _ = query(None, &mut needed);
        if needed == 0 {
            return None;
        }
        let mut buffer = vec![0u8; needed as usize + 16];
        query(Some(&mut buffer), &mut needed).ok().map(|()| buffer)
    }

    impl Scm for System {
        fn query(&self) -> Result<RawService, u32> {
            let manager = manager(SC_MANAGER_CONNECT)?;
            let handle = service(&manager, SERVICE_QUERY_STATUS | SERVICE_QUERY_CONFIG)?;
            let mut raw = RawService::default();
            unsafe {
                let mut status = [0u8; std::mem::size_of::<SERVICE_STATUS_PROCESS>()];
                let mut needed = 0u32;
                QueryServiceStatusEx(handle.0, SC_STATUS_PROCESS_INFO, Some(&mut status), &mut needed).map_err(number)?;
                let status: SERVICE_STATUS_PROCESS = std::ptr::read_unaligned(status.as_ptr() as *const SERVICE_STATUS_PROCESS);
                raw.current_state = status.dwCurrentState.0;
                raw.win32_exit_code = status.dwWin32ExitCode;
                raw.service_exit_code = status.dwServiceSpecificExitCode;
                raw.pid = status.dwProcessId;

                let config = buffer_of(|buffer, needed| {
                    let (pointer, size) = match buffer {
                        Some(buffer) => (Some(buffer.as_mut_ptr() as *mut QUERY_SERVICE_CONFIGW), buffer.len() as u32),
                        None => (None, 0),
                    };
                    QueryServiceConfigW(handle.0, pointer, size, needed)
                });
                if let Some(config) = config {
                    raw.start_type = std::ptr::read_unaligned(config.as_ptr() as *const QUERY_SERVICE_CONFIGW).dwStartType.0;
                }
                let delayed = buffer_of(|buffer, needed| QueryServiceConfig2W(handle.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, buffer, needed));
                if let Some(delayed) = delayed {
                    raw.delayed = std::ptr::read_unaligned(delayed.as_ptr() as *const SERVICE_DELAYED_AUTO_START_INFO).fDelayedAutostart.as_bool();
                }
                let failure = buffer_of(|buffer, needed| QueryServiceConfig2W(handle.0, SERVICE_CONFIG_FAILURE_ACTIONS, buffer, needed));
                raw.actions = failure.map(|buffer| {
                    let actions = std::ptr::read_unaligned(buffer.as_ptr() as *const SERVICE_FAILURE_ACTIONSW);
                    if actions.lpsaActions.is_null() || actions.cActions == 0 {
                        return Vec::new();
                    }
                    // The actions point into the same buffer.
                    (0..actions.cActions as usize)
                        .map(|index| {
                            let action = std::ptr::read_unaligned(actions.lpsaActions.add(index));
                            (action.Type.0 as u32, action.Delay)
                        })
                        .collect()
                });
            }
            Ok(raw)
        }

        fn user_can_control(&self) -> bool {
            manager(SC_MANAGER_CONNECT).and_then(|manager| service(&manager, SERVICE_START | SERVICE_STOP)).is_ok()
        }

        fn start(&self) -> Result<(), u32> {
            let manager = manager(SC_MANAGER_CONNECT)?;
            let handle = service(&manager, SERVICE_START)?;
            unsafe { StartServiceW(handle.0, None) }.map_err(number)
        }

        fn stop(&self) -> Result<(), u32> {
            let manager = manager(SC_MANAGER_CONNECT)?;
            let handle = service(&manager, SERVICE_STOP)?;
            let mut status = SERVICE_STATUS::default();
            unsafe { ControlService(handle.0, SERVICE_CONTROL_STOP, &mut status) }.map_err(number)
        }

        fn set_start_type(&self, start: StartType) -> Result<(), u32> {
            let manager = manager(SC_MANAGER_CONNECT)?;
            let handle = service(&manager, SERVICE_CHANGE_CONFIG)?;
            let (kind, delayed) = start.to_scm();
            unsafe {
                ChangeServiceConfigW(
                    handle.0,
                    ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
                    SERVICE_START_TYPE(kind),
                    SERVICE_ERROR(SERVICE_NO_CHANGE),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    None,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    PCWSTR::null(),
                )
                .map_err(number)?;
                // Only an automatic service can be delayed; the flag is cleared for the others.
                let info = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: BOOL::from(delayed) };
                ChangeServiceConfig2W(handle.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(&info as *const _ as *const c_void)).map_err(number)
            }
        }

        fn set_recovery(&self, recovery: Recovery) -> Result<(), u32> {
            let manager = manager(SC_MANAGER_CONNECT)?;
            // A restart action needs the right to start the service on the same handle.
            let handle = service(&manager, SERVICE_CHANGE_CONFIG | SERVICE_START)?;
            let mut actions: Vec<SC_ACTION> = recovery
                .to_actions()
                .into_iter()
                .map(|(kind, delay)| SC_ACTION { Type: SC_ACTION_TYPE(kind as i32), Delay: delay })
                .collect();
            // An empty list (not a missing one) removes the actions.
            let mut none = [SC_ACTION { Type: SC_ACTION_NONE, Delay: 0 }];
            let failure = SERVICE_FAILURE_ACTIONSW {
                dwResetPeriod: RECOVERY_RESET_SECONDS,
                lpRebootMsg: PWSTR::null(),
                lpCommand: PWSTR::null(),
                cActions: actions.len() as u32,
                lpsaActions: if actions.is_empty() { none.as_mut_ptr() } else { actions.as_mut_ptr() },
            };
            unsafe {
                ChangeServiceConfig2W(handle.0, SERVICE_CONFIG_FAILURE_ACTIONS, Some(&failure as *const _ as *const c_void)).map_err(number)?;
                // Also when the service stops with an error, not only when its process ends.
                let flag = SERVICE_FAILURE_ACTIONS_FLAG { fFailureActionsOnNonCrashFailures: BOOL::from(recovery.restart_on_failure) };
                ChangeServiceConfig2W(handle.0, SERVICE_CONFIG_FAILURE_ACTIONS_FLAG, Some(&flag as *const _ as *const c_void)).map_err(number)
            }
        }
    }

    pub fn remove_service() -> Result<(), u32> {
        let manager = manager(SC_MANAGER_CONNECT)?;
        let handle = service(&manager, DELETE)?;
        unsafe { DeleteService(handle.0) }.map_err(number)
    }
}

#[cfg(not(windows))]
mod platform {
    use super::{Probe, ServiceState};

    pub struct System;

    impl Probe for System {
        fn service(&self) -> ServiceState {
            ServiceState::Missing
        }
        fn pipe_exists(&self, _pipe: &str) -> bool {
            false
        }
    }

    impl super::Scm for System {
        fn query(&self) -> Result<super::RawService, u32> {
            Err(crate::driver_errors::ERROR_SERVICE_DOES_NOT_EXIST)
        }
        fn user_can_control(&self) -> bool {
            false
        }
        fn start(&self) -> Result<(), u32> {
            Err(50)
        }
        fn stop(&self) -> Result<(), u32> {
            Err(50)
        }
        fn set_start_type(&self, _start: super::StartType) -> Result<(), u32> {
            Err(50)
        }
        fn set_recovery(&self, _recovery: super::Recovery) -> Result<(), u32> {
            Err(50)
        }
    }

    pub fn install_service(_binary: &std::path::Path) -> Result<(), u32> {
        Err(50)
    }
    pub fn remove_service() -> Result<(), u32> {
        Err(50)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        service: ServiceState,
        service_pipe: bool,
        driver_pipe: bool,
    }

    impl Probe for Fake {
        fn service(&self) -> ServiceState {
            self.service.clone()
        }
        fn pipe_exists(&self, pipe: &str) -> bool {
            if pipe == SERVICE_PIPE {
                self.service_pipe
            } else {
                self.driver_pipe
            }
        }
    }

    fn look(service: ServiceState, service_pipe: bool, driver_pipe: bool) -> DriverReadiness {
        detect(&Fake { service, service_pipe, driver_pipe })
    }

    #[test]
    fn a_missing_service_is_told_apart_from_a_stopped_one() {
        let missing = look(ServiceState::Missing, false, false);
        assert_eq!(missing.state, Readiness::ServiceMissing);
        assert_eq!(missing.service, "missing");
        assert!(missing.can_install_service && !missing.can_start_service && !missing.can_stop_service);
        assert!(missing.manage_blocked.as_deref().unwrap().contains("not installed"));
        assert!(missing.display_blocked.is_some());

        let stopped = look(ServiceState::Stopped, false, false);
        assert_eq!(stopped.state, Readiness::ServiceStopped);
        assert!(!stopped.can_install_service && stopped.can_start_service && !stopped.can_stop_service);
        assert!(stopped.manage_blocked.as_deref().unwrap().contains("not running"));
    }

    #[test]
    fn a_running_service_without_the_driver_says_the_driver_is_missing() {
        let state = look(ServiceState::Running, true, false);
        assert_eq!(state.state, Readiness::DriverMissing);
        // The driver can be installed through the service, but no display can be made yet.
        assert_eq!(state.manage_blocked, None);
        assert!(state.display_blocked.as_deref().unwrap().contains("test pattern"));
        assert!(state.can_stop_service && !state.can_start_service);
    }

    #[test]
    fn both_answering_is_ready_and_blocks_nothing() {
        let state = look(ServiceState::Running, true, true);
        assert_eq!(state.state, Readiness::Ready);
        assert_eq!((state.display_blocked, state.manage_blocked), (None, None));
    }

    #[test]
    fn the_driver_alone_still_makes_displays() {
        let state = look(ServiceState::Missing, false, true);
        assert_eq!(state.state, Readiness::DriverOnly);
        assert_eq!(state.display_blocked, None);
        assert!(state.manage_blocked.is_some());
    }

    #[test]
    fn a_service_that_runs_but_has_no_pipe_yet_is_not_ready() {
        let state = look(ServiceState::Running, false, false);
        assert_eq!(state.state, Readiness::ServiceStopped);
        assert!(state.manage_blocked.is_some());
        assert!(state.headline.contains("not answering"));
    }

    #[test]
    fn a_disabled_or_unreadable_service_is_explained() {
        let disabled = look(ServiceState::Disabled, false, false);
        assert_eq!(disabled.state, Readiness::ServiceDisabled);
        assert!(disabled.explanation.contains("Windows Services"));
        let unknown = look(ServiceState::Unknown(5), false, false);
        assert_eq!(unknown.state, Readiness::Unknown);
        // Nothing is blocked on a guess: the action is offered and explains itself.
        assert_eq!(unknown.manage_blocked, None);
        assert!(unknown.can_install_service && unknown.can_start_service && unknown.can_stop_service);
    }

    use std::cell::RefCell;

    /// A service control manager in memory. Every call is written down.
    struct FakeScm {
        raw: RefCell<Option<RawService>>,
        can_control: bool,
        calls: RefCell<Vec<String>>,
        /// Answers for the next calls of `start`, `stop`, `set_start_type` or `set_recovery`.
        fail: RefCell<Option<u32>>,
        /// `stop` leaves the service "stopping" for this many queries.
        stop_takes: RefCell<u32>,
    }

    impl FakeScm {
        fn installed(state: u32, start: StartType) -> FakeScm {
            let (start_type, delayed) = start.to_scm();
            FakeScm {
                raw: RefCell::new(Some(RawService { current_state: state, start_type, delayed, actions: Some(Vec::new()), ..RawService::default() })),
                can_control: true,
                calls: RefCell::new(Vec::new()),
                fail: RefCell::new(None),
                stop_takes: RefCell::new(0),
            }
        }
        fn missing() -> FakeScm {
            FakeScm { raw: RefCell::new(None), ..FakeScm::installed(STATE_STOPPED, StartType::Manual) }
        }
        fn state(&self) -> u32 {
            self.raw.borrow().as_ref().unwrap().current_state
        }
        fn set_state(&self, state: u32) {
            self.raw.borrow_mut().as_mut().unwrap().current_state = state;
        }
        fn failure(&self) -> Result<(), u32> {
            match self.fail.borrow_mut().take() {
                Some(code) => Err(code),
                None => Ok(()),
            }
        }
    }

    impl Scm for FakeScm {
        fn query(&self) -> Result<RawService, u32> {
            self.calls.borrow_mut().push("query".into());
            let mut pending = self.stop_takes.borrow_mut();
            if *pending > 0 {
                *pending -= 1;
                if *pending == 0 {
                    self.set_state(STATE_STOPPED);
                }
            }
            self.raw.borrow().clone().ok_or(crate::driver_errors::ERROR_SERVICE_DOES_NOT_EXIST)
        }
        fn user_can_control(&self) -> bool {
            self.can_control
        }
        fn start(&self) -> Result<(), u32> {
            self.calls.borrow_mut().push("start".into());
            self.failure()?;
            if self.state() == STATE_RUNNING {
                return Err(crate::driver_errors::ERROR_SERVICE_ALREADY_RUNNING);
            }
            if self.raw.borrow().as_ref().unwrap().start_type == START_DISABLED {
                return Err(crate::driver_errors::ERROR_SERVICE_DISABLED);
            }
            self.set_state(STATE_RUNNING);
            Ok(())
        }
        fn stop(&self) -> Result<(), u32> {
            self.calls.borrow_mut().push("stop".into());
            self.failure()?;
            if self.state() == STATE_STOPPED {
                return Err(crate::driver_errors::ERROR_SERVICE_NOT_ACTIVE);
            }
            if *self.stop_takes.borrow() > 0 {
                self.set_state(STATE_STOP_PENDING);
            } else {
                self.set_state(STATE_STOPPED);
            }
            Ok(())
        }
        fn set_start_type(&self, start: StartType) -> Result<(), u32> {
            self.calls.borrow_mut().push(format!("start-type {}", start.word()));
            self.failure()?;
            let (kind, delayed) = start.to_scm();
            let mut raw = self.raw.borrow_mut();
            let raw = raw.as_mut().unwrap();
            raw.start_type = kind;
            raw.delayed = delayed;
            Ok(())
        }
        fn set_recovery(&self, recovery: Recovery) -> Result<(), u32> {
            self.calls.borrow_mut().push(format!("recovery {}", recovery.retries));
            self.failure()?;
            self.raw.borrow_mut().as_mut().unwrap().actions = Some(recovery.to_actions());
            Ok(())
        }
    }

    #[test]
    fn each_start_type_maps_to_the_scm_values_and_back() {
        assert_eq!(StartType::Automatic.to_scm(), (2, false));
        assert_eq!(StartType::AutomaticDelayed.to_scm(), (2, true));
        assert_eq!(StartType::Manual.to_scm(), (3, false));
        assert_eq!(StartType::Disabled.to_scm(), (4, false));
        for start in StartType::ALL {
            let (kind, delayed) = start.to_scm();
            assert_eq!(StartType::from_scm(kind, delayed), Some(start));
            assert_eq!(StartType::from_word(start.word()), Some(start));
        }
        // A delayed flag on a service that is not automatic means nothing.
        assert_eq!(StartType::from_scm(3, true), Some(StartType::Manual));
        // Boot and system start are for drivers, not this service.
        assert_eq!(StartType::from_scm(0, false), None);
        assert_eq!(StartType::from_word("Automatic"), None);
        assert_eq!(serde_json::to_value(StartType::AutomaticDelayed).unwrap(), "automaticDelayed");
    }

    #[test]
    fn the_service_state_is_put_into_words() {
        let missing = details_with(&FakeScm::missing());
        assert_eq!(missing.state, RunState::NotInstalled);
        assert!(!missing.can_start && !missing.can_stop && missing.query_error.is_none());

        let running = details_with(&FakeScm::installed(STATE_RUNNING, StartType::Automatic));
        assert_eq!((running.state, running.start_type), (RunState::Running, Some(StartType::Automatic)));
        assert!(running.can_stop && running.can_restart && !running.can_start && running.user_can_control);

        let failed = describe_service(Ok(RawService { current_state: STATE_STOPPED, win32_exit_code: 1066, service_exit_code: 3, start_type: 3, ..RawService::default() }), false);
        assert_eq!(failed.state, RunState::Failed);
        assert_eq!((failed.exit_code, failed.service_exit_code), (Some(1066), Some(3)));
        assert!(failed.state_text.contains("service code 3") && failed.can_start);

        let never = describe_service(Ok(RawService { current_state: STATE_STOPPED, win32_exit_code: 1077, start_type: 3, ..RawService::default() }), false);
        assert_eq!(never.state, RunState::Stopped);

        let disabled = details_with(&FakeScm::installed(STATE_STOPPED, StartType::Disabled));
        assert!(!disabled.can_start && !disabled.can_restart);

        for (state, expected) in [(2, RunState::StartPending), (3, RunState::StopPending), (5, RunState::ContinuePending), (6, RunState::PausePending), (7, RunState::Paused)] {
            assert_eq!(describe_service(Ok(RawService { current_state: state, start_type: 3, ..RawService::default() }), true).state, expected);
        }
        let unknown = describe_service(Err(5), false);
        assert_eq!((unknown.state, unknown.query_error), (RunState::Unknown, Some(5)));
        let json = serde_json::to_value(&running).unwrap();
        assert_eq!(json["state"], "running");
        assert_eq!(json["userCanControl"], true);
    }

    #[test]
    fn start_stop_and_restart_go_through_the_scm() {
        let scm = FakeScm::installed(STATE_STOPPED, StartType::Manual);
        control_with(&scm, ServiceAction::Start).unwrap();
        assert_eq!(scm.state(), STATE_RUNNING);
        assert_eq!(control_with(&scm, ServiceAction::Start), Err(crate::driver_errors::ERROR_SERVICE_ALREADY_RUNNING));
        control_with(&scm, ServiceAction::Stop).unwrap();
        assert_eq!(scm.state(), STATE_STOPPED);
        assert_eq!(control_with(&scm, ServiceAction::Stop), Err(crate::driver_errors::ERROR_SERVICE_NOT_ACTIVE));

        // Restart of a running service: stop, wait for "stopped", start.
        scm.set_state(STATE_RUNNING);
        *scm.stop_takes.borrow_mut() = 3;
        scm.calls.borrow_mut().clear();
        restart_with(&scm, std::time::Duration::from_secs(5), std::time::Duration::from_millis(1)).unwrap();
        assert_eq!(scm.state(), STATE_RUNNING);
        let calls = scm.calls.borrow().clone();
        assert_eq!(calls.first().map(String::as_str), Some("query"));
        assert_eq!(calls.iter().filter(|call| *call == "stop").count(), 1);
        assert_eq!(calls.last().map(String::as_str), Some("start"));

        // A stopped service is just started.
        let stopped = FakeScm::installed(STATE_STOPPED, StartType::Manual);
        restart_with(&stopped, std::time::Duration::from_secs(1), std::time::Duration::from_millis(1)).unwrap();
        assert!(!stopped.calls.borrow().contains(&"stop".to_string()));

        // A disabled service cannot be started.
        let disabled = FakeScm::installed(STATE_STOPPED, StartType::Disabled);
        assert_eq!(control_with(&disabled, ServiceAction::Start), Err(crate::driver_errors::ERROR_SERVICE_DISABLED));
        // A missing one says so.
        assert_eq!(control_with(&FakeScm::missing(), ServiceAction::Restart), Err(crate::driver_errors::ERROR_SERVICE_DOES_NOT_EXIST));
    }

    #[test]
    fn a_restart_that_does_not_stop_in_time_times_out() {
        let scm = FakeScm::installed(STATE_RUNNING, StartType::Manual);
        *scm.stop_takes.borrow_mut() = 1_000_000;
        let result = restart_with(&scm, std::time::Duration::from_millis(30), std::time::Duration::from_millis(5));
        assert_eq!(result, Err(crate::driver_errors::ERROR_SERVICE_REQUEST_TIMEOUT));
        assert!(!scm.calls.borrow().contains(&"start".to_string()));
    }

    #[test]
    fn a_refused_control_passes_the_windows_error_on() {
        let scm = FakeScm::installed(STATE_RUNNING, StartType::Manual);
        *scm.fail.borrow_mut() = Some(crate::driver_errors::ERROR_ACCESS_DENIED);
        assert_eq!(control_with(&scm, ServiceAction::Stop), Err(5));
        assert_eq!(scm.state(), STATE_RUNNING);
        *scm.fail.borrow_mut() = Some(crate::driver_errors::ERROR_SERVICE_MARKED_FOR_DELETE);
        assert_eq!(set_start_type_with(&scm, StartType::Automatic), Err(1072));
    }

    #[test]
    fn the_start_type_and_recovery_are_set_through_the_scm() {
        let scm = FakeScm::installed(STATE_STOPPED, StartType::Manual);
        for start in StartType::ALL {
            set_start_type_with(&scm, start).unwrap();
            assert_eq!(details_with(&scm).start_type, Some(start));
        }
        let recovery = Recovery { restart_on_failure: true, retries: 2, delay_seconds: 30 };
        set_recovery_with(&scm, recovery).unwrap();
        assert_eq!(scm.raw.borrow().as_ref().unwrap().actions, Some(vec![(1, 30_000), (1, 30_000)]));
        assert_eq!(details_with(&scm).recovery, Some(recovery));
        set_recovery_with(&scm, Recovery { restart_on_failure: false, retries: 0, delay_seconds: 60 }).unwrap();
        assert_eq!(details_with(&scm).recovery.unwrap().restart_on_failure, false);
        // Values out of range are refused before Windows is asked.
        let before = scm.calls.borrow().len();
        for bad in [
            Recovery { restart_on_failure: true, retries: 4, delay_seconds: 30 },
            Recovery { restart_on_failure: true, retries: 1, delay_seconds: 0 },
            Recovery { restart_on_failure: true, retries: 1, delay_seconds: 3601 },
            Recovery { restart_on_failure: true, retries: 0, delay_seconds: 30 },
        ] {
            assert_eq!(set_recovery_with(&scm, bad), Err(87), "{bad:?}");
        }
        assert_eq!(scm.calls.borrow().len(), before);
        // Setting anything on a missing service says it is missing.
        assert_eq!(set_start_type_with(&FakeScm::missing(), StartType::Automatic), Err(1060));
    }

    #[test]
    fn failure_actions_read_back_as_recovery() {
        assert_eq!(Recovery::from_actions(&[]), Recovery { restart_on_failure: false, retries: 0, delay_seconds: 60 });
        assert_eq!(Recovery::from_actions(&[(1, 5000), (1, 5000), (0, 0)]), Recovery { restart_on_failure: true, retries: 2, delay_seconds: 5 });
        // A "run a program" or "restart the PC" action is not a restart of the service.
        assert_eq!(Recovery::from_actions(&[(2, 1000), (3, 1000)]).restart_on_failure, false);
    }

    #[test]
    fn signed_in_users_are_allowed_to_start_and_stop_once() {
        let default = "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCSWLOCRRC;;;IU)(A;;CCLCSWLOCRRC;;;SU)S:(AU;FA;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;WD)";
        let granted = grant_interactive_control(default);
        assert!(granted.contains("(A;;CCLCRPWPLORC;;;IU)S:(AU;"), "{granted}");
        assert!(granted.starts_with("D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)"));
        assert_eq!(grant_interactive_control(&granted), granted, "added only once");
        assert_eq!(grant_interactive_control("D:(A;;GA;;;BA)"), "D:(A;;GA;;;BA)(A;;CCLCRPWPLORC;;;IU)");
        assert_eq!(grant_interactive_control(""), "D:(A;;CCLCRPWPLORC;;;IU)");
    }

    #[test]
    fn the_report_names_the_state_and_start_type() {
        let text = service_report(&details_with(&FakeScm::installed(STATE_RUNNING, StartType::AutomaticDelayed)));
        assert!(text.contains("State: Running") && text.contains("Automatic (delayed start)"), "{text}");
    }

    /// The real service, read only: never started, stopped or changed here.
    #[test]
    fn the_real_service_details_can_be_read() {
        let details = service_details();
        assert!(!details.state_text.is_empty());
    }

    /// The real query on this PC: read-only, and must give one of the known states.
    #[test]
    fn the_real_query_answers_without_changing_anything() {
        let state = current();
        assert!(!state.headline.is_empty());
        assert!(["missing", "stopped", "changing", "running", "disabled", "unknown"].contains(&state.service));
    }
}
