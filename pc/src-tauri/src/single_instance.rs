//! One copy of the host per signed-in user.
//!
//! The first copy holds a named mutex for as long as it runs. A second copy that cannot take
//! it brings the first one's window to the front and exits. A copy started with administrator
//! rights by `elevation::restart_elevated` waits a while for the mutex, because the copy that
//! started it is closing. Helper copies (`--elevated-task`) never take it.

use std::time::Duration;

/// The mutex every copy of this user's session asks for.
pub const MUTEX_NAME: &str = r"Local\UberDisplayHost";
/// The titles the host's window has had, newest first.
pub const WINDOW_TITLES: [&str; 2] = ["UberDisplay Host", "UberDisplay"];
/// How long a copy started with administrator rights waits for the old copy to let go.
pub const HANDOFF_WAIT: Duration = Duration::from_secs(15);

/// Held while this copy runs. Dropping it lets another copy start.
pub struct Guard {
    #[cfg(windows)]
    handle: windows::Win32::Foundation::HANDLE,
}

// The handle is only used to release the mutex; it is not touched from two threads at once.
unsafe impl Send for Guard {}

impl Drop for Guard {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::System::Threading::ReleaseMutex(self.handle);
            let _ = windows::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

/// How long `acquire` should wait: a copy that was started with administrator rights by the
/// old copy waits for it to close; any other copy does not wait.
pub fn wait_for(arguments: &[String]) -> Duration {
    if crate::elevation::parse_handoff(arguments).is_some() {
        HANDOFF_WAIT
    } else {
        Duration::ZERO
    }
}

/// Takes this user's host mutex, waiting at most `wait`. `None` when another copy holds it
/// (or holds it with rights this copy cannot open, such as a copy running as administrator).
pub fn acquire(wait: Duration) -> Option<Guard> {
    acquire_named(MUTEX_NAME, wait)
}

/// `acquire` for any mutex name, for the tests.
pub fn acquire_named(name: &str, wait: Duration) -> Option<Guard> {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject};
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // Access denied here means a copy with more rights made it: that copy is running.
        let handle = unsafe { CreateMutexW(None, false, PCWSTR::from_raw(wide.as_ptr())) }.ok()?;
        let millis = wait.as_millis().min(u32::MAX as u128 - 1) as u32;
        let waited = unsafe { WaitForSingleObject(handle, millis) };
        // An abandoned mutex belonged to a copy that ended without letting go: it is ours now.
        if waited == WAIT_OBJECT_0 || waited == WAIT_ABANDONED {
            return Some(Guard { handle });
        }
        unsafe {
            let _ = CloseHandle(handle);
        }
        None
    }
    #[cfg(not(windows))]
    {
        let _ = (name, wait);
        Some(Guard {})
    }
}

/// Brings the window of the copy that is already running to the front, restored if it was
/// minimised. `true` when a window was found.
pub fn focus_existing() -> bool {
    #[cfg(windows)]
    {
        use windows::core::PCWSTR;
        use windows::Win32::UI::WindowsAndMessaging::{
            AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE,
        };
        for title in WINDOW_TITLES {
            let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
            let window = unsafe { FindWindowW(PCWSTR::null(), PCWSTR::from_raw(wide.as_ptr())) };
            if window.0 == 0 {
                continue;
            }
            unsafe {
                let mut pid = 0u32;
                GetWindowThreadProcessId(window, Some(&mut pid));
                if pid != 0 {
                    let _ = AllowSetForegroundWindow(pid);
                }
                if IsIconic(window).as_bool() {
                    let _ = ShowWindow(window, SW_RESTORE);
                }
                let _ = SetForegroundWindow(window);
            }
            return true;
        }
        false
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn only_a_handed_off_copy_waits() {
        assert_eq!(wait_for(&[]), Duration::ZERO);
        assert_eq!(wait_for(&words(&["--started-elevated", "--handoff", "1234"])), HANDOFF_WAIT);
        assert_eq!(wait_for(&words(&["--handoff", "nope"])), Duration::ZERO);
    }

    /// A mutex of its own name, so the running app is never touched.
    #[cfg(windows)]
    #[test]
    fn a_second_copy_cannot_take_the_mutex_until_the_first_lets_go() {
        let name = format!(r"Local\UberDisplayHostTest-{}", std::process::id());
        let (held, release) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
        let first = {
            let name = name.clone();
            let (held, release) = (held.0, release.1);
            std::thread::spawn(move || {
                let guard = acquire_named(&name, Duration::ZERO).expect("the first copy takes it");
                held.send(()).unwrap();
                release.recv().unwrap();
                drop(guard);
            })
        };
        held.1.recv().unwrap();
        assert!(acquire_named(&name, Duration::from_millis(20)).is_none(), "taken while the first holds it");
        release.0.send(()).unwrap();
        first.join().unwrap();
        assert!(acquire_named(&name, Duration::from_secs(2)).is_some(), "free once the first let go");
    }
}
