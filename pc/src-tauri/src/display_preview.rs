//! Small pictures of the host's displays for the screen picker, and the "Identify" labels.
//!
//! A preview is taken only when the interface asks for one (the picker asks once or twice a
//! second while it is open and the window is visible); nothing here runs by itself. The
//! picture is a plain GDI copy of the display, scaled down, and stays on this PC: it goes to
//! the app's own window and nowhere else.
//!
//! "Identify" shows a label on every display for a moment, in windows that take no focus and
//! let clicks through. No input is injected.

use serde::Serialize;

use crate::display_layout::{self, DisplayLayout};
use crate::errors::{codes, CommandError};

/// Width a preview is scaled to unless the caller asks for less.
pub const DEFAULT_WIDTH: u32 = 320;
/// Largest preview side that is ever produced.
pub const MAX_SIDE: u32 = 480;
/// Largest encoded preview. A picture over it is taken again at half the size.
pub const MAX_BYTES: usize = 256 * 1024;

/// One preview, ready for an `<img>`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Thumbnail {
    pub display_id: String,
    /// `data:image/png;base64,...`
    pub data_url: String,
    pub width: u32,
    pub height: u32,
    /// Size of the encoded picture in bytes.
    pub bytes: usize,
    /// The display's size on the desktop when the picture was taken.
    pub source_width: u32,
    pub source_height: u32,
    pub captured_at_ms: u64,
}

/// The size a `source` display is shown at when scaled to `max_width`: its proportions kept
/// (a display turned to portrait gives a tall picture), both sides at least 2 and at most
/// `MAX_SIDE`.
pub fn thumbnail_size(source: (u32, u32), max_width: u32) -> (u32, u32) {
    let (width, height) = (source.0.max(1) as u64, source.1.max(1) as u64);
    let max_width = max_width.clamp(16, MAX_SIDE) as u64;
    let mut out_width = width.min(max_width);
    let mut out_height = (height * out_width + width / 2) / width;
    if out_height > MAX_SIDE as u64 {
        out_height = MAX_SIDE as u64;
        out_width = (width * out_height + height / 2) / height;
    }
    (out_width.max(2) as u32, out_height.max(2) as u32)
}

/// Encodes top-down BGRA pixels as a PNG.
pub fn encode_png(bgra: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let pixels = width as usize * height as usize;
    if bgra.len() < pixels * 4 || pixels == 0 {
        return Err("The preview picture is incomplete.".to_string());
    }
    let mut rgb = Vec::with_capacity(pixels * 3);
    for pixel in bgra[..pixels * 4].chunks_exact(4) {
        rgb.extend_from_slice(&[pixel[2], pixel[1], pixel[0]]);
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(|err| format!("The preview could not be encoded: {err}"))?;
        writer.write_image_data(&rgb).map_err(|err| format!("The preview could not be encoded: {err}"))?;
    }
    Ok(out)
}

fn find(displays: &[DisplayLayout], display_id: &str) -> Result<DisplayLayout, CommandError> {
    let display = displays
        .iter()
        .find(|display| display.id.eq_ignore_ascii_case(display_id.trim()))
        .ok_or_else(|| {
            CommandError::new(codes::CAPTURE_DISPLAY_MISSING, format!("The display {display_id} is not attached any more."))
                .with_hint("It may have been unplugged or removed. Choose another display.")
        })?;
    if !display.usable() {
        return Err(CommandError::new(codes::CAPTURE_DISPLAY_MISSING, format!("The display {display_id} is inactive, so there is nothing to preview."))
            .with_hint("Turn the display on in Windows display settings to use it."));
    }
    Ok(display.clone())
}

/// Takes a preview of one display, at most `max_width` wide and at most `MAX_BYTES` encoded.
/// Fails with the reason (the display is gone, Windows refused the copy) instead of blocking.
pub fn thumbnail(display_id: &str, max_width: Option<u32>) -> Result<Thumbnail, CommandError> {
    use base64::Engine;

    let display = find(&display_layout::displays(), display_id)?;
    let source = (display.width as u32, display.height as u32);
    let mut wanted = max_width.unwrap_or(DEFAULT_WIDTH);
    loop {
        let (width, height) = thumbnail_size(source, wanted);
        let bgra = platform::copy_display(&display.id, source, (width, height)).map_err(|reason| {
            CommandError::new(codes::CAPTURE_ACCESS, format!("A preview of {} could not be taken.", display.id))
                .with_hint("A secure screen or protected content may be showing. The preview is tried again by itself.")
                .with_detail(reason)
        })?;
        let png = encode_png(&bgra, width, height).map_err(|reason| CommandError::new(codes::UNKNOWN, reason))?;
        if png.len() > MAX_BYTES && wanted > 96 {
            wanted /= 2;
            continue;
        }
        return Ok(Thumbnail {
            display_id: display.id.clone(),
            data_url: format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&png)),
            width,
            height,
            bytes: png.len(),
            source_width: source.0,
            source_height: source.1,
            captured_at_ms: crate::device_store::now_ms(),
        });
    }
}

