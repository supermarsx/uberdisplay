use crate::app_state::{DisplayInfo, DisplayMode};

#[cfg(windows)]
pub fn list_displays() -> Vec<DisplayInfo> {
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayDevicesW, DISPLAY_DEVICEW, DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICE_PRIMARY_DEVICE,
    };
    use windows::core::PCWSTR;

    let mut displays = Vec::new();
    let color_by_output = query_output_colors();
    let mut device_index = 0;

    loop {
        let mut display_device = DISPLAY_DEVICEW::default();
        display_device.cb = std::mem::size_of::<DISPLAY_DEVICEW>() as u32;
        let ok = unsafe {
            EnumDisplayDevicesW(PCWSTR::null(), device_index, &mut display_device, 0)
        };
        if !ok.as_bool() {
            break;
        }

        let name = utf16_to_string(&display_device.DeviceString);
        let id = utf16_to_string(&display_device.DeviceName);
        let active = (display_device.StateFlags & DISPLAY_DEVICE_ACTIVE) != 0;
        let primary = (display_device.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE) != 0;
        let is_virtual = looks_like_virtual_driver(&name);

        let (width, height, refresh_hz) = query_display_mode(&display_device.DeviceName);

        let color = if active {
            color_by_output.get(&id.to_ascii_lowercase()).cloned()
        } else {
            None
        };

        displays.push(DisplayInfo {
            id,
            name,
            active,
            primary,
            width,
            height,
            refresh_hz,
            is_virtual,
            color,
        });

        device_index += 1;
    }

    displays
}

#[cfg(not(windows))]
pub fn list_displays() -> Vec<DisplayInfo> {
    Vec::new()
}

#[cfg(windows)]
pub fn list_display_modes(display_id: &str) -> Vec<DisplayMode> {
    use std::collections::HashSet;
    use windows::Win32::Graphics::Gdi::{
        EnumDisplaySettingsExW, DEVMODEW, ENUM_DISPLAY_SETTINGS_FLAGS,
        ENUM_DISPLAY_SETTINGS_MODE,
    };
    use windows::core::PCWSTR;

    let name_wide = to_wide(display_id);
    let mut mode_index = 0u32;
    let mut seen = HashSet::new();
    let mut modes = Vec::new();

    loop {
        let mut devmode = DEVMODEW::default();
        devmode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        let ok = unsafe {
            EnumDisplaySettingsExW(
                PCWSTR::from_raw(name_wide.as_ptr()),
                ENUM_DISPLAY_SETTINGS_MODE(mode_index),
                &mut devmode,
                ENUM_DISPLAY_SETTINGS_FLAGS(0),
            )
        };
        if !ok.as_bool() {
            break;
        }

        let mode = DisplayMode {
            width: devmode.dmPelsWidth as i32,
            height: devmode.dmPelsHeight as i32,
            refresh_hz: devmode.dmDisplayFrequency as i32,
        };
        if seen.insert((mode.width, mode.height, mode.refresh_hz)) {
            modes.push(mode);
        }
        mode_index = mode_index.saturating_add(1);
    }

    modes
}

#[cfg(not(windows))]
pub fn list_display_modes(_display_id: &str) -> Vec<DisplayMode> {
    Vec::new()
}

#[cfg(windows)]
fn query_display_mode(device_name: &[u16]) -> (i32, i32, i32) {
    use windows::Win32::Graphics::Gdi::{
        EnumDisplaySettingsExW, DEVMODEW, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_FLAGS,
    };
    use windows::core::PCWSTR;

    let mut devmode = DEVMODEW::default();
    devmode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
    let ok = unsafe {
        EnumDisplaySettingsExW(
            PCWSTR::from_raw(device_name.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut devmode,
            ENUM_DISPLAY_SETTINGS_FLAGS(0),
        )
    };
    if ok.as_bool() {
        (
            devmode.dmPelsWidth as i32,
            devmode.dmPelsHeight as i32,
            devmode.dmDisplayFrequency as i32,
        )
    } else {
        (0, 0, 0)
    }
}

#[cfg(windows)]
fn looks_like_virtual_driver(device_name: &str) -> bool {
    let lower = device_name.to_ascii_lowercase();
    lower.contains("virtual")
        || lower.contains("indirect display")
        || lower.contains("uberdisplay")
}

#[cfg(windows)]
fn utf16_to_string(buffer: &[u16]) -> String {
    let len = buffer.iter().position(|&ch| ch == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

#[cfg(windows)]
fn to_wide(value: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = value.encode_utf16().collect();
    wide.push(0);
    wide
}

#[cfg(windows)]
fn query_output_colors() -> std::collections::HashMap<String, crate::app_state::DisplayColorInfo> {
    use crate::app_state::DisplayColorInfo;
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6, DXGI_OUTPUT_DESC1,
    };

    let mut colors = std::collections::HashMap::new();
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return colors;
    };
    for adapter_index in 0.. {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(adapter_index) }) else {
            break;
        };
        for output_index in 0.. {
            let Ok(output) = (unsafe { adapter.EnumOutputs(output_index) }) else {
                break;
            };
            let Ok(output6) = output.cast::<IDXGIOutput6>() else {
                continue;
            };
            let mut desc = DXGI_OUTPUT_DESC1::default();
            if unsafe { output6.GetDesc1(&mut desc) }.is_err() || !desc.AttachedToDesktop.as_bool() {
                continue;
            }
            let name = utf16_to_string(&desc.DeviceName).to_ascii_lowercase();
            if name.is_empty() {
                continue;
            }
            colors.insert(
                name,
                DisplayColorInfo {
                    output_color_space: output_color_space(desc.ColorSpace).into(),
                    output_bits_per_color: (desc.BitsPerColor > 0).then_some(desc.BitsPerColor),
                },
            );
        }
    }
    colors
}

#[cfg(windows)]
fn output_color_space(space: windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_TYPE) -> &'static str {
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
        DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
    };
    match space {
        DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709 => "RGB / Rec.709 / gamma 2.2",
        DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 => "RGB / Rec.2020 / PQ",
        DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709 => "RGB / Rec.709 / linear",
        _ => "Other or unknown",
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    #[test]
    fn output_color_space_does_not_infer_pq_from_bit_depth_or_unknown_space() {
        assert_eq!(
            output_color_space(DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709),
            "RGB / Rec.709 / gamma 2.2"
        );
        assert_eq!(
            output_color_space(DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020),
            "RGB / Rec.2020 / PQ"
        );
        assert_eq!(output_color_space(DXGI_COLOR_SPACE_CUSTOM), "Other or unknown");
    }
}
