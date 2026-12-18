//! Mouse / touchpad input from a device in its "Touchpad" mode: packet type 27 `MouseEvent`.
//!
//! The packet carries the full button state and relative counts. What to send to Windows is
//! worked out by a pure state machine (`MouseState`), so button diffing, the release of what
//! a device still holds and wheel accumulation are tested without injecting anything. The
//! Windows calls (`SendInput`) are only reached when injection is enabled for the process.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::input_config::InputSettings;
use crate::input_inject::InputSource;
use crate::pointer_inject::{IgnoreReason, Injection};
use crate::protocol::packets::PacketError;

pub const TYPE_MOUSE_EVENT: u8 = 27;
pub const MOUSE_EVENT_VERSION: u8 = 1;
/// Payload length of version 1, after the `data_type` byte.
pub const MOUSE_EVENT_LEN: usize = 11;

pub const BUTTON_LEFT: u8 = 1 << 0;
pub const BUTTON_RIGHT: u8 = 1 << 1;
pub const BUTTON_MIDDLE: u8 = 1 << 2;
pub const BUTTON_BACK: u8 = 1 << 3;
pub const BUTTON_FORWARD: u8 = 1 << 4;
const BUTTONS: [u8; 5] = [BUTTON_LEFT, BUTTON_RIGHT, BUTTON_MIDDLE, BUTTON_BACK, BUTTON_FORWARD];
/// `flags` bit 0: the wheel values are precise (a touchpad), not whole notches.
pub const FLAG_PRECISE_SCROLL: u8 = 1 << 0;
/// One wheel notch.
pub const WHEEL_NOTCH: i32 = 120;

/// `MouseEvent` (Client -> Host), little-endian: `u8 version; u8 buttons; i16 dx; i16 dy;
/// i16 wheelV; i16 wheelH; u8 flags`. `buttons` is the full current state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MouseEventPacket {
    pub version: u8,
    pub buttons: u8,
    pub dx: i16,
    pub dy: i16,
    pub wheel_v: i16,
    pub wheel_h: i16,
    pub flags: u8,
}

/// Parses the payload after the `data_type` byte. A longer payload and a higher version are
/// accepted: the fields of version 1 are read and the rest is ignored.
pub fn parse_mouse_event(payload: &[u8]) -> Result<MouseEventPacket, PacketError> {
    if payload.len() < MOUSE_EVENT_LEN {
        return Err(PacketError::PayloadTooShort);
    }
    let i16_at = |at: usize| i16::from_le_bytes([payload[at], payload[at + 1]]);
    Ok(MouseEventPacket {
        version: payload[0],
        buttons: payload[1],
        dx: i16_at(2),
        dy: i16_at(4),
        wheel_v: i16_at(6),
        wheel_h: i16_at(8),
        flags: payload[10],
    })
}

/// The packet with its `data_type` byte, as the device sends it.
pub fn build_mouse_event_packet(packet: &MouseEventPacket) -> Vec<u8> {
    let mut out = vec![TYPE_MOUSE_EVENT, packet.version, packet.buttons];
    for value in [packet.dx, packet.dy, packet.wheel_v, packet.wheel_h] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.push(packet.flags);
    out
}

/// One thing to send to Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseAction {
    /// Relative motion in counts. `accelerated`: let Windows apply its pointer acceleration.
    Move { dx: i32, dy: i32, accelerated: bool },
    /// One of the `BUTTON_*` bits going down or up.
    Button { button: u8, down: bool },
    /// Vertical wheel, 120 a notch, positive away from the user.
    Wheel(i32),
    /// Horizontal wheel, 120 a notch, positive to the right.
    HWheel(i32),
}

#[derive(Debug, Default, Clone, Copy)]
struct SourceState {
    /// Buttons this device holds down on the host, after swapping.
    held: u8,
    /// Motion and wheel not sent yet: the fractions left over by the multipliers, and for a
    /// wheel that is not precise the part of a notch collected so far.
    move_x: f32,
    move_y: f32,
    wheel_v: f32,
    wheel_h: f32,
}

/// What each device holds and has accumulated. Pure: it only says what to send.
#[derive(Debug, Default)]
pub struct MouseState {
    sources: HashMap<InputSource, SourceState>,
}

fn swap_buttons(buttons: u8) -> u8 {
    let left = buttons & BUTTON_LEFT != 0;
    let right = buttons & BUTTON_RIGHT != 0;
    (buttons & !(BUTTON_LEFT | BUTTON_RIGHT))
        | if left { BUTTON_RIGHT } else { 0 }
        | if right { BUTTON_LEFT } else { 0 }
}

