//! What went wrong, in plain words, when a display, virtual display, driver or service
//! operation fails.
//!
//! Windows reports such failures as a number (`0x80070002`, exit code 5). `explain` turns the
//! number and the thing that was being reached into a `CommandError`: a stable code, what
//! could not be done, why, and what to do. The number and Windows' own text for it stay in
//! `detail` for a report and are never the headline.

use crate::errors::CommandError;

/// What was being reached when the failure happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// The virtual display driver's own pipe (creating and removing displays, its options).
    DriverPipe,
    /// The pipe of the UberDisplay driver service (install, enable, disable the driver).
    ServicePipe,
    /// The Windows service control manager (create, start, stop the service).
    ServiceControl,
    /// Installing or removing the driver package itself.
    DriverSetup,
}

pub mod codes {
    pub const DRIVER_NOT_RUNNING: &str = "driver.notRunning";
    pub const SERVICE_NOT_RUNNING: &str = "driver.serviceNotRunning";
    pub const SERVICE_MISSING: &str = "driver.serviceMissing";
    pub const SERVICE_STOPPED: &str = "driver.serviceStopped";
    pub const SERVICE_EXISTS: &str = "driver.serviceExists";
    pub const SERVICE_FILE_MISSING: &str = "driver.serviceFileMissing";
    pub const NEEDS_ADMIN: &str = "elevation.required";
    pub const ELEVATION_CANCELLED: &str = "elevation.cancelled";
    pub const ELEVATION_UNAVAILABLE: &str = "elevation.unavailable";
    pub const BUSY: &str = "driver.busy";
    pub const NOT_RESPONDING: &str = "driver.notResponding";
    pub const VERSION_MISMATCH: &str = "driver.versionMismatch";
    pub const DISABLED: &str = "driver.disabled";
    pub const DEPENDENCY_FAILED: &str = "driver.dependencyFailed";
    pub const LIMIT_REACHED: &str = "driver.limitReached";
    pub const MODE_UNSUPPORTED: &str = "driver.modeUnsupported";
    pub const DISPLAY_IN_USE: &str = "display.inUse";
    pub const DISPLAY_VANISHED: &str = "display.vanished";
    pub const OS_UNSUPPORTED: &str = "driver.osUnsupported";
    pub const FAILED: &str = "driver.failed";
}

pub const ERROR_FILE_NOT_FOUND: u32 = 2;
pub const ERROR_ACCESS_DENIED: u32 = 5;
pub const ERROR_BROKEN_PIPE: u32 = 109;
pub const ERROR_SEM_TIMEOUT: u32 = 121;
pub const ERROR_PIPE_BUSY: u32 = 231;
pub const ERROR_NO_DATA: u32 = 232;
pub const ERROR_PIPE_NOT_CONNECTED: u32 = 233;
pub const ERROR_ELEVATION_REQUIRED: u32 = 740;
pub const ERROR_SERVICE_REQUEST_TIMEOUT: u32 = 1053;
pub const ERROR_SERVICE_ALREADY_RUNNING: u32 = 1056;
pub const ERROR_SERVICE_DISABLED: u32 = 1058;
pub const ERROR_SERVICE_DOES_NOT_EXIST: u32 = 1060;
pub const ERROR_SERVICE_CANNOT_ACCEPT_CTRL: u32 = 1061;
pub const ERROR_SERVICE_NOT_ACTIVE: u32 = 1062;
pub const ERROR_SERVICE_DEPENDENCY_FAIL: u32 = 1068;
pub const ERROR_SERVICE_MARKED_FOR_DELETE: u32 = 1072;
pub const ERROR_SERVICE_EXISTS: u32 = 1073;
pub const ERROR_OLD_WIN_VERSION: u32 = 1150;
pub const ERROR_CANCELLED: u32 = 1223;
pub const ERROR_TIMEOUT: u32 = 1460;
pub const ERROR_INSTALL_FAILURE: u32 = 1603;

