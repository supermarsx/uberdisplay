//! Runs host-defined buttons when a device presses them.
//!
//! A device sends `HostAction` with nothing but an id. `Engine::handle` looks the id up in
//! the owner's configuration and decides, without doing any work on the transport thread:
//!
//! 1. is remote input on for the device, and its "Macros / host actions" kind;
//! 2. does the id name a button, and is that button on a pad assigned to this device;
//! 3. when the button runs a program or a script: is "Allow devices to run scripts on this
//!    PC" on;
//! 4. is the device pressing faster than is plausible, or the same press arriving twice.
//!
//! What passes is queued for one worker, which carries the steps out in order, one button at
//! a time (two key sequences at once would mix their keys). Every press and its outcome goes
//! to the invocation list and the event log, and the device is answered with
//! `HostActionResult`.
//!
//! `Host` and `StepRunner` are what the engine needs from the rest of the program; tests give
//! it stand-ins, so no key is pressed and nothing is started by them.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use serde::Serialize;

use crate::event_log;
use crate::macros::{Button, ForegroundApp, Located, MacroConfig, Pad, Step};
use crate::protocol::host_action::{
    is_valid_action_id, phase_name, HostActionPacket, HostActionResultPacket, MAX_RESULT_MESSAGE_BYTES, PHASE_HOLD_REPEAT, PHASE_PRESS,
    PHASE_RELEASE, STATE_FIRST, STATE_NONE, STATE_SECOND, STATUS_BUSY, STATUS_FAILED, STATUS_NOT_ALLOWED, STATUS_OK, STATUS_UNKNOWN_ID,
};

/// Presses waiting for the worker. One more is answered "busy".
pub const QUEUE_CAPACITY: usize = 16;
/// Invocations kept for the interface.
pub const LOG_CAPACITY: usize = 200;
/// The same button pressed again sooner than this is the same press arriving twice.
pub const DUPLICATE_WINDOW_MS: u64 = 120;
/// Presses a device may send in a burst, and how many it earns back per second.
pub const RATE_BURST: f64 = 30.0;
pub const RATE_PER_SECOND: f64 = 25.0;

// ---------------------------------------------------------------------------------------------
// What the engine needs from outside
// ---------------------------------------------------------------------------------------------

/// What a step runner is told about the press it works for.
pub struct StepEnv<'a> {
    /// Set when the owner stops running macros; a runner gives up as soon as it can.
    pub cancel: &'a AtomicBool,
    /// Nothing is to be injected or started; say what would have happened.
    pub dry_run: bool,
    pub action_id: &'a str,
    /// Registry id of the device that pressed; `None` for a test from the interface.
    pub device_id: Option<&'a str>,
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
}

/// Carries out one step. `IfApp` and `GoToPage` never reach it: the engine handles those.
pub trait StepRunner: Send {
    fn run_step(&mut self, step: &Step, env: &StepEnv<'_>) -> Result<StepOutput, String>;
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
            Refusal::ScriptsOff => "Running scripts from devices is off on the PC",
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
    /// `press` or `hold-repeat`.
    pub phase: String,
    /// `queued`, `running`, `ok`, `failed`, `refused`, `busy` or `cancelled`.
    pub outcome: String,
    /// Why, in words: the refusal, the failure, or a remark such as "dry run".
    pub message: String,
    /// What was carried out, one entry per step.
    pub steps: Vec<String>,
    /// The last output lines of programs and scripts.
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
}

#[derive(Default)]
struct State {
    limiter: Limiter,
    queue: VecDeque<Job>,
    /// `(device, action id)` of the job the worker is on.
    running: Option<(Option<String>, String, Arc<AtomicBool>)>,
    /// Toggle buttons that are in their second state.
    toggled: HashMap<String, bool>,
    /// The page each device was last told to show, per pad: `(device, pad id) -> page id`.
    pages_shown: HashMap<(String, String), String>,
    log: VecDeque<Invocation>,
    next_seq: u64,
}

/// What `handle` did with a press. For tests and the command line tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handled {
    Queued(u64),
    Refused(Refusal),
    Busy,
    /// Dropped without an answer: a release, a duplicate, or a repeat for a button that does
    /// not repeat.
    Ignored,
}

