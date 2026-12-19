//! The Direct3D 11 side of the video path: one device per adapter, and a scaler that turns a
//! BGRA desktop texture into an NV12 texture of a stream's size without leaving the GPU.
//!
//! The scaler is a D3D11 video processor. It converts sRGB full-range BGRA to BT.709
//! limited-range NV12 and scales in the same pass. Its output textures can be handed to a
//! hardware encoder as they are (zero copy) or read back for an encoder that wants system
//! memory; reading NV12 back at the stream's size is still far cheaper than reading the
//! desktop back as BGRA and converting it on the CPU.

use std::sync::Arc;
use std::time::Instant;

use crate::stream_geometry::{PixelRect, Placement};

use windows::core::Interface;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
    ID3D11VideoContext, ID3D11VideoContext1, ID3D11VideoDevice, ID3D11VideoProcessor,
    ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView,
    ID3D11VideoProcessorOutputView, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_SDK_VERSION, D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11_VIDEO_COLOR, D3D11_VIDEO_COLOR_0,
    D3D11_VIDEO_COLOR_RGBA, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
    D3D11_VIDEO_PROCESSOR_COLOR_SPACE, D3D11_VIDEO_PROCESSOR_CONTENT_DESC,
    D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT, D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0,
    D3D11_VIDEO_PROCESSOR_STREAM, D3D11_VIDEO_USAGE_OPTIMAL_SPEED, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, DXGI_ADAPTER_DESC1,
};

fn hr(context: &str, err: windows::core::Error) -> String {
    format!("{context} failed: 0x{:08x}", err.code().0 as u32)
}

/// Lets a COM object cross threads. Only for objects that are free-threaded: Direct3D 11
/// devices and resources (with multithread protection on the context) and Media Foundation
/// objects living in the multithreaded apartment.
pub struct Shared<T>(pub T);

// SAFETY: see the type's documentation; every use wraps a free-threaded object.
unsafe impl<T> Send for Shared<T> {}
unsafe impl<T> Sync for Shared<T> {}

impl<T: Clone> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

/// A Direct3D 11 device on one adapter, shared by a capture and every stream that reads it.
///
/// Multithread protection is on, so the capture thread, the stream threads and a hardware
/// encoder working on its own threads may all use the immediate context.
pub struct GpuDevice {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    video_device: Option<ID3D11VideoDevice>,
    video_context: Option<ID3D11VideoContext>,
    /// PCI vendor id of the adapter (0x8086 Intel, 0x10DE NVIDIA, 0x1002 AMD).
    pub vendor_id: u32,
    pub adapter_name: String,
    /// The adapter's locally unique id, as `MFT_ENUM_ADAPTER_LUID` gives it for an encoder.
    pub luid: u64,
}

/// A hardware graphics adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterInfo {
    pub vendor_id: u32,
    pub name: String,
    pub luid: u64,
}

/// A DXGI adapter LUID as the 64-bit value Media Foundation uses.
pub fn luid_value(luid: windows::Win32::Foundation::LUID) -> u64 {
    ((luid.HighPart as u32 as u64) << 32) | luid.LowPart as u64
}

// SAFETY: Direct3D 11 devices are free-threaded, and multithread protection is switched on
// for the immediate context when the device is made.
unsafe impl Send for GpuDevice {}
unsafe impl Sync for GpuDevice {}

impl GpuDevice {
    pub fn for_adapter(adapter: &IDXGIAdapter1) -> Result<Arc<Self>, String> {
        let mut desc = DXGI_ADAPTER_DESC1::default();
        let _ = unsafe { adapter.GetDesc1(&mut desc) };
        let name_len = desc.Description.iter().position(|&ch| ch == 0).unwrap_or(desc.Description.len());
        let adapter_name = String::from_utf16_lossy(&desc.Description[..name_len]);

        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let mut create = |flags| unsafe {
            D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                None,
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        // Video support is what a hardware encoder needs to take this device's textures.
        if create(D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT).is_err() {
            create(D3D11_CREATE_DEVICE_BGRA_SUPPORT).map_err(|err| hr("D3D11CreateDevice", err))?;
        }
        let device = device.ok_or_else(|| "D3D11 device unavailable".to_string())?;
        let context = context.ok_or_else(|| "D3D11 context unavailable".to_string())?;
        if let Ok(multithread) = context.cast::<ID3D11Multithread>() {
            unsafe {
                let _ = multithread.SetMultithreadProtected(true);
            }
        }
        Ok(Arc::new(Self {
            video_device: device.cast().ok(),
            video_context: context.cast().ok(),
            device,
            context,
            vendor_id: desc.VendorId,
            luid: luid_value(desc.AdapterLuid),
            adapter_name,
        }))
    }

    /// A device on the adapter that drives the primary display, else on the first adapter.
    pub fn default_adapter() -> Result<Arc<Self>, String> {
        let factory: IDXGIFactory1 =
            unsafe { CreateDXGIFactory1() }.map_err(|err| hr("CreateDXGIFactory1", err))?;
        let mut first = None;
        let mut index = 0;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(index) } {
            index += 1;
            if unsafe { adapter.EnumOutputs(0) }.is_ok() {
                return Self::for_adapter(&adapter);
            }
            first.get_or_insert(adapter);
        }
        Self::for_adapter(&first.ok_or_else(|| "no graphics adapter".to_string())?)
    }

