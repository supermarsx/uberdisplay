//! Desktop capture for the video stream.
//!
//! `ScreenCapturer` owns one display and turns each new desktop frame into an NV12 picture of
//! the session's size. DXGI desktop duplication is the main path: it blocks until the desktop
//! actually changes, so the stream is driven by the display rather than by a timer. GDI is the
//! fallback for outputs duplication cannot serve. The mouse pointer is not part of the
//! duplicated image, so it is drawn in here.

/// A BGRA picture with a row pitch, as mapped from a texture or a DIB.
#[derive(Clone, Copy)]
pub struct BgraView<'a> {
    pub data: &'a [u8],
    /// Bytes from one row to the next (at least `width * 4`).
    pub pitch: usize,
    pub width: u32,
    pub height: u32,
}

impl BgraView<'_> {
    fn is_valid(&self) -> bool {
        let (w, h) = (self.width as usize, self.height as usize);
        w > 0 && h > 0 && self.pitch >= w * 4 && self.data.len() >= (h - 1) * self.pitch + w * 4
    }
}

/// What one pointer pixel does to the desktop pixel under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorPixel {
    Transparent,
    /// Straight-alpha blend of `[b, g, r]`.
    Blend([u8; 3], u8),
    /// XOR with `[b, g, r]` (inverting cursors such as the text beam).
    Xor([u8; 3]),
}

/// The mouse pointer, positioned in source-picture pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorOverlay {
    /// Top-left corner; may lie partly outside the picture.
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<CursorPixel>,
}

impl CursorOverlay {
    /// 32-bit colour pointer with an alpha channel.
    pub fn from_color(width: u32, height: u32, pitch: usize, data: &[u8]) -> Option<Self> {
        let (w, h) = (width as usize, height as usize);
        if w == 0 || h == 0 || pitch < w * 4 || data.len() < (h - 1) * pitch + w * 4 {
            return None;
        }
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let p = &data[y * pitch + x * 4..y * pitch + x * 4 + 4];
                pixels.push(if p[3] == 0 {
                    CursorPixel::Transparent
                } else {
                    CursorPixel::Blend([p[0], p[1], p[2]], p[3])
                });
            }
        }
        Some(Self { x: 0, y: 0, width, height, pixels })
    }

    /// 32-bit pointer whose alpha byte is a mask: 0 replaces the desktop pixel, 0xFF XORs it.
    pub fn from_masked_color(width: u32, height: u32, pitch: usize, data: &[u8]) -> Option<Self> {
        let (w, h) = (width as usize, height as usize);
        if w == 0 || h == 0 || pitch < w * 4 || data.len() < (h - 1) * pitch + w * 4 {
            return None;
        }
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let p = &data[y * pitch + x * 4..y * pitch + x * 4 + 4];
                let color = [p[0], p[1], p[2]];
                pixels.push(if p[3] == 0 {
                    CursorPixel::Blend(color, 255)
                } else if color == [0, 0, 0] {
                    CursorPixel::Transparent
                } else {
                    CursorPixel::Xor(color)
                });
            }
        }
        Some(Self { x: 0, y: 0, width, height, pixels })
    }

    /// 1-bit pointer: `full_height` rows hold an AND mask followed by an XOR mask.
    pub fn from_monochrome(
        width: u32,
        full_height: u32,
        pitch: usize,
        data: &[u8],
    ) -> Option<Self> {
        let (w, h) = (width as usize, (full_height / 2) as usize);
        if w == 0 || h == 0 || pitch * 8 < w || data.len() < pitch * h * 2 {
            return None;
        }
        let bit = |row: usize, x: usize| data[row * pitch + x / 8] & (0x80 >> (x % 8)) != 0;
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                pixels.push(match (bit(y, x), bit(y + h, x)) {
                    (false, false) => CursorPixel::Blend([0, 0, 0], 255),
                    (false, true) => CursorPixel::Blend([255, 255, 255], 255),
                    (true, false) => CursorPixel::Transparent,
                    (true, true) => CursorPixel::Xor([255, 255, 255]),
                });
            }
        }
        Some(Self { x: 0, y: 0, width, height: h as u32, pixels })
    }

    fn covers_row(&self, row: usize) -> bool {
        let row = row as i64;
        row >= self.y as i64 && row < self.y as i64 + self.height as i64
    }

    /// Draws the pointer's part of picture row `row` into `line` (one full BGRA row).
    fn draw_row(&self, row: usize, line: &mut [u8]) {
        let cursor_row = (row as i64 - self.y as i64) as usize;
        let pixels = &self.pixels[cursor_row * self.width as usize..][..self.width as usize];
        draw_pixels(pixels, self.x, line);
    }
}

/// Draws one row of pointer pixels into `line` (BGRA), the first at column `x`.
fn draw_pixels(pixels: &[CursorPixel], x: i32, line: &mut [u8]) {
    let line_width = (line.len() / 4) as i64;
    for (cx, pixel) in pixels.iter().enumerate() {
        let x = x as i64 + cx as i64;
        if x < 0 || x >= line_width {
            continue;
        }
        let dst = &mut line[x as usize * 4..x as usize * 4 + 3];
        match *pixel {
            CursorPixel::Transparent => {}
            CursorPixel::Blend(color, 255) => dst.copy_from_slice(&color),
            CursorPixel::Blend(color, alpha) => {
                let a = alpha as u32;
                for channel in 0..3 {
                    let mixed = color[channel] as u32 * a + dst[channel] as u32 * (255 - a);
                    dst[channel] = ((mixed + 127) / 255) as u8;
                }
            }
            CursorPixel::Xor(color) => {
                for channel in 0..3 {
                    dst[channel] ^= color[channel];
                }
            }
        }
    }
}

impl CursorOverlay {
    /// The pointer's rectangle cut to a picture of `width` x `height`: `(x, y, w, h)`, or
    /// `None` when it lies outside.
    pub fn visible_rect(&self, width: u32, height: u32) -> Option<(u32, u32, u32, u32)> {
        let left = self.x.max(0) as i64;
        let top = self.y.max(0) as i64;
        let right = (self.x as i64 + self.width as i64).min(width as i64);
        let bottom = (self.y as i64 + self.height as i64).min(height as i64);
        (right > left && bottom > top)
            .then(|| (left as u32, top as u32, (right - left) as u32, (bottom - top) as u32))
    }

    /// Draws the pointer over `patch`, tightly packed BGRA pixels of the picture rectangle
    /// `(x, y, w, h)` as `visible_rect` gives it.
    pub fn draw_into(&self, patch: &mut [u8], rect: (u32, u32, u32, u32)) {
        let (x, y, w, h) = rect;
        let row_len = w as usize * 4;
        if patch.len() < row_len * h as usize {
            return;
        }
        // Shift the pointer so that the patch's left edge is column 0.
        let shifted = Self { x: self.x - x as i32, pixels: Vec::new(), ..*self };
        for (index, line) in patch.chunks_exact_mut(row_len).take(h as usize).enumerate() {
            let row = y as usize + index;
            if !self.covers_row(row) {
                continue;
            }
            let cursor_row = (row as i64 - self.y as i64) as usize;
            let pixels = &self.pixels[cursor_row * self.width as usize..][..self.width as usize];
            draw_pixels(pixels, shifted.x, line);
        }
    }
}

