//! Automatic choices for a device's stream, each with its reason: the codec, the frame rate
//! and the bitrate. Everything here is a pure function of what the host has and what the
//! device reported, so the outcome can be explained and tested; the encoder itself is chosen
//! by measurement when the stream opens (`mf_encoder`).
//!
//! Every value can be overridden by the caller. An override that cannot be honoured falls
//! back to the automatic choice and says why.

use serde::Serialize;

use crate::codec::{codec_mask, codec_name, CodecId};

/// Highest frame rate a stream may run at.
pub const MAX_FPS: u32 = 480;
/// Frame rate of an automatic stream to a device that has not said what it can show.
pub const UNKNOWN_DEVICE_FPS: u32 = 120;

/// Whether a value was chosen automatically, set by the caller, or is the automatic choice
/// because the caller's could not be honoured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Origin {
    Automatic,
    Override,
    Fallback,
}

/// What a device can decode for one codec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceCodec {
    pub codec: CodecId,
    /// `Some(true)`: decoded in hardware. `None`: the device did not say.
    pub hardware: Option<bool>,
    /// Largest picture it decodes; 0 when unknown.
    pub max_width: u32,
    pub max_height: u32,
    /// Highest frame rate it decodes at that size; 0 when unknown.
    pub max_fps: u32,
}

/// What a device reported about itself. The command layer fills this from the device's
/// `Capabilities` / display report; the streaming core never reads device records.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceLimits {
    /// Codecs the device decodes (`codec::CODEC_MASK_*`); `None` when it sent no
    /// capabilities, which marks an old client that decodes H.264.
    pub codec_mask: Option<u32>,
    /// Per-codec detail, for the codecs the device described.
    pub codecs: Vec<DeviceCodec>,
    /// Highest refresh rate of the device's screen in its current mode.
    pub max_refresh_hz: Option<u32>,
}

impl DeviceLimits {
    /// A device known only by its codec mask.
    pub fn from_mask(codec_mask: u32) -> Self {
        Self { codec_mask: Some(codec_mask), ..Self::default() }
    }

    fn mask(&self) -> u32 {
        self.codec_mask.unwrap_or(crate::codec::CODEC_MASK_H264)
    }

    fn detail(&self, codec: CodecId) -> Option<&DeviceCodec> {
        self.codecs.iter().find(|entry| entry.codec == codec)
    }

    /// The decoder's frame-rate limit for `codec`, when the device reported one.
    pub fn decoder_max_fps(&self, codec: CodecId) -> Option<u32> {
        self.detail(codec).map(|entry| entry.max_fps).filter(|&fps| fps > 0)
    }
}

/// An encoder the host has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostEncoder {
    #[serde(serialize_with = "serialize_codec")]
    pub codec: CodecId,
    pub name: String,
    /// `VEN_8086`, ...; empty for software encoders.
    pub vendor: String,
    pub hardware: bool,
    /// Name of the graphics adapter a hardware encoder runs on, when it could be matched.
    pub adapter: Option<String>,
}

fn serialize_codec<S: serde::Serializer>(codec: &CodecId, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(codec_name(*codec))
}

/// Every encoder of this machine, hardware first, for the codecs the host streams.
pub fn host_encoders() -> Vec<HostEncoder> {
    #[cfg(windows)]
    let adapters: Vec<(u32, String)> = crate::gpu::GpuDevice::adapter_names();
    #[cfg(not(windows))]
    let adapters: Vec<(u32, String)> = Vec::new();
    let mut encoders = Vec::new();
    for codec in [CodecId::H264, CodecId::H265] {
        for encoder in crate::mf_encoder::list_encoders(codec) {
            let vendor = encoder.vendor.to_ascii_uppercase();
            let adapter = adapters
                .iter()
                .find(|(id, _)| encoder.hardware && vendor.contains(&format!("{id:04X}")))
                .map(|(_, name)| name.clone());
            if encoders.iter().any(|known: &HostEncoder| {
                known.codec == codec && known.name == encoder.name && known.vendor == encoder.vendor
            }) {
                continue;
            }
            encoders.push(HostEncoder {
                codec,
                name: encoder.name,
                vendor: encoder.vendor,
                hardware: encoder.hardware,
                adapter,
            });
        }
    }
    encoders
}

