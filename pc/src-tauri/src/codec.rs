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

/// Codecs this host can really encode. Advertising anything else would let a session
/// negotiate a codec no frame can be produced for.
pub fn host_codec_mask() -> u32 {
    #[cfg(windows)]
    {
        static MASK: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        *MASK.get_or_init(|| {
            let mut mask = 0;
            for codec in [CodecId::H264, CodecId::H265] {
                if crate::mf_encoder::codec_available(codec) {
                    mask |= codec_mask(codec);
                }
            }
            mask
        })
    }
    #[cfg(not(windows))]
    {
        CODEC_MASK_H264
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
    fn host_only_advertises_codecs_it_can_encode() {
        let mask = host_codec_mask();
        let encodable = CODEC_MASK_H264 | CODEC_MASK_H265;
        assert_eq!(mask & !encodable, 0, "mask {mask:#b}");
        #[cfg(windows)]
        assert_ne!(mask & CODEC_MASK_H264, 0, "Windows ships an H.264 encoder");
    }

    #[test]
    fn preferred_codec_wins_when_both_sides_have_it() {
        let both = CODEC_MASK_H264 | CODEC_MASK_H265;
        assert_eq!(select_codec(both, both, Some(CodecId::H264)), Some(CodecId::H264));
        assert_eq!(select_codec(both, both, None), Some(CodecId::H265));
    }

    #[test]
    fn falls_back_to_what_the_client_decodes() {
        let host = CODEC_MASK_H264 | CODEC_MASK_H265;
        assert_eq!(
            select_codec(host, CODEC_MASK_H264, Some(CodecId::H265)),
            Some(CodecId::H264)
        );
        assert_eq!(select_codec(host, CODEC_MASK_AV1, None), None);
    }
}