/// What a display's Identify label says: its number in the list, and its name and size.
pub fn identify_labels(displays: &[DisplayLayout]) -> Vec<(DisplayLayout, String)> {
    displays
        .iter()
        .enumerate()
        .filter(|(_, display)| display.usable())
        .map(|(index, display)| {
            let short = display.id.trim_start_matches(r"\\.\");
            (
                display.clone(),
                format!(
                    "{}\n{short}{}\n{} x {}",
                    index + 1,
                    if display.primary { " (primary)" } else { "" },
                    display.width,
                    display.height
                ),
            )
        })
        .collect()
}

/// Shows a label on every attached display for `millis` milliseconds. Returns how many
/// displays are labelled. A second call while labels are showing does nothing new.
pub fn identify(millis: u32) -> Result<usize, CommandError> {
    let labels = identify_labels(&display_layout::displays());
    if labels.is_empty() {
        return Err(CommandError::new(codes::CAPTURE_DISPLAY_MISSING, "No attached display was found to label."));
    }
    let count = labels.len();
    platform::show_labels(labels, millis.clamp(500, 10_000)).map_err(|reason| {
        CommandError::new(codes::UNKNOWN, "The display labels could not be shown.").with_detail(reason)
    })?;
    Ok(count)
}

#[cfg(windows)]
mod platform {
    use std::sync::atomic::{AtomicBool, Ordering};

    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CreateCompatibleBitmap, CreateCompatibleDC, CreateDCW, CreateFontW, CreateSolidBrush, DeleteDC,
        DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect, GetDIBits, SelectObject, SetBkMode, SetStretchBltMode,
        SetTextColor, StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, DT_CENTER, DT_NOPREFIX,
        HALFTONE, PAINTSTRUCT, SRCCOPY, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect, GetMessageW, GetWindowTextW,
        KillTimer, PostQuitMessage, RegisterClassW, SetLayeredWindowAttributes, SetTimer, ShowWindow, TranslateMessage,
        LWA_ALPHA, MSG, SW_SHOWNOACTIVATE, WM_DESTROY, WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    use super::DisplayLayout;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Copies one display, scaled to `size`, as top-down BGRA. The display's own device
    /// context is used, so its place on the desktop and its rotation need no arithmetic.
    pub fn copy_display(device: &str, source: (u32, u32), size: (u32, u32)) -> Result<Vec<u8>, String> {
        let (width, height) = (size.0 as i32, size.1 as i32);
        let name = wide(device);
        unsafe {
            let screen = CreateDCW(w!("DISPLAY"), PCWSTR::from_raw(name.as_ptr()), PCWSTR::null(), None);
            if screen.0 == 0 {
                return Err(format!("Windows gave no drawing context for {device}."));
            }
            let memory = CreateCompatibleDC(screen);
            if memory.0 == 0 {
                let _ = DeleteDC(screen);
                return Err("CreateCompatibleDC failed.".to_string());
            }
            let bitmap = CreateCompatibleBitmap(screen, width, height);
            if bitmap.0 == 0 {
                let _ = DeleteDC(memory);
                let _ = DeleteDC(screen);
                return Err("CreateCompatibleBitmap failed.".to_string());
            }
            let previous = SelectObject(memory, bitmap);
            let _ = SetStretchBltMode(memory, HALFTONE);
            let copied = StretchBlt(memory, 0, 0, width, height, screen, 0, 0, source.0 as i32, source.1 as i32, SRCCOPY).as_bool();
            let mut info = BITMAPINFO::default();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let mut pixels = vec![0u8; width as usize * height as usize * 4];
            // The bitmap must not be selected into a context while its bits are read.
            SelectObject(memory, previous);
            let rows = GetDIBits(memory, bitmap, 0, height as u32, Some(pixels.as_mut_ptr() as *mut _), &mut info, DIB_RGB_COLORS);
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(memory);
            let _ = DeleteDC(screen);
            if copied && rows > 0 {
                Ok(pixels)
            } else {
                Err("Windows did not copy the display (a secure screen may be showing).".to_string())
            }
        }
    }

    static SHOWING: AtomicBool = AtomicBool::new(false);
    const CLOSE_TIMER: usize = 1;

    unsafe extern "system" fn label_proc(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match message {
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let context = BeginPaint(window, &mut paint);
                let mut area = RECT::default();
                let _ = GetClientRect(window, &mut area);
                let background = CreateSolidBrush(COLORREF(0x000C_0B0B));
                let gold = CreateSolidBrush(COLORREF(0x005C_A4C9));
                FillRect(context, &area, background);
                for inset in 0..3 {
                    let ring = RECT { left: area.left + inset, top: area.top + inset, right: area.right - inset, bottom: area.bottom - inset };
                    FrameRect(context, &ring, gold);
                }
                let mut text = [0u16; 256];
                let length = GetWindowTextW(window, &mut text).max(0) as usize;
                let text = String::from_utf16_lossy(&text[..length]);
                let mut lines = text.split('\n');
                SetBkMode(context, TRANSPARENT);
                // The number, large; then the name and size, small.
                let height = area.bottom - area.top;
                let big = CreateFontW(height / 2, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 0, 0, w!("Segoe UI"));
                let small = CreateFontW(height / 9, 0, 0, 0, 400, 0, 0, 0, 0, 0, 0, 0, 0, w!("Segoe UI"));
                let old = SelectObject(context, big);
                SetTextColor(context, COLORREF(0x005C_A4C9));
                let mut number: Vec<u16> = lines.next().unwrap_or("").encode_utf16().collect();
                let mut top = RECT { left: area.left, top: area.top + height / 12, right: area.right, bottom: area.top + height * 7 / 12 };
                DrawTextW(context, &mut number, &mut top, DT_CENTER | DT_NOPREFIX);
                SelectObject(context, small);
                SetTextColor(context, COLORREF(0x00E0_EDF3));
                let mut rest: Vec<u16> = lines.collect::<Vec<_>>().join("\n").encode_utf16().collect();
                let mut bottom = RECT { left: area.left, top: area.top + height * 8 / 12, right: area.right, bottom: area.bottom };
                DrawTextW(context, &mut rest, &mut bottom, DT_CENTER | DT_NOPREFIX);
                SelectObject(context, old);
                let _ = DeleteObject(big);
                let _ = DeleteObject(small);
                let _ = DeleteObject(background);
                let _ = DeleteObject(gold);
                let _ = EndPaint(window, &paint);
                LRESULT(0)
            }
            WM_TIMER => {
                let _ = KillTimer(window, CLOSE_TIMER);
                let _ = DestroyWindow(window);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }

    /// Opens one label window per display on a thread of its own and closes them after
    /// `millis`. The windows are topmost, take no focus and let clicks through.
    pub fn show_labels(labels: Vec<(DisplayLayout, String)>, millis: u32) -> Result<(), String> {
        if SHOWING.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let spawned = std::thread::Builder::new().name("display-identify".to_string()).spawn(move || {
            let outcome = std::panic::catch_unwind(move || unsafe {
                let instance = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
                let class = w!("UberDisplayIdentifyLabel");
                // Registering twice fails harmlessly: the class is already there.
                let _ = RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(label_proc), hInstance: instance.into(), lpszClassName: class, ..Default::default() });
                let mut open = 0usize;
                for (display, text) in &labels {
                    // A quarter of the display's shorter side, at least 160 pixels.
                    let side = (display.width.min(display.height) / 4).max(160);
                    let title = wide(text);
                    let window = CreateWindowExW(
                        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                        class,
                        PCWSTR::from_raw(title.as_ptr()),
                        WS_POPUP,
                        display.left + (display.width - side * 3 / 2) / 2,
                        display.top + (display.height - side) / 2,
                        side * 3 / 2,
                        side,
                        HWND(0),
                        None,
                        instance,
                        None,
                    );
                    if window.0 == 0 {
                        continue;
                    }
                    let _ = SetLayeredWindowAttributes(window, COLORREF(0), 235, LWA_ALPHA);
                    let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
                    SetTimer(window, CLOSE_TIMER, millis, None);
                    open += 1;
                }
                // Each window posts a quit when it closes; the loop ends after the last one.
                let mut message = MSG::default();
                while open > 0 {
                    let got = GetMessageW(&mut message, HWND(0), 0, 0);
                    if got.0 == -1 {
                        break;
                    }
                    if got.0 == 0 {
                        open -= 1;
                        continue;
                    }
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            });
            SHOWING.store(false, Ordering::SeqCst);
            if outcome.is_err() {
                crate::event_log::error(None, "display.identify.failed", "Showing the display labels stopped unexpectedly.");
            }
        });
        if let Err(err) = spawned {
            SHOWING.store(false, Ordering::SeqCst);
            return Err(format!("The label thread could not be started: {err}"));
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod platform {
    use super::DisplayLayout;

    pub fn copy_display(_device: &str, _source: (u32, u32), _size: (u32, u32)) -> Result<Vec<u8>, String> {
        Err("Display previews are only supported on Windows.".to_string())
    }

    pub fn show_labels(_labels: Vec<(DisplayLayout, String)>, _millis: u32) -> Result<(), String> {
        Err("Display labels are only supported on Windows.".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(id: &str, width: i32, height: i32, primary: bool) -> DisplayLayout {
        DisplayLayout {
            id: id.to_string(),
            name: "Test".to_string(),
            active: width > 0,
            primary,
            is_virtual: false,
            left: 0,
            top: 0,
            width,
            height,
            refresh_hz: 60,
            rotation: 0,
        }
    }

    #[test]
    fn a_preview_keeps_the_displays_proportions() {
        assert_eq!(thumbnail_size((1920, 1080), 320), (320, 180));
        assert_eq!(thumbnail_size((3840, 2160), 320), (320, 180));
        // Turned to portrait: taller than wide, and never taller than the limit.
        assert_eq!(thumbnail_size((1080, 1920), 320), (270, 480));
        assert_eq!(thumbnail_size((1600, 2560), 200), (200, 320));
        // A display smaller than the preview is not enlarged.
        assert_eq!(thumbnail_size((200, 100), 320), (200, 100));
        // Nonsense sizes still give a picture that can be encoded.
        assert_eq!(thumbnail_size((0, 0), 320), (2, 2));
        assert!(thumbnail_size((10_000, 10), 5_000).0 <= MAX_SIDE);
    }

    #[test]
    fn a_preview_is_a_png_of_the_right_size() {
        let (width, height) = (8u32, 4u32);
        // Blue, green, red, unused: one red pixel row at the top.
        let mut bgra = vec![0u8; (width * height * 4) as usize];
        for x in 0..width as usize {
            bgra[x * 4 + 2] = 255;
        }
        let encoded = encode_png(&bgra, width, height).unwrap();
        assert_eq!(&encoded[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        let decoder = png::Decoder::new(encoded.as_slice());
        let mut reader = decoder.read_info().unwrap();
        let mut pixels = vec![0u8; reader.output_buffer_size()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!((info.width, info.height), (width, height));
        assert_eq!(&pixels[..3], &[255, 0, 0], "red and blue are swapped into RGB order");
        assert!(encode_png(&bgra[..10], width, height).is_err());
    }

    #[test]
    fn a_display_that_is_gone_or_inactive_fails_with_the_reason() {
        let displays = vec![display(r"\\.\DISPLAY1", 1920, 1080, true), display(r"\\.\DISPLAY2", 0, 0, false)];
        assert_eq!(find(&displays, r"\\.\display1").unwrap().id, r"\\.\DISPLAY1");
        let gone = find(&displays, r"\\.\DISPLAY9").unwrap_err();
        assert_eq!(gone.code, codes::CAPTURE_DISPLAY_MISSING);
        assert!(gone.hint.is_some());
        let inactive = find(&displays, r"\\.\DISPLAY2").unwrap_err();
        assert!(inactive.message.contains("inactive"));
    }

    #[test]
    fn identify_labels_only_the_displays_that_are_attached() {
        let displays = vec![display(r"\\.\DISPLAY1", 1920, 1080, true), display(r"\\.\DISPLAY2", 0, 0, false), display(r"\\.\DISPLAY3", 1280, 800, false)];
        let labels = identify_labels(&displays);
        assert_eq!(labels.len(), 2);
        assert_eq!(labels[0].1, "1\nDISPLAY1 (primary)\n1920 x 1080");
        // The number is the display's place in the full list, as the picker shows it.
        assert_eq!(labels[1].1, "3\nDISPLAY3\n1280 x 800");
    }

    /// Takes a real preview of the first attached display. On a machine without a desktop
    /// (or with a secure screen showing) the copy is refused, which must fail softly.
    #[cfg(windows)]
    #[test]
    fn an_attached_display_gives_a_capped_preview_or_a_soft_failure() {
        let Some(first) = display_layout::displays().into_iter().find(|display| display.usable()) else {
            return;
        };
        match thumbnail(&first.id, None) {
            Ok(preview) => {
                assert!(preview.width <= DEFAULT_WIDTH && preview.height <= MAX_SIDE);
                assert!(preview.bytes <= MAX_BYTES, "{} bytes", preview.bytes);
                assert!(preview.data_url.starts_with("data:image/png;base64,"));
                // Proportions of the display, within a pixel of rounding.
                let expected = thumbnail_size((first.width as u32, first.height as u32), DEFAULT_WIDTH);
                assert_eq!((preview.width, preview.height), expected);
            }
            Err(error) => assert_eq!(error.code, codes::CAPTURE_ACCESS),
        }
    }
}
