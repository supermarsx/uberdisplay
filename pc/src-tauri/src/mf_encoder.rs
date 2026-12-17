use crate::codec::CodecId;
#[cfg(windows)]
use crate::capture;

#[cfg(windows)]
use windows::core::GUID;
#[cfg(windows)]
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFMediaBuffer, IMFMediaType, IMFTransform, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFCreateDXGISurfaceBuffer, MFShutdown, MFStartup, MFTEnumEx,
    MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_ENUM_FLAG_LOCALMFT, MFT_ENUM_FLAG_SYNCMFT,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_REGISTER_TYPE_INFO, MFT_CATEGORY_VIDEO_ENCODER,
    MFMediaType_Video, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12,
    MF_E_TRANSFORM_NEED_MORE_INPUT, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MPEG2_PROFILE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
    MFVideoInterlace_Progressive, MF_VERSION,
};
#[cfg(windows)]
use windows::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
};
#[cfg(windows)]
use windows::core::Interface;
#[cfg(windows)]
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
#[cfg(windows)]
use std::mem::ManuallyDrop;

#[cfg(all(test, windows))]
fn record_mf_stage(args: std::fmt::Arguments<'_>) {
    use std::io::Write;
    if let Some(path) = std::env::var_os("UBERDISPLAY_MF_TRACE") {
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{args}");
        }
    }
}

#[cfg(all(test, windows))]
std::thread_local! {
    static MF_LOW_LATENCY_OVERRIDE: std::cell::Cell<Option<bool>> =
        const { std::cell::Cell::new(None) };
}

pub struct MfEncoder {
    pub codec_id: CodecId,
    pub width: i32,
    pub height: i32,
    pub bitrate_kbps: u32,
    pub fps: u32,
    pub keyframe_interval: u32,
    frame_index: u64,
    #[cfg(windows)]
    com_initialized: bool,
    #[cfg(windows)]
    mf_started: bool,
    #[cfg(windows)]
    encoder_available: bool,
    #[cfg(windows)]
    transform: Option<IMFTransform>,
    #[cfg(windows)]
    output_buffer_len: u32,
    #[cfg(windows)]
    last_error: Option<String>,
    #[cfg(windows)]
    use_dxgi_surface: bool,
    pub display_target_id: Option<String>,
}

impl MfEncoder {
    pub fn new(
        codec_id: CodecId,
        width: i32,
        height: i32,
        bitrate_kbps: u32,
        fps: u32,
        keyframe_interval: u32,
        display_target_id: Option<String>,
    ) -> Result<Self, String> {
        let aligned_width = (width.max(2)) & !1;
        let aligned_height = (height.max(2)) & !1;
        match codec_id {
            CodecId::H264 | CodecId::H265 => {
                #[cfg(windows)]
                let init = init_media_foundation(
                    codec_id,
                    aligned_width,
                    aligned_height,
                    bitrate_kbps,
                    fps,
                )?;
                Ok(Self {
                    codec_id,
                    width: aligned_width,
                    height: aligned_height,
                    bitrate_kbps,
                    fps,
                    keyframe_interval,
                    frame_index: 0,
                    #[cfg(windows)]
                    com_initialized: init.com_initialized,
                    #[cfg(windows)]
                    mf_started: init.mf_started,
                    #[cfg(windows)]
                    encoder_available: init.encoder_available,
                    #[cfg(windows)]
                    transform: init.transform,
                    #[cfg(windows)]
                    output_buffer_len: init.output_buffer_len,
                    #[cfg(windows)]
                    last_error: None,
                    #[cfg(windows)]
                    use_dxgi_surface: init.use_dxgi_surface,
                    display_target_id,
                })
            }
            _ => Err("Media Foundation encoder supports H.264/H.265 only".to_string()),
        }
    }

