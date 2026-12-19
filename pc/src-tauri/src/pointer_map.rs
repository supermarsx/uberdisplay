//! Which display, and which part of the device's screen, a device's touch and pen map to.
//!
//! Rule: a device's positions land on the display its picture comes from. While a stream to
//! the device is running that is the display the stream captures (remembered here when the
//! stream starts, so changing a setting mid-stream cannot make the two differ); otherwise it
//! is the display `display_layout::resolve_target` gives for the device, which is also what
//! the next stream to it will capture.
//!
//! A device that sets `CAP_FLAG_PICTURE_RECT` in its capabilities sends positions relative
//! to the picture as it shows it, so nothing is compensated here for its bars, zoom or pan.
//! A device that does not (an older app) sends positions normalised against its whole
//! screen and shows the frame as large as fits, so a frame of another shape leaves bars that
//! must not count: the picture's place is worked out here from the frame size (the session
//! configuration) and the device's screen size as it reported it (`DisplayCaps` current
//! size, else `DeviceInfo` screen size).

use std::sync::{Mutex, OnceLock};

use serde::Serialize;

use crate::app_state::SessionLifecycle;
use crate::display_layout::{self, ResolvedTarget};
use crate::input_inject::InputSource;
use crate::pointer_inject::{self, MappedPoint, PointerMapping, ScreenRect};
use crate::stream_geometry::{Plan, UnitRect, ViewMapping};

/// What the running stream was started with.
#[derive(Debug, Clone, PartialEq)]
pub struct StreamBinding {
    pub device_id: String,
    /// The display the stream captures: `None` is the primary display.
    pub capture_id: Option<String>,
    /// The frame and crop the stream was planned with. `None` for a session set up by hand.
    pub plan: Option<Plan>,
}

fn binding() -> &'static Mutex<Option<StreamBinding>> {
    static BINDING: OnceLock<Mutex<Option<StreamBinding>>> = OnceLock::new();
    BINDING.get_or_init(|| Mutex::new(None))
}

/// Remembers what the stream that is starting captures and how it is framed.
pub fn bind_stream(binding_for: StreamBinding) {
    *binding().lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(binding_for);
}

