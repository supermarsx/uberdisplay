//! Where the host's displays are on the desktop, and which one a device drives.
//!
//! One place answers "which display is this device's": the stream captures the display
//! `resolve_target` names and pointer injection maps onto the rectangle it gives, so the
//! picture a device shows and the place its touch and pen land cannot differ.
//!
//! Positions are desktop coordinates in physical pixels: the primary display's top-left is
//! (0, 0), and a display left of or above it has negative coordinates.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;

/// The id a device's display is set to when it shows the test pattern instead of a display.
/// Its touch and pen then land where they would without a display of its own.
pub const TEST_PATTERN_ID: &str = "test-pattern";

/// Whether a saved display id names the test pattern.
pub fn is_test_pattern(id: Option<&str>) -> bool {
    id.is_some_and(|id| id.trim().eq_ignore_ascii_case(TEST_PATTERN_ID))
}

/// How long a look at the displays is reused. Short, so a display that was moved, resized,
/// rotated or unplugged is followed within a moment without asking Windows on every packet.
const LAYOUT_TTL: Duration = Duration::from_millis(250);

/// One display as Windows lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DisplayLayout {
    /// GDI device name, such as `\\.\DISPLAY1`. This is the display id used everywhere.
    pub id: String,
    /// The adapter or driver name Windows gives for it.
    pub name: String,
    /// Part of the desktop. A display that is listed but not attached has no size.
    pub active: bool,
    pub primary: bool,
    pub is_virtual: bool,
    pub left: i32,
    pub top: i32,
    /// Size in pixels as the desktop sees it: a display turned to portrait is taller than wide.
    pub width: i32,
    pub height: i32,
    pub refresh_hz: i32,
    /// 0, 90, 180 or 270.
    pub rotation: u16,
}

impl DisplayLayout {
    /// Attached and with a real size: it can be captured and pointed at.
    pub fn usable(&self) -> bool {
        self.active && self.width > 0 && self.height > 0
    }
}

/// The display a device (or the session) drives, after falling back where needed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedTarget {
    /// The display to capture: `None` is the primary display.
    pub capture_id: Option<String>,
    /// The display in use, when the displays could be listed.
    pub display: Option<DisplayLayout>,
    /// Where the choice came from: `device`, `session` or `primary`.
    pub source: &'static str,
    /// Set when the chosen display is not there and another one is used instead: the id that
    /// was asked for.
    pub missing: Option<String>,
}

/// Picks the display for a device from a list of displays.
///
/// The device's own display wins, then the session's, then the primary one. A display that
/// is named but not attached (unplugged, virtual display removed) falls back to the next in
/// that order, and `missing` says so.
pub fn resolve_in(displays: &[DisplayLayout], device_target: Option<&str>, session_target: Option<&str>) -> ResolvedTarget {
    fn named(target: Option<&str>) -> Option<&str> {
        // The test pattern is not a display: pointer input follows the session's display.
        target.map(str::trim).filter(|id| !id.is_empty() && !id.eq_ignore_ascii_case(TEST_PATTERN_ID))
    }
    let find = |id: &str| displays.iter().find(|display| display.usable() && display.id.eq_ignore_ascii_case(id));
    let mut missing = None;
    for (target, source) in [(named(device_target), "device"), (named(session_target), "session")] {
        let Some(id) = target else { continue };
        match find(id) {
            Some(display) => {
                return ResolvedTarget {
                    capture_id: Some(display.id.clone()),
                    display: Some(display.clone()),
                    source,
                    missing,
                };
            }
            None => {
                missing.get_or_insert_with(|| id.to_string());
            }
        }
    }
    let primary = displays
        .iter()
        .find(|display| display.usable() && display.primary)
        .or_else(|| displays.iter().find(|display| display.usable()));
    ResolvedTarget { capture_id: None, display: primary.cloned(), source: "primary", missing }
}