    /// A delayed Media Foundation transform can legitimately emit no frame yet.
    /// Only actual encoded output is ever eligible for transmission.
    pub fn encode_frame(&mut self) -> Result<Option<(Vec<u8>, u64)>, String> {
        #[cfg(windows)]
        {
            if !self.encoder_available {
                return Err("No Media Foundation encoder is available for this codec".into());
            }
            self.last_error = None;
            let output = self.encode_mf_frame();
            if let Some(error) = self.last_error.take() {
                return Err(error);
            }
            Ok(output.filter(|(payload, _)| !payload.is_empty()))
        }
        #[cfg(not(windows))]
        {
            Err("Desktop video encoding is only implemented on Windows".into())
        }
    }
}

#[cfg(windows)]
impl Drop for MfEncoder {
    fn drop(&mut self) {
    drop(self.transform.take());
    if self.mf_started {
        unsafe {
            let _ = MFShutdown();
        }
    }
        if self.com_initialized {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

#[cfg(windows)]
struct MfInit {
    com_initialized: bool,
    mf_started: bool,
    encoder_available: bool,
    transform: Option<IMFTransform>,
    output_buffer_len: u32,
    use_dxgi_surface: bool,
}

#[cfg(windows)]
fn init_media_foundation(
    codec_id: CodecId,
    width: i32,
    height: i32,
    bitrate_kbps: u32,
    fps: u32,
) -> Result<MfInit, String> {
    #[cfg(test)]
    record_mf_stage(format_args!("MF_STAGE before COM"));
    let com_result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let com_initialized = com_result.is_ok();
    if !com_initialized {
        return Err(format!("COM init failed: 0x{:08x}", com_result.0));
    }

    #[cfg(test)]
    record_mf_stage(format_args!("MF_STAGE before startup"));
    if let Err(err) = unsafe { MFStartup(MF_VERSION, 0) } {
        unsafe {
            CoUninitialize();
        }
        return Err(format!("Media Foundation startup failed: 0x{:08x}", err.code().0));
    }
    #[cfg(test)]
    record_mf_stage(format_args!("MF_STAGE after startup"));
    let mf_started = true;

    let (transform, output_buffer_len, use_dxgi_surface) =
        match init_transform(codec_id, width, height, bitrate_kbps, fps) {
            Ok((Some(transform), length, use_dxgi_surface)) => (Some(transform), length, use_dxgi_surface),
            result => {
                unsafe {
                    let _ = MFShutdown();
                    CoUninitialize();
                }
                return Err(result.err().unwrap_or_else(|| format!("No Media Foundation encoder for {:?}", codec_id)));
            }
        };
    let encoder_available = true;
    Ok(MfInit {
        com_initialized,
        mf_started,
        encoder_available,
        transform,
        output_buffer_len,
        use_dxgi_surface,
    })
}

#[cfg(windows)]
fn use_low_latency() -> bool {
    #[cfg(test)]
    if let Some(value) = MF_LOW_LATENCY_OVERRIDE.with(std::cell::Cell::get) {
        return value;
    }
    true
}

#[cfg(windows)]
fn init_transform(
    codec_id: CodecId,
    width: i32,
    height: i32,
    bitrate_kbps: u32,
    fps: u32,
) -> Result<(Option<IMFTransform>, u32, bool), String> {
    let output_guid: GUID = match codec_id {
        CodecId::H264 => MFVideoFormat_H264,
        CodecId::H265 => MFVideoFormat_HEVC,
        _ => return Ok((None, 0, false)),
    };

    let output_type = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: output_guid,
    };

    let mut activate: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    let flags = MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT;
    #[cfg(test)]
    record_mf_stage(format_args!("MF_STAGE before enum for {:?}", codec_id));
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            flags,
            None,
            Some(&output_type),
            &mut activate,
            &mut count,
        )
    }
    .map_err(|err| format!("MFEnumEx failed: 0x{:08x}", err.code().0))?;
    #[cfg(test)]
    record_mf_stage(format_args!("MF_STAGE after enum count={count}"));
    if count == 0 || activate.is_null() {
        return Ok((None, 0, false));
    }

