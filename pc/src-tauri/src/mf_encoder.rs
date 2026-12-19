//! Media Foundation H.264 / H.265 encoder.
//!
//! Takes NV12 frames, either as textures on the capture's graphics device (a hardware encoder
//! on that adapter reads them where they are) or in system memory, and returns Annex B access
//! units. Hardware encoder MFTs (asynchronous) are tried first, the inbox software encoder
//! (synchronous) is the fallback. The encoder never invents data: a frame that cannot be
//! encoded is an error, not a placeholder.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::codec::CodecId;
#[cfg(not(windows))]
use crate::encoder::EncoderBackend;

/// Which kind of encoder MFT to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncoderPreference {
    /// Hardware when one accepts the session's format, software otherwise.
    Auto,
    Hardware,
    Software,
}

impl EncoderPreference {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "auto" | "" => Some(Self::Auto),
            "hardware" | "hw" | "gpu" => Some(Self::Hardware),
            "software" | "sw" | "cpu" => Some(Self::Software),
            _ => None,
        }
    }

    /// `UBERDISPLAY_ENCODER=auto|hardware|software`; anything else means `Auto`.
    pub fn from_env() -> Self {
        std::env::var("UBERDISPLAY_ENCODER")
            .ok()
            .and_then(|value| Self::from_name(&value))
            .unwrap_or(Self::Auto)
    }
}

#[derive(Debug, Clone)]
pub struct EncoderConfig {
    pub codec: CodecId,
    /// Even, in pixels.
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
    /// Frames between the keyframes the encoder inserts on its own.
    pub gop_frames: u32,
    pub preference: EncoderPreference,
    /// When the encoder cannot produce `fps` frames a second at this size, open it for the
    /// highest standard rate it can sustain instead (see `EncoderReport`).
    pub allow_lower_fps: bool,
    /// Only encoders whose name contains this text (case ignored) are considered; `None`
    /// leaves the choice open. `UBERDISPLAY_ENCODER_NAME` does the same from outside.
    pub encoder_name: Option<String>,
    /// Only hardware encoders on the adapter with this LUID are considered.
    pub adapter_luid: Option<u64>,
    /// How the encoder is tuned; the default is what a display stream wants.
    pub tuning: EncoderTuning,
}

/// Rate control of the encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RateControl {
    /// Low-delay VBR where the encoder has it, else CBR.
    #[default]
    Auto,
    Cbr,
    /// Peak-constrained VBR: the mean bitrate with the maximum bitrate as the ceiling.
    Vbr,
}

impl RateControl {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "auto" | "automatic" | "" => Some(Self::Auto),
            "cbr" => Some(Self::Cbr),
            "vbr" => Some(Self::Vbr),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Cbr => "cbr",
            Self::Vbr => "vbr",
        }
    }
}

/// Encoder settings beyond size, rate and bitrate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncoderTuning {
    /// One frame in, one frame out, no lookahead, a video buffer of about one frame.
    pub low_latency: bool,
    pub rate_control: RateControl,
    /// Ceiling for VBR, in kbit/s; `None` is twice the mean.
    pub max_bitrate_kbps: Option<u32>,
    /// Ask for gradual intra refresh (where the encoder has it), so a lost frame heals
    /// without a full keyframe.
    pub intra_refresh: bool,
}

impl Default for EncoderTuning {
    fn default() -> Self {
        Self { low_latency: true, rate_control: RateControl::Auto, max_bitrate_kbps: None, intra_refresh: false }
    }
}

/// One encoded access unit in Annex B form.
#[derive(Debug, Clone)]
pub struct EncodedFrame {
    pub data: Vec<u8>,
    /// IDR / IRAP picture. Keyframes always carry their parameter sets.
    pub keyframe: bool,
    pub timestamp_100ns: u64,
}

/// A picture for the encoder.
pub enum EncoderInput<'a> {
    /// NV12 in system memory, `width * height * 3 / 2` bytes.
    Nv12(&'a [u8]),
    /// An NV12 texture on the device the encoder was opened with.
    #[cfg(windows)]
    Texture(&'a windows::Win32::Graphics::Direct3D11::ID3D11Texture2D),
}

/// One row of `probe_encoders`: how fast one encoder is at one size and rate.
#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeRow {
    pub encoder: String,
    pub hardware: bool,
    /// The adapter a hardware encoder runs on; empty for software.
    pub adapter: String,
    pub adapter_luid: Option<u64>,
    /// How the encoder was matched to its adapter: `LUID` or `vendor id`.
    pub matched_by: String,
    /// It took GPU textures (zero copy) rather than system memory.
    pub texture_input: bool,
    /// Median time to take one frame (GPU convert + encode, or copy + encode), in ms.
    pub frame_ms: Option<f32>,
    pub error: Option<String>,
}

/// What opening an encoder measured and decided.
#[derive(Debug, Clone, Default)]
pub struct EncoderReport {
    /// The frame rate the session asked for.
    pub requested_fps: u32,
    /// The frame rate the encoder was opened for: `requested_fps`, or less when the encoder
    /// cannot sustain that and `allow_lower_fps` was set.
    pub fps: u32,
    /// Median time to convert and encode one busy frame of this size, when it was measured.
    pub frame_ms: Option<f32>,
    /// Why this encoder was picked.
    pub selection: String,
    /// Set when `fps` is lower than `requested_fps`: what was chosen and why.
    pub rate_note: Option<String>,
    /// Set when a hardware encoder was wanted and the session runs in software.
    pub hardware_fallback: Option<String>,
    /// The encoder reads textures (zero copy) rather than system memory.
    pub texture_input: bool,
    /// What the encoder made of the tuning: rate control in effect, whether the video
    /// buffer and intra refresh were accepted.
    pub tuning_note: String,
    /// Intra refresh was asked for and the encoder does not have it.
    pub intra_refresh_unsupported: bool,
}

/// Encoder objects alive in this process.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EncoderCounts {
    pub encoders: usize,
    pub hardware_sessions: usize,
    pub event_threads: usize,
}

pub fn nv12_len(width: u32, height: u32) -> usize {
    let luma = width as usize * height as usize;
    luma + luma / 2
}

/// Share of the frame interval converting and encoding may use; the rest is for the capture
/// hand-over, the send and scheduling slack.
pub const PROBE_BUDGET_SHARE: f32 = 0.8;

/// Frame rates a stream is lowered to when its encoder cannot sustain the one asked for.
pub const RATE_LADDER: [u32; 16] =
    [480, 360, 240, 165, 144, 120, 90, 75, 60, 50, 48, 30, 24, 20, 15, 10];

/// The highest frame rate an encoder that needs `frame_ms` per frame can hold: `requested`
/// when that fits, else the highest standard rate below it that does (at least 10).
pub fn sustainable_rate(requested: u32, frame_ms: f32) -> u32 {
    let requested = requested.max(1);
    if frame_ms <= 0.0 {
        return requested;
    }
    let fits = |fps: u32| frame_ms <= 1000.0 / fps as f32 * PROBE_BUDGET_SHARE;
    if fits(requested) {
        return requested;
    }
    RATE_LADDER
        .iter()
        .copied()
        .find(|&fps| fps < requested && fits(fps))
        .unwrap_or_else(|| requested.min(10))
}

/// 0 means "no limit of our own": the driver's refusal is the limit.
static MAX_HARDWARE_SESSIONS: AtomicUsize = AtomicUsize::new(0);

/// Caps how many hardware encoder sessions this process opens at once; `None` leaves the
/// limit to the driver. Sessions past the cap use the software encoder.
pub fn set_max_hardware_sessions(limit: Option<usize>) {
    MAX_HARDWARE_SESSIONS.store(limit.map_or(0, |limit| limit.max(1)), Ordering::SeqCst);
}

/// The cap set with `set_max_hardware_sessions`, else `UBERDISPLAY_MAX_HW_ENCODERS`, else none.
pub fn max_hardware_sessions() -> usize {
    match MAX_HARDWARE_SESSIONS.load(Ordering::SeqCst) {
        0 => std::env::var("UBERDISPLAY_MAX_HW_ENCODERS")
            .ok()
            .and_then(|value| value.trim().parse::<usize>().ok())
            .filter(|&limit| limit > 0)
            .unwrap_or(usize::MAX),
        limit => limit,
    }
}

/// An encoder MFT installed on this machine.
#[derive(Debug, Clone)]
pub struct EncoderDescription {
    pub name: String,
    pub hardware: bool,
    /// Hardware vendor id attribute (`VEN_8086`, ...); empty for software encoders.
    pub vendor: String,
    /// LUID of the adapter a hardware encoder runs on, when the system says
    /// (`MFT_ENUM_ADAPTER_LUID`).
    pub adapter_luid: Option<u64>,
}

/// `UBERDISPLAY_ENCODER_NAME=<text>` limits the choice to encoders whose name contains it.
fn encoder_name_filter() -> Option<String> {
    std::env::var("UBERDISPLAY_ENCODER_NAME")
        .ok()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
}

#[cfg(windows)]
pub use imp::{clear_probe_cache, codec_available, list_encoders, live_counts, probe_encoders, MfEncoder};

#[cfg(not(windows))]
pub fn probe_encoders(_codec: CodecId, _width: u32, _height: u32, _fps: u32, _bitrate_kbps: u32) -> Vec<ProbeRow> {
    Vec::new()
}

#[cfg(not(windows))]
pub fn list_encoders(_codec: CodecId) -> Vec<EncoderDescription> {
    Vec::new()
}

#[cfg(not(windows))]
pub fn live_counts() -> EncoderCounts {
    EncoderCounts::default()
}

#[cfg(not(windows))]
pub fn clear_probe_cache() {}

#[cfg(not(windows))]
pub struct MfEncoder {
    config: EncoderConfig,
    report: EncoderReport,
}

#[cfg(not(windows))]
impl MfEncoder {
    pub fn new(_config: EncoderConfig) -> Result<Self, String> {
        Err("Media Foundation encoding is only available on Windows".to_string())
    }

    pub fn encode(
        &mut self,
        _nv12: &[u8],
        _timestamp_100ns: u64,
        _force_keyframe: bool,
    ) -> Result<Vec<EncodedFrame>, String> {
        Err("Media Foundation encoding is only available on Windows".to_string())
    }

    pub fn encode_input(
        &mut self,
        _input: EncoderInput<'_>,
        _timestamp_100ns: u64,
        _force_keyframe: bool,
    ) -> Result<Vec<EncodedFrame>, String> {
        Err("Media Foundation encoding is only available on Windows".to_string())
    }

    pub fn name(&self) -> &str {
        "unavailable"
    }

    pub fn selection_note(&self) -> &str {
        ""
    }

    pub fn report(&self) -> &EncoderReport {
        &self.report
    }

    pub fn config(&self) -> &EncoderConfig {
        &self.config
    }

