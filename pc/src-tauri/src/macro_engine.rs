//! Runs host-defined buttons when a device presses them.
//!
//! A device sends `HostAction` with nothing but an id. `Engine::handle` looks the id up in
//! the owner's configuration and decides, without doing any work on the transport thread:
//!
//! 1. is remote input on for the device, and its "Macros / host actions" kind;
//! 2. does the id name a button, and is that button on a pad assigned to this device;
//! 3. when the button runs a program or a script: is "Allow devices to run scripts and
//!    programs on this PC" on;
//! 4. is the device pressing faster than is plausible, or the same press arriving twice;
//! 5. what the button's own rule says about a press while it still runs (ignore, queue,
//!    restart, run both);
//! 6. does the owner want to be asked on this PC first.
//!
//! What passes runs on a thread of its own, a few buttons at a time; steps that press keys
//! or move the mouse take turns, so two buttons never mix their keys. Every press and its
//! outcome goes to the invocation list and the event log, and the device is answered with
//! `HostActionResult`: at once when refused or busy, "running" while it has to wait, and the
//! outcome at the end.
//!
//! `Host` and `StepRunner` are what the engine needs from the rest of the program; tests give
//! it stand-ins, so no key is pressed and nothing is started by them.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::time::Instant;

use serde::Serialize;

use crate::event_log;
use crate::macros::{Button, Concurrency, ForegroundApp, Located, MacroConfig, Pad, Step};
use crate::protocol::host_action::{
    is_valid_action_id, phase_name, HostActionPacket, HostActionResultPacket, MAX_RESULT_MESSAGE_BYTES, PHASE_HOLD_REPEAT, PHASE_PRESS,
    PHASE_RELEASE, STATE_FIRST, STATE_NONE, STATE_SECOND, STATUS_BUSY, STATUS_FAILED, STATUS_NOT_ALLOWED, STATUS_OK, STATUS_RUNNING,
    STATUS_UNKNOWN_ID,
};

/// Presses waiting for their turn. One more is answered "busy".
pub const QUEUE_CAPACITY: usize = 16;
/// Buttons that run at the same time. More wait.
pub const MAX_RUNNING: usize = 8;
/// Invocations kept for the interface.
pub const LOG_CAPACITY: usize = 200;
/// The same button pressed again sooner than this is the same press arriving twice.
pub const DUPLICATE_WINDOW_MS: u64 = 120;
/// Presses a device may send in a burst, and how many it earns back per second.
pub const RATE_BURST: f64 = 30.0;
pub const RATE_PER_SECOND: f64 = 25.0;
/// How long a press waits for the owner's answer on this PC before it is declined.
pub const APPROVAL_WAIT_MS: u64 = 60_000;

// ---------------------------------------------------------------------------------------------
// What the engine needs from outside
// ---------------------------------------------------------------------------------------------

/// What a step runner is told about the press it works for.
pub struct StepEnv<'a> {
    /// Set when the owner stops the button; a runner gives up as soon as it can.
    pub cancel: &'a AtomicBool,
    /// Nothing is to be injected or started; say what would have happened.
    pub dry_run: bool,
    pub action_id: &'a str,
    /// Registry id of the device that pressed; `None` for a test from the interface.
    pub device_id: Option<&'a str>,
    /// Given the output lines of a running program whenever they change.
    pub live: Option<&'a dyn Fn(&[String])>,
}

impl StepEnv<'_> {
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }
}

/// What a step left behind for the log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepOutput {
    /// A remark, such as "dry run".
    pub note: Option<String>,
    /// The last output lines of a program or script.
    pub lines: Vec<String>,
    /// The exit code of a program that was waited for.
    pub exit_code: Option<i64>,
    /// The command that was started, for the log.
    pub command: Option<String>,
    /// How it ended in a few words, such as "exit 0 in 1.2 s". Shown on the device.
    pub summary: Option<String>,
}

/// A step that failed, with what it left behind up to then.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepError {
    pub message: String,
    pub output: StepOutput,
}

impl From<String> for StepError {
    fn from(message: String) -> Self {
        Self { message, output: StepOutput::default() }
    }
}

/// Carries out one step. `IfApp` and `GoToPage` never reach it: the engine handles those.
/// Several buttons may run at once, so it is called from several threads.
pub trait StepRunner: Send + Sync {
    fn run_step(&self, step: &Step, env: &StepEnv<'_>) -> Result<StepOutput, StepError>;
}

/// The program around the engine.
pub trait Host: Send + Sync {
    fn config(&self) -> MacroConfig;
    /// The master switch of remote input, by the device's effective settings.
    fn input_master_on(&self, device_id: &str) -> bool;
    fn device_connected(&self, device_id: &str) -> bool;
    fn connected_devices(&self) -> Vec<String>;
    /// The host's own name for the device, for the log.
    fn device_name(&self, device_id: &str) -> Option<String>;
    fn send(&self, device_id: &str, result: &HostActionResultPacket);
    fn foreground_app(&self) -> Option<ForegroundApp>;
    fn dry_run(&self) -> bool;
}

// ---------------------------------------------------------------------------------------------
// Permission
// ---------------------------------------------------------------------------------------------

/// Why a press is not carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Remote input is switched off for the device (the master switch).
    InputOff,
    /// "Macros / host actions" is off for the device.
    KindOff,
    /// The id cannot name a button, or names none.
    UnknownId,
    /// The button exists but is on no pad assigned to this device.
    NotAssigned,
    /// The button runs a program or a script and devices may not do that.
    ScriptsOff,
}

impl Refusal {
    pub fn status(self) -> u8 {
        match self {
            Refusal::UnknownId => STATUS_UNKNOWN_ID,
            _ => STATUS_NOT_ALLOWED,
        }
    }

    /// Shown on the device, so it says what to do on the PC.
    pub fn message(self) -> &'static str {
        match self {
            Refusal::InputOff => "Remote input is off on the PC",
            Refusal::KindOff => "Macros are off for this device on the PC",
            Refusal::UnknownId => "The PC does not know this button",
            Refusal::NotAssigned => "This button is not assigned to this device",
            Refusal::ScriptsOff => "Running scripts and programs from devices is off on the PC",
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Refusal::InputOff => "inputOff",
            Refusal::KindOff => "kindOff",
            Refusal::UnknownId => "unknownId",
            Refusal::NotAssigned => "notAssigned",
            Refusal::ScriptsOff => "scriptsOff",
        }
    }
}

/// Decides whether `device_id` may run the button `action_id` names. The switches come first,
/// so a device that is not allowed learns nothing about which ids exist.
pub fn authorize<'a>(config: &'a MacroConfig, device_id: &str, input_master_on: bool, action_id: &str) -> Result<Located<'a>, Refusal> {
    if !input_master_on {
        return Err(Refusal::InputOff);
    }
    if !config.enabled_for(device_id) {
        return Err(Refusal::KindOff);
    }
    if !is_valid_action_id(action_id) {
        return Err(Refusal::UnknownId);
    }
    let located = config.find_button(action_id).ok_or(Refusal::UnknownId)?;
    if !config.pads_for(device_id).contains(&located.pad.id.as_str()) {
        return Err(Refusal::NotAssigned);
    }
    if located.button.runs_programs() && !config.allow_scripts {
        return Err(Refusal::ScriptsOff);
    }
    Ok(located)
}

// ---------------------------------------------------------------------------------------------
// Rate limiting
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Accept,
    /// The same press again within the duplicate window: dropped without an answer.
    Duplicate,
    /// The device is pressing faster than allowed.
    Limited,
}

#[derive(Debug)]
struct DeviceRate {
    tokens: f64,
    refilled_ms: u64,
    /// When each id was last admitted.
    last: HashMap<String, u64>,
}

/// Per device: a burst allowance that refills over time, and a memory of recent presses.
#[derive(Debug, Default)]
pub struct Limiter {
    devices: HashMap<String, DeviceRate>,
}

impl Limiter {
    /// `min_gap_ms` is the shortest time between two admitted presses of the same id.
    pub fn admit(&mut self, device_id: &str, action_id: &str, min_gap_ms: u64, now_ms: u64) -> Admission {
        let rate = self.devices.entry(device_id.to_string()).or_insert(DeviceRate {
            tokens: RATE_BURST,
            refilled_ms: now_ms,
            last: HashMap::new(),
        });
        // An id that cannot be one shares a single slot, so junk cannot grow the memory.
        let key = if is_valid_action_id(action_id) { action_id } else { "?" };
        if let Some(&previous) = rate.last.get(key) {
            if now_ms.saturating_sub(previous) < min_gap_ms {
                return Admission::Duplicate;
            }
        }
        let elapsed = now_ms.saturating_sub(rate.refilled_ms);
        rate.tokens = (rate.tokens + elapsed as f64 * RATE_PER_SECOND / 1000.0).min(RATE_BURST);
        rate.refilled_ms = now_ms;
        if rate.tokens < 1.0 {
            return Admission::Limited;
        }
        rate.tokens -= 1.0;
        if rate.last.len() >= 256 {
            rate.last.retain(|_, at| now_ms.saturating_sub(*at) < 10_000);
            if rate.last.len() >= 256 {
                rate.last.clear();
            }
        }
        rate.last.insert(key.to_string(), now_ms);
        Admission::Accept
    }

    pub fn forget(&mut self, device_id: &str) {
        self.devices.remove(device_id);
    }
}

// ---------------------------------------------------------------------------------------------
// The invocation list
// ---------------------------------------------------------------------------------------------

/// One press, from arrival to outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Invocation {
    pub seq: u64,
    /// Unix milliseconds.
    pub at_ms: u64,
    /// Registry id of the device; `None` for a test from the interface.
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub action_id: String,
    /// The button's label and pad, when the id named a button.
    pub label: Option<String>,
    pub pad: Option<String>,
    /// `press`, `hold-repeat` or `test`.
    pub phase: String,
    /// `asking` (waits for the owner's answer), `queued`, `running`, `ok`, `failed`,
    /// `refused`, `declined`, `busy` or `cancelled`.
    pub outcome: String,
    /// Why, in words: the refusal, the failure, or a remark such as "dry run".
    pub message: String,
    /// What was carried out, one entry per step.
    pub steps: Vec<String>,
    /// The programs and scripts that were started.
    pub commands: Vec<String>,
    /// The exit code of the last program that was waited for.
    pub exit_code: Option<i64>,
    /// The last output lines of programs and scripts; filled while they run.
    pub output: Vec<String>,
    pub duration_ms: u64,
    pub dry_run: bool,
}