    let mut transform: Option<IMFTransform> = None;
    unsafe {
        let slice = std::slice::from_raw_parts_mut(activate, count as usize);
        for item in slice.iter_mut() {
            if let Some(activate_item) = item.take() {
                if transform.is_none() {
                    #[cfg(test)]
                    record_mf_stage(format_args!("MF_STAGE before activation"));
                    if let Ok(instance) = activate_item.ActivateObject::<IMFTransform>() {
                        transform = Some(instance);
                    }
                }
                drop(activate_item);
            }
        }
        CoTaskMemFree(Some(activate as *const _));
    }

    #[cfg(test)]
    record_mf_stage(format_args!("MF_STAGE after activation"));
    let Some(transform) = transform else {
        return Ok((None, 0, false));
    };

    if use_low_latency() {
        use windows::Win32::Media::MediaFoundation::MF_LOW_LATENCY;
        let option = unsafe {
            transform
                .GetAttributes()
                .and_then(|attributes| attributes.SetUINT32(&MF_LOW_LATENCY, 1))
        };
        // Optional capability: a provider that cannot set it may still be
        // usable. Stop labelling pictures with capture time regardless.
        #[cfg(test)]
        record_mf_stage(format_args!("MF_AB option=MF_LOW_LATENCY result={option:?}"));
        #[cfg(not(test))]
        if let Err(err) = option {
            eprintln!("Media Foundation encoder did not enable low latency: {err}");
        }
    }

    // Microsoft H.264 and HEVC transforms require output before input.
    // NV12 is a documented input format for both reference encoders.
    #[cfg(test)]
    record_mf_stage(format_args!("MF_STAGE before types"));
    let output_type = build_output_type(codec_id, width, height, fps, bitrate_kbps)?;
    let input_type = build_input_type(MFVideoFormat_NV12, width, height, fps)?;
    let use_dxgi_surface = false;
    unsafe {
        #[cfg(test)]
        record_mf_stage(format_args!("MF_STAGE before setting output"));
        transform
            .SetOutputType(0, &output_type, 0)
            .map_err(|err| format!("MF SetOutputType failed: 0x{:08x}", err.code().0))?;
        #[cfg(test)]
        record_mf_stage(format_args!("MF_STAGE before setting input"));
        transform
            .SetInputType(0, &input_type, 0)
            .map_err(|err| format!("MF SetInputType failed: 0x{:08x}", err.code().0))?;
        let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
        let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
    }

    #[cfg(test)]
    record_mf_stage(format_args!("MF_STAGE before output size"));
    let output_buffer_len = get_output_buffer_len(&transform);
    Ok((Some(transform), output_buffer_len, use_dxgi_surface))
}

#[cfg(windows)]
fn build_input_type(subtype: GUID, width: i32, height: i32, fps: u32) -> Result<IMFMediaType, String> {
    let media_type = unsafe { MFCreateMediaType() }
        .map_err(|err| format!("MFCreateMediaType failed: 0x{:08x}", err.code().0))?;
    unsafe {
        media_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|err| format!("MF Set major type failed: 0x{:08x}", err.code().0))?;
        media_type
            .SetGUID(&MF_MT_SUBTYPE, &subtype)
            .map_err(|err| format!("MF Set subtype failed: 0x{:08x}", err.code().0))?;
        set_attribute_size(&media_type, &MF_MT_FRAME_SIZE, width as u32, height as u32)?;
        set_attribute_ratio(&media_type, &MF_MT_FRAME_RATE, fps, 1)?;
        set_attribute_ratio(&media_type, &MF_MT_PIXEL_ASPECT_RATIO, 1, 1)?;
        media_type
            .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            .map_err(|err| format!("MF Set interlace failed: 0x{:08x}", err.code().0))?;
    }
    Ok(media_type)
}