/// The codec a stream uses and how that was decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodecDecision {
    pub codec: CodecId,
    pub origin: Origin,
    pub reason: String,
    /// The usable codecs, best first; `codec` is the first. A stream may move down this list
    /// when measuring shows the first cannot hold the frame rate.
    pub ranked: Vec<CodecId>,
    /// Codecs that were considered and not chosen, each with the reason.
    pub rejected: Vec<String>,
}

/// Most efficient first.
const EFFICIENCY_ORDER: [CodecId; 4] = [CodecId::Av1, CodecId::H265, CodecId::H264, CodecId::Vp9];

/// Chooses the codec for a stream of `width` x `height`.
///
/// Automatic: the most efficient codec both sides do in hardware (AV1 only then; H.265 over
/// H.264), then codecs the host encodes in hardware and the device decodes somehow, then
/// software encoding, where H.264 comes first because software H.265 is several times
/// slower. A `requested` codec is used when both sides have it; otherwise the automatic
/// choice is made and the reason says the request could not be honoured.
pub fn negotiate_codec(
    host: &[HostEncoder],
    device: &DeviceLimits,
    width: u32,
    height: u32,
    requested: Option<CodecId>,
) -> Result<CodecDecision, String> {
    let device_mask = device.mask();
    let mut rejected = Vec::new();
    // (tier, efficiency rank, codec, description); lower sorts first.
    let mut usable: Vec<(u8, usize, CodecId, String)> = Vec::new();
    for (rank, codec) in EFFICIENCY_ORDER.into_iter().enumerate() {
        let name = codec_name(codec);
        let host_hardware = host.iter().any(|encoder| encoder.codec == codec && encoder.hardware);
        let host_any = host.iter().any(|encoder| encoder.codec == codec);
        let device_decodes = device_mask & codec_mask(codec) != 0;
        if !host_any && !device_decodes {
            continue;
        }
        if !host_any {
            rejected.push(format!("{name}: this PC has no encoder for it"));
            continue;
        }
        if !device_decodes {
            rejected.push(format!("{name}: the device does not decode it"));
            continue;
        }
        let detail = device.detail(codec);
        if let Some(detail) = detail {
            let too_large = (detail.max_width > 0 && width > detail.max_width.max(detail.max_height))
                || (detail.max_height > 0 && height > detail.max_width.max(detail.max_height))
                || (detail.max_width > 0
                    && detail.max_height > 0
                    && width as u64 * height as u64
                        > detail.max_width as u64 * detail.max_height as u64);
            if too_large {
                rejected.push(format!(
                    "{name}: the device decodes it up to {}x{}, the stream is {width}x{height}",
                    detail.max_width, detail.max_height
                ));
                continue;
            }
        }
        let device_hardware = detail.and_then(|detail| detail.hardware);
        if codec == CodecId::Av1 && !(host_hardware && device_hardware == Some(true)) {
            rejected.push(format!(
                "{name}: only used when both sides do it in hardware ({})",
                if host_hardware { "the device does not" } else { "this PC has no hardware encoder" }
            ));
            continue;
        }
        let (tier, description) = match (host_hardware, device_hardware) {
            (true, Some(true)) => (0, "hardware encode and hardware decode"),
            (true, None) => (1, "hardware encode; the device did not say how it decodes"),
            (true, Some(false)) => (2, "hardware encode, software decode on the device"),
            (false, _) => (3, "software encode"),
        };
        // Software encoding: H.264 first, it is far cheaper than software H.265.
        let rank = if tier == 3 { EFFICIENCY_ORDER.len() - rank } else { rank };
        usable.push((tier, rank, codec, description.to_string()));
    }
    usable.sort_by_key(|entry| (entry.0, entry.1));
    let ranked: Vec<CodecId> = usable.iter().map(|entry| entry.2).collect();
    let Some(best) = usable.first() else {
        return Err(format!(
            "No codec both sides support. {}",
            if rejected.is_empty() { "The device announced none.".to_string() } else { rejected.join("; ") }
        ));
    };

    let automatic = |origin: Origin, prefix: String, mut rejected: Vec<String>| {
        for other in usable.iter().skip(1) {
            rejected.push(format!(
                "{}: usable ({}), ranked below {}",
                codec_name(other.2),
                other.3,
                codec_name(best.2)
            ));
        }
        CodecDecision {
            codec: best.2,
            origin,
            reason: format!("{prefix}{}: {}", codec_name(best.2), best.3),
            ranked: ranked.clone(),
            rejected,
        }
    };
    match requested {
        Some(wanted) => match usable.iter().find(|entry| entry.2 == wanted) {
            Some(entry) => {
                Ok(CodecDecision {
                    codec: wanted,
                    origin: Origin::Override,
                    reason: format!("{} as requested: {}", codec_name(wanted), entry.3),
                    ranked: vec![wanted],
                    rejected,
                })
            }
            None => {
                let why = rejected
                    .iter()
                    .find(|line| line.starts_with(codec_name(wanted)))
                    .map(|line| line[codec_name(wanted).len() + 2..].to_string())
                    .unwrap_or_else(|| "neither side has it".to_string());
                Ok(automatic(
                    Origin::Fallback,
                    format!("{} was requested but cannot be used ({why}); using ", codec_name(wanted)),
                    rejected,
                ))
            }
        },
        None => Ok(automatic(Origin::Automatic, String::new(), rejected)),
    }
}

