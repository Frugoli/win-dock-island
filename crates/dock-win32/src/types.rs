use parking_lot::RwLock;
use std::borrow::Cow;
use std::collections::HashMap;

/// Canonical square texture dimension (pixels) used for all Dock icons in the atlas.
pub const STANDARD_ICON_SIZE: u32 = 128;

/// Standardized fill ratio of an icon's visible bounding box inside its normalized texture.
/// Leaves a ~3.8px transparent anti-aliasing safety gutter on 128x128 so bilinear filtering
/// never bleeds or clips edges while every icon shares identical visual scale and centering.
pub const STANDARD_ICON_CONTENT_FILL: f32 = 0.94;

const VISIBLE_ALPHA_THRESHOLD: u8 = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA8 pixel buffer (`width * height * 4` bytes).
    pub pixels: Vec<u8>,
}

impl RgbaImage {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        let expected = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
        if pixels.len() != expected || width == 0 || height == 0 {
            return None;
        }
        Some(Self {
            width,
            height,
            pixels,
        })
    }

    /// Returns the inclusive visible bounding box `(min_x, min_y, max_x, max_y)` of pixels
    /// whose alpha is at least `alpha_threshold`.
    pub fn visible_bounds(&self, alpha_threshold: u8) -> Option<(u32, u32, u32, u32)> {
        let mut min_x = u32::MAX;
        let mut min_y = u32::MAX;
        let mut max_x = 0u32;
        let mut max_y = 0u32;
        let mut found = false;

        for y in 0..self.height {
            let row = (y as usize) * (self.width as usize);
            for x in 0..self.width {
                let a = self.pixels[(row + x as usize) * 4 + 3];
                if a >= alpha_threshold {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                    found = true;
                }
            }
        }

        if found {
            Some((min_x, min_y, max_x, max_y))
        } else {
            None
        }
    }

    /// Returns `true` when the image has no visible pixels (neither alpha nor legacy RGB data).
    pub fn is_visually_empty(&self) -> bool {
        !self
            .pixels
            .chunks_exact(4)
            .any(|px| px[3] > 0 || px[0] > 0 || px[1] > 0 || px[2] > 0)
    }

    /// Normalizes any Windows shell icon or fallback graphic onto a uniform square canvas:
    /// trims inconsistent transparent padding, preserves exact aspect ratio, scales its visible
    /// bounding box to `content_fill_ratio`, and dead-centers it horizontally and vertically.
    ///
    /// This guarantees that every existing icon and any future app/folder entering the Dock
    /// aligns uniformly inside its standardized icon background.
    pub fn normalize_for_dock(&self, target_size: u32, content_fill_ratio: f32) -> Self {
        let target_size = target_size.clamp(16, 256);
        let fill = content_fill_ratio.clamp(0.40, 0.98);

        let src_pixels: Cow<'_, [u8]> = if self.pixels.chunks_exact(4).any(|px| px[3] > 0) {
            Cow::Borrowed(&self.pixels)
        } else if self
            .pixels
            .chunks_exact(4)
            .any(|px| px[0] > 0 || px[1] > 0 || px[2] > 0)
        {
            // Repair legacy 32bpp Win32 bitmaps where Windows wrote alpha=0 on every pixel.
            let corners_black = [
                (0, 0),
                (self.width - 1, 0),
                (0, self.height - 1),
                (self.width - 1, self.height - 1),
            ]
            .iter()
            .all(|&(cx, cy)| {
                let i = ((cy as usize) * (self.width as usize) + cx as usize) * 4;
                self.pixels[i] == 0 && self.pixels[i + 1] == 0 && self.pixels[i + 2] == 0
            });
            let mut repaired = self.pixels.clone();
            for px in repaired.chunks_exact_mut(4) {
                if !corners_black || px[0] > 0 || px[1] > 0 || px[2] > 0 {
                    px[3] = 255;
                }
            }
            Cow::Owned(repaired)
        } else {
            return Self {
                width: target_size,
                height: target_size,
                pixels: vec![0u8; (target_size as usize) * (target_size as usize) * 4],
            };
        };

        let find_bounds = |threshold: u8| -> Option<(u32, u32, u32, u32)> {
            let mut min_x = u32::MAX;
            let mut min_y = u32::MAX;
            let mut max_x = 0u32;
            let mut max_y = 0u32;
            let mut found = false;
            for y in 0..self.height {
                let row = (y as usize) * (self.width as usize);
                for x in 0..self.width {
                    if src_pixels[(row + x as usize) * 4 + 3] >= threshold {
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                        found = true;
                    }
                }
            }
            if found {
                Some((min_x, min_y, max_x, max_y))
            } else {
                None
            }
        };

        let Some((min_x, min_y, max_x, max_y)) =
            find_bounds(VISIBLE_ALPHA_THRESHOLD).or_else(|| find_bounds(1))
        else {
            return Self {
                width: target_size,
                height: target_size,
                pixels: vec![0u8; (target_size as usize) * (target_size as usize) * 4],
            };
        };

        let vis_w = (max_x - min_x + 1) as f32;
        let vis_h = (max_y - min_y + 1) as f32;
        let vis_cx = (min_x as f32 + max_x as f32 + 1.0) * 0.5;
        let vis_cy = (min_y as f32 + max_y as f32 + 1.0) * 0.5;

        let scale = (target_size as f32 * fill) / vis_w.max(vis_h);
        let inv_scale = 1.0 / scale;
        let dst_center = target_size as f32 * 0.5;
        let src_w = self.width as i32;
        let src_h = self.height as i32;

        let sample_src = |ix: i32, iy: i32| -> [f32; 4] {
            if ix < 0 || iy < 0 || ix >= src_w || iy >= src_h {
                return [0.0; 4];
            }
            let idx = ((iy as usize) * (self.width as usize) + (ix as usize)) * 4;
            [
                src_pixels[idx] as f32 / 255.0,
                src_pixels[idx + 1] as f32 / 255.0,
                src_pixels[idx + 2] as f32 / 255.0,
                src_pixels[idx + 3] as f32 / 255.0,
            ]
        };

        let mut out = vec![0u8; (target_size as usize) * (target_size as usize) * 4];

        for dy in 0..target_size {
            if dy == 0 || dy + 1 == target_size {
                continue;
            }
            let sy_center = vis_cy + (dy as f32 + 0.5 - dst_center) * inv_scale;
            for dx in 0..target_size {
                if dx == 0 || dx + 1 == target_size {
                    continue;
                }
                let sx_center = vis_cx + (dx as f32 + 0.5 - dst_center) * inv_scale;

                let (sum_r, sum_g, sum_b, sum_a, total_w) = if inv_scale > 1.05 {
                    // Alpha-weighted box-area filter for crisp, alias-free downscaling.
                    let half_span = 0.5 * inv_scale;
                    let sx0 = sx_center - half_span;
                    let sx1 = sx_center + half_span;
                    let sy0 = sy_center - half_span;
                    let sy1 = sy_center + half_span;
                    let ix0 = sx0.floor() as i32;
                    let ix1 = sx1.ceil() as i32;
                    let iy0 = sy0.floor() as i32;
                    let iy1 = sy1.ceil() as i32;

                    let mut sr = 0.0_f32;
                    let mut sg = 0.0_f32;
                    let mut sb = 0.0_f32;
                    let mut sa = 0.0_f32;
                    let mut tw = 0.0_f32;

                    for iy in iy0..iy1 {
                        let oy = ((iy as f32 + 1.0).min(sy1) - (iy as f32).max(sy0)).max(0.0);
                        if oy <= 0.0 {
                            continue;
                        }
                        for ix in ix0..ix1 {
                            let ox = ((ix as f32 + 1.0).min(sx1) - (ix as f32).max(sx0)).max(0.0);
                            let w = ox * oy;
                            if w <= 0.0 {
                                continue;
                            }
                            tw += w;
                            let px = sample_src(ix, iy);
                            let wa = px[3] * w;
                            sa += wa;
                            sr += px[0] * wa;
                            sg += px[1] * wa;
                            sb += px[2] * wa;
                        }
                    }
                    (sr, sg, sb, sa, tw.max(1e-6))
                } else {
                    // Premultiplied bilinear interpolation for fringe-free 1:1 / upscaling.
                    let fx = sx_center - 0.5;
                    let fy = sy_center - 0.5;
                    let ix0 = fx.floor() as i32;
                    let iy0 = fy.floor() as i32;
                    let tx = fx - ix0 as f32;
                    let ty = fy - iy0 as f32;

                    let weights = [
                        (ix0, iy0, (1.0 - tx) * (1.0 - ty)),
                        (ix0 + 1, iy0, tx * (1.0 - ty)),
                        (ix0, iy0 + 1, (1.0 - tx) * ty),
                        (ix0 + 1, iy0 + 1, tx * ty),
                    ];
                    let mut sr = 0.0_f32;
                    let mut sg = 0.0_f32;
                    let mut sb = 0.0_f32;
                    let mut sa = 0.0_f32;
                    for (ix, iy, w) in weights {
                        let px = sample_src(ix, iy);
                        let wa = px[3] * w;
                        sa += wa;
                        sr += px[0] * wa;
                        sg += px[1] * wa;
                        sb += px[2] * wa;
                    }
                    (sr, sg, sb, sa, 1.0)
                };

                let out_a = (sum_a / total_w).clamp(0.0, 1.0);
                if out_a <= 1e-4 || sum_a <= 1e-6 {
                    continue;
                }
                let out_r = (sum_r / sum_a).clamp(0.0, 1.0);
                let out_g = (sum_g / sum_a).clamp(0.0, 1.0);
                let out_b = (sum_b / sum_a).clamp(0.0, 1.0);

                let dst_idx = ((dy as usize) * (target_size as usize) + (dx as usize)) * 4;
                out[dst_idx] = (out_r * 255.0).round() as u8;
                out[dst_idx + 1] = (out_g * 255.0).round() as u8;
                out[dst_idx + 2] = (out_b * 255.0).round() as u8;
                out[dst_idx + 3] = (out_a * 255.0).round() as u8;
            }
        }

        Self {
            width: target_size,
            height: target_size,
            pixels: out,
        }
    }

    /// Downscales the image on CPU to fit within `max_w x max_h` while preserving aspect ratio.
    /// Used for window preview thumbnails before GPU upload so large 4K windows stay lightweight.
    pub fn downscale_to_fit(&self, max_w: u32, max_h: u32) -> Self {
        let max_w = max_w.max(1);
        let max_h = max_h.max(1);
        if self.width <= max_w && self.height <= max_h {
            return self.clone();
        }
        let scale = (max_w as f32 / self.width as f32).min(max_h as f32 / self.height as f32);
        let dst_w = ((self.width as f32 * scale).round() as u32).clamp(1, max_w);
        let dst_h = ((self.height as f32 * scale).round() as u32).clamp(1, max_h);

        let mut out = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
        let x_ratio = self.width as f32 / dst_w as f32;
        let y_ratio = self.height as f32 / dst_h as f32;

        for dy in 0..dst_h {
            let sy0 = ((dy as f32 * y_ratio).floor() as u32).min(self.height - 1);
            let sy1 = (((dy + 1) as f32 * y_ratio).ceil() as u32)
                .clamp(sy0 + 1, self.height);
            for dx in 0..dst_w {
                let sx0 = ((dx as f32 * x_ratio).floor() as u32).min(self.width - 1);
                let sx1 = (((dx + 1) as f32 * x_ratio).ceil() as u32)
                    .clamp(sx0 + 1, self.width);

                let mut sr = 0u64;
                let mut sg = 0u64;
                let mut sb = 0u64;
                let mut sa = 0u64;
                let mut count = 0u64;
                for sy in sy0..sy1 {
                    let row_off = (sy as usize) * (self.width as usize);
                    for sx in sx0..sx1 {
                        let idx = (row_off + sx as usize) * 4;
                        sr += self.pixels[idx] as u64;
                        sg += self.pixels[idx + 1] as u64;
                        sb += self.pixels[idx + 2] as u64;
                        sa += self.pixels[idx + 3] as u64;
                        count += 1;
                    }
                }
                let dst_idx = ((dy as usize) * (dst_w as usize) + (dx as usize)) * 4;
                let c = count.max(1);
                out[dst_idx] = (sr / c) as u8;
                out[dst_idx + 1] = (sg / c) as u8;
                out[dst_idx + 2] = (sb / c) as u8;
                out[dst_idx + 3] = (sa / c) as u8;
            }
        }

        Self {
            width: dst_w,
            height: dst_h,
            pixels: out,
        }
    }

    /// Generates a crisp macOS-style squircle fallback icon tinted deterministically from `seed`.
    pub fn procedural_squircle(seed: &str, size: u32) -> Self {
        let size = size.clamp(16, 256);
        let hash = seed
            .bytes()
            .fold(2166136261u32, |acc, b| acc.wrapping_mul(16777619) ^ (b as u32));
        let hue = (hash % 360) as f32;
        let (r_top, g_top, b_top) = hsv_to_rgb(hue, 0.62, 0.94);
        let (r_bot, g_bot, b_bot) = hsv_to_rgb((hue + 18.0) % 360.0, 0.72, 0.66);

        let mut pixels = vec![0u8; (size * size * 4) as usize];
        let half = size as f32 * 0.5;
        let radius = half * 0.88;

        for y in 0..size {
            let v = y as f32 / (size - 1).max(1) as f32;
            for x in 0..size {
                let nx = ((x as f32 + 0.5) - half).abs() / radius;
                let ny = ((y as f32 + 0.5) - half).abs() / radius;
                // Superellipse n=4.2 approximates the macOS Big Sur / Sonoma icon squircle.
                let dist = (nx.powf(4.2) + ny.powf(4.2)).powf(1.0 / 4.2);
                let aa = (1.0 - (dist - 0.96) * 20.0).clamp(0.0, 1.0);
                if aa <= 0.0 {
                    continue;
                }
                let rim = if dist > 0.88 { 0.14 } else { 0.0 };
                let r = ((r_top * (1.0 - v) + r_bot * v + rim).min(1.0) * 255.0) as u8;
                let g = ((g_top * (1.0 - v) + g_bot * v + rim).min(1.0) * 255.0) as u8;
                let b = ((b_top * (1.0 - v) + b_bot * v + rim).min(1.0) * 255.0) as u8;
                let a = (aa * 255.0) as u8;

                let idx = ((y * size + x) * 4) as usize;
                pixels[idx] = r;
                pixels[idx + 1] = g;
                pixels[idx + 2] = b;
                pixels[idx + 3] = a;
            }
        }

        Self {
            width: size,
            height: size,
            pixels,
        }
    }
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h as u32) / 60 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (r + m, g + m, b + m)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenMetrics {
    pub width: f32,
    pub height: f32,
    pub dpi_scale: f32,
}

