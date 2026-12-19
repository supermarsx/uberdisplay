//! Timing for the video path: waits that are exact to a fraction of a millisecond.
//!
//! A 240 fps stream has 4.17 ms per frame and a 480 fps stream 2.08 ms, so nothing here may
//! depend on the system timer tick (15.6 ms by default, 1 ms at best). Waits use Windows
//! high-resolution waitable timers, and `TimerResolution` asks for the 1 ms tick while a
//! stream or an encoder is alive, because driver code inside the process (hardware encoders
//! wait for the GPU with ordinary sleeps) is quantised to that tick: without it an encode
//! that takes 4 ms is reported, and paced, as 16 or 31 ms.

use std::time::{Duration, Instant};

/// How close to a deadline the timer is trusted; the rest is spent yielding.
const SPIN_MARGIN: Duration = Duration::from_micros(150);

#[cfg(windows)]
mod sys {
    pub type Handle = isize;
    pub const INFINITE: u32 = 0xFFFF_FFFF;
    pub const CREATE_WAITABLE_TIMER_HIGH_RESOLUTION: u32 = 0x2;
    pub const TIMER_ALL_ACCESS: u32 = 0x1F_0003;
    pub const WAIT_OBJECT_0: u32 = 0;

    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateEventW(attributes: *const u8, manual_reset: i32, initial: i32, name: *const u16) -> Handle;
        pub fn SetEvent(event: Handle) -> i32;
        pub fn CloseHandle(handle: Handle) -> i32;
        pub fn CreateWaitableTimerExW(attributes: *const u8, name: *const u16, flags: u32, access: u32) -> Handle;
        pub fn SetWaitableTimer(timer: Handle, due: *const i64, period: i32, routine: *const u8, arg: *const u8, resume: i32) -> i32;
        pub fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        pub fn WaitForMultipleObjects(count: u32, handles: *const Handle, wait_all: i32, milliseconds: u32) -> u32;
        pub fn GetCurrentThread() -> Handle;
        pub fn SetThreadPriority(thread: Handle, priority: i32) -> i32;
    }

    #[link(name = "winmm")]
    extern "system" {
        pub fn timeBeginPeriod(period: u32) -> u32;
        pub fn timeEndPeriod(period: u32) -> u32;
    }

    #[link(name = "ntdll")]
    extern "system" {
        /// Requests a timer tick of `resolution` (100 ns units) for this process, or
        /// withdraws the request.
        pub fn NtSetTimerResolution(resolution: u32, set: u8, current: *mut u32) -> i32;
    }

    /// A waitable timer, high-resolution where the system has them (Windows 10 1803 on).
    pub fn new_timer() -> Handle {
        unsafe {
            let timer = CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            );
            if timer != 0 {
                timer
            } else {
                CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), 0, TIMER_ALL_ACCESS)
            }
        }
    }

    /// Arms `timer` to fire after `wait`.
    pub fn arm(timer: Handle, wait: std::time::Duration) -> bool {
        // Negative: relative, in 100 ns units.
        let due = -((wait.as_nanos() / 100).max(1) as i64);
        unsafe { SetWaitableTimer(timer, &due, 0, std::ptr::null(), std::ptr::null(), 0) != 0 }
    }
}

#[cfg(windows)]
static FINE_TICK_USERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Keeps the system timer at its finest tick (0.5 ms, else 1 ms) for this process while any guard is alive.
pub struct TimerResolution(());

impl TimerResolution {
    pub fn acquire() -> Self {
        #[cfg(windows)]
        unsafe {
            // Requests are counted by the system; each is paired with one `timeEndPeriod`.
            sys::timeBeginPeriod(1);
            // Half a millisecond where the system has it: the waits inside hardware
            // encoders are a few ticks long, and at 240 fps a frame is four milliseconds.
            if FINE_TICK_USERS.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                let mut current = 0u32;
                sys::NtSetTimerResolution(5_000, 1, &mut current);
            }
        }
        Self(())
    }
}

impl Drop for TimerResolution {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if FINE_TICK_USERS.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1 {
                let mut current = 0u32;
                sys::NtSetTimerResolution(5_000, 0, &mut current);
            }
            sys::timeEndPeriod(1);
        }
    }
}

