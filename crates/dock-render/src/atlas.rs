use std::collections::HashMap;

/// Normalized UV rectangle `[u0, v0, u1, v1]` inside the GPU texture atlas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AtlasRegion {
    pub uv_rect: [f32; 4],
    pub width: u32,
    pub height: u32,
}

/// Font weight used for UI labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextWeight {
    Regular,
    Semibold,
}

/// A rasterized text label: UV region plus its size in *logical* pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextRegion {
    pub uv_rect: [f32; 4],
    pub logical_width: f32,
    pub logical_height: f32,
}

/// Widest label (logical px) ever rasterized; longer strings are truncated with "…".
pub const MAX_LABEL_WIDTH: f32 = 720.0;

/// CPU-side shelf-packed RGBA8 texture atlas for high-DPI icons and rasterized text labels.
///
/// Text is rasterized in white at `text_scale` (the monitor DPI scale) and tinted by the
/// sprite colour in the shader, so labels stay crisp on 125–200% displays and a theme
/// switch never needs a re-rasterization.
pub struct TextureAtlas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    cursor_x: u32,
    cursor_y: u32,
    shelf_height: u32,
    entries: HashMap<String, AtlasRegion>,
    dirty: bool,
    overflowed: bool,
    text_scale: f32,
    generation: u64,
    ui_font: Option<fontdue::Font>,
    bold_font: Option<fontdue::Font>,
    symbol_font: Option<fontdue::Font>,
}

impl std::fmt::Debug for TextureAtlas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextureAtlas")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("entries", &self.entries.len())
            .field("dirty", &self.dirty)
            .field("text_scale", &self.text_scale)
            .field("has_ui_font", &self.ui_font.is_some())
            .finish()
    }
}

fn load_first_font(candidates: &[&str]) -> Option<fontdue::Font> {
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path)
            && let Ok(font) = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
        {
            return Some(font);
        }
    }
    None
}

/// Attempts to load the system UI TrueType font (Segoe UI on Windows 11, Ubuntu/DejaVu on Linux).
pub fn load_system_ui_font() -> Option<fontdue::Font> {
    load_first_font(&[
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-L.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ])
}