/// What still works when the virtual display driver cannot be used.
pub const WORKS_WITHOUT: &str = "Streaming a real display or the test pattern works without it.";

/// The Windows error number in a failure text: `0x80070002`, `exit code: 5`, `os error 5`.
/// An HRESULT that wraps a Windows error (`0x8007....`) gives that error's number.
pub fn code_in(text: &str) -> Option<u32> {
    let lower = text.to_ascii_lowercase();
    if let Some(at) = lower.find("0x") {
        let digits: String = lower[at + 2..].chars().take_while(|ch| ch.is_ascii_hexdigit()).collect();
        if let Ok(value) = u32::from_str_radix(&digits, 16) {
            return Some(if value & 0xFFFF_0000 == 0x8007_0000 { value & 0xFFFF } else { value });
        }
    }
    for marker in ["exit code: ", "os error ", "error code ", "win32 error "] {
        if let Some(at) = lower.find(marker) {
            let digits: String = lower[at + marker.len()..].chars().take_while(|ch| ch.is_ascii_digit()).collect();
            if let Ok(value) = digits.parse::<u32>() {
                return Some(value);
            }
        }
    }
    None
}

/// Windows' own text for an error number, when it has one.
pub fn os_message(code: u32) -> Option<String> {
    #[cfg(windows)]
    {
        let hresult = if code & 0x8000_0000 != 0 { code } else { 0x8007_0000 | (code & 0xFFFF) };
        let text = windows::core::HRESULT(hresult as i32).message().to_string();
        let text = text.trim();
        if !text.is_empty() {
            return Some(text.to_string());
        }
    }
    let _ = code;
    None
}

fn detail(code: u32, original: Option<&str>) -> String {
    let number = if code & 0x8000_0000 != 0 {
        format!("0x{code:08X}")
    } else {
        format!("Windows error {code} (0x{:08X})", 0x8007_0000u32 | (code & 0xFFFF))
    };
    let mut text = match os_message(code) {
        Some(message) => format!("{number}: {message}"),
        None => number,
    };
    if let Some(original) = original.map(str::trim).filter(|original| !original.is_empty()) {
        text.push_str(&format!(" [{original}]"));
    }
    text
}

fn subject(target: Target) -> &'static str {
    match target {
        Target::DriverPipe => "The virtual display driver",
        Target::ServicePipe | Target::ServiceControl => "The UberDisplay driver service",
        Target::DriverSetup => "The virtual display driver package",
    }
}

