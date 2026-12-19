//! The geometry between a source display, the stream frame and a device's screen.
//!
//! Three rectangles are involved:
//!
//! - the **source**: the captured display, in its own pixels;
//! - the **frame**: the encoded picture. The device configures its decoder with the frame
//!   size and shows the frame as large as fits its view, centred, keeping its proportions;
//! - the **view**: the device's screen area. Touch and pen positions arrive normalised
//!   against the whole view, bars included.
//!
//! `plan` decides the frame size and which part of the source goes into it for a scaling
//! mode. `ViewMapping` then takes a position on the view back to a position on the source.
//! Everything here is plain arithmetic, used by the command layer (frame size), by pointer
//! injection (mapping) and by the interface (the "what you get" line), and it is unit-tested
//! for every mode in both orientations.

use serde::{Deserialize, Serialize};

/// Smallest frame side the encoder takes.
pub const MIN_FRAME_SIDE: u32 = 16;

/// How the source display is fitted to the device's screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScalingMode {
    /// Proportions kept, nothing cropped: the frame has the source's shape and the device
    /// shows bars where its screen has another shape.
    #[default]
    Fit,
    /// Proportions kept, no bars: the frame has the device's shape and the source is cropped.
    Fill,
    /// Source pixels unscaled: the frame has the device's size and shows the part of the
    /// source that fits, with a border where the source is smaller.
    OneToOne,
    /// The whole source squeezed into the device's shape. Distorts the picture.
    Stretch,
}

impl ScalingMode {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "fit" => Some(Self::Fit),
            "fill" => Some(Self::Fill),
            "onetoone" | "1:1" | "one-to-one" => Some(Self::OneToOne),
            "stretch" => Some(Self::Stretch),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Fit => "fit",
            Self::Fill => "fill",
            Self::OneToOne => "oneToOne",
            Self::Stretch => "stretch",
        }
    }

    /// The mode needs the stream layer to take a part of the source (a crop rectangle).
    pub fn needs_source_crop(self) -> bool {
        matches!(self, Self::Fill | Self::OneToOne)
    }
}

/// A rectangle in whole pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PixelRect {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

impl PixelRect {
    pub const fn whole(width: u32, height: u32) -> Self {
        Self { left: 0, top: 0, width, height }
    }
}

/// Where the bars are when the frame does not fill the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Bars {
    None,
    TopAndBottom,
    LeftAndRight,
}

/// What `plan` decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// The mode asked for.
    pub requested: ScalingMode,
    /// The mode in effect. Differs from `requested` when the stream layer cannot crop the
    /// source: fill and 1:1 then run as fit.
    pub mode: ScalingMode,
    pub source_width: u32,
    pub source_height: u32,
    pub view_width: u32,
    pub view_height: u32,
    /// The encoded picture. Even on both sides.
    pub frame_width: u32,
    pub frame_height: u32,
    /// The part of the source that is shown, in source pixels.
    pub crop: PixelRect,
    /// Where that part sits in the frame, in frame pixels. Smaller than the frame only for
    /// 1:1 with a source smaller than the view (the rest is border).
    pub content: PixelRect,
    /// The size the frame has on the device's screen.
    pub shown_width: u32,
    pub shown_height: u32,
    pub bars: Bars,
}

/// Position of the shown part within the room there is, each axis 0 (left/top) to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub x: f64,
    pub y: f64,
}

impl Anchor {
    pub const CENTER: Anchor = Anchor { x: 0.5, y: 0.5 };

    fn tidy(self) -> Self {
        let clean = |value: f64| if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.5 };
        Self { x: clean(self.x), y: clean(self.y) }
    }
}

/// Rounds down to an even number, at least `MIN_FRAME_SIDE`.
fn even(value: f64) -> u32 {
    let whole = if value.is_finite() && value > 0.0 { value.round() as u32 } else { 0 };
    (whole & !1).max(MIN_FRAME_SIDE)
}

/// The size `inner` has when it is shown as large as fits `outer`, proportions kept.
fn fit_inside(inner: (u32, u32), outer: (u32, u32)) -> (f64, f64) {
    let scale = f64::min(outer.0 as f64 / inner.0.max(1) as f64, outer.1 as f64 / inner.1.max(1) as f64);
    (inner.0 as f64 * scale, inner.1 as f64 * scale)
}