    pub fn is_hardware(&self) -> bool {
        false
    }

    pub fn accepts_textures(&self) -> bool {
        false
    }

    pub fn set_output_wait(&mut self, _wait: std::time::Duration) {}

    pub fn set_bitrate(&mut self, _kbps: u32) -> bool {
        false
    }

    pub fn recycle(&mut self, _data: Vec<u8>) {}

    pub fn backend(&self) -> EncoderBackend {
        EncoderBackend::Software
    }
}

#[cfg(not(windows))]
pub fn codec_available(_codec: CodecId) -> bool {
    false
}

#[cfg(windows)]
mod imp {
    use std::collections::HashMap;
    use std::mem::ManuallyDrop;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use windows::core::{Interface, GUID, PWSTR, VARIANT};
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
    use windows::Win32::Media::MediaFoundation::{
        eAVEncCommonRateControlMode_CBR, eAVEncCommonRateControlMode_LowDelayVBR,
        eAVEncCommonRateControlMode_PeakConstrainedVBR, eAVEncCommonRateControlMode_UnconstrainedVBR,
        eAVEncH264VProfile_High, eAVEncH265VProfile_Main_420_8, ICodecAPI, IMF2DBuffer,
        IMFActivate, IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaEventGenerator, IMFMediaType,
        IMFSample, IMFShutdown, IMFTransform, CODECAPI_AVEncCommonMeanBitRate,
        CODECAPI_AVEncCommonBufferSize, CODECAPI_AVEncCommonMaxBitRate,
        CODECAPI_AVEncCommonQualityVsSpeed, CODECAPI_AVEncCommonRateControlMode,
        CODECAPI_AVEncVideoGradualIntraRefresh,
        CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize,
        CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVEncVideoMaxNumRefFrame,
        CODECAPI_AVLowLatencyMode, METransformHaveOutput, METransformNeedInput,
        MFCreateDXGIDeviceManager, MFCreateDXGISurfaceBuffer, MFCreateMediaType,
        MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Video, MFNominalRange_16_235,
        MFShutdown, MFStartup, MFTEnumEx, MFVideoFormat_AV1, MFVideoFormat_H264, MFVideoFormat_HEVC,
        MFVideoFormat_NV12, MFVideoInterlace_Progressive, MFVideoPrimaries_BT709,
        MFVideoTransFunc_709, MFVideoTransferMatrix_BT709, MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS,
        MFSTARTUP_FULL, MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG, MFT_ENUM_FLAG_ASYNCMFT,
        MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_LOCALMFT, MFT_ENUM_FLAG_SORTANDFILTER,
        MFT_ENUM_FLAG_SYNCMFT, MFT_ENUM_ADAPTER_LUID, MFT_ENUM_HARDWARE_VENDOR_ID_Attribute,
        MFT_FRIENDLY_NAME_Attribute, MFT_MESSAGE_COMMAND_FLUSH,
        MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_OF_STREAM,
        MFT_MESSAGE_NOTIFY_END_STREAMING, MFT_MESSAGE_NOTIFY_START_OF_STREAM,
        MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER,
        MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
        MFT_REGISTER_TYPE_INFO, MF_E_NOTACCEPTING, MF_E_TRANSFORM_NEED_MORE_INPUT,
        MF_E_TRANSFORM_STREAM_CHANGE, MF_LOW_LATENCY, MF_MT_ALL_SAMPLES_INDEPENDENT,
        MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
        MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE,
        MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
        MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES,
        MF_MT_YUV_MATRIX, MF_SA_D3D11_AWARE, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK,
        MF_VERSION,
    };
    use windows::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
    };

    use super::{
        encoder_name_filter, max_hardware_sessions, nv12_len, sustainable_rate, EncodedFrame,
        EncoderConfig, EncoderCounts, EncoderDescription, EncoderInput, EncoderPreference,
        EncoderReport, PROBE_BUDGET_SHARE,
    };
    use crate::bitstream;
    use crate::capture::TestPattern;
    use crate::codec::CodecId;
    use crate::encoder::EncoderBackend;
    use crate::gpu::{GpuDevice, GpuScaler, Shared};
    use crate::timing::TimerResolution;

    /// How long one frame may take to leave an asynchronous encoder before it counts as late.
    const ASYNC_OUTPUT_WAIT: Duration = Duration::from_millis(100);
    /// How long an asynchronous encoder may refuse input before the frame is given up on.
    const ASYNC_INPUT_WAIT: Duration = Duration::from_millis(500);
    /// How long an encoder's event thread gets to end after the encoder was shut down.
    const PUMP_JOIN_WAIT: Duration = Duration::from_millis(1500);

    static LIVE_ENCODERS: AtomicUsize = AtomicUsize::new(0);
    static LIVE_HARDWARE: AtomicUsize = AtomicUsize::new(0);
    static LIVE_EVENT_THREADS: AtomicUsize = AtomicUsize::new(0);

    /// Encoders, hardware sessions and encoder event threads alive right now.
    pub fn live_counts() -> EncoderCounts {
        EncoderCounts {
            encoders: LIVE_ENCODERS.load(Ordering::SeqCst),
            hardware_sessions: LIVE_HARDWARE.load(Ordering::SeqCst),
            event_threads: LIVE_EVENT_THREADS.load(Ordering::SeqCst),
        }
    }

    fn hr(context: &str, err: windows::core::Error) -> String {
        format!("{context} failed: 0x{:08x}", err.code().0 as u32)
    }

    /// Keeps COM and Media Foundation alive for as long as the encoder exists.
    struct MfRuntime {
        com_initialized: bool,
    }

    impl MfRuntime {
        fn start() -> Result<Self, String> {
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            // A thread that is already in another apartment can still use Media Foundation.
            let com_initialized = com.is_ok();
            if com.is_err() && com != RPC_E_CHANGED_MODE {
                return Err(format!("COM init failed: 0x{:08x}", com.0 as u32));
            }
            if let Err(err) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) } {
                if com_initialized {
                    unsafe { CoUninitialize() };
                }
                return Err(hr("Media Foundation startup", err));
            }
            Ok(Self { com_initialized })
        }
    }

    impl Drop for MfRuntime {
        fn drop(&mut self) {
            unsafe {
                let _ = MFShutdown();
                if self.com_initialized {
                    CoUninitialize();
                }
            }
        }
    }

    struct Candidate {
        activate: IMFActivate,
        name: String,
        vendor: String,
        hardware: bool,
        /// `MFT_ENUM_ADAPTER_LUID` of a hardware encoder, when the system gives it.
        luid: Option<u64>,
    }

    impl Candidate {
        /// The MFT belongs to the adapter `gpu` runs on, so it can take that device's
        /// textures. Matched by LUID; by PCI vendor only when the system gives no LUID.
        fn is_on(&self, gpu: &GpuDevice) -> bool {
            match self.luid {
                Some(luid) => luid == gpu.luid,
                None => self.vendor.to_ascii_uppercase().contains(&format!("{:04X}", gpu.vendor_id)),
            }
        }

        fn on_adapter(&self, luid: u64) -> bool {
            self.luid == Some(luid)
        }
    }

    fn subtype_for(codec: CodecId) -> Result<GUID, String> {
        match codec {
            CodecId::H264 => Ok(MFVideoFormat_H264),
            CodecId::H265 => Ok(MFVideoFormat_HEVC),
            CodecId::Av1 => Ok(MFVideoFormat_AV1),
            _ => Err("Media Foundation encoder supports H.264, H.265 and AV1 only".to_string()),
        }
    }

    fn activate_string(activate: &IMFActivate, key: &GUID) -> String {
        let mut value = PWSTR::null();
        let mut len = 0u32;
        unsafe {
            if activate.GetAllocatedString(key, &mut value, &mut len).is_err() || value.is_null()
            {
                return String::new();
            }
            let text = value.to_string().unwrap_or_default();
            CoTaskMemFree(Some(value.0 as *const _));
            text
        }
    }

    fn enumerate(codec: CodecId, hardware: bool) -> Result<Vec<Candidate>, String> {
        let output_type = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: subtype_for(codec)?,
        };
        let flags: MFT_ENUM_FLAG = if hardware {
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER
        } else {
            MFT_ENUM_FLAG_SYNCMFT
                | MFT_ENUM_FLAG_ASYNCMFT
                | MFT_ENUM_FLAG_LOCALMFT
                | MFT_ENUM_FLAG_SORTANDFILTER
        };
        let mut activates: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        unsafe {
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                flags,
                None,
                Some(&output_type),
                &mut activates,
                &mut count,
            )
        }
        .map_err(|err| hr("MFTEnumEx", err))?;

        let mut candidates = Vec::new();
        if !activates.is_null() {
            unsafe {
                let slice = std::slice::from_raw_parts_mut(activates, count as usize);
                for item in slice.iter_mut() {
                    if let Some(activate) = item.take() {
                        let name = activate_string(&activate, &MFT_FRIENDLY_NAME_Attribute);
                        let vendor =
                            activate_string(&activate, &MFT_ENUM_HARDWARE_VENDOR_ID_Attribute);
                        let luid = if hardware {
                            activate.GetUINT64(&MFT_ENUM_ADAPTER_LUID).ok()
                        } else {
                            None
                        };
                        candidates.push(Candidate {
                            activate,
                            name,
                            vendor,
                            hardware,
                            luid,
                        });
                    }
                }
                CoTaskMemFree(Some(activates as *const _));
            }
        }
        Ok(candidates)
    }

    /// True when this machine has any Media Foundation encoder for the codec.
    pub fn codec_available(codec: CodecId) -> bool {
        if subtype_for(codec).is_err() {
            return false;
        }
        let Ok(_runtime) = MfRuntime::start() else {
            return false;
        };
        [true, false].into_iter().any(|hardware| {
            enumerate(codec, hardware)
                .map(|list| !list.is_empty())
                .unwrap_or(false)
        })
    }

    /// Every encoder MFT for the codec, in the order `Auto` tries them.
    pub fn list_encoders(codec: CodecId) -> Vec<EncoderDescription> {
        let Ok(_runtime) = MfRuntime::start() else {
            return Vec::new();
        };
        let mut encoders = Vec::new();
        for hardware in [true, false] {
            for candidate in enumerate(codec, hardware).unwrap_or_default() {
                encoders.push(EncoderDescription {
                    name: candidate.name.clone(),
                    hardware,
                    vendor: candidate.vendor.clone(),
                    adapter_luid: candidate.luid,
                });
            }
        }
        encoders
    }

    fn pack_pair(high: u32, low: u32) -> u64 {
        ((high as u64) << 32) | low as u64
    }

    /// Says what the pictures are: BT.709 primaries, transfer and matrix, limited range. On
    /// the output type this is what an encoder writes into the stream's VUI.
    fn set_colour_attributes(media_type: &IMFMediaType) {
        unsafe {
            let _ = media_type.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
            let _ = media_type
                .SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
            let _ = media_type.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
            let _ = media_type.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
        }
    }

    fn output_media_type(config: &EncoderConfig, colour: bool) -> Result<IMFMediaType, String> {
        let media_type =
            unsafe { MFCreateMediaType() }.map_err(|err| hr("MFCreateMediaType", err))?;
        let profile = match config.codec {
            CodecId::H265 => eAVEncH265VProfile_Main_420_8.0 as u32,
            _ => eAVEncH264VProfile_High.0 as u32,
        };
        let subtype = subtype_for(config.codec)?;
        unsafe {
            media_type
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .and_then(|_| media_type.SetGUID(&MF_MT_SUBTYPE, &subtype))
                .and_then(|_| {
                    media_type
                        .SetUINT64(&MF_MT_FRAME_SIZE, pack_pair(config.width, config.height))
                })
                .and_then(|_| media_type.SetUINT64(&MF_MT_FRAME_RATE, pack_pair(config.fps, 1)))
                .and_then(|_| media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_pair(1, 1)))
                .and_then(|_| {
                    media_type
                        .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                })
                .and_then(|_| {
                    media_type
                        .SetUINT32(&MF_MT_AVG_BITRATE, config.bitrate_kbps.saturating_mul(1000))
                })
                .and_then(|_| media_type.SetUINT32(&MF_MT_MPEG2_PROFILE, profile))
                .map_err(|err| hr("building the output type", err))?;
        }
        if colour {
            set_colour_attributes(&media_type);
        }
        Ok(media_type)
    }

    fn input_media_type(config: &EncoderConfig) -> Result<IMFMediaType, String> {
        let media_type =
            unsafe { MFCreateMediaType() }.map_err(|err| hr("MFCreateMediaType", err))?;
        unsafe {
            media_type
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .and_then(|_| media_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12))
                .and_then(|_| {
                    media_type
                        .SetUINT64(&MF_MT_FRAME_SIZE, pack_pair(config.width, config.height))
                })
                .and_then(|_| media_type.SetUINT64(&MF_MT_FRAME_RATE, pack_pair(config.fps, 1)))
                .and_then(|_| media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_pair(1, 1)))
                .and_then(|_| {
                    media_type
                        .SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)
                })
                .and_then(|_| media_type.SetUINT32(&MF_MT_DEFAULT_STRIDE, config.width))
                .and_then(|_| media_type.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1))
                .map_err(|err| hr("building the input type", err))?;
        }
        // Both capture paths convert with the BT.709 limited-range matrix; say so. Encoders
        // that do not understand these attributes ignore them.
        set_colour_attributes(&media_type);
        Ok(media_type)
    }

    /// What an asynchronous encoder announced.
    enum EncoderEvent {
        NeedInput,
        HaveOutput,
        Failed(String),
    }

    /// Reads an asynchronous MFT's events on a thread of its own, so the encoding thread
    /// sleeps until one arrives instead of polling on a timer.
    struct EventPump {
        events: Receiver<EncoderEvent>,
        thread: Option<JoinHandle<()>>,
    }

    impl EventPump {
        fn start(generator: IMFMediaEventGenerator) -> Result<Self, String> {
            let (tx, events) = mpsc::channel();
            // Media Foundation objects live in the multithreaded apartment.
            let generator = Shared(generator);
            LIVE_EVENT_THREADS.fetch_add(1, Ordering::SeqCst);
            let thread = std::thread::Builder::new()
                .name("uberdisplay-encoder-events".to_string())
                .spawn(move || {
                    let generator = generator;
                    let generator = &generator.0;
                    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                    crate::timing::raise_thread_priority();
                    loop {
                        // Blocks until the encoder has something to say; shutting the encoder
                        // down ends the wait with an error.
                        let event = match unsafe {
                            generator.GetEvent(MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS(0))
                        } {
                            Ok(event) => event,
                            Err(err) => {
                                let _ = tx
                                    .send(EncoderEvent::Failed(hr("reading encoder events", err)));
                                break;
                            }
                        };
                        let kind = unsafe { event.GetType() }.unwrap_or(0);
                        let message = if kind == METransformNeedInput.0 as u32 {
                            EncoderEvent::NeedInput
                        } else if kind == METransformHaveOutput.0 as u32 {
                            EncoderEvent::HaveOutput
                        } else {
                            continue;
                        };
                        if tx.send(message).is_err() {
                            break;
                        }
                    }
                    if com.is_ok() {
                        unsafe { CoUninitialize() };
                    }
                    LIVE_EVENT_THREADS.fetch_sub(1, Ordering::SeqCst);
                })
                .map_err(|err| {
                    LIVE_EVENT_THREADS.fetch_sub(1, Ordering::SeqCst);
                    format!("could not start the encoder event thread: {err}")
                })?;
            Ok(Self { events, thread: Some(thread) })
        }

        /// Waits for the thread to end after the encoder was shut down.
        fn finish(&mut self) {
            let Some(thread) = self.thread.take() else { return };
            let deadline = Instant::now() + PUMP_JOIN_WAIT;
            while !thread.is_finished() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            if thread.is_finished() {
                let _ = thread.join();
            }
            // An encoder that keeps its event queue blocked after shutdown keeps the thread;
            // `live_counts` shows it.
        }
    }

    /// One configured, streaming encoder MFT.
    struct Transform {
        transform: IMFTransform,
        codec_api: Option<ICodecAPI>,
        /// Present for asynchronous (hardware) MFTs.
        pump: Option<EventPump>,
        /// Keeps the Direct3D device the encoder reads textures from.
        _device_manager: Option<IMFDXGIDeviceManager>,
        /// The activation object the encoder came from. It keeps a reference to the encoder
        /// until it is shut down.
        activate: IMFActivate,
        texture_input: bool,
        tuning: TuningOutcome,
        input_id: u32,
        output_id: u32,
        /// Input requests an asynchronous MFT has announced and we have not used yet.
        pending_input_requests: u32,
        /// Outputs announced and not collected yet.
        pending_outputs: u32,
        force_keyframe_supported: bool,
        name: String,
        vendor: String,
        hardware: bool,
        /// `(declared, real)` frame rate when the encoder was opened for a lower rate than
        /// the stream's; `(1, 1)` otherwise.
        rate_scale: (u32, u32),
        /// How long `submit` waits for the output of the frame it was given before it
        /// returns without it (the output then comes with a later call).
        output_wait: Duration,
        /// Frames an asynchronous encoder was given and has not handed back.
        in_flight: usize,
    }

    /// The bitrate to give an encoder that believes the stream runs at `declared` fps so
    /// that it produces `kbps` at `real` fps.
    fn scale_bitrate(kbps: u32, declared: u32, real: u32) -> u32 {
        ((kbps as u64 * declared.max(1) as u64 / real.max(1) as u64).max(100)) as u32
    }

    fn set_codec_value(api: &ICodecAPI, key: &GUID, value: VARIANT) -> bool {
        unsafe { api.SetValue(key, &value) }.is_ok()
    }

    fn codec_value_supported(api: &ICodecAPI, key: &GUID) -> bool {
        unsafe { api.IsSupported(key) }.is_ok()
    }

    /// What `configure_codec_api` could set.
    #[derive(Debug, Clone, Default)]
    pub(super) struct TuningOutcome {
        pub note: String,
        pub intra_refresh_unsupported: bool,
    }

    fn configure_codec_api(api: &ICodecAPI, config: &EncoderConfig) -> TuningOutcome {
        let tuning = config.tuning;
        let mut notes: Vec<String> = Vec::new();
        let bits = config.bitrate_kbps.saturating_mul(1000);
        // Rate control: low-delay VBR where the encoder has it and nothing else was asked,
        // else CBR; peak-constrained VBR on request.
        let mode = match tuning.rate_control {
            RateControl::Auto => {
                if set_codec_value(
                    api,
                    &CODECAPI_AVEncCommonRateControlMode,
                    VARIANT::from(eAVEncCommonRateControlMode_LowDelayVBR.0 as u32),
                ) {
                    "low-delay VBR"
                } else if set_codec_value(
                    api,
                    &CODECAPI_AVEncCommonRateControlMode,
                    VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32),
                ) {
                    "CBR"
                } else {
                    "encoder default"
                }
            }
            RateControl::Cbr => {
                if set_codec_value(
                    api,
                    &CODECAPI_AVEncCommonRateControlMode,
                    VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32),
                ) {
                    "CBR"
                } else {
                    "encoder default (CBR refused)"
                }
            }
            RateControl::Vbr => {
                if set_codec_value(
                    api,
                    &CODECAPI_AVEncCommonRateControlMode,
                    VARIANT::from(eAVEncCommonRateControlMode_PeakConstrainedVBR.0 as u32),
                ) {
                    "peak-constrained VBR"
                } else if set_codec_value(
                    api,
                    &CODECAPI_AVEncCommonRateControlMode,
                    VARIANT::from(eAVEncCommonRateControlMode_UnconstrainedVBR.0 as u32),
                ) {
                    "VBR"
                } else {
                    "encoder default (VBR refused)"
                }
            }
        };
        notes.push(mode.to_string());
        set_codec_value(api, &CODECAPI_AVEncCommonMeanBitRate, VARIANT::from(bits));
        if tuning.rate_control == RateControl::Vbr {
            let max = tuning
                .max_bitrate_kbps
                .map(|kbps| kbps.max(config.bitrate_kbps))
                .unwrap_or(config.bitrate_kbps.saturating_mul(2))
                .saturating_mul(1000);
            set_codec_value(api, &CODECAPI_AVEncCommonMaxBitRate, VARIANT::from(max));
        }
        // One frame in, one frame out: no lookahead, no reordering, one reference picture.
        // B-frames stay off whatever the latency setting: a display stream has no use for
        // reordering.
        set_codec_value(api, &CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(0u32));
        if tuning.low_latency {
            if !set_codec_value(api, &CODECAPI_AVLowLatencyMode, VARIANT::from(true)) {
                notes.push("no low-latency mode".to_string());
            }
            set_codec_value(api, &CODECAPI_AVEncVideoMaxNumRefFrame, VARIANT::from(1u32));
            // A video buffer of about one frame: no frame may take much more than its share,
            // so none waits in the encoder or the link for the ones before it.
            let per_frame = (bits as u64 / config.fps.max(1) as u64).max(8_000) as u32;
            if set_codec_value(api, &CODECAPI_AVEncCommonBufferSize, VARIANT::from(per_frame)) {
                notes.push("1-frame buffer".to_string());
            }
        } else {
            set_codec_value(api, &CODECAPI_AVLowLatencyMode, VARIANT::from(false));
            notes.push("low latency off".to_string());
        }
        set_codec_value(api, &CODECAPI_AVEncMPVGOPSize, VARIANT::from(config.gop_frames.max(1)));
        let mut intra_refresh_unsupported = false;
        if tuning.intra_refresh {
            // Gradual intra refresh over about half a second.
            let frames = (config.fps / 2).clamp(8, 120);
            if codec_value_supported(api, &CODECAPI_AVEncVideoGradualIntraRefresh)
                && set_codec_value(api, &CODECAPI_AVEncVideoGradualIntraRefresh, VARIANT::from(frames))
            {
                notes.push(format!("intra refresh over {frames} frames"));
            } else {
                intra_refresh_unsupported = true;
                notes.push("intra refresh not supported by this encoder".to_string());
            }
        }
        // 0 is fastest, 100 is best quality. A display stream above 1080p60 needs the speed.
        let pixel_rate = config.width as u64 * config.height as u64 * config.fps as u64;
        let quality_vs_speed: u32 = if pixel_rate > 1920 * 1080 * 60 { 0 } else { 33 };
        set_codec_value(api, &CODECAPI_AVEncCommonQualityVsSpeed, VARIANT::from(quality_vs_speed));
        TuningOutcome { note: notes.join(", "), intra_refresh_unsupported }
    }

    impl Transform {
        /// Opens the encoder for `config`. Encoders refuse frame rates above what their
        /// codec level allows at the picture size (and none here takes 480); such a stream
        /// is declared at the highest rate the encoder accepts, with the bitrate scaled so
        /// that the bits per second come out as asked at the real rate.
        fn open(
            candidate: &Candidate,
            config: &EncoderConfig,
            gpu: Option<&Arc<GpuDevice>>,
        ) -> Result<Self, String> {
            let first = match Self::open_declared(candidate, config, gpu) {
                Ok(transform) => return Ok(transform),
                Err(err) => err,
            };
            if !first.contains("SetOutputType") && !first.contains("SetInputType") {
                return Err(first);
            }
            for declared in [240u32, 165, 120, 60] {
                if declared >= config.fps {
                    continue;
                }
                let _ = unsafe { candidate.activate.ShutdownObject() };
                let scaled = EncoderConfig {
                    fps: declared,
                    bitrate_kbps: scale_bitrate(config.bitrate_kbps, declared, config.fps),
                    ..config.clone()
                };
                if let Ok(mut transform) = Self::open_declared(candidate, &scaled, gpu) {
                    transform.rate_scale = (declared, config.fps);
                    return Ok(transform);
                }
            }
            Err(first)
        }

        fn open_declared(            candidate: &Candidate,
            config: &EncoderConfig,
            gpu: Option<&Arc<GpuDevice>>,
        ) -> Result<Self, String> {
            let transform: IMFTransform = unsafe { candidate.activate.ActivateObject() }
                .map_err(|err| hr("activating the encoder", err))?;

            let mut is_async = false;
            let mut device_manager = None;
            if let Ok(attributes) = unsafe { transform.GetAttributes() } {
                unsafe {
                    is_async = attributes.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0;
                    if is_async {
                        attributes
                            .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                            .map_err(|err| hr("unlocking the asynchronous encoder", err))?;
                    }
                    let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
                    // An encoder on the capture's adapter reads the stream's textures directly.
                    let d3d_aware = attributes.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) != 0;
                    let usable =
                        gpu.filter(|gpu| d3d_aware && candidate.hardware && candidate.is_on(gpu));
                    if let Some(gpu) = usable {
                        let mut token = 0u32;
                        let mut manager: Option<IMFDXGIDeviceManager> = None;
                        if MFCreateDXGIDeviceManager(&mut token, &mut manager).is_ok() {
                            if let Some(manager) = manager {
                                let accepted = manager.ResetDevice(&gpu.device, token).is_ok()
                                    && transform
                                        .ProcessMessage(
                                            MFT_MESSAGE_SET_D3D_MANAGER,
                                            manager.as_raw() as usize,
                                        )
                                        .is_ok();
                                if accepted {
                                    device_manager = Some(manager);
                                }
                            }
                        }
                    }
                }
            }

            let mut input_ids = [0u32; 1];
            let mut output_ids = [0u32; 1];
            // E_NOTIMPL means the stream ids are the conventional 0 and 0.
            if unsafe { transform.GetStreamIDs(&mut input_ids, &mut output_ids) }.is_err() {
                input_ids[0] = 0;
                output_ids[0] = 0;
            }
            let (input_id, output_id) = (input_ids[0], output_ids[0]);

            let codec_api = transform.cast::<ICodecAPI>().ok();
            let tuning = match codec_api.as_ref() {
                Some(api) => configure_codec_api(api, config),
                None => TuningOutcome {
                    note: "encoder has no codec settings".to_string(),
                    intra_refresh_unsupported: config.tuning.intra_refresh,
                },
            };

            // Encoders want the compressed (output) type first. One that rejects the colour
            // description gets the type without it.
            let with_colour = output_media_type(config, true)?;
            if unsafe { transform.SetOutputType(output_id, &with_colour, 0) }.is_err() {
                let plain = output_media_type(config, false)?;
                unsafe { transform.SetOutputType(output_id, &plain, 0) }
                    .map_err(|err| hr("SetOutputType", err))?;
            }
            let input_type = input_media_type(config)?;
            unsafe { transform.SetInputType(input_id, &input_type, 0) }
                .map_err(|err| hr("SetInputType (NV12)", err))?;

            let force_keyframe_supported = codec_api
                .as_ref()
                .map(|api| unsafe { api.IsSupported(&CODECAPI_AVEncVideoForceKeyFrame) }.is_ok())
                .unwrap_or(false);

            let generator = if is_async {
                Some(
                    transform
                        .cast::<IMFMediaEventGenerator>()
                        .map_err(|err| hr("getting the encoder event queue", err))?,
                )
            } else {
                None
            };

            let mut opened = Self {
                transform,
                codec_api,
                pump: None,
                texture_input: device_manager.is_some(),
                tuning,
                _device_manager: device_manager,
                activate: candidate.activate.clone(),
                input_id,
                output_id,
                pending_input_requests: 0,
                pending_outputs: 0,
                force_keyframe_supported,
                name: candidate.name.clone(),
                vendor: candidate.vendor.clone(),
                hardware: candidate.hardware,
                rate_scale: (1, 1),
                output_wait: ASYNC_OUTPUT_WAIT,
                in_flight: 0,
            };
            if opened.hardware {
                LIVE_HARDWARE.fetch_add(1, Ordering::SeqCst);
            }
            // From here on dropping `opened` shuts the encoder down and ends its event thread.
            unsafe {
                let _ = opened.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
                opened
                    .transform
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                    .map_err(|err| hr("starting the encoder", err))?;
                let _ = opened
                    .transform
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
            }
            if let Some(generator) = generator {
                opened.pump = Some(EventPump::start(generator)?);
            }
            Ok(opened)
        }

        /// The SPS/PPS (and VPS) the encoder advertises on its output type, if any.
        fn sequence_header(&self) -> Vec<u8> {
            unsafe {
                let Ok(media_type) = self.transform.GetOutputCurrentType(self.output_id) else {
                    return Vec::new();
                };
                let Ok(size) = media_type.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER) else {
                    return Vec::new();
                };
                let mut blob = vec![0u8; size as usize];
                if media_type
                    .GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut blob, None)
                    .is_err()
                {
                    return Vec::new();
                }
                blob
            }
        }

        fn request_keyframe(&self) -> bool {
            let Some(api) = self.codec_api.as_ref() else {
                return false;
            };
            self.force_keyframe_supported
                && set_codec_value(api, &CODECAPI_AVEncVideoForceKeyFrame, VARIANT::from(1u32))
        }

        /// Changes the target bitrate of the running encoder. False when it cannot.
        fn set_bitrate(&self, kbps: u32) -> bool {
            let kbps = scale_bitrate(kbps, self.rate_scale.0, self.rate_scale.1);
            self.codec_api.as_ref().is_some_and(|api| {
                set_codec_value(
                    api,
                    &CODECAPI_AVEncCommonMeanBitRate,
                    VARIANT::from(kbps.saturating_mul(1000)),
                )
            })
        }

        /// Pulls one finished sample out of the MFT into `data`. `Ok(None)` means it wants
        /// more input.
        fn process_output(&self, data: &mut Vec<u8>) -> Result<Option<i64>, String> {
            loop {
                let info = unsafe { self.transform.GetOutputStreamInfo(self.output_id) }
                    .map_err(|err| hr("GetOutputStreamInfo", err))?;
                let provides = info.dwFlags
                    & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32
                        | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0 as u32)
                    != 0;
                let sample = if provides {
                    None
                } else {
                    let sample =
                        unsafe { MFCreateSample() }.map_err(|err| hr("MFCreateSample", err))?;
                    let buffer = unsafe { MFCreateMemoryBuffer(info.cbSize.max(64 * 1024)) }
                        .map_err(|err| hr("MFCreateMemoryBuffer", err))?;
                    unsafe { sample.AddBuffer(&buffer) }.map_err(|err| hr("AddBuffer", err))?;
                    Some(sample)
                };

                let mut output = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: self.output_id,
                    pSample: ManuallyDrop::new(sample),
                    dwStatus: 0,
                    pEvents: ManuallyDrop::new(None),
                }];
                let mut status = 0u32;
                let result = unsafe { self.transform.ProcessOutput(0, &mut output, &mut status) };
                // Take ownership back so both references are released on every path.
                let sample: Option<IMFSample> =
                    unsafe { ManuallyDrop::take(&mut output[0].pSample) };
                unsafe { ManuallyDrop::drop(&mut output[0].pEvents) };

                match result {
                    Ok(()) => {
                        let Some(sample) = sample else {
                            return Ok(None);
                        };
                        return read_sample(&sample, data).map(Some);
                    }
                    Err(err) if err.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                    Err(err) if err.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        // The encoder refined its output type; accept it and try again.
                        let media_type =
                            unsafe { self.transform.GetOutputAvailableType(self.output_id, 0) }
                                .map_err(|err| hr("GetOutputAvailableType", err))?;
                        unsafe { self.transform.SetOutputType(self.output_id, &media_type, 0) }
                            .map_err(|err| hr("SetOutputType after stream change", err))?;
                        if self.pump.is_some() {
                            // An asynchronous MFT announces its output again once it is ready.
                            return Ok(None);
                        }
                    }
                    Err(err) => return Err(hr("ProcessOutput", err)),
                }
            }
        }

        fn note_event(&mut self, event: EncoderEvent) -> Result<(), String> {
            match event {
                EncoderEvent::NeedInput => self.pending_input_requests += 1,
                EncoderEvent::HaveOutput => self.pending_outputs += 1,
                EncoderEvent::Failed(err) => return Err(err),
            }
            Ok(())
        }

        /// Takes the events that are already queued and, given a deadline, waits for one
        /// more when none was.
        fn take_events(&mut self, wait_until: Option<Instant>) -> Result<(), String> {
            let closed = || "the encoder's event queue closed".to_string();
            let mut taken = false;
            loop {
                let Some(pump) = self.pump.as_ref() else { return Ok(()) };
                match pump.events.try_recv() {
                    Ok(event) => {
                        taken = true;
                        self.note_event(event)?
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => return Err(closed()),
                }
            }
            let (Some(deadline), false) = (wait_until, taken) else { return Ok(()) };
            let Some(pump) = self.pump.as_ref() else { return Ok(()) };
            let wait = deadline.saturating_duration_since(Instant::now());
            match pump.events.recv_timeout(wait) {
                Ok(event) => self.note_event(event),
                Err(RecvTimeoutError::Timeout) => Ok(()),
                Err(RecvTimeoutError::Disconnected) => Err(closed()),
            }
        }

        /// Collects every output the encoder has announced.
        fn collect_outputs(
            &mut self,
            spare: &mut Vec<Vec<u8>>,
            outputs: &mut Vec<(Vec<u8>, i64)>,
        ) -> Result<(), String> {
            while self.pending_outputs > 0 {
                self.pending_outputs -= 1;
                let mut data = spare.pop().unwrap_or_default();
                match self.process_output(&mut data)? {
                    Some(time) => {
                        outputs.push((data, time));
                        self.in_flight = self.in_flight.saturating_sub(1);
                    }
                    None => spare.push(data),
                }
            }
            Ok(())
        }

        fn submit(
            &mut self,
            sample: &IMFSample,
            spare: &mut Vec<Vec<u8>>,
        ) -> Result<Vec<(Vec<u8>, i64)>, String> {
            let mut outputs = Vec::with_capacity(1);
            if self.pump.is_none() {
                unsafe { self.transform.ProcessInput(self.input_id, sample, 0) }
                    .map_err(|err| hr("ProcessInput", err))?;
                loop {
                    let mut data = spare.pop().unwrap_or_default();
                    match self.process_output(&mut data)? {
                        Some(time) => outputs.push((data, time)),
                        None => {
                            spare.push(data);
                            break;
                        }
                    }
                }
                return Ok(outputs);
            }

            // Asynchronous MFT: input only when asked for, output only when announced.
            let deadline = Instant::now() + ASYNC_INPUT_WAIT;
            self.take_events(None)?;
            while self.pending_input_requests == 0 {
                self.collect_outputs(spare, &mut outputs)?;
                if Instant::now() >= deadline {
                    return Err("encoder did not ask for input in time".to_string());
                }
                self.take_events(Some(deadline))?;
            }
            self.pending_input_requests -= 1;
            match unsafe { self.transform.ProcessInput(self.input_id, sample, 0) } {
                Ok(()) => {}
                Err(err) if err.code() == MF_E_NOTACCEPTING => {
                    return Err("encoder refused the frame it asked for".to_string());
                }
                Err(err) => return Err(hr("ProcessInput", err)),
            }
            self.in_flight += 1;

            // Wait for everything the encoder holds, this frame included, but no longer
            // than the stream allows: a frame that is not ready by then comes out with a
            // later call, and that call waits for the frame it brought as well, so the
            // stream catches up instead of staying a frame behind.
            let deadline = Instant::now() + self.output_wait;
            loop {
                self.collect_outputs(spare, &mut outputs)?;
                if self.in_flight == 0 || Instant::now() >= deadline {
                    return Ok(outputs);
                }
                self.take_events(Some(deadline))?;
            }
        }
    }

    impl Drop for Transform {
        fn drop(&mut self) {
            unsafe {
                let _ = self
                    .transform
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, self.input_id as usize);
                let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
                let _ = self
                    .transform
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
                // Releases the hardware session now rather than when the last reference
                // goes, and wakes the event thread out of its wait.
                if let Ok(shutdown) = self.transform.cast::<IMFShutdown>() {
                    let _ = shutdown.Shutdown();
                }
            }
            if let Some(pump) = self.pump.as_mut() {
                pump.finish();
            }
            unsafe {
                // The activation object holds the encoder (and what it opened in the
                // driver) until it is told to let go.
                let _ = self.activate.ShutdownObject();
            }
            if self.hardware {
                LIVE_HARDWARE.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }

    /// Copies the sample's bytes into `data` (replacing its contents) and returns its time.
    fn read_sample(sample: &IMFSample, data: &mut Vec<u8>) -> Result<i64, String> {
        let timestamp = unsafe { sample.GetSampleTime() }.unwrap_or(0);
        let buffer = unsafe { sample.ConvertToContiguousBuffer() }
            .map_err(|err| hr("ConvertToContiguousBuffer", err))?;
        data.clear();
        unsafe {
            let mut bytes: *mut u8 = std::ptr::null_mut();
            let mut current_len = 0u32;
            buffer
                .Lock(&mut bytes, None, Some(&mut current_len))
                .map_err(|err| hr("locking the encoded buffer", err))?;
            if !bytes.is_null() && current_len > 0 {
                data.extend_from_slice(std::slice::from_raw_parts(
                    bytes as *const u8,
                    current_len as usize,
                ));
            }
            let _ = buffer.Unlock();
        }
        Ok(timestamp)
    }

    fn finish_sample(
        config: &EncoderConfig,
        buffer: &IMFMediaBuffer,
        timestamp_100ns: u64,
    ) -> Result<IMFSample, String> {
        let sample = unsafe { MFCreateSample() }.map_err(|err| hr("MFCreateSample", err))?;
        unsafe {
            sample
                .AddBuffer(buffer)
                .map_err(|err| hr("AddBuffer", err))?;
            let _ = sample.SetSampleTime(timestamp_100ns as i64);
            let _ = sample.SetSampleDuration((10_000_000 / config.fps.max(1) as u64) as i64);
        }
        Ok(sample)
    }

    fn nv12_sample(
        config: &EncoderConfig,
        nv12: &[u8],
        timestamp_100ns: u64,
    ) -> Result<IMFSample, String> {
        let len = nv12_len(config.width, config.height);
        if nv12.len() != len {
            return Err(format!(
                "NV12 frame is {} bytes, expected {len} for {}x{}",
                nv12.len(),
                config.width,
                config.height
            ));
        }
        let buffer = unsafe { MFCreateMemoryBuffer(len as u32) }
            .map_err(|err| hr("MFCreateMemoryBuffer", err))?;
        unsafe {
            let mut ptr: *mut u8 = std::ptr::null_mut();
            buffer
                .Lock(&mut ptr, None, None)
                .map_err(|err| hr("locking the input buffer", err))?;
            if ptr.is_null() {
                let _ = buffer.Unlock();
                return Err("input buffer has no memory".to_string());
            }
            std::ptr::copy_nonoverlapping(nv12.as_ptr(), ptr, len);
            let _ = buffer.Unlock();
            buffer
                .SetCurrentLength(len as u32)
                .map_err(|err| hr("SetCurrentLength", err))?;
        }
        finish_sample(config, &buffer, timestamp_100ns)
    }

    /// A sample that refers to an NV12 texture; nothing is copied.
    fn texture_sample(
        config: &EncoderConfig,
        texture: &ID3D11Texture2D,
        timestamp_100ns: u64,
    ) -> Result<IMFSample, String> {
        let buffer =
            unsafe { MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, texture, 0, false) }
                .map_err(|err| hr("MFCreateDXGISurfaceBuffer", err))?;
        unsafe {
            let len = buffer
                .cast::<IMF2DBuffer>()
                .and_then(|buffer2d| buffer2d.GetContiguousLength())
                .unwrap_or(nv12_len(config.width, config.height) as u32);
            let _ = buffer.SetCurrentLength(len);
        }
        finish_sample(config, &buffer, timestamp_100ns)
    }

    pub struct MfEncoder {
        // Field order matters: the transform has to go before Media Foundation shuts down.
        transform: Transform,
        _runtime: MfRuntime,
        /// Hardware encoders wait for the GPU with ordinary sleeps; at the default 15.6 ms
        /// timer tick those waits, not the encoding, decide how long a frame takes.
        _timer: TimerResolution,
        config: EncoderConfig,
        gpu: Option<Arc<GpuDevice>>,
        /// Parameter sets to put in front of a keyframe that arrives without them.
        parameter_sets: Vec<u8>,
        frames_in: u64,
        report: EncoderReport,
        /// Output buffers handed back by the caller, used again for later frames.
        spare: Vec<Vec<u8>>,
    }

    fn validate(config: &EncoderConfig) -> Result<(), String> {
        subtype_for(config.codec)?;
        if config.width < 16 || config.height < 16 || config.width % 2 != 0 || config.height % 2 != 0
        {
            return Err(format!(
                "encoder needs even dimensions of at least 16x16, got {}x{}",
                config.width, config.height
            ));
        }
        if config.fps == 0 || config.bitrate_kbps == 0 {
            return Err("encoder needs a frame rate and a bitrate".to_string());
        }
        Ok(())
    }

    /// Frames encoded to time a candidate, and how many of the first ones are not counted:
    /// the first frames carry the keyframe, the encoder's own start-up and cold caches.
    const PROBE_FRAMES: usize = 24;
    const PROBE_WARMUP: usize = 8;
    /// How long a measured choice is reused for the same kind of session.
    const PLAN_LIFETIME: Duration = Duration::from_secs(10);

    /// Median time `transform` needs for one busy frame of the session's size, in ms, fed
    /// the way the stream will feed it: textures converted on the GPU when the encoder takes
    /// them, system memory (including the copy into the encoder's buffer) otherwise.
    fn probe_encode_ms(
        transform: &mut Transform,
        config: &EncoderConfig,
        gpu: Option<&Arc<GpuDevice>>,
    ) -> Result<f32, String> {
        /// Different pictures made before the clock starts and fed in turn.
        const PICTURES: usize = 4;
        let mut spare = Vec::new();
        let mut times = Vec::with_capacity(PROBE_FRAMES);
        // Time how often the encoder takes a frame, not how long one frame is inside it:
        // an asynchronous encoder accepts the next frame while it finishes the last, and
        // the stream feeds it that way. For that the frames must come without a pause: the
        // pictures are made beforehand (making them is slow in an unoptimised build, and
        // would give the encoder a rest between frames that a stream does not give it).
        transform.output_wait = Duration::ZERO;
        let timestamp = |index: usize| index as u64 * 10_000_000 / config.fps.max(1) as u64;

        match gpu.filter(|_| transform.texture_input) {
            Some(gpu) => {
                let size = (config.width, config.height);
                let source = gpu.bgra_texture(size.0, size.1)?;
                let mut scaler = GpuScaler::new(gpu, size, size, config.fps)?;
                // A band of noise that moves down the picture: every frame differs from the
                // one before and is not trivially predictable.
                let band_rows = (size.1 / 4).max(2);
                let mut state = 0x9E37_79B9_7F4A_7C15u64;
                let bands: Vec<Vec<u8>> = (0..PICTURES)
                    .map(|_| {
                        let mut noise = vec![0u8; (size.0 * band_rows * 4) as usize];
                        for chunk in noise.chunks_mut(8) {
                            state ^= state << 13;
                            state ^= state >> 7;
                            state ^= state << 17;
                            chunk.copy_from_slice(&state.to_le_bytes()[..chunk.len()]);
                        }
                        noise
                    })
                    .collect();
                for index in 0..PROBE_FRAMES {
                    let started = Instant::now();
                    let top = (index as u32 * 16) % (size.1 - band_rows).max(1);
                    gpu.write_bgra(&source, 0, top, size.0, band_rows, &bands[index % PICTURES]);
                    let texture = scaler.convert(&source)?;
                    let sample = texture_sample(config, &texture, timestamp(index))?;
                    let outputs = transform.submit(&sample, &mut spare)?;
                    spare.extend(outputs.into_iter().map(|(data, _)| data));
                    times.push(started.elapsed().as_secs_f32() * 1000.0);
                }
            }
            None => {
                let mut pattern = TestPattern::new(config.width, config.height)?;
                let frames: Vec<Vec<u8>> = (0..PICTURES)
                    .map(|_| {
                        pattern.advance();
                        pattern.scramble_band();
                        pattern.frame().to_vec()
                    })
                    .collect();
                for index in 0..PROBE_FRAMES {
                    let started = Instant::now();
                    let sample = nv12_sample(config, &frames[index % PICTURES], timestamp(index))?;
                    let outputs = transform.submit(&sample, &mut spare)?;
                    spare.extend(outputs.into_iter().map(|(data, _)| data));
                    times.push(started.elapsed().as_secs_f32() * 1000.0);
                }
            }
        }
        let mut counted = times.split_off(PROBE_WARMUP);
        counted.sort_by(|a, b| a.total_cmp(b));
        Ok(counted[counted.len() / 2])
    }

    /// Which kind of encoder a session gets, and what was measured to decide.
    #[derive(Clone)]
    struct Plan {
        preference: EncoderPreference,
        /// Median convert + encode time of the chosen encoder, when it was timed.
        frame_ms: Option<f32>,
        note: String,
        /// Why a hardware encoder was not used although one was wanted.
        hardware_fallback: Option<String>,
        /// The hardware encoder that measured fastest, when it is not the first that opens.
        encoder_name: Option<String>,
    }

    /// Codec, size, frame rate, requested kind, adapter.
    type PlanKey = (u8, u32, u32, u32, u8, u32, String);

    static PLANS: Mutex<Option<HashMap<PlanKey, (Instant, Plan)>>> = Mutex::new(None);

    /// Forgets measured encoder choices, so the next session measures again.
    pub fn clear_probe_cache() {
        if let Ok(mut plans) = PLANS.lock() {
            *plans = None;
        }
    }

    fn plan_key(config: &EncoderConfig, gpu: Option<&Arc<GpuDevice>>) -> PlanKey {
        (
            config.codec as u8,
            config.width,
            config.height,
            config.fps,
            match config.preference {
                EncoderPreference::Auto => 0,
                EncoderPreference::Hardware => 1,
                EncoderPreference::Software => 2,
            },
            gpu.map_or(0, |gpu| gpu.luid ^ (gpu.luid >> 32)) as u32,
            format!(
                "{}|{:?}|{:?}",
                config.encoder_name.clone().unwrap_or_default().to_ascii_lowercase(),
                config.adapter_luid,
                config.tuning
            ),
        )
    }

    /// Too small for the timing pattern; such pictures encode in no time anyway.
    fn too_small_to_time(config: &EncoderConfig) -> bool {
        config.width < 64 || config.height < 16
    }

    fn hardware_refusal(err: &str) -> String {
        let live = LIVE_HARDWARE.load(Ordering::SeqCst);
        if live > 0 {
            format!("no hardware encoder for another session ({live} in use): {err}")
        } else {
            format!("no usable hardware encoder: {err}")
        }
    }

    /// Decides between hardware and software and times the choice.
    ///
    /// `Auto`: hardware when it keeps up with the session's frame rate, otherwise whichever
    /// of hardware and software is faster at this size. When the hardware encoders are all
    /// taken (the configured limit, or the driver refusing another session) the session gets
    /// the software encoder and the plan says so.
    fn make_plan(config: &EncoderConfig, gpu: Option<&Arc<GpuDevice>>) -> Result<Plan, String> {
        let hardware = EncoderConfig { preference: EncoderPreference::Hardware, ..config.clone() };
        let software = EncoderConfig { preference: EncoderPreference::Software, ..config.clone() };
        let time = |config: &EncoderConfig| -> Result<Option<f32>, String> {
            let mut transform = open_transform(config, gpu)?;
            if too_small_to_time(config) {
                return Ok(None);
            }
            probe_encode_ms(&mut transform, config, gpu).map(Some)
        };
        let software_plan = |fallback: Option<String>| -> Result<Plan, String> {
            let frame_ms = time(&software)?;
            Ok(Plan {
                preference: EncoderPreference::Software,
                frame_ms,
                note: match (&fallback, frame_ms) {
                    (Some(reason), Some(ms)) => {
                        format!("{reason}; software needs {ms:.1} ms per frame")
                    }
                    (Some(reason), None) => reason.clone(),
                    (None, Some(ms)) => format!("software needs {ms:.1} ms per frame"),
                    (None, None) => String::new(),
                },
                hardware_fallback: fallback,
                encoder_name: None,
            })
        };
        let limit = max_hardware_sessions();
        let limit_reached = LIVE_HARDWARE.load(Ordering::SeqCst) >= limit;
        let limit_text = format!("the limit of {limit} hardware encoder sessions is reached");

        match config.preference {
            EncoderPreference::Software => software_plan(None),
            EncoderPreference::Hardware => {
                if limit_reached {
                    return Err(limit_text);
                }
                let frame_ms = time(&hardware)?;
                Ok(Plan {
                    preference: EncoderPreference::Hardware,
                    frame_ms,
                    note: frame_ms
                        .map_or_else(String::new, |ms| format!("needs {ms:.1} ms per frame")),
                    hardware_fallback: None,
                    encoder_name: None,
                })
            }
            EncoderPreference::Auto => {
                if limit_reached {
                    return software_plan(Some(limit_text));
                }
                let mut transform = match open_transform(&hardware, gpu) {
                    Ok(transform) => transform,
                    Err(err) => return software_plan(Some(hardware_refusal(&err))),
                };
                let name = transform.name.clone();
                let path = if transform.texture_input { "GPU textures" } else { "system memory" };
                if too_small_to_time(config) {
                    return Ok(Plan {
                        preference: EncoderPreference::Hardware,
                        frame_ms: None,
                        note: "picture too small to time".to_string(),
                        hardware_fallback: None,
                        encoder_name: None,
                    });
                }
                let hardware_ms = match probe_encode_ms(&mut transform, config, gpu) {
                    Ok(ms) => ms,
                    Err(err) => {
                        drop(transform);
                        return software_plan(Some(format!("{name} failed its trial ({err})")));
                    }
                };
                drop(transform);
                let budget_ms = 1000.0 / config.fps.max(1) as f32 * PROBE_BUDGET_SHARE;
                // Over budget: time the other hardware encoders too (another GPU's), and
                // take the fastest.
                let mut best: (f32, String, Option<String>) = (hardware_ms, name.clone(), None);
                let mut others = Vec::new();
                if hardware_ms > budget_ms
                    && config.encoder_name.is_none()
                    && encoder_name_filter().is_none()
                    && LIVE_HARDWARE.load(Ordering::SeqCst) + 1 < limit
                {
                    let mut seen = vec![name.to_ascii_lowercase()];
                    for candidate in enumerate(config.codec, true).unwrap_or_default() {
                        let lower = candidate.name.to_ascii_lowercase();
                        if seen.contains(&lower) {
                            continue;
                        }
                        seen.push(lower);
                        let named = EncoderConfig {
                            encoder_name: Some(candidate.name.clone()),
                            ..hardware.clone()
                        };
                        match time(&named) {
                            Ok(Some(ms)) => {
                                others.push(format!("{} {ms:.1} ms", candidate.name));
                                if ms < best.0 {
                                    best = (ms, candidate.name.clone(), Some(candidate.name.clone()));
                                }
                            }
                            Ok(None) => {}
                            Err(_) => others.push(format!("{} unusable", candidate.name)),
                        }
                    }
                }
                let first_note = (best.2.is_some())
                    .then(|| format!("{name} ({path}) needs {hardware_ms:.1} ms; "))
                    .unwrap_or_default();
                let others_note = if others.is_empty() {
                    String::new()
                } else {
                    format!("; also timed: {}", others.join(", "))
                };
                let chosen_name = best.2.clone();
                let path = if chosen_name.is_some() { "measured path" } else { path };
                let (hardware_ms, name) = (best.0, best.1);
                let hardware_plan = |note: String| Plan {
                    preference: EncoderPreference::Hardware,
                    frame_ms: Some(hardware_ms),
                    note: format!("{first_note}{note}{others_note}"),
                    hardware_fallback: None,
                    encoder_name: chosen_name.clone(),
                };
                if hardware_ms <= budget_ms {
                    return Ok(hardware_plan(format!(
                        "{name} ({path}) needs {hardware_ms:.1} ms per frame, within the {budget_ms:.1} ms budget"
                    )));
                }
                match time(&software) {
                    Ok(Some(software_ms)) if software_ms < hardware_ms => Ok(Plan {
                        preference: EncoderPreference::Software,
                        frame_ms: Some(software_ms),
                        note: format!(
                            "{name} ({path}) needs {hardware_ms:.1} ms per frame (budget {budget_ms:.1} ms), software {software_ms:.1} ms"
                        ),
                        hardware_fallback: None,
                        encoder_name: None,
                    }),
                    Ok(Some(software_ms)) => Ok(hardware_plan(format!(
                        "{name} ({path}) needs {hardware_ms:.1} ms per frame (budget {budget_ms:.1} ms), software is slower at {software_ms:.1} ms"
                    ))),
                    _ => Ok(hardware_plan(format!(
                        "{name} ({path}) needs {hardware_ms:.1} ms per frame; no software encoder to compare"
                    ))),
                }
            }
        }
    }

    /// Times every encoder of `codec` at a size and rate: each hardware encoder on its own
    /// adapter, fed textures from that adapter when it takes them, and the software
    /// encoders from system memory. Nothing is cached; the rows are in enumeration order.
    pub fn probe_encoders(codec: CodecId, width: u32, height: u32, fps: u32, bitrate_kbps: u32) -> Vec<ProbeRow> {
        let mut rows = Vec::new();
        let Ok(_runtime) = MfRuntime::start() else {
            return rows;
        };
        let _timer = TimerResolution::acquire();
        let adapters = GpuDevice::adapter_list();
        let base = EncoderConfig {
            codec,
            width: width & !1,
            height: height & !1,
            fps: fps.max(1),
            bitrate_kbps: bitrate_kbps.max(100),
            gop_frames: fps.max(1) * 10,
            preference: EncoderPreference::Hardware,
            allow_lower_fps: false,
            encoder_name: None,
            adapter_luid: None,
            tuning: EncoderTuning::default(),
        };
        if validate(&base).is_err() {
            return rows;
        }
        for hardware in [true, false] {
            let Ok(candidates) = enumerate(codec, hardware) else {
                continue;
            };
            for candidate in candidates {
                let adapter = candidate
                    .luid
                    .and_then(|luid| adapters.iter().find(|adapter| adapter.luid == luid))
                    .or_else(|| {
                        let vendor = candidate.vendor.to_ascii_uppercase();
                        adapters
                            .iter()
                            .find(|adapter| hardware && vendor.contains(&format!("{:04X}", adapter.vendor_id)))
                    });
                let gpu = match (hardware, adapter) {
                    (true, Some(adapter)) => GpuDevice::for_luid(adapter.luid).ok(),
                    _ => None,
                };
                let config = EncoderConfig {
                    preference: if hardware { EncoderPreference::Hardware } else { EncoderPreference::Software },
                    ..base.clone()
                };
                let mut row = ProbeRow {
                    encoder: candidate.name.clone(),
                    hardware,
                    adapter: adapter.map(|adapter| adapter.name.clone()).unwrap_or_default(),
                    adapter_luid: adapter.map(|adapter| adapter.luid),
                    matched_by: match (candidate.luid, adapter) {
                        (Some(_), Some(_)) => "LUID",
                        (None, Some(_)) => "vendor id",
                        _ => "",
                    }
                    .to_string(),
                    texture_input: false,
                    frame_ms: None,
                    error: None,
                };
                match Transform::open(&candidate, &config, gpu.as_ref()) {
                    Ok(mut transform) => {
                        row.texture_input = transform.texture_input;
                        match probe_encode_ms(&mut transform, &config, gpu.as_ref()) {
                            Ok(ms) => row.frame_ms = Some(ms),
                            Err(err) => row.error = Some(err),
                        }
                    }
                    Err(err) => {
                        let _ = unsafe { candidate.activate.ShutdownObject() };
                        row.error = Some(err);
                    }
                }
                rows.push(row);
            }
        }
        rows
    }

    fn open_transform(
        config: &EncoderConfig,
        gpu: Option<&Arc<GpuDevice>>,
    ) -> Result<Transform, String> {
        let passes: &[bool] = match config.preference {
            EncoderPreference::Auto => &[true, false],
            EncoderPreference::Hardware => &[true],
            EncoderPreference::Software => &[false],
        };
        let name_filter = config
            .encoder_name
            .as_ref()
            .map(|name| name.trim().to_ascii_lowercase())
            .filter(|name| !name.is_empty())
            .or_else(encoder_name_filter);
        let mut failures = Vec::new();
        for &hardware in passes {
            let mut candidates = enumerate(config.codec, hardware)?;
            if let Some(gpu) = gpu.filter(|_| hardware) {
                // The encoder on the capture's adapter first: only it can take the textures.
                candidates.sort_by_key(|candidate| !candidate.is_on(gpu));
            }
            for candidate in candidates {
                if let Some(filter) = name_filter.as_deref() {
                    if !candidate.name.to_ascii_lowercase().contains(filter) {
                        continue;
                    }
                }
                if let (true, Some(luid)) = (hardware, config.adapter_luid) {
                    if candidate.luid.is_some() && !candidate.on_adapter(luid) {
                        continue;
                    }
                }
                match Transform::open(&candidate, config, gpu) {
                    Ok(transform) => return Ok(transform),
                    Err(err) => {
                        let _ = unsafe { candidate.activate.ShutdownObject() };
                        failures.push(format!("{}: {err}", candidate.name));
                    }
                }
            }
        }
        if failures.is_empty() {
            Err(format!(
                "no Media Foundation {} encoder is installed",
                crate::codec::codec_name(config.codec)
            ))
        } else {
            Err(format!("no encoder accepted the session: {}", failures.join("; ")))
        }
    }

    impl MfEncoder {
        /// An encoder fed from system memory.
        pub fn new(config: EncoderConfig) -> Result<Self, String> {
            Self::open(config, None)
        }

        /// An encoder for a stream whose pictures live on `gpu`: a hardware encoder on that
        /// adapter takes them as textures.
        pub fn open(config: EncoderConfig, gpu: Option<&Arc<GpuDevice>>) -> Result<Self, String> {
            validate(&config)?;
            let runtime = MfRuntime::start()?;
            let timer = TimerResolution::acquire();
            let mut config = config;
            let requested_fps = config.fps;
            let requested_kind = config.preference;

            let key = plan_key(&config, gpu);
            let cached = PLANS.lock().ok().and_then(|plans| {
                plans
                    .as_ref()
                    .and_then(|plans| plans.get(&key))
                    .and_then(|(at, plan)| (at.elapsed() < PLAN_LIFETIME).then(|| plan.clone()))
            });
            let plan = match cached {
                // A remembered hardware choice still has to respect the session limit.
                Some(plan)
                    if plan.preference != EncoderPreference::Hardware
                        || LIVE_HARDWARE.load(Ordering::SeqCst) < max_hardware_sessions() =>
                {
                    plan
                }
                _ => {
                    // The trial encoders are thrown away; the stream gets a fresh one.
                    let plan = make_plan(&config, gpu)?;
                    if let Ok(mut plans) = PLANS.lock() {
                        plans
                            .get_or_insert_with(HashMap::new)
                            .insert(key, (Instant::now(), plan.clone()));
                    }
                    plan
                }
            };
            config.preference = plan.preference;
            let named_by_plan = config.encoder_name.is_none() && plan.encoder_name.is_some();
            if named_by_plan {
                config.encoder_name = plan.encoder_name.clone();
            }

            let mut rate_note = None;
            if let (true, Some(frame_ms)) = (config.allow_lower_fps, plan.frame_ms) {
                let sustainable = sustainable_rate(requested_fps, frame_ms);
                if sustainable < requested_fps {
                    rate_note = Some(format!(
                        "{sustainable} of {requested_fps} fps requested: converting and encoding \
                         one {}x{} frame takes {frame_ms:.1} ms, {requested_fps} fps allows {:.1} ms",
                        config.width,
                        config.height,
                        1000.0 / requested_fps as f32 * PROBE_BUDGET_SHARE,
                    ));
                    config.fps = sustainable;
                }
            }

            let mut hardware_fallback = plan.hardware_fallback.clone();
            let transform = match open_transform(&config, gpu) {
                Ok(transform) => transform,
                Err(err)
                    if plan.preference == EncoderPreference::Hardware
                        && requested_kind == EncoderPreference::Auto =>
                {
                    // The hardware encoder that passed its trial is gone (another stream took
                    // the last session): this stream runs in software.
                    clear_probe_cache();
                    hardware_fallback = Some(hardware_refusal(&err));
                    config.preference = EncoderPreference::Software;
                    if named_by_plan {
                        config.encoder_name = None;
                    }
                    open_transform(&config, gpu)?
                }
                Err(err) => return Err(err),
            };
            let parameter_sets =
                bitstream::extract_parameter_sets(config.codec, &transform.sequence_header());
            LIVE_ENCODERS.fetch_add(1, Ordering::SeqCst);
            let report = EncoderReport {
                requested_fps,
                fps: config.fps,
                frame_ms: plan.frame_ms,
                selection: plan.note,
                rate_note,
                hardware_fallback,
                texture_input: transform.texture_input,
                tuning_note: transform.tuning.note.clone(),
                intra_refresh_unsupported: transform.tuning.intra_refresh_unsupported,
            };
            Ok(Self {
                transform,
                _runtime: runtime,
                _timer: timer,
                config,
                gpu: gpu.cloned(),
                parameter_sets,
                frames_in: 0,
                report,
                spare: Vec::new(),
            })
        }

        /// Why this encoder was picked; empty when nothing was measured.
        pub fn selection_note(&self) -> &str {
            &self.report.selection
        }

        /// What opening the encoder measured and decided.
        pub fn report(&self) -> &EncoderReport {
            &self.report
        }

        /// Friendly name of the MFT in use.
        pub fn name(&self) -> &str {
            &self.transform.name
        }

        pub fn is_hardware(&self) -> bool {
            self.transform.hardware
        }

        /// The encoder reads NV12 textures of the device it was opened with.
        pub fn accepts_textures(&self) -> bool {
            self.transform.texture_input
        }

        pub fn backend(&self) -> EncoderBackend {
            if !self.transform.hardware {
                return EncoderBackend::Software;
            }
            let vendor = self.transform.vendor.to_ascii_uppercase();
            if vendor.contains("10DE") {
                EncoderBackend::Nvenc
            } else if vendor.contains("1002") || vendor.contains("1022") {
                EncoderBackend::Amf
            } else if vendor.contains("8086") {
                EncoderBackend::Qsv
            } else {
                EncoderBackend::MediaFoundation
            }
        }

        pub fn config(&self) -> &EncoderConfig {
            &self.config
        }

        /// How long `encode` waits for the frame it was just given to come out. An
        /// asynchronous (hardware) encoder that needs longer returns without it and hands it
        /// over with the next call, so that a slow frame does not hold up the one after it.
        /// The default waits up to 100 ms; a stream sets a fraction of its frame interval.
        pub fn set_output_wait(&mut self, wait: Duration) {
            self.transform.output_wait = wait;
        }

        /// Changes the target bitrate without restarting the stream. False when the encoder
        /// cannot change it while running.
        pub fn set_bitrate(&mut self, kbps: u32) -> bool {
            let kbps = kbps.max(1);
            if self.transform.set_bitrate(kbps) {
                self.config.bitrate_kbps = kbps;
                true
            } else {
                false
            }
        }

        /// Hands an output buffer back so a later frame reuses its memory.
        pub fn recycle(&mut self, mut data: Vec<u8>) {
            if self.spare.len() < 4 {
                data.clear();
                self.spare.push(data);
            }
        }

        /// Encodes one NV12 frame held in system memory.
        pub fn encode(
            &mut self,
            nv12: &[u8],
            timestamp_100ns: u64,
            force_keyframe: bool,
        ) -> Result<Vec<EncodedFrame>, String> {
            self.encode_input(EncoderInput::Nv12(nv12), timestamp_100ns, force_keyframe)
        }

        /// Encodes one frame. Usually returns exactly one access unit; an encoder that is
        /// still warming up may return none, and a late one may return two.
        pub fn encode_input(
            &mut self,
            input: EncoderInput<'_>,
            timestamp_100ns: u64,
            force_keyframe: bool,
        ) -> Result<Vec<EncodedFrame>, String> {
            if force_keyframe && self.frames_in > 0 && !self.transform.request_keyframe() {
                // This encoder cannot be asked for a keyframe; a fresh one starts with one.
                self.transform = open_transform(&self.config, self.gpu.as_ref())?;
            }
            let sample = match input {
                EncoderInput::Nv12(nv12) => nv12_sample(&self.config, nv12, timestamp_100ns)?,
                EncoderInput::Texture(texture) => {
                    if !self.transform.texture_input {
                        return Err("this encoder takes system memory, not textures".to_string());
                    }
                    texture_sample(&self.config, texture, timestamp_100ns)?
                }
            };
            let outputs = self.transform.submit(&sample, &mut self.spare)?;
            self.frames_in += 1;

            let mut frames = Vec::with_capacity(outputs.len());
            for (data, sample_time) in outputs {
                if data.is_empty() {
                    self.recycle(data);
                    continue;
                }
                if !bitstream::starts_with_start_code(&data) {
                    return Err("encoder output is not an Annex B stream".to_string());
                }
                // One pass over the access unit; only keyframes need more than that.
                let mut info = bitstream::inspect(self.config.codec, &data);
                let mut data = data;
                if info.has_sps || info.has_pps || info.has_vps {
                    self.parameter_sets =
                        bitstream::extract_parameter_sets(self.config.codec, &data);
                }
                if info.is_keyframe && !info.is_decoder_entry_point(self.config.codec) {
                    if self.parameter_sets.is_empty() {
                        self.parameter_sets = bitstream::extract_parameter_sets(
                            self.config.codec,
                            &self.transform.sequence_header(),
                        );
                    }
                    data = bitstream::ensure_parameter_sets(
                        self.config.codec,
                        data,
                        &self.parameter_sets,
                    );
                    info = bitstream::inspect(self.config.codec, &data);
                    if !info.is_decoder_entry_point(self.config.codec) {
                        return Err(
                            "encoder produced a keyframe without parameter sets".to_string()
                        );
                    }
                }
                frames.push(EncodedFrame {
                    data,
                    keyframe: info.is_keyframe,
                    timestamp_100ns: sample_time.max(0) as u64,
                });
            }
            Ok(frames)
        }
    }

    impl Drop for MfEncoder {
        fn drop(&mut self) {
            LIVE_ENCODERS.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nv12_is_one_and_a_half_bytes_per_pixel() {
        assert_eq!(nv12_len(1920, 1080), 1920 * 1080 * 3 / 2);
        assert_eq!(nv12_len(2, 2), 6);
    }

    #[test]
    fn parses_encoder_preference_names() {
        assert_eq!(EncoderPreference::from_name("Hardware"), Some(EncoderPreference::Hardware));
        assert_eq!(EncoderPreference::from_name(" sw "), Some(EncoderPreference::Software));
        assert_eq!(EncoderPreference::from_name("auto"), Some(EncoderPreference::Auto));
        assert_eq!(EncoderPreference::from_name("nvenc-ish"), None);
    }

    /// A moving test pattern, so every frame differs from the one before.
    #[cfg(windows)]
    fn pattern(width: u32, height: u32, frame: u32) -> Vec<u8> {
        let (w, h) = (width as usize, height as usize);
        let mut nv12 = vec![128u8; nv12_len(width, height)];
        for y in 0..h {
            for x in 0..w {
                nv12[y * w + x] = ((x + y + frame as usize * 4) & 0xff) as u8;
            }
        }
        nv12
    }

    #[cfg(windows)]
    fn software_config(codec: CodecId, fps: u32) -> EncoderConfig {
        EncoderConfig {
            codec,
            width: 640,
            height: 360,
            fps,
            bitrate_kbps: 4_000,
            gop_frames: 600,
            preference: EncoderPreference::Software,
            allow_lower_fps: false,
            encoder_name: None,
            adapter_luid: None,
            tuning: EncoderTuning::default(),
        }
    }

    #[cfg(windows)]
    #[test]
    fn software_h264_stream_starts_with_parameter_sets_and_idr() {
        let config = software_config(CodecId::H264, 120);
        let mut encoder = MfEncoder::new(config.clone()).expect("software H.264 encoder");
        assert!(!encoder.is_hardware());

        let mut frames = Vec::new();
        for index in 0..12u32 {
            let nv12 = pattern(config.width, config.height, index);
            let timestamp = index as u64 * 10_000_000 / config.fps as u64;
            frames.extend(encoder.encode(&nv12, timestamp, false).expect("encode"));
        }
        // Low-latency mode: no frame is held back.
        assert_eq!(frames.len(), 12, "one access unit per input frame");

        let first = crate::bitstream::inspect(CodecId::H264, &frames[0].data);
        assert!(frames[0].keyframe);
        assert!(first.is_decoder_entry_point(CodecId::H264), "{first:?}");
        assert!(frames[1..].iter().all(|frame| !frame.keyframe), "only the first is a keyframe");
        assert!(frames.iter().all(|frame| crate::bitstream::starts_with_start_code(&frame.data)));
        // Timestamps come back in presentation order.
        assert!(frames.windows(2).all(|pair| pair[0].timestamp_100ns < pair[1].timestamp_100ns));
    }

    #[cfg(windows)]
    #[test]
    fn forced_keyframe_is_a_decoder_entry_point() {
        let config = software_config(CodecId::H264, 60);
        let mut encoder = MfEncoder::new(config.clone()).expect("software H.264 encoder");
        let mut frames = Vec::new();
        for index in 0..8u32 {
            let nv12 = pattern(config.width, config.height, index);
            let timestamp = index as u64 * 10_000_000 / config.fps as u64;
            frames.extend(encoder.encode(&nv12, timestamp, index == 5).expect("encode"));
        }
        let keyframes: Vec<usize> = frames
            .iter()
            .enumerate()
            .filter(|(_, frame)| frame.keyframe)
            .map(|(index, _)| index)
            .collect();
        assert_eq!(keyframes, vec![0, 5], "start keyframe plus the requested one");
        let forced = crate::bitstream::inspect(CodecId::H264, &frames[5].data);
        assert!(forced.is_decoder_entry_point(CodecId::H264), "{forced:?}");
    }

    #[cfg(windows)]
    #[test]
    fn automatic_choice_yields_a_working_encoder() {
        let mut config = software_config(CodecId::H264, 120);
        config.preference = EncoderPreference::Auto;
        let mut encoder = MfEncoder::new(config.clone()).expect("an encoder");
        assert!(!encoder.selection_note().is_empty());

        let mut frames = Vec::new();
        for index in 0..6u32 {
            let nv12 = pattern(config.width, config.height, index);
            let timestamp = index as u64 * 10_000_000 / config.fps as u64;
            frames.extend(encoder.encode(&nv12, timestamp, false).expect("encode"));
        }
        // The trial run must not leak into the stream: it still opens with an entry point.
        let first = crate::bitstream::inspect(CodecId::H264, &frames[0].data);
        assert!(first.is_decoder_entry_point(CodecId::H264), "{first:?}");
        assert_eq!(frames[0].timestamp_100ns, 0);
    }

    #[cfg(windows)]
    #[test]
    fn rejects_bad_frames_and_unsupported_codecs() {
        let config = software_config(CodecId::H264, 60);
        let mut encoder = MfEncoder::new(config).expect("software H.264 encoder");
        assert!(encoder.encode(&[0u8; 16], 0, false).is_err(), "short frame");

        let mut av1 = software_config(CodecId::Av1, 60);
        av1.preference = EncoderPreference::Auto;
        assert!(MfEncoder::new(av1).is_err());

        let mut odd = software_config(CodecId::H264, 60);
        odd.width = 641;
        assert!(MfEncoder::new(odd).is_err());
    }

    #[test]
    fn rates_an_encoder_cannot_hold_are_lowered_to_one_it_can() {
        // 80 % of the frame interval is the budget.
        assert_eq!(sustainable_rate(120, 5.0), 120, "6.67 ms allowed");
        assert_eq!(sustainable_rate(120, 8.8), 90, "8.89 ms allowed at 90");
        assert_eq!(sustainable_rate(120, 13.2), 60, "13.33 ms allowed at 60");
        assert_eq!(sustainable_rate(120, 30.6), 24);
        assert_eq!(sustainable_rate(60, 13.2), 60);
        // The high rates: 3.33 ms at 240, 2.22 ms at 360, 1.67 ms at 480.
        assert_eq!(sustainable_rate(240, 3.3), 240);
        assert_eq!(sustainable_rate(240, 3.6), 165);
        assert_eq!(sustainable_rate(480, 1.6), 480);
        assert_eq!(sustainable_rate(480, 2.0), 360);
        assert_eq!(sustainable_rate(480, 4.0), 165);
        assert_eq!(sustainable_rate(360, 5.2), 144);
        // Nothing fits: the lowest rate, never zero. Nothing measured: as asked.
        assert_eq!(sustainable_rate(120, 500.0), 10);
        assert_eq!(sustainable_rate(5, 500.0), 5);
        assert_eq!(sustainable_rate(240, 0.0), 240);
    }

    #[cfg(windows)]
    #[test]
    fn sessions_past_the_hardware_limit_run_in_software_and_say_so() {
        let hardware = EncoderConfig {
            preference: EncoderPreference::Hardware,
            ..software_config(CodecId::H264, 30)
        };
        let Ok(first) = MfEncoder::new(hardware.clone()) else {
            // No hardware encoder on this machine: nothing to limit.
            return;
        };
        assert!(first.is_hardware());
        assert!(live_counts().hardware_sessions >= 1);
        set_max_hardware_sessions(Some(1));
        clear_probe_cache();
        // An explicit hardware request is refused; an automatic one falls back.
        let refused = MfEncoder::new(hardware);
        let automatic = MfEncoder::new(EncoderConfig {
            preference: EncoderPreference::Auto,
            ..software_config(CodecId::H264, 30)
        });
        set_max_hardware_sessions(None);
        clear_probe_cache();
        assert!(refused.is_err(), "the limit of one session is reached");
        let automatic = automatic.unwrap();
        assert!(!automatic.is_hardware());
        let note = automatic.report().hardware_fallback.clone().unwrap_or_default();
        assert!(note.contains("limit of 1"), "{note}");
        // Dropping encoders gives the sessions and their event threads back.
        let before = live_counts();
        drop(first);
        drop(automatic);
        let after = live_counts();
        assert!(after.encoders < before.encoders, "{before:?} -> {after:?}");
    }
}