/// What set a stream's frame rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RateLimit {
    /// The frame rate the caller asked for.
    User,
    /// The caller's rate with "manual maximum": the device's report was not applied.
    Manual,
    /// The device's reported maximum refresh rate.
    Device,
    /// The device decoder's reported limit for the codec at this size.
    Decoder,
    /// The refresh rate of the captured display.
    Source,
    /// What the encoder sustains at this size.
    Encoder,
    /// The link: the adaptive controller lowered the rate.
    Link,
    /// Nothing was known; the default for a device that reports no rate.
    Default,
    /// The highest rate the host supports at all.
    HostMaximum,
}

/// The inputs to a stream's frame rate. `None` means unknown / not given.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RateInputs {
    /// The caller's rate; `None` or 0 is automatic.
    pub requested: Option<u32>,
    /// The caller's rate is a manual maximum: the device's and the decoder's reports are
    /// not applied.
    pub manual_max: bool,
    pub device_max_hz: Option<u32>,
    pub decoder_max_fps: Option<u32>,
    pub source_hz: Option<u32>,
    pub encoder_sustainable_fps: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RateDecision {
    pub fps: u32,
    pub limited_by: RateLimit,
}

/// The frame rate a stream runs at: the lowest of the caller's rate (or, automatic, the
/// device's maximum), the device's maximum refresh rate, its decoder's limit, the source's
/// rate and what the encoder sustains; never above `MAX_FPS`. With `manual_max` the device
/// and decoder reports are skipped. `limited_by` names the bound that decided; when several
/// agree, the one listed first here.
pub fn decide_rate(inputs: RateInputs) -> RateDecision {
    let known = |value: Option<u32>| value.filter(|&value| value > 0);
    let requested = known(inputs.requested);
    let manual = inputs.manual_max && requested.is_some();
    let mut bounds: Vec<(u32, RateLimit)> = Vec::with_capacity(6);
    match requested {
        Some(fps) => bounds.push((fps, if manual { RateLimit::Manual } else { RateLimit::User })),
        None if known(inputs.device_max_hz).is_none() => {
            bounds.push((UNKNOWN_DEVICE_FPS, RateLimit::Default))
        }
        None => {}
    }
    if !manual {
        if let Some(hz) = known(inputs.device_max_hz) {
            bounds.push((hz, RateLimit::Device));
        }
        if let Some(fps) = known(inputs.decoder_max_fps) {
            bounds.push((fps, RateLimit::Decoder));
        }
    }
    if let Some(hz) = known(inputs.source_hz) {
        bounds.push((hz, RateLimit::Source));
    }
    if let Some(fps) = known(inputs.encoder_sustainable_fps) {
        bounds.push((fps, RateLimit::Encoder));
    }
    bounds.push((MAX_FPS, RateLimit::HostMaximum));
    let (fps, limited_by) = bounds
        .iter()
        .copied()
        .min_by_key(|&(fps, _)| fps)
        .unwrap_or((UNKNOWN_DEVICE_FPS, RateLimit::Default));
    RateDecision { fps: fps.max(1), limited_by }
}

