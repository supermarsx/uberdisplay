//! Annex B inspection for the H.264 / H.265 elementary streams the host sends.
//!
//! The tablet hands every `Frame` payload to `MediaCodec` as one access unit and configures the
//! decoder without codec-specific data, so the stream itself has to carry the parameter sets:
//! every keyframe must be preceded, in the same payload, by SPS/PPS (and VPS for H.265).

use crate::codec::CodecId;

const START_CODE: [u8; 4] = [0, 0, 0, 1];

/// What one access unit contains.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AccessUnitInfo {
    pub nal_count: usize,
    pub has_vps: bool,
    pub has_sps: bool,
    pub has_pps: bool,
    /// An IDR picture (H.264) or an IRAP picture (H.265).
    pub is_keyframe: bool,
    /// Any coded picture slice at all.
    pub has_slice: bool,
}

impl AccessUnitInfo {
    /// True when a decoder that knows nothing yet can start from this access unit.
    pub fn is_decoder_entry_point(&self, codec: CodecId) -> bool {
        let sets = self.has_sps && self.has_pps && (codec != CodecId::H265 || self.has_vps);
        sets && self.is_keyframe
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NalKind {
    Vps,
    Sps,
    Pps,
    KeySlice,
    Slice,
    Other,
}

fn nal_kind(codec: CodecId, nal: &[u8]) -> NalKind {
    let Some(&first) = nal.first() else {
        return NalKind::Other;
    };
    match codec {
        CodecId::H265 => match (first >> 1) & 0x3f {
            32 => NalKind::Vps,
            33 => NalKind::Sps,
            34 => NalKind::Pps,
            16..=21 => NalKind::KeySlice,
            0..=9 => NalKind::Slice,
            _ => NalKind::Other,
        },
        _ => match first & 0x1f {
            7 => NalKind::Sps,
            8 => NalKind::Pps,
            5 => NalKind::KeySlice,
            1 => NalKind::Slice,
            _ => NalKind::Other,
        },
    }
}

/// Splits an Annex B buffer into NAL unit payloads (start codes removed).
pub fn nal_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    // A start code ends in a 1, so the byte two ahead tells how far it is safe to jump: this
    // looks at about every third byte of the payload.
    while i + 3 <= data.len() {
        match data[i + 2] {
            1 if data[i] == 0 && data[i + 1] == 0 => {
                starts.push((i, i + 3));
                i += 3;
            }
            0 => i += 1,
            _ => i += 3,
        }
    }
    let mut units = Vec::with_capacity(starts.len());
    for (index, &(_, payload_start)) in starts.iter().enumerate() {
        let mut end = starts.get(index + 1).map(|next| next.0).unwrap_or(data.len());
        // A four-byte start code leaves its leading zero on the previous unit; a NAL unit never
        // ends in a zero byte, so trailing zeros are always padding.
        while end > payload_start && data[end - 1] == 0 {
            end -= 1;
        }
        if end > payload_start {
            units.push(&data[payload_start..end]);
        }
    }
    units
}

/// True when the buffer begins with an Annex B start code.
pub fn starts_with_start_code(data: &[u8]) -> bool {
    data.starts_with(&[0, 0, 1]) || data.starts_with(&START_CODE)
}

pub fn inspect(codec: CodecId, data: &[u8]) -> AccessUnitInfo {
    let mut info = AccessUnitInfo::default();
    for nal in nal_units(data) {
        info.nal_count += 1;
        match nal_kind(codec, nal) {
            NalKind::Vps => info.has_vps = true,
            NalKind::Sps => info.has_sps = true,
            NalKind::Pps => info.has_pps = true,
            NalKind::KeySlice => {
                info.is_keyframe = true;
                info.has_slice = true;
            }
            NalKind::Slice => info.has_slice = true,
            NalKind::Other => {}
        }
    }
    info
}

/// Returns the parameter sets found in `data`, each behind a four-byte start code.
pub fn extract_parameter_sets(codec: CodecId, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for nal in nal_units(data) {
        if matches!(nal_kind(codec, nal), NalKind::Vps | NalKind::Sps | NalKind::Pps) {
            out.extend_from_slice(&START_CODE);
            out.extend_from_slice(nal);
        }
    }
    out
}

/// Makes a keyframe self-contained: when it lacks parameter sets, the cached ones go in front.
/// Anything else is returned untouched.
pub fn ensure_parameter_sets(codec: CodecId, data: Vec<u8>, cached_sets: &[u8]) -> Vec<u8> {
    let info = inspect(codec, &data);
    if !info.is_keyframe || info.is_decoder_entry_point(codec) || cached_sets.is_empty() {
        return data;
    }
    let mut out = Vec::with_capacity(cached_sets.len() + data.len());
    out.extend_from_slice(cached_sets);
    out.extend_from_slice(&data);
    out
}

/// `(profile_idc, level_idc)` of the first H.264 SPS in the buffer.
pub fn h264_profile_level(data: &[u8]) -> Option<(u8, u8)> {
    nal_units(data)
        .into_iter()
        .find(|nal| nal_kind(CodecId::H264, nal) == NalKind::Sps && nal.len() >= 4)
        .map(|sps| (sps[1], sps[3]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPS: &[u8] = &[0x67, 100, 0x00, 52, 0xAC];
    const PPS: &[u8] = &[0x68, 0xEE, 0x3C, 0x80];
    const IDR: &[u8] = &[0x65, 0x88, 0x84, 0x21];
    const P_SLICE: &[u8] = &[0x41, 0x9A, 0x24];

    fn annex_b(units: &[&[u8]], long_codes: bool) -> Vec<u8> {
        let mut out = Vec::new();
        for unit in units {
            if long_codes {
                out.extend_from_slice(&[0, 0, 0, 1]);
            } else {
                out.extend_from_slice(&[0, 0, 1]);
            }
            out.extend_from_slice(unit);
        }
        out
    }

    #[test]
    fn splits_three_and_four_byte_start_codes() {
        for long_codes in [false, true] {
            let data = annex_b(&[SPS, PPS, IDR], long_codes);
            assert_eq!(nal_units(&data), vec![SPS, PPS, IDR]);
        }
    }

    #[test]
    fn mixed_start_codes_do_not_leak_zeros() {
        let mut data = annex_b(&[SPS], true);
        data.extend_from_slice(&annex_b(&[PPS], true));
        data.extend_from_slice(&annex_b(&[IDR], false));
        assert_eq!(nal_units(&data), vec![SPS, PPS, IDR]);
    }

    #[test]
    fn empty_and_garbage_have_no_units() {
        assert!(nal_units(&[]).is_empty());
        assert!(nal_units(&[1, 2, 3, 4, 5]).is_empty());
        assert!(!starts_with_start_code(&[1, 2, 3, 4]));
        assert!(starts_with_start_code(&[0, 0, 1, 0x67]));
        assert!(starts_with_start_code(&[0, 0, 0, 1, 0x67]));
    }

    #[test]
    fn recognises_h264_entry_point() {
        let info = inspect(CodecId::H264, &annex_b(&[SPS, PPS, IDR], true));
        assert!(info.has_sps && info.has_pps && info.is_keyframe && info.has_slice);
        assert!(info.is_decoder_entry_point(CodecId::H264));
        assert_eq!(info.nal_count, 3);
    }

    #[test]
    fn p_frame_is_not_an_entry_point() {
        let info = inspect(CodecId::H264, &annex_b(&[P_SLICE], true));
        assert!(info.has_slice);
        assert!(!info.is_keyframe);
        assert!(!info.is_decoder_entry_point(CodecId::H264));
    }

    #[test]
    fn bare_idr_gets_cached_parameter_sets() {
        let sets = extract_parameter_sets(CodecId::H264, &annex_b(&[SPS, PPS, IDR], false));
        assert_eq!(sets, annex_b(&[SPS, PPS], true));

        let bare = annex_b(&[IDR], true);
        assert!(!inspect(CodecId::H264, &bare).is_decoder_entry_point(CodecId::H264));
        let fixed = ensure_parameter_sets(CodecId::H264, bare, &sets);
        assert!(inspect(CodecId::H264, &fixed).is_decoder_entry_point(CodecId::H264));
        assert_eq!(nal_units(&fixed), vec![SPS, PPS, IDR]);
    }

    #[test]
    fn complete_keyframes_and_p_frames_are_left_alone() {
        let sets = annex_b(&[SPS, PPS], true);
        let key = annex_b(&[SPS, PPS, IDR], true);
        assert_eq!(ensure_parameter_sets(CodecId::H264, key.clone(), &sets), key);
        let p = annex_b(&[P_SLICE], true);
        assert_eq!(ensure_parameter_sets(CodecId::H264, p.clone(), &sets), p);
    }

    #[test]
    fn recognises_h265_entry_point() {
        // nal_unit_type lives in bits 1..=6 of the first header byte.
        let vps: &[u8] = &[32 << 1, 1, 0x0C];
        let sps: &[u8] = &[33 << 1, 1, 0x01];
        let pps: &[u8] = &[34 << 1, 1, 0xC1];
        let idr: &[u8] = &[19 << 1, 1, 0xAF];
        let trail: &[u8] = &[1 << 1, 1, 0xD0];

        let key = annex_b(&[vps, sps, pps, idr], true);
        assert!(inspect(CodecId::H265, &key).is_decoder_entry_point(CodecId::H265));

        let no_vps = annex_b(&[sps, pps, idr], true);
        assert!(!inspect(CodecId::H265, &no_vps).is_decoder_entry_point(CodecId::H265));

        let info = inspect(CodecId::H265, &annex_b(&[trail], true));
        assert!(info.has_slice && !info.is_keyframe);

        let sets = extract_parameter_sets(CodecId::H265, &key);
        let fixed = ensure_parameter_sets(CodecId::H265, annex_b(&[idr], true), &sets);
        assert!(inspect(CodecId::H265, &fixed).is_decoder_entry_point(CodecId::H265));
    }

    #[test]
    fn reads_h264_profile_and_level() {
        let data = annex_b(&[SPS, PPS, IDR], true);
        assert_eq!(h264_profile_level(&data), Some((100, 52)));
        assert_eq!(h264_profile_level(&annex_b(&[P_SLICE], true)), None);
    }
}