/// Source row `row`, with the pointer drawn in when it crosses that row.
fn source_row<'a>(
    src: &BgraView<'a>,
    cursor: Option<&CursorOverlay>,
    row: usize,
    scratch: &'a mut Vec<u8>,
) -> &'a [u8] {
    let line = &src.data[row * src.pitch..row * src.pitch + src.width as usize * 4];
    match cursor {
        Some(cursor) if cursor.covers_row(row) => {
            scratch.clear();
            scratch.extend_from_slice(line);
            cursor.draw_row(row, scratch);
            scratch
        }
        _ => line,
    }
}

// BT.709, limited range, 8-bit fixed point.
#[inline(always)]
fn luma(b: i32, g: i32, r: i32) -> u8 {
    (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16) as u8
}

/// Luma of the BGRA pixel at `offset`, adding its channels to the running chroma sums.
#[inline(always)]
fn luma_and_sum(line: &[u8], offset: usize, sums: &mut [i32; 3]) -> u8 {
    let pixel = &line[offset..offset + 3];
    let (b, g, r) = (pixel[0] as i32, pixel[1] as i32, pixel[2] as i32);
    sums[0] += b;
    sums[1] += g;
    sums[2] += r;
    luma(b, g, r)
}

/// Chroma of four pixels whose channel sums are given.
#[inline(always)]
fn chroma(b4: i32, g4: i32, r4: i32) -> (u8, u8) {
    let u = ((-26 * r4 - 87 * g4 + 112 * b4 + 512) >> 10) + 128;
    let v = ((112 * r4 - 102 * g4 - 10 * b4 + 512) >> 10) + 128;
    (u.clamp(0, 255) as u8, v.clamp(0, 255) as u8)
}

struct ConvertJob<'a> {
    src: BgraView<'a>,
    cursor: Option<&'a CursorOverlay>,
    out_width: usize,
    out_height: usize,
    /// Byte offset into a source row for every output column.
    column_offsets: &'a [u32],
}

impl ConvertJob<'_> {
    fn source_row_for(&self, out_row: usize) -> usize {
        out_row * self.src.height as usize / self.out_height
    }

    /// Converts output rows `first_row..first_row + luma.len() / out_width` (an even count).
    fn run(&self, first_row: usize, luma_out: &mut [u8], chroma_out: &mut [u8]) {
        let w = self.out_width;
        let mut scratch_top = Vec::new();
        let mut scratch_bottom = Vec::new();
        for (pair, (luma_rows, chroma_row)) in luma_out
            .chunks_exact_mut(w * 2)
            .zip(chroma_out.chunks_exact_mut(w))
            .enumerate()
        {
            let out_row = first_row + pair * 2;
            let top = source_row(
                &self.src,
                self.cursor,
                self.source_row_for(out_row),
                &mut scratch_top,
            );
            let bottom = source_row(
                &self.src,
                self.cursor,
                self.source_row_for(out_row + 1),
                &mut scratch_bottom,
            );
            let (luma_top, luma_bottom) = luma_rows.split_at_mut(w);
            for x in (0..w).step_by(2) {
                let left = self.column_offsets[x] as usize;
                let right = self.column_offsets[x + 1] as usize;
                let mut sums = [0i32; 3];
                luma_top[x] = luma_and_sum(top, left, &mut sums);
                luma_top[x + 1] = luma_and_sum(top, right, &mut sums);
                luma_bottom[x] = luma_and_sum(bottom, left, &mut sums);
                luma_bottom[x + 1] = luma_and_sum(bottom, right, &mut sums);
                let (u, v) = chroma(sums[0], sums[1], sums[2]);
                chroma_row[x] = u;
                chroma_row[x + 1] = v;
            }
        }
    }
}

/// Converts (and, when the sizes differ, nearest-neighbour scales) a BGRA picture to NV12.
/// `out_width` and `out_height` must be even. The pointer, if given, is drawn in first.
pub fn bgra_to_nv12(
    src: BgraView<'_>,
    cursor: Option<&CursorOverlay>,
    out: &mut [u8],
    out_width: u32,
    out_height: u32,
    threads: usize,
) -> Result<(), String> {
    let (w, h) = (out_width as usize, out_height as usize);
    if w < 2 || h < 2 || w % 2 != 0 || h % 2 != 0 {
        return Err(format!("NV12 needs even dimensions, got {out_width}x{out_height}"));
    }
    if out.len() != w * h * 3 / 2 {
        return Err("NV12 buffer has the wrong size".to_string());
    }
    if !src.is_valid() {
        return Err("source picture is smaller than its dimensions".to_string());
    }

    let column_offsets: Vec<u32> = (0..w)
        .map(|x| (x * src.width as usize / w * 4) as u32)
        .collect();
    let job = ConvertJob {
        src,
        cursor,
        out_width: w,
        out_height: h,
        column_offsets: &column_offsets,
    };

    let (luma_plane, chroma_plane) = out.split_at_mut(w * h);
    let bands = threads.clamp(1, h / 2);
    if bands == 1 {
        job.run(0, luma_plane, chroma_plane);
        return Ok(());
    }
    // Whole row pairs per band, so every band owns complete chroma rows.
    let pairs_per_band = (h / 2).div_ceil(bands);
    std::thread::scope(|scope| {
        let job = &job;
        let mut first_row = 0;
        for (luma_band, chroma_band) in luma_plane
            .chunks_mut(pairs_per_band * 2 * w)
            .zip(chroma_plane.chunks_mut(pairs_per_band * w))
        {
            let rows = luma_band.len() / w;
            scope.spawn(move || job.run(first_row, luma_band, chroma_band));
            first_row += rows;
        }
    });
    Ok(())
}

/// Converts the part of `src` that `placement` names (its crop) into its place (its content
/// rectangle) in an NV12 frame of the placement's size; the rest of the frame is black.
/// `scratch` is reused between calls. This is the CPU fallback of the GPU scaler.
pub fn bgra_to_nv12_placed(
    src: BgraView<'_>,
    cursor: Option<&CursorOverlay>,
    placement: &crate::stream_geometry::Placement,
    out: &mut [u8],
    scratch: &mut Vec<u8>,
    threads: usize,
) -> Result<(), String> {
    let crop = placement.crop;
    let inside = crop.width > 0
        && crop.height > 0
        && crop.left + crop.width <= src.width
        && crop.top + crop.height <= src.height;
    if !inside || !src.is_valid() {
        return Err("the source rectangle lies outside the picture".to_string());
    }
    let start = crop.top as usize * src.pitch + crop.left as usize * 4;
    let view = BgraView { data: &src.data[start..], pitch: src.pitch, width: crop.width, height: crop.height };
    let moved = cursor.map(|cursor| CursorOverlay {
        x: cursor.x - crop.left as i32,
        y: cursor.y - crop.top as i32,
        ..cursor.clone()
    });
    let (fw, fh) = (placement.frame_width as usize, placement.frame_height as usize);
    if !placement.letterboxed {
        return bgra_to_nv12(view, moved.as_ref(), out, placement.frame_width, placement.frame_height, threads);
    }
    if out.len() != fw * fh * 3 / 2 {
        return Err("NV12 buffer has the wrong size".to_string());
    }
    // NV12 shares one chroma sample between 2x2 pixels: the content goes on even positions.
    let picture = placement.content;
    let (px, py) = ((picture.left & !1) as usize, (picture.top & !1) as usize);
    let pw = ((picture.width & !1).max(2) as usize).min(fw - px);
    let ph = ((picture.height & !1).max(2) as usize).min(fh - py);
    scratch.resize(pw * ph * 3 / 2, 0);
    bgra_to_nv12(view, moved.as_ref(), scratch, pw as u32, ph as u32, threads)?;
    let (luma, chroma) = out.split_at_mut(fw * fh);
    luma.fill(16);
    chroma.fill(128);
    for row in 0..ph {
        luma[(py + row) * fw + px..][..pw].copy_from_slice(&scratch[row * pw..][..pw]);
    }
    for row in 0..ph / 2 {
        chroma[(py / 2 + row) * fw + px..][..pw].copy_from_slice(&scratch[pw * ph + row * pw..][..pw]);
    }
    Ok(())
}