#[cfg(windows)]
fn build_output_type(
    codec_id: CodecId,
    width: i32,
    height: i32,
    fps: u32,
    bitrate_kbps: u32,
) -> Result<IMFMediaType, String> {
    let output_guid = match codec_id {
        CodecId::H264 => MFVideoFormat_H264,
        CodecId::H265 => MFVideoFormat_HEVC,
        _ => return Err("Unsupported output codec".to_string()),
    };
    let media_type = unsafe { MFCreateMediaType() }
        .map_err(|err| format!("MFCreateMediaType failed: 0x{:08x}", err.code().0))?;
    unsafe {
        media_type
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|err| format!("MF Set major type failed: 0x{:08x}", err.code().0))?;
        media_type
            .SetGUID(&MF_MT_SUBTYPE, &output_guid)
            .map_err(|err| format!("MF Set subtype failed: 0x{:08x}", err.code().0))?;
        set_attribute_size(&media_type, &MF_MT_FRAME_SIZE, width as u32, height as u32)?;
        set_attribute_ratio(&media_type, &MF_MT_FRAME_RATE, fps, 1)?;
        set_attribute_ratio(&media_type, &MF_MT_PIXEL_ASPECT_RATIO, 1, 1)?;
        media_type
            .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
            .map_err(|err| format!("MF Set interlace failed: 0x{:08x}", err.code().0))?;
        if matches!(codec_id, CodecId::H265) {
            // eAVEncH265VProfile_Main_420_8 (8-bit Main profile).
            media_type
                .SetUINT32(&MF_MT_MPEG2_PROFILE, 1)
                .map_err(|err| format!("MF Set HEVC profile failed: 0x{:08x}", err.code().0))?;
        }
        media_type
            .SetUINT32(&MF_MT_AVG_BITRATE, bitrate_kbps.saturating_mul(1000))
            .map_err(|err| format!("MF Set bitrate failed: 0x{:08x}", err.code().0))?;
    }
    Ok(media_type)
}

#[cfg(windows)]
fn get_output_buffer_len(transform: &IMFTransform) -> u32 {
    if let Ok(info) = unsafe { transform.GetOutputStreamInfo(0) } {
        if info.cbSize > 0 {
            return info.cbSize;
        }
    }
    0
}

#[cfg(windows)]
fn drain_output(transform: &IMFTransform, output_buffer_len: u32) -> Result<Option<(Vec<u8>, u64)>, String> {
    let stream = unsafe { transform.GetOutputStreamInfo(0) }
        .map_err(|err| format!("MF GetOutputStreamInfo failed: 0x{:08x}", err.code().0))?;
    let sample = if stream.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0 {
        None
    } else {
        let sample = unsafe { MFCreateSample() }
            .map_err(|err| format!("MFCreateSample failed: 0x{:08x}", err.code().0))?;
        let buffer = unsafe { MFCreateMemoryBuffer(output_buffer_len.max(stream.cbSize).max(1024)) }
            .map_err(|err| format!("MFCreateMemoryBuffer failed: 0x{:08x}", err.code().0))?;
        unsafe { sample.AddBuffer(&buffer) }
            .map_err(|err| format!("MF AddBuffer failed: 0x{:08x}", err.code().0))?;
        Some(sample)
    };
    let mut output = MFT_OUTPUT_DATA_BUFFER {
        dwStreamID: 0,
        pSample: ManuallyDrop::new(sample),
        dwStatus: 0,
        pEvents: ManuallyDrop::new(None),
    };
    let mut status = 0u32;
    let output_result = unsafe { transform.ProcessOutput(0, std::slice::from_mut(&mut output), &mut status) };
    // The raw Windows struct has no Drop; release returned events and sample
    // references on both success and failure, once per output call.
    let sample = unsafe { ManuallyDrop::take(&mut output.pSample) };
    drop(unsafe { ManuallyDrop::take(&mut output.pEvents) });
    if let Err(err) = output_result {
        if err.code() == MF_E_TRANSFORM_NEED_MORE_INPUT {
            return Ok(None);
        }
        return Err(format!("MF ProcessOutput failed: 0x{:08x}", err.code().0));
    }

    let Some(sample) = sample else {
        return Ok(None);
    };
    let buffer = unsafe { sample.ConvertToContiguousBuffer() }
        .map_err(|err| format!("MF ConvertToContiguousBuffer failed: 0x{:08x}", err.code().0))?;
    unsafe {
        let mut data: *mut u8 = std::ptr::null_mut();
        let mut max_len = 0u32;
        let mut current_len = 0u32;
        buffer
            .Lock(&mut data, Some(&mut max_len), Some(&mut current_len))
            .map_err(|err| format!("MF buffer lock failed: 0x{:08x}", err.code().0))?;
        let slice = if data.is_null() || current_len == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(data as *const u8, current_len as usize)
        };
        let payload = slice.to_vec();
        buffer
            .Unlock()
            .map_err(|err| format!("MF buffer unlock failed: 0x{:08x}", err.code().0))?;
        if payload.is_empty() {
            return Ok(None);
        }
        // An encoder can buffer and reorder pictures. Only the sample's PTS
        // belongs to these bytes; the latest capture can be several frames ahead.
        let output_time = sample.GetSampleTime()
            .map_err(|err| format!("MF output sample has no presentation time: 0x{:08x}", err.code().0))?;
        let pts = u64::try_from(output_time)
            .map_err(|_| format!("MF output sample has negative presentation time: {output_time}"))?;
        #[cfg(test)]
        record_mf_stage(format_args!("MF_CLOCK output_time={pts} bytes={}", payload.len()));
        Ok(Some((payload, pts)))
    }
}