/// Decides the frame and the source crop.
///
/// `source` is the captured display and `view` the device's screen, both in pixels and in
/// the orientation in use (a display turned to portrait is taller than wide; so is a device
/// held upright). `allow_upscale` lets the frame be larger than the part of the source it
/// shows; without it the device does the enlarging. `crop_supported` says whether the stream
/// layer can take a part of the source; without it fill and 1:1 run as fit.
pub fn plan(
    source: (u32, u32),
    view: (u32, u32),
    requested: ScalingMode,
    allow_upscale: bool,
    anchor: Anchor,
    crop_supported: bool,
) -> Plan {
    let source = (source.0.max(1), source.1.max(1));
    let view = (view.0.max(1), view.1.max(1));
    let anchor = anchor.tidy();
    let mode = if requested.needs_source_crop() && !crop_supported { ScalingMode::Fit } else { requested };
    let whole_source = PixelRect::whole(source.0, source.1);

    let (frame, crop, content) = match mode {
        ScalingMode::Fit => {
            let mut scale = f64::min(view.0 as f64 / source.0 as f64, view.1 as f64 / source.1 as f64);
            if !allow_upscale {
                scale = scale.min(1.0);
            }
            let frame = (even(source.0 as f64 * scale), even(source.1 as f64 * scale));
            (frame, whole_source, PixelRect::whole(frame.0, frame.1))
        }
        ScalingMode::Stretch => {
            let frame = (even(view.0 as f64), even(view.1 as f64));
            (frame, whole_source, PixelRect::whole(frame.0, frame.1))
        }
        ScalingMode::Fill => {
            // The largest part of the source with the view's shape.
            let (crop_w, crop_h) = if source.0 as u64 * view.1 as u64 > view.0 as u64 * source.1 as u64 {
                ((source.1 as f64 * view.0 as f64 / view.1 as f64).round().max(1.0) as u32, source.1)
            } else {
                (source.0, (source.0 as f64 * view.1 as f64 / view.0 as f64).round().max(1.0) as u32)
            };
            let crop_w = crop_w.min(source.0);
            let crop_h = crop_h.min(source.1);
            let crop = PixelRect {
                left: ((source.0 - crop_w) as f64 * anchor.x).round() as u32,
                top: ((source.1 - crop_h) as f64 * anchor.y).round() as u32,
                width: crop_w,
                height: crop_h,
            };
            let mut scale = f64::min(view.0 as f64 / crop_w as f64, view.1 as f64 / crop_h as f64);
            if !allow_upscale {
                scale = scale.min(1.0);
            }
            let frame = (even(crop_w as f64 * scale), even(crop_h as f64 * scale));
            (frame, crop, PixelRect::whole(frame.0, frame.1))
        }
        ScalingMode::OneToOne => {
            let frame = (even(view.0 as f64), even(view.1 as f64));
            let shown = (source.0.min(frame.0), source.1.min(frame.1));
            let crop = PixelRect {
                left: ((source.0 - shown.0) as f64 * anchor.x).round() as u32,
                top: ((source.1 - shown.1) as f64 * anchor.y).round() as u32,
                width: shown.0,
                height: shown.1,
            };
            let content = PixelRect {
                left: ((frame.0 - shown.0) as f64 * anchor.x).round() as u32,
                top: ((frame.1 - shown.1) as f64 * anchor.y).round() as u32,
                width: shown.0,
                height: shown.1,
            };
            (frame, crop, content)
        }
    };

    let shown = fit_inside(frame, view);
    let shown = (shown.0.round() as u32, shown.1.round() as u32);
    // One pixel of rounding is not a bar.
    let bars = if view.1.saturating_sub(shown.1) > 1 {
        Bars::TopAndBottom
    } else if view.0.saturating_sub(shown.0) > 1 {
        Bars::LeftAndRight
    } else {
        Bars::None
    };
    Plan {
        requested,
        mode,
        source_width: source.0,
        source_height: source.1,
        view_width: view.0,
        view_height: view.1,
        frame_width: frame.0,
        frame_height: frame.1,
        crop,
        content,
        shown_width: shown.0.min(view.0),
        shown_height: shown.1.min(view.1),
        bars,
    }
}