/// Takes what can be sent out of an accumulator: whole counts, or with `step` whole steps.
fn take(accumulator: &mut f32, step: i32) -> i32 {
    if !accumulator.is_finite() {
        *accumulator = 0.0;
        return 0;
    }
    let whole = (*accumulator / step as f32).trunc() as i32 * step;
    *accumulator -= whole as f32;
    whole
}

impl MouseState {
    /// The actions for one packet of `source`, by that device's settings: button changes
    /// first (derived from the state mask), then motion, then the wheels.
    pub fn plan(&mut self, source: InputSource, packet: &MouseEventPacket, settings: &InputSettings) -> Vec<MouseAction> {
        let state = self.sources.entry(source).or_default();
        let mut actions = Vec::new();
        let wanted = (if settings.mouse_swap_buttons { swap_buttons(packet.buttons) } else { packet.buttons })
            & BUTTONS.iter().fold(0, |all, bit| all | bit);
        for button in BUTTONS {
            let (was, is) = (state.held & button != 0, wanted & button != 0);
            if was != is {
                actions.push(MouseAction::Button { button, down: is });
            }
        }
        state.held = wanted;

        state.move_x += packet.dx as f32 * settings.mouse_speed;
        state.move_y += packet.dy as f32 * settings.mouse_speed;
        let (dx, dy) = (take(&mut state.move_x, 1), take(&mut state.move_y, 1));
        if dx != 0 || dy != 0 {
            actions.push(MouseAction::Move { dx, dy, accelerated: settings.mouse_acceleration });
        }

        // A precise wheel is passed on in the counts it has; any other only in whole notches,
        // with the rest kept for the next packet.
        let step = if packet.flags & FLAG_PRECISE_SCROLL != 0 { 1 } else { WHEEL_NOTCH };
        state.wheel_v += packet.wheel_v as f32 * settings.scroll_speed;
        state.wheel_h += packet.wheel_h as f32 * settings.scroll_speed;
        let (vertical, horizontal) = (take(&mut state.wheel_v, step), take(&mut state.wheel_h, step));
        if vertical != 0 {
            actions.push(MouseAction::Wheel(vertical));
        }
        if horizontal != 0 {
            actions.push(MouseAction::HWheel(horizontal));
        }
        actions
    }

    /// Releases every button `source` holds and forgets what it accumulated. Call when the
    /// device disconnects or its mouse input is switched off.
    pub fn release(&mut self, source: InputSource) -> Vec<MouseAction> {
        let Some(state) = self.sources.remove(&source) else {
            return Vec::new();
        };
        BUTTONS
            .into_iter()
            .filter(|button| state.held & button != 0)
            .map(|button| MouseAction::Button { button, down: false })
            .collect()
    }

    /// The buttons `source` holds down.
    pub fn held(&self, source: InputSource) -> u8 {
        self.sources.get(&source).map_or(0, |state| state.held)
    }
}

fn state() -> &'static Mutex<MouseState> {
    static STATE: OnceLock<Mutex<MouseState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(MouseState::default()))
}

static INJECTED: AtomicU64 = AtomicU64::new(0);

/// Mouse packets that were injected.
pub fn injected_count() -> u64 {
    INJECTED.load(Ordering::Relaxed)
}

fn send_all(actions: &[MouseAction]) -> Result<(), String> {
    for action in actions {
        send(action)?;
    }
    Ok(())
}

/// Handles one `MouseEvent` of `source` by that device's settings. When mouse input is not
/// allowed for the device, or the process runs dry, nothing is injected and the reason is
/// returned; whatever the device still held is released first.
pub fn inject_mouse_with(source: InputSource, packet: &MouseEventPacket, settings: &InputSettings) -> Result<Injection, String> {
    let mut state = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !settings.allows_mouse() {
        let releases = state.release(source);
        if crate::input_inject::injection_enabled() {
            send_all(&releases)?;
        }
        return Ok(Injection::Ignored(IgnoreReason::NotAllowed));
    }
    if !crate::input_inject::injection_enabled() {
        return Ok(Injection::Ignored(IgnoreReason::DryRun));
    }
    let actions = state.plan(source, packet, settings);
    send_all(&actions)?;
    INJECTED.fetch_add(1, Ordering::Relaxed);
    Ok(Injection::Applied)
}

/// Releases every mouse button `source` holds, so none stays stuck on the host. Returns how
/// many were released.
pub fn release_source(source: InputSource) -> usize {
    let releases = state().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).release(source);
    if crate::input_inject::injection_enabled() {
        let _ = send_all(&releases);
    }
    releases.len()
}