#[cfg(windows)]
impl MfEncoder {
    fn encode_mf_frame(&mut self) -> Option<(Vec<u8>, u64)> {
        let buffer = if self.use_dxgi_surface {
            match capture::capture_dxgi_surface(
                self.width,
                self.height,
                self.display_target_id.as_deref(),
            ) {
                Ok(frame) => {
                    let buffer = unsafe {
                        MFCreateDXGISurfaceBuffer(
                            &ID3D11Texture2D::IID,
                            &frame.texture,
                            0,
                            false,
                        )
                    };
                    match buffer {
                        Ok(buffer) => buffer,
                        Err(err) => {
                            self.last_error =
                                Some(format!("MFCreateDXGISurfaceBuffer failed: 0x{:08x}", err.code().0));
                            return None;
                        }
                    }
                }
                Err(err) => {
                    self.last_error = Some(err);
                    return None;
                }
            }
        } else {
            let nv12 = capture::capture_nv12_with_target(
                self.width,
                self.height,
                self.display_target_id.as_deref(),
            );
            let nv12 = match nv12 {
                Ok(data) => data,
                Err(err) => {
                    self.last_error = Some(err);
                    return None;
                }
            };
            match create_nv12_sample_with_data(self.width, self.height, &nv12) {
                Ok(buffer) => buffer,
                Err(err) => {
                    self.last_error = Some(err);
                    return None;
                }
            }
        };
        self.encode_buffer(buffer)
    }

