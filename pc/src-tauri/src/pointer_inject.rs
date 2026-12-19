//! Touch and pen injection for input received from the client.
//!
//! `Touch` and `Pen` packets carry coordinates normalized to `0..=32767` across the device's
//! view. They are taken through the device's `PointerMapping` (the picture's place on the
//! view, then the display the device drives) to desktop pixels of that monitor and injected
//! through the Windows synthetic pointer API (`CreateSyntheticPointerDevice` /
//! `InjectSyntheticPointerInput`, Windows 10 1809+), so applications see real touch contacts
//! and a real pen with pressure, tilt, barrel button and eraser.
//!
//! Two coordinate spaces are involved and they differ on a desk with a display left of or
//! above the primary one. Everything in this module up to the Windows backend is in desktop
//! coordinates (primary display's top-left at (0, 0), negative left of or above it), which is
//! what the display queries return. `InjectSyntheticPointerInput` instead takes
//! `ptPixelLocation` "relative to top left of the virtual screen" (Microsoft's reference for
//! the function): (0, 0) is the corner of the box around all displays and no value is
//! negative. `injection_point` converts between the two right before a frame is sent.
//!
//! Windows rejects pointer frames that are inconsistent with the previous one, so the contact
//! state of every pointer is tracked here (`TouchTracker`, `PenTracker`) and each injected frame
//! is derived from that state. The trackers are pure and unit-tested on every platform.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::input_config::{BarrelMode, InputSettings};
use crate::input_inject::{InputSource, LOCAL_SOURCE};
use crate::protocol::packets::{PenPacket, TouchPoint};

/// Largest normalized coordinate / pressure / tilt value on the wire.
pub const NORMALIZED_MAX: i32 = 32767;
/// Contacts the synthetic touch device is created with.
pub const MAX_TOUCH_CONTACTS: usize = 10;
/// Full-scale pen pressure as Windows reports it.
pub const PEN_PRESSURE_MAX: u32 = 1024;

// `Pen` packet flag bits.
pub const PEN_WIRE_CONTACT: u8 = 0x01;
pub const PEN_WIRE_IN_RANGE: u8 = 0x02;
pub const PEN_WIRE_BARREL: u8 = 0x04;
pub const PEN_WIRE_ERASER: u8 = 0x08;
pub const PEN_WIRE_SECONDARY: u8 = 0x10;

// Win32 `POINTER_FLAG_*` / `PEN_FLAG_*` values, repeated as plain integers so the trackers
// build and test on every platform.
pub const POINTER_FLAG_INRANGE: u32 = 0x0000_0002;
pub const POINTER_FLAG_INCONTACT: u32 = 0x0000_0004;
pub const POINTER_FLAG_CANCELED: u32 = 0x0000_8000;
pub const POINTER_FLAG_DOWN: u32 = 0x0001_0000;
pub const POINTER_FLAG_UPDATE: u32 = 0x0002_0000;
pub const POINTER_FLAG_UP: u32 = 0x0004_0000;
pub const PEN_FLAG_BARREL: u32 = 0x1;
pub const PEN_FLAG_INVERTED: u32 = 0x2;
pub const PEN_FLAG_ERASER: u32 = 0x4;

/// Windows cancels an injected contact or hover that is not refreshed, so a stationary finger
/// or pen is re-sent when no packet arrived for this long.
const REFRESH_AFTER: Duration = Duration::from_millis(40);
const REFRESH_POLL: Duration = Duration::from_millis(20);
/// How long to wait before retrying after a synthetic device could not be created.
const DEVICE_RETRY_AFTER: Duration = Duration::from_secs(5);
/// Largest pen tilt passed on, see `pen_tilt`.
const MAX_TILT_DEGREES: f64 = 89.0;

/// Settings for callers that do their own permission checks: everything allowed, the pen
/// passed on as it is, no palm rejection.
const UNRESTRICTED: InputSettings = InputSettings {
    enable_input: true,
    keyboard: true,
    touch: true,
    pen: true,
    pen_pressure: true,
    pen_pressure_curve: 1.0,
    pen_pressure_min: 0,
    pen_pressure_max: 100,
    pen_tilt: true,
    pen_eraser: true,
    pen_barrel: BarrelMode::Barrel,
    palm_rejection: false,
    palm_linger_ms: 0,
    mouse: true,
    mouse_speed: 1.0,
    mouse_acceleration: true,
    scroll_speed: 1.0,
    mouse_swap_buttons: false,
    key_release_after_ms: crate::input_config::DEFAULT_KEY_RELEASE_MS,
};

static INJECTED_FRAMES: AtomicU64 = AtomicU64::new(0);
static INJECTOR: OnceLock<Mutex<Injector>> = OnceLock::new();

// ---------------------------------------------------------------------------------------------
// Coordinate and value mapping
// ---------------------------------------------------------------------------------------------

/// A monitor rectangle in virtual-screen pixels. The origin is negative for monitors placed
/// left of or above the primary one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScreenRect {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// Maps one normalized axis value onto `extent` pixels starting at `origin`.
///
/// `0` is the first pixel and `32767` the last one (`origin + extent - 1`). Out-of-range
/// values are clamped.
pub fn map_axis(value: i16, origin: i32, extent: i32) -> i32 {
    let value = (value as i64).clamp(0, NORMALIZED_MAX as i64);
    let span = (extent.max(1) - 1) as i64;
    let max = NORMALIZED_MAX as i64;
    let offset = (value * span + max / 2) / max;
    (origin as i64 + offset).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}

/// Maps a normalized point to a pixel inside `rect`.
pub fn map_to_pixel(x: i16, y: i16, rect: ScreenRect) -> (i32, i32) {
    (
        map_axis(x, rect.left, rect.width),
        map_axis(y, rect.top, rect.height),
    )
}

/// A desktop point as `InjectSyntheticPointerInput` wants it: relative to the top-left corner
/// of the virtual screen, whose desktop position is `virtual_origin`
/// (`SM_XVIRTUALSCREEN`, `SM_YVIRTUALSCREEN`; negative when a display is left of or above the
/// primary one). The result is never negative for a point on a display.
pub fn injection_point(desktop: (i32, i32), virtual_origin: (i32, i32)) -> (i32, i32) {
    (
        desktop.0.saturating_sub(virtual_origin.0).max(0),
        desktop.1.saturating_sub(virtual_origin.1).max(0),
    )
}

/// Where a device's normalized positions land: the display it drives, and how the picture
/// sits on the device's view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PointerMapping {
    /// The display's rectangle in desktop pixels.
    pub rect: ScreenRect,
    /// View position to display position; `ViewMapping::IDENTITY` when the picture fills the
    /// view (or the device shows no picture).
    pub view: crate::stream_geometry::ViewMapping,
}

/// What became of one position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mapped {
    /// On the picture: the desktop pixel.
    At(i32, i32),
    /// In a bar or border around the picture.
    Outside,
}

impl PointerMapping {
    /// The whole view onto the whole display.
    pub fn whole(rect: ScreenRect) -> Self {
        Self { rect, view: crate::stream_geometry::ViewMapping::IDENTITY }
    }

    fn unit(value: i16) -> f64 {
        (value as i32).clamp(0, NORMALIZED_MAX) as f64 / NORMALIZED_MAX as f64
    }

    fn pixel(&self, unit: (f64, f64)) -> (i32, i32) {
        let axis = |unit: f64, origin: i32, extent: i32| {
            let span = (extent.max(1) - 1) as f64;
            (origin as i64 + (unit.clamp(0.0, 1.0) * span).round() as i64).clamp(i32::MIN as i64, i32::MAX as i64) as i32
        };
        (axis(unit.0, self.rect.left, self.rect.width), axis(unit.1, self.rect.top, self.rect.height))
    }

    /// The desktop pixel for a wire position, or `Outside` when it is not on the picture.
    pub fn map(&self, x: i16, y: i16) -> Mapped {
        if self.view.is_identity() {
            let (x, y) = map_to_pixel(x, y, self.rect);
            return Mapped::At(x, y);
        }
        match self.view.map(Self::unit(x), Self::unit(y)) {
            Some(unit) => {
                let (x, y) = self.pixel(unit);
                Mapped::At(x, y)
            }
            None => Mapped::Outside,
        }
    }

    /// Like `map`, with a position off the picture brought to the picture's nearest edge.
    pub fn map_clamped(&self, x: i16, y: i16) -> (i32, i32) {
        if self.view.is_identity() {
            return map_to_pixel(x, y, self.rect);
        }
        self.pixel(self.view.map_clamped(Self::unit(x), Self::unit(y)))
    }
}

/// One position a device sent and where it went, kept for diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MappedPoint {
    /// `touch` or `pen`.
    pub kind: &'static str,
    /// The position as sent, `0..=32767` across the device's view.
    pub wire_x: i16,
    pub wire_y: i16,
    /// The desktop pixel it was mapped to; `None` for a position in a bar.
    pub x: Option<i32>,
    pub y: Option<i32>,
    /// `mapped`, `clamped` (dragged off the picture, held at its edge) or `outside`.
    pub outcome: &'static str,
    pub at_ms: u64,
}

const TRACE_LEN: usize = 8;
const TRACE_EVERY: Duration = Duration::from_millis(150);

struct Trace {
    points: std::collections::VecDeque<MappedPoint>,
    last: Option<Instant>,
}

fn traces() -> &'static Mutex<HashMap<InputSource, Trace>> {
    static TRACES: OnceLock<Mutex<HashMap<InputSource, Trace>>> = OnceLock::new();
    TRACES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Notes a mapped position. Moves are sampled (one every 150 ms); `always` keeps the point
/// regardless, for a finger or pen going down.
fn trace(source: InputSource, kind: &'static str, wire: (i16, i16), pixel: Option<(i32, i32)>, outcome: &'static str, always: bool) {
    let mut guard = traces().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard.entry(source).or_insert_with(|| Trace { points: Default::default(), last: None });
    if !always && entry.last.is_some_and(|at| at.elapsed() < TRACE_EVERY) {
        return;
    }
    entry.last = Some(Instant::now());
    while entry.points.len() >= TRACE_LEN {
        entry.points.pop_front();
    }
    entry.points.push_back(MappedPoint {
        kind,
        wire_x: wire.0,
        wire_y: wire.1,
        x: pixel.map(|pixel| pixel.0),
        y: pixel.map(|pixel| pixel.1),
        outcome,
        at_ms: crate::device_store::now_ms(),
    });
}

/// The last few positions `source` sent and where they were mapped, oldest first. Filled in
/// a dry run too, so the mapping can be checked without injecting anything.
pub fn recent_points(source: InputSource) -> Vec<MappedPoint> {
    traces()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&source)
        .map(|trace| trace.points.iter().cloned().collect())
        .unwrap_or_default()
}

/// Wire pressure `0..=32767` to Windows pressure `0..=1024`.
pub fn pen_pressure(pressure: i16) -> u32 {
    let value = (pressure as i64).clamp(0, NORMALIZED_MAX as i64);
    let max = NORMALIZED_MAX as i64;
    ((value * PEN_PRESSURE_MAX as i64 + max / 2) / max) as u32
}