/// How many threads the colour conversion may use.
pub fn conversion_threads() -> usize {
    std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(4)
        .clamp(1, 8)
}

/// Result of one `ScreenCapturer::capture` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureStatus {
    /// `frame()` holds a picture that differs from the previous one.
    NewFrame,
    /// Nothing changed on the display; `frame()` still holds the previous picture.
    Unchanged,
}

#[derive(Debug, Clone, Default)]
pub struct CaptureStats {
    pub timeouts: u32,
    pub access_lost: u32,
    pub failures: u32,
    /// "DXGI" or "GDI".
    pub path: String,
    /// "1:1" or "WxH -> WxH".
    pub scale: String,
    /// Time the latest picture took to read back and convert, in milliseconds.
    pub convert_ms: f32,
}

/// A synthetic moving picture, for checking the encode and transport path without a display.
///
/// Every frame differs from the one before: a bright bar sweeps across a fixed gradient.
pub struct TestPattern {
    width: usize,
    height: usize,
    background: Vec<u8>,
    nv12: Vec<u8>,
    frame: u64,
    bar_x: usize,
    /// Draw the corner label and frame counter over the picture.
    labelled: bool,
}

/// 5x7 glyphs for the label: the digits, then `T` and `L`. One row per byte, bit 4 leftmost.
const LABEL_GLYPHS: [[u8; 7]; 12] = [
    [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
    [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
    [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
    [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
    [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
    [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
    [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
    [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
    [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
    [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
];
const GLYPH_T: usize = 10;
const GLYPH_L: usize = 11;
/// The label reads `TL 000000`: two letters, a gap, six counter digits.
const LABEL_CHARS: usize = 9;
const LABEL_DIGITS: usize = 6;

impl TestPattern {
    const BAR_WIDTH: usize = 32;
    const BAR_STEP: usize = 8;

    pub fn new(width: u32, height: u32) -> Result<Self, String> {
        if width < 64 || height < 16 || width % 2 != 0 || height % 2 != 0 {
            return Err(format!("test pattern needs an even size of at least 64x16, got {width}x{height}"));
        }
        let (w, h) = (width as usize, height as usize);
        let mut background = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                // Diagonal ramps with a coarse grid, so scaling and tearing are easy to see.
                let ramp = (x * 140 / w) + (y * 40 / h);
                let grid = if x % 128 < 2 || y % 128 < 2 { 30 } else { 0 };
                background[y * w + x] = (16 + ramp + grid).min(220) as u8;
            }
        }
        let mut nv12 = vec![128u8; w * h * 3 / 2];
        nv12[..w * h].copy_from_slice(&background);
        for (index, pair) in nv12[w * h..].chunks_exact_mut(2).enumerate() {
            let x = index % (w / 2);
            pair[0] = (96 + x * 64 / (w / 2)) as u8;
            pair[1] = (160 - x * 64 / (w / 2)) as u8;
        }
        let mut pattern =
            Self { width: w, height: h, background, nv12, frame: 0, bar_x: 0, labelled: false };
        pattern.draw_bar(235);
        Ok(pattern)
    }

    /// The same picture with `TL` and a six-digit frame counter in a dark box in the top left
    /// corner. The text reads correctly only the right way up and unmirrored, and the counter
    /// (frames since the stream started, wrapping at a million) differs between two photos.
    pub fn labelled(width: u32, height: u32) -> Result<Self, String> {
        let mut pattern = Self::new(width, height)?;
        pattern.labelled = true;
        // Grey under the label, so the text is black and white whatever the background tint.
        let (box_width, box_height) = pattern.label_box();
        let (w, h) = (pattern.width, pattern.height);
        for y in 0..box_height.div_ceil(2) {
            let row = w * h + y * w;
            pattern.nv12[row..row + (box_width + 1) / 2 * 2].fill(128);
        }
        pattern.draw_label();
        Ok(pattern)
    }

    /// Pixels per glyph cell: the label is about a seventh of the picture's height.
    fn label_scale(&self) -> usize {
        (self.height / 60).min(self.width / 64).max(1)
    }

    /// Size of the label's box in pixels; it sits in the top left corner.
    fn label_box(&self) -> (usize, usize) {
        let scale = self.label_scale();
        (
            ((LABEL_CHARS * 6 + 2) * scale).min(self.width),
            (9 * scale).min(self.height),
        )
    }

    /// Draws the label box with the current frame number. The whole box is repainted, so the
    /// bar passing underneath leaves nothing behind.
    fn draw_label(&mut self) {
        let scale = self.label_scale();
        let (box_width, box_height) = self.label_box();
        for y in 0..box_height {
            let row = y * self.width;
            self.nv12[row..row + box_width].fill(16);
        }
        let mut glyphs = [None; LABEL_CHARS];
        glyphs[0] = Some(GLYPH_T);
        glyphs[1] = Some(GLYPH_L);
        let mut counter = self.frame % 10u64.pow(LABEL_DIGITS as u32);
        for slot in (LABEL_CHARS - LABEL_DIGITS..LABEL_CHARS).rev() {
            glyphs[slot] = Some((counter % 10) as usize);
            counter /= 10;
        }
        for (index, glyph) in glyphs.iter().enumerate() {
            let Some(glyph) = glyph else { continue };
            let left = (1 + index * 6) * scale;
            for (line, bits) in LABEL_GLYPHS[*glyph].iter().enumerate() {
                for column in 0..5 {
                    if bits & (0x10 >> column) == 0 {
                        continue;
                    }
                    let x = left + column * scale;
                    for y in (1 + line) * scale..(2 + line) * scale {
                        if y >= box_height || x + scale > box_width {
                            continue;
                        }
                        let row = y * self.width;
                        self.nv12[row + x..row + x + scale].fill(235);
                    }
                }
            }
        }
    }

    fn draw_bar(&mut self, value: u8) {
        let end = (self.bar_x + Self::BAR_WIDTH).min(self.width);
        for y in 0..self.height {
            let row = y * self.width;
            self.nv12[row + self.bar_x..row + end].fill(value);
        }
    }

    /// Moves on to the next frame.
    pub fn advance(&mut self) {
        let end = (self.bar_x + Self::BAR_WIDTH).min(self.width);
        for y in 0..self.height {
            let row = y * self.width;
            self.nv12[row + self.bar_x..row + end]
                .copy_from_slice(&self.background[row + self.bar_x..row + end]);
        }
        self.frame += 1;
        self.bar_x = (self.frame as usize * Self::BAR_STEP) % (self.width - Self::BAR_WIDTH);
        self.draw_bar(235);
        if self.labelled {
            self.draw_label();
        }
    }

    /// Fills a quarter-height band with fresh noise, which makes the frame hard to predict
    /// from the previous one. Used to time encoders on something busier than a moving bar.
    pub fn scramble_band(&mut self) {
        let mut state = self.frame.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let rows = self.height / 4;
        let start = rows * self.width;
        for chunk in self.nv12[start..start + rows * self.width].chunks_mut(8) {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let bytes = state.to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
    }

    pub fn frame(&self) -> &[u8] {
        &self.nv12
    }
}

/// One display the host can capture.
#[derive(Debug, Clone)]
pub struct OutputInfo {
    /// Device name such as `\\.\DISPLAY1`; this is the session's display target id.
    pub name: String,
    pub adapter: String,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
    pub primary: bool,
    pub rotated: bool,
}

#[cfg(windows)]
pub use imp::{list_outputs, ScreenCapturer};
#[cfg(windows)]
pub(crate) use imp::{current_mode, grab_display, open_output};

#[cfg(not(windows))]
pub fn list_outputs() -> Vec<OutputInfo> {
    Vec::new()
}

#[cfg(not(windows))]
pub struct ScreenCapturer;

#[cfg(not(windows))]
impl ScreenCapturer {
    pub fn new(_target_id: Option<&str>, _width: u32, _height: u32) -> Result<Self, String> {
        Err("Capture not supported on this platform".to_string())
    }

    pub fn capture(&mut self, _timeout_ms: u32) -> Result<CaptureStatus, String> {
        Err("Capture not supported on this platform".to_string())
    }

    pub fn reconvert(&mut self) -> Result<(), String> {
        Err("Capture not supported on this platform".to_string())
    }

    pub fn has_frame(&self) -> bool {
        false
    }

    pub fn frame(&self) -> &[u8] {
        &[]
    }

    pub fn refresh_hz(&self) -> u32 {
        0
    }

    pub fn source_size(&self) -> (u32, u32) {
        (0, 0)
    }

    pub fn stats(&self) -> CaptureStats {
        CaptureStats::default()
    }
}

#[cfg(windows)]
mod imp {
    use std::mem::size_of;

    use windows::core::{Interface, PCWSTR};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
        D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED,
        DXGI_SAMPLE_DESC,
    };
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput1,
        IDXGIOutputDuplication, IDXGIResource, DXGI_ADAPTER_DESC1, DXGI_ERROR_ACCESS_LOST,
        DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_DESC, DXGI_OUTDUPL_FRAME_INFO,
        DXGI_OUTDUPL_POINTER_SHAPE_INFO, DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR,
        DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR, DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME,
        DXGI_OUTPUT_DESC,
    };
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, CreateDCW, DeleteDC, DeleteObject,
        EnumDisplaySettingsExW, GetDC, GetDIBits, ReleaseDC, SelectObject, SetStretchBltMode,
        StretchBlt, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DEVMODEW, DIB_RGB_COLORS,
        ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_FLAGS, HALFTONE, SRCCOPY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    use super::{
        bgra_to_nv12, conversion_threads, BgraView, CaptureStats, CaptureStatus, CursorOverlay,
        OutputInfo,
    };

    /// Failed DXGI reopen attempts before the capturer settles for GDI.
    const REOPEN_ATTEMPTS_BEFORE_GDI: u32 = 20;

    fn hr(context: &str, err: windows::core::Error) -> String {
        format!("{context} failed: 0x{:08x}", err.code().0 as u32)
    }

    fn to_wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn utf16_to_string(buffer: &[u16]) -> String {
        let len = buffer.iter().position(|&ch| ch == 0).unwrap_or(buffer.len());
        String::from_utf16_lossy(&buffer[..len])
    }

    /// `(width, height, refresh_hz)` of a display's current mode; `None` name is the primary.
    fn display_mode(display_id: Option<&str>) -> Option<(u32, u32, u32)> {
        let name_wide = display_id.map(to_wide);
        let name = name_wide
            .as_ref()
            .map(|wide| PCWSTR::from_raw(wide.as_ptr()))
            .unwrap_or(PCWSTR::null());
        let mut devmode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let ok = unsafe {
            EnumDisplaySettingsExW(
                name,
                ENUM_CURRENT_SETTINGS,
                &mut devmode,
                ENUM_DISPLAY_SETTINGS_FLAGS(0),
            )
        };
        ok.as_bool().then_some((
            devmode.dmPelsWidth,
            devmode.dmPelsHeight,
            devmode.dmDisplayFrequency,
        ))
    }

    struct FoundOutput {
        adapter: IDXGIAdapter1,
        output: IDXGIOutput,
        info: OutputInfo,
    }

    fn enumerate_outputs() -> Result<Vec<FoundOutput>, String> {
        let factory: IDXGIFactory1 =
            unsafe { CreateDXGIFactory1() }.map_err(|err| hr("CreateDXGIFactory1", err))?;
        let mut found = Vec::new();
        let mut adapter_index = 0;
        // A display can hang off any adapter (hybrid laptops, virtual display drivers), and it
        // can only be duplicated by a device created on that adapter.
        while let Ok(adapter) = unsafe { factory.EnumAdapters1(adapter_index) } {
            adapter_index += 1;
            let mut adapter_desc = DXGI_ADAPTER_DESC1::default();
            let adapter_name = match unsafe { adapter.GetDesc1(&mut adapter_desc) } {
                Ok(()) => utf16_to_string(&adapter_desc.Description),
                Err(_) => String::new(),
            };
            let mut output_index = 0;
            while let Ok(output) = unsafe { adapter.EnumOutputs(output_index) } {
                output_index += 1;
                let mut desc = DXGI_OUTPUT_DESC::default();
                if unsafe { output.GetDesc(&mut desc) }.is_err()
                    || !desc.AttachedToDesktop.as_bool()
                {
                    continue;
                }
                let name = utf16_to_string(&desc.DeviceName);
                let rect = desc.DesktopCoordinates;
                let refresh_hz = display_mode(Some(&name)).map(|mode| mode.2).unwrap_or(0);
                found.push(FoundOutput {
                    adapter: adapter.clone(),
                    output,
                    info: OutputInfo {
                        name,
                        adapter: adapter_name.clone(),
                        width: (rect.right - rect.left).max(0) as u32,
                        height: (rect.bottom - rect.top).max(0) as u32,
                        refresh_hz,
                        primary: rect.left == 0 && rect.top == 0,
                        rotated: desc.Rotation != DXGI_MODE_ROTATION_IDENTITY
                            && desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED,
                    },
                });
            }
        }
        Ok(found)
    }

    /// The adapter and output of a display, for a capture that keeps frames on the GPU.
    pub(crate) fn open_output(
        target_id: Option<&str>,
    ) -> Result<(IDXGIAdapter1, IDXGIOutput, OutputInfo), String> {
        find_output(target_id).map(|found| (found.adapter, found.output, found.info))
    }

    /// Size and refresh rate of a display's current mode.
    pub(crate) fn current_mode(target_id: Option<&str>) -> Option<(u32, u32, u32)> {
        display_mode(target_id)
    }

    /// Copies a display through GDI into top-down BGRA of the given size.
    pub(crate) fn grab_display(
        target_id: Option<&str>,
        width: u32,
        height: u32,
        buffer: &mut Vec<u8>,
    ) -> Result<(), String> {
        capture_bgra_gdi(width as i32, height as i32, target_id, buffer)
    }

    /// Every display attached to the desktop.
    pub fn list_outputs() -> Vec<OutputInfo> {
        enumerate_outputs()
            .map(|found| found.into_iter().map(|output| output.info).collect())
            .unwrap_or_default()
    }

    fn find_output(target_id: Option<&str>) -> Result<FoundOutput, String> {
        let mut outputs = enumerate_outputs()?;
        let position = match target_id {
            Some(target) => outputs
                .iter()
                .position(|output| output.info.name.eq_ignore_ascii_case(target))
                .ok_or_else(|| format!("display {target} is not attached to the desktop"))?,
            None => outputs
                .iter()
                .position(|output| output.info.primary)
                .or(if outputs.is_empty() { None } else { Some(0) })
                .ok_or_else(|| "no display is attached to the desktop".to_string())?,
        };
        Ok(outputs.swap_remove(position))
    }

    #[derive(Default)]
    struct PointerState {
        visible: bool,
        x: i32,
        y: i32,
        shape: Option<CursorOverlay>,
    }

    impl PointerState {
        fn overlay(&self) -> Option<CursorOverlay> {
            if !self.visible {
                return None;
            }
            let mut overlay = self.shape.clone()?;
            overlay.x = self.x;
            overlay.y = self.y;
            Some(overlay)
        }
    }

    struct DxgiState {
        #[allow(dead_code)]
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        duplication: IDXGIOutputDuplication,
        staging: ID3D11Texture2D,
        width: u32,
        height: u32,
        refresh_hz: u32,
        pointer: PointerState,
        /// The staging texture holds a desktop image.
        has_image: bool,
        shape_buffer: Vec<u8>,
    }

    enum Acquired {
        Timeout,
        /// The desktop image or the pointer over it changed.
        Changed,
        /// A frame arrived that changes nothing on this output.
        Nothing,
    }

    impl DxgiState {
        fn open(target_id: Option<&str>) -> Result<Self, String> {
            let found = find_output(target_id)?;
            if found.info.rotated {
                return Err("rotated outputs are captured through GDI".to_string());
            }
            let mut device: Option<ID3D11Device> = None;
            let mut context: Option<ID3D11DeviceContext> = None;
            unsafe {
                D3D11CreateDevice(
                    &found.adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    None,
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut context),
                )
            }
            .map_err(|err| hr("D3D11CreateDevice", err))?;
            let device = device.ok_or_else(|| "D3D11 device unavailable".to_string())?;
            let context = context.ok_or_else(|| "D3D11 context unavailable".to_string())?;

            let output1: IDXGIOutput1 = found
                .output
                .cast()
                .map_err(|err| hr("IDXGIOutput1", err))?;
            let duplication = unsafe { output1.DuplicateOutput(&device) }
                .map_err(|err| hr("DuplicateOutput", err))?;
            let mut desc = DXGI_OUTDUPL_DESC::default();
            unsafe { duplication.GetDesc(&mut desc) };
            let (width, height) = (desc.ModeDesc.Width, desc.ModeDesc.Height);
            if width == 0 || height == 0 {
                return Err("duplicated output has no size".to_string());
            }
            let rate = desc.ModeDesc.RefreshRate;
            let refresh_hz = if rate.Denominator > 0 {
                ((rate.Numerator as f64 / rate.Denominator as f64).round() as u32).max(1)
            } else {
                found.info.refresh_hz
            };

            let staging_desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut staging: Option<ID3D11Texture2D> = None;
            unsafe { device.CreateTexture2D(&staging_desc, None, Some(&mut staging)) }
                .map_err(|err| hr("CreateTexture2D", err))?;
            let staging = staging.ok_or_else(|| "staging texture unavailable".to_string())?;

            Ok(Self {
                device,
                context,
                duplication,
                staging,
                width,
                height,
                refresh_hz,
                pointer: PointerState::default(),
                has_image: false,
                shape_buffer: Vec::new(),
            })
        }

        fn read_pointer_shape(&mut self, size: u32) {
            self.shape_buffer.resize(size as usize, 0);
            let mut required = 0u32;
            let mut info = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();
            let ok = unsafe {
                self.duplication.GetFramePointerShape(
                    size,
                    self.shape_buffer.as_mut_ptr() as *mut _,
                    &mut required,
                    &mut info,
                )
            }
            .is_ok();
            if !ok {
                return;
            }
            let pitch = info.Pitch as usize;
            let data = &self.shape_buffer;
            let kind = info.Type as i32;
            self.pointer.shape = if kind == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR.0 {
                CursorOverlay::from_color(info.Width, info.Height, pitch, data)
            } else if kind == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR.0 {
                CursorOverlay::from_masked_color(info.Width, info.Height, pitch, data)
            } else if kind == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME.0 {
                CursorOverlay::from_monochrome(info.Width, info.Height, pitch, data)
            } else {
                None
            };
        }

        fn acquire(&mut self, timeout_ms: u32) -> windows::core::Result<Acquired> {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            match unsafe {
                self.duplication
                    .AcquireNextFrame(timeout_ms, &mut info, &mut resource)
            } {
                Ok(()) => {}
                Err(err) if err.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(Acquired::Timeout),
                Err(err) => return Err(err),
            }

            let mut changed = false;
            if info.LastMouseUpdateTime != 0 {
                let position = info.PointerPosition;
                let visible = position.Visible.as_bool();
                let moved = visible
                    && (position.Position.x != self.pointer.x
                        || position.Position.y != self.pointer.y);
                if visible != self.pointer.visible || moved {
                    changed = true;
                }
                self.pointer.visible = visible;
                if visible {
                    self.pointer.x = position.Position.x;
                    self.pointer.y = position.Position.y;
                }
            }
            if info.PointerShapeBufferSize > 0 {
                self.read_pointer_shape(info.PointerShapeBufferSize);
                changed |= self.pointer.visible;
            }

            let image_updated = info.LastPresentTime != 0 || !self.has_image;
            let mut copy_error = None;
            if image_updated {
                match resource.as_ref().map(|resource| resource.cast::<ID3D11Texture2D>()) {
                    Some(Ok(texture)) => {
                        unsafe { self.context.CopyResource(&self.staging, &texture) };
                        self.has_image = true;
                        changed = true;
                    }
                    Some(Err(err)) => copy_error = Some(err),
                    None => {}
                }
            }
            drop(resource);
            unsafe {
                let _ = self.duplication.ReleaseFrame();
            }
            if let Some(err) = copy_error {
                return Err(err);
            }
            Ok(if changed && self.has_image {
                Acquired::Changed
            } else {
                Acquired::Nothing
            })
        }

        /// Converts the held desktop image, with the pointer, into `out`.
        fn convert(
            &self,
            out: &mut [u8],
            out_width: u32,
            out_height: u32,
            threads: usize,
        ) -> Result<(), String> {
            if !self.has_image {
                return Err("no desktop image has been captured yet".to_string());
            }
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                self.context
                    .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            }
            .map_err(|err| hr("mapping the desktop image", err))?;
            let pitch = mapped.RowPitch as usize;
            let len = (self.height as usize - 1) * pitch + self.width as usize * 4;
            let result = if mapped.pData.is_null() || pitch < self.width as usize * 4 {
                Err("desktop image mapping is unusable".to_string())
            } else {
                let data = unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, len) };
                let view = BgraView {
                    data,
                    pitch,
                    width: self.width,
                    height: self.height,
                };
                let overlay = self.pointer.overlay();
                bgra_to_nv12(view, overlay.as_ref(), out, out_width, out_height, threads)
            };
            unsafe { self.context.Unmap(&self.staging, 0) };
            result
        }
    }

    struct GdiState {
        target_id: Option<String>,
        previous: Vec<u8>,
        current: Vec<u8>,
        refresh_hz: u32,
        source: (u32, u32),
    }

    impl GdiState {
        fn open(target_id: Option<&str>) -> Self {
            let mode = display_mode(target_id);
            Self {
                target_id: target_id.map(str::to_string),
                previous: Vec::new(),
                current: Vec::new(),
                refresh_hz: mode.map(|mode| mode.2).unwrap_or(60),
                source: mode.map(|mode| (mode.0, mode.1)).unwrap_or((0, 0)),
            }
        }
    }

    /// Grabs the display, scaled to `width` x `height`, as top-down BGRA.
    fn capture_bgra_gdi(
        width: i32,
        height: i32,
        target_id: Option<&str>,
        buffer: &mut Vec<u8>,
    ) -> Result<(), String> {
        let hwnd = HWND(0);
        let screen_dc = if let Some(name) = target_id {
            let driver_wide = to_wide("DISPLAY");
            let name_wide = to_wide(name);
            unsafe {
                CreateDCW(
                    PCWSTR::from_raw(driver_wide.as_ptr()),
                    PCWSTR::from_raw(name_wide.as_ptr()),
                    PCWSTR::null(),
                    None,
                )
            }
        } else {
            unsafe { GetDC(hwnd) }
        };
        if screen_dc.0 == 0 {
            return Err("GetDC failed".to_string());
        }
        let release_screen = |dc| unsafe {
            if target_id.is_some() {
                let _ = DeleteDC(dc);
            } else {
                ReleaseDC(hwnd, dc);
            }
        };
        let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
        if mem_dc.0 == 0 {
            release_screen(screen_dc);
            return Err("CreateCompatibleDC failed".to_string());
        }
        let bitmap = unsafe { CreateCompatibleBitmap(screen_dc, width, height) };
        if bitmap.0 == 0 {
            unsafe {
                let _ = DeleteDC(mem_dc);
            }
            release_screen(screen_dc);
            return Err("CreateCompatibleBitmap failed".to_string());
        }

        let old = unsafe { SelectObject(mem_dc, bitmap) };
        let (screen_width, screen_height) = display_mode(target_id)
            .map(|mode| (mode.0 as i32, mode.1 as i32))
            .unwrap_or_else(|| unsafe {
                (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN))
            });
        let blit_ok = if screen_width == width && screen_height == height {
            unsafe { BitBlt(mem_dc, 0, 0, width, height, screen_dc, 0, 0, SRCCOPY) }.is_ok()
        } else {
            unsafe {
                let _ = SetStretchBltMode(mem_dc, HALFTONE);
                StretchBlt(
                    mem_dc,
                    0,
                    0,
                    width,
                    height,
                    screen_dc,
                    0,
                    0,
                    screen_width,
                    screen_height,
                    SRCCOPY,
                )
            }
            .as_bool()
        };

        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        buffer.resize(width as usize * height as usize * 4, 0);
        let rows = unsafe {
            GetDIBits(
                mem_dc,
                bitmap,
                0,
                height as u32,
                Some(buffer.as_mut_ptr() as *mut _),
                &mut info,
                DIB_RGB_COLORS,
            )
        };
        unsafe {
            SelectObject(mem_dc, old);
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(mem_dc);
        }
        release_screen(screen_dc);

        if blit_ok && rows > 0 {
            Ok(())
        } else {
            Err("GDI screen copy failed".to_string())
        }
    }

    enum Backend {
        Dxgi(DxgiState),
        Gdi(GdiState),
        /// Duplication was lost (mode change, secure desktop); reopened on the next capture.
        Lost { attempts: u32 },
    }

    /// Captures one display into NV12 pictures of a fixed size.
    ///
    /// Holds COM objects, so it has to be created and used on the same thread.
    pub struct ScreenCapturer {
        backend: Backend,
        target_id: Option<String>,
        out_width: u32,
        out_height: u32,
        nv12: Vec<u8>,
        has_frame: bool,
        threads: usize,
        stats: CaptureStats,
    }

    impl ScreenCapturer {
        /// `target_id` is a display device name (`\\.\DISPLAY1`); `None` is the primary display.
        pub fn new(target_id: Option<&str>, width: u32, height: u32) -> Result<Self, String> {
            if width < 2 || height < 2 || width % 2 != 0 || height % 2 != 0 {
                return Err(format!("capture needs even dimensions, got {width}x{height}"));
            }
            let backend = match DxgiState::open(target_id) {
                Ok(state) => Backend::Dxgi(state),
                Err(_) => Backend::Gdi(GdiState::open(target_id)),
            };
            let mut capturer = Self {
                backend,
                target_id: target_id.map(str::to_string),
                out_width: width,
                out_height: height,
                nv12: vec![0; width as usize * height as usize * 3 / 2],
                has_frame: false,
                threads: conversion_threads(),
                stats: CaptureStats::default(),
            };
            capturer.describe();
            Ok(capturer)
        }

        fn describe(&mut self) {
            let (path, source) = match &self.backend {
                Backend::Dxgi(state) => ("DXGI", (state.width, state.height)),
                Backend::Gdi(state) => ("GDI", state.source),
                Backend::Lost { .. } => return,
            };
            self.stats.path = path.to_string();
            self.stats.scale = if source == (self.out_width, self.out_height) {
                "1:1".to_string()
            } else {
                format!(
                    "{}x{} -> {}x{}",
                    source.0, source.1, self.out_width, self.out_height
                )
            };
        }

        /// Waits up to `timeout_ms` for the display to change.
        ///
        /// An error is transient unless it keeps coming back: the capturer reopens the display
        /// on the next call.
        pub fn capture(&mut self, timeout_ms: u32) -> Result<CaptureStatus, String> {
            if let Backend::Lost { attempts } = self.backend {
                match DxgiState::open(self.target_id.as_deref()) {
                    Ok(state) => self.backend = Backend::Dxgi(state),
                    Err(err) if attempts + 1 >= REOPEN_ATTEMPTS_BEFORE_GDI => {
                        let _ = err;
                        self.backend = Backend::Gdi(GdiState::open(self.target_id.as_deref()));
                    }
                    Err(err) => {
                        self.backend = Backend::Lost { attempts: attempts + 1 };
                        self.stats.failures = self.stats.failures.saturating_add(1);
                        return Err(format!("display is not capturable right now: {err}"));
                    }
                }
                self.describe();
            }

            let (out_width, out_height, threads) = (self.out_width, self.out_height, self.threads);
            match &mut self.backend {
                Backend::Dxgi(state) => match state.acquire(timeout_ms) {
                    Ok(Acquired::Timeout) => {
                        self.stats.timeouts = self.stats.timeouts.saturating_add(1);
                        Ok(CaptureStatus::Unchanged)
                    }
                    Ok(Acquired::Nothing) => Ok(CaptureStatus::Unchanged),
                    Ok(Acquired::Changed) => {
                        let started = std::time::Instant::now();
                        state.convert(&mut self.nv12, out_width, out_height, threads)?;
                        self.stats.convert_ms = started.elapsed().as_secs_f32() * 1000.0;
                        self.has_frame = true;
                        Ok(CaptureStatus::NewFrame)
                    }
                    Err(err) => {
                        if err.code() == DXGI_ERROR_ACCESS_LOST {
                            self.stats.access_lost = self.stats.access_lost.saturating_add(1);
                        } else {
                            self.stats.failures = self.stats.failures.saturating_add(1);
                        }
                        self.backend = Backend::Lost { attempts: 0 };
                        Err(hr("AcquireNextFrame", err))
                    }
                },
                Backend::Gdi(state) => {
                    let started = std::time::Instant::now();
                    std::mem::swap(&mut state.previous, &mut state.current);
                    if let Err(err) = capture_bgra_gdi(
                        out_width as i32,
                        out_height as i32,
                        state.target_id.as_deref(),
                        &mut state.current,
                    ) {
                        self.stats.failures = self.stats.failures.saturating_add(1);
                        return Err(err);
                    }
                    if self.has_frame && state.current == state.previous {
                        return Ok(CaptureStatus::Unchanged);
                    }
                    let view = BgraView {
                        data: &state.current,
                        pitch: out_width as usize * 4,
                        width: out_width,
                        height: out_height,
                    };
                    bgra_to_nv12(view, None, &mut self.nv12, out_width, out_height, threads)?;
                    self.stats.convert_ms = started.elapsed().as_secs_f32() * 1000.0;
                    self.has_frame = true;
                    Ok(CaptureStatus::NewFrame)
                }
                Backend::Lost { .. } => Err("display is not capturable right now".to_string()),
            }
        }

        /// Converts the held desktop image again. Only useful for measuring the conversion.
        pub fn reconvert(&mut self) -> Result<(), String> {
            let (out_width, out_height, threads) = (self.out_width, self.out_height, self.threads);
            match &self.backend {
                Backend::Dxgi(state) => {
                    state.convert(&mut self.nv12, out_width, out_height, threads)
                }
                Backend::Gdi(state) if !state.current.is_empty() => {
                    let view = BgraView {
                        data: &state.current,
                        pitch: out_width as usize * 4,
                        width: out_width,
                        height: out_height,
                    };
                    bgra_to_nv12(view, None, &mut self.nv12, out_width, out_height, threads)
                }
                _ => Err("no desktop image has been captured yet".to_string()),
            }
        }

        /// True once `frame()` holds a real picture.
        pub fn has_frame(&self) -> bool {
            self.has_frame
        }

        /// The latest NV12 picture (`width * height * 3 / 2` bytes).
        pub fn frame(&self) -> &[u8] {
            &self.nv12
        }

        /// Refresh rate of the captured display; new frames cannot arrive faster than this.
        pub fn refresh_hz(&self) -> u32 {
            match &self.backend {
                Backend::Dxgi(state) => state.refresh_hz,
                Backend::Gdi(state) => state.refresh_hz,
                Backend::Lost { .. } => 0,
            }
        }

        /// Size of the captured display in pixels.
        pub fn source_size(&self) -> (u32, u32) {
            match &self.backend {
                Backend::Dxgi(state) => (state.width, state.height),
                Backend::Gdi(state) => state.source,
                Backend::Lost { .. } => (0, 0),
            }
        }

        pub fn stats(&self) -> CaptureStats {
            self.stats.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, bgr: [u8; 3]) -> Vec<u8> {
        let mut data = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            data.extend_from_slice(&[bgr[0], bgr[1], bgr[2], 255]);
        }
        data
    }

    fn view(data: &[u8], width: u32, height: u32) -> BgraView<'_> {
        BgraView { data, pitch: width as usize * 4, width, height }
    }

    fn convert(data: &[u8], width: u32, height: u32, out_w: u32, out_h: u32) -> Vec<u8> {
        let mut out = vec![0u8; (out_w * out_h * 3 / 2) as usize];
        bgra_to_nv12(view(data, width, height), None, &mut out, out_w, out_h, 1).unwrap();
        out
    }

    #[test]
    fn converts_reference_colours_to_limited_range_bt709() {
        for (bgr, expected) in [
            ([0u8, 0, 0], (16u8, 128u8, 128u8)),
            ([255, 255, 255], (235, 128, 128)),
            ([0, 0, 255], (63, 102, 240)),
            ([0, 255, 0], (172, 41, 26)),
            ([255, 0, 0], (32, 240, 118)),
        ] {
            let out = convert(&solid(4, 4, bgr), 4, 4, 4, 4);
            let (y, u, v) = (out[0] as i32, out[16] as i32, out[17] as i32);
            assert!((y - expected.0 as i32).abs() <= 1, "{bgr:?} luma {y}");
            assert!((u - expected.1 as i32).abs() <= 1, "{bgr:?} u {u}");
            assert!((v - expected.2 as i32).abs() <= 1, "{bgr:?} v {v}");
            assert!(out[..16].iter().all(|&value| value == out[0]));
        }
    }

    #[test]
    fn honours_row_pitch_padding() {
        let (width, height, pitch) = (4u32, 2u32, 24usize);
        let mut data = vec![0xEEu8; pitch * height as usize];
        for y in 0..height as usize {
            for x in 0..width as usize {
                data[y * pitch + x * 4..y * pitch + x * 4 + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
        let mut out = vec![0u8; 12];
        bgra_to_nv12(BgraView { data: &data, pitch, width, height }, None, &mut out, 4, 2, 1)
            .unwrap();
        assert!(out[..8].iter().all(|&value| value == 16), "padding must not leak in");
    }

    #[test]
    fn scales_down_keeping_the_layout() {
        // Left half black, right half white, 8x4 -> 4x2.
        let mut data = solid(8, 4, [0, 0, 0]);
        for y in 0..4usize {
            for x in 4..8usize {
                data[(y * 8 + x) * 4..(y * 8 + x) * 4 + 3].copy_from_slice(&[255, 255, 255]);
            }
        }
        let out = convert(&data, 8, 4, 4, 2);
        assert_eq!(&out[..4], &[16, 16, 235, 235]);
        assert_eq!(&out[4..8], &[16, 16, 235, 235]);
    }

    #[test]
    fn threaded_conversion_matches_single_threaded() {
        let (width, height) = (64u32, 38u32);
        let data: Vec<u8> = (0..width * height * 4).map(|i| (i * 7 % 251) as u8).collect();
        let single = convert(&data, width, height, 48, 26);
        for threads in [2, 3, 8, 64] {
            let mut out = vec![0u8; single.len()];
            bgra_to_nv12(view(&data, width, height), None, &mut out, 48, 26, threads).unwrap();
            assert_eq!(out, single, "{threads} threads");
        }
    }

    #[test]
    fn rejects_odd_sizes_and_short_buffers() {
        let data = solid(4, 4, [0, 0, 0]);
        let mut out = vec![0u8; 24];
        assert!(bgra_to_nv12(view(&data, 4, 4), None, &mut out, 3, 4, 1).is_err());
        assert!(bgra_to_nv12(view(&data, 4, 4), None, &mut out[..10], 4, 4, 1).is_err());
        assert!(bgra_to_nv12(view(&data[..20], 4, 4), None, &mut out, 4, 4, 1).is_err());
    }

    #[test]
    fn draws_the_pointer_and_clips_it_at_the_edges() {
        let data = solid(8, 8, [0, 0, 0]);
        let white = [255u8, 255, 255, 255];
        let shape: Vec<u8> = white.iter().copied().cycle().take(4 * 4 * 4).collect();
        let mut cursor = CursorOverlay::from_color(4, 4, 16, &shape).unwrap();

        cursor.x = 2;
        cursor.y = 2;
        let mut out = vec![0u8; 96];
        bgra_to_nv12(view(&data, 8, 8), Some(&cursor), &mut out, 8, 8, 2).unwrap();
        for y in 0..8usize {
            for x in 0..8usize {
                let inside = (2..6).contains(&x) && (2..6).contains(&y);
                assert_eq!(out[y * 8 + x], if inside { 235 } else { 16 }, "({x},{y})");
            }
        }

        // Hanging off the top-left corner: only the overlapping quarter is drawn.
        cursor.x = -2;
        cursor.y = -2;
        bgra_to_nv12(view(&data, 8, 8), Some(&cursor), &mut out, 8, 8, 1).unwrap();
        assert_eq!(out[0], 235);
        assert_eq!(out[8 + 1], 235);
        assert_eq!(out[2], 16);
        assert_eq!(out[2 * 8], 16);

        // Entirely off screen: nothing changes and nothing panics.
        cursor.x = 100;
        cursor.y = -50;
        bgra_to_nv12(view(&data, 8, 8), Some(&cursor), &mut out, 8, 8, 1).unwrap();
        assert!(out[..64].iter().all(|&value| value == 16));
    }

    #[test]
    fn decodes_pointer_shape_formats() {
        // Colour: alpha 0 is transparent, anything else blends.
        let color = CursorOverlay::from_color(2, 1, 8, &[1, 2, 3, 0, 4, 5, 6, 128]).unwrap();
        assert_eq!(
            color.pixels,
            vec![CursorPixel::Transparent, CursorPixel::Blend([4, 5, 6], 128)]
        );

        // Masked colour: mask 0 replaces, mask 0xFF XORs (and XOR with black is a no-op).
        let masked = CursorOverlay::from_masked_color(
            3,
            1,
            12,
            &[9, 9, 9, 0, 255, 255, 255, 255, 0, 0, 0, 255],
        )
        .unwrap();
        assert_eq!(
            masked.pixels,
            vec![
                CursorPixel::Blend([9, 9, 9], 255),
                CursorPixel::Xor([255, 255, 255]),
                CursorPixel::Transparent,
            ]
        );

        // Monochrome: AND row 0b0011_0000 then XOR row 0b0101_0000, four pixels wide.
        let mono = CursorOverlay::from_monochrome(4, 2, 1, &[0b0011_0000, 0b0101_0000]).unwrap();
        assert_eq!(mono.height, 1);
        assert_eq!(
            mono.pixels,
            vec![
                CursorPixel::Blend([0, 0, 0], 255),
                CursorPixel::Blend([255, 255, 255], 255),
                CursorPixel::Transparent,
                CursorPixel::Xor([255, 255, 255]),
            ]
        );

        assert!(CursorOverlay::from_color(2, 2, 8, &[0; 8]).is_none(), "short buffer");
    }

    #[test]
    fn test_pattern_changes_every_frame_and_keeps_its_size() {
        let mut pattern = TestPattern::new(256, 64).unwrap();
        assert_eq!(pattern.frame().len(), 256 * 64 * 3 / 2);
        let mut previous = pattern.frame().to_vec();
        for _ in 0..40 {
            pattern.advance();
            assert_ne!(pattern.frame(), &previous[..]);
            previous = pattern.frame().to_vec();
        }
        // Only the bar moves: chroma never changes.
        let first = TestPattern::new(256, 64).unwrap();
        assert_eq!(&pattern.frame()[256 * 64..], &first.frame()[256 * 64..]);
        assert!(TestPattern::new(31, 64).is_err());
    }

    #[test]
    fn labelled_pattern_counts_frames_in_the_top_left_corner() {
        let (w, h) = (640usize, 240usize);
        let mut pattern = TestPattern::labelled(w as u32, h as u32).unwrap();
        let plain = TestPattern::new(w as u32, h as u32).unwrap();
        let (box_width, box_height) = pattern.label_box();
        assert!(box_width < w / 2 && box_height < h / 2, "{box_width}x{box_height}");
        let label = |pattern: &TestPattern| -> Vec<u8> {
            (0..box_height)
                .flat_map(|y| pattern.frame()[y * w..y * w + box_width].to_vec())
                .collect()
        };
        // Black and white only, and the bar does not show through.
        let first = label(&pattern);
        assert!(first.iter().all(|&luma| luma == 16 || luma == 235));
        assert!(first.contains(&235));
        // The counter's last digit changes with every frame.
        pattern.advance();
        let second = label(&pattern);
        assert_ne!(first, second);
        // Outside the box the picture is the plain pattern's, apart from the bar.
        let bottom = (h - 1) * w + w - 1;
        assert_eq!(pattern.frame()[bottom], plain.frame()[bottom]);
        // Sizes too small for the label still work.
        let mut tiny = TestPattern::labelled(64, 16).unwrap();
        tiny.advance();
    }

    #[test]
    fn inverting_pointer_flips_the_pixels_under_it() {
        let data = solid(4, 2, [255, 255, 255]);
        let mut cursor =
            CursorOverlay::from_masked_color(2, 2, 8, &[255u8; 16]).unwrap();
        cursor.x = 0;
        cursor.y = 0;
        let mut out = vec![0u8; 12];
        bgra_to_nv12(view(&data, 4, 2), Some(&cursor), &mut out, 4, 2, 1).unwrap();
        assert_eq!(&out[..4], &[16, 16, 235, 235]);
    }
}