    fn encode_buffer(&mut self, buffer: IMFMediaBuffer) -> Option<(Vec<u8>, u64)> {
        let transform = self.transform.as_ref()?;
        let sample = match unsafe { MFCreateSample() } {
            Ok(sample) => sample,
            Err(err) => {
                self.last_error = Some(format!("MFCreateSample failed: 0x{:08x}", err.code().0));
                return None;
            }
        };
        if unsafe { sample.AddBuffer(&buffer) }.is_err() {
            self.last_error = Some("MF AddBuffer failed".to_string());
            return None;
        }
        let timestamp = estimate_timestamp_100ns(self.frame_index, self.fps);
        self.frame_index = self.frame_index.wrapping_add(1);
        let time = i64::try_from(timestamp).ok()?;
        if let Err(err) = unsafe { sample.SetSampleTime(time) } {
            self.last_error = Some(format!("MF SetSampleTime failed: 0x{:08x}", err.code().0));
            return None;
        }
        let frame_duration = (10_000_000u64 / self.fps.max(1) as u64) as i64;
        if let Err(err) = unsafe { sample.SetSampleDuration(frame_duration) } {
            self.last_error = Some(format!("MF SetSampleDuration failed: 0x{:08x}", err.code().0));
            return None;
        }
        if let Err(err) = unsafe { transform.ProcessInput(0, &sample, 0) } {
            self.last_error = Some(format!("MF ProcessInput failed: 0x{:08x}", err.code().0));
            return None;
        }
        #[cfg(test)]
        record_mf_stage(format_args!("MF_CLOCK submitted_time={timestamp}"));
        match drain_output(transform, self.output_buffer_len) {
            Ok(output) => output,
            Err(err) => {
                self.last_error = Some(err);
                None
            }
        }
    }

}

#[cfg(windows)]
fn create_nv12_sample_with_data(
    width: i32,
    height: i32,
    data: &[u8],
) -> Result<IMFMediaBuffer, String> {
    let frame_size = (width.max(1) as usize) * (height.max(1) as usize);
    let buffer_len = frame_size + (frame_size / 2);
    if data.len() != buffer_len {
        return Err(format!("Unexpected NV12 size: got {}, expected {buffer_len}", data.len()));
    }
    let buffer = unsafe { MFCreateMemoryBuffer(buffer_len as u32) }
        .map_err(|err| format!("MFCreateMemoryBuffer failed: 0x{:08x}", err.code().0))?;
    unsafe {
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut max_len = 0u32;
        let mut current_len = 0u32;
        buffer
            .Lock(&mut ptr, Some(&mut max_len), Some(&mut current_len))
            .map_err(|err| format!("MF buffer lock failed: 0x{:08x}", err.code().0))?;
        if ptr.is_null() || (max_len as usize) < buffer_len {
            let _ = buffer.Unlock();
            return Err("Media Foundation returned an invalid buffer".into());
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, buffer_len);
        buffer
            .Unlock()
            .map_err(|err| format!("MF buffer unlock failed: 0x{:08x}", err.code().0))?;
        buffer
            .SetCurrentLength(buffer_len as u32)
            .map_err(|err| format!("MF buffer length failed: 0x{:08x}", err.code().0))?;
    }
    Ok(buffer)
}

#[cfg(windows)]
fn set_attribute_size(
    media_type: &IMFMediaType,
    key: &GUID,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let value = ((width as u64) << 32) | height as u64;
    unsafe {
        media_type
            .SetUINT64(key, value)
            .map_err(|err| format!("MF Set size failed: 0x{:08x}", err.code().0))
    }
}

#[cfg(windows)]
fn set_attribute_ratio(
    media_type: &IMFMediaType,
    key: &GUID,
    numerator: u32,
    denominator: u32,
) -> Result<(), String> {
    let value = ((numerator as u64) << 32) | denominator as u64;
    unsafe {
        media_type
            .SetUINT64(key, value)
            .map_err(|err| format!("MF Set ratio failed: 0x{:08x}", err.code().0))
    }
}