/// Converts the wire tilt and rotation to Windows `(tiltX, tiltY)` in degrees, each
/// `-90..=90`. Returns `None` when there is no tilt.
///
/// Wire encoding (Android `AXIS_TILT` / `AXIS_ORIENTATION`):
/// - `tilt` `0..=32767` is `t` = 0..90 degrees away from perpendicular to the screen.
/// - `rotation` `-32767..=32767` is `o` = -180..180 degrees: the direction the pen tip points
///   on the screen, 0 = toward the top, positive clockwise. The pen body leans the opposite
///   way.
///
/// Windows: `tiltX` is positive when the pen leans right, `tiltY` when it leans toward the
/// user (the bottom of the screen). With the pen as a unit vector, its lean on the screen is
/// `sin(t)` long, its height above the screen `cos(t)`, so:
///
/// ```text
/// tiltX = atan2(-sin(o) * sin(t), cos(t))
/// tiltY = atan2( cos(o) * sin(t), cos(t))
/// ```
///
/// So `o` = 0 gives `(0, +t)`, 90 gives `(-t, 0)`, 180 gives `(0, -t)` and -90 gives `(+t, 0)`.
///
/// `t` is capped at 89 degrees: for a pen lying flat on the screen `cos(t)` is 0 and the
/// axis it does not lean along would flip between -90 and +90 on rounding noise.
pub fn pen_tilt(tilt: i16, rotation: i16) -> Option<(i32, i32)> {
    if tilt <= 0 {
        return None;
    }
    let max = NORMALIZED_MAX as f64;
    let tilt_rad = ((tilt as f64).min(max) / max * 90.0).min(MAX_TILT_DEGREES).to_radians();
    let orientation_rad = ((rotation as f64).clamp(-max, max) / max * 180.0).to_radians();
    let lean = tilt_rad.sin();
    let height = tilt_rad.cos();
    let to_degrees = |value: f64| (value.to_degrees().round() as i32).clamp(-90, 90);
    let tilt_x = to_degrees((-orientation_rad.sin() * lean).atan2(height));
    let tilt_y = to_degrees((orientation_rad.cos() * lean).atan2(height));
    Some((tilt_x, tilt_y))
}

// ---------------------------------------------------------------------------------------------
// Touch state
// ---------------------------------------------------------------------------------------------

/// One touch point of a packet, already mapped to pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchInput {
    pub pointer_id: u8,
    pub down: bool,
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContactPhase {
    Down,
    Update,
    Up,
    /// Lifted because the connection or permission went away, not by the user.
    Cancel,
}

impl ContactPhase {
    pub fn pointer_flags(self) -> u32 {
        match self {
            ContactPhase::Down => {
                POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_DOWN
            }
            ContactPhase::Update => {
                POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_UPDATE
            }
            ContactPhase::Up => POINTER_FLAG_UP,
            ContactPhase::Cancel => POINTER_FLAG_UP | POINTER_FLAG_CANCELED,
        }
    }
}

/// One contact of an injected touch frame. `slot` is the Windows pointer id (`0..10`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TouchContact {
    pub slot: u32,
    pub x: i32,
    pub y: i32,
    pub phase: ContactPhase,
}

#[derive(Debug, Clone, Copy)]
struct TrackedTouch {
    /// The device the contact belongs to. Pointer ids are only unique within one device.
    source: InputSource,
    pointer_id: u8,
    x: i32,
    y: i32,
}

/// Tracks which client pointers are down and turns packets into consistent touch frames.
///
/// All devices share the one synthetic touch device and its `MAX_TOUCH_CONTACTS` slots. A
/// contact is keyed by `(source, pointer_id)` and keeps the slot it was given until it lifts,
/// so pointer 0 of one tablet and pointer 0 of another are two different Windows contacts.
/// When every slot is taken, further fingers are ignored until one lifts, whichever device
/// they are on.
#[derive(Debug, Default)]
pub struct TouchTracker {
    slots: [Option<TrackedTouch>; MAX_TOUCH_CONTACTS],
}

impl TouchTracker {
    pub fn active_count(&self) -> usize {
        self.slots.iter().flatten().count()
    }

    pub fn clear(&mut self) {
        self.slots = Default::default();
    }

    /// How many contacts of `source` are down.
    pub fn active_count_of(&self, source: InputSource) -> usize {
        self.slots
            .iter()
            .flatten()
            .filter(|touch| touch.source == source)
            .count()
    }

    fn slot_of(&self, source: InputSource, pointer_id: u8) -> Option<usize> {
        self.slots.iter().position(|slot| {
            matches!(slot, Some(touch) if touch.source == source && touch.pointer_id == pointer_id)
        })
    }

    /// Applies a packet and returns the frame to inject.
    ///
    /// The frame holds every contact that is down, including those the packet did not mention
    /// (as an update at their last position), plus the contacts lifting in this frame. It is
    /// empty when the packet changes nothing.
    pub fn apply(&mut self, points: &[TouchInput]) -> Vec<TouchContact> {
        self.apply_from(LOCAL_SOURCE, points)
    }

    /// Applies a packet that came from `source`. The frame also repeats the contacts of every
    /// other source, because Windows expects each frame to name all contacts that are down.
    pub fn apply_from(&mut self, source: InputSource, points: &[TouchInput]) -> Vec<TouchContact> {
        let mut frame = Vec::new();
        let mut seen = [false; MAX_TOUCH_CONTACTS];
        let mut lifted = [false; MAX_TOUCH_CONTACTS];

        for point in points {
            match self.slot_of(source, point.pointer_id) {
                Some(slot) => {
                    // A pointer may only appear once per frame; the first mention wins.
                    if seen[slot] {
                        continue;
                    }
                    seen[slot] = true;
                    let phase = if point.down {
                        self.slots[slot] = Some(TrackedTouch {
                            source,
                            pointer_id: point.pointer_id,
                            x: point.x,
                            y: point.y,
                        });
                        ContactPhase::Update
                    } else {
                        lifted[slot] = true;
                        ContactPhase::Up
                    };
                    frame.push(TouchContact {
                        slot: slot as u32,
                        x: point.x,
                        y: point.y,
                        phase,
                    });
                }
                None if point.down => {
                    // More contacts than the device supports are ignored.
                    let Some(slot) = self.slots.iter().position(Option::is_none) else {
                        continue;
                    };
                    seen[slot] = true;
                    self.slots[slot] = Some(TrackedTouch {
                        source,
                        pointer_id: point.pointer_id,
                        x: point.x,
                        y: point.y,
                    });
                    frame.push(TouchContact {
                        slot: slot as u32,
                        x: point.x,
                        y: point.y,
                        phase: ContactPhase::Down,
                    });
                }
                // An up for a pointer that was never down.
                None => {}
            }
        }

        if frame.is_empty() {
            return frame;
        }
        for (slot, touch) in self.slots.iter().enumerate() {
            if let (Some(touch), false) = (touch, seen[slot]) {
                frame.push(TouchContact {
                    slot: slot as u32,
                    x: touch.x,
                    y: touch.y,
                    phase: ContactPhase::Update,
                });
            }
        }
        for (slot, lifted) in lifted.iter().enumerate() {
            if *lifted {
                self.slots[slot] = None;
            }
        }
        frame
    }

    /// A frame that repeats every down contact where it is, to keep it alive.
    pub fn refresh(&self) -> Vec<TouchContact> {
        self.frame_of_all(ContactPhase::Update)
    }

    /// Lifts every contact. Returns the frame that does so.
    pub fn release_all(&mut self) -> Vec<TouchContact> {
        let frame = self.frame_of_all(ContactPhase::Cancel);
        self.clear();
        frame
    }

    /// Lifts the contacts of one source and leaves the others down. The frame cancels that
    /// source's contacts and repeats the rest; it is empty when the source has none down.
    pub fn release_source(&mut self, source: InputSource) -> Vec<TouchContact> {
        if self.active_count_of(source) == 0 {
            return Vec::new();
        }
        let mut frame = Vec::new();
        for (slot, entry) in self.slots.iter_mut().enumerate() {
            let Some(touch) = *entry else {
                continue;
            };
            let phase = if touch.source == source {
                *entry = None;
                ContactPhase::Cancel
            } else {
                ContactPhase::Update
            };
            frame.push(TouchContact {
                slot: slot as u32,
                x: touch.x,
                y: touch.y,
                phase,
            });
        }
        frame
    }

    fn frame_of_all(&self, phase: ContactPhase) -> Vec<TouchContact> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(slot, touch)| {
                touch.map(|touch| TouchContact {
                    slot: slot as u32,
                    x: touch.x,
                    y: touch.y,
                    phase,
                })
            })
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Pen state
// ---------------------------------------------------------------------------------------------

/// A decoded `Pen` packet, mapped to pixels and Windows units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PenSample {
    pub in_range: bool,
    pub contact: bool,
    /// Primary barrel button.
    pub barrel: bool,
    /// The eraser end of the pen is in use.
    pub inverted: bool,
    /// Secondary button, reported to Windows as the eraser button.
    pub eraser_button: bool,
    pub x: i32,
    pub y: i32,
    /// `0..=1024`.
    pub pressure: u32,
    /// `(tiltX, tiltY)` in degrees, `None` when the pen reports no tilt.
    pub tilt: Option<(i32, i32)>,
}

impl PenSample {
    pub fn from_packet(packet: &PenPacket, rect: ScreenRect) -> Self {
        Self::from_packet_at(packet, map_to_pixel(packet.x, packet.y, rect))
    }

    /// The sample for a packet whose position is already mapped to a desktop pixel.
    pub fn from_packet_at(packet: &PenPacket, (x, y): (i32, i32)) -> Self {
        let contact = packet.flags & PEN_WIRE_CONTACT != 0;
        PenSample {
            in_range: contact || packet.flags & PEN_WIRE_IN_RANGE != 0,
            contact,
            barrel: packet.flags & PEN_WIRE_BARREL != 0,
            inverted: packet.flags & PEN_WIRE_ERASER != 0,
            eraser_button: packet.flags & PEN_WIRE_SECONDARY != 0,
            x,
            y,
            pressure: pen_pressure(packet.pressure),
            tilt: pen_tilt(packet.tilt, packet.rotation),
        }
    }

    /// The sample as the device's pen settings want it reported: pressure shaped or fixed,
    /// tilt dropped, the eraser end and button dropped, the barrel button remapped.
    pub fn with_settings(mut self, settings: &InputSettings) -> Self {
        self.pressure = settings.shape_pressure(self.pressure);
        if !settings.pen_tilt {
            self.tilt = None;
        }
        if !settings.pen_eraser {
            self.inverted = false;
            self.eraser_button = false;
        }
        match settings.pen_barrel {
            BarrelMode::Barrel => {}
            BarrelMode::Eraser => {
                self.eraser_button |= self.barrel;
                self.barrel = false;
            }
            BarrelMode::Ignore => self.barrel = false,
        }
        self
    }

    /// `PEN_FLAG_*` bits for this sample.
    ///
    /// The eraser end reports `INVERTED` while hovering and `INVERTED | ERASER` in contact,
    /// like a hardware pen. The secondary button reports `ERASER`, which is how two-button
    /// Windows pens expose their upper button.
    pub fn pen_flags(&self) -> u32 {
        let mut flags = 0;
        if self.barrel {
            flags |= PEN_FLAG_BARREL;
        }
        if self.inverted {
            flags |= PEN_FLAG_INVERTED;
            if self.contact {
                flags |= PEN_FLAG_ERASER;
            }
        }
        if self.eraser_button {
            flags |= PEN_FLAG_ERASER;
        }
        flags
    }
}

/// One pen frame to inject.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PenFrame {
    pub x: i32,
    pub y: i32,
    pub pointer_flags: u32,
    pub pen_flags: u32,
    pub pressure: u32,
    pub tilt: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum PenPhase {
    #[default]
    Out,
    Hover,
    Contact,
}

/// Tracks the pen's range and contact state and turns samples into consistent pen frames.
#[derive(Debug, Default)]
pub struct PenTracker {
    phase: PenPhase,
    last: Option<PenSample>,
}

impl PenTracker {
    pub fn in_range(&self) -> bool {
        self.phase != PenPhase::Out
    }

    pub fn in_contact(&self) -> bool {
        self.phase == PenPhase::Contact
    }