fn load_bold_ui_font() -> Option<fontdue::Font> {
    load_first_font(&[
        r"C:\Windows\Fonts\seguisb.ttf",
        r"C:\Windows\Fonts\segoeuib.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-M.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    ])
}

/// Symbol fallback for glyphs missing in the UI font (✓, ›, ⏻ ...).
fn load_symbol_font() -> Option<fontdue::Font> {
    load_first_font(&[
        r"C:\Windows\Fonts\seguisym.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ])
}

impl TextureAtlas {
    pub fn new(width: u32, height: u32) -> Self {
        let width = width.clamp(128, 4096);
        let height = height.clamp(128, 4096);
        let mut atlas = Self {
            width,
            height,
            pixels: vec![0u8; (width * height * 4) as usize],
            cursor_x: 1,
            cursor_y: 1,
            shelf_height: 0,
            entries: HashMap::new(),
            dirty: true,
            overflowed: false,
            text_scale: 1.0,
            generation: 0,
            ui_font: load_system_ui_font(),
            bold_font: load_bold_ui_font(),
            symbol_font: load_symbol_font(),
        };
        // Reserve a 2x2 solid white pixel patch at the origin for untextured shapes.
        atlas.insert("__white__", 2, 2, &[255; 16]);
        atlas
    }

    /// Clears every entry (icons and text) keeping fonts and the white patch.
    /// Bumps [`Self::generation`] so owners know they must re-insert their icons.
    pub fn reset(&mut self) {
        self.pixels.fill(0);
        self.cursor_x = 1;
        self.cursor_y = 1;
        self.shelf_height = 0;
        self.entries.clear();
        self.overflowed = false;
        self.dirty = true;
        self.generation = self.generation.wrapping_add(1);
        self.insert("__white__", 2, 2, &[255; 16]);
    }

    /// Incremented by every [`Self::reset`].
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// `true` once an insert failed for lack of space; the owner should `reset()` and reload.
    pub fn has_overflowed(&self) -> bool {
        self.overflowed
    }

    pub fn text_scale(&self) -> f32 {
        self.text_scale
    }

    /// Sets the DPI scale used to rasterize text. Changing it resets the atlas.
    pub fn set_text_scale(&mut self, scale: f32) -> bool {
        let scale = if scale.is_finite() { scale.clamp(1.0, 4.0) } else { 1.0 };
        if (scale - self.text_scale).abs() < 0.01 {
            return false;
        }
        self.text_scale = scale;
        self.reset();
        true
    }

    pub fn get(&self, key: &str) -> Option<AtlasRegion> {
        self.entries.get(key).copied()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }

    pub fn white_uv(&self) -> [f32; 4] {
        self.entries
            .get("__white__")
            .map(|r| r.uv_rect)
            .unwrap_or([0.0, 0.0, 0.01, 0.01])
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn mark_uploaded(&mut self) {
        self.dirty = false;
    }

    /// Inserts an RGBA8 sprite into the atlas with 1px gutter padding to avoid bilinear bleed.
    pub fn insert(&mut self, key: &str, w: u32, h: u32, rgba: &[u8]) -> Option<AtlasRegion> {
        if let Some(existing) = self.entries.get(key).copied() {
            return Some(existing);
        }
        if w == 0 || h == 0 || rgba.len() != (w as usize) * (h as usize) * 4 {
            return None;
        }
        let pad = 2u32;
        if w + 2 * pad > self.width || h + 2 * pad > self.height {
            return None;
        }
        if self.cursor_x + w + pad > self.width {
            self.cursor_x = 1;
            self.cursor_y += self.shelf_height + pad;
            self.shelf_height = 0;
        }
        if self.cursor_y + h + pad > self.height {
            self.overflowed = true;
            return None;
        }

        let dst_x = self.cursor_x;
        let dst_y = self.cursor_y;

        for row in 0..h {
            let src_start = (row * w * 4) as usize;
            let dst_start = (((dst_y + row) * self.width + dst_x) * 4) as usize;
            self.pixels[dst_start..dst_start + (w * 4) as usize]
                .copy_from_slice(&rgba[src_start..src_start + (w * 4) as usize]);
        }

        self.cursor_x += w + pad;
        self.shelf_height = self.shelf_height.max(h);
        self.dirty = true;

        let region = AtlasRegion {
            uv_rect: [
                dst_x as f32 / self.width as f32,
                dst_y as f32 / self.height as f32,
                (dst_x + w) as f32 / self.width as f32,
                (dst_y + h) as f32 / self.height as f32,
            ],
            width: w,
            height: h,
        };
        self.entries.insert(key.to_string(), region);
        Some(region)
    }

    /// Rasterizes a text label using the loaded system TrueType font (`fontdue`) if available,
    /// or falls back to a crisp built-in 3×5 bitmap renderer so labels always render.
    pub fn insert_text_label(
        &mut self,
        key: &str,
        text: &str,
        font_override: Option<&fontdue::Font>,
        px_size: f32,
        color_rgba: [u8; 4],
    ) -> Option<AtlasRegion> {
        if let Some(existing) = self.entries.get(key).copied() {
            return Some(existing);
        }
        let chosen = font_override.or(self.ui_font.as_ref());
        let (w, h, rgba) = match chosen {
            Some(f) => rasterize_with_fontdue(f, self.symbol_font.as_ref(), text, px_size, color_rgba),
            None => rasterize_bitmap_fallback(text, color_rgba),
        };
        self.insert(key, w, h, &rgba)
    }

    fn font_for(&self, weight: TextWeight) -> Option<&fontdue::Font> {
        match weight {
            TextWeight::Semibold => self.bold_font.as_ref().or(self.ui_font.as_ref()),
            TextWeight::Regular => self.ui_font.as_ref(),
        }
    }

    /// Measures `text` in logical pixels (no rasterization).
    pub fn measure_text(&self, text: &str, px_size: f32, weight: TextWeight) -> f32 {
        match self.font_for(weight) {
            Some(font) => measure_with_fontdue(font, self.symbol_font.as_ref(), text, px_size),
            None => (text.chars().count() * 6 + 4) as f32,
        }
    }

    /// Truncates `text` with "…" so it fits in `max_width` logical pixels.
    pub fn fit_text(&self, text: &str, px_size: f32, weight: TextWeight, max_width: f32) -> String {
        let trimmed = text.trim();
        if self.measure_text(trimmed, px_size, weight) <= max_width {
            return trimmed.to_string();
        }
        let chars: Vec<char> = trimmed.chars().collect();
        let (mut lo, mut hi) = (0usize, chars.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let candidate: String = chars[..mid].iter().collect::<String>() + "…";
            if self.measure_text(&candidate, px_size, weight) <= max_width {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        let mut out: String = chars[..lo].iter().collect::<String>().trim_end().to_string();
        out.push('…');
        out
    }

    /// Rasterizes `text` in white at the current DPI scale (cached) and returns its region in
    /// logical pixels. Tint it through `SpriteInstance::color`.
    pub fn text(&mut self, text: &str, px_size: f32, weight: TextWeight) -> Option<TextRegion> {
        if text.is_empty() {
            return None;
        }
        let scale = self.text_scale;
        // Never produce a bitmap wider than the atlas itself (rasterized at `scale`).
        let max_w = MAX_LABEL_WIDTH.min((self.width as f32 - 8.0) / scale - 4.0);
        let fitted;
        let text = if self.measure_text(text, px_size, weight) > max_w {
            fitted = self.fit_text(text, px_size, weight, max_w);
            fitted.as_str()
        } else {
            text
        };
        let key = format!(
            "txt:{}:{:.1}:{}",
            if weight == TextWeight::Semibold { 'b' } else { 'r' },
            px_size,
            text
        );
        let region = match self.entries.get(&key).copied() {
            Some(r) => r,
            None => {
                let (w, h, rgba) = match self.font_for(weight) {
                    Some(font) => rasterize_with_fontdue(
                        font,
                        self.symbol_font.as_ref(),
                        text,
                        px_size * scale,
                        [255, 255, 255, 255],
                    ),
                    None => rasterize_bitmap_fallback(text, [255, 255, 255, 255]),
                };
                self.insert(&key, w, h, &rgba)?
            }
        };
        Some(TextRegion {
            uv_rect: region.uv_rect,
            logical_width: region.width as f32 / scale,
            logical_height: region.height as f32 / scale,
        })
    }

    /// Rasterizes a status symbol in white at the current DPI scale (cached) and returns its
    /// region in logical pixels. Tint it through `SpriteInstance::color`.
    pub fn symbol(&mut self, symbol: crate::symbols::StatusSymbol) -> Option<TextRegion> {
        let scale = self.text_scale;
        let key = symbol.atlas_key();
        let region = match self.entries.get(&key).copied() {
            Some(r) => r,
            None => {
                let (w, h, rgba) = crate::symbols::rasterize(symbol, scale);
                self.insert(&key, w, h, &rgba)?
            }
        };
        Some(TextRegion {
            uv_rect: region.uv_rect,
            logical_width: region.width as f32 / scale,
            logical_height: region.height as f32 / scale,
        })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

fn pick_font<'a>(
    primary: &'a fontdue::Font,
    fallback: Option<&'a fontdue::Font>,
    ch: char,
) -> &'a fontdue::Font {
    if primary.lookup_glyph_index(ch) != 0 || ch.is_whitespace() {
        return primary;
    }
    match fallback {
        Some(f) if f.lookup_glyph_index(ch) != 0 => f,
        _ => primary,
    }
}

fn measure_with_fontdue(
    font: &fontdue::Font,
    fallback: Option<&fontdue::Font>,
    text: &str,
    px_size: f32,
) -> f32 {
    let mut pen = 0.0f32;
    let mut prev: Option<char> = None;
    for ch in text.chars() {
        let f = pick_font(font, fallback, ch);
        if let Some(p) = prev
            && std::ptr::eq(f, font)
        {
            pen += font.horizontal_kern(p, ch, px_size).unwrap_or(0.0);
        }
        pen += f.metrics(ch, px_size).advance_width;
        prev = Some(ch);
    }
    pen + 4.0
}

fn rasterize_with_fontdue(
    font: &fontdue::Font,
    fallback: Option<&fontdue::Font>,
    text: &str,
    px_size: f32,
    color: [u8; 4],
) -> (u32, u32, Vec<u8>) {
    let line = font.horizontal_line_metrics(px_size);
    let (ascent, descent) = line
        .map(|l| (l.ascent, l.descent))
        .unwrap_or((px_size * 0.9, -px_size * 0.25));
    let pad = 2.0f32;
    let total_w = (measure_with_fontdue(font, fallback, text, px_size).ceil() as usize).max(4);
    let total_h = ((ascent - descent).ceil() + pad * 2.0) as usize;
    let mut rgba = vec![0u8; total_w * total_h * 4];
    let baseline = pad + ascent;

    let mut pen_x = pad;
    let mut prev: Option<char> = None;
    for ch in text.chars() {
        let f = pick_font(font, fallback, ch);
        if let Some(p) = prev
            && std::ptr::eq(f, font)
        {
            pen_x += font.horizontal_kern(p, ch, px_size).unwrap_or(0.0);
        }
        let (metrics, bitmap) = f.rasterize(ch, px_size);
        let gx = (pen_x + metrics.xmin as f32).round() as i32;
        let gy = (baseline - metrics.height as f32 - metrics.ymin as f32).round() as i32;
        for y in 0..metrics.height {
            for x in 0..metrics.width {
                let alpha = bitmap[y * metrics.width + x];
                if alpha == 0 {
                    continue;
                }
                let px = gx + x as i32;
                let py = gy + y as i32;
                if px >= 0 && px < total_w as i32 && py >= 0 && py < total_h as i32 {
                    let idx = (py as usize * total_w + px as usize) * 4;
                    let a = ((alpha as u16 * color[3] as u16) / 255) as u8;
                    if a >= rgba[idx + 3] {
                        rgba[idx] = color[0];
                        rgba[idx + 1] = color[1];
                        rgba[idx + 2] = color[2];
                        rgba[idx + 3] = a;
                    }
                }
            }
        }
        pen_x += metrics.advance_width;
        prev = Some(ch);
    }

    (total_w as u32, total_h as u32, rgba)
}

fn rasterize_bitmap_fallback(text: &str, color: [u8; 4]) -> (u32, u32, Vec<u8>) {
    let char_count = text.chars().count().max(1);
    let w = (char_count * 6 + 4) as u32;
    let h = 11u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for (ci, ch) in text.chars().enumerate() {
        let pattern = simple_glyph_3x5(ch);
        let ox = 2 + ci * 6;
        for row in 0..5 {
            for col in 0..3 {
                if (pattern[row] >> (2 - col)) & 1 == 1 {
                    let px = ox + col;
                    let py = 3 + row;
                    let idx = (py * w as usize + px) * 4;
                    rgba[idx] = color[0];
                    rgba[idx + 1] = color[1];
                    rgba[idx + 2] = color[2];
                    rgba[idx + 3] = color[3];
                }
            }
        }
    }
    (w, h, rgba)
}

fn simple_glyph_3x5(ch: char) -> [u8; 5] {
    match ch.to_ascii_uppercase() {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b010, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        ':' => [0b000, 0b010, 0b000, 0b010, 0b000],
        '×' | 'X' => [0b101, 0b101, 0b010, 0b101, 0b101],
        ' ' => [0b000, 0b000, 0b000, 0b000, 0b000],
        _ => [0b111, 0b101, 0b111, 0b101, 0b101],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atlas_packs_sprites_wraps_shelves_and_rejects_overflow() {
        let mut atlas = TextureAtlas::new(128, 128);
        assert!(atlas.is_dirty());
        assert!(!atlas.is_empty());
        atlas.mark_uploaded();
        assert!(!atlas.is_dirty());

        let px = vec![255u8; 64 * 64 * 4];
        let r1 = atlas.insert("icon1", 64, 64, &px).expect("insert 1");
        assert!(atlas.is_dirty());
        assert_eq!(atlas.get("icon1"), Some(r1));
        // Duplicate insert returns existing region
        assert_eq!(atlas.insert("icon1", 64, 64, &px), Some(r1));

        // Second 64x64 wraps to next shelf (128 wide with gutters)
        assert!(atlas.insert("icon2", 64, 50, &vec![255u8; 64 * 50 * 4]).is_some());
        // Overflow returns None and flags the atlas for a rebuild
        assert!(!atlas.has_overflowed());
        assert!(atlas.insert("too_big", 120, 120, &vec![255u8; 120 * 120 * 4]).is_none());
        // Mismatched buffer returns None
        assert!(atlas.insert("bad", 10, 10, &[0u8; 4]).is_none());
        // Wider than the atlas itself: rejected without panicking or corrupting texels
        assert!(atlas.insert("wide", 129, 4, &vec![255u8; 129 * 4 * 4]).is_none());

        // Filling up then resetting keeps the white patch and bumps the generation
        for i in 0..64 {
            let _ = atlas.insert(&format!("fill{i}"), 30, 30, &vec![1u8; 30 * 30 * 4]);
        }
        assert!(atlas.has_overflowed());
        let generation = atlas.generation();
        atlas.reset();
        assert!(!atlas.has_overflowed());
        assert_eq!(atlas.generation(), generation + 1);
        assert!(atlas.get("icon1").is_none());
        assert!(atlas.white_uv()[2] > 0.0);
        assert!(atlas.insert("icon1", 64, 64, &px).is_some());
    }

    #[test]
    fn text_is_dpi_scaled_cached_and_truncated() {
        let mut atlas = TextureAtlas::new(1024, 1024);
        let a = atlas.text("Microsoft Edge", 13.0, TextWeight::Regular).expect("text");
        assert!(a.logical_width > 20.0 && a.logical_height >= 11.0);
        let again = atlas.text("Microsoft Edge", 13.0, TextWeight::Regular).unwrap();
        assert_eq!(a, again);

        // At 150% the texture is bigger but the logical size stays about the same
        let entries_before = atlas.len();
        assert!(atlas.set_text_scale(1.5));
        assert!(!atlas.set_text_scale(1.5));
        assert!(atlas.len() < entries_before);
        let b = atlas.text("Microsoft Edge", 13.0, TextWeight::Regular).unwrap();
        assert!((b.logical_width - a.logical_width).abs() < 3.0);

        // Very long labels are truncated with an ellipsis to MAX_LABEL_WIDTH
        let long = "W".repeat(255);
        let r = atlas.text(&long, 13.0, TextWeight::Regular).unwrap();
        assert!(r.logical_width <= MAX_LABEL_WIDTH + 1.0);
        assert!(r.logical_width * atlas.text_scale() <= atlas.width as f32);
        let fitted = atlas.fit_text(&long, 13.0, TextWeight::Regular, 120.0);
        assert!(fitted.ends_with('…'));
        assert!(atlas.measure_text(&fitted, 13.0, TextWeight::Regular) <= 120.0);
        assert_eq!(atlas.fit_text("curto", 13.0, TextWeight::Regular, 500.0), "curto");
    }

    #[test]
    fn atlas_rasterizes_system_font_and_bitmap_fallback() {
        let mut atlas = TextureAtlas::new(512, 512);
        let region = atlas
            .insert_text_label("clock:15:30", "15:30", None, 14.0, [255, 255, 255, 255])
            .expect("rasterize clock");
        assert!(region.width > 12);
        assert!(region.height >= 11);
        assert!(atlas.white_uv()[2] > 0.0);

        // Explicitly exercise bitmap fallback across all digit/symbol paths
        let (bw, bh, buf) = rasterize_bitmap_fallback("0123456789: AB", [255, 255, 255, 255]);
        assert!(bw > 40 && bh == 11);
        assert_eq!(buf.len(), (bw * bh * 4) as usize);
        assert!(format!("{atlas:?}").contains("TextureAtlas"));
    }
}