pub struct Engine {
    host: Arc<dyn Host>,
    runner: Mutex<Box<dyn StepRunner>>,
    state: Mutex<State>,
    wake: Condvar,
    worker_started: AtomicBool,
}

fn cut_message(text: &str) -> String {
    let one_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    crate::protocol::device::truncate_utf8(&one_line, MAX_RESULT_MESSAGE_BYTES).to_string()
}

impl Engine {
    pub fn new(host: Arc<dyn Host>, runner: Box<dyn StepRunner>) -> Arc<Self> {
        Arc::new(Self {
            host,
            runner: Mutex::new(runner),
            state: Mutex::new(State { next_seq: 1, ..State::default() }),
            wake: Condvar::new(),
            worker_started: AtomicBool::new(false),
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
        invocation.label = Some(located.button.label.clone());
        invocation.pad = Some(located.pad.name.clone());

        if packet.phase == PHASE_HOLD_REPEAT && located.button.repeat_ms.is_none() {
            return Handled::Ignored;
        }
        let device = Some(device_id.to_string());
        let already = state.running.as_ref().is_some_and(|(by, id, _)| *by == device && *id == packet.id)
            || state.queue.iter().any(|job| job.device_id == device && job.button.id == packet.id);
        if already || state.queue.len() >= QUEUE_CAPACITY {
            if packet.phase == PHASE_HOLD_REPEAT {
                // The repeat before it is still on its way; the next one will do.
                return Handled::Ignored;
            }
            invocation.outcome = "busy".to_string();
            invocation.message = if already { "It is still running" } else { "Too many buttons are waiting" }.to_string();
            let message = invocation.message.clone();
            Self::record(&mut state, invocation);
            drop(state);
            self.reply(device_id, STATUS_BUSY, &packet.id, &message);
            return Handled::Busy;
        }

        invocation.outcome = "queued".to_string();
        Self::record(&mut state, invocation);
        state.queue.push_back(Job {
            seq,
            device_id: device,
            button: located.button.clone(),
            pad: located.pad.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
        });
        drop(state);
        self.wake.notify_one();
        Handled::Queued(seq)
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
        });
        drop(state);
        self.wake.notify_one();
        Ok(seq)
    }

    fn run_steps(
        &self,
        steps: &[Step],
        env: &StepEnv<'_>,
        runner: &mut dyn StepRunner,
        done: &mut Vec<String>,
        output: &mut Vec<String>,
        page: &mut Option<String>,
    ) -> Result<(), String> {
        for step in steps {
            if env.cancelled() {
                return Err("Stopped".to_string());
            }
            if let Some(device_id) = env.device_id {
                if !self.host.device_connected(device_id) {
                    return Err("The device disconnected".to_string());
                }
            }
            match step {
                Step::IfApp { process, title_contains, then, otherwise } => {
                    let matched = self
                        .host
                        .foreground_app()
                        .is_some_and(|app| crate::macros::app_matches(process, title_contains, &app));
                    done.push(format!("{}: {}", step.summary(), if matched { "yes" } else { "no" }));
                    self.run_steps(if matched { then } else { otherwise }, env, runner, done, output, page)?;
                }
                Step::GoToPage { page: target } => {
                    done.push(step.summary());
                    *page = Some(target.clone());
                }
                other => {
                    let result = runner.run_step(other, env).map_err(|error| format!("{}: {error}", other.summary()))?;
                    done.push(match &result.note {
                        Some(note) => format!("{} ({note})", other.summary()),
                        None => other.summary(),
                    });
                    output.extend(result.lines);
                }
            }
        }
        Ok(())
    }

