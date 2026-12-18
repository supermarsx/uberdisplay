//! Offline scalar reference: Windows linear scRGB float → limited-range HDR10 P010.
//! The live capture, tone mapper, encoder and viewers do not call this module.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameError {
    InvalidLayout,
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
    if width == 0 || height == 0 || width > 8192 || height > 8192
        || width % 2 != 0 || height % 2 != 0 || stride < width
    {
        return Err(FrameError::InvalidLayout);
    }
    let required = (height - 1).checked_mul(stride).and_then(|row| row.checked_add(width))
        .ok_or(FrameError::InvalidLayout)?;
    if pixels.len() < required {
        return Err(FrameError::InvalidLayout);
    }
    let y_count = width * height;
    let mut output = vec![0; y_count + y_count / 2];
    for y in (0..height).step_by(2) {
        for x in (0..width).step_by(2) {
            let mut cb = 0.0;
            let mut cr = 0.0;
            for dy in 0..2 {
                for dx in 0..2 {
                    let (luma, u, v) = pixel(pixels[(y + dy) * stride + x + dx])?;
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
}