/// `resolve_in` over the displays attached right now and the session's display target.
pub fn resolve_target(device_target: Option<&str>) -> ResolvedTarget {
    let session = crate::session_state::snapshot().display_target_id;
    resolve_in(&displays(), device_target, session.as_deref())
}

struct Cached {
    at: Instant,
    displays: Vec<DisplayLayout>,
}

fn cache() -> &'static Mutex<Option<Cached>> {
    static CACHE: OnceLock<Mutex<Option<Cached>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

/// Every display Windows lists, attached or not. Reused for a quarter of a second.
pub fn displays() -> Vec<DisplayLayout> {
    let mut guard = cache().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(cached) = guard.as_ref() {
        if cached.at.elapsed() < LAYOUT_TTL {
            return cached.displays.clone();
        }
    }
    let displays = platform::enumerate();
    *guard = Some(Cached { at: Instant::now(), displays: displays.clone() });
    displays
}

/// Forgets the cached look, so the next question asks Windows again.
pub fn invalidate() {
    *cache().lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

/// Top-left corner of the virtual screen (the box around all displays) in desktop
/// coordinates. Negative when a display is left of or above the primary one.
pub fn virtual_origin() -> (i32, i32) {
    platform::virtual_origin()
}

/// The top-left corner of the box around `displays`.
pub fn origin_of(displays: &[DisplayLayout]) -> (i32, i32) {
    let usable = || displays.iter().filter(|display| display.usable());
    (
        usable().map(|display| display.left).min().unwrap_or(0).min(0),
        usable().map(|display| display.top).min().unwrap_or(0).min(0),
    )
}

#[cfg(windows)]
mod platform {
    use windows::core::PCWSTR;
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayDevicesW, EnumDisplaySettingsExW, DEVMODEW, DISPLAY_DEVICEW, DISPLAY_DEVICE_ACTIVE,
        DISPLAY_DEVICE_PRIMARY_DEVICE, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_FLAGS,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN};

    use super::DisplayLayout;

    fn text(buffer: &[u16]) -> String {
        let len = buffer.iter().position(|&ch| ch == 0).unwrap_or(buffer.len());
        String::from_utf16_lossy(buffer.get(..len).unwrap_or(buffer))
    }

    pub fn virtual_origin() -> (i32, i32) {
        unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN)) }
    }

    pub fn enumerate() -> Vec<DisplayLayout> {
        let mut displays = Vec::new();
        // Windows has no documented upper bound; 64 adapters outputs is far past any desktop.
        for index in 0..64u32 {
            let mut device = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
            if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), index, &mut device, 0) }.as_bool() {
                break;
            }
            let name = text(&device.DeviceString);
            let lower = name.to_ascii_lowercase();
            let active = device.StateFlags & DISPLAY_DEVICE_ACTIVE != 0;
            let mut mode = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
            let has_mode = active
                && unsafe {
                    EnumDisplaySettingsExW(
                        PCWSTR::from_raw(device.DeviceName.as_ptr()),
                        ENUM_CURRENT_SETTINGS,
                        &mut mode,
                        ENUM_DISPLAY_SETTINGS_FLAGS(0),
                    )
                }
                .as_bool();
            let (position, orientation) = if has_mode {
                // Valid for a display device: the union holds position and orientation.
                let fields = unsafe { mode.Anonymous1.Anonymous2 };
                (fields.dmPosition, fields.dmDisplayOrientation.0)
            } else {
                (Default::default(), 0)
            };
            displays.push(DisplayLayout {
                id: text(&device.DeviceName),
                name,
                active,
                primary: device.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE != 0,
                is_virtual: lower.contains("virtual") || lower.contains("indirect display") || lower.contains("uberdisplay"),
                left: position.x,
                top: position.y,
                width: if has_mode { mode.dmPelsWidth.min(i32::MAX as u32) as i32 } else { 0 },
                height: if has_mode { mode.dmPelsHeight.min(i32::MAX as u32) as i32 } else { 0 },
                refresh_hz: if has_mode { mode.dmDisplayFrequency.min(i32::MAX as u32) as i32 } else { 0 },
                rotation: match orientation {
                    1 => 90,
                    2 => 180,
                    3 => 270,
                    _ => 0,
                },
            });
        }
        displays
    }
}