    pub fn clear(&mut self) {
        self.phase = PenPhase::Out;
        self.last = None;
    }

    /// Applies a sample and returns the frames to inject, in order.
    ///
    /// ```text
    /// out -> hover        INRANGE | UPDATE
    /// hover -> hover      INRANGE | UPDATE
    /// * -> contact        INRANGE | INCONTACT | DOWN
    /// contact -> contact  INRANGE | INCONTACT | UPDATE
    /// contact -> hover    INRANGE | UP
    /// contact -> out      UP
    /// hover -> out        UPDATE
    /// ```
    pub fn apply(&mut self, sample: PenSample) -> Vec<PenFrame> {
        let mut sample = sample;
        let previous = self.last;
        if let (PenPhase::Contact, Some(previous)) = (self.phase, previous) {
            // A stroke keeps the tip it started with: Windows does not expect a pen to turn
            // into an eraser while it is touching the screen.
            sample.inverted = previous.inverted;
            sample.eraser_button = previous.eraser_button;
        }
        let target = if sample.contact {
            PenPhase::Contact
        } else if sample.in_range {
            PenPhase::Hover
        } else {
            PenPhase::Out
        };
        if let (PenPhase::Out, Some(previous)) = (target, previous) {
            // The pen leaves where it was last seen; the leaving packet's position is not
            // meaningful.
            sample.x = previous.x;
            sample.y = previous.y;
        }

        let mut frames = Vec::new();
        match (self.phase, target) {
            (PenPhase::Out, PenPhase::Out) => {}
            (PenPhase::Out, PenPhase::Hover) => frames.push(hover_frame(&sample)),
            (PenPhase::Out, PenPhase::Contact) => frames.push(down_frame(&sample)),
            (PenPhase::Hover, PenPhase::Hover | PenPhase::Contact) => {
                // Switching between tip and eraser is done out of range, as hardware does.
                if let Some(previous) = previous {
                    if previous.inverted != sample.inverted
                        || previous.eraser_button != sample.eraser_button
                    {
                        frames.push(leave_frame(&previous));
                    }
                }
                frames.push(if target == PenPhase::Contact {
                    down_frame(&sample)
                } else {
                    hover_frame(&sample)
                });
            }
            (PenPhase::Hover, PenPhase::Out) => frames.push(leave_frame(&sample)),
            (PenPhase::Contact, PenPhase::Contact) => frames.push(contact_frame(&sample)),
            (PenPhase::Contact, PenPhase::Hover) => frames.push(up_frame(&sample, true)),
            (PenPhase::Contact, PenPhase::Out) => frames.push(up_frame(&sample, false)),
        }

        self.phase = target;
        self.last = (target != PenPhase::Out).then_some(sample);
        frames
    }

    /// A frame that repeats the pen where it is, to keep the hover or contact alive.
    pub fn refresh(&self) -> Option<PenFrame> {
        let last = self.last.as_ref()?;
        match self.phase {
            PenPhase::Out => None,
            PenPhase::Hover => Some(hover_frame(last)),
            PenPhase::Contact => Some(contact_frame(last)),
        }
    }

    /// Lifts the pen and takes it out of range. Returns the frames that do so.
    pub fn release(&mut self) -> Vec<PenFrame> {
        let frames = match (self.phase, self.last.as_ref()) {
            (PenPhase::Contact, Some(last)) => vec![up_frame(last, false)],
            (PenPhase::Hover, Some(last)) => vec![leave_frame(last)],
            _ => Vec::new(),
        };
        self.clear();
        frames
    }
}

fn hover_frame(sample: &PenSample) -> PenFrame {
    let hovering = PenSample {
        contact: false,
        ..*sample
    };
    PenFrame {
        x: sample.x,
        y: sample.y,
        pointer_flags: POINTER_FLAG_INRANGE | POINTER_FLAG_UPDATE,
        pen_flags: hovering.pen_flags(),
        pressure: 0,
        tilt: sample.tilt,
    }
}

fn down_frame(sample: &PenSample) -> PenFrame {
    PenFrame {
        pointer_flags: POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_DOWN,
        ..contact_frame(sample)
    }
}

fn contact_frame(sample: &PenSample) -> PenFrame {
    PenFrame {
        x: sample.x,
        y: sample.y,
        pointer_flags: POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_UPDATE,
        pen_flags: PenSample {
            contact: true,
            ..*sample
        }
        .pen_flags(),
        // A touching pen with zero pressure draws nothing in most applications.
        pressure: sample.pressure.clamp(1, PEN_PRESSURE_MAX),
        tilt: sample.tilt,
    }
}

fn up_frame(sample: &PenSample, stays_in_range: bool) -> PenFrame {
    PenFrame {
        pointer_flags: if stays_in_range {
            POINTER_FLAG_INRANGE | POINTER_FLAG_UP
        } else {
            POINTER_FLAG_UP
        },
        ..hover_frame(sample)
    }
}

fn leave_frame(sample: &PenSample) -> PenFrame {
    PenFrame {
        x: sample.x,
        y: sample.y,
        pointer_flags: POINTER_FLAG_UPDATE,
        pen_flags: 0,
        pressure: 0,
        tilt: None,
    }
}

// ---------------------------------------------------------------------------------------------
// Pen ownership
// ---------------------------------------------------------------------------------------------

/// Decides which device drives the one synthetic pen.
///
/// Windows gets a single pen from this host, so two tablets cannot draw at once. The pen
/// belongs to the device whose stylus entered range first, and stays with it until that
/// stylus leaves range (or the device disconnects or loses its pen permission). Pen packets
/// from other devices are dropped meanwhile; the first one that arrives after the owner left
/// takes the pen over.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PenOwnership {
    owner: Option<InputSource>,
}

impl PenOwnership {
    pub fn owner(&self) -> Option<InputSource> {
        self.owner
    }

    /// Whether a sample from `source` may drive the pen now.
    pub fn admits(&self, source: InputSource) -> bool {
        self.owner.map_or(true, |owner| owner == source)
    }

    /// Records the outcome of a sample from `source` that was applied: the pen is now in
    /// range (and theirs) or out of range (and free).
    pub fn settle(&mut self, source: InputSource, in_range: bool) {
        self.owner = in_range.then_some(source);
    }

    pub fn clear(&mut self) {
        self.owner = None;
    }
}

// ---------------------------------------------------------------------------------------------
// Palm rejection
// ---------------------------------------------------------------------------------------------

/// Remembers, per device, whether its pen is in range and when it last left.
///
/// Palm rejection ignores a device's touch while that device's own pen is in range and for a
/// linger time after it left, because the hand that holds the pen rests on the screen. The
/// state follows the pen packets the device sends, whether or not its pen is injected, and
/// each device is judged by its own pen and its own settings only.
#[derive(Debug, Default)]
pub struct PalmGuard {
    pens: HashMap<InputSource, PalmPen>,
}

#[derive(Debug, Clone, Copy)]
struct PalmPen {
    in_range: bool,
    left_at: Option<Instant>,
}

impl PalmGuard {
    /// Records a pen packet from `source`.
    pub fn note_pen(&mut self, source: InputSource, in_range: bool, now: Instant) {
        let pen = self.pens.entry(source).or_insert(PalmPen { in_range: false, left_at: None });
        if pen.in_range && !in_range {
            pen.left_at = Some(now);
        }
        pen.in_range = in_range;
    }

    /// Whether touch from `source` is to be ignored at `now`, with that device's settings.
    pub fn blocks_touch(&self, source: InputSource, settings: &InputSettings, now: Instant) -> bool {
        if !settings.palm_rejection {
            return false;
        }
        let Some(pen) = self.pens.get(&source) else {
            return false;
        };
        pen.in_range
            || pen.left_at.is_some_and(|left| {
                now.saturating_duration_since(left) < Duration::from_millis(settings.palm_linger_ms as u64)
            })
    }

    /// Whether the pen of `source` is in range as far as its packets say.
    pub fn pen_in_range(&self, source: InputSource) -> bool {
        self.pens.get(&source).is_some_and(|pen| pen.in_range)
    }

    /// Forgets a device, when it disconnects.
    pub fn forget(&mut self, source: InputSource) {
        self.pens.remove(&source);
    }
}

/// What became of one input packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Injection {
    Applied,
    Ignored(IgnoreReason),
}

/// Why an input packet was not injected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IgnoreReason {
    /// Injection is switched off for the whole process (dry run).
    DryRun,
    /// That kind of input is not allowed for the device.
    NotAllowed,
    /// Touch while the device's pen is in range (palm rejection).
    PalmRejection,
    /// Another device's pen is in range and drives the host pen.
    PenInUse,
    /// The position is in a bar beside the picture on the device, not on the picture.
    OutsidePicture,
}

impl IgnoreReason {
    /// The reason code used in diagnostics.
    pub fn code(self) -> &'static str {
        match self {
            IgnoreReason::DryRun => "dryRun",
            IgnoreReason::NotAllowed => "notAllowed",
            IgnoreReason::PalmRejection => "palmRejection",
            IgnoreReason::PenInUse => "penInUse",
            IgnoreReason::OutsidePicture => "outsidePicture",
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Target display
// ---------------------------------------------------------------------------------------------

/// The rectangle, in desktop pixels, that normalized coordinates map onto when the device
/// has no display of its own: the session's target display, else the primary monitor.
pub fn target_rect() -> ScreenRect {
    target_rect_for(None)
}

/// The rectangle a device's coordinates map onto: the display `display_layout::resolve_target`
/// gives for it, which is the same display the stream to that device captures. A display that
/// was moved, resized, rotated or unplugged is followed within a quarter of a second.
pub fn target_rect_for(device_target: Option<&str>) -> ScreenRect {
    rect_of(&crate::display_layout::resolve_target(device_target))
}

/// The rectangle of a resolved target; the primary monitor when the displays cannot be listed.
pub fn rect_of(target: &crate::display_layout::ResolvedTarget) -> ScreenRect {
    match &target.display {
        Some(display) => ScreenRect {
            left: display.left,
            top: display.top,
            width: display.width.max(1),
            height: display.height.max(1),
        },
        None => platform::primary_rect(),
    }
}

// ---------------------------------------------------------------------------------------------
// Injection
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Injector {
    touch: TouchTracker,
    pen: PenTracker,
    pen_owner: PenOwnership,
    palm: PalmGuard,
    /// Sources whose touch or pen permission is off, as `(touch_allowed, pen_allowed)`.
    /// A source that is not listed may inject both.
    permissions: HashMap<InputSource, (bool, bool)>,
    touch_device: platform::Device,
    pen_device: platform::Device,
    last_touch_frame: Option<Instant>,
    last_pen_frame: Option<Instant>,
    refresher_running: bool,
    last_error: Option<String>,
}

fn injector() -> &'static Mutex<Injector> {
    INJECTOR.get_or_init(|| Mutex::new(Injector::default()))
}

impl Injector {
    fn fail(&mut self, error: String) -> String {
        // Report each distinct failure once instead of once per packet.
        if self.last_error.as_deref() != Some(error.as_str()) {
            eprintln!("pointer injection: {error}");
            self.last_error = Some(error.clone());
        }
        error
    }

    fn send_touch(&mut self, frame: &[TouchContact]) -> Result<(), String> {
        if frame.is_empty() {
            return Ok(());
        }
        let result = self
            .touch_device
            .open(platform::DeviceKind::Touch)
            .and_then(|device| platform::send_touch(device, frame));
        match result {
            Ok(()) => {
                self.last_touch_frame = Some(Instant::now());
                INJECTED_FRAMES.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }
            Err(error) => {
                // Windows and the tracker no longer agree. Destroying the device removes its
                // contacts, so start over from "nothing is down".
                self.touch.clear();
                self.touch_device.close();
                Err(self.fail(error))
            }
        }
    }

