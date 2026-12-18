//! Offline Direct3D 11 fixture. WARP software device, no display or desktop capture.
#[path = "../../../src/protocol/scrgb_p010_reference.rs"]
mod reference;

use std::ffi::c_void;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;

struct Mapped<'a>(&'a ID3D11DeviceContext, &'a ID3D11Texture2D);
impl Drop for Mapped<'_> {
    fn drop(&mut self) {
        unsafe { self.0.Unmap(self.1, 0) };
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (mut device, mut context) = (None, None);
    unsafe {
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, None, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                          None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context))?;
    }
    let device = device.ok_or("D3D11 WARP device not returned")?;
    let context = context.ok_or("D3D11 WARP context not returned")?;
    let mut source = [0xffu8; 64];
    for (x, y, f) in [(0, 0, 0u16), (1, 0, 0x3c00), (0, 1, 0x4a40), (1, 1, 0x57d0)] {
        let start = y * 32 + x * 8;
        for i in [0, 2, 4] {
            source[start+i..start+i+2].copy_from_slice(&f.to_le_bytes());
        }
    }

    for format in [DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM] {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 2, Height: 2, MipLevels: 1, ArraySize: 1, Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING, BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, MiscFlags: 0,
        };
        let initial = D3D11_SUBRESOURCE_DATA {
            pSysMem: source.as_ptr().cast::<c_void>(), SysMemPitch: 32, SysMemSlicePitch: 64,
        };
        let mut texture = None;
        unsafe { device.CreateTexture2D(&desc, Some(&initial), Some(&mut texture))? };
        let texture = texture.ok_or("Texture not returned")?;
        let mut actual = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut actual) };
        if actual.Width != 2 || actual.Height != 2 || actual.MipLevels != 1
            || actual.ArraySize != 1 || actual.SampleDesc.Count != 1 || actual.Format != format
        {
            return Err("Unexpected native descriptor or incompatible texture".into());
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { context.Map(&texture, 0, D3D11_MAP_READ, 0, Some(&mut mapped))? };
        let _mapping = Mapped(&context, &texture);
        println!("WARP actual DXGI format={} mapped RowPitch={}", actual.Format.0, mapped.RowPitch);
        if actual.Format != DXGI_FORMAT_R16G16B16A16_FLOAT {
            let got = reference::reference_mapped_scrgb_rgba16f_to_p010(&[], 2, 2, mapped.RowPitch as usize, actual.Format.0);
            if got != Err(reference::FrameError::UnsupportedMappedFormat) {
                return Err("Non-FP16 texture should have been rejected before reading bytes".into());
            }
            continue;
        }
        let pitch = mapped.RowPitch as usize;
        let required = pitch.checked_add(16).ok_or("Mapped length overflow")?;
        if mapped.pData.is_null() || pitch < 16 || required > isize::MAX as usize {
            return Err("Invalid mapped texture span".into());
        }
        // D3D11 guarantees accessible mapped rows until Unmap. Read only through
        // the final active byte, never trailing allocation padding.
        let bytes = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), required) };
        let converted = reference::reference_mapped_scrgb_rgba16f_to_p010(bytes, 2, 2, pitch, actual.Format.0)
            .map_err(|error| format!("FP16 reference rejected mapped synthetic texture: {error:?}"))?;
        let expected = [64, 490, 723, 940, 512, 512].map(|code| code << 6);
        if converted != expected {
            return Err(format!("Wrong P010 output {converted:?}").into());
        }
        println!("Mapped synthetic scRGB 0/80/1000/10000 nits -> P010 Y 64/490/723/940");
    }
    Ok(())
}