/// How the picture quality is traded against delay and bandwidth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum QualityPreset {
    /// Smallest frames and the fastest encoder settings.
    LowLatency,
    /// Follows the host's quality setting.
    #[default]
    Balanced,
    /// More bits per pixel and, where the frame budget allows, slower encoder settings.
    HighQuality,
}

impl QualityPreset {
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().replace([' ', '-', '_'], "").as_str() {
            "lowlatency" | "low" | "fast" => Some(Self::LowLatency),
            "balanced" | "default" | "" => Some(Self::Balanced),
            "highquality" | "high" | "quality" => Some(Self::HighQuality),
            _ => None,
        }
    }
}

/// What the caller asks of the bitrate. Everything `None` is automatic.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BitrateRequest {
    pub preset: QualityPreset,
    /// The host's 0..=100 quality setting; used by the `Balanced` preset.
    pub quality: u8,
    /// An explicit target, in kbit/s.
    pub bitrate_kbps: Option<u32>,
    /// An explicit target in bits per pixel and frame.
    pub bits_per_pixel: Option<f32>,
    pub max_bitrate_kbps: Option<u32>,
    pub min_bitrate_kbps: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BitrateDecision {
    /// Where the stream starts, and what it returns to on a good link.
    pub target_kbps: u32,
    /// The range the adaptive controller keeps the bitrate in.
    pub min_kbps: u32,
    pub max_kbps: u32,
    pub origin: Origin,
    pub reason: String,
}

/// Lowest and highest bitrate a stream is ever given.
pub const BITRATE_FLOOR_KBPS: u32 = 500;
pub const BITRATE_CEILING_KBPS: u32 = 150_000;

/// How much smaller a codec's output is than H.264's for the same picture.
fn codec_efficiency(codec: CodecId) -> f64 {
    match codec {
        CodecId::H265 | CodecId::Vp9 => 0.7,
        CodecId::Av1 | CodecId::H266 => 0.6,
        _ => 1.0,
    }
}

/// Frames get more alike as the rate goes up, so each frame past 60 a second counts half
/// and each past 240 a quarter.
fn weighted_fps(fps: u32) -> f64 {
    let fps = fps.max(1) as f64;
    fps.min(60.0) + (fps.clamp(60.0, 240.0) - 60.0) / 2.0 + (fps.max(240.0) - 240.0) / 4.0
}

/// The bitrate that gives `bits_per_pixel` at this size and rate with H.264, scaled by the
/// codec's efficiency.
fn kbps_for(codec: CodecId, width: u32, height: u32, fps: u32, bits_per_pixel: f64) -> u32 {
    let pixels = width.max(16) as f64 * height.max(16) as f64;
    (pixels * weighted_fps(fps) * bits_per_pixel * codec_efficiency(codec) / 1000.0).round() as u32
}