impl Default for ScreenMetrics {
    fn default() -> Self {
        Self {
            width: 1920.0,
            height: 1080.0,
            dpi_scale: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PowerStatus {
    pub has_battery: bool,
    pub percent: Option<u8>,
    pub charging: bool,
}

impl Default for PowerStatus {
    fn default() -> Self {
        Self {
            has_battery: false,
            percent: None,
            charging: true,
        }
    }
}

/// Primary network connection, shown by the status Network icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NetworkStatus {
    /// No adapter with a default gateway.
    #[default]
    Disconnected,
    /// Wi-Fi, with the signal quality reported by the WLAN service (0..=100).
    Wifi { signal_percent: u8 },
    /// Wired (or any other non-Wi-Fi) connection with a default gateway.
    Ethernet,
}

impl NetworkStatus {
    /// Wi-Fi signal bars (1..=3) like the macOS/Windows icon; `None` when not on Wi-Fi.
    pub fn wifi_bars(self) -> Option<u8> {
        match self {
            NetworkStatus::Wifi { signal_percent } => Some(match signal_percent {
                67.. => 3,
                34..=66 => 2,
                _ => 1,
            }),
            _ => None,
        }
    }
}

/// Default playback device volume, shown by the status Volume icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeStatus {
    /// Master volume, 0..=100.
    pub percent: u8,
    pub muted: bool,
}

impl VolumeStatus {
    /// Speaker waves (0..=3) like the macOS/Windows icon.
    pub fn waves(self) -> u8 {
        match self.percent {
            0 => 0,
            1..=33 => 1,
            34..=66 => 2,
            _ => 3,
        }
    }
}

/// An active audio playback endpoint (speakers, headphones, HDMI monitor, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioOutputDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// A visible Wi-Fi network from the Windows WLAN service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal_percent: u8,
    pub secured: bool,
    pub connected: bool,
    pub has_profile: bool,
}

