//! Media Foundation H.264 / H.265 encoder.
//!
//! Takes NV12 frames in system memory and returns Annex B access units. Hardware encoder MFTs
//! (asynchronous) are tried first, the inbox software encoder (synchronous) is the fallback.
//! The encoder never invents data: a frame that cannot be encoded is an error, not a placeholder.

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
}

/// One encoded access unit in Annex B form.
#[derive(Debug, Clone)]
pub struct EncodedFrame {
    pub data: Vec<u8>,
    /// IDR / IRAP picture. Keyframes always carry their parameter sets.
    pub keyframe: bool,
    pub timestamp_100ns: u64,
}

pub fn nv12_len(width: u32, height: u32) -> usize {
    let luma = width as usize * height as usize;
    luma + luma / 2
}

/// An encoder MFT installed on this machine.
#[derive(Debug, Clone)]
pub struct EncoderDescription {
    pub name: String,
    pub hardware: bool,
    /// Hardware vendor id attribute (`VEN_8086`, ...); empty for software encoders.
    pub vendor: String,
}

/// `UBERDISPLAY_ENCODER_NAME=<text>` limits the choice to encoders whose name contains it.
fn encoder_name_filter() -> Option<String> {
    std::env::var("UBERDISPLAY_ENCODER_NAME")
        .ok()
        .map(|value| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
}

#[cfg(windows)]
pub use imp::{codec_available, list_encoders, MfEncoder};

#[cfg(not(windows))]
pub fn list_encoders(_codec: CodecId) -> Vec<EncoderDescription> {
    Vec::new()
}

#[cfg(not(windows))]
pub struct MfEncoder;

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

    pub fn name(&self) -> &str {
        "unavailable"
    }

    pub fn selection_note(&self) -> &str {
        ""
    }

    pub fn is_hardware(&self) -> bool {
        false
    }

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
    use std::mem::ManuallyDrop;
    use std::time::{Duration, Instant};

    use windows::core::{Interface, GUID, PWSTR, VARIANT};
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::MediaFoundation::{
        eAVEncCommonRateControlMode_CBR, eAVEncCommonRateControlMode_LowDelayVBR,
        eAVEncH264VProfile_High, eAVEncH265VProfile_Main_420_8, ICodecAPI, IMFActivate,
        IMFMediaEventGenerator, IMFMediaType, IMFSample, IMFTransform,
        CODECAPI_AVEncCommonMeanBitRate, CODECAPI_AVEncCommonQualityVsSpeed,
        CODECAPI_AVEncCommonRateControlMode, CODECAPI_AVEncMPVDefaultBPictureCount,
        CODECAPI_AVEncMPVGOPSize, CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode,
        METransformHaveOutput, METransformNeedInput, MFCreateMediaType, MFCreateMemoryBuffer,
        MFCreateSample, MFMediaType_Video, MFNominalRange_16_235, MFShutdown, MFStartup,
        MFTEnumEx, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12,
        MFVideoInterlace_Progressive, MFVideoPrimaries_BT709, MFVideoTransFunc_709,
        MFVideoTransferMatrix_BT709, MFSTARTUP_FULL, MFT_CATEGORY_VIDEO_ENCODER,
        MFT_ENUM_FLAG, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_LOCALMFT,
        MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
        MFT_ENUM_HARDWARE_VENDOR_ID_Attribute, MFT_FRIENDLY_NAME_Attribute,
        MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
        MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_END_STREAMING,
        MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER,
        MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
        MFT_REGISTER_TYPE_INFO, MF_EVENT_FLAG_NO_WAIT, MF_E_NOTACCEPTING,
        MF_E_NO_EVENTS_AVAILABLE, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_E_TRANSFORM_STREAM_CHANGE,
        MF_LOW_LATENCY, MF_MT_ALL_SAMPLES_INDEPENDENT, MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE,
        MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
        MF_MT_MPEG2_PROFILE, MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
        MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES,
        MF_MT_YUV_MATRIX, MF_TRANSFORM_ASYNC, MF_TRANSFORM_ASYNC_UNLOCK, MF_VERSION,
    };
    use windows::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED,
    };

    use super::{
        encoder_name_filter, nv12_len, EncodedFrame, EncoderConfig, EncoderDescription,
        EncoderPreference,
    };
    use crate::bitstream;
    use crate::capture::TestPattern;
    use crate::codec::CodecId;
    use crate::encoder::EncoderBackend;

    /// How long one frame may take to leave an asynchronous encoder before it counts as late.
    const ASYNC_OUTPUT_WAIT: Duration = Duration::from_millis(100);
    /// How long an asynchronous encoder may refuse input before the frame is given up on.
    const ASYNC_INPUT_WAIT: Duration = Duration::from_millis(500);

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
    }

    fn subtype_for(codec: CodecId) -> Result<GUID, String> {
        match codec {
            CodecId::H264 => Ok(MFVideoFormat_H264),
            CodecId::H265 => Ok(MFVideoFormat_HEVC),
            _ => Err("Media Foundation encoder supports H.264/H.265 only".to_string()),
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
                        candidates.push(Candidate {
                            activate,
                            name,
                            vendor,
                            hardware,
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
                });
            }
        }
        encoders
    }

    fn pack_pair(high: u32, low: u32) -> u64 {
        ((high as u64) << 32) | low as u64
    }

    fn output_media_type(config: &EncoderConfig) -> Result<IMFMediaType, String> {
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
            // The capture path converts with the BT.709 limited-range matrix; say so. Encoders
            // that do not understand these attributes ignore them.
            let _ = media_type.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
            let _ = media_type
                .SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
            let _ = media_type.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
            let _ = media_type.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
        }
        Ok(media_type)
    }

    /// One configured, streaming encoder MFT.
    struct Transform {
        transform: IMFTransform,
        codec_api: Option<ICodecAPI>,
        /// Present for asynchronous (hardware) MFTs.
        events: Option<IMFMediaEventGenerator>,
        input_id: u32,
        output_id: u32,
        /// Input requests an asynchronous MFT has announced and we have not used yet.
        pending_input_requests: u32,
        force_keyframe_supported: bool,
        name: String,
        vendor: String,
        hardware: bool,
    }

    fn set_codec_value(api: &ICodecAPI, key: &GUID, value: VARIANT) -> bool {
        unsafe { api.SetValue(key, &value) }.is_ok()
    }

    fn configure_codec_api(api: &ICodecAPI, config: &EncoderConfig) {
        // Low-delay rate control where the encoder has it, plain CBR otherwise.
        if !set_codec_value(
            api,
            &CODECAPI_AVEncCommonRateControlMode,
            VARIANT::from(eAVEncCommonRateControlMode_LowDelayVBR.0 as u32),
        ) {
            set_codec_value(
                api,
                &CODECAPI_AVEncCommonRateControlMode,
                VARIANT::from(eAVEncCommonRateControlMode_CBR.0 as u32),
            );
        }
        set_codec_value(
            api,
            &CODECAPI_AVEncCommonMeanBitRate,
            VARIANT::from(config.bitrate_kbps.saturating_mul(1000)),
        );
        // One frame in, one frame out: no lookahead, no reordering.
        set_codec_value(api, &CODECAPI_AVLowLatencyMode, VARIANT::from(true));
        set_codec_value(api, &CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(0u32));
        set_codec_value(
            api,
            &CODECAPI_AVEncMPVGOPSize,
            VARIANT::from(config.gop_frames.max(1)),
        );
        // 0 is fastest, 100 is best quality. A display stream above 1080p60 needs the speed.
        let pixel_rate = config.width as u64 * config.height as u64 * config.fps as u64;
        let quality_vs_speed: u32 = if pixel_rate > 1920 * 1080 * 60 { 0 } else { 33 };
        set_codec_value(
            api,
            &CODECAPI_AVEncCommonQualityVsSpeed,
            VARIANT::from(quality_vs_speed),
        );
    }

    impl Transform {
        fn open(candidate: &Candidate, config: &EncoderConfig) -> Result<Self, String> {
            let transform: IMFTransform = unsafe { candidate.activate.ActivateObject() }
                .map_err(|err| hr("activating the encoder", err))?;

            let mut is_async = false;
            if let Ok(attributes) = unsafe { transform.GetAttributes() } {
                unsafe {
                    is_async = attributes.GetUINT32(&MF_TRANSFORM_ASYNC).unwrap_or(0) != 0;
                    if is_async {
                        attributes
                            .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
                            .map_err(|err| hr("unlocking the asynchronous encoder", err))?;
                    }
                    let _ = attributes.SetUINT32(&MF_LOW_LATENCY, 1);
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
            if let Some(api) = codec_api.as_ref() {
                configure_codec_api(api, config);
            }

            // Encoders want the compressed (output) type first.
            let output_type = output_media_type(config)?;
            unsafe { transform.SetOutputType(output_id, &output_type, 0) }
                .map_err(|err| hr("SetOutputType", err))?;
            let input_type = input_media_type(config)?;
            unsafe { transform.SetInputType(input_id, &input_type, 0) }
                .map_err(|err| hr("SetInputType (NV12)", err))?;

            let force_keyframe_supported = codec_api
                .as_ref()
                .map(|api| unsafe { api.IsSupported(&CODECAPI_AVEncVideoForceKeyFrame) }.is_ok())
                .unwrap_or(false);

            let events = if is_async {
                Some(
                    transform
                        .cast::<IMFMediaEventGenerator>()
                        .map_err(|err| hr("getting the encoder event queue", err))?,
                )
            } else {
                None
            };

            unsafe {
                let _ = transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
                transform
                    .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                    .map_err(|err| hr("starting the encoder", err))?;
                let _ = transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0);
            }

            Ok(Self {
                transform,
                codec_api,
                events,
                input_id,
                output_id,
                pending_input_requests: 0,
                force_keyframe_supported,
                name: candidate.name.clone(),
                vendor: candidate.vendor.clone(),
                hardware: candidate.hardware,
            })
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

        /// Pulls one finished sample out of the MFT. `Ok(None)` means it wants more input.
        fn process_output(&self) -> Result<Option<(Vec<u8>, i64)>, String> {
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
                        return read_sample(&sample).map(Some);
                    }
                    Err(err) if err.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                    Err(err) if err.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        // The encoder refined its output type; accept it and try again.
                        let media_type =
                            unsafe { self.transform.GetOutputAvailableType(self.output_id, 0) }
                                .map_err(|err| hr("GetOutputAvailableType", err))?;
                        unsafe { self.transform.SetOutputType(self.output_id, &media_type, 0) }
                            .map_err(|err| hr("SetOutputType after stream change", err))?;
                        if self.events.is_some() {
                            // An asynchronous MFT announces its output again once it is ready.
                            return Ok(None);
                        }
                    }
                    Err(err) => return Err(hr("ProcessOutput", err)),
                }
            }
        }

        /// Handles every queued event of an asynchronous MFT without blocking.
        fn pump_events(&mut self, outputs: &mut Vec<(Vec<u8>, i64)>) -> Result<(), String> {
            let Some(events) = self.events.clone() else {
                return Ok(());
            };
            loop {
                let event = match unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                    Ok(event) => event,
                    Err(err) if err.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(()),
                    Err(err) => return Err(hr("reading encoder events", err)),
                };
                let kind = unsafe { event.GetType() }.map_err(|err| hr("event type", err))?;
                if kind == METransformNeedInput.0 as u32 {
                    self.pending_input_requests += 1;
                } else if kind == METransformHaveOutput.0 as u32 {
                    if let Some(output) = self.process_output()? {
                        outputs.push(output);
                    }
                }
            }
        }

        fn submit(&mut self, sample: &IMFSample) -> Result<Vec<(Vec<u8>, i64)>, String> {
            let mut outputs = Vec::new();
            if self.events.is_none() {
                unsafe { self.transform.ProcessInput(self.input_id, sample, 0) }
                    .map_err(|err| hr("ProcessInput", err))?;
                while let Some(output) = self.process_output()? {
                    outputs.push(output);
                }
                return Ok(outputs);
            }

            // Asynchronous MFT: input only when asked for, output only when announced.
            let deadline = Instant::now() + ASYNC_INPUT_WAIT;
            loop {
                self.pump_events(&mut outputs)?;
                if self.pending_input_requests > 0 {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err("encoder did not ask for input in time".to_string());
                }
                std::thread::sleep(Duration::from_micros(200));
            }
            self.pending_input_requests -= 1;
            match unsafe { self.transform.ProcessInput(self.input_id, sample, 0) } {
                Ok(()) => {}
                Err(err) if err.code() == MF_E_NOTACCEPTING => {
                    return Err("encoder refused the frame it asked for".to_string());
                }
                Err(err) => return Err(hr("ProcessInput", err)),
            }

            // Low-latency encoders answer within a frame; do not hold the stream up for longer.
            let deadline = Instant::now() + ASYNC_OUTPUT_WAIT;
            loop {
                self.pump_events(&mut outputs)?;
                if !outputs.is_empty() || Instant::now() >= deadline {
                    return Ok(outputs);
                }
                std::thread::sleep(Duration::from_micros(200));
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
            }
        }
    }

    fn read_sample(sample: &IMFSample) -> Result<(Vec<u8>, i64), String> {
        let timestamp = unsafe { sample.GetSampleTime() }.unwrap_or(0);
        let buffer = unsafe { sample.ConvertToContiguousBuffer() }
            .map_err(|err| hr("ConvertToContiguousBuffer", err))?;
        unsafe {
            let mut data: *mut u8 = std::ptr::null_mut();
            let mut current_len = 0u32;
            buffer
                .Lock(&mut data, None, Some(&mut current_len))
                .map_err(|err| hr("locking the encoded buffer", err))?;
            let payload = if data.is_null() || current_len == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(data as *const u8, current_len as usize).to_vec()
            };
            let _ = buffer.Unlock();
            Ok((payload, timestamp))
        }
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
        let sample = unsafe { MFCreateSample() }.map_err(|err| hr("MFCreateSample", err))?;
        unsafe {
            sample
                .AddBuffer(&buffer)
                .map_err(|err| hr("AddBuffer", err))?;
            let _ = sample.SetSampleTime(timestamp_100ns as i64);
            let _ = sample.SetSampleDuration((10_000_000 / config.fps.max(1) as u64) as i64);
        }
        Ok(sample)
    }

    pub struct MfEncoder {
        // Field order matters: the transform has to go before Media Foundation shuts down.
        transform: Transform,
        _runtime: MfRuntime,
        config: EncoderConfig,
        /// Parameter sets to put in front of a keyframe that arrives without them.
        parameter_sets: Vec<u8>,
        frames_in: u64,
        selection: String,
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

    /// Frames encoded to time a candidate, and how many of the first ones are not counted.
    const PROBE_FRAMES: usize = 10;
    const PROBE_WARMUP: usize = 4;
    /// Share of the frame interval an encoder may use and still leave room for capture.
    const PROBE_BUDGET_SHARE: f32 = 0.6;

    /// Median time `transform` needs for one busy frame of the session's size, in ms.
    fn probe_encode_ms(transform: &mut Transform, config: &EncoderConfig) -> Result<f32, String> {
        let mut pattern = TestPattern::new(config.width, config.height)?;
        let mut times = Vec::with_capacity(PROBE_FRAMES);
        for index in 0..PROBE_FRAMES {
            pattern.advance();
            pattern.scramble_band();
            let timestamp = index as u64 * 10_000_000 / config.fps.max(1) as u64;
            let sample = nv12_sample(config, pattern.frame(), timestamp)?;
            let started = Instant::now();
            transform.submit(&sample)?;
            times.push(started.elapsed().as_secs_f32() * 1000.0);
        }
        let mut counted = times.split_off(PROBE_WARMUP);
        counted.sort_by(|a, b| a.total_cmp(b));
        Ok(counted[counted.len() / 2])
    }

    /// `Auto`: hardware when it keeps up with the session's frame rate, otherwise whichever
    /// of hardware and software is faster at this size. Returns the choice and the reason.
    fn choose_automatically(config: &EncoderConfig) -> Result<(EncoderPreference, String), String> {
        let hardware = EncoderConfig { preference: EncoderPreference::Hardware, ..config.clone() };
        let software = EncoderConfig { preference: EncoderPreference::Software, ..config.clone() };
        let mut hardware_transform = match open_transform(&hardware) {
            Ok(transform) => transform,
            Err(err) => {
                return Ok((EncoderPreference::Software, format!("no usable hardware encoder ({err})")));
            }
        };
        if config.width < 64 {
            return Ok((EncoderPreference::Hardware, "picture too small to time".to_string()));
        }
        let budget_ms = 1000.0 / config.fps.max(1) as f32 * PROBE_BUDGET_SHARE;
        let hardware_ms = match probe_encode_ms(&mut hardware_transform, config) {
            Ok(ms) => ms,
            Err(err) => {
                return Ok((EncoderPreference::Software, format!("hardware encoder failed its trial ({err})")));
            }
        };
        let hardware_name = hardware_transform.name.clone();
        drop(hardware_transform);
        if hardware_ms <= budget_ms {
            return Ok((
                EncoderPreference::Hardware,
                format!("{hardware_name} needs {hardware_ms:.1} ms per frame, within the {budget_ms:.1} ms budget"),
            ));
        }
        let software_ms = open_transform(&software)
            .and_then(|mut transform| probe_encode_ms(&mut transform, config));
        match software_ms {
            Ok(software_ms) if software_ms < hardware_ms => Ok((
                EncoderPreference::Software,
                format!(
                    "{hardware_name} needs {hardware_ms:.1} ms per frame (budget {budget_ms:.1} ms), software {software_ms:.1} ms"
                ),
            )),
            Ok(software_ms) => Ok((
                EncoderPreference::Hardware,
                format!(
                    "{hardware_name} needs {hardware_ms:.1} ms per frame (budget {budget_ms:.1} ms), software is slower at {software_ms:.1} ms"
                ),
            )),
            Err(_) => Ok((
                EncoderPreference::Hardware,
                format!("{hardware_name} needs {hardware_ms:.1} ms per frame; no software encoder to compare"),
            )),
        }
    }

    fn open_transform(config: &EncoderConfig) -> Result<Transform, String> {
        let passes: &[bool] = match config.preference {
            EncoderPreference::Auto => &[true, false],
            EncoderPreference::Hardware => &[true],
            EncoderPreference::Software => &[false],
        };
        let name_filter = encoder_name_filter();
        let mut failures = Vec::new();
        for &hardware in passes {
            for candidate in enumerate(config.codec, hardware)? {
                if let Some(filter) = name_filter.as_deref() {
                    if !candidate.name.to_ascii_lowercase().contains(filter) {
                        continue;
                    }
                }
                match Transform::open(&candidate, config) {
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
        pub fn new(config: EncoderConfig) -> Result<Self, String> {
            validate(&config)?;
            let runtime = MfRuntime::start()?;
            let mut config = config;
            let mut selection = String::new();
            if config.preference == EncoderPreference::Auto {
                // The trial encoders are thrown away; the stream gets a fresh one.
                let (choice, reason) = choose_automatically(&config)?;
                config.preference = choice;
                selection = reason;
            }
            let transform = open_transform(&config)?;
            let parameter_sets =
                bitstream::extract_parameter_sets(config.codec, &transform.sequence_header());
            Ok(Self {
                transform,
                _runtime: runtime,
                config,
                parameter_sets,
                frames_in: 0,
                selection,
            })
        }

        /// Why `Auto` picked this encoder; empty when the kind was requested explicitly.
        pub fn selection_note(&self) -> &str {
            &self.selection
        }

        /// Friendly name of the MFT in use.
        pub fn name(&self) -> &str {
            &self.transform.name
        }

        pub fn is_hardware(&self) -> bool {
            self.transform.hardware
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

        /// Encodes one NV12 frame. Usually returns exactly one access unit; an encoder that is
        /// still warming up may return none, and a late one may return two.
        pub fn encode(
            &mut self,
            nv12: &[u8],
            timestamp_100ns: u64,
            force_keyframe: bool,
        ) -> Result<Vec<EncodedFrame>, String> {
            if force_keyframe && self.frames_in > 0 && !self.transform.request_keyframe() {
                // This encoder cannot be asked for a keyframe; a fresh one starts with one.
                self.transform = open_transform(&self.config)?;
            }
            let sample = nv12_sample(&self.config, nv12, timestamp_100ns)?;
            let outputs = self.transform.submit(&sample)?;
            self.frames_in += 1;

            let mut frames = Vec::with_capacity(outputs.len());
            for (data, sample_time) in outputs {
                if data.is_empty() {
                    continue;
                }
                if !bitstream::starts_with_start_code(&data) {
                    return Err("encoder output is not an Annex B stream".to_string());
                }
                let in_band = bitstream::extract_parameter_sets(self.config.codec, &data);
                if !in_band.is_empty() {
                    self.parameter_sets = in_band;
                } else if self.parameter_sets.is_empty() {
                    self.parameter_sets = bitstream::extract_parameter_sets(
                        self.config.codec,
                        &self.transform.sequence_header(),
                    );
                }
                let data =
                    bitstream::ensure_parameter_sets(self.config.codec, data, &self.parameter_sets);
                let info = bitstream::inspect(self.config.codec, &data);
                if info.is_keyframe && !info.is_decoder_entry_point(self.config.codec) {
                    return Err("encoder produced a keyframe without parameter sets".to_string());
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
}
