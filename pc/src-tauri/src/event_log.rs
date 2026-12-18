//! A rolling, in-memory log of what the host did and saw, for the Diagnostics view.
//!
//! Bounded: the oldest entries are dropped once `CAPACITY` is reached. Nothing here is
//! written to disk; the diagnostics report copies it out when the user asks for one.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;

use crate::device_store::now_ms;

/// Entries kept. Older ones are dropped.
pub const CAPACITY: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl Severity {
    pub fn label(self) -> &'static str {
        match self {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    /// Grows by one per event; survives the dropping of older entries.
    pub seq: u64,
    /// Unix milliseconds.
    pub timestamp_ms: u64,
    pub severity: Severity,
    /// Registry id of the device the event concerns; `None` for host-wide events.
    pub device_id: Option<String>,
    /// Machine-readable kind, such as `link.connected` or `input.ignored`.
    pub code: String,
    pub message: String,
}

/// The log itself, separate from the process-wide instance so it can be tested.
#[derive(Debug)]
pub struct EventLog {
    capacity: usize,
    next_seq: u64,
    events: VecDeque<Event>,
}

impl EventLog {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            next_seq: 1,
            events: VecDeque::new(),
        }
    }

    pub fn push(
        &mut self,
        timestamp_ms: u64,
        severity: Severity,
        device_id: Option<&str>,
        code: &str,
        message: impl Into<String>,
    ) -> u64 {
        let seq = self.next_seq;
        self.next_seq += 1;
        while self.events.len() >= self.capacity {
            self.events.pop_front();
        }
        self.events.push_back(Event {
            seq,
            timestamp_ms,
            severity,
            device_id: device_id.map(str::to_string),
            code: code.to_string(),
            message: message.into(),
        });
        seq
    }

    /// Events in the order they happened. `device_id` keeps the events of that device only
    /// (host-wide events are left out); `after_seq` keeps the ones newer than that.
    pub fn list(&self, device_id: Option<&str>, after_seq: u64) -> Vec<Event> {
        self.events
            .iter()
            .filter(|event| event.seq > after_seq)
            .filter(|event| device_id.map_or(true, |id| event.device_id.as_deref() == Some(id)))
            .cloned()
            .collect()
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }
}

static LOG: OnceLock<Mutex<EventLog>> = OnceLock::new();
static DROPPED: AtomicU64 = AtomicU64::new(0);

fn log() -> &'static Mutex<EventLog> {
    LOG.get_or_init(|| Mutex::new(EventLog::new(CAPACITY)))
}

/// Adds an event to the process-wide log.
pub fn record(severity: Severity, device_id: Option<&str>, code: &str, message: impl Into<String>) {
    match log().lock() {
        Ok(mut guard) => {
            guard.push(now_ms(), severity, device_id, code, message);
        }
        Err(_) => {
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub fn info(device_id: Option<&str>, code: &str, message: impl Into<String>) {
    record(Severity::Info, device_id, code, message);
}

pub fn warning(device_id: Option<&str>, code: &str, message: impl Into<String>) {
    record(Severity::Warning, device_id, code, message);
}

pub fn error(device_id: Option<&str>, code: &str, message: impl Into<String>) {
    record(Severity::Error, device_id, code, message);
}

/// The events of the process-wide log; see `EventLog::list`.
pub fn list(device_id: Option<&str>, after_seq: u64) -> Vec<Event> {
    log().lock().map(|guard| guard.list(device_id, after_seq)).unwrap_or_default()
}

pub fn clear() {
    if let Ok(mut guard) = log().lock() {
        guard.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_is_bounded_and_keeps_the_newest() {
        let mut log = EventLog::new(3);
        for index in 0..5u64 {
            log.push(index, Severity::Info, None, "test", format!("event {index}"));
        }
        assert_eq!(log.len(), 3);
        let events = log.list(None, 0);
        assert_eq!(events.iter().map(|event| event.seq).collect::<Vec<_>>(), vec![3, 4, 5]);
        assert_eq!(events[0].message, "event 2");
        assert_eq!(events[2].timestamp_ms, 4);
    }

    #[test]
    fn events_are_filtered_by_device_and_by_sequence() {
        let mut log = EventLog::new(10);
        log.push(1, Severity::Info, Some("dev-a"), "link.connected", "a up");
        log.push(2, Severity::Warning, None, "usb.adb", "host-wide");
        log.push(3, Severity::Error, Some("dev-b"), "link.failed", "b down");
        log.push(4, Severity::Info, Some("dev-a"), "link.closed", "a down");

        assert_eq!(log.list(None, 0).len(), 4);
        let of_a = log.list(Some("dev-a"), 0);
        assert_eq!(of_a.iter().map(|event| event.code.as_str()).collect::<Vec<_>>(), vec!["link.connected", "link.closed"]);
        assert_eq!(log.list(Some("dev-b"), 0)[0].severity, Severity::Error);
        assert!(log.list(Some("dev-c"), 0).is_empty());
        // Polling for what is new.
        assert_eq!(log.list(None, 2).len(), 2);
        assert_eq!(log.list(Some("dev-a"), 1).len(), 1);
        log.clear();
        assert!(log.is_empty());
        // Sequence numbers keep growing after a clear.
        assert_eq!(log.push(5, Severity::Info, None, "x", "y"), 5);
    }
}