/// What the stream layer does with each picture: which part of the source it takes (`crop`)
/// and where that part goes in the encoded frame (`content`); the rest of the frame is black.
/// The GPU scaler and the CPU fallback both work from this, and it is what the stream status
/// reports, so the picture and the pointer mapping cannot disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Placement {
    /// Size of the source picture as captured.
    pub source_width: u32,
    pub source_height: u32,
    /// The part of the source that is shown, in source pixels.
    pub crop: PixelRect,
    /// Size of the encoded frame; even.
    pub frame_width: u32,
    pub frame_height: u32,
    /// Where the crop goes in the frame, in frame pixels.
    pub content: PixelRect,
    /// The crop fills a content rectangle of another shape.
    pub stretched: bool,
    /// The content does not cover the whole frame.
    pub letterboxed: bool,
}

impl Default for PixelRect {
    fn default() -> Self {
        Self::whole(0, 0)
    }
}

impl Placement {
    fn finish(source: (u32, u32), crop: PixelRect, frame: (u32, u32), content: PixelRect) -> Self {
        let shape_differs = (crop.width as u64 * content.height as u64)
            .abs_diff(crop.height as u64 * content.width as u64)
            > (crop.width.max(crop.height) as u64) * 3;
        Self {
            source_width: source.0,
            source_height: source.1,
            crop,
            frame_width: frame.0,
            frame_height: frame.1,
            content,
            stretched: shape_differs,
            letterboxed: content != PixelRect::whole(frame.0, frame.1),
        }
    }

    /// The whole source scaled to the whole frame, whatever their shapes (a size set by hand).
    pub fn whole(source: (u32, u32), frame: (u32, u32)) -> Self {
        let source = (source.0.max(1), source.1.max(1));
        let frame = (even(frame.0 as f64), even(frame.1 as f64));
        Self::finish(source, PixelRect::whole(source.0, source.1), frame, PixelRect::whole(frame.0, frame.1))
    }

    /// `crop` (cut to the source; `None` is all of it) into a frame of `frame` pixels. Without
    /// `stretch` the crop keeps its shape and is centred with black bars; a difference of up
    /// to two pixels from even rounding is absorbed instead of shown as a hairline bar.
    pub fn with_crop(source: (u32, u32), crop: Option<PixelRect>, frame: (u32, u32), stretch: bool) -> Self {
        let source = (source.0.max(1), source.1.max(1));
        let frame = (even(frame.0 as f64), even(frame.1 as f64));
        let crop = crop
            .map(|crop| {
                let left = crop.left.min(source.0 - 1);
                let top = crop.top.min(source.1 - 1);
                PixelRect { left, top, width: crop.width.min(source.0 - left), height: crop.height.min(source.1 - top) }
            })
            .filter(|crop| crop.width > 0 && crop.height > 0)
            .unwrap_or(PixelRect::whole(source.0, source.1));
        let (cw, ch) = (crop.width as u64, crop.height as u64);
        let (fw, fh) = (frame.0 as u64, frame.1 as u64);
        let content = if stretch || cw * fh == ch * fw {
            PixelRect::whole(frame.0, frame.1)
        } else {
            let (mut width, mut height) =
                if cw * fh > ch * fw { (fw, (ch * fw + cw / 2) / cw) } else { ((cw * fh + ch / 2) / ch, fh) };
            width = (width & !1).clamp(2, fw);
            height = (height & !1).clamp(2, fh);
            if fw - width <= 2 {
                width = fw;
            }
            if fh - height <= 2 {
                height = fh;
            }
            PixelRect {
                left: (((fw - width) / 2) & !1) as u32,
                top: (((fh - height) / 2) & !1) as u32,
                width: width as u32,
                height: height as u32,
            }
        };
        Self::finish(source, crop, frame, content)
    }

    /// What a `plan` asks of the stream, for a source that is captured at `captured` pixels.
    /// When the capture's size differs from the one the plan was made for (a mode or DPI
    /// change since), the crop is scaled to the captured size; the second value says so.
    pub fn from_plan(plan: &Plan, captured: (u32, u32)) -> (Self, Option<String>) {
        let planned = (plan.source_width.max(1), plan.source_height.max(1));
        let captured = (captured.0.max(1), captured.1.max(1));
        let frame = (plan.frame_width, plan.frame_height);
        let mut note = None;
        let crop = if planned == captured {
            plan.crop
        } else {
            note = Some(format!(
                "the display is {}x{} now, the plan was made for {}x{}: its crop was scaled",
                captured.0, captured.1, planned.0, planned.1
            ));
            let sx = captured.0 as f64 / planned.0 as f64;
            let sy = captured.1 as f64 / planned.1 as f64;
            let left = ((plan.crop.left as f64 * sx).round() as u32).min(captured.0 - 1);
            let top = ((plan.crop.top as f64 * sy).round() as u32).min(captured.1 - 1);
            PixelRect {
                left,
                top,
                width: ((plan.crop.width as f64 * sx).round() as u32).clamp(1, captured.0 - left),
                height: ((plan.crop.height as f64 * sy).round() as u32).clamp(1, captured.1 - top),
            }
        };
        let content = plan.content;
        let fits = content.width > 0
            && content.height > 0
            && content.left + content.width <= frame.0
            && content.top + content.height <= frame.1;
        if !fits {
            return (Self::with_crop(captured, Some(crop), frame, false), note);
        }
        (Self::finish(captured, crop, frame, content), note)
    }