    /// Every adapter that is real hardware, as `(vendor id, name)` devices.
    pub fn hardware_adapters() -> Vec<IDXGIAdapter1> {
        let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
            return Vec::new();
        };
        let mut adapters = Vec::new();
        let mut index = 0;
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(index) } {
            index += 1;
            let mut desc = DXGI_ADAPTER_DESC1::default();
            // Flag 2 is DXGI_ADAPTER_FLAG_SOFTWARE (the basic render driver).
            if unsafe { adapter.GetDesc1(&mut desc) }.is_ok() && desc.Flags & 2 == 0 {
                adapters.push(adapter);
            }
        }
        adapters
    }

    /// `(vendor id, name)` of every hardware adapter.
    pub fn adapter_names() -> Vec<(u32, String)> {
        Self::adapter_list().into_iter().map(|adapter| (adapter.vendor_id, adapter.name)).collect()
    }

    /// Every hardware adapter with its LUID, in DXGI's order.
    pub fn adapter_list() -> Vec<AdapterInfo> {
        Self::hardware_adapters()
            .iter()
            .filter_map(|adapter| {
                let mut desc = DXGI_ADAPTER_DESC1::default();
                unsafe { adapter.GetDesc1(&mut desc) }.ok()?;
                let len = desc.Description.iter().position(|&ch| ch == 0).unwrap_or(desc.Description.len());
                Some(AdapterInfo {
                    vendor_id: desc.VendorId,
                    name: String::from_utf16_lossy(&desc.Description[..len]),
                    luid: luid_value(desc.AdapterLuid),
                })
            })
            .collect()
    }

    /// A device on the hardware adapter with this LUID.
    pub fn for_luid(luid: u64) -> Result<Arc<Self>, String> {
        let adapter = Self::hardware_adapters()
            .into_iter()
            .find(|adapter| {
                let mut desc = DXGI_ADAPTER_DESC1::default();
                unsafe { adapter.GetDesc1(&mut desc) }.is_ok() && luid_value(desc.AdapterLuid) == luid
            })
            .ok_or_else(|| format!("no graphics adapter with LUID {luid:#x}"))?;
        Self::for_adapter(&adapter)
    }

    pub fn has_video_processor(&self) -> bool {
        self.video_device.is_some() && self.video_context.is_some()
    }

    fn texture(&self, width: u32, height: u32, format: DXGI_FORMAT, staging: bool) -> Result<ID3D11Texture2D, String> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: if staging { D3D11_USAGE_STAGING } else { D3D11_USAGE_DEFAULT },
            BindFlags: if staging {
                0
            } else {
                (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32
            },
            CPUAccessFlags: if staging { D3D11_CPU_ACCESS_READ.0 as u32 } else { 0 },
            MiscFlags: 0,
        };
        let mut texture: Option<ID3D11Texture2D> = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture)) }
            .map_err(|err| hr("CreateTexture2D", err))?;
        texture.ok_or_else(|| "texture unavailable".to_string())
    }

    /// A BGRA texture the video processor can read and `UpdateSubresource` can write.
    pub fn bgra_texture(&self, width: u32, height: u32) -> Result<ID3D11Texture2D, String> {
        self.texture(width, height, DXGI_FORMAT_B8G8R8A8_UNORM, false)
    }

    /// A CPU-readable BGRA texture, for reading a small region back.
    pub fn bgra_staging(&self, width: u32, height: u32) -> Result<ID3D11Texture2D, String> {
        self.texture(width, height, DXGI_FORMAT_B8G8R8A8_UNORM, true)
    }

    /// Writes tightly packed BGRA pixels into a rectangle of `texture`.
    pub fn write_bgra(&self, texture: &ID3D11Texture2D, x: u32, y: u32, width: u32, height: u32, pixels: &[u8]) {
        if width == 0 || height == 0 || pixels.len() < (width * height * 4) as usize {
            return;
        }
        let target = D3D11_BOX { left: x, top: y, front: 0, right: x + width, bottom: y + height, back: 1 };
        unsafe {
            self.context.UpdateSubresource(
                texture,
                0,
                Some(&target),
                pixels.as_ptr() as *const _,
                width * 4,
                0,
            );
        }
    }

    /// Reads a rectangle of a BGRA texture into tightly packed pixels, through `staging`
    /// (which must be at least as large as the rectangle).
    pub fn read_bgra(
        &self,
        texture: &ID3D11Texture2D,
        staging: &ID3D11Texture2D,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        out: &mut Vec<u8>,
    ) -> Result<(), String> {
        out.clear();
        if width == 0 || height == 0 {
            return Ok(());
        }
        let source = D3D11_BOX { left: x, top: y, front: 0, right: x + width, bottom: y + height, back: 1 };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context.CopySubresourceRegion(staging, 0, 0, 0, 0, texture, 0, Some(&source));
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|err| hr("mapping a texture region", err))?;
        }
        let pitch = mapped.RowPitch as usize;
        let row = width as usize * 4;
        if !mapped.pData.is_null() && pitch >= row {
            out.reserve(row * height as usize);
            for line in 0..height as usize {
                let start = unsafe { (mapped.pData as *const u8).add(line * pitch) };
                out.extend_from_slice(unsafe { std::slice::from_raw_parts(start, row) });
            }
        }
        unsafe { self.context.Unmap(staging, 0) };
        if out.len() == row * height as usize {
            Ok(())
        } else {
            Err("texture mapping is unusable".to_string())
        }
    }
}

