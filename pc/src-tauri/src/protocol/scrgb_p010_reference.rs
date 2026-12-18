//! Offline scalar reference: Windows linear scRGB float → limited-range HDR10 P010.
//! The live capture, tone mapper, encoder and viewers do not call this module.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameError {
    InvalidLayout,
    UnsupportedMappedFormat,
    NonFiniteInput,
    OutsideBt2020PqDomain,
}

const SCRGB_REFERENCE_WHITE_NITS: f64 = 80.0;
const PQ_PEAK_NITS: f64 = 10_000.0;
const KR: f64 = 0.2627;
const KB: f64 = 0.0593;
const KG: f64 = 1.0 - KR - KB;

fn pq(nits: f64) -> f64 {
    let v = (nits / PQ_PEAK_NITS).powf(2610.0 / 16_384.0);
    ((3424.0 / 4096.0 + (2413.0 / 128.0) * v) / (1.0 + (2392.0 / 128.0) * v))
        .powf(2523.0 / 32.0)
}

fn pixel(rgb: [f32; 3]) -> Result<(f64, f64, f64), FrameError> {
    let [r, g, b] = rgb.map(f64::from);
    if !r.is_finite() || !g.is_finite() || !b.is_finite() {
        return Err(FrameError::NonFiniteInput);
    }
    // Linear Rec.709/sRGB primaries → linear Rec.2020 (both D65).
    // Coefficients sum to one per row so neutral pixels remain neutral.
    let bt2020 = [
        0.627404 * r + 0.329283 * g + (1.0 - 0.627404 - 0.329283) * b,
        0.069097 * r + 0.919541 * g + (1.0 - 0.069097 - 0.919541) * b,
        0.016391 * r + 0.088013 * g + (1.0 - 0.016391 - 0.088013) * b,
    ];
    let nits = bt2020.map(|value| value * SCRGB_REFERENCE_WHITE_NITS);
    if nits.iter().any(|&value| !(0.0..=PQ_PEAK_NITS).contains(&value)) {
        // This reference has no gamut mapping or adaptive tone mapping. Never clip silently.
        return Err(FrameError::OutsideBt2020PqDomain);
    }
    let [r, g, b] = nits.map(pq);
    let luma = KR * r + KG * g + KB * b;
    Ok((luma, (b - luma) / (2.0 * (1.0 - KB)), (r - luma) / (2.0 * (1.0 - KR))))
}

fn code_word(value: f64) -> u16 {
    (value.round() as u16) << 6
}

/// Produce P010 words (Y plane then interleaved Cb/Cr), to be serialized little-endian.
/// Float pixels are RGB order and stride is in pixels, not bytes. No alpha is used.
/// Only even nonempty dimensions up to 8192 are accepted; no implicit base-level scaling.
pub fn reference_scrgb_to_p010(
    pixels: &[[f32; 3]],
    width: usize,
    height: usize,
    stride: usize,
) -> Result<Vec<u16>, FrameError> {
    validate_layout(width, height, stride, 1, pixels.len())?;
    encode_p010(width, height, |x, y| pixels[y * stride + x])
}

/// Ingest a CPU slice from a known linear scRGB Windows staging surface.
/// Pass the actual mapped texture format, not the capture request or monitor
/// capability. FP16 alone is not evidence that the source transfer is scRGB.
/// Accepts little-endian R16G16B16A16_FLOAT; uses byte pitch and ignores alpha.
/// This reference never maps or acquires a live texture.
pub fn reference_mapped_scrgb_rgba16f_to_p010(
    bytes: &[u8],
    width: usize,
    height: usize,
    row_pitch: usize,
    actual_dxgi_format: i32,
) -> Result<Vec<u16>, FrameError> {
    const DXGI_FORMAT_R16G16B16A16_FLOAT: i32 = 10;
    if actual_dxgi_format != DXGI_FORMAT_R16G16B16A16_FLOAT {
        return Err(FrameError::UnsupportedMappedFormat);
    }
    validate_layout(width, height, row_pitch, 8, bytes.len())?;
    encode_p010(width, height, |x, y| {
        let start = y * row_pitch + x * 8;
        let channel = |offset: usize| {
            let at = start + offset;
            half_to_f32(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
        };
        [channel(0), channel(2), channel(4)]
    })
}

fn half_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits & 0x8000) << 16;
    let exponent = u32::from((bits >> 10) & 0x1f);
    let fraction = u32::from(bits & 0x03ff);
    match exponent {
        0 => {
            // Half subnormals are integer multiples of 2^-24, exactly representable in f32.
            let magnitude = fraction as f32 * (1.0 / 16_777_216.0);
            f32::from_bits(magnitude.to_bits() | sign)
        }
        31 => f32::from_bits(sign | 0x7f80_0000 | fraction << 13),
        _ => f32::from_bits(sign | (exponent + 112) << 23 | fraction << 13),
    }
}

