//! Procedurally drawn glyphs for the Windows 11 buttons hosted in the Dock (Start, Search,
//! Task View, Widgets) and a generic document icon. Drawn with signed distance functions at the
//! requested pixel size so they stay crisp at any DPI; output is straight-alpha RGBA8.

use dock_core::SystemButton;

fn sd_round_rect(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - hw + r;
    let qy = (py - cy).abs() - hh + r;
    let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

fn coverage(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

fn blend(dst: &mut [u8], rgb: [f32; 3], a: f32) {
    if a <= 0.0 {
        return;
    }
    let da = dst[3] as f32 / 255.0;
    let out_a = a + da * (1.0 - a);
    for c in 0..3 {
        let dc = dst[c] as f32 / 255.0;
        let v = if out_a > 0.0 {
            (rgb[c] * a + dc * da * (1.0 - a)) / out_a
        } else {
            0.0
        };
        dst[c] = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    dst[3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// Renders the glyph of a Windows 11 taskbar button as a square RGBA8 image.
/// `dark` selects the stroke colour used for the monochrome glyphs (Task View, Search, Widgets).
pub fn system_button_icon(button: SystemButton, size: u32, dark: bool) -> Vec<u8> {
    let size = size.max(8);
    let s = size as f32;
    let mut px = vec![0u8; (size * size * 4) as usize];
    let fg = if dark { [0.96, 0.96, 0.98] } else { [0.12, 0.12, 0.14] };
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let idx = ((y * size + x) * 4) as usize;
            let dst = &mut px[idx..idx + 4];
            match button {
                SystemButton::Start => {
                    // Four-pane Windows logo with the Windows 11 blue gradient.
                    let gap = s * 0.035;
                    let pane = (s * 0.80 - gap) * 0.5;
                    let origin = s * 0.10;
                    let r = s * 0.025;
                    for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let cx = origin + pane * 0.5 + i as f32 * (pane + gap);
                        let cy = origin + pane * 0.5 + j as f32 * (pane + gap);
                        let d = sd_round_rect(fx, fy, cx, cy, pane * 0.5, pane * 0.5, r);
                        let t = ((fx + fy) / (2.0 * s)).clamp(0.0, 1.0);
                        let col = lerp3([0.33, 0.78, 1.0], [0.0, 0.40, 0.85], t);
                        blend(dst, col, coverage(d));
                    }
                }
                SystemButton::TaskView => {
                    // Two overlapping window outlines (back one offset up-right).
                    let stroke = (s * 0.055).max(1.2);
                    let back = sd_round_rect(fx, fy, s * 0.58, s * 0.40, s * 0.26, s * 0.20, s * 0.06);
                    let front = sd_round_rect(fx, fy, s * 0.42, s * 0.60, s * 0.26, s * 0.20, s * 0.06);
                    let back_ring = back.abs() - stroke * 0.5;
                    // Hide the back outline where the front window covers it.
                    let back_vis = if front < 0.0 { 1.0 } else { coverage(back_ring) };
                    let back_a = if front < -0.5 { 0.0 } else { back_vis.min(coverage(back_ring)) };
                    blend(dst, fg, back_a * 0.8);
                    blend(dst, fg, coverage(front.abs() - stroke * 0.5));
                }
                SystemButton::Search => {
                    let stroke = (s * 0.075).max(1.4);
                    let (cx, cy, r) = (s * 0.44, s * 0.44, s * 0.24);
                    let ring = (((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt() - r).abs() - stroke * 0.5;
                    blend(dst, fg, coverage(ring));
                    // Handle: segment from the ring edge to the bottom-right corner.
                    let (ax, ay) = (cx + r * 0.72, cy + r * 0.72);
                    let (bx, by) = (s * 0.82, s * 0.82);
                    let (vx, vy) = (bx - ax, by - ay);
                    let t = (((fx - ax) * vx + (fy - ay) * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
                    let d = ((fx - ax - vx * t).powi(2) + (fy - ay - vy * t).powi(2)).sqrt() - stroke * 0.65;
                    blend(dst, fg, coverage(d));
                }
                SystemButton::Widgets => {
                    // Blue left tile + amber right tiles (Windows 11 widgets glyph).
                    let r = s * 0.06;
                    let left = sd_round_rect(fx, fy, s * 0.32, s * 0.50, s * 0.20, s * 0.32, r);
                    let top = sd_round_rect(fx, fy, s * 0.72, s * 0.32, s * 0.16, s * 0.14, r);
                    let bottom = sd_round_rect(fx, fy, s * 0.72, s * 0.68, s * 0.16, s * 0.14, r);
                    blend(dst, [0.22, 0.56, 0.98], coverage(left));
                    blend(dst, [1.0, 0.72, 0.16], coverage(top));
                    blend(dst, [0.20, 0.80, 0.58], coverage(bottom));
                }
            }
        }
    }
    px
}

/// A plain document (or folder when `is_folder`) glyph used when the shell gives no icon.
pub fn generic_file_icon(size: u32, is_folder: bool) -> Vec<u8> {
    let size = size.max(8);
    let s = size as f32;
    let mut px = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let idx = ((y * size + x) * 4) as usize;
            let dst = &mut px[idx..idx + 4];
            if is_folder {
                let tab = sd_round_rect(fx, fy, s * 0.32, s * 0.27, s * 0.18, s * 0.08, s * 0.04);
                let body = sd_round_rect(fx, fy, s * 0.5, s * 0.56, s * 0.40, s * 0.28, s * 0.06);
                blend(dst, [0.98, 0.76, 0.26], coverage(tab));
                blend(dst, [1.0, 0.84, 0.38], coverage(body));
            } else {
                let body = sd_round_rect(fx, fy, s * 0.5, s * 0.5, s * 0.30, s * 0.40, s * 0.05);
                blend(dst, [0.55, 0.57, 0.62], coverage(body + 1.0));
                blend(dst, [0.97, 0.97, 0.98], coverage(body + 2.0));
                for line in 0..4 {
                    let ly = s * (0.34 + line as f32 * 0.11);
                    let d = sd_round_rect(fx, fy, s * 0.5, ly, s * 0.18, s * 0.015, s * 0.01);
                    blend(dst, [0.62, 0.65, 0.72], coverage(d));
                }
            }
        }
    }
    px
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alpha_coverage(px: &[u8]) -> f32 {
        px.chunks(4).map(|p| p[3] as f32 / 255.0).sum::<f32>() / (px.len() / 4) as f32
    }

    #[test]
    fn system_icons_have_visible_glyphs_with_transparent_corners() {
        for b in SystemButton::ALL {
            for dark in [true, false] {
                let px = system_button_icon(b, 64, dark);
                assert_eq!(px.len(), 64 * 64 * 4);
                let cov = alpha_coverage(&px);
                assert!(cov > 0.05 && cov < 0.9, "{b:?} coverage {cov}");
                // Top-left corner pixel is transparent
                assert_eq!(px[3], 0, "{b:?}");
            }
        }
        // Start logo is blue-ish in the middle of the first pane
        let start = system_button_icon(SystemButton::Start, 64, true);
        let i = ((20 * 64 + 20) * 4) as usize;
        assert!(start[i + 2] > start[i] && start[i + 3] == 255);
    }

    #[test]
    fn generic_file_and_folder_icons() {
        assert!(alpha_coverage(&generic_file_icon(32, false)) > 0.2);
        assert!(alpha_coverage(&generic_file_icon(32, true)) > 0.2);
    }
}