    pub fn frame_size(&self) -> (u32, u32) {
        (self.frame_width, self.frame_height)
    }

    /// `"crop 97,0 1726x1080 -> 2800x1752"`, `"1:1 in 2800x1752"` and so on, for logs.
    pub fn describe(&self) -> String {
        let (crop, content) = (self.crop, self.content);
        let mut text = if (crop.width, crop.height) == (content.width, content.height) {
            "1:1".to_string()
        } else {
            format!("{}x{} -> {}x{}", crop.width, crop.height, content.width, content.height)
        };
        if crop != PixelRect::whole(self.source_width, self.source_height) {
            text = format!("crop {},{} {text}", crop.left, crop.top);
        }
        if self.letterboxed {
            text.push_str(&format!(" in {}x{}", self.frame_width, self.frame_height));
        }
        if self.stretched {
            text.push_str(" stretched");
        }
        text
    }
}

/// A rectangle as fractions of something else, each value 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnitRect {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl UnitRect {
    pub const FULL: UnitRect = UnitRect { left: 0.0, top: 0.0, width: 1.0, height: 1.0 };

    pub fn is_full(&self) -> bool {
        self.left.abs() < 1e-9 && self.top.abs() < 1e-9 && (self.width - 1.0).abs() < 1e-9 && (self.height - 1.0).abs() < 1e-9
    }
}

/// Takes a position on the device's view to a position on the source display.
///
/// `picture` is where the frame sits on the view, `content` where the shown part of the
/// source sits in the frame, and `crop` which part of the source that is; each as fractions
/// of the view, the frame and the source.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewMapping {
    pub picture: UnitRect,
    pub content: UnitRect,
    pub crop: UnitRect,
}

/// A point this far outside the picture, as a fraction of the view, still counts as on its
/// edge: two steps of the 0..=32767 wire scale, so rounding on the device cannot drop a touch
/// on the last pixel.
const EDGE_SLACK: f64 = 2.0 / 32767.0;

impl ViewMapping {
    /// The frame fills the view and shows the whole source: positions pass through.
    pub const IDENTITY: ViewMapping = ViewMapping { picture: UnitRect::FULL, content: UnitRect::FULL, crop: UnitRect::FULL };

    pub fn is_identity(&self) -> bool {
        self.picture.is_full() && self.content.is_full() && self.crop.is_full()
    }

    /// The mapping for a frame of `frame` pixels shown on a view of `view` pixels, the frame
    /// carrying the whole source. This is all fit and stretch need, and it is what is used
    /// for a session whose plan is not known (a manual connection).
    pub fn for_frame(frame: (u32, u32), view: (u32, u32)) -> Self {
        Self { picture: picture_on_view(frame, view), content: UnitRect::FULL, crop: UnitRect::FULL }
    }

    pub fn for_plan(plan: &Plan) -> Self {
        let frame = (plan.frame_width.max(1) as f64, plan.frame_height.max(1) as f64);
        let source = (plan.source_width.max(1) as f64, plan.source_height.max(1) as f64);
        Self {
            picture: picture_on_view((plan.frame_width, plan.frame_height), (plan.view_width, plan.view_height)),
            content: UnitRect {
                left: plan.content.left as f64 / frame.0,
                top: plan.content.top as f64 / frame.1,
                width: plan.content.width as f64 / frame.0,
                height: plan.content.height as f64 / frame.1,
            },
            crop: UnitRect {
                left: plan.crop.left as f64 / source.0,
                top: plan.crop.top as f64 / source.1,
                width: plan.crop.width as f64 / source.0,
                height: plan.crop.height as f64 / source.1,
            },
        }
    }