#[cfg(windows)]
fn send(action: &MouseAction) -> Result<(), String> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
        MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};

    let (dx, dy, data, flags) = match *action {
        MouseAction::Move { dx, dy, accelerated: true } => (dx, dy, 0, MOUSEEVENTF_MOVE),
        // Without acceleration: move the pointer by exactly the counts given.
        MouseAction::Move { dx, dy, accelerated: false } => {
            let mut at = POINT::default();
            unsafe { GetCursorPos(&mut at) }.map_err(|err| format!("The pointer position could not be read: {err}"))?;
            return unsafe { SetCursorPos(at.x.saturating_add(dx), at.y.saturating_add(dy)) }
                .map_err(|err| format!("The pointer could not be moved: {err}"));
        }
        MouseAction::Button { button, down } => match button {
            BUTTON_LEFT => (0, 0, 0, if down { MOUSEEVENTF_LEFTDOWN } else { MOUSEEVENTF_LEFTUP }),
            BUTTON_RIGHT => (0, 0, 0, if down { MOUSEEVENTF_RIGHTDOWN } else { MOUSEEVENTF_RIGHTUP }),
            BUTTON_MIDDLE => (0, 0, 0, if down { MOUSEEVENTF_MIDDLEDOWN } else { MOUSEEVENTF_MIDDLEUP }),
            // XBUTTON1 is back, XBUTTON2 forward.
            BUTTON_BACK => (0, 0, 1, if down { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP }),
            _ => (0, 0, 2, if down { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP }),
        },
        MouseAction::Wheel(delta) => (0, 0, delta, MOUSEEVENTF_WHEEL),
        MouseAction::HWheel(delta) => (0, 0, delta, MOUSEEVENTF_HWHEEL),
    };
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    if sent == 1 {
        Ok(())
    } else {
        Err("SendInput was blocked for a mouse event (an elevated or secure-desktop window may have focus)".to_string())
    }
}