/// The bitrate of a stream and the range it may move in.
///
/// Automatic: a bits-per-pixel target (0.02 to 0.08 following the quality setting; 0.03 for
/// "low latency", 0.09 for "high quality"), times picture size and weighted frame rate,
/// times the codec's efficiency. An explicit bitrate or bits-per-pixel value replaces that.
/// The floor defaults to an eighth of the target and the ceiling to the target, so by
/// default the controller only ever lowers the bitrate and brings it back.
pub fn decide_bitrate(
    codec: CodecId,
    width: u32,
    height: u32,
    fps: u32,
    request: &BitrateRequest,
) -> BitrateDecision {
    let clamp = |kbps: u32| kbps.clamp(BITRATE_FLOOR_KBPS, BITRATE_CEILING_KBPS);
    let (target, origin, mut reason) = match (request.bitrate_kbps, request.bits_per_pixel) {
        (Some(kbps), _) if kbps > 0 => (clamp(kbps), Origin::Override, format!("{kbps} kbit/s as requested")),
        (_, Some(bpp)) if bpp > 0.0 => {
            let kbps = clamp(kbps_for(codec, width, height, fps, bpp as f64 / codec_efficiency(codec)));
            (kbps, Origin::Override, format!("{bpp:.3} bits per pixel as requested"))
        }
        _ => {
            let bpp = match request.preset {
                QualityPreset::LowLatency => 0.03,
                QualityPreset::HighQuality => 0.09,
                QualityPreset::Balanced => 0.02 + 0.06 * request.quality.min(100) as f64 / 100.0,
            };
            let kbps = clamp(kbps_for(codec, width, height, fps, bpp));
            (
                kbps,
                Origin::Automatic,
                format!(
                    "{bpp:.3} bits per pixel for {} at {width}x{height}, {fps} fps",
                    codec_name(codec)
                ),
            )
        }
    };
    let mut max_kbps = target;
    let mut target_kbps = target;
    if let Some(max) = request.max_bitrate_kbps.filter(|&max| max > 0) {
        let max = clamp(max);
        if max < target_kbps {
            reason.push_str(&format!(", capped at the maximum of {max} kbit/s"));
            target_kbps = max;
        }
        max_kbps = max;
    }
    let min_kbps = request
        .min_bitrate_kbps
        .filter(|&min| min > 0)
        .map(clamp)
        .unwrap_or_else(|| clamp(target_kbps / 8))
        .min(target_kbps);
    BitrateDecision { target_kbps, min_kbps, max_kbps: max_kbps.max(target_kbps), origin, reason }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::{CODEC_MASK_AV1, CODEC_MASK_H264, CODEC_MASK_H265};

    fn encoder(codec: CodecId, hardware: bool) -> HostEncoder {
        HostEncoder {
            codec,
            name: format!("{} {}", if hardware { "GPU" } else { "CPU" }, codec_name(codec)),
            vendor: if hardware { "VEN_8086".to_string() } else { String::new() },
            hardware,
            adapter: None,
        }
    }

    fn device(mask: u32, codecs: &[(CodecId, Option<bool>, u32, u32, u32)]) -> DeviceLimits {
        DeviceLimits {
            codec_mask: Some(mask),
            codecs: codecs
                .iter()
                .map(|&(codec, hardware, max_width, max_height, max_fps)| DeviceCodec {
                    codec,
                    hardware,
                    max_width,
                    max_height,
                    max_fps,
                })
                .collect(),
            max_refresh_hz: None,
        }
    }

    fn full_host() -> Vec<HostEncoder> {
        vec![
            encoder(CodecId::H264, true),
            encoder(CodecId::H264, false),
            encoder(CodecId::H265, true),
            encoder(CodecId::H265, false),
        ]
    }

    #[test]
    fn hardware_on_both_sides_prefers_the_efficient_codec() {
        let both = CODEC_MASK_H264 | CODEC_MASK_H265;
        let tablet = device(
            both,
            &[(CodecId::H264, Some(true), 4096, 2304, 240), (CodecId::H265, Some(true), 4096, 2304, 120)],
        );
        let decision = negotiate_codec(&full_host(), &tablet, 2800, 1752, None).unwrap();
        assert_eq!(decision.codec, CodecId::H265);
        assert_eq!(decision.origin, Origin::Automatic);
        assert_eq!(decision.ranked, vec![CodecId::H265, CodecId::H264]);
        assert!(decision.reason.contains("hardware decode"), "{}", decision.reason);
        assert!(decision.rejected.iter().any(|line| line.starts_with("H.264")), "{:?}", decision.rejected);
    }

    #[test]
    fn a_codec_the_device_only_software_decodes_ranks_below_a_hardware_one() {
        let both = CODEC_MASK_H264 | CODEC_MASK_H265;
        let tablet = device(
            both,
            &[(CodecId::H264, Some(true), 0, 0, 0), (CodecId::H265, Some(false), 0, 0, 0)],
        );
        let decision = negotiate_codec(&full_host(), &tablet, 1920, 1080, None).unwrap();
        assert_eq!(decision.ranked, vec![CodecId::H264, CodecId::H265]);
    }

    #[test]
    fn software_only_host_prefers_h264() {
        let host = vec![encoder(CodecId::H264, false), encoder(CodecId::H265, false)];
        let tablet = DeviceLimits::from_mask(CODEC_MASK_H264 | CODEC_MASK_H265);
        let decision = negotiate_codec(&host, &tablet, 1920, 1080, None).unwrap();
        assert_eq!(decision.codec, CodecId::H264);
        assert!(decision.reason.contains("software encode"), "{}", decision.reason);
        // A hardware H.265 encoder beats a software-only H.264 one.
        let mixed = vec![encoder(CodecId::H264, false), encoder(CodecId::H265, true)];
        assert_eq!(negotiate_codec(&mixed, &tablet, 1920, 1080, None).unwrap().codec, CodecId::H265);
    }

    #[test]
    fn av1_needs_hardware_on_both_sides() {
        let mask = CODEC_MASK_H264 | CODEC_MASK_H265 | CODEC_MASK_AV1;
        let mut host = full_host();
        host.push(encoder(CodecId::Av1, true));
        let hardware_av1 = device(mask, &[(CodecId::Av1, Some(true), 3840, 2160, 120)]);
        assert_eq!(negotiate_codec(&host, &hardware_av1, 2560, 1600, None).unwrap().codec, CodecId::Av1);
        let software_av1 = device(mask, &[(CodecId::Av1, Some(false), 3840, 2160, 60)]);
        let decision = negotiate_codec(&host, &software_av1, 2560, 1600, None).unwrap();
        assert_eq!(decision.codec, CodecId::H265);
        assert!(decision.rejected.iter().any(|line| line.starts_with("AV1")), "{:?}", decision.rejected);
        // No hardware AV1 encoder on the host: not used either, and the reason says so.
        let decision = negotiate_codec(&full_host(), &hardware_av1, 2560, 1600, None).unwrap();
        assert_ne!(decision.codec, CodecId::Av1);
    }

    #[test]
    fn a_stream_larger_than_the_decoder_takes_another_codec() {
        let both = CODEC_MASK_H264 | CODEC_MASK_H265;
        let tablet = device(
            both,
            &[(CodecId::H265, Some(true), 1920, 1080, 60), (CodecId::H264, Some(true), 4096, 2304, 60)],
        );
        let decision = negotiate_codec(&full_host(), &tablet, 2800, 1752, None).unwrap();
        assert_eq!(decision.codec, CodecId::H264);
        assert!(decision.rejected.iter().any(|line| line.contains("up to 1920x1080")), "{:?}", decision.rejected);
        // Portrait streams fit a landscape limit.
        assert_eq!(
            negotiate_codec(&full_host(), &tablet, 1080, 1920, None).unwrap().codec,
            CodecId::H265
        );
    }

    #[test]
    fn overrides_are_honoured_or_fall_back_with_the_reason() {
        let tablet = DeviceLimits::from_mask(CODEC_MASK_H264 | CODEC_MASK_H265);
        let wanted = negotiate_codec(&full_host(), &tablet, 1920, 1080, Some(CodecId::H264)).unwrap();
        assert_eq!((wanted.codec, wanted.origin), (CodecId::H264, Origin::Override));
        assert_eq!(wanted.ranked, vec![CodecId::H264], "an override is not second-guessed");

        let h264_only = DeviceLimits::from_mask(CODEC_MASK_H264);
        let fallback = negotiate_codec(&full_host(), &h264_only, 1920, 1080, Some(CodecId::H265)).unwrap();
        assert_eq!((fallback.codec, fallback.origin), (CodecId::H264, Origin::Fallback));
        assert!(fallback.reason.contains("does not decode"), "{}", fallback.reason);

        let missing = negotiate_codec(&full_host(), &tablet, 1920, 1080, Some(CodecId::Av1)).unwrap();
        assert_eq!(missing.origin, Origin::Fallback);
        assert_eq!(missing.codec, CodecId::H265);
    }

    #[test]
    fn an_old_client_without_capabilities_gets_h264_and_nothing_in_common_is_an_error() {
        let old = DeviceLimits::default();
        assert_eq!(negotiate_codec(&full_host(), &old, 1280, 720, None).unwrap().codec, CodecId::H264);
        let av1_only = DeviceLimits::from_mask(CODEC_MASK_AV1);
        let err = negotiate_codec(&full_host(), &av1_only, 1280, 720, None).unwrap_err();
        assert!(err.contains("AV1"), "{err}");
    }

    #[test]
    fn frame_rate_is_the_lowest_bound_and_names_it() {
        let rate = |inputs: RateInputs| {
            let decision = decide_rate(inputs);
            (decision.fps, decision.limited_by)
        };
        let base = RateInputs {
            requested: None,
            manual_max: false,
            device_max_hz: Some(144),
            decoder_max_fps: Some(240),
            source_hz: Some(240),
            encoder_sustainable_fps: Some(360),
        };
        assert_eq!(rate(base), (144, RateLimit::Device));
        assert_eq!(rate(RateInputs { requested: Some(120), ..base }), (120, RateLimit::User));
        assert_eq!(rate(RateInputs { requested: Some(240), ..base }), (144, RateLimit::Device));
        assert_eq!(rate(RateInputs { decoder_max_fps: Some(90), ..base }), (90, RateLimit::Decoder));
        assert_eq!(rate(RateInputs { source_hz: Some(60), ..base }), (60, RateLimit::Source));
        assert_eq!(rate(RateInputs { encoder_sustainable_fps: Some(48), ..base }), (48, RateLimit::Encoder));
        // Every high refresh rate passes when everything allows it.
        for hz in [144, 165, 240, 360, 480] {
            let open = RateInputs {
                device_max_hz: Some(hz),
                decoder_max_fps: None,
                source_hz: Some(hz),
                encoder_sustainable_fps: None,
                ..base
            };
            assert_eq!(rate(open), (hz, RateLimit::Device));
        }
        // Above the host's maximum nothing goes.
        assert_eq!(
            rate(RateInputs { requested: Some(1000), manual_max: true, source_hz: None, encoder_sustainable_fps: None, ..base }),
            (MAX_FPS, RateLimit::HostMaximum)
        );
    }

    #[test]
    fn manual_maximum_skips_the_device_report_but_not_source_and_encoder() {
        let base = RateInputs {
            requested: Some(240),
            manual_max: true,
            device_max_hz: Some(60),
            decoder_max_fps: Some(60),
            source_hz: Some(240),
            encoder_sustainable_fps: Some(360),
        };
        let decision = decide_rate(base);
        assert_eq!((decision.fps, decision.limited_by), (240, RateLimit::Manual));
        let source = decide_rate(RateInputs { source_hz: Some(165), ..base });
        assert_eq!((source.fps, source.limited_by), (165, RateLimit::Source));
        let encoder = decide_rate(RateInputs { encoder_sustainable_fps: Some(120), ..base });
        assert_eq!((encoder.fps, encoder.limited_by), (120, RateLimit::Encoder));
        // "Manual" without a rate is just automatic.
        let automatic = decide_rate(RateInputs { requested: None, ..base });
        assert_eq!((automatic.fps, automatic.limited_by), (60, RateLimit::Device));
    }

    #[test]
    fn a_device_that_reports_nothing_gets_the_default_rate() {
        let decision = decide_rate(RateInputs::default());
        assert_eq!((decision.fps, decision.limited_by), (UNKNOWN_DEVICE_FPS, RateLimit::Default));
        let slow_source = decide_rate(RateInputs { source_hz: Some(60), ..RateInputs::default() });
        assert_eq!((slow_source.fps, slow_source.limited_by), (60, RateLimit::Source));
    }

    #[test]
    fn bitrate_follows_size_rate_codec_and_preset() {
        let at = |codec, w, h, fps, preset| {
            decide_bitrate(codec, w, h, fps, &BitrateRequest { preset, quality: 80, ..Default::default() })
        };
        let balanced = at(CodecId::H264, 2560, 1600, 120, QualityPreset::Balanced);
        assert_eq!(balanced.origin, Origin::Automatic);
        assert!(balanced.target_kbps > at(CodecId::H264, 1920, 1080, 120, QualityPreset::Balanced).target_kbps);
        assert!(balanced.target_kbps > at(CodecId::H264, 2560, 1600, 60, QualityPreset::Balanced).target_kbps);
        assert!(balanced.target_kbps > at(CodecId::H265, 2560, 1600, 120, QualityPreset::Balanced).target_kbps);
        assert!(balanced.target_kbps > at(CodecId::H264, 2560, 1600, 120, QualityPreset::LowLatency).target_kbps);
        assert!(balanced.target_kbps < at(CodecId::H264, 2560, 1600, 120, QualityPreset::HighQuality).target_kbps);
        // The rate keeps counting above 120 fps, sub-linearly.
        let mut previous = balanced.target_kbps;
        for fps in [144, 165, 240, 360, 480] {
            let kbps = at(CodecId::H264, 2560, 1600, fps, QualityPreset::Balanced).target_kbps;
            assert!(kbps > previous, "{fps} fps: {kbps} kbps");
            previous = kbps;
        }
        assert!(previous < 4 * balanced.target_kbps, "480 fps is not four times 120 fps");
        // By default the controller's range is an eighth of the target up to the target.
        assert_eq!(balanced.max_kbps, balanced.target_kbps);
        assert_eq!(balanced.min_kbps, balanced.target_kbps / 8);
    }

    #[test]
    fn explicit_bitrates_and_limits_are_kept() {
        let explicit = decide_bitrate(
            CodecId::H264,
            1920,
            1080,
            60,
            &BitrateRequest { bitrate_kbps: Some(12_000), ..Default::default() },
        );
        assert_eq!((explicit.target_kbps, explicit.origin), (12_000, Origin::Override));

        let per_pixel = decide_bitrate(
            CodecId::H264,
            1000,
            1000,
            60,
            &BitrateRequest { bits_per_pixel: Some(0.1), ..Default::default() },
        );
        assert_eq!(per_pixel.target_kbps, 6_000);
        assert_eq!(per_pixel.origin, Origin::Override);

        let capped = decide_bitrate(
            CodecId::H264,
            2560,
            1600,
            120,
            &BitrateRequest { quality: 80, max_bitrate_kbps: Some(8_000), min_bitrate_kbps: Some(2_000), ..Default::default() },
        );
        assert_eq!((capped.target_kbps, capped.max_kbps, capped.min_kbps), (8_000, 8_000, 2_000));
        assert!(capped.reason.contains("capped"), "{}", capped.reason);

        // A ceiling above the target lets the controller go past the target.
        let headroom = decide_bitrate(
            CodecId::H264,
            1280,
            720,
            60,
            &BitrateRequest { quality: 50, max_bitrate_kbps: Some(40_000), ..Default::default() },
        );
        assert!(headroom.max_kbps == 40_000 && headroom.target_kbps < 40_000);
        // Nonsense values are clamped, never zero.
        let tiny = decide_bitrate(CodecId::H264, 16, 16, 1, &BitrateRequest::default());
        assert_eq!(tiny.target_kbps, BITRATE_FLOOR_KBPS);
    }

    #[test]
    fn preset_names_parse() {
        assert_eq!(QualityPreset::from_name("Low latency"), Some(QualityPreset::LowLatency));
        assert_eq!(QualityPreset::from_name("high-quality"), Some(QualityPreset::HighQuality));
        assert_eq!(QualityPreset::from_name("Balanced"), Some(QualityPreset::Balanced));
        assert_eq!(QualityPreset::from_name("cinematic"), None);
    }
}