struct Job {
    seq: u64,
    device_id: Option<String>,
    button: Button,
    pad: Pad,
    cancel: Arc<AtomicBool>,
    /// When the press arrived, Unix milliseconds.
    at_ms: u64,
}

struct Running {
    seq: u64,
    action_id: String,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
struct State {
    limiter: Limiter,
    /// Presses waiting for their turn.
    queue: VecDeque<Job>,
    /// Presses waiting for the owner's answer on this PC.
    asking: Vec<Job>,
    running: Vec<Running>,
    /// Toggle buttons that are in their second state.
    toggled: HashMap<String, bool>,
    /// The page each device was last told to show, per pad: `(device, pad id) -> page id`.
    pages_shown: HashMap<(String, String), String>,
    log: VecDeque<Invocation>,
    next_seq: u64,
}

impl State {
    fn entry(&mut self, seq: u64) -> Option<&mut Invocation> {
        self.log.iter_mut().rev().find(|entry| entry.seq == seq)
    }

    /// Whether the press can start now: there is room, and its button is not running (or
    /// may run twice).
    fn can_start(&self, job: &Job) -> bool {
        self.running.len() < MAX_RUNNING
            && (job.button.concurrency == Concurrency::Parallel || !self.running.iter().any(|running| running.action_id == job.button.id))
    }

    fn in_flight(&self, action_id: &str) -> bool {
        self.running.iter().any(|running| running.action_id == action_id)
            || self.queue.iter().chain(self.asking.iter()).any(|job| job.button.id == action_id)
    }
}

/// What `handle` did with a press. For tests and the command line tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handled {
    Queued(u64),
    /// Waits for the owner's answer on this PC.
    Asking(u64),
    Refused(Refusal),
    Busy,
    /// Dropped without an answer: a release, a duplicate, or a repeat for a button that does
    /// not repeat.
    Ignored,
}

pub struct Engine {
    me: Weak<Engine>,
    host: Arc<dyn Host>,
    runner: Arc<dyn StepRunner>,
    state: Mutex<State>,
    /// Held by the step that presses keys or moves the mouse, so two buttons never mix theirs.
    input_turn: Mutex<()>,
    /// Presses start on threads of their own. Off in tests, which call `run_next`.
    threaded: AtomicBool,
}

fn cut_message(text: &str) -> String {
    let one_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::protocol::device::truncate_utf8(&one_line, MAX_RESULT_MESSAGE_BYTES).to_string()
}

/// What the steps of one press left behind.
#[derive(Default)]
struct Trace {
    done: Vec<String>,
    commands: Vec<String>,
    exit_code: Option<i64>,
    summary: Option<String>,
    page: Option<String>,
}

/// A press that had to make way, and what its device is told.
struct Displaced {
    device_id: Option<String>,
    action_id: String,
}