#[cfg(not(windows))]
fn send(_action: &MouseAction) -> Result<(), String> {
    Err("Mouse injection is only available on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: InputSource = 9_001;
    const B: InputSource = 9_002;

    fn settings() -> InputSettings {
        InputSettings { enable_input: true, mouse: true, ..InputSettings::default() }
    }

    fn packet(buttons: u8, dx: i16, dy: i16) -> MouseEventPacket {
        MouseEventPacket { version: 1, buttons, dx, dy, ..MouseEventPacket::default() }
    }

    #[test]
    fn the_packet_has_the_documented_layout() {
        let packet = MouseEventPacket { version: 1, buttons: 0b10101, dx: -3, dy: 300, wheel_v: -120, wheel_h: 45, flags: 1 };
        let bytes = build_mouse_event_packet(&packet);
        assert_eq!(bytes, vec![27, 1, 0b10101, 0xFD, 0xFF, 0x2C, 0x01, 0x88, 0xFF, 45, 0, 1]);
        assert_eq!(parse_mouse_event(&bytes[1..]).ok(), Some(packet));
        // A later version with more bytes is read as far as version 1 goes.
        let mut later = bytes[1..].to_vec();
        later[0] = 3;
        later.extend_from_slice(&[9, 9, 9]);
        assert_eq!(parse_mouse_event(&later).ok(), Some(MouseEventPacket { version: 3, ..packet }));
        assert!(matches!(parse_mouse_event(&bytes[1..11]), Err(PacketError::PayloadTooShort)));
        assert!(matches!(parse_mouse_event(&[]), Err(PacketError::PayloadTooShort)));
        // Through the packet parser, as it arrives.
        assert!(matches!(
            crate::protocol::packets::parse_client_packet(&bytes),
            Ok(crate::protocol::packets::ClientPacket::Mouse(parsed)) if parsed == packet
        ));
    }

    #[test]
    fn button_changes_are_derived_from_the_state_mask() {
        let mut state = MouseState::default();
        let s = settings();
        assert_eq!(
            state.plan(A, &packet(BUTTON_LEFT, 0, 0), &s),
            vec![MouseAction::Button { button: BUTTON_LEFT, down: true }]
        );
        // The same state again changes nothing.
        assert!(state.plan(A, &packet(BUTTON_LEFT, 0, 0), &s).is_empty());
        // Left goes up while right and forward go down, in one packet.
        assert_eq!(
            state.plan(A, &packet(BUTTON_RIGHT | BUTTON_FORWARD, 0, 0), &s),
            vec![
                MouseAction::Button { button: BUTTON_LEFT, down: false },
                MouseAction::Button { button: BUTTON_RIGHT, down: true },
                MouseAction::Button { button: BUTTON_FORWARD, down: true },
            ]
        );
        // Bits that are not buttons are ignored.
        assert!(state.plan(A, &packet(BUTTON_RIGHT | BUTTON_FORWARD | 0xE0, 0, 0), &s).is_empty());
        // Swapped: the device's left is the host's right.
        let swapped = InputSettings { mouse_swap_buttons: true, ..s };
        assert_eq!(
            state.plan(B, &packet(BUTTON_LEFT | BUTTON_MIDDLE, 0, 0), &swapped),
            vec![
                MouseAction::Button { button: BUTTON_RIGHT, down: true },
                MouseAction::Button { button: BUTTON_MIDDLE, down: true },
            ]
        );
    }

    #[test]
    fn what_a_device_holds_is_released_and_only_that() {
        let mut state = MouseState::default();
        let s = settings();
        state.plan(A, &packet(BUTTON_LEFT | BUTTON_BACK, 0, 0), &s);
        state.plan(B, &packet(BUTTON_MIDDLE, 0, 0), &s);
        assert_eq!(
            state.release(A),
            vec![
                MouseAction::Button { button: BUTTON_LEFT, down: false },
                MouseAction::Button { button: BUTTON_BACK, down: false },
            ]
        );
        // Nothing is left to release for A; B still holds its button.
        assert!(state.release(A).is_empty());
        assert_eq!((state.held(A), state.held(B)), (0, BUTTON_MIDDLE));
        // After the release a packet that still says "held" presses again.
        assert_eq!(
            state.plan(A, &packet(BUTTON_LEFT, 0, 0), &s),
            vec![MouseAction::Button { button: BUTTON_LEFT, down: true }]
        );
    }

    #[test]
    fn motion_follows_the_speed_and_keeps_fractions() {
        let mut state = MouseState::default();
        let slow = InputSettings { mouse_speed: 0.5, mouse_acceleration: false, ..settings() };
        // One count at half speed is nothing yet; the second completes a count.
        assert!(state.plan(A, &packet(0, 1, -1), &slow).is_empty());
        assert_eq!(
            state.plan(A, &packet(0, 1, -1), &slow),
            vec![MouseAction::Move { dx: 1, dy: -1, accelerated: false }]
        );
        let fast = InputSettings { mouse_speed: 2.0, ..settings() };
        assert_eq!(
            state.plan(B, &packet(0, 10, -4), &fast),
            vec![MouseAction::Move { dx: 20, dy: -8, accelerated: true }]
        );
    }

    #[test]
    fn the_wheel_accumulates_parts_of_a_notch() {
        let mut state = MouseState::default();
        let s = settings();
        let wheel = |v: i16, h: i16, flags: u8| MouseEventPacket { version: 1, wheel_v: v, wheel_h: h, flags, ..MouseEventPacket::default() };
        // Not precise: 50 + 50 is no notch yet, the third 50 completes one and keeps 30.
        assert!(state.plan(A, &wheel(50, 0, 0), &s).is_empty());
        assert!(state.plan(A, &wheel(50, 0, 0), &s).is_empty());
        assert_eq!(state.plan(A, &wheel(50, 0, 0), &s), vec![MouseAction::Wheel(120)]);
        assert_eq!(state.plan(A, &wheel(90, 0, 0), &s), vec![MouseAction::Wheel(120)]);
        // Downwards and sideways, several notches at once.
        assert_eq!(
            state.plan(B, &wheel(-250, 240, 0), &s),
            vec![MouseAction::Wheel(-240), MouseAction::HWheel(240)]
        );
        assert_eq!(state.plan(B, &wheel(-110, 0, 0), &s), vec![MouseAction::Wheel(-120)]);
        // Precise: passed on in the counts it has, the fraction of a count kept.
        let half = InputSettings { scroll_speed: 0.5, ..s };
        assert_eq!(state.plan(7, &wheel(15, 0, FLAG_PRECISE_SCROLL), &half), vec![MouseAction::Wheel(7)]);
        assert_eq!(state.plan(7, &wheel(15, 0, FLAG_PRECISE_SCROLL), &half), vec![MouseAction::Wheel(8)]);
    }

    #[test]
    fn nothing_is_injected_when_not_allowed_or_running_dry() {
        // Never inject in tests: the process runs dry.
        crate::input_inject::set_injection_enabled(false);
        let off = InputSettings { enable_input: true, mouse: false, ..InputSettings::default() };
        assert_eq!(
            inject_mouse_with(9_100, &packet(BUTTON_LEFT, 5, 5), &off),
            Ok(Injection::Ignored(IgnoreReason::NotAllowed))
        );
        // The master switch wins over the kind.
        let master_off = InputSettings { enable_input: false, mouse: true, ..InputSettings::default() };
        assert_eq!(
            inject_mouse_with(9_100, &packet(BUTTON_LEFT, 5, 5), &master_off),
            Ok(Injection::Ignored(IgnoreReason::NotAllowed))
        );
        assert_eq!(
            inject_mouse_with(9_100, &packet(BUTTON_LEFT, 5, 5), &settings()),
            Ok(Injection::Ignored(IgnoreReason::DryRun))
        );
        assert_eq!(release_source(9_100), 0);
        // Mouse input is off until it is switched on.
        assert!(!InputSettings::default().allows_mouse());
    }
}
