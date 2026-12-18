// 8-bit SDR BGRA (sRGB assumed) → limited-range NV12 using BT.709 matrix coefficients.
pub(crate) fn bgra_to_nv12(bgra: &[u8], width: i32, height: i32) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    let mut y_plane = vec![0u8; w * h];
    let mut uv_plane = vec![0u8; w * h / 2];

    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) * 4;
            let b = bgra[idx] as i32;
            let g = bgra[idx + 1] as i32;
            let r = bgra[idx + 2] as i32;
            let y_val = clamp_u8(((11_966 * r + 40_254 * g + 4_064 * b + 32_768) >> 16) + 16);
            y_plane[y * w + x] = y_val;
        }
    }

    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let mut u_sum = 0i32;
            let mut v_sum = 0i32;
            for dy in 0..2 {
                for dx in 0..2 {
                    let idx = ((y + dy) * w + (x + dx)) * 4;
                    let b = bgra[idx] as i32;
                    let g = bgra[idx + 1] as i32;
                    let r = bgra[idx + 2] as i32;
                    let u_val = ((-6_596 * r - 22_189 * g + 28_784 * b + 32_768) >> 16) + 128;
                    let v_val = ((28_784 * r - 26_145 * g - 2_639 * b + 32_768) >> 16) + 128;
                    u_sum += u_val;
                    v_sum += v_val;
                }
            }
            let uv_index = (y / 2) * w + x;
            uv_plane[uv_index] = clamp_u8(u_sum / 4);
            uv_plane[uv_index + 1] = clamp_u8(v_sum / 4);
        }
    }

    let mut output = Vec::with_capacity(y_plane.len() + uv_plane.len());
    output.extend_from_slice(&y_plane);
    output.extend_from_slice(&uv_plane);
    output
}

fn clamp_u8(value: i32) -> u8 {
    value.clamp(0, 255) as u8
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn solid_reference_patches_match_limited_range_bt709() {
        let cases = [
            ([0, 0, 0, 0], [16, 128, 128]),
            ([1, 1, 1, 255], [17, 128, 128]),
            ([4, 4, 4, 255], [19, 128, 128]),
            ([255, 255, 255, 255], [235, 128, 128]),
            ([0, 0, 255, 255], [63, 102, 240]),
            ([0, 255, 0, 255], [173, 42, 26]),
            ([255, 0, 0, 255], [32, 240, 118]),
        ];
        for (bgra, [y, u, v]) in cases {
            assert_eq!(bgra_to_nv12(&bgra.repeat(4), 2, 2), [y, y, y, y, u, v]);
        }
    }

    #[test]
    fn mixed_quad_keeps_luma_order_and_averages_uv() {
        let b = [
            0, 0, 255, 0, 0, 255, 0, 1, 255, 0, 0, 2, 255, 255, 255, 3,
        ];
        assert_eq!(bgra_to_nv12(&b, 2, 2), [63, 173, 32, 235, 128, 128]);
    }
}