fn estimate_timestamp_100ns(frame_index: u64, fps: u32) -> u64 {
    let fps = fps.max(1) as u64;
    frame_index.saturating_mul(10_000_000 / fps)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn nal_types(encoded: &[u8], codec: CodecId) -> Vec<u8> {
        (0..encoded.len().saturating_sub(3))
            .filter(|&i| encoded[i..].starts_with(&[0, 0, 1]))
            .map(|i| match codec {
                CodecId::H264 => encoded[i + 3] & 0x1f,
                CodecId::H265 => (encoded[i + 3] >> 1) & 0x3f,
                _ => unreachable!(),
            })
            .collect()
    }

    fn verify_transform(codec: CodecId) {
        record_mf_stage(format_args!("MF_STAGE encoder test entered: {codec:?}"));
        let (width, height) = (320, 240);
        let area = (width * height) as usize;
        let mut encoder = MfEncoder::new(codec, width, height, 1_000, 30, 30, None)
            .expect("codec transform must configure on this Windows runner");
        record_mf_stage(format_args!("MF_STAGE encoder opened"));
        let mut encoded = Vec::new();
        let mut presentation_times = std::collections::BTreeSet::new();
        let mut first_output_at = None;
        let mut first_pts = None;
        let mut previous_pts = None;
        let mut buffered_ticks = Vec::new();
        let mut reordered = 0;
        for n in 0..60 {
            let mut nv12 = vec![128; area * 3 / 2];
            nv12[..area].fill(if n % 2 == 0 { 32 } else { 196 });
            let sample = create_nv12_sample_with_data(width, height, &nv12).unwrap();
            if let Some((bytes, pts)) = encoder.encode_buffer(sample) {
                assert!(!bytes.is_empty());
                let input_time = estimate_timestamp_100ns(n, 30);
                assert!(pts <= input_time, "future PTS");
                buffered_ticks.push(input_time - pts);
                if previous_pts.is_some_and(|previous| pts < previous) {
                    reordered += 1;
                }
                previous_pts = Some(pts);
                assert!(presentation_times.insert(pts), "duplicate picture PTS: {pts}");
                first_output_at.get_or_insert(n);
                first_pts.get_or_insert(pts);
                if codec == CodecId::H264
                    && use_low_latency()
                    && presentation_times.len() <= 6
                    && bytes.len() <= 4096
                {
                    use std::fmt::Write as _;
                    let mut hex = String::with_capacity(bytes.len() * 2);
                    for byte in &bytes {
                        write!(&mut hex, "{byte:02x}").unwrap();
                    }
                    eprintln!("MF_AB_H264_MARKER index={} pts={pts} bytes={hex}", presentation_times.len() - 1);
                }
                encoded.extend(bytes);
            } else {
                assert!(encoder.last_error.is_none(), "transform failed: {:?}", encoder.last_error);
            }
        }
        eprintln!("{codec:?} emitted {} pictures; first output at submit {:?}, PTS {:?}",
            presentation_times.len(), first_output_at, first_pts);
        assert!(presentation_times.len() > 1, "not enough timestamped pictures");
        buffered_ticks.sort_unstable();
        let p50 = buffered_ticks[buffered_ticks.len() / 2];
        eprintln!(
            "MF_AB codec={codec:?} low_latency={} emitted={} first_submit={} first_pts={} reordered={reordered} buffer_p50_100ns={p50}",
            use_low_latency(),
            presentation_times.len(),
            first_output_at.unwrap(),
            first_pts.unwrap()
        );
        let types = nal_types(&encoded, codec);
        eprintln!("{:?} encoded {} bytes; NAL types {:?}", codec, encoded.len(), types);
        assert!(match codec {
            CodecId::H264 => types.iter().any(|&nal| matches!(nal, 1 | 5)),
            CodecId::H265 => types.iter().any(|&nal| nal <= 31),
            _ => false,
        }, "no coded picture found in expected Annex B stream");
    }

    #[test]
    #[ignore = "requires a Windows host with an H.264 transform"]
    fn synthetic_video_emits_real_nals_h264() {
        MF_LOW_LATENCY_OVERRIDE.with(|mode| mode.set(Some(false)));
        verify_transform(CodecId::H264);
        MF_LOW_LATENCY_OVERRIDE.with(|mode| mode.set(None));
        verify_transform(CodecId::H264);
    }

    #[test]
    #[ignore = "requires a Windows host with an HEVC transform"]
    fn synthetic_video_emits_real_nals_hevc() {
        verify_transform(CodecId::H265);
    }
}
