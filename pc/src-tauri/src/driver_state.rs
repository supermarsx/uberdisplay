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

/// Creates the service for `binary` (the service program next to the app), set to start with
/// Windows. Needs administrator rights. The error is the Windows error number.
pub fn install_service(binary: &std::path::Path) -> Result<(), u32> {
    platform::install_service(binary)
}

pub fn start_service() -> Result<(), u32> {
    platform::start_service()
}

pub fn stop_service() -> Result<(), u32> {
    platform::stop_service()
}

pub fn remove_service() -> Result<(), u32> {
    platform::remove_service()
}

/// The service program that ships next to the app.
pub fn service_binary() -> Result<std::path::PathBuf, u32> {
    let current = std::env::current_exe().map_err(|_| crate::driver_errors::ERROR_FILE_NOT_FOUND)?;
    let candidate = current.parent().map(|parent| parent.join("vdd_service.exe"));
    candidate.filter(|path| path.is_file()).ok_or(crate::driver_errors::ERROR_FILE_NOT_FOUND)
}

#[cfg(windows)]
mod platform {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{GetLastError, ERROR_FILE_NOT_FOUND};
    use windows::Win32::Security::SC_HANDLE;
    use windows::Win32::System::Pipes::WaitNamedPipeW;
    use windows::Win32::System::Services::{
        CloseServiceHandle, ControlService, CreateServiceW, DeleteService, OpenSCManagerW, OpenServiceW, QueryServiceConfigW,
        QueryServiceStatus, StartServiceW, QUERY_SERVICE_CONFIGW, SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE,
        SERVICE_AUTO_START, SERVICE_CONTROL_STOP, SERVICE_DISABLED, SERVICE_ERROR_NORMAL, SERVICE_QUERY_CONFIG,
        SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS, SERVICE_STOP, SERVICE_STOPPED,
        SERVICE_WIN32_OWN_PROCESS,
    };

    use super::{Probe, ServiceState, SERVICE_DISPLAY_NAME, SERVICE_NAME};

    const DELETE: u32 = 0x0001_0000;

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
        unsafe {
            CreateServiceW(
                manager.0,
                PCWSTR::from_raw(name.as_ptr()),
                PCWSTR::from_raw(display.as_ptr()),
                SERVICE_QUERY_STATUS | SERVICE_START,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                PCWSTR::from_raw(path.as_ptr()),
                PCWSTR::null(),
                None,
                PCWSTR::null(),
                PCWSTR::null(),
                PCWSTR::null(),
            )
        }
        .map(|handle| drop(Handle(handle)))
        .map_err(number)
    }

    pub fn start_service() -> Result<(), u32> {
        let manager = manager(SC_MANAGER_CONNECT)?;
        let handle = service(&manager, SERVICE_START)?;
        unsafe { StartServiceW(handle.0, None) }.map_err(number)
    }

    pub fn stop_service() -> Result<(), u32> {
        let manager = manager(SC_MANAGER_CONNECT)?;
        let handle = service(&manager, SERVICE_STOP)?;
        let mut status = SERVICE_STATUS::default();
        unsafe { ControlService(handle.0, SERVICE_CONTROL_STOP, &mut status) }.map_err(number)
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

    pub fn install_service(_binary: &std::path::Path) -> Result<(), u32> {
        Err(50)
    }
    pub fn start_service() -> Result<(), u32> {
        Err(50)
    }
    pub fn stop_service() -> Result<(), u32> {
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

    /// The real query on this PC: read-only, and must give one of the known states.
    #[test]
    fn the_real_query_answers_without_changing_anything() {
        let state = current();
        assert!(!state.headline.is_empty());
        assert!(["missing", "stopped", "changing", "running", "disabled", "unknown"].contains(&state.service));
    }
}