/// How many output textures a scaler cycles through. An asynchronous encoder may still be
/// reading the texture of the frame before, so a texture is not written again until this
/// many frames later.
const OUTPUT_RING: usize = 4;

struct ScalerOutput {
    texture: ID3D11Texture2D,
    view: ID3D11VideoProcessorOutputView,
}

/// Converts and scales a BGRA texture to NV12 textures of one stream's size.
pub struct GpuScaler {
    gpu: Arc<GpuDevice>,
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    /// The source texture the input view was made for, and that view.
    input: Option<(ID3D11Texture2D, ID3D11VideoProcessorInputView)>,
    outputs: Vec<ScalerOutput>,
    next_output: usize,
    staging: Option<ID3D11Texture2D>,
    source: (u32, u32),
    target: (u32, u32),
    /// Time the latest `convert` (and `read_back`) took, in milliseconds.
    pub last_ms: f32,
}

impl GpuScaler {
    /// Scales the whole of a `source`-sized texture to fill `target` (stretching if the
    /// shapes differ).
    pub fn new(
        gpu: &Arc<GpuDevice>,
        source: (u32, u32),
        target: (u32, u32),
        fps: u32,
    ) -> Result<Self, String> {
        Self::with_placement(gpu, &Placement::whole(source, target), fps)
    }