/// The stream stopped: the device follows its saved display again.
pub fn unbind_stream() {
    *binding().lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

pub fn stream_binding() -> Option<StreamBinding> {
    binding().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

/// Everything the mapping of one device is made from, and the mapping itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Resolved {
    pub target: ResolvedTarget,
    /// The target is the one a running stream captures, not the saved one.
    pub from_stream: bool,
    pub mapping: PointerMapping,
    /// The device's screen size in use, when it reported one.
    pub view: Option<(u32, u32)>,
    /// The frame the device shows, when it has a video session.
    pub frame: Option<(u32, u32)>,
    /// The device sends positions relative to its picture (`CAP_FLAG_PICTURE_RECT`).
    pub picture_relative: bool,
}

/// The pure part of `resolve`: everything it depends on is passed in.
#[allow(clippy::too_many_arguments)]
pub fn resolve_with(
    device_id: &str,
    target: ResolvedTarget,
    fallback_rect: ScreenRect,
    from_stream: bool,
    view: Option<(u32, u32)>,
    session_frame: Option<(u32, u32)>,
    plan: Option<&Plan>,
    picture_relative: bool,
) -> Resolved {
    let _ = device_id;
    let rect = match &target.display {
        Some(display) => ScreenRect { left: display.left, top: display.top, width: display.width.max(1), height: display.height.max(1) },
        None => fallback_rect,
    };
    let view = view.filter(|(width, height)| *width > 0 && *height > 0);
    let frame = session_frame.filter(|(width, height)| *width > 0 && *height > 0);
    let view_mapping = match (view, frame) {
        // The plan knows the crop; it only applies while its frame is the one in use.
        (Some(view), Some(frame)) => match plan.filter(|plan| (plan.frame_width, plan.frame_height) == frame) {
            Some(plan) => ViewMapping::for_plan(&Plan { view_width: view.0, view_height: view.1, ..*plan }),
            None => ViewMapping::for_frame(frame, view),
        },
        // No picture on the device, or its screen size is not known: the whole view.
        _ => ViewMapping::IDENTITY,
    };
    // The device already took its bars out: only the host's own crop is left to apply.
    let view_mapping = if picture_relative {
        let known = frame.and_then(|frame| plan.filter(|plan| (plan.frame_width, plan.frame_height) == frame));
        match known {
            Some(plan) => ViewMapping { picture: UnitRect::FULL, ..ViewMapping::for_plan(plan) },
            None => ViewMapping::IDENTITY,
        }
    } else {
        view_mapping
    };
    Resolved { target, from_stream, mapping: PointerMapping { rect, view: view_mapping }, view, frame, picture_relative }
}

/// The mapping for one device right now.
///
/// `is_active` says whether it is the device the stream and the session act on; `view` is the
/// screen size it reported.
pub fn resolve(
    device_id: &str,
    device_target: Option<&str>,
    is_active: bool,
    view: Option<(u32, u32)>,
    picture_relative: bool,
) -> Resolved {
    let session = crate::session_state::snapshot();
    let streaming = is_active && matches!(session.lifecycle, SessionLifecycle::Streaming);
    let bound = stream_binding().filter(|binding| streaming && binding.device_id == device_id);
    let target = match &bound {
        Some(binding) => display_layout::resolve_in(&display_layout::displays(), binding.capture_id.as_deref(), None),
        None => display_layout::resolve_target(device_target),
    };
    let fallback = pointer_inject::rect_of(&ResolvedTarget { capture_id: None, display: None, source: "primary", missing: None });
    let frame = session
        .config
        .as_ref()
        .filter(|_| is_active)
        .map(|config| (config.width.max(0) as u32, config.height.max(0) as u32));
    let plan = bound.as_ref().and_then(|binding| binding.plan.as_ref());
    resolve_with(device_id, target, fallback, bound.is_some(), view, frame, plan, picture_relative)
}

/// The "Pointer mapping" block of a device's diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PointerMappingView {
    /// The display positions land on: its id, or `null` when the displays cannot be listed.
    pub display_id: Option<String>,
    pub display_name: Option<String>,
    /// `device` (saved for the device), `session`, `primary`, or `stream` (the display the
    /// running stream captures).
    pub display_source: &'static str,
    /// The display saved for the device (or the session) is not attached; this is its id.
    pub missing_display: Option<String>,
    /// The mapping rectangle in desktop pixels.
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    /// The top-left corner of the virtual screen; positions are sent to Windows relative to it.
    pub virtual_origin_x: i32,
    pub virtual_origin_y: i32,
    /// The device's screen size, when it reported one.
    pub device_width: Option<u32>,
    pub device_height: Option<u32>,
    /// The frame the device shows, when it has a video session.
    pub frame_width: Option<u32>,
    pub frame_height: Option<u32>,
    /// Where the picture sits on the device's screen, as fractions of it.
    pub picture: UnitRect,
    /// The part of the display the picture shows, as fractions of it.
    pub crop: UnitRect,
    /// Positions in a bar beside the picture are ignored.
    pub has_bars: bool,
    /// The device sends positions relative to its picture; nothing is compensated here.
    pub picture_relative: bool,
    /// What limits the mapping, in plain words; empty when nothing does.
    pub notes: Vec<String>,
    /// The last few positions the device sent and where they went, oldest first.
    pub recent: Vec<MappedPoint>,
}