    /// The position on the source (each axis 0 to 1) for a position on the view (each axis
    /// 0 to 1). `None` when the position is in a bar or a border.
    pub fn map(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let axis = |value: f64, picture: (f64, f64), content: (f64, f64), crop: (f64, f64)| -> Option<f64> {
            if picture.1 <= 0.0 || content.1 <= 0.0 {
                return None;
            }
            // View -> frame.
            let slack = EDGE_SLACK / picture.1;
            let in_frame = (value - picture.0) / picture.1;
            if !(-slack..=1.0 + slack).contains(&in_frame) {
                return None;
            }
            // Frame -> shown part.
            let in_content = (in_frame.clamp(0.0, 1.0) - content.0) / content.1;
            if !(-slack..=1.0 + slack).contains(&in_content) {
                return None;
            }
            // Shown part -> source.
            Some((crop.0 + in_content.clamp(0.0, 1.0) * crop.1).clamp(0.0, 1.0))
        };
        Some((
            axis(x, (self.picture.left, self.picture.width), (self.content.left, self.content.width), (self.crop.left, self.crop.width))?,
            axis(y, (self.picture.top, self.picture.height), (self.content.top, self.content.height), (self.crop.top, self.crop.height))?,
        ))
    }

    /// Like `map`, but a position outside the picture is brought to its nearest edge. For a
    /// contact that started on the picture and was dragged off it.
    pub fn map_clamped(&self, x: f64, y: f64) -> (f64, f64) {
        let axis = |value: f64, picture: (f64, f64), content: (f64, f64), crop: (f64, f64)| -> f64 {
            let in_frame = if picture.1 > 0.0 { ((value - picture.0) / picture.1).clamp(0.0, 1.0) } else { 0.5 };
            let in_content = if content.1 > 0.0 { ((in_frame - content.0) / content.1).clamp(0.0, 1.0) } else { 0.5 };
            (crop.0 + in_content * crop.1).clamp(0.0, 1.0)
        };
        (
            axis(x, (self.picture.left, self.picture.width), (self.content.left, self.content.width), (self.crop.left, self.crop.width)),
            axis(y, (self.picture.top, self.picture.height), (self.content.top, self.content.height), (self.crop.top, self.crop.height)),
        )
    }
}

/// Where a frame sits on the device's view: as large as fits, centred. This mirrors what the
/// device app does with the decoder's picture.
pub fn picture_on_view(frame: (u32, u32), view: (u32, u32)) -> UnitRect {
    if frame.0 == 0 || frame.1 == 0 || view.0 == 0 || view.1 == 0 {
        return UnitRect::FULL;
    }
    let shown = fit_inside(frame, view);
    let width = (shown.0 / view.0 as f64).min(1.0);
    let height = (shown.1 / view.1 as f64).min(1.0);
    // Less than one pixel of bar is rounding, not a bar.
    let width = if (1.0 - width) * (view.0 as f64) < 1.0 { 1.0 } else { width };
    let height = if (1.0 - height) * (view.1 as f64) < 1.0 { 1.0 } else { height };
    UnitRect { left: (1.0 - width) / 2.0, top: (1.0 - height) / 2.0, width, height }
}