    fn send_pen(&mut self, frames: &[PenFrame]) -> Result<(), String> {
        for frame in frames {
            let result = self
                .pen_device
                .open(platform::DeviceKind::Pen)
                .and_then(|device| platform::send_pen(device, frame));
            if let Err(error) = result {
                self.pen.clear();
                self.pen_owner.clear();
                self.pen_device.close();
                return Err(self.fail(error));
            }
            self.last_pen_frame = Some(Instant::now());
            INJECTED_FRAMES.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    fn release_touch(&mut self) -> usize {
        let frame = self.touch.release_all();
        self.send_release(frame)
    }

    /// Lifts the contacts of one source; the other sources' contacts stay down.
    fn release_touch_of(&mut self, source: InputSource) -> usize {
        let frame = self.touch.release_source(source);
        self.send_release(frame)
    }

    /// Sends a frame that cancels contacts. Returns how many it lifted.
    fn send_release(&mut self, frame: Vec<TouchContact>) -> usize {
        let lifted = frame
            .iter()
            .filter(|contact| contact.phase == ContactPhase::Cancel)
            .count();
        if lifted == 0 {
            return 0;
        }
        let Ok(device) = self.touch_device.open(platform::DeviceKind::Touch) else {
            self.touch.clear();
            return 0;
        };
        if platform::send_touch(device, &frame).is_ok() {
            self.last_touch_frame = Some(Instant::now());
            return lifted;
        }
        // Not every Windows build accepts a canceled lift; a plain one always is.
        let plain: Vec<TouchContact> = frame
            .iter()
            .map(|contact| TouchContact {
                phase: if contact.phase == ContactPhase::Cancel {
                    ContactPhase::Up
                } else {
                    contact.phase
                },
                ..*contact
            })
            .collect();
        if platform::send_touch(device, &plain).is_err() {
            // Destroying the device removes whatever it still has down, for every source.
            self.touch.clear();
            self.touch_device.close();
        }
        lifted
    }

    fn release_pen(&mut self) -> bool {
        self.pen_owner.clear();
        let frames = self.pen.release();
        if frames.is_empty() {
            return false;
        }
        if self.send_pen(&frames).is_err() {
            self.pen_device.close();
        }
        true
    }

    fn release_pen_of(&mut self, source: InputSource) -> bool {
        if self.pen_owner.owner() == Some(source) {
            self.release_pen()
        } else {
            false
        }
    }

    fn touch_allowed(&self, source: InputSource) -> bool {
        self.permissions.get(&source).map_or(true, |allowed| allowed.0)
    }

    fn pen_allowed(&self, source: InputSource) -> bool {
        self.permissions.get(&source).map_or(true, |allowed| allowed.1)
    }

    fn has_active_pointers(&self) -> bool {
        self.touch.active_count() > 0 || self.pen.in_range()
    }
}

/// Number of touch and pen frames injected since the process started.
pub fn injected_frames() -> u64 {
    INJECTED_FRAMES.load(Ordering::Relaxed)
}

/// The most recent injection failure since the last `clear_last_error`, if any.
pub fn last_error() -> Option<String> {
    injector().lock().ok().and_then(|state| state.last_error.clone())
}

/// Forgets the recorded failure. Called when a new connection starts.
pub fn clear_last_error() {
    if let Ok(mut state) = injector().lock() {
        state.last_error = None;
    }
}

/// Whether any injected touch contact is currently down.
pub fn has_active_touch() -> bool {
    injector()
        .lock()
        .map(|state| state.touch.active_count() > 0)
        .unwrap_or(false)
}

/// Whether the injected pen is currently hovering or touching.
pub fn pen_in_range() -> bool {
    injector()
        .lock()
        .map(|state| state.pen.in_range())
        .unwrap_or(false)
}

/// How many contacts of `source` are currently down.
pub fn touch_count_of(source: InputSource) -> usize {
    injector()
        .lock()
        .map(|state| state.touch.active_count_of(source))
        .unwrap_or(0)
}

/// The source that currently drives the pen, if it is in range. See `PenOwnership`.
pub fn pen_owner() -> Option<InputSource> {
    injector().lock().ok().and_then(|state| state.pen_owner.owner())
}

/// Sets whether `source` may inject touch and pen, and releases at once what a permission
/// that is now off still holds: its contacts, and the pen when it owns it.
///
/// The check and the release happen under the injector lock, so a packet that is being
/// injected while the permission is revoked cannot leave a pointer down.
pub fn set_source_permissions(source: InputSource, touch: bool, pen: bool) {
    let Ok(mut state) = injector().lock() else {
        return;
    };
    if touch && pen {
        state.permissions.remove(&source);
    } else {
        state.permissions.insert(source, (touch, pen));
    }
    if !touch {
        state.release_touch_of(source);
    }
    if !pen {
        state.release_pen_of(source);
    }
}

/// Injects a `Touch` packet. Does nothing in a dry run.
pub fn inject_touch(points: &[TouchPoint]) -> Result<(), String> {
    inject_touch_from(LOCAL_SOURCE, points, None)
}

/// Injects a `Touch` packet that came from `source`, mapped onto `target_display` (a GDI device
/// name) or, without one, onto the session's target display.
pub fn inject_touch_from(
    source: InputSource,
    points: &[TouchPoint],
    target_display: Option<&str>,
) -> Result<(), String> {
    inject_touch_with(source, points, target_display, &UNRESTRICTED).map(|_| ())
}

/// Injects a `Touch` packet from `source` under that device's effective settings: nothing
/// when touch is not allowed for it, and nothing while its own pen is in range and palm
/// rejection is on for it (its contacts are lifted then). Says what became of the packet.
pub fn inject_touch_with(
    source: InputSource,
    points: &[TouchPoint],
    target_display: Option<&str>,
    settings: &InputSettings,
) -> Result<Injection, String> {
    inject_touch_mapped(source, points, &PointerMapping::whole(target_rect_for(target_display)), settings)
}

/// `inject_touch_with` through a `PointerMapping`: positions on the picture go to the display,
/// a finger that goes down in a bar beside the picture is ignored, and one that was dragged
/// off the picture is held at its edge until it lifts.
pub fn inject_touch_mapped(
    source: InputSource,
    points: &[TouchPoint],
    mapping: &PointerMapping,
    settings: &InputSettings,
) -> Result<Injection, String> {
    // The permission and palm checks come first, so a dry run reports the same reasons a
    // real run would and only says "dry run" for a packet that would have been injected.
    let mut state = injector().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !settings.allows_touch() || !state.touch_allowed(source) {
        state.release_touch_of(source);
        return Ok(Injection::Ignored(IgnoreReason::NotAllowed));
    }
    if state.palm.blocks_touch(source, settings, Instant::now()) {
        state.release_touch_of(source);
        return Ok(Injection::Ignored(IgnoreReason::PalmRejection));
    }
    let inputs: Vec<TouchInput> = points
        .iter()
        .filter_map(|point| {
            let wire = (point.x, point.y);
            let tracked = state.touch.slot_of(source, point.pointer_id).is_some();
            let (x, y) = match mapping.map(point.x, point.y) {
                Mapped::At(x, y) => {
                    trace(source, "touch", wire, Some((x, y)), "mapped", point.down && !tracked);
                    (x, y)
                }
                // Already down (or lifting): it stays on the picture's edge.
                Mapped::Outside if tracked => {
                    let pixel = mapping.map_clamped(point.x, point.y);
                    trace(source, "touch", wire, Some(pixel), "clamped", false);
                    pixel
                }
                Mapped::Outside => {
                    trace(source, "touch", wire, None, "outside", point.down);
                    return None;
                }
            };
            Some(TouchInput { pointer_id: point.pointer_id, down: point.down, x, y })
        })
        .collect();
    if !crate::input_inject::injection_enabled() {
        return Ok(Injection::Ignored(IgnoreReason::DryRun));
    }
    if inputs.is_empty() && !points.is_empty() {
        return Ok(Injection::Ignored(IgnoreReason::OutsidePicture));
    }
    let frame = state.touch.apply_from(source, &inputs);
    let result = state.send_touch(&frame);
    ensure_refresher(&mut state);
    result.map(|()| Injection::Applied)
}

/// Injects a `Pen` packet. Does nothing in a dry run.
pub fn inject_pen(packet: &PenPacket) -> Result<(), String> {
    inject_pen_from(LOCAL_SOURCE, packet, None)
}

/// Injects a `Pen` packet that came from `source`, mapped like `inject_touch_from`.
///
/// Only the device that owns the pen is injected; see `PenOwnership`. A packet from another
/// device is dropped and returns `Ok`.
pub fn inject_pen_from(
    source: InputSource,
    packet: &PenPacket,
    target_display: Option<&str>,
) -> Result<(), String> {
    inject_pen_with(source, packet, target_display, &UNRESTRICTED).map(|_| ())
}

/// Injects a `Pen` packet from `source` under that device's effective settings (pressure,
/// tilt, eraser and barrel handling). The pen's range state is noted for palm rejection
/// whether or not the pen itself is injected; a pen that enters range lifts the touch
/// contacts of its own device when palm rejection is on for it.
pub fn inject_pen_with(
    source: InputSource,
    packet: &PenPacket,
    target_display: Option<&str>,
    settings: &InputSettings,
) -> Result<Injection, String> {
    inject_pen_mapped(source, packet, &PointerMapping::whole(target_rect_for(target_display)), settings)
}

/// `inject_pen_with` through a `PointerMapping`. A pen over a bar beside the picture is out
/// of range for the host; a pen that is drawing and slides off the picture stays on its edge.
pub fn inject_pen_mapped(
    source: InputSource,
    packet: &PenPacket,
    mapping: &PointerMapping,
    settings: &InputSettings,
) -> Result<Injection, String> {
    let in_range = packet.flags & (PEN_WIRE_CONTACT | PEN_WIRE_IN_RANGE) != 0;
    let wire = (packet.x, packet.y);
    let mut state = injector().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let drawing = state.pen_owner.owner() == Some(source) && state.pen.in_contact();
    // Where the pen is, and the flags as the host sees them: a pen over a bar has left range.
    let (pixel, flags) = match mapping.map(packet.x, packet.y) {
        Mapped::At(x, y) => {
            if in_range {
                trace(source, "pen", wire, Some((x, y)), "mapped", false);
            }
            ((x, y), packet.flags)
        }
        Mapped::Outside if drawing && packet.flags & PEN_WIRE_CONTACT != 0 => {
            let pixel = mapping.map_clamped(packet.x, packet.y);
            trace(source, "pen", wire, Some(pixel), "clamped", false);
            (pixel, packet.flags)
        }
        Mapped::Outside => {
            if in_range {
                trace(source, "pen", wire, None, "outside", false);
            }
            (mapping.map_clamped(packet.x, packet.y), packet.flags & !(PEN_WIRE_CONTACT | PEN_WIRE_IN_RANGE))
        }
    };
    let packet = PenPacket {
        flags,
        x: packet.x,
        y: packet.y,
        pressure: packet.pressure,
        rotation: packet.rotation,
        tilt: packet.tilt,
    };
    let now = Instant::now();
    state.palm.note_pen(source, in_range, now);
    if !crate::input_inject::injection_enabled() {
        // A dry run keeps the palm state and reports the reason a real run would.
        return Ok(Injection::Ignored(if !settings.allows_pen() || !state.pen_allowed(source) {
            IgnoreReason::NotAllowed
        } else if !state.pen_owner.admits(source) {
            IgnoreReason::PenInUse
        } else {
            IgnoreReason::DryRun
        }));
    }
    let sample = PenSample::from_packet_at(&packet, pixel).with_settings(settings);

    if state.palm.blocks_touch(source, settings, now) {
        state.release_touch_of(source);
    }
    if !settings.allows_pen() || !state.pen_allowed(source) {
        state.release_pen_of(source);
        return Ok(Injection::Ignored(IgnoreReason::NotAllowed));
    }
    if !state.pen_owner.admits(source) {
        return Ok(Injection::Ignored(IgnoreReason::PenInUse));
    }
    let frames = state.pen.apply(sample);
    let result = state.send_pen(&frames);
    if result.is_ok() {
        let in_range = state.pen.in_range();
        state.pen_owner.settle(source, in_range);
    }
    ensure_refresher(&mut state);
    result.map(|()| Injection::Applied)
}

/// Whether the pen of `source` is in range as far as its packets say (palm rejection state).
pub fn source_pen_in_range(source: InputSource) -> bool {
    injector()
        .lock()
        .map(|state| state.palm.pen_in_range(source))
        .unwrap_or(false)
}

/// Lifts every injected touch contact. Returns how many were down.
pub fn release_touch() -> usize {
    injector()
        .lock()
        .map(|mut state| state.release_touch())
        .unwrap_or(0)
}

/// Lifts the injected pen and takes it out of range. Returns whether it was in range.
pub fn release_pen() -> bool {
    injector()
        .lock()
        .map(|mut state| state.release_pen())
        .unwrap_or(false)
}

/// Lifts every touch contact and the pen. Returns how many pointers were released.
///
/// Called when the connection ends so a dropped link cannot leave a finger or pen stuck down.
pub fn release_all() -> usize {
    let Ok(mut state) = injector().lock() else {
        return 0;
    };
    let touches = state.release_touch();
    let pen = state.release_pen();
    touches + usize::from(pen)
}

/// Lifts the touch contacts of one source, and the pen when that source owns it. The other
/// sources' pointers stay as they are. Returns how many pointers were released.
///
/// Called when a device disconnects.
pub fn release_source(source: InputSource) -> usize {
    let Ok(mut state) = injector().lock() else {
        return 0;
    };
    let touches = state.release_touch_of(source);
    let pen = state.release_pen_of(source);
    state.palm.forget(source);
    touches + usize::from(pen)
}

/// Starts the thread that keeps stationary pointers alive, if it is needed and not running.
fn ensure_refresher(state: &mut Injector) {
    if state.refresher_running || !state.has_active_pointers() {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("pointer-refresh".to_string())
        .spawn(|| loop {
            std::thread::sleep(REFRESH_POLL);
            if !refresh_tick() {
                break;
            }
        });
    state.refresher_running = spawned.is_ok();
}

/// One pass of the refresh thread. Returns `false` when the thread should stop.
///
/// Permissions need no check here: `set_source_permissions` releases what a revoked permission
/// held at the moment it is revoked.
fn refresh_tick() -> bool {
    let Ok(mut state) = injector().lock() else {
        return false;
    };
    if !crate::input_inject::injection_enabled() {
        state.release_touch();
        state.release_pen();
    } else {
        if state.touch.active_count() > 0 && is_stale(state.last_touch_frame) {
            let frame = state.touch.refresh();
            let _ = state.send_touch(&frame);
        }
        if is_stale(state.last_pen_frame) {
            if let Some(frame) = state.pen.refresh() {
                let _ = state.send_pen(&[frame]);
            }
        }
    }

    if state.has_active_pointers() {
        true
    } else {
        state.refresher_running = false;
        false
    }
}

fn is_stale(last_frame: Option<Instant>) -> bool {
    last_frame.map_or(true, |at| at.elapsed() >= REFRESH_AFTER)
}

// ---------------------------------------------------------------------------------------------
// Windows backend
// ---------------------------------------------------------------------------------------------

#[cfg(windows)]
mod platform {
    use std::time::Instant;

    use windows::core::{s, w, PCWSTR};
    use windows::Win32::Foundation::{BOOL, POINT, RECT};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplaySettingsExW, DEVMODEW, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_FLAGS,
    };
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::Win32::UI::Controls::{
        HSYNTHETICPOINTERDEVICE, POINTER_FEEDBACK_DEFAULT, POINTER_FEEDBACK_MODE,
        POINTER_TYPE_INFO, POINTER_TYPE_INFO_0,
    };
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::Input::Pointer::{
        POINTER_FLAGS, POINTER_INFO, POINTER_PEN_INFO, POINTER_TOUCH_INFO,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, PEN_MASK_PRESSURE, PEN_MASK_TILT_X, PEN_MASK_TILT_Y,
        POINTER_INPUT_TYPE, PT_PEN, PT_TOUCH, SM_CXSCREEN, SM_CYSCREEN, TOUCH_MASK_CONTACTAREA,
        TOUCH_MASK_ORIENTATION, TOUCH_MASK_PRESSURE,
    };

    use super::{PenFrame, ScreenRect, TouchContact, DEVICE_RETRY_AFTER, MAX_TOUCH_CONTACTS};

    /// Half the side of the square reported as a finger's contact area, in pixels.
    const TOUCH_CONTACT_RADIUS: i32 = 2;

    type CreateFn = unsafe extern "system" fn(
        POINTER_INPUT_TYPE,
        u32,
        POINTER_FEEDBACK_MODE,
    ) -> HSYNTHETICPOINTERDEVICE;
    type InjectFn =
        unsafe extern "system" fn(HSYNTHETICPOINTERDEVICE, *const POINTER_TYPE_INFO, u32) -> BOOL;
    type DestroyFn = unsafe extern "system" fn(HSYNTHETICPOINTERDEVICE);

    #[derive(Clone, Copy)]
    struct Api {
        create: CreateFn,
        inject: InjectFn,
        destroy: DestroyFn,
    }

    /// The synthetic pointer API, looked up at run time.
    ///
    /// It only exists on Windows 10 1809 and later. Importing it statically would stop the
    /// whole program from starting on an older system; this way only pointer injection fails.
    fn api() -> Result<Api, String> {
        static API: std::sync::OnceLock<Option<Api>> = std::sync::OnceLock::new();
        API.get_or_init(|| unsafe {
            let user32 = GetModuleHandleW(w!("user32.dll")).ok()?;
            let create = GetProcAddress(user32, s!("CreateSyntheticPointerDevice"))?;
            let inject = GetProcAddress(user32, s!("InjectSyntheticPointerInput"))?;
            let destroy = GetProcAddress(user32, s!("DestroySyntheticPointerDevice"))?;
            // Pointer coordinates are physical pixels, which is what the display queries
            // below return. Make sure Windows does not rescale them for this process. This
            // fails harmlessly when the awareness is already set (as it is for the GUI).
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            Some(Api {
                create: std::mem::transmute::<_, CreateFn>(create),
                inject: std::mem::transmute::<_, InjectFn>(inject),
                destroy: std::mem::transmute::<_, DestroyFn>(destroy),
            })
        })
        .ok_or_else(|| {
            "Touch and pen injection need Windows 10 version 1809 or later".to_string()
        })
    }

    #[derive(Clone, Copy)]
    pub enum DeviceKind {
        Touch,
        Pen,
    }

    #[derive(Clone, Copy)]
    pub struct OpenDevice {
        api: Api,
        handle: HSYNTHETICPOINTERDEVICE,
    }

    /// A synthetic pointer device, created on first use and reused.
    #[derive(Default)]
    pub struct Device {
        open: Option<OpenDevice>,
        failed: Option<(Instant, String)>,
    }

    impl Device {
        pub fn open(&mut self, kind: DeviceKind) -> Result<OpenDevice, String> {
            if let Some(open) = self.open {
                return Ok(open);
            }
            if let Some((at, error)) = &self.failed {
                if at.elapsed() < DEVICE_RETRY_AFTER {
                    return Err(error.clone());
                }
            }
            match create(kind) {
                Ok(open) => {
                    self.failed = None;
                    self.open = Some(open);
                    Ok(open)
                }
                Err(error) => {
                    self.failed = Some((Instant::now(), error.clone()));
                    Err(error)
                }
            }
        }

        pub fn close(&mut self) {
            if let Some(open) = self.open.take() {
                unsafe { (open.api.destroy)(open.handle) };
            }
        }
    }

    fn create(kind: DeviceKind) -> Result<OpenDevice, String> {
        let api = api()?;
        let (pointer_type, max_count, name) = match kind {
            DeviceKind::Touch => (PT_TOUCH, MAX_TOUCH_CONTACTS as u32, "touch"),
            DeviceKind::Pen => (PT_PEN, 1, "pen"),
        };
        let handle = unsafe { (api.create)(pointer_type, max_count, POINTER_FEEDBACK_DEFAULT) };
        if handle.0 == 0 {
            let error = windows::core::Error::from_win32();
            return Err(format!(
                "Could not create the synthetic {name} device: {}",
                error.message()
            ));
        }
        Ok(OpenDevice { api, handle })
    }

    fn inject(device: OpenDevice, infos: &[POINTER_TYPE_INFO], what: &str) -> Result<(), String> {
        let ok = unsafe { (device.api.inject)(device.handle, infos.as_ptr(), infos.len() as u32) };
        if ok.as_bool() {
            Ok(())
        } else {
            let error = windows::core::Error::from_win32();
            Err(format!(
                "Injecting {what} input failed: {} (an elevated or secure-desktop window may have focus)",
                error.message()
            ))
        }
    }

    pub fn send_touch(device: OpenDevice, frame: &[TouchContact]) -> Result<(), String> {
        let origin = crate::display_layout::virtual_origin();
        let infos: Vec<POINTER_TYPE_INFO> = frame
            .iter()
            .map(|contact| {
                // Desktop pixel to the injection API's space; see the module comment.
                let (x, y) = super::injection_point((contact.x, contact.y), origin);
                let location = POINT { x, y };
                let touch = POINTER_TOUCH_INFO {
                    pointerInfo: POINTER_INFO {
                        pointerType: PT_TOUCH,
                        pointerId: contact.slot,
                        pointerFlags: POINTER_FLAGS(contact.phase.pointer_flags()),
                        ptPixelLocation: location,
                        ..Default::default()
                    },
                    touchMask: TOUCH_MASK_CONTACTAREA
                        | TOUCH_MASK_ORIENTATION
                        | TOUCH_MASK_PRESSURE,
                    rcContact: RECT {
                        left: x.saturating_sub(TOUCH_CONTACT_RADIUS),
                        top: y.saturating_sub(TOUCH_CONTACT_RADIUS),
                        right: x.saturating_add(TOUCH_CONTACT_RADIUS),
                        bottom: y.saturating_add(TOUCH_CONTACT_RADIUS),
                    },
                    orientation: 90,
                    pressure: 512,
                    ..Default::default()
                };
                POINTER_TYPE_INFO {
                    r#type: PT_TOUCH,
                    Anonymous: POINTER_TYPE_INFO_0 { touchInfo: touch },
                }
            })
            .collect();
        inject(device, &infos, "touch")
    }

    pub fn send_pen(device: OpenDevice, frame: &PenFrame) -> Result<(), String> {
        let mut mask = PEN_MASK_PRESSURE;
        let (tilt_x, tilt_y) = match frame.tilt {
            Some(tilt) => {
                mask |= PEN_MASK_TILT_X | PEN_MASK_TILT_Y;
                tilt
            }
            None => (0, 0),
        };
        let pen = POINTER_PEN_INFO {
            pointerInfo: POINTER_INFO {
                pointerType: PT_PEN,
                pointerId: 0,
                pointerFlags: POINTER_FLAGS(frame.pointer_flags),
                ptPixelLocation: {
                    let (x, y) = super::injection_point((frame.x, frame.y), crate::display_layout::virtual_origin());
                    POINT { x, y }
                },
                ..Default::default()
            },
            penFlags: frame.pen_flags,
            penMask: mask,
            pressure: frame.pressure,
            rotation: 0,
            tiltX: tilt_x,
            tiltY: tilt_y,
        };
        let info = POINTER_TYPE_INFO {
            r#type: PT_PEN,
            Anonymous: POINTER_TYPE_INFO_0 { penInfo: pen },
        };
        inject(device, &[info], "pen")
    }

    pub fn primary_rect() -> ScreenRect {
        // A null device name means the display the calling thread is on: the primary one.
        query_rect(PCWSTR::null())
            .filter(|rect| rect.left == 0 && rect.top == 0)
            .unwrap_or_else(|| {
                let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
                let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
                ScreenRect {
                    left: 0,
                    top: 0,
                    width: width.max(1),
                    height: height.max(1),
                }
            })
    }

    /// Position and size of a display in physical pixels, with its rotation applied.
    fn query_rect(device_name: PCWSTR) -> Option<ScreenRect> {
        let mut devmode = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let ok = unsafe {
            EnumDisplaySettingsExW(
                device_name,
                ENUM_CURRENT_SETTINGS,
                &mut devmode,
                ENUM_DISPLAY_SETTINGS_FLAGS(0),
            )
        };
        if !ok.as_bool() || devmode.dmPelsWidth == 0 || devmode.dmPelsHeight == 0 {
            return None;
        }
        let position = unsafe { devmode.Anonymous1.Anonymous2.dmPosition };
        Some(ScreenRect {
            left: position.x,
            top: position.y,
            width: devmode.dmPelsWidth.min(i32::MAX as u32) as i32,
            height: devmode.dmPelsHeight.min(i32::MAX as u32) as i32,
        })
    }
}

#[cfg(not(windows))]
mod platform {
    use super::{PenFrame, ScreenRect, TouchContact};

    const UNSUPPORTED: &str = "Touch and pen injection are only supported on Windows";

    #[derive(Clone, Copy)]
    pub enum DeviceKind {
        Touch,
        Pen,
    }

    #[derive(Clone, Copy)]
    pub struct OpenDevice;

    #[derive(Default)]
    pub struct Device;

    impl Device {
        pub fn open(&mut self, _kind: DeviceKind) -> Result<OpenDevice, String> {
            Err(UNSUPPORTED.to_string())
        }

        pub fn close(&mut self) {}
    }

    pub fn send_touch(_device: OpenDevice, _frame: &[TouchContact]) -> Result<(), String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn send_pen(_device: OpenDevice, _frame: &PenFrame) -> Result<(), String> {
        Err(UNSUPPORTED.to_string())
    }

    pub fn primary_rect() -> ScreenRect {
        ScreenRect {
            left: 0,
            top: 0,
            width: 1920,
            height: 1080,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: ScreenRect = ScreenRect {
        left: 0,
        top: 0,
        width: 1920,
        height: 1080,
    };

    const DOWN: u32 = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_DOWN;
    const MOVE: u32 = POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_UPDATE;
    const HOVER: u32 = POINTER_FLAG_INRANGE | POINTER_FLAG_UPDATE;

    fn touch(pointer_id: u8, down: bool, x: i32, y: i32) -> TouchInput {
        TouchInput {
            pointer_id,
            down,
            x,
            y,
        }
    }

    fn contact(slot: u32, x: i32, y: i32, phase: ContactPhase) -> TouchContact {
        TouchContact { slot, x, y, phase }
    }

    fn pen(flags: u8, x: i16, y: i16, pressure: i16) -> PenSample {
        PenSample::from_packet(
            &PenPacket {
                flags,
                x,
                y,
                pressure,
                rotation: 0,
                tilt: 0,
            },
            HD,
        )
    }

    #[test]
    fn maps_edges_to_first_and_last_pixel() {
        assert_eq!(map_to_pixel(0, 0, HD), (0, 0));
        assert_eq!(map_to_pixel(32767, 32767, HD), (1919, 1079));
    }

    #[test]
    fn maps_the_middle() {
        let (x, y) = map_to_pixel(16384, 16384, HD);
        assert!((959..=960).contains(&x), "x {x}");
        assert!((539..=540).contains(&y), "y {y}");
    }

    #[test]
    fn maps_onto_a_monitor_with_a_negative_origin() {
        let left_of_primary = ScreenRect {
            left: -2560,
            top: -360,
            width: 2560,
            height: 1440,
        };
        assert_eq!(map_to_pixel(0, 0, left_of_primary), (-2560, -360));
        assert_eq!(map_to_pixel(32767, 32767, left_of_primary), (-1, 1079));
        let (x, y) = map_to_pixel(16384, 16384, left_of_primary);
        assert!((-1281..=-1280).contains(&x), "x {x}");
        assert!((359..=360).contains(&y), "y {y}");
    }

    #[test]
    fn mapping_is_monotonic_and_stays_inside_the_rect() {
        let rect = ScreenRect {
            left: -100,
            top: 50,
            width: 300,
            height: 7,
        };
        let mut previous = i32::MIN;
        for value in (0..=32767).step_by(13) {
            let (x, y) = map_to_pixel(value, value, rect);
            assert!(x >= previous);
            assert!((-100..200).contains(&x));
            assert!((50..57).contains(&y));
            previous = x;
        }
    }

    #[test]
    fn mapping_clamps_out_of_range_values() {
        assert_eq!(map_to_pixel(-1, i16::MIN, HD), (0, 0));
        assert_eq!(map_axis(i16::MAX, 0, 1920), 1919);
        // Degenerate rectangles do not panic or leave the origin.
        assert_eq!(map_axis(32767, 10, 0), 10);
        assert_eq!(map_axis(32767, 10, -5), 10);
        assert_eq!(map_axis(32767, i32::MAX, i32::MAX), i32::MAX);
    }

    #[test]
    fn scales_pressure_to_windows_range() {
        assert_eq!(pen_pressure(0), 0);
        assert_eq!(pen_pressure(32767), 1024);
        assert_eq!(pen_pressure(16384), 512);
        assert_eq!(pen_pressure(-5), 0);
        assert_eq!(pen_pressure(i16::MIN), 0);
    }

    #[test]
    fn no_tilt_is_reported_as_none() {
        assert_eq!(pen_tilt(0, 0), None);
        assert_eq!(pen_tilt(0, 12345), None);
        assert_eq!(pen_tilt(-100, 0), None);
    }

    #[test]
    fn converts_tilt_at_the_cardinal_directions() {
        const TILT_45: i16 = 16384;
        const QUARTER_TURN: i16 = 16384;
        // Tip toward the top: the pen leans toward the user.
        assert_eq!(pen_tilt(TILT_45, 0), Some((0, 45)));
        // Tip toward the right (clockwise): the pen leans left.
        assert_eq!(pen_tilt(TILT_45, QUARTER_TURN), Some((-45, 0)));
        // Tip toward the bottom: the pen leans away from the user.
        assert_eq!(pen_tilt(TILT_45, 32767), Some((0, -45)));
        assert_eq!(pen_tilt(TILT_45, -32767), Some((0, -45)));
        // Tip toward the left: the pen leans right.
        assert_eq!(pen_tilt(TILT_45, -QUARTER_TURN), Some((45, 0)));
    }

    #[test]
    fn tilt_stays_in_range_at_the_extremes() {
        // A pen lying flat is capped at 89 degrees and does not leak into the other axis.
        assert_eq!(pen_tilt(32767, 0), Some((0, 89)));
        assert_eq!(pen_tilt(32767, 16384), Some((-89, 0)));
        assert_eq!(pen_tilt(32767, -16384), Some((89, 0)));
        assert_eq!(pen_tilt(32767, i16::MIN), Some((0, -89)));
        for tilt in [1, 100, 8000, 16384, 30000, 32767] {
            for rotation in (i16::MIN..=i16::MAX).step_by(997) {
                let (x, y) = pen_tilt(tilt, rotation).expect("tilted");
                assert!((-90..=90).contains(&x) && (-90..=90).contains(&y));
            }
        }
    }

    #[test]
    fn diagonal_tilt_splits_between_both_axes() {
        // 45 degrees of tilt toward the top right: atan(tan(45) * sin(45)) = 35.26 degrees.
        assert_eq!(pen_tilt(16384, 8192), Some((-35, 35)));
    }

    #[test]
    fn touch_down_move_up() {
        let mut tracker = TouchTracker::default();
        assert_eq!(
            tracker.apply(&[touch(0, true, 10, 20)]),
            vec![contact(0, 10, 20, ContactPhase::Down)]
        );
        assert_eq!(
            tracker.apply(&[touch(0, true, 11, 21)]),
            vec![contact(0, 11, 21, ContactPhase::Update)]
        );
        assert_eq!(
            tracker.apply(&[touch(0, false, 12, 22)]),
            vec![contact(0, 12, 22, ContactPhase::Up)]
        );
        assert_eq!(tracker.active_count(), 0);
    }

    #[test]
    fn touch_frames_carry_every_down_contact() {
        let mut tracker = TouchTracker::default();
        tracker.apply(&[touch(5, true, 10, 10)]);
        // Second finger: only the changed pointer is sent, the first rides along.
        assert_eq!(
            tracker.apply(&[touch(7, true, 50, 50)]),
            vec![
                contact(1, 50, 50, ContactPhase::Down),
                contact(0, 10, 10, ContactPhase::Update),
            ]
        );
        // Move: all pointers are sent.
        assert_eq!(
            tracker.apply(&[touch(5, true, 11, 11), touch(7, true, 51, 51)]),
            vec![
                contact(0, 11, 11, ContactPhase::Update),
                contact(1, 51, 51, ContactPhase::Update),
            ]
        );
        // First finger lifts: the second stays down in the same frame.
        assert_eq!(
            tracker.apply(&[touch(5, false, 11, 11)]),
            vec![
                contact(0, 11, 11, ContactPhase::Up),
                contact(1, 51, 51, ContactPhase::Update),
            ]
        );
        assert_eq!(tracker.active_count(), 1);
        // The freed slot is reused by the next finger.
        assert_eq!(
            tracker.apply(&[touch(9, true, 70, 70)]),
            vec![
                contact(0, 70, 70, ContactPhase::Down),
                contact(1, 51, 51, ContactPhase::Update),
            ]
        );
    }

    #[test]
    fn touch_cancel_lifts_all_pointers() {
        let mut tracker = TouchTracker::default();
        tracker.apply(&[touch(0, true, 1, 1)]);
        tracker.apply(&[touch(1, true, 2, 2)]);
        let frame = tracker.apply(&[touch(0, false, 1, 1), touch(1, false, 2, 2)]);
        assert_eq!(
            frame,
            vec![
                contact(0, 1, 1, ContactPhase::Up),
                contact(1, 2, 2, ContactPhase::Up),
            ]
        );
        assert_eq!(tracker.active_count(), 0);
    }

    #[test]
    fn touch_ignores_packets_that_change_nothing() {
        let mut tracker = TouchTracker::default();
        assert!(tracker.apply(&[]).is_empty());
        // An up for a pointer that was never down.
        assert!(tracker.apply(&[touch(3, false, 5, 5)]).is_empty());
        tracker.apply(&[touch(0, true, 1, 1)]);
        assert!(tracker.apply(&[]).is_empty());
        assert!(tracker.apply(&[touch(3, false, 5, 5)]).is_empty());
        assert_eq!(tracker.active_count(), 1);
    }

    #[test]
    fn touch_uses_each_pointer_once_per_frame() {
        let mut tracker = TouchTracker::default();
        tracker.apply(&[touch(0, true, 1, 1)]);
        let frame = tracker.apply(&[touch(0, false, 2, 2), touch(0, true, 3, 3)]);
        assert_eq!(frame, vec![contact(0, 2, 2, ContactPhase::Up)]);
        assert_eq!(tracker.active_count(), 0);

        let frame = tracker.apply(&[touch(4, true, 1, 1), touch(4, true, 9, 9)]);
        assert_eq!(frame, vec![contact(0, 1, 1, ContactPhase::Down)]);
    }

    #[test]
    fn touch_ignores_contacts_beyond_the_device_limit() {
        let mut tracker = TouchTracker::default();
        let points: Vec<TouchInput> = (0..14).map(|id| touch(id, true, id as i32, 0)).collect();
        let frame = tracker.apply(&points);
        assert_eq!(frame.len(), MAX_TOUCH_CONTACTS);
        assert_eq!(tracker.active_count(), MAX_TOUCH_CONTACTS);
        let mut slots: Vec<u32> = frame.iter().map(|contact| contact.slot).collect();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(slots.len(), MAX_TOUCH_CONTACTS);
        // Lifting a pointer that never got a slot changes nothing.
        assert!(tracker.apply(&[touch(13, false, 0, 0)]).is_empty());
    }

    #[test]
    fn two_devices_get_distinct_contacts_for_the_same_pointer_id() {
        let mut tracker = TouchTracker::default();
        let first = tracker.apply_from(1, &[touch(0, true, 10, 10)]);
        assert_eq!(first, vec![contact(0, 10, 10, ContactPhase::Down)]);

        // Pointer 0 of another device is a second contact, and the frame repeats the first.
        let second = tracker.apply_from(2, &[touch(0, true, 500, 500)]);
        assert_eq!(
            second,
            vec![
                contact(1, 500, 500, ContactPhase::Down),
                contact(0, 10, 10, ContactPhase::Update),
            ]
        );
        assert_eq!(tracker.active_count_of(1), 1);
        assert_eq!(tracker.active_count_of(2), 1);

        // Each device moves and lifts only its own contact.
        let moved = tracker.apply_from(2, &[touch(0, true, 510, 520)]);
        assert_eq!(
            moved,
            vec![
                contact(1, 510, 520, ContactPhase::Update),
                contact(0, 10, 10, ContactPhase::Update),
            ]
        );
        let lifted = tracker.apply_from(1, &[touch(0, false, 10, 10)]);
        assert_eq!(
            lifted,
            vec![
                contact(0, 10, 10, ContactPhase::Up),
                contact(1, 510, 520, ContactPhase::Update),
            ]
        );
        assert_eq!(tracker.active_count_of(1), 0);
        assert_eq!(tracker.active_count_of(2), 1);
    }

    #[test]
    fn an_up_from_one_device_does_not_lift_another_devices_pointer() {
        let mut tracker = TouchTracker::default();
        tracker.apply_from(1, &[touch(3, true, 10, 10)]);
        assert!(tracker.apply_from(2, &[touch(3, false, 10, 10)]).is_empty());
        assert_eq!(tracker.active_count(), 1);
    }

    #[test]
    fn releasing_one_device_keeps_the_others_contacts_down() {
        let mut tracker = TouchTracker::default();
        tracker.apply_from(1, &[touch(0, true, 10, 10), touch(1, true, 20, 20)]);
        tracker.apply_from(2, &[touch(0, true, 300, 300)]);

        let frame = tracker.release_source(1);
        assert_eq!(
            frame,
            vec![
                contact(0, 10, 10, ContactPhase::Cancel),
                contact(1, 20, 20, ContactPhase::Cancel),
                contact(2, 300, 300, ContactPhase::Update),
            ]
        );
        assert_eq!(tracker.active_count(), 1);
        assert_eq!(tracker.active_count_of(2), 1);
        assert!(tracker.release_source(1).is_empty());
        // The freed slots are handed out again; the surviving contact keeps its slot.
        let again = tracker.apply_from(1, &[touch(7, true, 1, 1)]);
        assert_eq!(again[0], contact(0, 1, 1, ContactPhase::Down));
        assert_eq!(again[1], contact(2, 300, 300, ContactPhase::Update));
    }

    #[test]
    fn devices_share_the_contact_limit() {
        let mut tracker = TouchTracker::default();
        let six: Vec<TouchInput> = (0..6).map(|id| touch(id, true, id as i32, 0)).collect();
        assert_eq!(tracker.apply_from(1, &six).len(), 6);
        // Only four slots are left for the second device.
        let frame = tracker.apply_from(2, &six);
        let downs = frame
            .iter()
            .filter(|contact| contact.phase == ContactPhase::Down)
            .count();
        assert_eq!(downs, 4);
        assert_eq!(tracker.active_count(), MAX_TOUCH_CONTACTS);
        assert_eq!(tracker.active_count_of(2), 4);
        let slots: std::collections::HashSet<u32> =
            frame.iter().map(|contact| contact.slot).collect();
        assert_eq!(slots.len(), MAX_TOUCH_CONTACTS);
    }

    #[test]
    fn the_pen_belongs_to_the_device_that_entered_range_first() {
        let mut ownership = PenOwnership::default();
        let mut tracker = PenTracker::default();
        assert!(ownership.admits(1) && ownership.admits(2));

        // Device 1 hovers: it owns the pen.
        tracker.apply(pen(PEN_WIRE_IN_RANGE, 100, 100, 0));
        ownership.settle(1, tracker.in_range());
        assert_eq!(ownership.owner(), Some(1));
        assert!(ownership.admits(1));
        assert!(!ownership.admits(2));

        // It keeps the pen through a stroke.
        tracker.apply(pen(PEN_WIRE_IN_RANGE | PEN_WIRE_CONTACT, 100, 100, 9000));
        ownership.settle(1, tracker.in_range());
        assert!(!ownership.admits(2));
        tracker.apply(pen(PEN_WIRE_IN_RANGE, 100, 100, 0));
        ownership.settle(1, tracker.in_range());
        assert!(!ownership.admits(2));

        // Leaving range frees it for whoever comes next.
        tracker.apply(pen(0, 100, 100, 0));
        ownership.settle(1, tracker.in_range());
        assert_eq!(ownership.owner(), None);
        assert!(ownership.admits(2));
        tracker.apply(pen(PEN_WIRE_IN_RANGE, 5, 5, 0));
        ownership.settle(2, tracker.in_range());
        assert_eq!(ownership.owner(), Some(2));
        assert!(!ownership.admits(1));
    }

    #[test]
    fn an_out_of_range_sample_from_an_idle_device_does_not_take_the_pen() {
        let mut ownership = PenOwnership::default();
        let mut tracker = PenTracker::default();
        assert!(tracker.apply(pen(0, 1, 1, 0)).is_empty());
        ownership.settle(2, tracker.in_range());
        assert_eq!(ownership.owner(), None);
    }

    #[test]
    fn touch_release_all_cancels_every_contact() {
        let mut tracker = TouchTracker::default();
        tracker.apply(&[touch(0, true, 1, 1)]);
        tracker.apply(&[touch(1, true, 2, 2)]);
        assert_eq!(
            tracker.refresh(),
            vec![
                contact(0, 1, 1, ContactPhase::Update),
                contact(1, 2, 2, ContactPhase::Update),
            ]
        );
        assert_eq!(
            tracker.release_all(),
            vec![
                contact(0, 1, 1, ContactPhase::Cancel),
                contact(1, 2, 2, ContactPhase::Cancel),
            ]
        );
        assert_eq!(tracker.active_count(), 0);
        assert!(tracker.release_all().is_empty());
        assert!(tracker.refresh().is_empty());
    }

    #[test]
    fn touch_phases_map_to_pointer_flags() {
        assert_eq!(ContactPhase::Down.pointer_flags(), DOWN);
        assert_eq!(ContactPhase::Update.pointer_flags(), MOVE);
        assert_eq!(ContactPhase::Up.pointer_flags(), POINTER_FLAG_UP);
        assert_eq!(
            ContactPhase::Cancel.pointer_flags(),
            POINTER_FLAG_UP | POINTER_FLAG_CANCELED
        );
    }

    #[test]
    fn decodes_pen_packets() {
        let sample = PenSample::from_packet(
            &PenPacket {
                flags: PEN_WIRE_CONTACT | PEN_WIRE_BARREL,
                x: 32767,
                y: 0,
                pressure: 32767,
                rotation: 0,
                tilt: 16384,
            },
            HD,
        );
        assert!(sample.contact && sample.in_range && sample.barrel);
        assert!(!sample.inverted && !sample.eraser_button);
        assert_eq!((sample.x, sample.y), (1919, 0));
        assert_eq!(sample.pressure, 1024);
        assert_eq!(sample.tilt, Some((0, 45)));

        // Contact implies in range even when the range bit is missing.
        assert!(pen(PEN_WIRE_CONTACT, 0, 0, 0).in_range);
        assert!(pen(PEN_WIRE_IN_RANGE, 0, 0, 0).in_range);
        assert!(!pen(0, 0, 0, 0).in_range);
        assert!(!pen(PEN_WIRE_BARREL, 0, 0, 0).in_range);
    }

    #[test]
    fn maps_pen_buttons_to_pen_flags() {
        assert_eq!(pen(PEN_WIRE_IN_RANGE, 0, 0, 0).pen_flags(), 0);
        assert_eq!(
            pen(PEN_WIRE_IN_RANGE | PEN_WIRE_BARREL, 0, 0, 0).pen_flags(),
            PEN_FLAG_BARREL
        );
        assert_eq!(
            pen(PEN_WIRE_IN_RANGE | PEN_WIRE_ERASER, 0, 0, 0).pen_flags(),
            PEN_FLAG_INVERTED
        );
        assert_eq!(
            pen(PEN_WIRE_CONTACT | PEN_WIRE_ERASER, 0, 0, 0).pen_flags(),
            PEN_FLAG_INVERTED | PEN_FLAG_ERASER
        );
        assert_eq!(
            pen(PEN_WIRE_IN_RANGE | PEN_WIRE_SECONDARY, 0, 0, 0).pen_flags(),
            PEN_FLAG_ERASER
        );
        assert_eq!(
            pen(PEN_WIRE_CONTACT | PEN_WIRE_BARREL | PEN_WIRE_SECONDARY, 0, 0, 0).pen_flags(),
            PEN_FLAG_BARREL | PEN_FLAG_ERASER
        );
    }

    #[test]
    fn pen_hover_down_move_up_hover_out() {
        let mut tracker = PenTracker::default();
        let flags = |frames: &[PenFrame]| -> Vec<u32> {
            frames.iter().map(|frame| frame.pointer_flags).collect()
        };

        let frames = tracker.apply(pen(PEN_WIRE_IN_RANGE, 100, 100, 0));
        assert_eq!(flags(&frames), vec![HOVER]);
        assert_eq!(frames[0].pressure, 0);
        assert!(tracker.in_range() && !tracker.in_contact());

        let frames = tracker.apply(pen(PEN_WIRE_IN_RANGE | PEN_WIRE_CONTACT, 100, 100, 16384));
        assert_eq!(flags(&frames), vec![DOWN]);
        assert_eq!(frames[0].pressure, 512);
        assert!(tracker.in_contact());

        let frames = tracker.apply(pen(PEN_WIRE_CONTACT, 200, 200, 32767));
        assert_eq!(flags(&frames), vec![MOVE]);
        assert_eq!(frames[0].pressure, 1024);

        let frames = tracker.apply(pen(PEN_WIRE_IN_RANGE, 200, 200, 0));
        assert_eq!(flags(&frames), vec![POINTER_FLAG_INRANGE | POINTER_FLAG_UP]);
        assert_eq!(frames[0].pressure, 0);
        assert!(tracker.in_range() && !tracker.in_contact());

        let frames = tracker.apply(pen(PEN_WIRE_IN_RANGE, 300, 300, 0));
        assert_eq!(flags(&frames), vec![HOVER]);

        let frames = tracker.apply(pen(0, 0, 0, 0));
        assert_eq!(flags(&frames), vec![POINTER_FLAG_UPDATE]);
        // The pen leaves from where it last hovered, not from the leaving packet's position.
        assert_eq!(
            (frames[0].x, frames[0].y),
            map_to_pixel(300, 300, HD)
        );
        assert!(!tracker.in_range());

        assert!(tracker.apply(pen(0, 0, 0, 0)).is_empty());
    }

    #[test]
    fn pen_can_touch_down_and_leave_without_hovering() {
        let mut tracker = PenTracker::default();
        let frames = tracker.apply(pen(PEN_WIRE_CONTACT, 10, 10, 1000));
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].pointer_flags, DOWN);

        let frames = tracker.apply(pen(0, 0, 0, 0));
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].pointer_flags, POINTER_FLAG_UP);
        assert!(!tracker.in_range());
    }

