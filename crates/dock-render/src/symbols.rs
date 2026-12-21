//! Monochrome status symbols (macOS menu bar / SF Symbols look): Tray chevron, Wi-Fi, Ethernet,
//! speaker and battery.
//!
//! Drawn procedurally with signed distance fields at the monitor's DPI scale, so they are crisp
//! at any scaling, need no icon font and look the same on Windows 10 and 11. Like text labels
//! they are white with alpha coverage and are tinted through `SpriteInstance::color`.

use dock_core::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusSymbol {
    /// "Show hidden icons" (notification area overflow).
    ChevronUp,
    /// Connected to Wi-Fi with 1..=3 signal bars.
    Wifi { bars: u8 },
    /// No network connection.
    WifiOff,
    /// Wired connection.
    Ethernet,
    /// Speaker with 0..=3 sound waves.
    Speaker { waves: u8 },
    SpeakerMuted,
    /// Battery outline; the charge level is a separate solid sprite (see [`battery_fill_rect`]).
    BatteryOutline,
    /// Charging bolt drawn over the battery.
    Bolt,
    /// macOS Control Center (two stacked toggle switches).
    ControlCenter,
    /// Small padlock for secured Wi-Fi networks.
    Lock,
    /// Bluetooth rune.
    Bluetooth,
    /// External display / projection monitor.
    Display,
    /// Crescent moon (Night Light).
    Moon,
    /// Notification bell.
    Bell,
}

/// Opacity of the inactive Wi-Fi bars and of the "no connection" glyph.
const DIM: f32 = 0.32;
/// Opacity of the battery outline (the fill is opaque, like macOS).
const BATTERY_OUTLINE_ALPHA: f32 = 0.5;

const BATTERY_BODY_CENTER: (f32, f32) = (11.4, 6.0);
const BATTERY_BODY_HALF: (f32, f32) = (10.6, 5.2);
const BATTERY_FILL_INSET: f32 = 2.2;

impl StatusSymbol {
    /// Size in logical pixels.
    pub fn size(self) -> (f32, f32) {
        match self {
            StatusSymbol::ChevronUp => (12.0, 12.0),
            StatusSymbol::Wifi { .. } | StatusSymbol::WifiOff => (18.0, 15.0),
            StatusSymbol::Ethernet => (16.0, 14.0),
            StatusSymbol::Speaker { .. } | StatusSymbol::SpeakerMuted => (19.0, 14.0),
            StatusSymbol::BatteryOutline => (25.0, 12.0),
            StatusSymbol::Bolt => (7.0, 10.0),
            StatusSymbol::ControlCenter => (16.0, 14.0),
            StatusSymbol::Lock => (11.0, 13.0),
            StatusSymbol::Bluetooth => (12.0, 15.0),
            StatusSymbol::Display => (16.0, 14.0),
            StatusSymbol::Moon => (14.0, 14.0),
            StatusSymbol::Bell => (14.0, 14.0),
        }
    }

    /// Atlas cache key (the atlas is reset whenever the DPI scale changes).
    pub fn atlas_key(self) -> String {
        format!("sym:{self:?}")
    }
}

/// Charge level rectangle inside a [`StatusSymbol::BatteryOutline`] drawn at `(x, y)`.
pub fn battery_fill_rect(x: f32, y: f32, percent: u8) -> Rect {
    let inner_w = (BATTERY_BODY_HALF.0 - BATTERY_FILL_INSET) * 2.0;
    let inner_h = (BATTERY_BODY_HALF.1 - BATTERY_FILL_INSET) * 2.0;
    let level = (percent.min(100) as f32 / 100.0).max(0.08);
    Rect::new(
        x + BATTERY_BODY_CENTER.0 - BATTERY_BODY_HALF.0 + BATTERY_FILL_INSET,
        y + BATTERY_BODY_CENTER.1 - BATTERY_BODY_HALF.1 + BATTERY_FILL_INSET,
        (inner_w * level).max(1.5),
        inner_h,
    )
}

/// Corner radius of [`battery_fill_rect`].
pub const BATTERY_FILL_RADIUS: f32 = 1.6;