/// Lets the calling thread run before ordinary work. For the threads a stream's frames pass
/// through (capture, scale and encode, encoder events): they sleep most of the time, and a
/// frame that waits for a time slice behind other programs is a late frame. (On the
/// development machine this made no measurable difference under full CPU load: there the
/// hardware encoder itself slows down. It costs nothing and is kept for machines where the
/// threads are what waits.)
pub fn raise_thread_priority() {
    #[cfg(windows)]
    unsafe {
        if priority_enabled() {
            const THREAD_PRIORITY_HIGHEST: i32 = 2;
            sys::SetThreadPriority(sys::GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        }
    }
}

/// `UBERDISPLAY_STREAM_PRIORITY=off` leaves thread priorities alone.
#[cfg(windows)]
fn priority_enabled() -> bool {
    !matches!(
        std::env::var("UBERDISPLAY_STREAM_PRIORITY").as_deref(),
        Ok("off") | Ok("0") | Ok("normal")
    )
}

#[cfg(windows)]
struct ThreadTimer(sys::Handle);

#[cfg(windows)]
impl Drop for ThreadTimer {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe { sys::CloseHandle(self.0) };
        }
    }
}

/// Sleeps until `deadline`, to within a few tens of microseconds.
pub fn sleep_until(deadline: Instant) {
    #[cfg(windows)]
    {
        thread_local! {
            static TIMER: ThreadTimer = ThreadTimer(sys::new_timer());
        }
        let now = Instant::now();
        if now >= deadline {
            return;
        }
        let left = deadline - now;
        if left > SPIN_MARGIN * 2 {
            let waited = TIMER.with(|timer| {
                timer.0 != 0
                    && sys::arm(timer.0, left - SPIN_MARGIN)
                    && unsafe { sys::WaitForSingleObject(timer.0, sys::INFINITE) } == sys::WAIT_OBJECT_0
            });
            if !waited {
                std::thread::sleep(left - SPIN_MARGIN);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let now = Instant::now();
        if now >= deadline {
            return;
        }
        let left = deadline - now;
        if left > SPIN_MARGIN * 2 {
            std::thread::sleep(left - SPIN_MARGIN);
        }
    }
    while Instant::now() < deadline {
        std::thread::yield_now();
    }
}

/// A wake-up flag for one waiting thread: `set` from anywhere, `wait_until` on the waiter.
/// A `set` that comes before the wait is not lost, and several are one.
pub struct Signal {
    #[cfg(windows)]
    event: sys::Handle,
    #[cfg(windows)]
    timer: sys::Handle,
    #[cfg(not(windows))]
    state: (std::sync::Mutex<bool>, std::sync::Condvar),
}

// SAFETY: the handles are kernel objects usable from any thread; `wait_until` is documented
// as single-waiter because it arms the one timer.
unsafe impl Send for Signal {}
unsafe impl Sync for Signal {}

impl Default for Signal {
    fn default() -> Self {
        Self::new()
    }
}

impl Signal {
    pub fn new() -> Self {
        #[cfg(windows)]
        {
            Self {
                event: unsafe { sys::CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) },
                timer: sys::new_timer(),
            }
        }
        #[cfg(not(windows))]
        {
            Self { state: (std::sync::Mutex::new(false), std::sync::Condvar::new()) }
        }
    }

    pub fn set(&self) {
        #[cfg(windows)]
        unsafe {
            sys::SetEvent(self.event);
        }
        #[cfg(not(windows))]
        {
            if let Ok(mut flag) = self.state.0.lock() {
                *flag = true;
            }
            self.state.1.notify_all();
        }
    }

    /// Waits until the signal is set or `deadline` passes. True when it was set (which
    /// clears it). The deadline is met to a fraction of a millisecond. Only one thread may
    /// wait on a signal.
    pub fn wait_until(&self, deadline: Instant) -> bool {
        #[cfg(windows)]
        {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || self.event == 0 {
                return self.event != 0
                    && unsafe { sys::WaitForSingleObject(self.event, 0) } == sys::WAIT_OBJECT_0;
            }
            if self.timer == 0 || !sys::arm(self.timer, left) {
                let ms = left.as_millis().min(u32::MAX as u128 - 1) as u32;
                return unsafe { sys::WaitForSingleObject(self.event, ms.max(1)) } == sys::WAIT_OBJECT_0;
            }
            let handles = [self.event, self.timer];
            let woke = unsafe { sys::WaitForMultipleObjects(2, handles.as_ptr(), 0, sys::INFINITE) };
            woke == sys::WAIT_OBJECT_0
        }
        #[cfg(not(windows))]
        {
            let Ok(mut flag) = self.state.0.lock() else { return false };
            loop {
                if *flag {
                    *flag = false;
                    return true;
                }
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return false;
                }
                flag = match self.state.1.wait_timeout(flag, left) {
                    Ok((flag, _)) => flag,
                    Err(_) => return false,
                };
            }
        }
    }
}