/// The "what you get" line shown next to the scaling control.
pub fn describe(plan: &Plan) -> String {
    let bars = match plan.bars {
        Bars::None => "fills the screen",
        Bars::TopAndBottom => "bars top and bottom",
        Bars::LeftAndRight => "bars left and right",
    };
    let cropped = plan.crop.width < plan.source_width || plan.crop.height < plan.source_height;
    let source = if cropped {
        format!(
            "{}x{} of the display's {}x{}",
            plan.crop.width, plan.crop.height, plan.source_width, plan.source_height
        )
    } else {
        format!("{}x{}", plan.source_width, plan.source_height)
    };
    let sent = if (plan.frame_width, plan.frame_height) == (plan.shown_width, plan.shown_height) {
        String::new()
    } else {
        format!(" (sent as {}x{})", plan.frame_width, plan.frame_height)
    };
    let distorted = if plan.mode == ScalingMode::Stretch
        && (plan.source_width as u64 * plan.view_height as u64).abs_diff(plan.view_width as u64 * plan.source_height as u64)
            > (plan.view_width as u64 * plan.source_height as u64) / 100
    {
        ", distorted"
    } else {
        ""
    };
    format!("{source} -> {}x{} on the device{sent}, {bars}{distorted}", plan.shown_width, plan.shown_height)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDE: (u32, u32) = (1920, 1080); // 16:9 display
    const TABLET: (u32, u32) = (2800, 1752); // 16:10 device, landscape
    const UPRIGHT: (u32, u32) = (1752, 2800); // the same device held upright

    fn fit(source: (u32, u32), view: (u32, u32), upscale: bool) -> Plan {
        plan(source, view, ScalingMode::Fit, upscale, Anchor::CENTER, true)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn fit_keeps_the_source_shape_and_never_overflows() {
        // Default: no upscaling, the frame is the source and the device enlarges it.
        let plan = fit(WIDE, TABLET, false);
        assert_eq!((plan.frame_width, plan.frame_height), (1920, 1080));
        assert_eq!((plan.shown_width, plan.shown_height), (2800, 1575));
        assert_eq!(plan.bars, Bars::TopAndBottom);
        assert_eq!(plan.crop, PixelRect::whole(1920, 1080));
        // With upscaling the frame is the largest even size of that shape inside the view.
        let plan = fit(WIDE, TABLET, true);
        assert_eq!((plan.frame_width, plan.frame_height), (2800, 1574));
        assert!(plan.frame_width <= TABLET.0 && plan.frame_height <= TABLET.1);
        // A larger source is scaled down to fit, whatever the upscaling switch says.
        for upscale in [false, true] {
            let plan = fit((3840, 2160), TABLET, upscale);
            assert_eq!((plan.frame_width, plan.frame_height), (2800, 1574));
        }
        // The same shape fills the view exactly.
        let plan = fit((2800, 1752), TABLET, false);
        assert_eq!((plan.frame_width, plan.frame_height), (2800, 1752));
        assert_eq!(plan.bars, Bars::None);
    }

    #[test]
    fn fit_on_an_upright_device_and_from_a_portrait_display() {
        // Landscape display on a device held upright: wide bars above and below.
        let plan = fit(WIDE, UPRIGHT, false);
        assert_eq!((plan.frame_width, plan.frame_height), (1752, 986));
        assert_eq!((plan.shown_width, plan.shown_height), (1752, 986));
        assert_eq!(plan.bars, Bars::TopAndBottom);
        // A display turned to portrait on a landscape device: bars left and right.
        let plan = fit((1080, 1920), TABLET, false);
        assert_eq!((plan.frame_width, plan.frame_height), (986, 1752));
        assert_eq!(plan.bars, Bars::LeftAndRight);
        // Portrait display on an upright device: a little narrower than the view.
        let plan = fit((1080, 1920), UPRIGHT, false);
        assert_eq!((plan.frame_width, plan.frame_height), (1080, 1920));
        assert_eq!(plan.bars, Bars::LeftAndRight);
    }

    #[test]
    fn frames_are_even_and_never_too_small() {
        for source in [(1921, 1081), (1366, 768), (1, 1), (5, 7000), (3440, 1440)] {
            for view in [TABLET, UPRIGHT, (1279, 801), (17, 17)] {
                for mode in [ScalingMode::Fit, ScalingMode::Fill, ScalingMode::OneToOne, ScalingMode::Stretch] {
                    for upscale in [false, true] {
                        let plan = plan(source, view, mode, upscale, Anchor::CENTER, true);
                        assert_eq!(plan.frame_width % 2, 0, "{source:?} {view:?} {mode:?}");
                        assert_eq!(plan.frame_height % 2, 0, "{source:?} {view:?} {mode:?}");
                        assert!(plan.frame_width >= MIN_FRAME_SIDE && plan.frame_height >= MIN_FRAME_SIDE);
                        assert!(plan.crop.left + plan.crop.width <= plan.source_width.max(1));
                        assert!(plan.crop.top + plan.crop.height <= plan.source_height.max(1));
                    }
                }
            }
        }
    }

    #[test]
    fn fill_has_the_device_shape_and_crops_the_source() {
        let plan = plan(WIDE, TABLET, ScalingMode::Fill, false, Anchor::CENTER, true);
        // 16:10 out of 1920x1080 is 1726x1080, cut evenly from both sides.
        assert_eq!(plan.crop, PixelRect { left: 97, top: 0, width: 1726, height: 1080 });
        assert_eq!((plan.frame_width, plan.frame_height), (1726, 1080));
        assert_eq!(plan.bars, Bars::None);
        // Anchored left: the cut is all on the right.
        let left = super::plan(WIDE, TABLET, ScalingMode::Fill, false, Anchor { x: 0.0, y: 0.5 }, true);
        assert_eq!(left.crop.left, 0);
        // Upright device: a tall slice of the display.
        let plan = super::plan(WIDE, UPRIGHT, ScalingMode::Fill, false, Anchor::CENTER, true);
        assert_eq!(plan.crop, PixelRect { left: 622, top: 0, width: 676, height: 1080 });
        assert_eq!(plan.bars, Bars::None);
        // With upscaling the frame is the view.
        let plan = super::plan(WIDE, TABLET, ScalingMode::Fill, true, Anchor::CENTER, true);
        assert_eq!((plan.frame_width, plan.frame_height), (2800, 1752));
    }

    #[test]
    fn one_to_one_shows_unscaled_pixels_with_a_border_or_a_crop() {
        // Source smaller than the view: all of it, bordered.
        let plan = plan(WIDE, TABLET, ScalingMode::OneToOne, false, Anchor::CENTER, true);
        assert_eq!((plan.frame_width, plan.frame_height), (2800, 1752));
        assert_eq!(plan.crop, PixelRect::whole(1920, 1080));
        assert_eq!(plan.content, PixelRect { left: 440, top: 336, width: 1920, height: 1080 });
        // Source larger than the view: a view-sized window of it, panned by the anchor.
        let plan = super::plan((3840, 2160), TABLET, ScalingMode::OneToOne, false, Anchor { x: 1.0, y: 0.0 }, true);
        assert_eq!(plan.crop, PixelRect { left: 1040, top: 0, width: 2800, height: 1752 });
        assert_eq!(plan.content, PixelRect::whole(2800, 1752));
        // Upright device: wider than the view, shorter than it.
        let plan = super::plan(WIDE, UPRIGHT, ScalingMode::OneToOne, false, Anchor::CENTER, true);
        assert_eq!(plan.crop, PixelRect { left: 84, top: 0, width: 1752, height: 1080 });
        assert_eq!(plan.content, PixelRect { left: 0, top: 860, width: 1752, height: 1080 });
    }

    #[test]
    fn stretch_is_the_view_size_and_the_whole_source() {
        let plan = plan(WIDE, TABLET, ScalingMode::Stretch, false, Anchor::CENTER, true);
        assert_eq!((plan.frame_width, plan.frame_height), (2800, 1752));
        assert_eq!(plan.crop, PixelRect::whole(1920, 1080));
        assert_eq!(plan.bars, Bars::None);
        assert!(describe(&plan).contains("distorted"));
        let upright = super::plan(WIDE, UPRIGHT, ScalingMode::Stretch, false, Anchor::CENTER, true);
        assert_eq!((upright.frame_width, upright.frame_height), (1752, 2800));
    }

    #[test]
    fn modes_that_need_a_crop_run_as_fit_without_one() {
        for mode in [ScalingMode::Fill, ScalingMode::OneToOne] {
            let plan = plan(WIDE, TABLET, mode, false, Anchor::CENTER, false);
            assert_eq!(plan.requested, mode);
            assert_eq!(plan.mode, ScalingMode::Fit);
            assert_eq!((plan.frame_width, plan.frame_height), (1920, 1080));
            assert_eq!(plan.crop, PixelRect::whole(1920, 1080));
        }
        let stretch = plan(WIDE, TABLET, ScalingMode::Stretch, false, Anchor::CENTER, false);
        assert_eq!(stretch.mode, ScalingMode::Stretch);
    }

    #[test]
    fn fit_maps_the_picture_and_ignores_the_bars() {
        let mapping = ViewMapping::for_plan(&fit(WIDE, TABLET, false));
        // 1575 of 1752 rows carry the picture: bars of about 5 % above and below.
        assert!(close(mapping.picture.top, 0.0505) && close(mapping.picture.height, 0.899));
        assert_eq!(mapping.picture.left, 0.0);
        // Centre stays centre.
        let (x, y) = mapping.map(0.5, 0.5).unwrap();
        assert!(close(x, 0.5) && close(y, 0.5));
        // The picture's corners are the display's corners.
        let (x, y) = mapping.map(0.0, mapping.picture.top).unwrap();
        assert!(close(x, 0.0) && close(y, 0.0));
        let (x, y) = mapping.map(1.0, mapping.picture.top + mapping.picture.height).unwrap();
        assert!(close(x, 1.0) && close(y, 1.0));
        // In the bars: nothing.
        assert_eq!(mapping.map(0.5, 0.01), None);
        assert_eq!(mapping.map(0.5, 0.99), None);
        // A contact dragged into a bar stays on the edge.
        let (x, y) = mapping.map_clamped(0.25, 0.0);
        assert!(close(x, 0.25) && close(y, 0.0));
        // Without the compensation the same touch would be 5 % of the display off.
        let quarter_down = mapping.picture.top + mapping.picture.height * 0.25;
        assert!(close(mapping.map(0.5, quarter_down).unwrap().1, 0.25));
        assert!((quarter_down - 0.25).abs() > 0.02);
    }

    #[test]
    fn fit_maps_on_an_upright_device() {
        let mapping = ViewMapping::for_plan(&fit(WIDE, UPRIGHT, false));
        // The picture is a band across the middle, about 35 % of the height.
        assert!(close(mapping.picture.height, 986.0 / 2800.0));
        assert!(close(mapping.picture.top, (1.0 - 986.0 / 2800.0) / 2.0));
        assert_eq!(mapping.map(0.5, 0.2), None);
        let (x, y) = mapping.map(0.75, 0.5).unwrap();
        assert!(close(x, 0.75) && close(y, 0.5));
    }

    #[test]
    fn fill_and_one_to_one_map_through_the_crop() {
        let fill = ViewMapping::for_plan(&plan(WIDE, TABLET, ScalingMode::Fill, false, Anchor::CENTER, true));
        assert!(fill.picture.is_full());
        // The left edge of the device is 97 pixels into the display.
        let (x, y) = fill.map(0.0, 0.0).unwrap();
        assert!(close(x, 97.0 / 1920.0) && close(y, 0.0));
        let (x, _) = fill.map(1.0, 1.0).unwrap();
        assert!(close(x, (97.0 + 1726.0) / 1920.0));

        let bordered = ViewMapping::for_plan(&plan(WIDE, TABLET, ScalingMode::OneToOne, false, Anchor::CENTER, true));
        // In the border: nothing. On the content: display pixels one to one.
        assert_eq!(bordered.map(0.05, 0.5), None);
        let (x, y) = bordered.map((440.0 + 960.0) / 2800.0, (336.0 + 540.0) / 1752.0).unwrap();
        assert!(close(x, 0.5) && close(y, 0.5));

        let cropped = ViewMapping::for_plan(&plan((3840, 2160), TABLET, ScalingMode::OneToOne, false, Anchor { x: 1.0, y: 0.0 }, true));
        let (x, y) = cropped.map(0.0, 1.0).unwrap();
        assert!(close(x, 1040.0 / 3840.0) && close(y, 1752.0 / 2160.0));
    }

    #[test]
    fn stretch_and_a_frame_of_the_view_shape_pass_positions_through() {
        let stretch = ViewMapping::for_plan(&plan(WIDE, TABLET, ScalingMode::Stretch, false, Anchor::CENTER, true));
        assert!(stretch.is_identity());
        assert_eq!(stretch.map(0.3, 0.9), Some((0.3, 0.9)));
        assert!(ViewMapping::for_frame((1400, 876), TABLET).is_identity());
        // Half a pixel of rounding is not a bar.
        assert!(ViewMapping::for_frame((2800, 1752), (2800, 1753)).picture.is_full());
        // An unknown size on either side: pass through rather than guess.
        assert!(ViewMapping::for_frame((0, 0), TABLET).is_identity());
        assert!(ViewMapping::for_frame(WIDE, (0, 0)).is_identity());
    }

    #[test]
    fn the_result_is_described_in_words() {
        assert_eq!(
            describe(&fit(WIDE, TABLET, false)),
            "1920x1080 -> 2800x1575 on the device (sent as 1920x1080), bars top and bottom"
        );
        let fill = plan(WIDE, TABLET, ScalingMode::Fill, true, Anchor::CENTER, true);
        assert_eq!(describe(&fill), "1726x1080 of the display's 1920x1080 -> 2800x1752 on the device, fills the screen");
    }

    #[test]
    fn mode_names_round_trip() {
        for mode in [ScalingMode::Fit, ScalingMode::Fill, ScalingMode::OneToOne, ScalingMode::Stretch] {
            assert_eq!(ScalingMode::from_name(mode.name()), Some(mode));
            assert_eq!(serde_json::to_string(&mode).unwrap(), format!("\"{}\"", mode.name()));
        }
        assert_eq!(ScalingMode::from_name("zoom"), None);
    }
}