#[cfg(not(windows))]
mod platform {
    use super::DisplayLayout;

    pub fn virtual_origin() -> (i32, i32) {
        (0, 0)
    }

    pub fn enumerate() -> Vec<DisplayLayout> {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(id: &str, left: i32, top: i32, width: i32, height: i32, primary: bool) -> DisplayLayout {
        DisplayLayout {
            id: id.to_string(),
            name: "Test display".to_string(),
            active: width > 0,
            primary,
            is_virtual: false,
            left,
            top,
            width,
            height,
            refresh_hz: 60,
            rotation: 0,
        }
    }

    /// The desktop the pointer bug was reported on: three of four displays above or left of
    /// the primary one, plus a listed display that is not attached.
    fn desk() -> Vec<DisplayLayout> {
        vec![
            display(r"\\.\DISPLAY1", 0, 0, 2560, 1440, true),
            display(r"\\.\DISPLAY2", 0, 0, 0, 0, false),
            display(r"\\.\DISPLAY4", 347, -1080, 1920, 1080, false),
            display(r"\\.\DISPLAY5", -1573, -1085, 1920, 1080, false),
            display(r"\\.\DISPLAY6", 2267, -1084, 1920, 1080, false),
        ]
    }

    #[test]
    fn the_device_display_wins_then_the_session_then_the_primary() {
        let desk = desk();
        let own = resolve_in(&desk, Some(r"\\.\DISPLAY4"), Some(r"\\.\DISPLAY6"));
        assert_eq!(own.capture_id.as_deref(), Some(r"\\.\DISPLAY4"));
        assert_eq!((own.source, own.missing.clone()), ("device", None));
        let display = own.display.unwrap();
        assert_eq!((display.left, display.top, display.width, display.height), (347, -1080, 1920, 1080));

        let session = resolve_in(&desk, None, Some(r"\\.\display6"));
        assert_eq!(session.capture_id.as_deref(), Some(r"\\.\DISPLAY6"));
        assert_eq!(session.source, "session");

        for empty in [None, Some(""), Some("  ")] {
            let primary = resolve_in(&desk, empty, None);
            assert_eq!(primary.capture_id, None);
            assert_eq!(primary.source, "primary");
            assert_eq!(primary.display.as_ref().unwrap().id, r"\\.\DISPLAY1");
        }
    }

    #[test]
    fn a_display_that_is_gone_falls_back_and_says_so() {
        let desk = desk();
        // Unplugged: not listed at all.
        let gone = resolve_in(&desk, Some(r"\\.\DISPLAY9"), None);
        assert_eq!(gone.capture_id, None);
        assert_eq!(gone.missing.as_deref(), Some(r"\\.\DISPLAY9"));
        assert_eq!(gone.display.unwrap().id, r"\\.\DISPLAY1");
        // Listed but detached (no size): the same.
        let detached = resolve_in(&desk, Some(r"\\.\DISPLAY2"), Some(r"\\.\DISPLAY5"));
        assert_eq!(detached.capture_id.as_deref(), Some(r"\\.\DISPLAY5"));
        assert_eq!((detached.source, detached.missing.as_deref()), ("session", Some(r"\\.\DISPLAY2")));
        // Nothing listed (not Windows, or the query failed): capture the primary, no rectangle.
        let none = resolve_in(&[], Some(r"\\.\DISPLAY4"), None);
        assert_eq!((none.capture_id, none.display), (None, None));
    }

    #[test]
    fn the_virtual_screen_origin_is_the_corner_of_the_box_around_all_displays() {
        assert_eq!(origin_of(&desk()), (-1573, -1085));
        assert_eq!(origin_of(&[display("a", 0, 0, 1920, 1080, true), display("b", 1920, 0, 1920, 1080, false)]), (0, 0));
        assert_eq!(origin_of(&[]), (0, 0));
    }
}