fn validate_layout(
    width: usize,
    height: usize,
    pitch: usize,
    element_width: usize,
    available: usize,
) -> Result<(), FrameError> {
    if width == 0 || height == 0 || width > 8192 || height > 8192
        || width % 2 != 0 || height % 2 != 0 || pitch < width * element_width
    {
        return Err(FrameError::InvalidLayout);
    }
    let required = (height - 1).checked_mul(pitch).and_then(|row| row.checked_add(width * element_width))
        .ok_or(FrameError::InvalidLayout)?;
    if available < required {
        return Err(FrameError::InvalidLayout);
    }
    Ok(())
}

fn encode_p010(
    width: usize,
    height: usize,
    mut rgb_at: impl FnMut(usize, usize) -> [f32; 3],
) -> Result<Vec<u16>, FrameError> {
    let y_count = width * height;
    let mut output = vec![0; y_count + y_count / 2];
    for y in (0..height).step_by(2) {
        for x in (0..width).step_by(2) {
            let mut cb = 0.0;
            let mut cr = 0.0;
            for dy in 0..2 {
                for dx in 0..2 {
                    let (luma, u, v) = pixel(rgb_at(x + dx, y + dy))?;
                    output[(y + dy) * width + x + dx] = code_word(64.0 + 876.0 * luma);
                    cb += u;
                    cr += v;
                }
            }
            let uv = y_count + y / 2 * width + x;
            output[uv] = code_word(512.0 + 896.0 * (cb / 4.0));
            output[uv + 1] = code_word(512.0 + 896.0 * (cr / 4.0));
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn solid(rgb: [f32; 3]) -> Result<Vec<u16>, FrameError> {
        reference_scrgb_to_p010(&[rgb; 4], 2, 2, 2)
    }
    #[test]
    fn known_absolute_pq_neutrals_preserve_highlights() {
        for (nits, y) in [(0.0, 64), (1.0, 195), (80.0, 490), (203.0, 573), (1000.0, 723), (10000.0, 940)] {
            let words = solid([nits / 80.0; 3]).unwrap();
            assert_eq!(words, [y, y, y, y, 512, 512].map(|code| code << 6));
            assert!(words.iter().all(|word| word & 0x3f == 0));
        }
    }
    #[test]
    fn saturated_scrgb_vectors_match_bt2020_ncl_reference() {
        for (rgb, [y, cb, cr]) in [
            ([1.0, 0.0, 0.0], [325, 448, 598]),
            ([0.0, 1.0, 0.0], [450, 432, 476]),
            ([0.0, 0.0, 1.0], [226, 650, 535]),
        ] {
            assert_eq!(solid(rgb).unwrap(), [y, y, y, y, cb, cr].map(|code| code << 6));
        }
    }
    #[test]
    fn mixed_quad_uses_non_linear_chroma_average_and_respects_stride() {
        // Extra source padding is deliberately invalid and must not be sampled.
        let pad = [f32::NAN; 3];
        let pixels = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], pad,
                      [0.0, 0.0, 1.0], [1.0; 3]];
        let words = reference_scrgb_to_p010(&pixels, 2, 2, 3).unwrap();
        assert_eq!(words, [325, 450, 226, 490, 511, 530].map(|code| code << 6));
    }
    #[test]
    fn rejects_invalid_layout_and_nonfinite_or_out_of_gamut_values() {
        let pixels = [[0.0; 3]; 4];
        assert_eq!(reference_scrgb_to_p010(&pixels, 3, 2, 3), Err(FrameError::InvalidLayout));
        assert_eq!(reference_scrgb_to_p010(&pixels[..3], 2, 2, 2), Err(FrameError::InvalidLayout));
        assert_eq!(reference_scrgb_to_p010(&pixels, 2, 2, usize::MAX), Err(FrameError::InvalidLayout));
        assert_eq!(solid([f32::INFINITY, 0.0, 0.0]), Err(FrameError::NonFiniteInput));
        assert_eq!(solid([-0.25, 0.0, 0.0]), Err(FrameError::OutsideBt2020PqDomain));
        assert_eq!(solid([126.0; 3]), Err(FrameError::OutsideBt2020PqDomain));
    }

    fn push_texel(bytes: &mut Vec<u8>, rgba: [u16; 4]) {
        for word in rgba {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
    }

    #[test]
    fn fp16_staging_slice_preserves_highlights_and_ignores_padding_and_alpha() {
        let mut bytes = Vec::new();
        // Alpha is unused; a NaN there must not contaminate the HDR RGB signal.
        push_texel(&mut bytes, [0, 0, 0, 0x7e00]);
        push_texel(&mut bytes, [0x3c00, 0x3c00, 0x3c00, 0]);
        bytes.extend_from_slice(&[0xff; 8]); // First-row pitch is 24 bytes.
        push_texel(&mut bytes, [0x4a40, 0x4a40, 0x4a40, 0]); // 12.5 scRGB = 1000 nits.
        push_texel(&mut bytes, [0x57d0, 0x57d0, 0x57d0, 0]); // 125 scRGB = 10000 nits.
        // No trailing padding required on the final row.
        let words = reference_mapped_scrgb_rgba16f_to_p010(&bytes, 2, 2, 24, 10).unwrap();
        assert_eq!(words, [64, 490, 723, 940, 512, 512].map(|code| code << 6));
    }

    #[test]
    fn fp16_decode_keeps_signed_zero_subnormals_and_nonfinite_class() {
        assert_eq!(half_to_f32(0x8000).to_bits(), (-0.0f32).to_bits());
        assert_eq!(half_to_f32(1), 2f32.powi(-24));
        assert_eq!(half_to_f32(0x83ff), -1023.0 * 2f32.powi(-24));
        assert_eq!(half_to_f32(0xc000), -2.0);
        assert!(half_to_f32(0x7c00).is_infinite());
        assert!(half_to_f32(0x7e00).is_nan());
    }

    #[test]
    fn fp16_ingest_rejects_mismatched_format_truncation_overflow_and_bad_rgb() {
        let zeros = [0; 32];
        for format in [0, 24, 87, 104] { // Unknown, RGB10A2, BGRA8, P010.
            assert_eq!(reference_mapped_scrgb_rgba16f_to_p010(&zeros, 2, 2, 16, format),
                       Err(FrameError::UnsupportedMappedFormat));
        }
        assert_eq!(reference_mapped_scrgb_rgba16f_to_p010(&zeros[..31], 2, 2, 16, 10),
                   Err(FrameError::InvalidLayout));
        assert_eq!(reference_mapped_scrgb_rgba16f_to_p010(&zeros, 2, 2, 15, 10),
                   Err(FrameError::InvalidLayout));
        assert_eq!(reference_mapped_scrgb_rgba16f_to_p010(&zeros, 2, 2, usize::MAX, 10),
                   Err(FrameError::InvalidLayout));
        for (samples, error) in [
            ([0x7e00, 0, 0, 0], FrameError::NonFiniteInput),
            ([0x7c00, 0, 0, 0], FrameError::NonFiniteInput),
            ([0xb400, 0, 0, 0], FrameError::OutsideBt2020PqDomain),
            ([0x57e0, 0x57e0, 0x57e0, 0], FrameError::OutsideBt2020PqDomain),
        ] {
            let mut bytes = Vec::from(zeros);
            let mut first = Vec::new();
            push_texel(&mut first, samples);
            bytes[..8].copy_from_slice(&first);
            assert_eq!(reference_mapped_scrgb_rgba16f_to_p010(&bytes, 2, 2, 16, 10), Err(error));
        }
    }

    #[test]
    fn composed_paper_white_change_does_not_scale_absolute_highlights() {
        let convert = |ui_white: u16| {
            let mut bytes = Vec::new();
            for _y in 0..2 {
                for sample in [ui_white, ui_white, 0x4a40, 0x4a40] {
                    push_texel(&mut bytes, [sample, sample, sample, 0x3c00]);
                }
            }
            reference_mapped_scrgb_rgba16f_to_p010(&bytes, 4, 2, 32, 10).unwrap()
        };
        // Input pixels are already composed in absolute scRGB units.
        let baseline = convert(0x3c00); // 80 nits
        let brighter = convert(0x4000); // 160 nits
        assert_eq!(baseline, [490, 490, 723, 723, 490, 490, 723, 723, 512, 512, 512, 512].map(|code| code << 6));
        assert_eq!(brighter, [551, 551, 723, 723, 551, 551, 723, 723, 512, 512, 512, 512].map(|code| code << 6));
    }
}