    /// Takes the next waiting press and carries it out. Returns `false` when none waits.
    pub fn run_next(&self) -> bool {
        let (job, second_state) = {
            let mut state = self.lock();
            let Some(job) = state.queue.pop_front() else {
                return false;
            };
            state.running = Some((job.device_id.clone(), job.button.id.clone(), job.cancel.clone()));
            let second_state = job.button.toggle.is_some() && state.toggled.get(&job.button.id).copied().unwrap_or(false);
            if let Some(entry) = state.log.iter_mut().find(|entry| entry.seq == job.seq) {
                entry.outcome = "running".to_string();
            }
            (job, second_state)
        };

        let started = Instant::now();
        let dry_run = self.host.dry_run();
        let steps: &[Step] = match (&job.button.toggle, second_state) {
            (Some(toggle), true) => &toggle.steps,
            _ => &job.button.steps,
        };
        let env = StepEnv {
            cancel: &job.cancel,
            dry_run,
            action_id: &job.button.id,
            device_id: job.device_id.as_deref(),
        };
        let mut done = Vec::new();
        let mut output = Vec::new();
        let mut page = None;
        let result = {
            let mut runner = self.runner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            self.run_steps(steps, &env, runner.as_mut(), &mut done, &mut output, &mut page)
        };
        let duration_ms = started.elapsed().as_millis() as u64;
        let cancelled = job.cancel.load(Ordering::SeqCst);

        let (outcome, message) = match &result {
            Ok(()) if dry_run => ("ok", "Dry run: nothing was pressed or started".to_string()),
            Ok(()) => ("ok", String::new()),
            Err(_) if cancelled => ("cancelled", "Stopped on the PC".to_string()),
            Err(error) => ("failed", error.clone()),
        };

        let mut toggle_state = STATE_NONE;
        {
            let mut state = self.lock();
            state.running = None;
            if job.button.toggle.is_some() {
                // The state only changes when the steps really ran.
                let now_second = if result.is_ok() && !dry_run { !second_state } else { second_state };
                state.toggled.insert(job.button.id.clone(), now_second);
                toggle_state = if now_second { STATE_SECOND } else { STATE_FIRST };
            }
            if let Some(entry) = state.log.iter_mut().find(|entry| entry.seq == job.seq) {
                entry.outcome = outcome.to_string();
                entry.message = message.clone();
                entry.steps = done.clone();
                entry.output = output.clone();
                entry.duration_ms = duration_ms;
                entry.dry_run = dry_run;
            }
        }

        let page_name = page
            .as_ref()
            .and_then(|page_id| job.pad.pages.iter().find(|candidate| candidate.id == *page_id))
            .map(|found| found.name.clone());
        if let Some(device_id) = job.device_id.as_deref() {
            if let (Some(page_id), true) = (&page, result.is_ok()) {
                self.lock().pages_shown.insert((device_id.to_string(), job.pad.id.clone()), page_id.clone());
            }
            self.host.send(
                device_id,
                &HostActionResultPacket {
                    status: if result.is_ok() { STATUS_OK } else { STATUS_FAILED },
                    id: job.button.id.clone(),
                    message: cut_message(if result.is_ok() && dry_run { "Dry run" } else { &message }),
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
            "{who} \"{}\" ({}, pad {}): {outcome}{} after {duration_ms} ms. Steps: {}.{}",
            job.button.label,
            job.button.id,
            job.pad.name,
            if message.is_empty() { String::new() } else { format!(" ({message})") },
            if done.is_empty() { "none".to_string() } else { done.join("; ") },
            if output.is_empty() { String::new() } else { format!(" Output: {}", output.join(" | ")) },
        );
        match outcome {
            "ok" => event_log::info(job.device_id.as_deref(), "macro.run", text),
            "cancelled" => event_log::warning(job.device_id.as_deref(), "macro.cancelled", text),
            _ => event_log::error(job.device_id.as_deref(), "macro.failed", text),
        }
        true
    }

    /// Stops the button that is running and drops the ones that wait. Returns how many that
    /// were.
    pub fn cancel_all(&self) -> usize {
        let (dropped, running) = {
            let mut state = self.lock();
            let dropped: Vec<Job> = state.queue.drain(..).collect();
            for job in &dropped {
                if let Some(entry) = state.log.iter_mut().find(|entry| entry.seq == job.seq) {
                    entry.outcome = "cancelled".to_string();
                    entry.message = "Stopped on the PC before it started".to_string();
                }
            }
            let running = state.running.as_ref().map(|(_, _, cancel)| cancel.clone());
            (dropped, running)
        };
        for job in &dropped {
            if let Some(device_id) = job.device_id.as_deref() {
                self.reply(device_id, STATUS_FAILED, &job.button.id, "Stopped on the PC");
            }
        }
        let was_running = running.is_some();
        if let Some(cancel) = running {
            cancel.store(true, Ordering::SeqCst);
        }
        let count = dropped.len() + usize::from(was_running);
        if count > 0 {
            event_log::warning(None, "macro.stopped", format!("The owner stopped {count} running or waiting host button(s)."));
        }
        count
    }

    /// Something is running or waiting.
    pub fn busy(&self) -> bool {
        let state = self.lock();
        state.running.is_some() || !state.queue.is_empty()
    }

    /// The invocations newer than `after_seq`, oldest first.
    pub fn invocations(&self, after_seq: u64) -> Vec<Invocation> {
        self.lock().log.iter().filter(|entry| entry.seq > after_seq).cloned().collect()
    }

    pub fn invocation(&self, seq: u64) -> Option<Invocation> {
        self.lock().log.iter().find(|entry| entry.seq == seq).cloned()
    }

    pub fn clear_invocations(&self) {
        self.lock().log.clear();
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

    /// Starts the worker thread, once.
    pub fn start_worker(self: &Arc<Self>) {
        if self.worker_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let engine = Arc::clone(self);
        let spawned = std::thread::Builder::new().name("macro-worker".to_string()).spawn(move || loop {
            {
                let mut state = engine.lock();
                while state.queue.is_empty() {
                    state = engine.wake.wait(state).unwrap_or_else(|poisoned| poisoned.into_inner());
                }
            }
            // A step that panics must not take the worker with it.
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.run_next()));
            if outcome.is_err() {
                engine.lock().running = None;
                event_log::error(None, "macro.failed", "A host button stopped unexpectedly while it ran.");
            }
        });
        if spawned.is_err() {
            self.worker_started.store(false, Ordering::SeqCst);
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
    ENGINE.get_or_init(|| Engine::new(Arc::new(RealHost), Box::new(crate::macro_run::RealRunner::default())))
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
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::macros::tests::{button, keys, pad, sample, script};
    use crate::macros::{AppRule, DeviceMacros, Page, Toggle};
    use crate::protocol::host_action::build_host_action_packet;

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

    /// Records the steps it is given instead of carrying them out.
    #[derive(Default)]
    pub(crate) struct FakeRunner {
        pub ran: Arc<Mutex<Vec<String>>>,
        /// A step whose summary contains this fails.
        pub fail_on: Option<String>,
    }

    impl StepRunner for FakeRunner {
        fn run_step(&mut self, step: &Step, env: &StepEnv<'_>) -> Result<StepOutput, String> {
            let summary = step.summary();
            if self.fail_on.as_ref().is_some_and(|needle| summary.contains(needle.as_str())) {
                return Err("exit code 2".to_string());
            }
            self.ran.lock().unwrap().push(summary);
            Ok(StepOutput {
                note: env.dry_run.then(|| "dry run".to_string()),
                lines: if matches!(step, Step::Script { .. }) { vec!["Build succeeded.".to_string()] } else { Vec::new() },
            })
        }
    }

    fn press(id: &str) -> HostActionPacket {
        HostActionPacket { version: 1, phase: PHASE_PRESS, id: id.to_string() }
    }

    fn setup(config: MacroConfig) -> (Arc<Engine>, Arc<FakeHost>, Arc<Mutex<Vec<String>>>) {
        let host = FakeHost::new(config);
        let ran = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::new(host.clone(), Box::new(FakeRunner { ran: ran.clone(), fail_on: None }));
        (engine, host, ran)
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
        // Still running when pressed again later: busy.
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
        assert_eq!(*ran.lock().unwrap(), vec!["keys Ctrl+S", "wait 50 ms", "PowerShell script", "type 4 character(s)"]);
        assert_eq!(host.last().status, STATUS_OK);
        assert_eq!(engine.invocations(0)[0].output, vec!["Build succeeded.".to_string()]);

        let host = FakeHost::new(config);
        let ran = Arc::new(Mutex::new(Vec::new()));
        let engine = Engine::new(host.clone(), Box::new(FakeRunner { ran: ran.clone(), fail_on: Some("script".into()) }));
        engine.handle("dev-a", &press("build"), NOW);
        engine.run_next();
        // The step after the failure did not run.
        assert_eq!(*ran.lock().unwrap(), vec!["keys Ctrl+S", "wait 50 ms"]);
        let result = host.last();
        assert_eq!(result.status, STATUS_FAILED);
        assert_eq!(result.message, "PowerShell script: exit code 2");
        assert_eq!(engine.invocations(0)[0].outcome, "failed");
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
        engine.run_next();
        assert_eq!(engine.invocation(seq).unwrap().output, vec!["Build succeeded.".to_string()]);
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
        use std::time::Duration;

        let device_id = "macro-loopback-device";
        let mut config = MacroConfig {
            enabled: true,
            default_pads: vec!["loop".into()],
            pads: vec![
                pad("loop", "Loop", vec![button("wait-a-bit", "Wait", vec![Step::Delay { ms: 5 }]), button("runs-script", "Script", vec![script("exit 0")])]),
                pad("other", "Other", vec![button("elsewhere", "Elsewhere", vec![Step::Delay { ms: 5 }])]),
            ],
            ..MacroConfig::default()
        };
        config.pads[0].pages[0].buttons[0].toggle =
            Some(Toggle { label: "Waiting".into(), icon: String::new(), color: String::new(), steps: vec![Step::Delay { ms: 5 }] });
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
            let deadline = Instant::now() + Duration::from_secs(5);
            while host_flags.is_none() && Instant::now() < deadline {
                read(&mut socket, &mut sim, &mut results, &mut host_flags);
            }
            // A device presses only when the host said it takes host actions.
            let flags = host_flags.expect("the host sent its capabilities");
            assert_ne!(flags & CAP_FLAG_HOST_ACTIONS, 0);
            for id in ["wait-a-bit", "no-such-button", "elsewhere", "runs-script"] {
                socket.write_all(&host_action_wire_bytes(PHASE_PRESS, id)).unwrap();
                let wanted = results.len() + 1;
                while results.len() < wanted && Instant::now() < deadline {
                    read(&mut socket, &mut sim, &mut results, &mut host_flags);
                }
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
            ]
        );
        assert_eq!(results[0].state, STATE_SECOND, "the toggle is in its second state after one press");
        assert!(results[3].message.contains("scripts"));
        let log = engine().invocations(0);
        assert!(log.iter().any(|entry| entry.device_id.as_deref() == Some(device_id) && entry.action_id == "wait-a-bit" && entry.outcome == "ok"));
        // The bytes a device sends for a press are the documented ones.
        assert_eq!(build_host_action_packet(PHASE_PRESS, "ab"), vec![28, 1, 0, 2, b'a', b'b']);
    }
}