impl Engine {
    pub fn new(host: Arc<dyn Host>, runner: Arc<dyn StepRunner>) -> Arc<Self> {
        Arc::new_cyclic(|me| Self {
            me: me.clone(),
            host,
            runner,
            state: Mutex::new(State { next_seq: 1, ..State::default() }),
            input_turn: Mutex::new(()),
            threaded: AtomicBool::new(false),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn record(state: &mut State, invocation: Invocation) {
        while state.log.len() >= LOG_CAPACITY {
            state.log.pop_front();
        }
        state.log.push_back(invocation);
    }

    fn reply(&self, device_id: &str, status: u8, action_id: &str, message: &str) {
        self.host.send(
            device_id,
            &HostActionResultPacket {
                status,
                // Only an id that can be one is echoed.
                id: if is_valid_action_id(action_id) { action_id.to_string() } else { String::new() },
                message: cut_message(message),
                ..HostActionResultPacket::default()
            },
        );
    }

    /// Applies the button's rule for a press while it still runs or waits. `Err` means the
    /// press is turned away; `Ok` lists the presses that made way for it.
    fn apply_rule(state: &mut State, button: &Button) -> Result<Vec<Displaced>, ()> {
        match button.concurrency {
            Concurrency::Ignore if state.in_flight(&button.id) => Err(()),
            Concurrency::Ignore | Concurrency::Queue | Concurrency::Parallel => Ok(Vec::new()),
            Concurrency::Restart => {
                for running in state.running.iter().filter(|running| running.action_id == button.id) {
                    running.cancel.store(true, Ordering::SeqCst);
                }
                let (gone, kept): (Vec<Job>, Vec<Job>) = state.queue.drain(..).partition(|job| job.button.id == button.id);
                state.queue = kept.into();
                let (gone_asking, kept_asking): (Vec<Job>, Vec<Job>) = state.asking.drain(..).partition(|job| job.button.id == button.id);
                state.asking = kept_asking;
                let mut displaced = Vec::new();
                for job in gone.into_iter().chain(gone_asking) {
                    if let Some(entry) = state.entry(job.seq) {
                        entry.outcome = "cancelled".to_string();
                        entry.message = "A newer press started it again".to_string();
                    }
                    displaced.push(Displaced { device_id: job.device_id, action_id: job.button.id });
                }
                Ok(displaced)
            }
        }
    }

    /// A press from a device. Decides, answers refusals at once and queues the rest. Does no
    /// work and waits for nothing, so the transport thread that calls it is not held up.
    pub fn handle(&self, device_id: &str, packet: &HostActionPacket, now_ms: u64) -> Handled {
        if packet.phase == PHASE_RELEASE || !matches!(packet.phase, PHASE_PRESS | PHASE_HOLD_REPEAT) {
            return Handled::Ignored;
        }
        let config = self.host.config();
        let known = config.find_button(&packet.id);
        let repeat_ms = known.and_then(|located| located.button.repeat_ms);
        let min_gap_ms = match (packet.phase, repeat_ms) {
            (PHASE_HOLD_REPEAT, Some(repeat_ms)) => (repeat_ms as u64 * 7 / 10).max(40),
            _ => DUPLICATE_WINDOW_MS,
        };

        let mut state = self.lock();
        match state.limiter.admit(device_id, &packet.id, min_gap_ms, now_ms) {
            Admission::Accept => {}
            Admission::Duplicate => return Handled::Ignored,
            Admission::Limited => {
                drop(state);
                self.reply(device_id, STATUS_BUSY, &packet.id, "Too many presses");
                event_log::warning(Some(device_id), "macro.limited", "The device pressed host buttons faster than allowed; a press was dropped.");
                return Handled::Busy;
            }
        }

        let seq = state.next_seq;
        state.next_seq += 1;
        let mut invocation = Invocation {
            seq,
            at_ms: now_ms,
            device_id: Some(device_id.to_string()),
            device_name: self.host.device_name(device_id),
            action_id: if is_valid_action_id(&packet.id) { packet.id.clone() } else { "(not an id)".to_string() },
            label: None,
            pad: None,
            phase: phase_name(packet.phase).to_string(),
            outcome: "refused".to_string(),
            message: String::new(),
            steps: Vec::new(),
            commands: Vec::new(),
            exit_code: None,
            output: Vec::new(),
            duration_ms: 0,
            dry_run: false,
        };

        let located = match authorize(&config, device_id, self.host.input_master_on(device_id), &packet.id) {
            Ok(located) => located,
            Err(refusal) => {
                invocation.message = refusal.message().to_string();
                let shown_id = invocation.action_id.clone();
                Self::record(&mut state, invocation);
                drop(state);
                self.reply(device_id, refusal.status(), &packet.id, refusal.message());
                event_log::warning(
                    Some(device_id),
                    &format!("macro.refused.{}", refusal.code()),
                    format!("Host button \"{shown_id}\" was not run: {}.", refusal.message()),
                );
                return Handled::Refused(refusal);
            }
        };
        let button = located.button;
        invocation.label = Some(button.label.clone());
        invocation.pad = Some(located.pad.name.clone());

        if packet.phase == PHASE_HOLD_REPEAT && (button.repeat_ms.is_none() || state.in_flight(&button.id)) {
            // Not a button that repeats, or the repeat before it is still on its way.
            return Handled::Ignored;
        }
        let ruled = if state.queue.len() >= QUEUE_CAPACITY {
            Err("Too many buttons are waiting")
        } else {
            Self::apply_rule(&mut state, button).map_err(|()| "It is still running")
        };
        let displaced = match ruled {
            Ok(displaced) => displaced,
            Err(why) => {
                invocation.outcome = "busy".to_string();
                invocation.message = why.to_string();
                Self::record(&mut state, invocation);
                drop(state);
                self.reply(device_id, STATUS_BUSY, &packet.id, why);
                return Handled::Busy;
            }
        };

        let job = Job {
            seq,
            device_id: Some(device_id.to_string()),
            button: button.clone(),
            pad: located.pad.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
            at_ms: now_ms,
        };
        let asking = button.confirm;
        let starts_now = !asking && state.queue.is_empty() && state.can_start(&job);
        invocation.outcome = if asking { "asking" } else { "queued" }.to_string();
        if asking {
            invocation.message = "Waiting for the answer on this PC".to_string();
        }
        Self::record(&mut state, invocation);
        if asking {
            state.asking.push(job);
        } else {
            state.queue.push_back(job);
        }
        drop(state);

        self.tell_displaced(&displaced);
        if asking {
            self.reply(device_id, STATUS_RUNNING, &packet.id, "Waiting for approval on the PC");
            event_log::info(
                Some(device_id),
                "macro.asking",
                format!("Host button \"{}\" ({}) waits for the owner's answer on this PC.", button.label, button.id),
            );
            return Handled::Asking(seq);
        }
        if !starts_now {
            self.reply(device_id, STATUS_RUNNING, &packet.id, "Waiting its turn");
        }
        self.dispatch();
        Handled::Queued(seq)
    }

    fn tell_displaced(&self, displaced: &[Displaced]) {
        for gone in displaced {
            if let Some(device_id) = gone.device_id.as_deref() {
                self.reply(device_id, STATUS_FAILED, &gone.action_id, "Started again by a newer press");
            }
        }
    }

    /// Runs a button from the interface, on this PC, whatever it is assigned to. A button that
    /// runs a program or a script needs `scripts_confirmed`: the owner said yes to that.
    pub fn test(&self, action_id: &str, scripts_confirmed: bool, now_ms: u64) -> Result<u64, String> {
        let config = self.host.config();
        let located = config.find_button(action_id).ok_or_else(|| "This button does not exist any more. Save the pad first.".to_string())?;
        if located.button.runs_programs() && !scripts_confirmed {
            return Err("This button runs a program or a script. Confirm before testing it.".to_string());
        }
        let mut state = self.lock();
        if state.queue.len() >= QUEUE_CAPACITY {
            return Err("Too many buttons are waiting to run. Stop them or wait.".to_string());
        }
        let displaced = Self::apply_rule(&mut state, located.button).map_err(|()| "This button is still running. Stop it or wait.".to_string())?;
        let seq = state.next_seq;
        state.next_seq += 1;
        Self::record(
            &mut state,
            Invocation {
                seq,
                at_ms: now_ms,
                device_id: None,
                device_name: None,
                action_id: action_id.to_string(),
                label: Some(located.button.label.clone()),
                pad: Some(located.pad.name.clone()),
                phase: "test".to_string(),
                outcome: "queued".to_string(),
                message: String::new(),
                steps: Vec::new(),
                commands: Vec::new(),
                exit_code: None,
                output: Vec::new(),
                duration_ms: 0,
                dry_run: false,
            },
        );
        state.queue.push_back(Job {
            seq,
            device_id: None,
            button: located.button.clone(),
            pad: located.pad.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
            at_ms: now_ms,
        });
        drop(state);
        self.tell_displaced(&displaced);
        self.dispatch();
        Ok(seq)
    }

    /// The owner's answer to a press that asked first.
    pub fn answer(&self, seq: u64, allow: bool) -> Result<(), String> {
        let mut state = self.lock();
        let Some(index) = state.asking.iter().position(|job| job.seq == seq) else {
            return Err("This press is not waiting any more.".to_string());
        };
        let job = state.asking.remove(index);
        if allow {
            if let Some(entry) = state.entry(seq) {
                entry.outcome = "queued".to_string();
                entry.message = String::new();
            }
            state.queue.push_back(job);
            drop(state);
            self.dispatch();
        } else {
            drop(state);
            self.decline(job, "Declined on the PC");
        }
        Ok(())
    }

    fn decline(&self, job: Job, why: &str) {
        if let Some(entry) = self.lock().entry(job.seq) {
            entry.outcome = "declined".to_string();
            entry.message = why.to_string();
        }
        if let Some(device_id) = job.device_id.as_deref() {
            self.reply(device_id, STATUS_NOT_ALLOWED, &job.button.id, why);
        }
        event_log::warning(
            job.device_id.as_deref(),
            "macro.declined",
            format!("Host button \"{}\" ({}) was not run: {why}.", job.button.label, job.button.id),
        );
    }

    /// Declines the presses nobody answered in time, and those of devices that left. Returns
    /// how many that were.
    pub fn expire_asking(&self, now_ms: u64) -> usize {
        let gone: Vec<(Job, &'static str)> = {
            let mut state = self.lock();
            if state.asking.is_empty() {
                return 0;
            }
            let mut gone = Vec::new();
            let mut kept = Vec::new();
            for job in state.asking.drain(..) {
                let left = job.device_id.as_deref().is_some_and(|device_id| !self.host.device_connected(device_id));
                if left {
                    gone.push((job, "The device disconnected"));
                } else if now_ms.saturating_sub(job.at_ms) >= APPROVAL_WAIT_MS {
                    gone.push((job, "Nobody answered on the PC"));
                } else {
                    kept.push(job);
                }
            }
            state.asking = kept;
            gone
        };
        let count = gone.len();
        for (job, why) in gone {
            self.decline(job, why);
        }
        count
    }

    /// The presses waiting for the owner's answer, oldest first.
    pub fn asking(&self) -> Vec<Invocation> {
        let state = self.lock();
        state.asking.iter().filter_map(|job| state.log.iter().find(|entry| entry.seq == job.seq).cloned()).collect()
    }

    fn run_steps(&self, steps: &[Step], env: &StepEnv<'_>, trace: &mut Trace, output: &Mutex<Vec<String>>) -> Result<(), StepError> {
        for step in steps {
            if env.cancelled() {
                return Err("Stopped".to_string().into());
            }
            if let Some(device_id) = env.device_id {
                if !self.host.device_connected(device_id) {
                    return Err("The device disconnected".to_string().into());
                }
            }
            match step {
                Step::IfApp { process, title_contains, then, otherwise } => {
                    let matched = self
                        .host
                        .foreground_app()
                        .is_some_and(|app| crate::macros::app_matches(process, title_contains, &app));
                    trace.done.push(format!("{}: {}", step.summary(), if matched { "yes" } else { "no" }));
                    self.run_steps(if matched { then } else { otherwise }, env, trace, output)?;
                }
                Step::GoToPage { page: target } => {
                    trace.done.push(step.summary());
                    trace.page = Some(target.clone());
                }
                other => {
                    let presses = matches!(other, Step::Keys { .. } | Step::Text { .. } | Step::Mouse { .. } | Step::Media { .. });
                    let result = {
                        let _turn = presses.then(|| self.input_turn.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
                        self.runner.run_step(other, env)
                    };
                    let (left, failure) = match result {
                        Ok(left) => (left, None),
                        Err(error) => (error.output, Some(error.message)),
                    };
                    if let Some(command) = left.command {
                        trace.commands.push(command);
                    }
                    if left.exit_code.is_some() {
                        trace.exit_code = left.exit_code;
                    }
                    output.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).extend(left.lines);
                    if let Some(message) = failure {
                        trace.done.push(format!("{} (failed)", other.summary()));
                        // The note names the step that failed.
                        return Err(StepError { message, output: StepOutput { note: Some(other.summary()), ..StepOutput::default() } });
                    }
                    if left.summary.is_some() {
                        trace.summary = left.summary;
                    }
                    trace.done.push(match &left.note {
                        Some(note) => format!("{} ({note})", other.summary()),
                        None => other.summary(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Takes the next press that can start now, and marks it running.
    fn take_next(&self) -> Option<(Job, bool)> {
        let mut state = self.lock();
        let index = (0..state.queue.len()).find(|index| state.can_start(&state.queue[*index]))?;
        let job = state.queue.remove(index)?;
        state.running.push(Running { seq: job.seq, action_id: job.button.id.clone(), cancel: job.cancel.clone() });
        let second_state = job.button.toggle.is_some() && state.toggled.get(&job.button.id).copied().unwrap_or(false);
        if let Some(entry) = state.entry(job.seq) {
            entry.outcome = "running".to_string();
        }
        Some((job, second_state))
    }

    /// Starts every waiting press that can start, each on a thread of its own.
    fn dispatch(&self) {
        if !self.threaded.load(Ordering::SeqCst) {
            return;
        }
        let Some(engine) = self.me.upgrade() else {
            return;
        };
        while let Some((job, second_state)) = self.take_next() {
            let seq = job.seq;
            let device_id = job.device_id.clone();
            let action_id = job.button.id.clone();
            let for_thread = (Arc::clone(&engine), device_id.clone(), action_id.clone());
            let spawned = std::thread::Builder::new().name("macro-button".to_string()).spawn(move || {
                let (engine, device_id, action_id) = for_thread;
                // A step that panics must not leave the button marked as running.
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.run_job(job, second_state)));
                if outcome.is_err() {
                    engine.abandon(seq, device_id.as_deref(), &action_id, "It stopped unexpectedly");
                }
                engine.dispatch();
            });
            if spawned.is_err() {
                self.abandon(seq, device_id.as_deref(), &action_id, "The PC could not start it");
            }
        }
    }

    fn abandon(&self, seq: u64, device_id: Option<&str>, action_id: &str, why: &str) {
        {
            let mut state = self.lock();
            state.running.retain(|running| running.seq != seq);
            if let Some(entry) = state.entry(seq) {
                entry.outcome = "failed".to_string();
                entry.message = why.to_string();
            }
        }
        if let Some(device_id) = device_id {
            self.reply(device_id, STATUS_FAILED, action_id, why);
        }
        event_log::error(device_id, "macro.failed", format!("Host button \"{action_id}\" did not finish: {why}."));
    }

    /// Takes the next waiting press that can start and carries it out on the calling thread.
    /// Returns `false` when none can.
    pub fn run_next(&self) -> bool {
        match self.take_next() {
            Some((job, second_state)) => {
                self.run_job(job, second_state);
                true
            }
            None => false,
        }
    }

    fn run_job(&self, job: Job, second_state: bool) {
        let started = Instant::now();
        let dry_run = self.host.dry_run();
        let steps: &[Step] = match (&job.button.toggle, second_state) {
            (Some(toggle), true) => &toggle.steps,
            _ => &job.button.steps,
        };
        if let (Some(device_id), true) = (job.device_id.as_deref(), steps.iter().any(Step::runs_programs)) {
            // A program can take a while: the device is told that it started.
            self.reply(device_id, STATUS_RUNNING, &job.button.id, "Running");
        }

        let output = Mutex::new(Vec::new());
        let live = |lines: &[String]| {
            let mut all = output.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
            all.extend_from_slice(lines);
            if let Some(entry) = self.lock().entry(job.seq) {
                entry.output = all;
                entry.duration_ms = started.elapsed().as_millis() as u64;
            }
        };
        let env = StepEnv {
            cancel: &job.cancel,
            dry_run,
            action_id: &job.button.id,
            device_id: job.device_id.as_deref(),
            live: Some(&live),
        };
        let mut trace = Trace::default();
        let result = self.run_steps(steps, &env, &mut trace, &output);
        let output = output.into_inner().unwrap_or_else(|poisoned| poisoned.into_inner());
        let duration_ms = started.elapsed().as_millis() as u64;
        let cancelled = job.cancel.load(Ordering::SeqCst);

        // `message` is for the log, `shown` for the device.
        let (outcome, message, shown) = match &result {
            Ok(()) if dry_run => ("ok", "Dry run: nothing was pressed or started".to_string(), "Dry run".to_string()),
            Ok(()) => ("ok", trace.summary.clone().unwrap_or_default(), trace.summary.clone().unwrap_or_default()),
            Err(_) if cancelled => ("cancelled", "Stopped on the PC".to_string(), "Stopped on the PC".to_string()),
            Err(error) => (
                "failed",
                match &error.output.note {
                    Some(step) => format!("{step}: {}", error.message),
                    None => error.message.clone(),
                },
                error.message.clone(),
            ),
        };

        let mut toggle_state = STATE_NONE;
        {
            let mut state = self.lock();
            state.running.retain(|running| running.seq != job.seq);
            if job.button.toggle.is_some() {
                // The state only changes when the steps really ran.
                let now_second = if result.is_ok() && !dry_run { !second_state } else { second_state };
                state.toggled.insert(job.button.id.clone(), now_second);
                toggle_state = if now_second { STATE_SECOND } else { STATE_FIRST };
            }
            if let Some(entry) = state.entry(job.seq) {
                entry.outcome = outcome.to_string();
                entry.message = message.clone();
                entry.steps = trace.done.clone();
                entry.commands = trace.commands.clone();
                entry.exit_code = trace.exit_code;
                entry.output = output.clone();
                entry.duration_ms = duration_ms;
                entry.dry_run = dry_run;
            }
        }

        let page_name = trace
            .page
            .as_ref()
            .and_then(|page_id| job.pad.pages.iter().find(|candidate| candidate.id == *page_id))
            .map(|found| found.name.clone());
        if let Some(device_id) = job.device_id.as_deref() {
            if let (Some(page_id), true) = (&trace.page, result.is_ok()) {
                self.lock().pages_shown.insert((device_id.to_string(), job.pad.id.clone()), page_id.clone());
            }
            self.host.send(
                device_id,
                &HostActionResultPacket {
                    status: if result.is_ok() { STATUS_OK } else { STATUS_FAILED },
                    id: job.button.id.clone(),
                    message: cut_message(&shown),
                    state: toggle_state,
                    group: if result.is_ok() && page_name.is_some() { job.pad.name.clone() } else { String::new() },
                    page: if result.is_ok() { page_name.clone().unwrap_or_default() } else { String::new() },
                },
            );
        }

        let who = match job.device_id.as_deref() {
            Some(_) => "Host button",
            None => "Test of host button",
        };
        let text = format!(
            "{who} \"{}\" ({}, pad {}): {outcome}{} after {duration_ms} ms. Steps: {}.{}{}{}",
            job.button.label,
            job.button.id,
            job.pad.name,
            if message.is_empty() { String::new() } else { format!(" ({message})") },
            if trace.done.is_empty() { "none".to_string() } else { trace.done.join("; ") },
            if trace.commands.is_empty() { String::new() } else { format!(" Started: {}.", trace.commands.join(" | ")) },
            trace.exit_code.map(|code| format!(" Exit code {code}.")).unwrap_or_default(),
            if output.is_empty() { String::new() } else { format!(" Output: {}", output.join(" | ")) },
        );
        match outcome {
            "ok" => event_log::info(job.device_id.as_deref(), "macro.run", text),
            "cancelled" => event_log::warning(job.device_id.as_deref(), "macro.cancelled", text),
            _ => event_log::error(job.device_id.as_deref(), "macro.failed", text),
        }
    }

    fn drop_waiting(&self, jobs: Vec<Job>) {
        {
            let mut state = self.lock();
            for job in &jobs {
                if let Some(entry) = state.entry(job.seq) {
                    entry.outcome = "cancelled".to_string();
                    entry.message = "Stopped on the PC before it started".to_string();
                }
            }
        }
        for job in &jobs {
            if let Some(device_id) = job.device_id.as_deref() {
                self.reply(device_id, STATUS_FAILED, &job.button.id, "Stopped on the PC");
            }
        }
    }

    /// Stops the buttons that are running and drops the ones that wait. Returns how many that
    /// were.
    pub fn cancel_all(&self) -> usize {
        let (dropped, running) = {
            let mut state = self.lock();
            let mut dropped: Vec<Job> = state.queue.drain(..).collect();
            dropped.append(&mut state.asking);
            for running in &state.running {
                running.cancel.store(true, Ordering::SeqCst);
            }
            (dropped, state.running.len())
        };
        let count = dropped.len() + running;
        self.drop_waiting(dropped);
        if count > 0 {
            event_log::warning(None, "macro.stopped", format!("The owner stopped {count} running or waiting host button(s)."));
        }
        count
    }

    /// Stops one press, running or waiting. Returns whether it was either.
    pub fn cancel(&self, seq: u64) -> bool {
        let dropped = {
            let mut state = self.lock();
            if let Some(running) = state.running.iter().find(|running| running.seq == seq) {
                running.cancel.store(true, Ordering::SeqCst);
                return true;
            }
            let mut dropped = Vec::new();
            if let Some(index) = state.queue.iter().position(|job| job.seq == seq) {
                dropped.extend(state.queue.remove(index));
            } else if let Some(index) = state.asking.iter().position(|job| job.seq == seq) {
                dropped.push(state.asking.remove(index));
            }
            dropped
        };
        let found = !dropped.is_empty();
        self.drop_waiting(dropped);
        found
    }

    /// Something is running or waiting its turn.
    pub fn busy(&self) -> bool {
        let state = self.lock();
        !state.running.is_empty() || !state.queue.is_empty()
    }

    /// The invocations newer than `after_seq`, oldest first.
    pub fn invocations(&self, after_seq: u64) -> Vec<Invocation> {
        self.lock().log.iter().filter(|entry| entry.seq > after_seq).cloned().collect()
    }

    pub fn invocation(&self, seq: u64) -> Option<Invocation> {
        self.lock().log.iter().find(|entry| entry.seq == seq).cloned()
    }

    /// Forgets the invocations that have ended.
    pub fn clear_invocations(&self) {
        self.lock().log.retain(|entry| matches!(entry.outcome.as_str(), "asking" | "queued" | "running"));
    }

    /// Looks at the app in front and tells each connected device which page of its pads to
    /// show, when a pad has app rules and the page differs from the one it was last told.
    /// Returns how many page switches were sent.
    pub fn tick_foreground(&self) -> usize {
        let config = self.host.config();
        if !config.pads.iter().any(|pad| !pad.app_rules.is_empty()) {
            return 0;
        }
        let connected = self.host.connected_devices();
        self.lock().pages_shown.retain(|(device, _), _| connected.contains(device));
        let Some(app) = self.host.foreground_app() else {
            return 0;
        };
        let mut sent = 0;
        for device_id in &connected {
            if !self.host.input_master_on(device_id) || !config.enabled_for(device_id) {
                continue;
            }
            for pad_id in config.pads_for(device_id) {
                let Some(pad) = config.pad(pad_id).filter(|pad| !pad.app_rules.is_empty()) else {
                    continue;
                };
                let key = (device_id.clone(), pad.id.clone());
                let shown = self.lock().pages_shown.get(&key).cloned();
                let wanted = match pad.app_rules.iter().find(|rule| rule.matches(&app)) {
                    Some(rule) => Some(rule.page.as_str()),
                    // No rule matches any more: back to the first page, if a rule moved it.
                    None => shown.as_ref().and_then(|_| pad.pages.first().map(|page| page.id.as_str())),
                };
                let Some(page) = wanted.and_then(|page_id| pad.pages.iter().find(|page| page.id == page_id)) else {
                    continue;
                };
                if shown.as_deref() == Some(page.id.as_str()) {
                    continue;
                }
                self.lock().pages_shown.insert(key, page.id.clone());
                self.host.send(
                    device_id,
                    &HostActionResultPacket { group: pad.name.clone(), page: page.name.clone(), ..HostActionResultPacket::default() },
                );
                sent += 1;
            }
        }
        sent
    }

    /// From now on presses start by themselves, each on a thread of its own.
    pub fn start_worker(&self) {
        if !self.threaded.swap(true, Ordering::SeqCst) {
            self.dispatch();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The engine of this process
// ---------------------------------------------------------------------------------------------

/// What the command line tool is shown.
pub enum Observed<'a> {
    Received { device_id: &'a str, packet: &'a HostActionPacket },
    Answered { device_id: &'a str, result: &'a HostActionResultPacket },
}

pub type Observer = Box<dyn Fn(Observed<'_>) + Send + Sync>;

static OBSERVER: Mutex<Option<Observer>> = Mutex::new(None);

/// Sets what is told about every `HostAction` received and every `HostActionResult` sent.
pub fn set_observer(observer: Option<Observer>) {
    if let Ok(mut guard) = OBSERVER.lock() {
        *guard = observer;
    }
}

fn observe(event: Observed<'_>) {
    if let Ok(guard) = OBSERVER.lock() {
        if let Some(observer) = guard.as_ref() {
            observer(event);
        }
    }
}

struct RealHost;

impl Host for RealHost {
    fn config(&self) -> MacroConfig {
        crate::macros::config()
    }

    fn input_master_on(&self, device_id: &str) -> bool {
        crate::host_transport::snapshot(device_id).is_some_and(|link| link.input_settings.enable_input)
    }

    fn device_connected(&self, device_id: &str) -> bool {
        crate::host_transport::is_device_connected(device_id)
    }

    fn connected_devices(&self) -> Vec<String> {
        crate::host_transport::snapshots()
            .into_iter()
            .filter(|link| link.state == crate::host_transport::LinkState::Connected)
            .map(|link| link.id)
            .collect()
    }

    fn device_name(&self, device_id: &str) -> Option<String> {
        crate::device_store::get(device_id).map(|record| record.name)
    }

    fn send(&self, device_id: &str, result: &HostActionResultPacket) {
        observe(Observed::Answered { device_id, result });
        let _ = crate::host_transport::send_to(device_id, &crate::protocol::host_action::build_host_action_result_packet(result));
    }

    fn foreground_app(&self) -> Option<ForegroundApp> {
        crate::macro_run::foreground_app()
    }

    fn dry_run(&self) -> bool {
        !crate::input_inject::injection_enabled()
    }
}

static ENGINE: OnceLock<Arc<Engine>> = OnceLock::new();

/// The engine of this process: the saved configuration, the connected devices, the real
/// injectors and process launcher.
pub fn engine() -> &'static Arc<Engine> {
    ENGINE.get_or_init(|| Engine::new(Arc::new(RealHost), Arc::new(crate::macro_run::RealRunner)))
}

/// A `HostAction` arrived from a device. Called on the device's reader thread.
pub fn on_host_action(device_id: &str, packet: HostActionPacket) {
    observe(Observed::Received { device_id, packet: &packet });
    let engine = engine();
    engine.start_worker();
    engine.handle(device_id, &packet, crate::device_store::now_ms());
}

/// Starts the worker and the watch on the app in front (for pads that switch page by app).
pub fn start() {
    engine().start_worker();
    static WATCHING: AtomicBool = AtomicBool::new(false);
    if WATCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new().name("macro-foreground".to_string()).spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_millis(400));
        engine().tick_foreground();
        engine().expire_asking(crate::device_store::now_ms());
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::macros::tests::{button, keys, pad, sample, script};
    use crate::macros::{AppRule, DeviceMacros, Page, Toggle};
    use crate::protocol::host_action::build_host_action_packet;
    use std::time::Duration;

    const NOW: u64 = 1_800_000_000_000;

    /// Stands in for the program: a configuration, a master switch, and what was sent.
    pub(crate) struct FakeHost {
        pub config: Mutex<MacroConfig>,
        pub master_on: AtomicBool,
        pub connected: AtomicBool,
        pub dry_run: AtomicBool,
        pub app: Mutex<Option<ForegroundApp>>,
        pub sent: Mutex<Vec<(String, HostActionResultPacket)>>,
    }

    impl FakeHost {
        pub(crate) fn new(config: MacroConfig) -> Arc<Self> {
            Arc::new(Self {
                config: Mutex::new(config),
                master_on: AtomicBool::new(true),
                connected: AtomicBool::new(true),
                dry_run: AtomicBool::new(false),
                app: Mutex::new(None),
                sent: Mutex::new(Vec::new()),
            })
        }

        fn sent(&self) -> Vec<HostActionResultPacket> {
            self.sent.lock().unwrap().iter().map(|(_, result)| result.clone()).collect()
        }

        fn last(&self) -> HostActionResultPacket {
            self.sent().pop().expect("a result was sent")
        }

        /// `(status, message)` of everything sent, in order.
        fn answers(&self) -> Vec<(u8, String)> {
            self.sent().into_iter().map(|result| (result.status, result.message)).collect()
        }
    }

    impl Host for FakeHost {
        fn config(&self) -> MacroConfig {
            self.config.lock().unwrap().clone()
        }
        fn input_master_on(&self, _device_id: &str) -> bool {
            self.master_on.load(Ordering::SeqCst)
        }
        fn device_connected(&self, _device_id: &str) -> bool {
            self.connected.load(Ordering::SeqCst)
        }
        fn connected_devices(&self) -> Vec<String> {
            if self.connected.load(Ordering::SeqCst) { vec!["dev-a".to_string()] } else { Vec::new() }
        }
        fn device_name(&self, _device_id: &str) -> Option<String> {
            Some("Desk".to_string())
        }
        fn send(&self, device_id: &str, result: &HostActionResultPacket) {
            self.sent.lock().unwrap().push((device_id.to_string(), result.clone()));
        }
        fn foreground_app(&self) -> Option<ForegroundApp> {
            self.app.lock().unwrap().clone()
        }
        fn dry_run(&self) -> bool {
            self.dry_run.load(Ordering::SeqCst)
        }
    }

    /// The step that stands for a program that keeps running: it ends when the runner's
    /// `hold` is let go, or when it is stopped.
    const HELD_MS: u32 = 7_777;

    /// Records the steps it is given instead of carrying them out.
    #[derive(Default)]
    pub(crate) struct FakeRunner {
        pub ran: Arc<Mutex<Vec<String>>>,
        /// A step whose summary contains this fails.
        pub fail_on: Option<String>,
        pub hold: Arc<AtomicBool>,
    }

    impl StepRunner for FakeRunner {
        fn run_step(&self, step: &Step, env: &StepEnv<'_>) -> Result<StepOutput, StepError> {
            let summary = step.summary();
            let program = matches!(step, Step::Script { .. } | Step::Run { .. });
            if self.fail_on.as_ref().is_some_and(|needle| summary.contains(needle.as_str())) {
                return Err(StepError {
                    message: "exit 2: error CS1002".to_string(),
                    output: StepOutput {
                        lines: vec!["error CS1002".to_string()],
                        exit_code: Some(2),
                        command: Some("powershell.exe -File build.ps1".to_string()),
                        ..StepOutput::default()
                    },
                });
            }
            if matches!(step, Step::Delay { ms: HELD_MS }) {
                if let Some(live) = env.live {
                    live(&["working".to_string()]);
                }
                while self.hold.load(Ordering::SeqCst) {
                    if env.cancelled() {
                        return Err("stopped".to_string().into());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            self.ran.lock().unwrap().push(summary);
            Ok(StepOutput {
                note: env.dry_run.then(|| "dry run".to_string()),
                lines: if program { vec!["Build succeeded.".to_string()] } else { Vec::new() },
                exit_code: program.then_some(0),
                command: program.then(|| "powershell.exe -File build.ps1".to_string()),
                summary: program.then(|| "exit 0 in 1.2 s".to_string()),
            })
        }
    }

    fn press(id: &str) -> HostActionPacket {
        HostActionPacket { version: 1, phase: PHASE_PRESS, id: id.to_string() }
    }

    fn setup(config: MacroConfig) -> (Arc<Engine>, Arc<FakeHost>, Arc<Mutex<Vec<String>>>) {
        let host = FakeHost::new(config);
        let ran = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::new(host.clone(), Arc::new(FakeRunner { ran: ran.clone(), ..FakeRunner::default() }));
        (engine, host, ran)
    }

    /// An engine whose `HELD_MS` steps keep running until `hold` is let go, and a
    /// configuration with one such button per rule on the pad every device has.
    fn setup_held() -> (Arc<Engine>, Arc<FakeHost>, Arc<AtomicBool>) {
        let mut config = sample();
        for (id, rule) in [
            ("h-ignore", Concurrency::Ignore),
            ("h-queue", Concurrency::Queue),
            ("h-restart", Concurrency::Restart),
            ("h-parallel", Concurrency::Parallel),
            ("h-other", Concurrency::Ignore),
        ] {
            let mut held = button(id, "Held", vec![Step::Delay { ms: HELD_MS }]);
            held.concurrency = rule;
            config.pads[0].pages[0].buttons.push(held);
        }
        assert_eq!(config.validate(), Vec::new());
        let host = FakeHost::new(config);
        let hold = Arc::new(AtomicBool::new(true));
        let engine = Engine::new(host.clone(), Arc::new(FakeRunner { hold: hold.clone(), ..FakeRunner::default() }));
        (engine, host, hold)
    }

    fn wait_until(what: &str, condition: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !condition() {
            assert!(Instant::now() < deadline, "timed out waiting until {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn running(engine: &Engine) -> usize {
        engine.invocations(0).iter().filter(|entry| entry.outcome == "running").count()
    }

    #[test]
    fn a_press_runs_the_owners_steps_and_is_answered_ok() {
        let (engine, host, ran) = setup(sample());
        assert_eq!(engine.handle("dev-a", &press("copy"), NOW), Handled::Queued(1));
        // Nothing ran on the caller's thread.
        assert!(ran.lock().unwrap().is_empty() && host.sent().is_empty());
        assert!(engine.busy());
        assert!(engine.run_next());
        assert!(!engine.run_next());
        assert_eq!(*ran.lock().unwrap(), vec!["keys Ctrl+C".to_string()]);
        assert_eq!(host.last(), HostActionResultPacket { status: STATUS_OK, id: "copy".into(), ..HostActionResultPacket::default() });
        let log = engine.invocations(0);
        assert_eq!(log.len(), 1);
        assert_eq!((log[0].outcome.as_str(), log[0].label.as_deref(), log[0].pad.as_deref()), ("ok", Some("Copy"), Some("Editing")));
        assert_eq!(log[0].device_name.as_deref(), Some("Desk"));
        assert_eq!(log[0].steps, vec!["keys Ctrl+C".to_string()]);
        assert!(!engine.busy());
    }

    #[test]
    fn permission_is_checked_in_order() {
        let config = sample();
        // Unknown and impossible ids.
        assert_eq!(authorize(&config, "dev-a", true, "nope").unwrap_err(), Refusal::UnknownId);
        assert_eq!(authorize(&config, "dev-a", true, "../x").unwrap_err(), Refusal::UnknownId);
        assert_eq!(authorize(&config, "dev-a", true, "").unwrap_err(), Refusal::UnknownId);
        // Not on a pad of this device (the default pads are ["edit"]).
        assert_eq!(authorize(&config, "dev-a", true, "play").unwrap_err(), Refusal::NotAssigned);
        // Runs a script, and devices may not.
        assert_eq!(authorize(&config, "dev-a", true, "build").unwrap_err(), Refusal::ScriptsOff);
        assert_eq!(authorize(&config, "dev-a", true, "copy").unwrap().button.label, "Copy");
        // The switches come before anything about the id.
        assert_eq!(authorize(&config, "dev-a", false, "copy").unwrap_err(), Refusal::InputOff);
        let off = MacroConfig { enabled: false, ..sample() };
        assert_eq!(authorize(&off, "dev-a", true, "copy").unwrap_err(), Refusal::KindOff);
        assert_eq!(authorize(&off, "dev-a", true, "nope").unwrap_err(), Refusal::KindOff);
        // One device switched on while the default is off, another off while it is on.
        let mut mixed = off.clone();
        mixed.devices.insert("dev-a".into(), DeviceMacros { enabled: Some(true), pads: None });
        assert!(authorize(&mixed, "dev-a", true, "copy").is_ok());
        assert_eq!(authorize(&mixed, "dev-b", true, "copy").unwrap_err(), Refusal::KindOff);
        // Scripts allowed: the script button runs; a device with its own pads gets those only.
        let mut open = MacroConfig { allow_scripts: true, ..sample() };
        assert!(authorize(&open, "dev-a", true, "build").is_ok());
        open.devices.insert("dev-a".into(), DeviceMacros { enabled: None, pads: Some(vec!["media".into()]) });
        assert!(authorize(&open, "dev-a", true, "play").is_ok());
        assert_eq!(authorize(&open, "dev-a", true, "copy").unwrap_err(), Refusal::NotAssigned);
        assert_eq!(Refusal::UnknownId.status(), STATUS_UNKNOWN_ID);
        for refusal in [Refusal::InputOff, Refusal::KindOff, Refusal::NotAssigned, Refusal::ScriptsOff] {
            assert_eq!(refusal.status(), STATUS_NOT_ALLOWED);
            assert!(refusal.message().len() <= MAX_RESULT_MESSAGE_BYTES);
        }
    }

    #[test]
    fn refusals_are_answered_logged_and_run_nothing() {
        let (engine, host, ran) = setup(sample());
        assert_eq!(engine.handle("dev-a", &press("nope"), NOW), Handled::Refused(Refusal::UnknownId));
        assert_eq!(host.last().status, STATUS_UNKNOWN_ID);
        assert_eq!(engine.handle("dev-a", &press("play"), NOW + 1_000), Handled::Refused(Refusal::NotAssigned));
        assert_eq!((host.last().status, host.last().id.as_str()), (STATUS_NOT_ALLOWED, "play"));
        assert_eq!(engine.handle("dev-a", &press("build"), NOW + 2_000), Handled::Refused(Refusal::ScriptsOff));
        assert_eq!(host.last().status, STATUS_NOT_ALLOWED);
        assert!(host.last().message.contains("scripts"));
        host.master_on.store(false, Ordering::SeqCst);
        assert_eq!(engine.handle("dev-a", &press("copy"), NOW + 3_000), Handled::Refused(Refusal::InputOff));
        host.master_on.store(true, Ordering::SeqCst);
        host.config.lock().unwrap().enabled = false;
        assert_eq!(engine.handle("dev-a", &press("copy"), NOW + 4_000), Handled::Refused(Refusal::KindOff));
        // An id that is not one is never echoed back or kept.
        assert_eq!(engine.handle("dev-a", &press("x\n; rm -rf /"), NOW + 5_000), Handled::Refused(Refusal::KindOff));
        assert_eq!(host.last().id, "");
        assert!(!engine.run_next());
        assert!(ran.lock().unwrap().is_empty());
        let log = engine.invocations(0);
        assert_eq!(log.len(), 6);
        assert!(log.iter().all(|entry| entry.outcome == "refused" && !entry.message.is_empty()));
        assert_eq!(log[5].action_id, "(not an id)");
    }

    #[test]
    fn the_same_press_twice_is_one_and_a_flood_is_limited() {
        let (engine, host, _) = setup(sample());
        assert!(matches!(engine.handle("dev-a", &press("copy"), NOW), Handled::Queued(_)));
        // The duplicate gets no answer of its own.
        assert_eq!(engine.handle("dev-a", &press("copy"), NOW + 30), Handled::Ignored);
        assert!(host.sent().is_empty());
        // Still on its way when pressed again later: busy.
        assert_eq!(engine.handle("dev-a", &press("copy"), NOW + 500), Handled::Busy);
        assert_eq!(host.last().status, STATUS_BUSY);
        engine.run_next();
        assert!(matches!(engine.handle("dev-a", &press("copy"), NOW + 1_000), Handled::Queued(_)));
        engine.run_next();

        let mut limiter = Limiter::default();
        let mut accepted = 0;
        for index in 0..200u64 {
            // A different id each time, so only the rate can stop them.
            if limiter.admit("dev-a", &format!("id{index}"), DUPLICATE_WINDOW_MS, NOW + index) == Admission::Accept {
                accepted += 1;
            }
        }
        assert!((30..=36).contains(&accepted), "{accepted}");
        assert_eq!(limiter.admit("dev-a", "again", DUPLICATE_WINDOW_MS, NOW + 200), Admission::Limited);
        // Another device has its own allowance; the first earns its own back with time.
        assert_eq!(limiter.admit("dev-b", "again", DUPLICATE_WINDOW_MS, NOW + 200), Admission::Accept);
        assert_eq!(limiter.admit("dev-a", "again", DUPLICATE_WINDOW_MS, NOW + 2_000), Admission::Accept);
        assert_eq!(limiter.admit("dev-a", "again", DUPLICATE_WINDOW_MS, NOW + 2_050), Admission::Duplicate);
        // Ids that cannot be ids share one slot.
        assert_eq!(limiter.admit("dev-c", "bad id 1", DUPLICATE_WINDOW_MS, NOW), Admission::Accept);
        assert_eq!(limiter.admit("dev-c", "bad id 2", DUPLICATE_WINDOW_MS, NOW + 1), Admission::Duplicate);
    }

    #[test]
    fn the_queue_is_bounded() {
        let mut config = sample();
        config.pads[0].pages[0].buttons = (0..QUEUE_CAPACITY + 1).map(|index| button(&format!("b{index}"), "B", vec![keys("a")])).collect();
        let (engine, host, _) = setup(config);
        for index in 0..QUEUE_CAPACITY {
            assert!(matches!(engine.handle("dev-a", &press(&format!("b{index}")), NOW + index as u64), Handled::Queued(_)));
        }
        // Each press behind the first was told that it waits.
        assert_eq!(host.answers().iter().filter(|(status, message)| *status == STATUS_RUNNING && message == "Waiting its turn").count(), QUEUE_CAPACITY - 1);
        assert_eq!(engine.handle("dev-a", &press(&format!("b{QUEUE_CAPACITY}")), NOW + 100), Handled::Busy);
        assert_eq!(host.last().status, STATUS_BUSY);
        // Stopping answers every waiting press and empties the queue.
        assert_eq!(engine.cancel_all(), QUEUE_CAPACITY);
        assert_eq!(host.sent().iter().filter(|result| result.status == STATUS_FAILED).count(), QUEUE_CAPACITY);
        assert!(!engine.run_next());
        assert!(engine.invocations(0).iter().filter(|entry| entry.outcome == "cancelled").count() == QUEUE_CAPACITY);
    }

    #[test]
    fn a_sequence_runs_in_order_and_stops_at_the_first_failure() {
        let mut config = sample();
        config.allow_scripts = true;
        config.pads[0].pages[0].buttons[1].steps =
            vec![keys("Ctrl+S"), Step::Delay { ms: 50 }, script("dotnet build"), Step::Text { text: "done".into(), char_delay_ms: 0 }];
        let (engine, host, ran) = setup(config.clone());
        engine.handle("dev-a", &press("build"), NOW);
        engine.run_next();
        assert_eq!(*ran.lock().unwrap(), vec!["keys Ctrl+S", "wait 50 ms", "Windows PowerShell 5 script", "type 4 character(s)"]);
        // A button that runs a program says so first, then how it ended.
        assert_eq!(host.answers(), vec![(STATUS_RUNNING, "Running".to_string()), (STATUS_OK, "exit 0 in 1.2 s".to_string())]);
        let entry = &engine.invocations(0)[0];
        assert_eq!(entry.output, vec!["Build succeeded.".to_string()]);
        assert_eq!(entry.commands, vec!["powershell.exe -File build.ps1".to_string()]);
        assert_eq!(entry.exit_code, Some(0));

        let host = FakeHost::new(config);
        let ran = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::new(host.clone(), Arc::new(FakeRunner { ran: ran.clone(), fail_on: Some("script".into()), ..FakeRunner::default() }));
        engine.handle("dev-a", &press("build"), NOW);
        engine.run_next();
        // The step after the failure did not run.
        assert_eq!(*ran.lock().unwrap(), vec!["keys Ctrl+S", "wait 50 ms"]);
        // The device is shown the exit code and the first error line.
        let result = host.last();
        assert_eq!((result.status, result.message.as_str()), (STATUS_FAILED, "exit 2: error CS1002"));
        let entry = &engine.invocations(0)[0];
        assert_eq!(entry.outcome, "failed");
        assert_eq!(entry.message, "Windows PowerShell 5 script: exit 2: error CS1002");
        assert_eq!((entry.exit_code, entry.output.clone()), (Some(2), vec!["error CS1002".to_string()]));
        assert_eq!(entry.steps.last().map(String::as_str), Some("Windows PowerShell 5 script (failed)"));
    }

    #[test]
    fn a_press_while_the_button_runs_follows_the_buttons_rule() {
        // Ignore: the second press is answered busy.
        let (engine, host, hold) = setup_held();
        std::thread::scope(|scope| {
            engine.handle("dev-a", &press("h-ignore"), NOW);
            let first = scope.spawn(|| engine.run_next());
            wait_until("it runs", || running(&engine) == 1);
            assert_eq!(engine.handle("dev-a", &press("h-ignore"), NOW + 1_000), Handled::Busy);
            assert_eq!(host.last(), HostActionResultPacket { status: STATUS_BUSY, id: "h-ignore".into(), message: "It is still running".into(), ..Default::default() });
            // Another button is not held up by it.
            assert!(matches!(engine.handle("dev-a", &press("copy"), NOW + 1_100), Handled::Queued(_)));
            assert!(engine.run_next());
            assert_eq!(host.last().id, "copy");
            hold.store(false, Ordering::SeqCst);
            assert!(first.join().unwrap());
        });
        assert_eq!((host.last().status, host.last().id.as_str()), (STATUS_OK, "h-ignore"));

        // Queue: the second press waits, is told so, and runs after the first.
        let (engine, host, hold) = setup_held();
        std::thread::scope(|scope| {
            engine.handle("dev-a", &press("h-queue"), NOW);
            let first = scope.spawn(|| engine.run_next());
            wait_until("it runs", || running(&engine) == 1);
            assert!(matches!(engine.handle("dev-a", &press("h-queue"), NOW + 1_000), Handled::Queued(_)));
            assert_eq!(host.last(), HostActionResultPacket { status: STATUS_RUNNING, id: "h-queue".into(), message: "Waiting its turn".into(), ..Default::default() });
            assert!(!engine.run_next(), "the same button does not run twice at once");
            hold.store(false, Ordering::SeqCst);
            assert!(first.join().unwrap());
        });
        assert!(engine.run_next());
        assert_eq!(host.answers().iter().filter(|(status, _)| *status == STATUS_OK).count(), 2);

        // Restart: the run in progress is stopped and the button starts again.
        let (engine, host, hold) = setup_held();
        std::thread::scope(|scope| {
            engine.handle("dev-a", &press("h-restart"), NOW);
            let first = scope.spawn(|| engine.run_next());
            wait_until("it runs", || running(&engine) == 1);
            assert!(matches!(engine.handle("dev-a", &press("h-restart"), NOW + 1_000), Handled::Queued(_)));
            assert!(first.join().unwrap());
        });
        assert_eq!(engine.invocations(0)[0].outcome, "cancelled");
        assert_eq!((host.last().status, host.last().message.as_str()), (STATUS_FAILED, "Stopped on the PC"));
        hold.store(false, Ordering::SeqCst);
        assert!(engine.run_next());
        assert_eq!(host.last().status, STATUS_OK);
        assert_eq!(engine.invocations(0)[1].outcome, "ok");

        // Parallel: both run at the same time.
        let (engine, host, hold) = setup_held();
        std::thread::scope(|scope| {
            engine.handle("dev-a", &press("h-parallel"), NOW);
            let first = scope.spawn(|| engine.run_next());
            wait_until("it runs", || running(&engine) == 1);
            assert!(matches!(engine.handle("dev-a", &press("h-parallel"), NOW + 1_000), Handled::Queued(_)));
            let second = scope.spawn(|| engine.run_next());
            wait_until("both run", || running(&engine) == 2);
            assert!(host.sent().is_empty(), "neither was told to wait");
            hold.store(false, Ordering::SeqCst);
            assert!(first.join().unwrap() && second.join().unwrap());
        });
        assert_eq!(host.answers(), vec![(STATUS_OK, String::new()), (STATUS_OK, String::new())]);
    }

    #[test]
    fn buttons_start_by_themselves_run_side_by_side_and_can_be_stopped() {
        let (engine, host, hold) = setup_held();
        engine.start_worker();
        let Handled::Queued(first) = engine.handle("dev-a", &press("h-ignore"), NOW) else { panic!("not queued") };
        let Handled::Queued(second) = engine.handle("dev-a", &press("h-other"), NOW + 1) else { panic!("not queued") };
        wait_until("both run", || running(&engine) == 2);
        // What a running program writes shows while it runs.
        wait_until("output shows", || engine.invocation(first).is_some_and(|entry| entry.output == vec!["working".to_string()]));
        // One is stopped, the other goes on.
        assert!(engine.cancel(first));
        wait_until("the first stopped", || engine.invocation(first).is_some_and(|entry| entry.outcome == "cancelled"));
        assert_eq!(engine.invocation(second).unwrap().outcome, "running");
        hold.store(false, Ordering::SeqCst);
        wait_until("the second ended", || engine.invocation(second).is_some_and(|entry| entry.outcome == "ok"));
        wait_until("nothing runs", || !engine.busy());
        assert!(!engine.cancel(first), "nothing left to stop");
        let by_id = |id: &str| host.sent().into_iter().filter(|result| result.id == id).map(|result| result.status).collect::<Vec<_>>();
        assert_eq!(by_id("h-ignore"), vec![STATUS_FAILED]);
        assert_eq!(by_id("h-other"), vec![STATUS_OK]);
        // Stopping everything stops what runs.
        hold.store(true, Ordering::SeqCst);
        engine.handle("dev-a", &press("h-ignore"), NOW + 5_000);
        wait_until("it runs again", || running(&engine) == 1);
        assert_eq!(engine.cancel_all(), 1);
        wait_until("nothing runs", || !engine.busy());
    }

    #[test]
    fn a_button_that_asks_first_waits_for_the_owners_answer() {
        let mut config = sample();
        config.pads[0].pages[0].buttons[0].confirm = true;
        let (engine, host, ran) = setup(config);
        // Allowed: runs after the answer.
        let Handled::Asking(seq) = engine.handle("dev-a", &press("copy"), NOW) else { panic!("did not ask") };
        assert_eq!(host.last(), HostActionResultPacket { status: STATUS_RUNNING, id: "copy".into(), message: "Waiting for approval on the PC".into(), ..Default::default() });
        assert!(!engine.run_next(), "nothing runs before the answer");
        assert_eq!(engine.asking().iter().map(|entry| (entry.seq, entry.outcome.clone())).collect::<Vec<_>>(), vec![(seq, "asking".to_string())]);
        // Pressed again while it asks: the button's rule holds (ignore: busy).
        assert_eq!(engine.handle("dev-a", &press("copy"), NOW + 1_000), Handled::Busy);
        engine.answer(seq, true).unwrap();
        assert!(engine.asking().is_empty());
        assert!(engine.run_next());
        assert_eq!(*ran.lock().unwrap(), vec!["keys Ctrl+C".to_string()]);
        assert_eq!(host.last().status, STATUS_OK);
        assert!(engine.answer(seq, true).is_err(), "an answer counts once");

        // Declined: answered "not allowed", nothing runs.
        let Handled::Asking(seq) = engine.handle("dev-a", &press("copy"), NOW + 10_000) else { panic!("did not ask") };
        engine.answer(seq, false).unwrap();
        assert_eq!((host.last().status, host.last().message.as_str()), (STATUS_NOT_ALLOWED, "Declined on the PC"));
        assert_eq!(engine.invocation(seq).unwrap().outcome, "declined");

        // Nobody answers: declined when the time is up, not before.
        let Handled::Asking(seq) = engine.handle("dev-a", &press("copy"), NOW + 20_000) else { panic!("did not ask") };
        assert_eq!(engine.expire_asking(NOW + 20_000 + APPROVAL_WAIT_MS - 1), 0);
        assert_eq!(engine.expire_asking(NOW + 20_000 + APPROVAL_WAIT_MS), 1);
        assert_eq!((host.last().status, host.last().message.as_str()), (STATUS_NOT_ALLOWED, "Nobody answered on the PC"));
        assert_eq!(engine.invocation(seq).unwrap().outcome, "declined");

        // The device left while it asked: dropped.
        engine.handle("dev-a", &press("copy"), NOW + 200_000);
        host.connected.store(false, Ordering::SeqCst);
        assert_eq!(engine.expire_asking(NOW + 200_001), 1);
        host.connected.store(true, Ordering::SeqCst);

        // A test from the interface is the owner at the PC: it does not ask.
        engine.test("copy", false, NOW + 300_000).unwrap();
        assert!(engine.run_next());
        assert_eq!(ran.lock().unwrap().len(), 2);
    }

    #[test]
    fn steps_depend_on_the_app_in_front() {
        let mut config = sample();
        config.pads[0].pages[0].buttons[0].steps = vec![Step::IfApp {
            process: "code.exe".into(),
            title_contains: String::new(),
            then: vec![keys("Ctrl+Shift+B")],
            otherwise: vec![keys("F5")],
        }];
        let (engine, host, ran) = setup(config);
        engine.handle("dev-a", &press("copy"), NOW);
        engine.run_next();
        *host.app.lock().unwrap() = Some(ForegroundApp { process: "Code.exe".into(), title: "main.rs".into() });
        engine.handle("dev-a", &press("copy"), NOW + 1_000);
        engine.run_next();
        assert_eq!(*ran.lock().unwrap(), vec!["keys F5", "keys Ctrl+Shift+B"]);
        assert_eq!(engine.invocations(1)[0].steps, vec!["if the app in front is code.exe: yes", "keys Ctrl+Shift+B"]);
    }

    #[test]
    fn a_toggle_alternates_and_reports_its_state() {
        let mut config = sample();
        config.pads[0].pages[0].buttons[0].toggle =
            Some(Toggle { label: "Unmute".into(), icon: String::new(), color: String::new(), steps: vec![keys("Ctrl+U")] });
        let (engine, host, ran) = setup(config);
        for round in 0..3u64 {
            engine.handle("dev-a", &press("copy"), NOW + round * 1_000);
            engine.run_next();
        }
        assert_eq!(*ran.lock().unwrap(), vec!["keys Ctrl+C", "keys Ctrl+U", "keys Ctrl+C"]);
        assert_eq!(host.sent().iter().map(|result| result.state).collect::<Vec<_>>(), vec![STATE_SECOND, STATE_FIRST, STATE_SECOND]);
    }

    #[test]
    fn a_failed_or_dry_toggle_keeps_its_state() {
        let mut config = sample();
        config.pads[0].pages[0].buttons[0].toggle =
            Some(Toggle { label: "Unmute".into(), icon: String::new(), color: String::new(), steps: vec![keys("Ctrl+U")] });
        let (engine, host, ran) = setup(config);
        host.dry_run.store(true, Ordering::SeqCst);
        engine.handle("dev-a", &press("copy"), NOW);
        engine.run_next();
        let result = host.last();
        assert_eq!((result.status, result.state, result.message.as_str()), (STATUS_OK, STATE_FIRST, "Dry run"));
        assert!(engine.invocations(0)[0].dry_run);
        assert_eq!(engine.invocations(0)[0].steps, vec!["keys Ctrl+C (dry run)".to_string()]);
        host.dry_run.store(false, Ordering::SeqCst);
        engine.handle("dev-a", &press("copy"), NOW + 1_000);
        engine.run_next();
        assert_eq!(host.last().state, STATE_SECOND);
        assert_eq!(ran.lock().unwrap().len(), 2);
    }

    #[test]
    fn hold_repeat_only_repeats_buttons_that_repeat() {
        let mut config = sample();
        config.pads[0].pages[0].buttons[0].repeat_ms = Some(100);
        config.pads[0].pages[0].buttons.push(button("once", "Once", vec![keys("a")]));
        let (engine, host, ran) = setup(config);
        let repeat = |id: &str| HostActionPacket { version: 1, phase: PHASE_HOLD_REPEAT, id: id.to_string() };
        assert!(matches!(engine.handle("dev-a", &press("copy"), NOW), Handled::Queued(_)));
        engine.run_next();
        // Sooner than the button repeats: dropped. In time: runs again.
        assert_eq!(engine.handle("dev-a", &repeat("copy"), NOW + 30), Handled::Ignored);
        assert!(matches!(engine.handle("dev-a", &repeat("copy"), NOW + 100), Handled::Queued(_)));
        engine.run_next();
        assert!(matches!(engine.handle("dev-a", &repeat("copy"), NOW + 200), Handled::Queued(_)));
        // The next repeat while the last still waits is dropped without an answer.
        assert_eq!(engine.handle("dev-a", &repeat("copy"), NOW + 300), Handled::Ignored);
        engine.run_next();
        assert_eq!(ran.lock().unwrap().len(), 3);
        // A button that does not repeat ignores repeats; a release never runs anything.
        assert_eq!(engine.handle("dev-a", &repeat("once"), NOW + 1_000), Handled::Ignored);
        assert_eq!(engine.handle("dev-a", &HostActionPacket { version: 1, phase: PHASE_RELEASE, id: "copy".into() }, NOW + 1_001), Handled::Ignored);
        assert_eq!(engine.handle("dev-a", &HostActionPacket { version: 1, phase: 9, id: "copy".into() }, NOW + 1_002), Handled::Ignored);
        assert_eq!(host.sent().len(), 3);
    }

    #[test]
    fn go_to_page_is_sent_with_the_result() {
        let mut config = sample();
        config.pads[0].pages.push(Page { id: "brushes".into(), name: "Brushes".into(), buttons: Vec::new() });
        config.pads[0].pages[0].buttons[0].steps = vec![keys("b"), Step::GoToPage { page: "brushes".into() }];
        let (engine, host, _) = setup(config);
        engine.handle("dev-a", &press("copy"), NOW);
        engine.run_next();
        let result = host.last();
        assert_eq!((result.status, result.group.as_str(), result.page.as_str()), (STATUS_OK, "Editing", "Brushes"));
    }

    #[test]
    fn the_app_in_front_switches_the_page_once() {
        let mut config = sample();
        config.pads[0].pages.push(Page { id: "paint".into(), name: "Paint".into(), buttons: Vec::new() });
        config.pads[0].app_rules = vec![AppRule { process: "krita.exe".into(), title_contains: String::new(), page: "paint".into() }];
        let (engine, host, _) = setup(config);
        // No app known, or one no rule names: nothing is sent.
        assert_eq!(engine.tick_foreground(), 0);
        *host.app.lock().unwrap() = Some(ForegroundApp { process: "explorer.exe".into(), title: String::new() });
        assert_eq!(engine.tick_foreground(), 0);
        *host.app.lock().unwrap() = Some(ForegroundApp { process: "krita.exe".into(), title: "Untitled".into() });
        assert_eq!(engine.tick_foreground(), 1);
        assert_eq!(host.last(), HostActionResultPacket { group: "Editing".into(), page: "Paint".into(), ..HostActionResultPacket::default() });
        assert_eq!(engine.tick_foreground(), 0, "the same page is not sent again");
        // Another app in front: back to the first page.
        *host.app.lock().unwrap() = Some(ForegroundApp { process: "explorer.exe".into(), title: String::new() });
        assert_eq!(engine.tick_foreground(), 1);
        assert_eq!(host.last().page, "Main");
        // A device whose macros are off is not told anything.
        *host.app.lock().unwrap() = Some(ForegroundApp { process: "krita.exe".into(), title: String::new() });
        host.config.lock().unwrap().enabled = false;
        assert_eq!(engine.tick_foreground(), 0);
    }

    #[test]
    fn a_test_from_the_interface_asks_before_running_scripts_and_answers_no_device() {
        let (engine, host, ran) = setup(sample());
        // Works for a pad no device has, and with the device switches off.
        host.config.lock().unwrap().enabled = false;
        let seq = engine.test("play", false, NOW).unwrap();
        engine.run_next();
        assert_eq!(engine.invocation(seq).unwrap().outcome, "ok");
        assert_eq!(engine.invocation(seq).unwrap().phase, "test");
        assert!(engine.test("build", false, NOW).unwrap_err().contains("Confirm"));
        let seq = engine.test("build", true, NOW).unwrap();
        // Tested again before it ran: the button's rule holds.
        assert!(engine.test("build", true, NOW).unwrap_err().contains("still running"));
        engine.run_next();
        assert_eq!(engine.invocation(seq).unwrap().output, vec!["Build succeeded.".to_string()]);
        assert_eq!(engine.invocation(seq).unwrap().message, "exit 0 in 1.2 s");
        assert!(engine.test("nope", true, NOW).is_err());
        assert_eq!(ran.lock().unwrap().len(), 2);
        assert!(host.sent().is_empty());
    }

    #[test]
    fn a_device_that_left_gets_nothing_run() {
        let (engine, host, ran) = setup(sample());
        engine.handle("dev-a", &press("copy"), NOW);
        host.connected.store(false, Ordering::SeqCst);
        engine.run_next();
        assert!(ran.lock().unwrap().is_empty());
        assert_eq!(engine.invocations(0)[0].outcome, "failed");
        assert!(engine.invocations(0)[0].message.contains("disconnected"));
    }

    #[test]
    fn the_log_is_bounded() {
        let (engine, _, _) = setup(sample());
        for index in 0..(LOG_CAPACITY as u64 + 50) {
            engine.handle("dev-a", &press("nope"), NOW + index * 1_000);
        }
        let log = engine.invocations(0);
        assert_eq!(log.len(), LOG_CAPACITY);
        assert_eq!(log.last().unwrap().seq, LOG_CAPACITY as u64 + 50);
        assert_eq!(engine.invocations(LOG_CAPACITY as u64 + 49).len(), 1);
        engine.clear_invocations();
        assert!(engine.invocations(0).is_empty());
    }

    /// A simulated device on a real socket: the host connects, the device presses buttons with
    /// `HostAction`, and reads what the host answers through the same parser the device
    /// stand-in uses for everything else. Runs through the real transport, dispatch and
    /// engine of this process; the buttons only wait, so nothing is pressed or started.
    #[test]
    fn loopback_a_simulated_device_presses_buttons_and_gets_results() {
        use crate::host_transport::{self, ConnectOptions, Endpoint};
        use crate::protocol::client_sim::{capabilities_wire_bytes, host_action_wire_bytes, ClientSim, SimPacket};
        use crate::protocol::device::CAP_FLAG_HOST_ACTIONS;
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let device_id = "macro-loopback-device";
        let mut config = MacroConfig {
            enabled: true,
            default_pads: vec!["loop".into()],
            pads: vec![
                pad(
                    "loop",
                    "Loop",
                    vec![
                        button("wait-a-bit", "Wait", vec![Step::Delay { ms: 5 }]),
                        button("runs-script", "Script", vec![script("exit 0")]),
                        button("asks-first", "Asks", vec![Step::Delay { ms: 5 }]),
                    ],
                ),
                pad("other", "Other", vec![button("elsewhere", "Elsewhere", vec![Step::Delay { ms: 5 }])]),
            ],
            ..MacroConfig::default()
        };
        config.pads[0].pages[0].buttons[0].toggle =
            Some(Toggle { label: "Waiting".into(), icon: String::new(), color: String::new(), steps: vec![Step::Delay { ms: 5 }] });
        config.pads[0].pages[0].buttons[2].confirm = true;
        assert_eq!(config.validate(), Vec::new());
        crate::macros::set_config_unsaved(config);

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let device = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
            let mut sim = ClientSim::new();
            let mut results = Vec::new();
            let mut host_flags = None;
            let read = |socket: &mut std::net::TcpStream, sim: &mut ClientSim, results: &mut Vec<HostActionResultPacket>, host_flags: &mut Option<u32>| {
                let mut buffer = [0u8; 4096];
                if let Ok(count) = socket.read(&mut buffer) {
                    for packet in sim.feed(&buffer[..count]) {
                        match packet {
                            SimPacket::HostActionResult(result) => results.push(result),
                            SimPacket::Capabilities { flags, .. } => *host_flags = Some(flags),
                            _ => {}
                        }
                    }
                }
            };
            socket.write_all(&capabilities_wire_bytes(0b1)).unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            while host_flags.is_none() && Instant::now() < deadline {
                read(&mut socket, &mut sim, &mut results, &mut host_flags);
            }
            // A device presses only when the host said it takes host actions.
            let flags = host_flags.expect("the host sent its capabilities");
            assert_ne!(flags & CAP_FLAG_HOST_ACTIONS, 0);
            for id in ["wait-a-bit", "no-such-button", "elsewhere", "runs-script", "asks-first"] {
                socket.write_all(&host_action_wire_bytes(PHASE_PRESS, id)).unwrap();
                let wanted = results.len() + 1;
                while results.len() < wanted && Instant::now() < deadline {
                    read(&mut socket, &mut sim, &mut results, &mut host_flags);
                }
            }
            // The owner declines the one that asked; the device is told.
            let asked = engine().asking().into_iter().find(|entry| entry.action_id == "asks-first").expect("it asks");
            engine().answer(asked.seq, false).unwrap();
            while results.len() < 6 && Instant::now() < deadline {
                read(&mut socket, &mut sim, &mut results, &mut host_flags);
            }
            // A release is not answered.
            socket.write_all(&host_action_wire_bytes(PHASE_RELEASE, "wait-a-bit")).unwrap();
            read(&mut socket, &mut sim, &mut results, &mut host_flags);
            results
        });

        host_transport::connect_endpoint(device_id, Endpoint::Tcp { host: "127.0.0.1".into(), port }, ConnectOptions::default()).unwrap();
        let results = device.join().unwrap();
        let _ = host_transport::disconnect_device(device_id);
        crate::macros::set_config_unsaved(MacroConfig::default());

        let seen: Vec<(u8, &str)> = results.iter().map(|result| (result.status, result.id.as_str())).collect();
        assert_eq!(
            seen,
            vec![
                (STATUS_OK, "wait-a-bit"),
                (STATUS_UNKNOWN_ID, "no-such-button"),
                (STATUS_NOT_ALLOWED, "elsewhere"),
                (STATUS_NOT_ALLOWED, "runs-script"),
                (STATUS_RUNNING, "asks-first"),
                (STATUS_NOT_ALLOWED, "asks-first"),
            ]
        );
        assert_eq!(results[0].state, STATE_SECOND, "the toggle is in its second state after one press");
        assert!(results[3].message.contains("scripts"));
        assert_eq!(results[5].message, "Declined on the PC");
        let log = engine().invocations(0);
        assert!(log.iter().any(|entry| entry.device_id.as_deref() == Some(device_id) && entry.action_id == "wait-a-bit" && entry.outcome == "ok"));
        // The bytes a device sends for a press are the documented ones.
        assert_eq!(build_host_action_packet(PHASE_PRESS, "ab"), vec![28, 1, 0, 2, b'a', b'b']);
    }
}