pub fn view_of(resolved: &Resolved, source: Option<InputSource>, has_video: bool) -> PointerMappingView {
    let mapping = &resolved.mapping;
    let origin = display_layout::virtual_origin();
    let mut notes = Vec::new();
    if let Some(missing) = &resolved.target.missing {
        notes.push(format!(
            "The display saved for this device ({missing}) is not attached. Positions go to {} instead.",
            resolved.target.display.as_ref().map_or("the primary display".to_string(), |display| display.id.clone())
        ));
    }
    if resolved.target.display.is_none() {
        notes.push("The displays could not be listed; the primary display's size is assumed.".to_string());
    }
    if resolved.picture_relative {
        notes.push("The device sends positions relative to its picture, so its bars, zoom and pan are already taken out.".to_string());
    }
    if has_video && !resolved.picture_relative && resolved.view.is_none() {
        notes.push(
            "The device has not reported its screen size, so bars beside the picture cannot be told from the picture: \
             positions are spread over the whole display."
                .to_string(),
        );
    }
    if has_video && !resolved.picture_relative && resolved.view.is_some() && !mapping.view.picture.is_full() {
        notes.push(
            "The picture does not fill the device's screen. Positions are taken from the picture area; touches in the bars are ignored. \
             This assumes the device's screen size above is the size of its picture area in the orientation in use."
                .to_string(),
        );
    }
    PointerMappingView {
        display_id: resolved.target.display.as_ref().map(|display| display.id.clone()),
        display_name: resolved.target.display.as_ref().map(|display| display.name.clone()),
        display_source: if resolved.from_stream { "stream" } else { resolved.target.source },
        missing_display: resolved.target.missing.clone(),
        left: mapping.rect.left,
        top: mapping.rect.top,
        width: mapping.rect.width,
        height: mapping.rect.height,
        virtual_origin_x: origin.0,
        virtual_origin_y: origin.1,
        device_width: resolved.view.map(|view| view.0),
        device_height: resolved.view.map(|view| view.1),
        frame_width: resolved.frame.map(|frame| frame.0),
        frame_height: resolved.frame.map(|frame| frame.1),
        picture: mapping.view.picture,
        crop: mapping.view.crop,
        has_bars: !mapping.view.picture.is_full(),
        picture_relative: resolved.picture_relative,
        notes,
        recent: source.map(pointer_inject::recent_points).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display_layout::{resolve_in, DisplayLayout};
    use crate::pointer_inject::{injection_point, Mapped};
    use crate::stream_geometry::{plan, Anchor, ScalingMode};

    fn display(id: &str, left: i32, top: i32, width: i32, height: i32, primary: bool) -> DisplayLayout {
        DisplayLayout {
            id: id.to_string(),
            name: String::new(),
            active: true,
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

    /// The reported desk: the primary at the bottom, three displays above it.
    fn desk() -> Vec<DisplayLayout> {
        vec![
            display(r"\\.\DISPLAY1", 0, 0, 2560, 1440, true),
            display(r"\\.\DISPLAY4", 347, -1080, 1920, 1080, false),
            display(r"\\.\DISPLAY6", 2267, -1084, 1920, 1080, false),
            display(r"\\.\DISPLAY5", -1573, -1085, 1920, 1080, false),
        ]
    }

    const FALLBACK: ScreenRect = ScreenRect { left: 0, top: 0, width: 1920, height: 1080 };
    const ORIGIN: (i32, i32) = (-1573, -1085);
    const TABLET: (u32, u32) = (2800, 1752);

    fn on_display4(view: Option<(u32, u32)>, frame: Option<(u32, u32)>, plan: Option<&Plan>) -> Resolved {
        let target = resolve_in(&desk(), Some(r"\\.\DISPLAY4"), None);
        resolve_with("dev", target, FALLBACK, false, view, frame, plan, false)
    }

    #[test]
    fn the_saved_display_is_the_mapping_rectangle() {
        let resolved = on_display4(None, None, None);
        assert_eq!(resolved.mapping.rect, ScreenRect { left: 347, top: -1080, width: 1920, height: 1080 });
        assert!(resolved.mapping.view.is_identity());
        assert_eq!(resolved.mapping.map(0, 0), Mapped::At(347, -1080));
        assert_eq!(resolved.mapping.map(32767, 32767), Mapped::At(2266, -1));
    }

    #[test]
    fn positions_reach_windows_relative_to_the_virtual_screen_corner() {
        // What was wrong: the desktop pixel (347, -1080) was handed to Windows as it is.
        // Windows reads it relative to the virtual screen's corner at (-1573, -1085), and a
        // negative value is not a position there, so every touch on DISPLAY4 ended up on the
        // lowest row of the virtual screen, which belongs to the primary display.
        let resolved = on_display4(None, None, None);
        let Mapped::At(x, y) = resolved.mapping.map(16384, 16384) else { panic!("mapped") };
        assert_eq!((x, y), (347 + 960, -1080 + 540));
        // Fixed: every corner of DISPLAY4 is a non-negative position inside the virtual screen
        // (5760 x 2525), exactly where the display sits in it.
        assert_eq!(injection_point((347, -1080), ORIGIN), (1920, 5));
        assert_eq!(injection_point((2266, -1), ORIGIN), (3839, 1084));
        assert_eq!(injection_point((x, y), ORIGIN), (2880, 545));
        // The primary display's corner is not (0, 0) for Windows on this desk either.
        assert_eq!(injection_point((0, 0), ORIGIN), (1573, 1085));
        // The display furthest up and left holds the origin.
        assert_eq!(injection_point((-1573, -1085), ORIGIN), (0, 0));
        // A desk with nothing left of or above the primary: nothing changes.
        assert_eq!(injection_point((640, 480), (0, 0)), (640, 480));
    }

    /// Models what Windows did with the unconverted position, to show it explains the report
    /// ("touches land at the bottom of the main screen").
    #[test]
    fn the_old_arithmetic_explains_touches_at_the_bottom_of_the_primary_display() {
        let virtual_size = (5760i64, 2525i64);
        // A negative coordinate read as unsigned is far past the far edge and is brought back
        // to the last row or column of the virtual screen.
        let read = |value: i32, size: i64| (value as u32 as i64).min(size - 1);
        let touched = (347 + 960, -1080 + 540); // middle of DISPLAY4, as it was sent
        let landed = (
            read(touched.0, virtual_size.0) + ORIGIN.0 as i64,
            read(touched.1, virtual_size.1) + ORIGIN.1 as i64,
        );
        // Desktop (-266, 1439): the last row of the desktop. Only the primary display reaches
        // that row (0..2560 x 0..1440), so Windows puts the contact on it, at its bottom edge.
        assert_eq!(landed, (-266, 1439));
        let desk = desk();
        let primary = desk.iter().find(|display| display.primary).unwrap();
        assert_eq!(landed.1, (primary.top + primary.height - 1) as i64);
        assert!(desk.iter().filter(|display| !display.primary).all(|display| (display.top + display.height) as i64 <= landed.1));
    }

    #[test]
    fn a_fitted_picture_maps_from_the_picture_area_and_ignores_the_bars() {
        // 1920x1080 shown on a 2800x1752 device: the picture is 2800x1575, bars above and below.
        let plan = plan((1920, 1080), TABLET, ScalingMode::Fit, false, Anchor::CENTER, false);
        let resolved = on_display4(Some(TABLET), Some((1920, 1080)), Some(&plan));
        let mapping = resolved.mapping;
        // The middle of the device is the middle of the display.
        assert_eq!(mapping.map(16384, 16384), Mapped::At(347 + 960, -1080 + 540));
        // The top-left corner of the picture is 88.5 device rows down: 0.0505 of the height.
        let top = (88.5 / 1752.0 * 32767.0_f64).round() as i16;
        assert_eq!(mapping.map(0, top), Mapped::At(347, -1080));
        // Above it is a bar.
        assert_eq!(mapping.map(100, 300), Mapped::Outside);
        assert_eq!(mapping.map(100, 32700), Mapped::Outside);
        // A drag that leaves the picture stays on its edge.
        assert_eq!(mapping.map_clamped(0, 0), (347, -1080));
        assert_eq!(mapping.map_clamped(32767, 32767), (2266, -1));
        // The same works without the plan, from the frame size alone (a manual session).
        let by_frame = on_display4(Some(TABLET), Some((1920, 1080)), None).mapping;
        assert_eq!(by_frame, mapping);
    }

    #[test]
    fn a_device_held_upright_maps_from_its_band_of_picture() {
        let upright = (1752, 2800);
        let plan = plan((1920, 1080), upright, ScalingMode::Fit, false, Anchor::CENTER, false);
        let frame = (plan.frame_width, plan.frame_height);
        let mapping = on_display4(Some(upright), Some(frame), Some(&plan)).mapping;
        assert_eq!(mapping.map(16384, 16384), Mapped::At(347 + 960, -1080 + 540));
        assert_eq!(mapping.map(16384, 3000), Mapped::Outside);
    }

    #[test]
    fn without_a_picture_or_a_reported_size_the_whole_view_is_the_display() {
        // Not the stream's device: no frame.
        assert!(on_display4(Some(TABLET), None, None).mapping.view.is_identity());
        // The device did not say how large its screen is.
        assert!(on_display4(None, Some((1920, 1080)), None).mapping.view.is_identity());
        assert!(on_display4(Some((0, 0)), Some((1920, 1080)), None).mapping.view.is_identity());
        // A frame of the device's own shape fills it.
        assert!(on_display4(Some(TABLET), Some((2800, 1752)), None).mapping.view.is_identity());
    }

    #[test]
    fn a_device_that_sends_picture_relative_positions_is_not_compensated_twice() {
        // Same fitted picture as above, but the device has already taken its bars out.
        let plan = plan((1920, 1080), TABLET, ScalingMode::Fit, false, Anchor::CENTER, false);
        let target = resolve_in(&desk(), Some(r"\\.\DISPLAY4"), None);
        let resolved = resolve_with("dev", target, FALLBACK, true, Some(TABLET), Some((1920, 1080)), Some(&plan), true);
        assert!(resolved.mapping.view.is_identity());
        assert_eq!(resolved.mapping.map(0, 0), Mapped::At(347, -1080));
        assert_eq!(resolved.mapping.map(32767, 32767), Mapped::At(2266, -1));
        assert!(!view_of(&resolved, None, true).has_bars);
        // The host's own crop still applies: fill shows the middle 1726 columns.
        let fill = crate::stream_geometry::plan((1920, 1080), TABLET, ScalingMode::Fill, false, Anchor::CENTER, true);
        let target = resolve_in(&desk(), Some(r"\\.\DISPLAY4"), None);
        let frame = (fill.frame_width, fill.frame_height);
        let cropped = resolve_with("dev", target, FALLBACK, true, Some(TABLET), Some(frame), Some(&fill), true);
        assert_eq!(cropped.mapping.map(0, 0), Mapped::At(347 + 97, -1080));
    }

    #[test]
    fn a_missing_display_falls_back_to_the_primary_and_is_reported() {
        let target = resolve_in(&desk(), Some(r"\\.\DISPLAY9"), None);
        let resolved = resolve_with("dev", target, FALLBACK, false, None, None, None, false);
        assert_eq!(resolved.mapping.rect, ScreenRect { left: 0, top: 0, width: 2560, height: 1440 });
        let view = view_of(&resolved, None, false);
        assert_eq!(view.missing_display.as_deref(), Some(r"\\.\DISPLAY9"));
        assert_eq!(view.display_source, "primary");
        assert!(view.notes[0].contains("not attached"));
        // Displays cannot be listed at all: the fallback rectangle.
        let blind = resolve_with("dev", resolve_in(&[], None, None), FALLBACK, false, None, None, None, false);
        assert_eq!(blind.mapping.rect, FALLBACK);
    }

    #[test]
    fn the_stream_binding_is_remembered_and_cleared() {
        unbind_stream();
        assert_eq!(stream_binding(), None);
        let bound = StreamBinding { device_id: "dev".to_string(), capture_id: Some(r"\\.\DISPLAY4".to_string()), plan: None };
        bind_stream(bound.clone());
        assert_eq!(stream_binding(), Some(bound));
        unbind_stream();
        assert_eq!(stream_binding(), None);
    }
}