/// Whether Windows let us list the Wi-Fi networks around.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WifiListAccess {
    #[default]
    Available,
    /// Windows 11 24H2+ refuses the list while location access is off for desktop apps.
    LocationDenied,
    /// The Wi-Fi radio is turned off (airplane mode or the Wi-Fi switch).
    RadioOff,
    /// Any other error of the WLAN service.
    Unavailable,
}

impl WifiListAccess {
    /// Maps the return code of `WlanGetAvailableNetworkList`.
    pub fn from_wlan_code(code: u32) -> Self {
        const ERROR_SUCCESS: u32 = 0;
        const ERROR_ACCESS_DENIED: u32 = 5;
        const ERROR_NDIS_DOT11_POWER_STATE_INVALID: u32 = 0x8034_2002;
        match code {
            ERROR_SUCCESS => Self::Available,
            ERROR_ACCESS_DENIED => Self::LocationDenied,
            ERROR_NDIS_DOT11_POWER_STATE_INVALID => Self::RadioOff,
            _ => Self::Unavailable,
        }
    }
}

/// Snapshot of network state and visible Wi-Fi networks for the Network popover.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NetworkDetails {
    pub status: NetworkStatus,
    /// Connected Wi-Fi SSID or active adapter friendly name.
    pub active_name: Option<String>,
    /// True when the PC has at least one wireless interface.
    pub has_wifi_adapter: bool,
    pub wifi_networks: Vec<WifiNetwork>,
    /// Why `wifi_networks` is empty when Windows refused to list them.
    pub wifi_access: WifiListAccess,
}

