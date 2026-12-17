#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecId {
    H264 = 1,
    H265 = 2,
    Av1 = 3,
    Vp9 = 4,
    H266 = 5,
    Evc = 6,
    Lcevc = 7,
}

pub const CODEC_MASK_H264: u32 = 1 << 0;
pub const CODEC_MASK_H265: u32 = 1 << 1;
pub const CODEC_MASK_AV1: u32 = 1 << 2;
pub const CODEC_MASK_VP9: u32 = 1 << 3;
pub const CODEC_MASK_H266: u32 = 1 << 4;
pub const CODEC_MASK_EVC: u32 = 1 << 5;
pub const CODEC_MASK_LCEVC: u32 = 1 << 6;

pub fn codec_id_from_name(name: &str) -> Option<CodecId> {
    match name.trim().to_ascii_lowercase().as_str() {
        "h.264" | "h.264 high" | "h264" => Some(CodecId::H264),
        "h.265" | "h.265 hevc" | "hevc" | "h265" => Some(CodecId::H265),
        "av1" => Some(CodecId::Av1),
        "vp9" => Some(CodecId::Vp9),
        "h.266" | "h266" => Some(CodecId::H266),
        "evc" | "xeve" => Some(CodecId::Evc),
        "mpeg-5" | "mpeg5" | "lcevc" => Some(CodecId::Lcevc),
        _ => None,
    }
}

pub fn codec_name(codec_id: CodecId) -> &'static str {
    match codec_id {
        CodecId::H264 => "H.264",
        CodecId::H265 => "H.265 HEVC",
        CodecId::Av1 => "AV1",
        CodecId::Vp9 => "VP9",
        CodecId::H266 => "H.266",
        CodecId::Evc => "EVC (xevd/xeve)",
        CodecId::Lcevc => "MPEG-5 LCEVC",
    }
}

pub fn codec_mask(codec_id: CodecId) -> u32 {
    match codec_id {
        CodecId::H264 => CODEC_MASK_H264,
        CodecId::H265 => CODEC_MASK_H265,
        CodecId::Av1 => CODEC_MASK_AV1,
        CodecId::Vp9 => CODEC_MASK_VP9,
        CodecId::H266 => CODEC_MASK_H266,
        CodecId::Evc => CODEC_MASK_EVC,
        CodecId::Lcevc => CODEC_MASK_LCEVC,
    }
}

#[cfg(any(windows, test))]
fn probed_streaming_mask(can_configure: impl Fn(CodecId) -> bool) -> u32 {
    [CodecId::H264, CodecId::H265]
        .into_iter()
        .filter(|&codec| can_configure(codec))
        .fold(0, |mask, codec| mask | codec_mask(codec))
}

// Probe the exact implementation that will stream, on its own COM thread.
// The cached mask is host availability at 720p, not proof of output on the
// requested display or at a different resolution. Worker init rechecks that.
pub fn host_codec_mask() -> u32 {
    #[cfg(windows)]
    {
        static MASK: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        *MASK.get_or_init(|| {
            std::thread::Builder::new()
                .name("uberdisplay-codec-probe".into())
                .spawn(|| probed_streaming_mask(|codec| {
                    crate::mf_encoder::MfEncoder::new(codec, 1280, 720, 4_000, 30, 60, None).is_ok()
                }))
                .ok()
                .and_then(|thread| thread.join().ok())
                .unwrap_or(0)
        })
    }
    #[cfg(not(windows))]
    {
        0
    }
}

pub fn select_codec(
    host_mask: u32,
    client_mask: u32,
    preferred: Option<CodecId>,
) -> Option<CodecId> {
    let available = host_mask & client_mask;
    if let Some(codec) = preferred {
        if available & codec_mask(codec) != 0 {
            return Some(codec);
        }
    }

    let priority = [CodecId::H265, CodecId::Av1, CodecId::H264, CodecId::Vp9];
    for codec in priority {
        if available & codec_mask(codec) != 0 {
            return Some(codec);
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_mask_reports_only_probed_h264_and_hevc_encoders() {
        assert_eq!(probed_streaming_mask(|_| true), CODEC_MASK_H264 | CODEC_MASK_H265);
        assert_eq!(probed_streaming_mask(|codec| codec == CodecId::H265), CODEC_MASK_H265);
        assert_eq!(probed_streaming_mask(|_| false), 0);
    }

    #[test]
    fn negotiates_hevc_when_probed_and_falls_back_to_h264_when_client_needs_it() {
        let host = probed_streaming_mask(|_| true);
        assert_eq!(select_codec(host, host | CODEC_MASK_AV1, None), Some(CodecId::H265));
        assert_eq!(select_codec(host, CODEC_MASK_H264 | CODEC_MASK_AV1, Some(CodecId::Av1)), Some(CodecId::H264));
        assert!(select_codec(host, CODEC_MASK_AV1, None).is_none());
    }
}
