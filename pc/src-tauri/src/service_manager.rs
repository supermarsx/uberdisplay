//! The driver service's state as text, for the Driver view's "Show Windows' report". Read-only.
//!
//! Read from the service control manager (`uberdisplay_pc::driver_state`), not from `sc.exe`,
//! so no console program runs and the real Windows error number comes back.

pub fn query_service() -> Result<String, String> {
    let details = uberdisplay_pc::driver_state::service_details();
    match details.query_error {
        Some(code) => Err(format!("The service control manager did not answer: os error {code}")),
        None if details.state == uberdisplay_pc::driver_state::RunState::NotInstalled => {
            // 1060: the service is not installed; explained by the caller.
            Err(format!("The service is not installed: os error {}", uberdisplay_pc::driver_errors::ERROR_SERVICE_DOES_NOT_EXIST))
        }
        None => Ok(uberdisplay_pc::driver_state::service_report(&details)),
    }
}