/// A Windows power scheme (Balanced, Power Saver, High Performance, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PowerPlan {
    pub id: String,
    pub name: String,
    pub active: bool,
}

/// Battery telemetry and Windows power plans for the Battery popover.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PowerDetails {
    pub status: PowerStatus,
    pub remaining_secs: Option<u32>,
    pub plans: Vec<PowerPlan>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayIconInfo {
    pub id: String,
    pub tooltip: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowsShortcut {
    StartMenu,
    QuickSettings,
    Notifications,
    SystemTrayFocus,
}

/// The Windows 11 flyout a status icon opens (see `OsBridge::open_status_flyout`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusFlyout {
    /// Quick Settings (Win+A): volume slider, Bluetooth, energy saver, battery.
    QuickSettings,
    /// Quick Settings on its Wi-Fi list (`ms-availablenetworks:`). Without Wi-Fi, Windows opens
    /// the main page.
    NetworkList,
    /// Notification Center and calendar (Win+N).
    Notifications,
    /// The hidden notification-area icons (the "^" of the native taskbar).
    TrayOverflow,
}

/// Where the status icons are, in physical screen pixels: the flyouts they open sit under
/// them, like macOS menus, instead of above the (hidden) native taskbar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StatusFlyoutAnchor {
    /// Right edge of the icons: Quick Settings is right-aligned to it.
    pub icons_right: i32,
    /// Bottom edge of the icons: the flyouts start below it and the work area.
    pub icons_bottom: i32,
    /// Horizontal center of the tray icon: the hidden icons are centered under it.
    pub tray_center_x: i32,
    /// DPI scale of the screen (1.0 = 96 DPI).
    pub scale: f32,
}