/// The explained error for a Windows error `code` met while reaching `target`.
/// `consequence` finishes the sentence: "so a virtual display cannot be created".
pub fn explain(target: Target, code: u32, consequence: &str) -> CommandError {
    let code = if code & 0xFFFF_0000 == 0x8007_0000 { code & 0xFFFF } else { code };
    let so = if consequence.trim().is_empty() { String::new() } else { format!(", {}", consequence.trim()) };
    let who = subject(target);
    let (kind, message, hint): (&'static str, String, String) = match (code, target) {
        (ERROR_FILE_NOT_FOUND, Target::DriverPipe) => (
            codes::DRIVER_NOT_RUNNING,
            format!("The virtual display driver is not installed or not running on this PC{so}."),
            format!("Open the Driver view to install or turn on the driver. {WORKS_WITHOUT}"),
        ),
        (ERROR_FILE_NOT_FOUND, Target::ServicePipe) => (
            codes::SERVICE_NOT_RUNNING,
            format!("The UberDisplay driver service is not installed or not running{so}."),
            format!(
                "The service is the helper that installs, turns on and turns off the virtual display driver. Install and start it on the Driver view (Windows asks for administrator permission). {WORKS_WITHOUT}"
            ),
        ),
        (ERROR_FILE_NOT_FOUND, Target::ServiceControl) => (
            codes::SERVICE_FILE_MISSING,
            format!("The driver service program (vdd_service.exe) was not found next to the app{so}."),
            "Install the app again, or build the service program, then try again.".to_string(),
        ),
        (ERROR_FILE_NOT_FOUND, Target::DriverSetup) => (
            codes::FAILED,
            format!("The driver package files were not found{so}."),
            "Install the app again so the driver files are next to it, then try again.".to_string(),
        ),
        (ERROR_ACCESS_DENIED | ERROR_ELEVATION_REQUIRED, Target::DriverPipe) => (
            codes::NEEDS_ADMIN,
            format!("Windows refused access to the virtual display driver{so}."),
            "The driver's pipe only accepts programs with the rights it was set up with, or another program holds it. Close other virtual display tools, or run this with administrator permission.".to_string(),
        ),
        (ERROR_ACCESS_DENIED | ERROR_ELEVATION_REQUIRED, _) => (
            codes::NEEDS_ADMIN,
            format!("This needs administrator permission, which the app does not have now{so}."),
            "Run this with administrator permission: Windows asks before anything is changed. Nothing was changed.".to_string(),
        ),
        (ERROR_PIPE_BUSY, _) => (
            codes::BUSY,
            format!("{who} is busy with another request{so}."),
            "Try again in a moment.".to_string(),
        ),
        (ERROR_BROKEN_PIPE | ERROR_NO_DATA | ERROR_PIPE_NOT_CONNECTED | ERROR_SEM_TIMEOUT | ERROR_TIMEOUT | ERROR_SERVICE_REQUEST_TIMEOUT, _) => (
            codes::NOT_RESPONDING,
            format!("{who} stopped responding{so}."),
            "It may have stopped or be restarting. Check its state on the Driver view, then try again.".to_string(),
        ),
        (ERROR_SERVICE_DOES_NOT_EXIST, _) => (
            codes::SERVICE_MISSING,
            format!("The UberDisplay driver service is not installed{so}."),
            format!("Install the service on the Driver view (Windows asks for administrator permission). {WORKS_WITHOUT}"),
        ),
        (ERROR_SERVICE_NOT_ACTIVE, _) => (
            codes::SERVICE_STOPPED,
            format!("The UberDisplay driver service is installed but not running{so}."),
            "Start the service on the Driver view (Windows asks for administrator permission).".to_string(),
        ),
        (ERROR_SERVICE_CANNOT_ACCEPT_CTRL, _) => (
            codes::BUSY,
            format!("The UberDisplay driver service is starting or stopping and cannot take another request now{so}."),
            "Wait a moment until its state settles on the Driver view, then try again.".to_string(),
        ),
        (ERROR_SERVICE_DEPENDENCY_FAIL, _) => (
            codes::DEPENDENCY_FAILED,
            format!("A Windows service the UberDisplay driver service needs could not be started{so}."),
            "Check Windows Services for a stopped or disabled service it depends on, or restart the PC, then try again.".to_string(),
        ),
        (ERROR_SERVICE_DISABLED, _) => (
            codes::DISABLED,
            format!("The UberDisplay driver service is turned off in Windows{so}."),
            "Set its start type back to automatic in Windows Services, then start it.".to_string(),
        ),
        (ERROR_SERVICE_EXISTS | ERROR_SERVICE_ALREADY_RUNNING, _) => (
            codes::SERVICE_EXISTS,
            if code == ERROR_SERVICE_EXISTS {
                "The UberDisplay driver service is already installed.".to_string()
            } else {
                "The UberDisplay driver service is already running.".to_string()
            },
            "Nothing needed to be changed.".to_string(),
        ),
        (ERROR_SERVICE_MARKED_FOR_DELETE, _) => (
            codes::BUSY,
            format!("The UberDisplay driver service is being removed by Windows{so}."),
            "Close Windows Services and other tools that show the service, wait a moment, then try again. A restart of the PC finishes the removal.".to_string(),
        ),
        (ERROR_CANCELLED, _) => (
            codes::ELEVATION_CANCELLED,
            "Administrator permission was not given, so nothing was changed.".to_string(),
            "Try again and choose Yes when Windows asks.".to_string(),
        ),
        (ERROR_OLD_WIN_VERSION, _) => (
            codes::OS_UNSUPPORTED,
            format!("This version of Windows is too old for the virtual display driver{so}."),
            format!("The driver needs Windows 10 version 1903 or later. {WORKS_WITHOUT}"),
        ),
        (ERROR_INSTALL_FAILURE, _) => (
            codes::FAILED,
            format!("Windows could not finish the change to the driver{so}."),
            "Check the driver state on the Driver view. A restart of the PC may be needed before trying again.".to_string(),
        ),
        _ => (
            codes::FAILED,
            format!("{who} could not be reached{so}."),
            format!("Check its state on the Driver view, then try again. {WORKS_WITHOUT}"),
        ),
    };
    CommandError::new(kind, message).with_hint(hint).with_detail(detail(code, None))
}

