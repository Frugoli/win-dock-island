use dock_core::VisualPreset;

/// Color & material parameters for rendering the macOS glass Dock and overlays.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlassPalette {
    pub tint_rgba: [f32; 4],
    pub border_outer_rgba: [f32; 4],
    pub border_inner_specular_rgba: [f32; 4],
    pub divider_rgba: [f32; 4],
    pub indicator_rgba: [f32; 4],
    pub shadow_rgba: [f32; 4],
    pub popup_bg_rgba: [f32; 4],
    pub icon_bg_rgba: [f32; 4],
    pub icon_bg_rim_alpha: f32,
    pub text_rgba: [f32; 4],
    pub accent_rgba: [f32; 4],
    pub refraction_strength: f32,
    pub noise_amount: f32,
}

impl GlassPalette {
    /// Resolves authentic macOS Sonoma Glass, Liquid Glass, or Windows 11 Mica material colors.
    pub fn resolve(preset: VisualPreset, is_dark: bool, user_opacity: f32) -> Self {
        let opacity = user_opacity.clamp(0.15, 0.95);
        match (preset, is_dark) {
            (VisualPreset::SonomaGlass, true) => Self {
                tint_rgba: [0.11, 0.12, 0.15, opacity],
                border_outer_rgba: [0.02, 0.02, 0.03, 0.55],
                border_inner_specular_rgba: [1.0, 1.0, 1.0, 0.24],
                divider_rgba: [1.0, 1.0, 1.0, 0.22],
                indicator_rgba: [0.95, 0.96, 1.0, 0.92],
                shadow_rgba: [0.0, 0.0, 0.0, 0.42],
                popup_bg_rgba: [0.13, 0.14, 0.18, (opacity + 0.34).min(0.92)],
                icon_bg_rgba: [0.22, 0.24, 0.29, 0.52],
                icon_bg_rim_alpha: 0.24,
                text_rgba: [0.96, 0.97, 0.99, 0.98],
                accent_rgba: [0.24, 0.56, 1.0, 1.0],
                refraction_strength: 0.18,
                noise_amount: 0.015,
            },
            (VisualPreset::SonomaGlass, false) => Self {
                tint_rgba: [0.94, 0.95, 0.98, opacity],
                border_outer_rgba: [0.12, 0.14, 0.18, 0.16],
                border_inner_specular_rgba: [1.0, 1.0, 1.0, 0.72],
                divider_rgba: [0.15, 0.17, 0.22, 0.24],
                indicator_rgba: [0.18, 0.20, 0.25, 0.88],
                shadow_rgba: [0.05, 0.08, 0.14, 0.22],
                popup_bg_rgba: [0.96, 0.97, 0.99, (opacity + 0.38).min(0.95)],
                icon_bg_rgba: [1.0, 1.0, 1.0, 0.68],
                icon_bg_rim_alpha: 0.55,
                text_rgba: [0.10, 0.11, 0.14, 0.96],
                accent_rgba: [0.05, 0.46, 0.98, 1.0],
                refraction_strength: 0.20,
                noise_amount: 0.012,
            },
            (VisualPreset::LiquidGlass, true) => Self {
                tint_rgba: [0.14, 0.17, 0.22, (opacity * 0.72).max(0.16)],
                border_outer_rgba: [0.0, 0.0, 0.0, 0.35],
                border_inner_specular_rgba: [0.92, 0.97, 1.0, 0.52],
                divider_rgba: [1.0, 1.0, 1.0, 0.30],
                indicator_rgba: [1.0, 1.0, 1.0, 0.96],
                shadow_rgba: [0.0, 0.0, 0.0, 0.48],
                popup_bg_rgba: [0.12, 0.15, 0.20, (opacity + 0.22).min(0.86)],
                icon_bg_rgba: [0.24, 0.28, 0.35, 0.44],
                icon_bg_rim_alpha: 0.38,
                text_rgba: [0.98, 0.99, 1.0, 1.0],
                accent_rgba: [0.35, 0.68, 1.0, 1.0],
                refraction_strength: 0.48,
                noise_amount: 0.010,
            },
            (VisualPreset::LiquidGlass, false) => Self {
                tint_rgba: [0.97, 0.98, 1.0, (opacity * 0.68).max(0.18)],
                border_outer_rgba: [0.20, 0.24, 0.30, 0.18],
                border_inner_specular_rgba: [1.0, 1.0, 1.0, 0.88],
                divider_rgba: [0.12, 0.16, 0.22, 0.26],
                indicator_rgba: [0.14, 0.16, 0.20, 0.90],
                shadow_rgba: [0.04, 0.08, 0.16, 0.24],
                popup_bg_rgba: [0.98, 0.99, 1.0, (opacity + 0.26).min(0.90)],
                icon_bg_rgba: [1.0, 1.0, 1.0, 0.60],
                icon_bg_rim_alpha: 0.68,
                text_rgba: [0.08, 0.10, 0.13, 0.96],
                accent_rgba: [0.05, 0.48, 0.98, 1.0],
                refraction_strength: 0.52,
                noise_amount: 0.010,
            },
            (VisualPreset::Win11Mica, true) => Self {
                tint_rgba: [0.13, 0.13, 0.14, (opacity + 0.22).min(0.90)],
                border_outer_rgba: [0.0, 0.0, 0.0, 0.45],
                border_inner_specular_rgba: [1.0, 1.0, 1.0, 0.14],
                divider_rgba: [1.0, 1.0, 1.0, 0.16],
                indicator_rgba: [0.46, 0.74, 1.0, 0.98],
                shadow_rgba: [0.0, 0.0, 0.0, 0.38],
                popup_bg_rgba: [0.16, 0.16, 0.17, 0.92],
                icon_bg_rgba: [0.22, 0.22, 0.24, 0.62],
                icon_bg_rim_alpha: 0.16,
                text_rgba: [0.96, 0.96, 0.96, 0.98],
                accent_rgba: [0.38, 0.69, 1.0, 1.0],
                refraction_strength: 0.08,
                noise_amount: 0.018,
            },
            (VisualPreset::Win11Mica, false) => Self {
                tint_rgba: [0.95, 0.95, 0.96, (opacity + 0.26).min(0.92)],
                border_outer_rgba: [0.0, 0.0, 0.0, 0.12],
                border_inner_specular_rgba: [1.0, 1.0, 1.0, 0.60],
                divider_rgba: [0.0, 0.0, 0.0, 0.16],
                indicator_rgba: [0.0, 0.40, 0.78, 0.95],
                shadow_rgba: [0.0, 0.0, 0.0, 0.18],
                popup_bg_rgba: [0.97, 0.97, 0.98, 0.95],
                icon_bg_rgba: [1.0, 1.0, 1.0, 0.78],
                icon_bg_rim_alpha: 0.48,
                text_rgba: [0.10, 0.10, 0.11, 0.96],
                accent_rgba: [0.0, 0.40, 0.78, 1.0],
                refraction_strength: 0.08,
                noise_amount: 0.014,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_all_presets_and_themes_with_valid_ranges() {
        for preset in [
            VisualPreset::SonomaGlass,
            VisualPreset::LiquidGlass,
            VisualPreset::Win11Mica,
        ] {
            for dark in [true, false] {
                let p = GlassPalette::resolve(preset, dark, 0.45);
                assert!(p.tint_rgba[3] >= 0.15 && p.tint_rgba[3] <= 0.95);
                assert!(p.icon_bg_rgba[3] >= 0.30 && p.icon_bg_rgba[3] <= 0.90);
                assert!(p.icon_bg_rim_alpha > 0.0 && p.icon_bg_rim_alpha <= 1.0);
                assert!(p.refraction_strength > 0.0);
                assert!(p.noise_amount > 0.0);
            }
        }
        let sonoma = GlassPalette::resolve(VisualPreset::SonomaGlass, true, 0.42);
        let liquid = GlassPalette::resolve(VisualPreset::LiquidGlass, true, 0.42);
        assert!(liquid.refraction_strength > sonoma.refraction_strength);
        assert!(liquid.border_inner_specular_rgba[3] > sonoma.border_inner_specular_rgba[3]);
    }
}