impl Drop for Signal {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            if self.event != 0 {
                sys::CloseHandle(self.event);
            }
            if self.timer != 0 {
                sys::CloseHandle(self.timer);
            }
        }
    }
}

/// Counts of what the process holds, for leak checks: `(threads, handles)`.
pub fn process_counts() -> (u32, u32) {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct ThreadEntry {
            size: u32,
            usage: u32,
            thread_id: u32,
            owner_process_id: u32,
            base_priority: i32,
            delta_priority: i32,
            flags: u32,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn GetCurrentProcessId() -> u32;
            fn GetProcessHandleCount(process: isize, count: *mut u32) -> i32;
            fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> isize;
            fn Thread32First(snapshot: isize, entry: *mut ThreadEntry) -> i32;
            fn Thread32Next(snapshot: isize, entry: *mut ThreadEntry) -> i32;
        }
        const SNAPSHOT_THREADS: u32 = 0x4;
        let mut handles = 0u32;
        let mut threads = 0u32;
        unsafe {
            GetProcessHandleCount(GetCurrentProcess(), &mut handles);
            let snapshot = CreateToolhelp32Snapshot(SNAPSHOT_THREADS, 0);
            if snapshot != -1 && snapshot != 0 {
                let process_id = GetCurrentProcessId();
                let mut entry = ThreadEntry {
                    size: std::mem::size_of::<ThreadEntry>() as u32,
                    usage: 0,
                    thread_id: 0,
                    owner_process_id: 0,
                    base_priority: 0,
                    delta_priority: 0,
                    flags: 0,
                };
                let mut more = Thread32First(snapshot, &mut entry);
                while more != 0 {
                    if entry.owner_process_id == process_id {
                        threads += 1;
                    }
                    more = Thread32Next(snapshot, &mut entry);
                }
                sys::CloseHandle(snapshot);
            }
        }
        (threads, handles)
    }
    #[cfg(not(windows))]
    {
        (0, 0)
    }
}

/// CPU time this process has used so far (kernel + user).
pub fn process_cpu_time() -> Duration {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentProcess() -> isize;
            fn GetProcessTimes(process: isize, created: *mut u64, exited: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        }
        let (mut created, mut exited, mut kernel, mut user) = (0u64, 0u64, 0u64, 0u64);
        unsafe {
            GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user);
        }
        Duration::from_nanos((kernel + user) * 100)
    }
    #[cfg(not(windows))]
    {
        Duration::ZERO
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // How exact the sleeps are is checked in `tests/stream_resources.rs`, where no other
    // test loads the machine at the same time.
    #[test]
    fn sleeps_never_end_early() {
        let _resolution = TimerResolution::acquire();
        for micros in [6_944u64, 2_083] {
            let period = Duration::from_micros(micros);
            for _ in 0..10 {
                let started = Instant::now();
                sleep_until(started + period);
                assert!(started.elapsed() >= period);
            }
        }
    }

    #[test]
    fn signal_wakes_the_waiter_and_keeps_its_deadline() {
        let signal = std::sync::Arc::new(Signal::new());
        // A set before the wait is kept.
        signal.set();
        assert!(signal.wait_until(Instant::now() + Duration::from_millis(50)));
        // Nothing set: the wait ends at the deadline, not a timer tick later.
        let mut late = 0;
        for _ in 0..20 {
            let started = Instant::now();
            assert!(!signal.wait_until(started + Duration::from_micros(2_083)));
            let elapsed = started.elapsed();
            assert!(elapsed >= Duration::from_micros(1_900), "{elapsed:?}");
            if elapsed > Duration::from_micros(3_100) {
                late += 1;
            }
        }
        assert!(late <= 5, "{late} of 20 waits overran a 480 fps frame period");
        // A set from another thread ends the wait early.
        let setter = signal.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(5));
            setter.set();
        });
        let started = Instant::now();
        assert!(signal.wait_until(started + Duration::from_secs(2)));
        assert!(started.elapsed() < Duration::from_secs(1));
        thread.join().unwrap();
    }

    #[test]
    fn process_counts_see_this_process() {
        let (threads, handles) = process_counts();
        if cfg!(windows) {
            assert!(threads >= 1 && handles >= 1, "{threads} threads, {handles} handles");
        }
        let before = process_cpu_time();
        let mut sum = 0u64;
        for value in 0..3_000_000u64 {
            sum = sum.wrapping_add(value * value);
        }
        assert!(sum != 1 && process_cpu_time() >= before);
    }
}