/// `explain` for a failure reported as text. A text without a Windows error number keeps its
/// own wording and is filed as a driver failure with the consequence in front.
pub fn explain_text(target: Target, text: &str, consequence: &str) -> CommandError {
    match code_in(text) {
        Some(code) => {
            let mut error = explain(target, code, consequence);
            error.detail = Some(detail(code, Some(text)));
            error
        }
        None => {
            let lower = text.to_ascii_lowercase();
            if lower.contains("not found next to") {
                let mut error = explain(Target::ServiceControl, ERROR_FILE_NOT_FOUND, consequence);
                error.detail = Some(text.trim().to_string());
                return error;
            }
            CommandError::new(codes::FAILED, format!("{} reported a failure: {}", subject(target), text.trim()))
                .with_hint("Check its state on the Driver view, then try again.")
                .with_detail(text.trim().to_string())
        }
    }
}

/// The driver answered, but speaks another version of its protocol than this app.
pub fn version_mismatch(found: &str, wanted: &str) -> CommandError {
    CommandError::new(codes::VERSION_MISMATCH, format!("The installed virtual display driver (version {found}) does not match this app, which needs version {wanted}."))
        .with_hint("Remove the driver on the Driver view and install the one that came with this app.")
}

/// The driver is installed but turned off in Windows.
pub fn driver_disabled(consequence: &str) -> CommandError {
    CommandError::new(codes::DISABLED, format!("The virtual display driver is installed but turned off, {}.", consequence.trim()))
        .with_hint(format!("Turn the driver on from the Driver view. {WORKS_WITHOUT}"))
}

/// Every display the driver can make is in use.
pub fn limit_reached(limit: u32) -> CommandError {
    CommandError::new(codes::LIMIT_REACHED, format!("The virtual display driver already has {limit} displays, which is the most it makes."))
        .with_hint("Remove a virtual display that is not used, then create the new one.")
}

/// The driver has no such mode.
pub fn mode_unsupported(mode: &str) -> CommandError {
    CommandError::new(codes::MODE_UNSUPPORTED, format!("The virtual display driver does not offer the mode {mode}."))
        .with_hint("Choose a mode from the list the display reports, or add the mode to the driver's options and reload it.")
}

/// A stream is showing the display that was to be removed or changed.
pub fn display_in_use(display: &str, by: &str) -> CommandError {
    CommandError::new(codes::DISPLAY_IN_USE, format!("{display} is being streamed to {by}, so it was not changed."))
        .with_hint("Stop that stream, or choose another display for that device, then try again.")
}

/// The display went away between listing it and acting on it.
pub fn display_vanished(display: &str) -> CommandError {
    CommandError::new(codes::DISPLAY_VANISHED, format!("{display} is not attached any more, so nothing was changed."))
        .with_hint("It may have been unplugged or removed. The list is read again; choose a display from it.")
}

