//! Background threads that must not take the app down or die without a word.
//!
//! `install` sets a panic hook that records every panic (message, place, thread and the
//! app's own call stack) in the diagnostics event log, so it is in the saved report.
//! `spawn` runs a worker under `catch_unwind`: when it panics, the worker is marked failed
//! with the reason, and (when asked) started again a limited number of times.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;

use crate::errors::application_frames;

/// One panic, as recorded.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PanicRecord {
    pub message: String,
    /// `file:line:column`.
    pub location: String,
    pub thread: String,
    pub frames: Vec<String>,
    pub timestamp_ms: u64,
}

impl PanicRecord {
    /// The record as text for the event log and the report.
    pub fn report(&self) -> String {
        let mut text = format!("Panic on thread {} at {}: {}", self.thread, self.location, self.message);
        for frame in &self.frames {
            text.push_str(&format!("\n  at {frame}"));
        }
        text
    }
}

/// A guarded worker as the diagnostics show it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerStatus {
    pub name: String,
    /// `running`, `finished` or `failed`.
    pub state: &'static str,
    /// How many times it was started again after a panic.
    pub restarts: u32,
    /// Why it failed last, when it did.
    pub last_failure: Option<String>,
}

const KEPT_PANICS: usize = 16;

fn panics() -> &'static Mutex<Vec<PanicRecord>> {
    static PANICS: OnceLock<Mutex<Vec<PanicRecord>>> = OnceLock::new();
    PANICS.get_or_init(|| Mutex::new(Vec::new()))
}

fn workers() -> &'static Mutex<Vec<WorkerStatus>> {
    static WORKERS: OnceLock<Mutex<Vec<WorkerStatus>>> = OnceLock::new();
    WORKERS.get_or_init(|| Mutex::new(Vec::new()))
}

fn payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|text| text.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic without a message".to_string())
}

/// Sets the panic hook. Safe to call more than once; the first call wins.
pub fn install() {
    static INSTALLED: OnceLock<()> = OnceLock::new();
    if INSTALLED.set(()).is_err() {
        return;
    }
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let record = PanicRecord {
            message: payload_text(info.payload()),
            location: info.location().map(|place| format!("{}:{}:{}", place.file(), place.line(), place.column())).unwrap_or_else(|| "unknown".to_string()),
            thread: thread.name().map(str::to_string).unwrap_or_else(|| format!("{:?}", thread.id())),
            frames: application_frames(&std::backtrace::Backtrace::force_capture().to_string())
                .into_iter()
                .filter(|frame| !frame.contains("panic_guard::install"))
                .collect(),
            timestamp_ms: crate::device_store::now_ms(),
        };
        // The log must never be the reason a panic turns into an abort.
        let _ = catch_unwind(AssertUnwindSafe(|| {
            crate::event_log::error(None, "host.panic", crate::redact::redact_shapes(&record.report()));
            let mut kept = panics().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            kept.push(record);
            if kept.len() > KEPT_PANICS {
                kept.remove(0);
            }
        }));
        previous(info);
    }));
}

/// The panics recorded since the app started, oldest first.
pub fn recorded() -> Vec<PanicRecord> {
    panics().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

/// Every guarded worker and how it stands.
pub fn worker_statuses() -> Vec<WorkerStatus> {
    workers().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

fn set_status(name: &str, change: impl FnOnce(&mut WorkerStatus)) {
    let mut list = workers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !list.iter().any(|worker| worker.name == name) {
        list.push(WorkerStatus { name: name.to_string(), state: "running", restarts: 0, last_failure: None });
    }
    if let Some(worker) = list.iter_mut().find(|worker| worker.name == name) {
        change(worker);
    }
}

/// Runs `work` and turns a panic into its message.
pub fn guard<T>(work: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|payload| payload_text(payload.as_ref()))
}

/// Starts a named worker thread under a guard. A panic marks it failed with the reason and
/// writes it to the event log; with `restarts` above zero it is started again that many
/// times at most, a second apart, with a fresh run of `work`.
pub fn spawn(name: &str, restarts: u32, work: impl Fn() + Send + 'static) -> std::io::Result<()> {
    let name = name.to_string();
    set_status(&name, |worker| {
        worker.state = "running";
    });
    let thread_name = name.clone();
    std::thread::Builder::new().name(thread_name).spawn(move || {
        let mut left = restarts;
        loop {
            match guard(&work) {
                Ok(()) => {
                    set_status(&name, |worker| worker.state = "finished");
                    return;
                }
                Err(reason) => {
                    let again = left > 0;
                    set_status(&name, |worker| {
                        worker.state = if again { "running" } else { "failed" };
                        worker.last_failure = Some(reason.clone());
                        if again {
                            worker.restarts += 1;
                        }
                    });
                    crate::event_log::error(
                        None,
                        "host.worker.failed",
                        format!("The background worker \"{name}\" stopped unexpectedly: {reason}. {}", if again { "It is started again." } else { "It stays stopped until the app is restarted." }),
                    );
                    if !again {
                        return;
                    }
                    left -= 1;
                    std::thread::sleep(std::time::Duration::from_secs(1));
                }
            }
        }
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    fn wait_for(name: &str, state: &str) -> WorkerStatus {
        for _ in 0..400 {
            if let Some(worker) = worker_statuses().into_iter().find(|worker| worker.name == name && worker.state == state) {
                return worker;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("{name} never became {state}: {:?}", worker_statuses());
    }

    #[test]
    fn a_panic_is_recorded_with_its_message_place_and_stack() {
        install();
        let outcome = guard(|| panic!("the test worker fell over"));
        assert_eq!(outcome.unwrap_err(), "the test worker fell over");
        let record = recorded().into_iter().rev().find(|record| record.message == "the test worker fell over").expect("recorded");
        assert!(record.location.contains("panic_guard.rs"), "{}", record.location);
        assert!(!record.thread.is_empty());
        assert!(record.frames.iter().any(|frame| frame.contains("uberdisplay")), "no application frame: {:?}", record.frames);
        assert!(record.report().starts_with("Panic on thread "));
    }

    #[test]
    fn a_worker_that_panics_is_marked_failed_with_the_reason() {
        install();
        spawn("test-worker-fails", 0, || panic!("broken on purpose")).unwrap();
        let worker = wait_for("test-worker-fails", "failed");
        assert_eq!(worker.last_failure.as_deref(), Some("broken on purpose"));
        assert_eq!(worker.restarts, 0);
    }

    #[test]
    fn a_worker_is_started_again_the_number_of_times_asked() {
        install();
        let runs = Arc::new(AtomicU32::new(0));
        let counted = runs.clone();
        spawn("test-worker-restarts", 1, move || {
            if counted.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("first run fails");
            }
        })
        .unwrap();
        let worker = wait_for("test-worker-restarts", "finished");
        assert_eq!(worker.restarts, 1);
        assert_eq!(runs.load(Ordering::SeqCst), 2);
        assert_eq!(worker.last_failure.as_deref(), Some("first run fails"));
    }

    #[test]
    fn a_worker_that_returns_is_finished() {
        spawn("test-worker-ends", 3, || {}).unwrap();
        assert_eq!(wait_for("test-worker-ends", "finished").restarts, 0);
    }
}