    #[test]
    fn pen_in_contact_always_has_pressure() {
        let mut tracker = PenTracker::default();
        let frames = tracker.apply(pen(PEN_WIRE_CONTACT, 10, 10, 0));
        assert_eq!(frames[0].pressure, 1);
        let frames = tracker.apply(pen(PEN_WIRE_CONTACT, 10, 10, -200));
        assert_eq!(frames[0].pressure, 1);
    }

    #[test]
    fn pen_barrel_button_follows_the_packet() {
        let mut tracker = PenTracker::default();
        let frames = tracker.apply(pen(PEN_WIRE_IN_RANGE | PEN_WIRE_BARREL, 10, 10, 0));
        assert_eq!(frames[0].pen_flags, PEN_FLAG_BARREL);
        let frames = tracker.apply(pen(PEN_WIRE_CONTACT | PEN_WIRE_BARREL, 10, 10, 500));
        assert_eq!(frames[0].pointer_flags, DOWN);
        assert_eq!(frames[0].pen_flags, PEN_FLAG_BARREL);
        let frames = tracker.apply(pen(PEN_WIRE_CONTACT, 10, 10, 500));
        assert_eq!(frames[0].pen_flags, 0);
    }

    #[test]
    fn pen_eraser_stroke() {
        let mut tracker = PenTracker::default();
        let frames = tracker.apply(pen(PEN_WIRE_IN_RANGE | PEN_WIRE_ERASER, 10, 10, 0));
        assert_eq!(frames[0].pen_flags, PEN_FLAG_INVERTED);
        let frames = tracker.apply(pen(PEN_WIRE_CONTACT | PEN_WIRE_ERASER, 10, 10, 500));
        assert_eq!(frames[0].pointer_flags, DOWN);
        assert_eq!(frames[0].pen_flags, PEN_FLAG_INVERTED | PEN_FLAG_ERASER);
        let frames = tracker.apply(pen(PEN_WIRE_IN_RANGE | PEN_WIRE_ERASER, 10, 10, 0));
        assert_eq!(frames[0].pointer_flags, POINTER_FLAG_INRANGE | POINTER_FLAG_UP);
        assert_eq!(frames[0].pen_flags, PEN_FLAG_INVERTED);
    }

