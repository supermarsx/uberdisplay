//! What Windows' own `sc query` prints for the driver service. Read-only.
//!
//! Installing, starting and stopping the service goes through the service control manager
//! with administrator permission (`uberdisplay_pc::elevation`, `driver_state`), so the real
//! Windows error number comes back instead of an exit code of `sc.exe`.

#[cfg(windows)]
pub fn query_service() -> Result<String, String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    // No console window flashes up for the query.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = Command::new("sc.exe")
        .args(["query", uberdisplay_pc::driver_state::SERVICE_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|err| format!("Failed to run sc.exe: {err}"))?;
    if !output.status.success() {
        // `sc` prints the reason on standard output and gives the Windows error as exit code.
        return Err(format!(
            "sc.exe query failed with exit code: {} {}",
            output.status.code().unwrap_or(1),
            String::from_utf8_lossy(&output.stdout).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(not(windows))]
pub fn query_service() -> Result<String, String> {
    Err("Service management is only supported on Windows.".to_string())
}