/// Thread-safe bounded icon cache avoiding repeated Shell COM icon extractions.
#[derive(Debug)]
pub struct IconCache {
    capacity: usize,
    entries: RwLock<HashMap<String, RgbaImage>>,
}

impl IconCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(8),
            entries: RwLock::new(HashMap::new()),
        }
    }

    pub fn get(&self, key: &str) -> Option<RgbaImage> {
        self.entries.read().get(key).cloned()
    }

    pub fn insert(&self, key: String, image: RgbaImage) {
        let mut map = self.entries.write();
        if map.len() >= self.capacity && !map.contains_key(&key)
            && let Some(evict_key) = map.keys().next().cloned()
        {
            map.remove(&evict_key);
        }
        map.insert(key, image);
    }

    pub fn get_or_extract<F>(&self, key: &str, extractor: F) -> RgbaImage
    where
        F: FnOnce() -> Option<RgbaImage>,
    {
        if let Some(cached) = self.get(key) {
            return cached;
        }
        let raw = extractor()
            .filter(|img| !img.is_visually_empty())
            .unwrap_or_else(|| RgbaImage::procedural_squircle(key, STANDARD_ICON_SIZE));
        let normalized = raw.normalize_for_dock(STANDARD_ICON_SIZE, STANDARD_ICON_CONTENT_FILL);
        self.insert(key.to_string(), normalized.clone());
        normalized
    }

    pub fn len(&self) -> usize {
        self.entries.read().len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.read().is_empty()
    }

    pub fn clear(&self) {
        self.entries.write().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_image_validates_dimensions_and_procedural_squircle_has_alpha() {
        assert!(RgbaImage::new(0, 10, vec![]).is_none());
        assert!(RgbaImage::new(2, 2, vec![0; 4]).is_none());
        assert!(RgbaImage::new(2, 2, vec![255; 16]).is_some());

        let icon = RgbaImage::procedural_squircle("explorer", 64);
        assert_eq!(icon.width, 64);
        assert_eq!(icon.height, 64);
        // Center pixel opaque, corner pixel transparent
        let center_a = icon.pixels[((32 * 64 + 32) * 4) + 3];
        let corner_a = icon.pixels[3];
        assert_eq!(center_a, 255);
        assert_eq!(corner_a, 0);
    }

    #[test]
    fn icon_cache_caches_and_respects_capacity() {
        let cache = IconCache::new(8);
        assert!(cache.is_empty());

        let mut calls = 0;
        let _ = cache.get_or_extract("edge", || {
            calls += 1;
            None
        });
        let _ = cache.get_or_extract("edge", || {
            calls += 1;
            None
        });
        assert_eq!(calls, 1);
        assert_eq!(cache.len(), 1);

        for i in 0..12 {
            cache.insert(format!("k{i}"), RgbaImage::procedural_squircle(&format!("k{i}"), 16));
        }
        assert!(cache.len() <= 8);
        cache.clear();
        assert!(cache.is_empty());
    }

    #[test]
    fn network_bars_and_volume_waves_follow_the_level() {
        assert_eq!(NetworkStatus::Wifi { signal_percent: 90 }.wifi_bars(), Some(3));
        assert_eq!(NetworkStatus::Wifi { signal_percent: 50 }.wifi_bars(), Some(2));
        assert_eq!(NetworkStatus::Wifi { signal_percent: 0 }.wifi_bars(), Some(1));
        assert_eq!(NetworkStatus::Ethernet.wifi_bars(), None);
        assert_eq!(NetworkStatus::default(), NetworkStatus::Disconnected);

        let v = |percent| VolumeStatus { percent, muted: false }.waves();
        assert_eq!((v(0), v(20), v(50), v(100)), (0, 1, 2, 3));
    }

    #[test]
    fn wifi_list_errors_are_told_apart() {
        assert_eq!(WifiListAccess::from_wlan_code(0), WifiListAccess::Available);
        assert_eq!(WifiListAccess::from_wlan_code(5), WifiListAccess::LocationDenied);
        assert_eq!(WifiListAccess::from_wlan_code(0x8034_2002), WifiListAccess::RadioOff);
        assert_eq!(WifiListAccess::from_wlan_code(1062), WifiListAccess::Unavailable);
    }

    #[test]
    fn hsv_covers_all_six_sectors() {
        for deg in [0.0, 70.0, 130.0, 190.0, 250.0, 320.0] {
            let (r, g, b) = hsv_to_rgb(deg, 0.8, 0.9);
            assert!((0.0..=1.0).contains(&r));
            assert!((0.0..=1.0).contains(&g));
            assert!((0.0..=1.0).contains(&b));
        }
    }

    #[test]
    fn normalize_for_dock_centers_and_standardizes_heterogeneous_icons() {
        // 1. Tiny 32x32 icon stuck in top-left corner of a 128x128 Windows bitmap
        let mut tiny_tl = vec![0u8; 128 * 128 * 4];
        for y in 0..32 {
            for x in 0..32 {
                let idx = (y * 128 + x) * 4;
                tiny_tl[idx..idx + 4].copy_from_slice(&[255, 120, 40, 255]);
            }
        }
        let img = RgbaImage::new(128, 128, tiny_tl).unwrap();
        let norm = img.normalize_for_dock(STANDARD_ICON_SIZE, STANDARD_ICON_CONTENT_FILL);
        assert_eq!(norm.width, 128);
        assert_eq!(norm.height, 128);
        let (x0, y0, x1, y1) = norm.visible_bounds(16).expect("visible bounds");
        let cx = (x0 as f32 + x1 as f32 + 1.0) * 0.5;
        let cy = (y0 as f32 + y1 as f32 + 1.0) * 0.5;
        assert!((cx - 64.0).abs() <= 0.5, "cx={cx}");
        assert!((cy - 64.0).abs() <= 0.5, "cy={cy}");
        assert!(x0 >= 1 && x1 <= 126 && y0 >= 1 && y1 <= 126);
        let (cx0, cy0, cx1, cy1) = norm.visible_bounds(128).expect("core bounds");
        let w = (cx1 - cx0 + 1) as f32;
        let h = (cy1 - cy0 + 1) as f32;
        assert!((w - 128.0 * STANDARD_ICON_CONTENT_FILL).abs() <= 1.5, "w={w}");
        assert!((h - w).abs() <= 1.0);
        // Outer 1px border stays completely transparent to avoid atlas bleed
        assert_eq!(norm.pixels[3], 0);

        // 2. Wide folder icon shifted downward (100x60 sitting at y=60..120)
        let mut wide = vec![0u8; 128 * 128 * 4];
        for y in 60..120 {
            for x in 14..114 {
                let idx = (y * 128 + x) * 4;
                wide[idx..idx + 4].copy_from_slice(&[240, 200, 50, 255]);
            }
        }
        let wide_norm = RgbaImage::new(128, 128, wide)
            .unwrap()
            .normalize_for_dock(STANDARD_ICON_SIZE, STANDARD_ICON_CONTENT_FILL);
        let (wx0, wy0, wx1, wy1) = wide_norm.visible_bounds(16).expect("wide bounds");
        let wcx = (wx0 as f32 + wx1 as f32 + 1.0) * 0.5;
        let wcy = (wy0 as f32 + wy1 as f32 + 1.0) * 0.5;
        assert!((wcx - 64.0).abs() <= 0.5, "wcx={wcx}");
        assert!((wcy - 64.0).abs() <= 0.5, "wcy={wcy}");
        // Preserves 100:60 (5:3) aspect ratio without stretching
        let aspect = (wx1 - wx0 + 1) as f32 / (wy1 - wy0 + 1) as f32;
        assert!((aspect - (100.0 / 60.0)).abs() < 0.08, "aspect={aspect}");

        // 3. Oversized 256x256 full-bleed square icon downscales cleanly with uniform margins
        let full_256 = RgbaImage::new(256, 256, vec![255u8; 256 * 256 * 4]).unwrap();
        let down = full_256.normalize_for_dock(STANDARD_ICON_SIZE, STANDARD_ICON_CONTENT_FILL);
        let (dx0, dy0, dx1, dy1) = down.visible_bounds(16).expect("down bounds");
        assert_eq!(dx0, 127 - dx1);
        assert_eq!(dy0, 127 - dy1);
        assert!(dx0 >= 3 && dy0 >= 3);
        // White icon retains pure white without dark border fringing
        let mid_idx = (64 * 128 + 64) * 4;
        assert_eq!(&down.pixels[mid_idx..mid_idx + 4], &[255, 255, 255, 255]);

        // 4. Legacy 32bpp zero-alpha bitmap with non-zero RGB gets repaired & centered
        let mut zero_alpha = vec![0u8; 64 * 64 * 4];
        for y in 8..40 {
            for x in 16..48 {
                let idx = (y * 64 + x) * 4;
                zero_alpha[idx] = 80;
                zero_alpha[idx + 1] = 160;
                zero_alpha[idx + 2] = 255;
                zero_alpha[idx + 3] = 0;
            }
        }
        let repaired = RgbaImage::new(64, 64, zero_alpha)
            .unwrap()
            .normalize_for_dock(STANDARD_ICON_SIZE, STANDARD_ICON_CONTENT_FILL);
        let (rx0, ry0, rx1, ry1) = repaired.visible_bounds(16).expect("repaired bounds");
        assert!(((rx0 as f32 + rx1 as f32 + 1.0) * 0.5 - 64.0).abs() <= 0.5);
        assert!(((ry0 as f32 + ry1 as f32 + 1.0) * 0.5 - 64.0).abs() <= 0.5);

        // 5. IconCache replaces visually-empty extracted images with a normalized fallback
        let cache = IconCache::new(8);
        let empty = RgbaImage::new(64, 64, vec![0u8; 64 * 64 * 4]).unwrap();
        assert!(empty.is_visually_empty());
        let resolved = cache.get_or_extract("blank_app", || Some(empty));
        assert_eq!(resolved.width, STANDARD_ICON_SIZE);
        assert!(!resolved.is_visually_empty());
        let (fx0, fy0, fx1, fy1) = resolved.visible_bounds(16).expect("fallback bounds");
        assert!(((fx0 as f32 + fx1 as f32 + 1.0) * 0.5 - 64.0).abs() <= 0.5);
        assert!(((fy0 as f32 + fy1 as f32 + 1.0) * 0.5 - 64.0).abs() <= 0.5);
    }

    #[test]
    fn downscale_to_fit_preserves_aspect_ratio_and_bounds() {
        let mut pixels = vec![0u8; 1920 * 1080 * 4];
        for px in pixels.chunks_exact_mut(4) {
            px.copy_from_slice(&[40, 120, 220, 255]);
        }
        let img = RgbaImage::new(1920, 1080, pixels).unwrap();
        let small = img.downscale_to_fit(392, 256);
        assert!(small.width <= 392 && small.height <= 256);
        assert_eq!(small.width, 392);
        assert_eq!(small.height, 221);
        assert_eq!(&small.pixels[0..4], &[40, 120, 220, 255]);

        // Already smaller image is returned unchanged
        let tiny = RgbaImage::new(100, 80, vec![255; 100 * 80 * 4]).unwrap();
        assert_eq!(tiny.downscale_to_fit(392, 256), tiny);
    }
}