    #[test]
    fn pen_keeps_its_tip_for_the_whole_stroke() {
        let mut tracker = PenTracker::default();
        tracker.apply(pen(PEN_WIRE_CONTACT, 10, 10, 500));
        // The eraser bit appearing mid-stroke is ignored until the pen lifts.
        let frames = tracker.apply(pen(PEN_WIRE_CONTACT | PEN_WIRE_ERASER, 20, 20, 500));
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].pointer_flags, MOVE);
        assert_eq!(frames[0].pen_flags, 0);
        let frames = tracker.apply(pen(PEN_WIRE_IN_RANGE | PEN_WIRE_ERASER, 20, 20, 0));
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].pointer_flags, POINTER_FLAG_INRANGE | POINTER_FLAG_UP);
        assert_eq!(frames[0].pen_flags, 0);
        // Once hovering, the switch is made by leaving range and coming back inverted.
        let frames = tracker.apply(pen(PEN_WIRE_IN_RANGE | PEN_WIRE_ERASER, 20, 20, 0));
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].pointer_flags, POINTER_FLAG_UPDATE);
        assert_eq!(frames[0].pen_flags, 0);
        assert_eq!(frames[1].pointer_flags, HOVER);
        assert_eq!(frames[1].pen_flags, PEN_FLAG_INVERTED);
        // Steady state again.
        let frames = tracker.apply(pen(PEN_WIRE_IN_RANGE | PEN_WIRE_ERASER, 21, 21, 0));
        assert_eq!(frames.len(), 1);
    }

    #[test]
    fn pen_release_lifts_and_leaves_range() {
        let mut tracker = PenTracker::default();
        assert!(tracker.release().is_empty());
        assert_eq!(tracker.refresh(), None);

        tracker.apply(pen(PEN_WIRE_CONTACT, 10, 10, 500));
        assert_eq!(tracker.refresh().map(|frame| frame.pointer_flags), Some(MOVE));
        let frames = tracker.release();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].pointer_flags, POINTER_FLAG_UP);
        assert!(!tracker.in_range());
        assert!(tracker.release().is_empty());

        tracker.apply(pen(PEN_WIRE_IN_RANGE, 10, 10, 0));
        assert_eq!(tracker.refresh().map(|frame| frame.pointer_flags), Some(HOVER));
        let frames = tracker.release();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].pointer_flags, POINTER_FLAG_UPDATE);
        assert!(!tracker.in_range());
    }

    #[test]
    fn pen_tilt_is_only_sent_when_present() {
        let mut tracker = PenTracker::default();
        let mut sample = pen(PEN_WIRE_CONTACT, 10, 10, 500);
        assert_eq!(tracker.apply(sample)[0].tilt, None);
        sample.tilt = pen_tilt(16384, 0);
        assert_eq!(tracker.apply(sample)[0].tilt, Some((0, 45)));
    }

    fn pen_settings() -> InputSettings {
        InputSettings { palm_rejection: true, palm_linger_ms: 300, ..UNRESTRICTED }
    }

    #[test]
    fn touch_is_ignored_while_the_devices_own_pen_is_in_range_and_for_the_linger_time() {
        let settings = pen_settings();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut palm = PalmGuard::default();
        assert!(!palm.blocks_touch(1, &settings, at(0)), "no pen seen yet");
        palm.note_pen(1, true, at(10));
        assert!(palm.blocks_touch(1, &settings, at(20)));
        assert!(palm.pen_in_range(1));
        // Still in range a long time later: still blocked.
        assert!(palm.blocks_touch(1, &settings, at(60_000)));
        palm.note_pen(1, false, at(60_100));
        assert!(palm.blocks_touch(1, &settings, at(60_100 + 299)), "inside the linger time");
        assert!(!palm.blocks_touch(1, &settings, at(60_100 + 300)), "the linger time is over");
        // Repeated out-of-range packets do not restart the linger time.
        palm.note_pen(1, false, at(60_350));
        assert!(!palm.blocks_touch(1, &settings, at(60_400)));
        // Palm rejection off: never blocked, whatever the pen does.
        let off = InputSettings { palm_rejection: false, ..settings };
        palm.note_pen(1, true, at(61_000));
        assert!(!palm.blocks_touch(1, &off, at(61_001)));
    }

    #[test]
    fn two_devices_with_different_palm_rejection_settings_are_each_handled_by_their_own() {
        let strict = InputSettings { palm_rejection: true, palm_linger_ms: 1_000, ..UNRESTRICTED };
        let short = InputSettings { palm_rejection: true, palm_linger_ms: 100, ..UNRESTRICTED };
        let off = InputSettings { palm_rejection: false, ..UNRESTRICTED };
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut palm = PalmGuard::default();

        // Device 1 (long linger) and device 2 (palm rejection off) both have their pen down.
        palm.note_pen(1, true, at(0));
        palm.note_pen(2, true, at(0));
        assert!(palm.blocks_touch(1, &strict, at(5)));
        assert!(!palm.blocks_touch(2, &off, at(5)), "device 2 has palm rejection off");
        // Device 3 never showed a pen: another device's pen does not block its touch.
        assert!(!palm.blocks_touch(3, &strict, at(5)));

        // Both pens leave at the same moment; device 3's pen comes and goes with a short linger.
        palm.note_pen(1, false, at(1_000));
        palm.note_pen(2, false, at(1_000));
        palm.note_pen(3, true, at(1_000));
        palm.note_pen(3, false, at(1_010));
        // 150 ms later: device 1 still lingers (1000 ms), device 3 is past its 100 ms.
        assert!(palm.blocks_touch(1, &strict, at(1_150)));
        assert!(!palm.blocks_touch(3, &short, at(1_150)));
        assert!(palm.blocks_touch(3, &short, at(1_050)));
        // The same pen history judged with the other device's settings gives the other answer,
        // so it is the settings of the device the touch came from that decide.
        assert!(!palm.blocks_touch(1, &short, at(1_150)));
        assert!(palm.blocks_touch(1, &strict, at(1_999)));
        assert!(!palm.blocks_touch(1, &strict, at(2_000)));

        // A device that disconnects takes its state with it and leaves the others alone.
        palm.note_pen(1, true, at(3_000));
        palm.note_pen(3, true, at(3_000));
        palm.forget(1);
        assert!(!palm.blocks_touch(1, &strict, at(3_001)));
        assert!(palm.blocks_touch(3, &short, at(3_001)));
    }

    #[test]
    fn pen_settings_shape_what_is_reported() {
        let sample = PenSample {
            barrel: true,
            inverted: true,
            eraser_button: true,
            tilt: Some((10, -20)),
            ..pen(PEN_WIRE_CONTACT, 0, 0, 16384)
        };
        // Everything passed on: unchanged.
        assert_eq!(sample.with_settings(&UNRESTRICTED), sample);

        let plain = InputSettings {
            pen_pressure: false,
            pen_tilt: false,
            pen_eraser: false,
            pen_barrel: BarrelMode::Ignore,
            ..UNRESTRICTED
        };
        let shaped = sample.with_settings(&plain);
        assert_eq!(shaped.pressure, crate::input_config::FIXED_PRESSURE);
        assert_eq!(shaped.tilt, None);
        assert!(!shaped.inverted && !shaped.eraser_button && !shaped.barrel);
        assert_eq!(shaped.pen_flags(), 0);

        // The barrel button as eraser: reported as the eraser button, not as the barrel.
        let erasing = InputSettings { pen_barrel: BarrelMode::Eraser, pen_eraser: false, ..UNRESTRICTED };
        let shaped = sample.with_settings(&erasing);
        assert!(shaped.eraser_button && !shaped.barrel && !shaped.inverted);
        assert_eq!(shaped.pen_flags(), PEN_FLAG_ERASER);

        // Two devices with different curves get different pressure from the same packet.
        let firm = InputSettings { pen_pressure_curve: 2.0, ..UNRESTRICTED };
        let soft = InputSettings { pen_pressure_curve: 0.5, ..UNRESTRICTED };
        assert!(sample.with_settings(&firm).pressure < sample.pressure);
        assert!(sample.with_settings(&soft).pressure > sample.pressure);
    }

    #[test]
    fn releasing_with_nothing_down_injects_nothing() {
        // Must not create a synthetic device or touch the desktop.
        let before = injected_frames();
        assert_eq!(release_all(), 0);
        assert_eq!(release_touch(), 0);
        assert!(!release_pen());
        assert!(!has_active_touch());
        assert!(!pen_in_range());
        assert_eq!(injected_frames(), before);
    }
}