    /// Scales the placement's crop into its content rectangle; the rest of the frame is
    /// black. The video processor filters (bilinear or better, by the driver).
    pub fn with_placement(gpu: &Arc<GpuDevice>, placement: &Placement, fps: u32) -> Result<Self, String> {
        let source = (placement.source_width, placement.source_height);
        let target = placement.frame_size();
        let rect = |rect: PixelRect| RECT {
            left: rect.left as i32,
            top: rect.top as i32,
            right: (rect.left + rect.width) as i32,
            bottom: (rect.top + rect.height) as i32,
        };
        let (source_rect, picture_rect) = (rect(placement.crop), rect(placement.content));
        let (Some(video_device), Some(video_context)) =
            (gpu.video_device.clone(), gpu.video_context.clone())
        else {
            return Err("the graphics device has no video processor".to_string());
        };
        if target.0 < 2 || target.1 < 2 || target.0 % 2 != 0 || target.1 % 2 != 0 {
            return Err(format!("NV12 needs even dimensions, got {}x{}", target.0, target.1));
        }
        let rate = DXGI_RATIONAL { Numerator: fps.max(1), Denominator: 1 };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: source.0,
            InputHeight: source.1,
            OutputFrameRate: rate,
            OutputWidth: target.0,
            OutputHeight: target.1,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        let enumerator = unsafe { video_device.CreateVideoProcessorEnumerator(&content) }
            .map_err(|err| hr("CreateVideoProcessorEnumerator", err))?;
        let supports = |format, flag: i32| {
            unsafe { enumerator.CheckVideoProcessorFormat(format) }
                .map(|support| support & flag as u32 != 0)
                .unwrap_or(false)
        };
        if !supports(DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT.0)
            || !supports(DXGI_FORMAT_NV12, D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0)
        {
            return Err("the video processor cannot convert BGRA to NV12".to_string());
        }
        let processor = unsafe { video_device.CreateVideoProcessor(&enumerator, 0) }
            .map_err(|err| hr("CreateVideoProcessor", err))?;

        unsafe {
            video_context.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            // No vendor "enhancements": the picture is a desktop, not a film.
            video_context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            let full = |size: (u32, u32)| RECT { left: 0, top: 0, right: size.0 as i32, bottom: size.1 as i32 };
            video_context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&source_rect));
            video_context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&picture_rect));
            video_context.VideoProcessorSetOutputTargetRect(&processor, true, Some(&full(target)));
            // Outside the picture: opaque black.
            let black = D3D11_VIDEO_COLOR {
                Anonymous: D3D11_VIDEO_COLOR_0 {
                    RGBA: D3D11_VIDEO_COLOR_RGBA { R: 0.0, G: 0.0, B: 0.0, A: 1.0 },
                },
            };
            video_context.VideoProcessorSetOutputBackgroundColor(&processor, false, &black);
            // sRGB full range in, BT.709 limited range out.
            if let Ok(context1) = video_context.cast::<ID3D11VideoContext1>() {
                context1.VideoProcessorSetStreamColorSpace1(
                    &processor,
                    0,
                    DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
                );
                context1.VideoProcessorSetOutputColorSpace1(
                    &processor,
                    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
                );
            } else {
                // Bit 1: RGB range (0 = full). Bit 2: matrix (1 = BT.709). Bits 4-5: nominal
                // range (1 = 16-235).
                let input = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 };
                let output = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: (1 << 2) | (1 << 4) };
                video_context.VideoProcessorSetStreamColorSpace(&processor, 0, &input);
                video_context.VideoProcessorSetOutputColorSpace(&processor, &output);
            }
        }

        let mut scaler = Self {
            gpu: gpu.clone(),
            video_device,
            video_context,
            enumerator,
            processor,
            input: None,
            outputs: Vec::with_capacity(OUTPUT_RING),
            next_output: 0,
            staging: None,
            source,
            target,
            last_ms: 0.0,
        };
        for _ in 0..OUTPUT_RING {
            let output = scaler.make_output()?;
            scaler.outputs.push(output);
        }
        Ok(scaler)
    }

    fn make_output(&self) -> Result<ScalerOutput, String> {
        let texture = self.gpu.texture(self.target.0, self.target.1, DXGI_FORMAT_NV12, false)?;
        let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
            },
        };
        let mut view: Option<ID3D11VideoProcessorOutputView> = None;
        unsafe {
            self.video_device.CreateVideoProcessorOutputView(
                &texture,
                &self.enumerator,
                &desc,
                Some(&mut view),
            )
        }
        .map_err(|err| hr("CreateVideoProcessorOutputView", err))?;
        Ok(ScalerOutput {
            texture,
            view: view.ok_or_else(|| "video processor output view unavailable".to_string())?,
        })
    }

    pub fn source_size(&self) -> (u32, u32) {
        self.source
    }

    pub fn device(&self) -> &Arc<GpuDevice> {
        &self.gpu
    }

    /// Converts `source` into the next output texture and returns it. The texture stays
    /// untouched for the next `OUTPUT_RING - 1` conversions.
    pub fn convert(&mut self, source: &ID3D11Texture2D) -> Result<ID3D11Texture2D, String> {
        let started = Instant::now();
        let reuse = self.input.as_ref().is_some_and(|(texture, _)| texture == source);
        if !reuse {
            let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: 0 },
                },
            };
            let mut view: Option<ID3D11VideoProcessorInputView> = None;
            unsafe {
                self.video_device.CreateVideoProcessorInputView(
                    source,
                    &self.enumerator,
                    &desc,
                    Some(&mut view),
                )
            }
            .map_err(|err| hr("CreateVideoProcessorInputView", err))?;
            let view = view.ok_or_else(|| "video processor input view unavailable".to_string())?;
            self.input = Some((source.clone(), view));
        }
        let input_view = self.input.as_ref().map(|(_, view)| view.clone());
        let output = &self.outputs[self.next_output];
        self.next_output = (self.next_output + 1) % self.outputs.len();

        let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
            Enable: true.into(),
            pInputSurface: std::mem::ManuallyDrop::new(input_view),
            ..Default::default()
        };
        let result = unsafe {
            self.video_context.VideoProcessorBlt(
                &self.processor,
                &output.view,
                0,
                std::slice::from_ref(&stream),
            )
        };
        unsafe { std::mem::ManuallyDrop::drop(&mut stream.pInputSurface) };
        result.map_err(|err| hr("VideoProcessorBlt", err))?;
        self.last_ms = started.elapsed().as_secs_f32() * 1000.0;
        Ok(output.texture.clone())
    }

    /// Copies an NV12 texture made by `convert` into `out` (`width * height * 3 / 2` bytes).
    pub fn read_back(&mut self, texture: &ID3D11Texture2D, out: &mut [u8]) -> Result<(), String> {
        let started = Instant::now();
        let (width, height) = (self.target.0 as usize, self.target.1 as usize);
        if out.len() != width * height * 3 / 2 {
            return Err("NV12 buffer has the wrong size".to_string());
        }
        if self.staging.is_none() {
            self.staging =
                Some(self.gpu.texture(self.target.0, self.target.1, DXGI_FORMAT_NV12, true)?);
        }
        let staging = self.staging.as_ref().expect("staging texture");
        let context = &self.gpu.context;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            context.CopyResource(staging, texture);
            context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|err| hr("mapping the NV12 picture", err))?;
        }
        let pitch = mapped.RowPitch as usize;
        let ok = !mapped.pData.is_null() && pitch >= width;
        if ok {
            // Luma rows, then the interleaved chroma rows, all at the same pitch.
            let base = mapped.pData as *const u8;
            for row in 0..height + height / 2 {
                let line = unsafe { std::slice::from_raw_parts(base.add(row * pitch), width) };
                out[row * width..(row + 1) * width].copy_from_slice(line);
            }
        }
        unsafe { context.Unmap(staging, 0) };
        self.last_ms += started.elapsed().as_secs_f32() * 1000.0;
        if ok {
            Ok(())
        } else {
            Err("NV12 mapping is unusable".to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Converts a solid BGRA picture on the GPU and returns `(y, u, v)` of its centre.
    fn convert_solid(gpu: &Arc<GpuDevice>, bgr: [u8; 3]) -> Option<(u8, u8, u8)> {
        let (sw, sh, tw, th) = (128u32, 96u32, 64u32, 48u32);
        let source = gpu.bgra_texture(sw, sh).ok()?;
        let pixels: Vec<u8> = (0..sw * sh).flat_map(|_| [bgr[0], bgr[1], bgr[2], 255]).collect();
        gpu.write_bgra(&source, 0, 0, sw, sh, &pixels);
        let mut scaler = GpuScaler::new(gpu, (sw, sh), (tw, th), 60).ok()?;
        let nv12 = scaler.convert(&source).ok()?;
        let mut out = vec![0u8; (tw * th * 3 / 2) as usize];
        scaler.read_back(&nv12, &mut out).ok()?;
        let (tw, th) = (tw as usize, th as usize);
        let luma = out[th / 2 * tw + tw / 2];
        let chroma = tw * th + th / 4 * tw + tw / 2;
        Some((luma, out[chroma], out[chroma + 1]))
    }

    #[test]
    fn gpu_conversion_is_bt709_limited_range() {
        // Machines without a usable video processor (CI, remote sessions) skip this.
        let Ok(gpu) = GpuDevice::default_adapter() else { return };
        if !gpu.has_video_processor() {
            return;
        }
        for (bgr, expected) in [
            ([0u8, 0, 0], (16i32, 128i32, 128i32)),
            ([255, 255, 255], (235, 128, 128)),
            ([0, 0, 255], (63, 102, 240)),
            ([0, 255, 0], (173, 42, 26)),
            ([255, 0, 0], (32, 240, 118)),
        ] {
            let Some((y, u, v)) = convert_solid(&gpu, bgr) else { return };
            let close = |got: u8, want: i32| (got as i32 - want).abs() <= 3;
            assert!(
                close(y, expected.0) && close(u, expected.1) && close(v, expected.2),
                "{bgr:?} -> ({y}, {u}, {v}), expected {expected:?} on {}",
                gpu.adapter_name
            );
        }
    }

    #[test]
    fn texture_regions_round_trip() {
        let Ok(gpu) = GpuDevice::default_adapter() else { return };
        let Ok(texture) = gpu.bgra_texture(64, 64) else { return };
        let Ok(staging) = gpu.bgra_staging(16, 16) else { return };
        let pixels: Vec<u8> = (0..8 * 4 * 4).map(|index| index as u8).collect();
        gpu.write_bgra(&texture, 10, 20, 8, 4, &pixels);
        let mut read = Vec::new();
        gpu.read_bgra(&texture, &staging, 10, 20, 8, 4, &mut read).unwrap();
        assert_eq!(read, pixels);
    }
}