/// Rasterizes `symbol` at `scale` (device pixels per logical pixel): `(width, height, rgba)`.
pub fn rasterize(symbol: StatusSymbol, scale: f32) -> (u32, u32, Vec<u8>) {
    let scale = if scale.is_finite() { scale.clamp(1.0, 4.0) } else { 1.0 };
    let (lw, lh) = symbol.size();
    let w = (lw * scale).round().max(1.0) as u32;
    let h = (lh * scale).round().max(1.0) as u32;
    let mut rgba = vec![0u8; (w * h * 4) as usize];
    for py in 0..h {
        for px in 0..w {
            let p = ((px as f32 + 0.5) / scale, (py as f32 + 0.5) / scale);
            let a = alpha_at(symbol, p, scale);
            if a > 0.0 {
                let i = ((py * w + px) * 4) as usize;
                rgba[i..i + 3].copy_from_slice(&[255, 255, 255]);
                rgba[i + 3] = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
    (w, h, rgba)
}

/// Coverage of a shape at distance `d` (logical px, negative inside), one-pixel ramp.
fn cover(d: f32, scale: f32) -> f32 {
    (0.5 - d * scale).clamp(0.0, 1.0)
}

fn alpha_at(symbol: StatusSymbol, p: (f32, f32), scale: f32) -> f32 {
    let c = |d: f32| cover(d, scale);
    match symbol {
        StatusSymbol::ChevronUp => c(sd_segment(p, (2.6, 8.0), (6.0, 4.3), 0.85)
            .min(sd_segment(p, (6.0, 4.3), (9.4, 8.0), 0.85))),
        StatusSymbol::Wifi { bars } => wifi(p, bars.clamp(1, 3), false, scale),
        StatusSymbol::WifiOff => wifi(p, 0, true, scale),
        StatusSymbol::Ethernet => {
            let d = sd_box(p, (8.0, 3.2), (3.0, 2.2), 0.9)
                .min(sd_segment(p, (8.0, 5.0), (8.0, 8.0), 0.7))
                .min(sd_segment(p, (3.5, 8.0), (12.5, 8.0), 0.7))
                .min(sd_segment(p, (3.5, 8.0), (3.5, 9.8), 0.7))
                .min(sd_segment(p, (12.5, 8.0), (12.5, 9.8), 0.7))
                .min(sd_box(p, (3.5, 11.4), (2.5, 1.9), 0.8))
                .min(sd_box(p, (12.5, 11.4), (2.5, 1.9), 0.8));
            c(d)
        }
        StatusSymbol::Speaker { waves } => {
            let mut d = speaker_body(p);
            for (i, radius) in [3.4f32, 6.2, 9.0].into_iter().enumerate() {
                if (i as u8) < waves.min(3) {
                    d = d.min(sd_arc(p, (7.4, 7.0), (1.0, 0.0), radius, 0.85, 40f32.to_radians()));
                }
            }
            c(d)
        }
        StatusSymbol::SpeakerMuted => {
            let x = sd_segment(p, (11.6, 5.0), (15.6, 9.0), 0.85)
                .min(sd_segment(p, (11.6, 9.0), (15.6, 5.0), 0.85));
            c(speaker_body(p).min(x))
        }
        StatusSymbol::BatteryOutline => {
            let body = sd_box(p, BATTERY_BODY_CENTER, BATTERY_BODY_HALF, 3.0).abs() - 0.6;
            let nub = sd_box(p, (23.3, 6.0), (1.0, 2.0), 1.0).max(-(p.0 - 22.6));
            c(body.min(nub)) * BATTERY_OUTLINE_ALPHA
        }
        StatusSymbol::Bolt => {
            let bolt = [(4.4, 0.4), (0.7, 5.6), (3.2, 5.6), (2.6, 9.6), (6.3, 4.3), (3.8, 4.3)];
            c(sd_polygon(p, &bolt) - 0.2)
        }
        StatusSymbol::ControlCenter => {
            // Top switch: outline capsule + knob on the left.
            let top_track = sd_box(p, (8.0, 3.8), (6.1, 2.3), 2.3).abs() - 0.55;
            let top_knob = sd_circle(p, (4.3, 3.8), 1.6);
            // Bottom switch: outline capsule + knob on the right.
            let bot_track = sd_box(p, (8.0, 10.2), (6.1, 2.3), 2.3).abs() - 0.55;
            let bot_knob = sd_circle(p, (11.7, 10.2), 1.6);
            c(top_track.min(top_knob).min(bot_track).min(bot_knob))
        }
        StatusSymbol::Lock => {
            let body = sd_box(p, (5.5, 8.8), (3.7, 2.8), 1.0);
            let shackle_arc = sd_arc(p, (5.5, 5.2), (0.0, -1.0), 2.2, 0.6, std::f32::consts::FRAC_PI_2);
            let shackle_l = sd_segment(p, (3.3, 5.2), (3.3, 6.4), 0.6);
            let shackle_r = sd_segment(p, (7.7, 5.2), (7.7, 6.4), 0.6);
            c(body.min(shackle_arc).min(shackle_l).min(shackle_r))
        }
        StatusSymbol::Bluetooth => {
            let stem = sd_segment(p, (6.0, 2.0), (6.0, 13.0), 0.7);
            let a = sd_segment(p, (6.0, 2.0), (9.4, 4.8), 0.7);
            let b = sd_segment(p, (9.4, 4.8), (2.8, 10.2), 0.7);
            let c_seg = sd_segment(p, (2.8, 4.8), (9.4, 10.2), 0.7);
            let d_seg = sd_segment(p, (9.4, 10.2), (6.0, 13.0), 0.7);
            c(stem.min(a).min(b).min(c_seg).min(d_seg))
        }
        StatusSymbol::Display => {
            let frame = sd_box(p, (8.0, 5.8), (6.2, 4.1), 1.4).abs() - 0.65;
            let stand = sd_segment(p, (8.0, 10.2), (8.0, 12.2), 0.75);
            let base = sd_segment(p, (5.0, 12.4), (11.0, 12.4), 0.7);
            c(frame.min(stand).min(base))
        }
        StatusSymbol::Moon => {
            let outer = sd_circle(p, (7.0, 7.2), 5.2);
            let cutout = sd_circle(p, (9.5, 5.4), 4.4);
            c(outer.max(-cutout))
        }
        StatusSymbol::Bell => {
            let dome = sd_circle(p, (7.0, 6.4), 3.6).max(p.1 - 9.4);
            let skirt = sd_box(p, (7.0, 8.2), (4.0, 1.5), 1.0);
            let brim = sd_segment(p, (2.4, 10.0), (11.6, 10.0), 0.75);
            let clapper = sd_circle(p, (7.0, 11.7), 1.15);
            let top = sd_circle(p, (7.0, 2.4), 0.8);
            c(dome.min(skirt).min(brim).min(clapper).min(top))
        }
    }
}

/// Wi-Fi fan: dot + three arcs opening upwards. `active` arcs are opaque, the rest dimmed;
/// `off` dims everything and crosses it out.
fn wifi(p: (f32, f32), active: u8, off: bool, scale: f32) -> f32 {
    let center = (9.0, 13.1);
    let slash = sd_segment(p, (3.2, 1.6), (14.8, 13.6), 0.85);
    // Knock the glyph out around the slash so the cross stays readable.
    let knock = |d: f32| if off { d.max(-(slash - 1.1)) } else { d };
    let mut alpha = cover(knock(sd_circle(p, center, 1.6)), scale) * if off { DIM } else { 1.0 };
    for (i, radius) in [4.7f32, 8.1, 11.5].into_iter().enumerate() {
        let d = knock(sd_arc(p, center, (0.0, -1.0), radius, 0.95, 42f32.to_radians()));
        let opacity = if !off && (i as u8) < active { 1.0 } else { DIM };
        alpha = alpha.max(cover(d, scale) * opacity);
    }
    if off {
        alpha = alpha.max(cover(slash, scale));
    }
    alpha
}

fn speaker_body(p: (f32, f32)) -> f32 {
    let body = [(1.6, 5.4), (3.9, 5.4), (6.8, 2.6), (6.8, 11.4), (3.9, 8.6), (1.6, 8.6)];
    sd_polygon(p, &body) - 0.6
}

fn length(v: (f32, f32)) -> f32 {
    (v.0 * v.0 + v.1 * v.1).sqrt()
}

fn sd_circle(p: (f32, f32), c: (f32, f32), r: f32) -> f32 {
    length((p.0 - c.0, p.1 - c.1)) - r
}

/// Capsule from `a` to `b` with radius `r` (a stroke with round caps).
fn sd_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32), r: f32) -> f32 {
    let pa = (p.0 - a.0, p.1 - a.1);
    let ba = (b.0 - a.0, b.1 - a.1);
    let len2 = (ba.0 * ba.0 + ba.1 * ba.1).max(1e-6);
    let t = ((pa.0 * ba.0 + pa.1 * ba.1) / len2).clamp(0.0, 1.0);
    length((pa.0 - ba.0 * t, pa.1 - ba.1 * t)) - r
}

/// Rounded box centered at `c` with half size `half` and corner radius `r`.
fn sd_box(p: (f32, f32), c: (f32, f32), half: (f32, f32), r: f32) -> f32 {
    let q = (
        (p.0 - c.0).abs() - half.0 + r,
        (p.1 - c.1).abs() - half.1 + r,
    );
    let outside = length((q.0.max(0.0), q.1.max(0.0)));
    outside + q.0.max(q.1).min(0.0) - r
}

/// Stroked circular arc (round caps) of `radius` around `c`, symmetric around the unit
/// direction `dir`, spanning `half_angle` on each side; `half_width` is half the stroke.
fn sd_arc(
    p: (f32, f32),
    c: (f32, f32),
    dir: (f32, f32),
    radius: f32,
    half_width: f32,
    half_angle: f32,
) -> f32 {
    let q = (p.0 - c.0, p.1 - c.1);
    let along = q.0 * dir.0 + q.1 * dir.1;
    let across = (q.0 * -dir.1 + q.1 * dir.0).abs();
    let (s, co) = half_angle.sin_cos();
    let d = if co * across > s * along {
        length((across - s * radius, along - co * radius))
    } else {
        (length((across, along)) - radius).abs()
    };
    d - half_width
}

/// Signed distance to a simple polygon (negative inside).
fn sd_polygon(p: (f32, f32), v: &[(f32, f32)]) -> f32 {
    let n = v.len();
    let dx = p.0 - v[0].0;
    let dy = p.1 - v[0].1;
    let mut d = dx * dx + dy * dy;
    let mut s = 1.0f32;
    let mut j = n - 1;
    for i in 0..n {
        let e = (v[j].0 - v[i].0, v[j].1 - v[i].1);
        let w = (p.0 - v[i].0, p.1 - v[i].1);
        let t = ((w.0 * e.0 + w.1 * e.1) / (e.0 * e.0 + e.1 * e.1).max(1e-6)).clamp(0.0, 1.0);
        let b = (w.0 - e.0 * t, w.1 - e.1 * t);
        d = d.min(b.0 * b.0 + b.1 * b.1);
        let c1 = p.1 >= v[i].1;
        let c2 = p.1 < v[j].1;
        let c3 = e.0 * w.1 > e.1 * w.0;
        if (c1 && c2 && c3) || (!c1 && !c2 && !c3) {
            s = -s;
        }
        j = i;
    }
    s * d.sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [StatusSymbol; 17] = [
        StatusSymbol::ChevronUp,
        StatusSymbol::Wifi { bars: 1 },
        StatusSymbol::Wifi { bars: 2 },
        StatusSymbol::Wifi { bars: 3 },
        StatusSymbol::WifiOff,
        StatusSymbol::Ethernet,
        StatusSymbol::Speaker { waves: 0 },
        StatusSymbol::Speaker { waves: 3 },
        StatusSymbol::SpeakerMuted,
        StatusSymbol::BatteryOutline,
        StatusSymbol::Bolt,
        StatusSymbol::ControlCenter,
        StatusSymbol::Lock,
        StatusSymbol::Bluetooth,
        StatusSymbol::Display,
        StatusSymbol::Moon,
        StatusSymbol::Bell,
    ];

    fn ink(symbol: StatusSymbol, scale: f32) -> (u32, u32, f32, Vec<u8>) {
        let (w, h, rgba) = rasterize(symbol, scale);
        let total: f32 = rgba.chunks(4).map(|px| px[3] as f32 / 255.0).sum();
        (w, h, total, rgba)
    }

    #[test]
    fn every_symbol_has_ink_and_scales_with_dpi() {
        for symbol in ALL {
            let (w, h, total, rgba) = ink(symbol, 1.0);
            let (lw, lh) = symbol.size();
            assert_eq!((w, h), (lw.round() as u32, lh.round() as u32), "{symbol:?}");
            assert!(total > 4.0, "{symbol:?} is empty");
            // Never fully opaque everywhere: it is a glyph, not a block.
            assert!(total < (w * h) as f32 * 0.8, "{symbol:?} is a blob");
            // White ink, coverage in alpha (tinted by the sprite colour).
            assert!(rgba.chunks(4).all(|px| px[3] == 0 || px[..3] == [255, 255, 255]));

            let (w2, h2, total2, _) = ink(symbol, 2.0);
            assert_eq!((w2, h2), ((lw * 2.0).round() as u32, (lh * 2.0).round() as u32));
            // Same shape: ~4x the ink at 2x scale.
            let ratio = total2 / total;
            assert!((3.0..5.0).contains(&ratio), "{symbol:?} ratio {ratio}");
        }
    }

    #[test]
    fn glyphs_stay_inside_their_box() {
        for symbol in ALL {
            let (w, h, rgba) = rasterize(symbol, 2.0);
            for x in 0..w {
                for y in [0, h - 1] {
                    let a = rgba[((y * w + x) * 4 + 3) as usize];
                    assert!(a < 200, "{symbol:?} touches the top/bottom edge at x={x}");
                }
            }
            for y in 0..h {
                for x in [0, w - 1] {
                    let a = rgba[((y * w + x) * 4 + 3) as usize];
                    assert!(a < 200, "{symbol:?} touches the left/right edge at y={y}");
                }
            }
        }
    }

    #[test]
    fn levels_change_the_amount_of_ink() {
        let wifi: Vec<f32> = (1..=3).map(|bars| ink(StatusSymbol::Wifi { bars }, 2.0).2).collect();
        assert!(wifi[0] < wifi[1] && wifi[1] < wifi[2]);
        let off = ink(StatusSymbol::WifiOff, 2.0).2;
        assert!(off < wifi[2]);

        let speaker: Vec<f32> = (0..=3).map(|waves| ink(StatusSymbol::Speaker { waves }, 2.0).2).collect();
        assert!(speaker.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn battery_fill_follows_the_charge_inside_the_outline() {
        let full = battery_fill_rect(100.0, 10.0, 100);
        let half = battery_fill_rect(100.0, 10.0, 50);
        let empty = battery_fill_rect(100.0, 10.0, 0);
        assert!((half.width * 2.0 - full.width).abs() < 0.01);
        assert!(empty.width > 0.0 && empty.width < half.width);
        let (w, h) = StatusSymbol::BatteryOutline.size();
        assert!(full.x > 100.0 && full.right() < 100.0 + w - 2.0);
        assert!(full.y > 10.0 && full.bottom() < 10.0 + h);
        assert_eq!(battery_fill_rect(0.0, 0.0, 250), battery_fill_rect(0.0, 0.0, 100));
    }

    #[test]
    fn polygon_and_arc_distances_have_the_right_sign() {
        let square = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        assert!(sd_polygon((2.0, 2.0), &square) < 0.0);
        assert!((sd_polygon((6.0, 2.0), &square) - 2.0).abs() < 1e-4);
        // On the arc's middle point (straight up from the center) the distance is -half_width.
        let d = sd_arc((0.0, -5.0), (0.0, 0.0), (0.0, -1.0), 5.0, 1.0, 0.7);
        assert!((d + 1.0).abs() < 1e-4);
        // Below the center (outside the aperture) it is far away.
        assert!(sd_arc((0.0, 5.0), (0.0, 0.0), (0.0, -1.0), 5.0, 1.0, 0.7) > 3.0);
    }
}