/// Windows is older than the driver supports.
pub fn unsupported_os(build: u32) -> CommandError {
    CommandError::new(codes::OS_UNSUPPORTED, format!("This version of Windows (build {build}) is too old for the virtual display driver."))
        .with_hint(format!("The driver needs Windows 10 version 1903 (build 18362) or later. {WORKS_WITHOUT}"))
}

/// Every Windows error number with an explanation of its own, as (number, name), for the
/// tests and the report.
pub const EXPLAINED: &[(u32, &str)] = &[
    (ERROR_FILE_NOT_FOUND, "ERROR_FILE_NOT_FOUND"),
    (ERROR_ACCESS_DENIED, "ERROR_ACCESS_DENIED"),
    (ERROR_BROKEN_PIPE, "ERROR_BROKEN_PIPE"),
    (ERROR_SEM_TIMEOUT, "ERROR_SEM_TIMEOUT"),
    (ERROR_PIPE_BUSY, "ERROR_PIPE_BUSY"),
    (ERROR_NO_DATA, "ERROR_NO_DATA"),
    (ERROR_PIPE_NOT_CONNECTED, "ERROR_PIPE_NOT_CONNECTED"),
    (ERROR_ELEVATION_REQUIRED, "ERROR_ELEVATION_REQUIRED"),
    (ERROR_SERVICE_REQUEST_TIMEOUT, "ERROR_SERVICE_REQUEST_TIMEOUT"),
    (ERROR_SERVICE_ALREADY_RUNNING, "ERROR_SERVICE_ALREADY_RUNNING"),
    (ERROR_SERVICE_DISABLED, "ERROR_SERVICE_DISABLED"),
    (ERROR_SERVICE_DOES_NOT_EXIST, "ERROR_SERVICE_DOES_NOT_EXIST"),
    (ERROR_SERVICE_CANNOT_ACCEPT_CTRL, "ERROR_SERVICE_CANNOT_ACCEPT_CTRL"),
    (ERROR_SERVICE_DEPENDENCY_FAIL, "ERROR_SERVICE_DEPENDENCY_FAIL"),
    (ERROR_SERVICE_NOT_ACTIVE, "ERROR_SERVICE_NOT_ACTIVE"),
    (ERROR_SERVICE_MARKED_FOR_DELETE, "ERROR_SERVICE_MARKED_FOR_DELETE"),
    (ERROR_SERVICE_EXISTS, "ERROR_SERVICE_EXISTS"),
    (ERROR_OLD_WIN_VERSION, "ERROR_OLD_WIN_VERSION"),
    (ERROR_CANCELLED, "ERROR_CANCELLED"),
    (ERROR_TIMEOUT, "ERROR_TIMEOUT"),
    (ERROR_INSTALL_FAILURE, "ERROR_INSTALL_FAILURE"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_number_is_read_from_the_usual_failure_texts() {
        assert_eq!(code_in("Driver IPC pipe unavailable: 0x80070002"), Some(2));
        assert_eq!(code_in("VDD service pipe unavailable: 0x80070005"), Some(5));
        assert_eq!(code_in("pipe: 0x800700E7"), Some(231));
        assert_eq!(code_in("sc.exe create failed with exit code: 5"), Some(5));
        assert_eq!(code_in("The system cannot find the file (os error 2)"), Some(2));
        assert_eq!(code_in("failed: 0x80004005"), Some(0x8000_4005));
        assert_eq!(code_in("Service did not return status"), None);
    }

    #[test]
    fn a_missing_driver_pipe_says_the_driver_is_not_installed_or_running() {
        let error = explain_text(Target::DriverPipe, "Driver IPC pipe unavailable: 0x80070002", "so a virtual display cannot be created");
        assert_eq!(error.code, codes::DRIVER_NOT_RUNNING);
        assert_eq!(error.message, "The virtual display driver is not installed or not running on this PC, so a virtual display cannot be created.");
        let hint = error.hint.unwrap();
        assert!(hint.contains("Driver view") && hint.contains("test pattern"), "{hint}");
        let detail = error.detail.unwrap();
        // The number and the original text are kept for a report, not shown as the headline.
        assert!(detail.contains("0x80070002") && detail.contains("Driver IPC pipe unavailable"), "{detail}");
        assert!(!error.message.contains("0x"));
    }

    #[test]
    fn a_missing_service_pipe_is_its_own_explanation() {
        let error = explain_text(Target::ServicePipe, "VDD service pipe unavailable: 0x80070002", "so driver actions cannot be carried out");
        assert_eq!(error.code, codes::SERVICE_NOT_RUNNING);
        assert_eq!(error.message, "The UberDisplay driver service is not installed or not running, so driver actions cannot be carried out.");
        assert!(error.hint.unwrap().contains("administrator permission"));
    }

    #[test]
    fn each_number_has_its_explanation() {
        let expected: &[(u32, Target, &str)] = &[
            (ERROR_FILE_NOT_FOUND, Target::DriverPipe, codes::DRIVER_NOT_RUNNING),
            (ERROR_FILE_NOT_FOUND, Target::ServicePipe, codes::SERVICE_NOT_RUNNING),
            (ERROR_FILE_NOT_FOUND, Target::ServiceControl, codes::SERVICE_FILE_MISSING),
            (ERROR_ACCESS_DENIED, Target::DriverPipe, codes::NEEDS_ADMIN),
            (ERROR_ACCESS_DENIED, Target::ServicePipe, codes::NEEDS_ADMIN),
            (ERROR_ACCESS_DENIED, Target::ServiceControl, codes::NEEDS_ADMIN),
            (ERROR_ELEVATION_REQUIRED, Target::ServiceControl, codes::NEEDS_ADMIN),
            (ERROR_PIPE_BUSY, Target::DriverPipe, codes::BUSY),
            (ERROR_BROKEN_PIPE, Target::DriverPipe, codes::NOT_RESPONDING),
            (ERROR_NO_DATA, Target::DriverPipe, codes::NOT_RESPONDING),
            (ERROR_PIPE_NOT_CONNECTED, Target::ServicePipe, codes::NOT_RESPONDING),
            (ERROR_SEM_TIMEOUT, Target::DriverPipe, codes::NOT_RESPONDING),
            (ERROR_TIMEOUT, Target::ServicePipe, codes::NOT_RESPONDING),
            (ERROR_SERVICE_REQUEST_TIMEOUT, Target::ServiceControl, codes::NOT_RESPONDING),
            (ERROR_SERVICE_DOES_NOT_EXIST, Target::ServiceControl, codes::SERVICE_MISSING),
            (ERROR_SERVICE_CANNOT_ACCEPT_CTRL, Target::ServiceControl, codes::BUSY),
            (ERROR_SERVICE_DEPENDENCY_FAIL, Target::ServiceControl, codes::DEPENDENCY_FAILED),
            (ERROR_SERVICE_NOT_ACTIVE, Target::ServiceControl, codes::SERVICE_STOPPED),
            (ERROR_SERVICE_DISABLED, Target::ServiceControl, codes::DISABLED),
            (ERROR_SERVICE_EXISTS, Target::ServiceControl, codes::SERVICE_EXISTS),
            (ERROR_SERVICE_ALREADY_RUNNING, Target::ServiceControl, codes::SERVICE_EXISTS),
            (ERROR_SERVICE_MARKED_FOR_DELETE, Target::ServiceControl, codes::BUSY),
            (ERROR_CANCELLED, Target::ServiceControl, codes::ELEVATION_CANCELLED),
            (ERROR_OLD_WIN_VERSION, Target::DriverSetup, codes::OS_UNSUPPORTED),
            (ERROR_INSTALL_FAILURE, Target::DriverSetup, codes::FAILED),
            (31, Target::DriverPipe, codes::FAILED),
        ];
        for (number, target, code) in expected {
            let error = explain(*target, *number, "so nothing was changed");
            assert_eq!(error.code, *code, "{number} at {target:?}");
            assert!(!error.message.contains("0x") && !error.message.is_empty());
            assert!(error.hint.as_deref().is_some_and(|hint| !hint.is_empty()), "{number} has no hint");
            assert!(error.detail.as_deref().is_some_and(|detail| detail.contains(&number.to_string()) || detail.contains("0x")));
        }
        // Every number in the published table is covered above.
        for (number, name) in EXPLAINED {
            assert!(expected.iter().any(|(covered, _, _)| covered == number), "{name} is not tested");
        }
    }

    #[test]
    fn an_hresult_and_its_windows_error_explain_the_same() {
        assert_eq!(explain(Target::DriverPipe, 0x8007_0002, "x").code, explain(Target::DriverPipe, 2, "x").code);
        assert_eq!(explain(Target::ServiceControl, 0x8007_0005, "x").code, codes::NEEDS_ADMIN);
    }

    #[test]
    fn the_service_control_failures_read_plainly() {
        let running = explain(Target::ServiceControl, ERROR_SERVICE_ALREADY_RUNNING, "so it was not started");
        assert_eq!(running.message, "The UberDisplay driver service is already running.");
        let deleting = explain(Target::ServiceControl, ERROR_SERVICE_MARKED_FOR_DELETE, "so its startup type was not changed");
        assert!(deleting.message.contains("being removed") && deleting.hint.unwrap().contains("restart of the PC"));
        let disabled = explain(Target::ServiceControl, ERROR_SERVICE_DISABLED, "so it was not started");
        assert!(disabled.message.contains("turned off in Windows"));
        let dependency = explain(Target::ServiceControl, ERROR_SERVICE_DEPENDENCY_FAIL, "so it was not started");
        assert!(dependency.message.contains("needs could not be started"));
        let timeout = explain(Target::ServiceControl, ERROR_SERVICE_REQUEST_TIMEOUT, "so it was not restarted");
        assert!(timeout.message.contains("stopped responding, so it was not restarted"));
        let denied = explain(Target::ServiceControl, ERROR_ACCESS_DENIED, "so its startup type was not changed");
        assert!(denied.message.contains("administrator permission") && denied.hint.unwrap().contains("Nothing was changed"));
    }

    #[test]
    fn a_declined_prompt_is_plain_and_says_nothing_changed() {
        let error = explain(Target::ServiceControl, ERROR_CANCELLED, "so the service was not installed");
        assert_eq!(error.message, "Administrator permission was not given, so nothing was changed.");
    }

    #[test]
    fn the_conditions_without_a_number_have_codes_and_hints() {
        for (error, code) in [
            (version_mismatch("1.0", "1.2"), codes::VERSION_MISMATCH),
            (driver_disabled("so a virtual display cannot be created"), codes::DISABLED),
            (limit_reached(4), codes::LIMIT_REACHED),
            (mode_unsupported("5120 x 1440 at 240 Hz"), codes::MODE_UNSUPPORTED),
            (display_in_use("DISPLAY3", "Desk device"), codes::DISPLAY_IN_USE),
            (display_vanished("DISPLAY3"), codes::DISPLAY_VANISHED),
            (unsupported_os(17763), codes::OS_UNSUPPORTED),
        ] {
            assert_eq!(error.code, code);
            assert!(error.hint.is_some());
        }
    }

    #[test]
    fn a_text_without_a_number_keeps_its_wording() {
        let error = explain_text(Target::ServicePipe, "Service did not return status", "");
        assert_eq!(error.code, codes::FAILED);
        assert!(error.message.contains("Service did not return status"));
        assert_eq!(explain_text(Target::ServiceControl, "vdd_service.exe not found next to host binary.", "").code, codes::SERVICE_FILE_MISSING);
    }
}
