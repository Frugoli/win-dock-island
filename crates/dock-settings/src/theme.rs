use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke,
    TextStyle, Visuals,
};
use std::sync::Arc;

/// Custom `FontFamily` backed by Segoe UI Semibold on Windows 11 (falls back cleanly on Linux).
pub const FONT_SEMIBOLD: &str = "win11_semibold";

/// Returns the `FontFamily` for Windows 11 Semibold.
pub fn semibold_family() -> FontFamily {
    FontFamily::Name(Arc::from(FONT_SEMIBOLD))
}

/// Returns the `FontId` for the Windows 11 Semibold weight.
pub fn semibold_font(size: f32) -> FontId {
    FontId::new(size, semibold_family())
}

/// Returns the `FontId` for the Windows 11 Regular weight.
pub fn regular_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

/// Windows 11 Fluent Design 2 (WinUI 3 Settings) color tokens.
#[derive(Debug, Clone)]
pub struct Win11Palette {
    pub dark: bool,
    /// Active font family for headings and emphasized labels (`win11_semibold` once loaded,
    /// falling back to `Proportional` on a first frame before `ctx.set_fonts` takes effect).
    pub semibold_family: FontFamily,
    /// Mica / SolidBackgroundFillColorBase — window & sidebar backdrop.
    pub backdrop: Color32,
    /// CardBackgroundFillColorDefault — primary SettingsCard fill.
    pub card_bg: Color32,
    /// CardBackgroundFillColorSecondary — hover or nested sub-card fill.
    pub card_bg_hover: Color32,
    /// Subtle nested section background inside an expander card.
    pub card_sub_bg: Color32,
    /// CardStrokeColorDefault — hairline 1 px card outline.
    pub card_border: Color32,
    /// DividerStrokeColorDefault — subtle horizontal/vertical divider.
    pub divider: Color32,
    /// TextFillColorPrimary.
    pub text_primary: Color32,
    /// TextFillColorSecondary.
    pub text_secondary: Color32,
    /// TextFillColorTertiary / disabled.
    pub text_tertiary: Color32,
    /// SystemAccentColor (Light) / SystemAccentColorLight2 (Dark).
    pub accent: Color32,
    /// Hover state of accent controls.
    pub accent_hover: Color32,
    /// Pressed state of accent controls.
    pub accent_pressed: Color32,
    /// Text / glyph drawn on top of `accent` fill.
    pub on_accent: Color32,
    /// ControlFillColorDefault — buttons, inputs, segmented base.
    pub control_bg: Color32,
    /// ControlFillColorSecondary — hover fill.
    pub control_bg_hover: Color32,
    /// ControlFillColorTertiary — pressed / subtle container fill.
    pub control_bg_pressed: Color32,
    /// ControlStrokeColorDefault.
    pub control_border: Color32,
    /// Stronger border for focused/hovered controls.
    pub control_border_strong: Color32,
    /// NavigationView selected item fill.
    pub nav_selected_bg: Color32,
    /// NavigationView hovered item fill.
    pub nav_hover_bg: Color32,
    /// Toggle switch track when OFF.
    pub toggle_off_bg: Color32,
    /// Toggle switch border when OFF.
    pub toggle_off_border: Color32,
    /// Toggle switch knob when OFF.
    pub toggle_off_knob: Color32,
    /// Slider unfilled track.
    pub slider_track: Color32,
    /// Slider outer thumb ring fill.
    pub slider_thumb_outer: Color32,
    /// Slider outer thumb border.
    pub slider_thumb_border: Color32,
    /// InfoBar background & border.
    pub info_bg: Color32,
    pub info_border: Color32,
    /// Caution / emergency action palette.
    pub danger_bg: Color32,
    pub danger_bg_hover: Color32,
    pub danger_border: Color32,
    pub danger_text: Color32,
}

impl Win11Palette {
    pub fn semibold(&self, size: f32) -> FontId {
        FontId::new(size, self.semibold_family.clone())
    }

    pub fn regular(&self, size: f32) -> FontId {
        FontId::new(size, FontFamily::Proportional)
    }

    pub fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                dark: true,
                semibold_family: FontFamily::Proportional,
                backdrop: Color32::from_rgb(32, 32, 32),                // #202020
                card_bg: Color32::from_rgb(43, 43, 43),                 // #2B2B2B
                card_bg_hover: Color32::from_rgb(50, 50, 50),           // #323232
                card_sub_bg: Color32::from_rgb(38, 38, 38),             // #262626
                card_border: Color32::from_rgb(55, 55, 55),             // #373737
                divider: Color32::from_rgba_unmultiplied(255, 255, 255, 18),
                text_primary: Color32::from_rgb(255, 255, 255),
                text_secondary: Color32::from_rgb(198, 198, 198),       // #C6C6C6
                text_tertiary: Color32::from_rgb(148, 148, 148),        // #949494
                accent: Color32::from_rgb(96, 205, 255),                // #60CDFF
                accent_hover: Color32::from_rgb(115, 212, 255),
                accent_pressed: Color32::from_rgb(76, 184, 235),
                on_accent: Color32::from_rgb(0, 26, 40),
                control_bg: Color32::from_rgb(53, 53, 53),              // #353535
                control_bg_hover: Color32::from_rgb(61, 61, 61),        // #3D3D3D
                control_bg_pressed: Color32::from_rgb(45, 45, 45),      // #2D2D2D
                control_border: Color32::from_rgb(70, 70, 70),
                control_border_strong: Color32::from_rgb(95, 95, 95),
                nav_selected_bg: Color32::from_rgb(45, 45, 45),         // #2D2D2D
                nav_hover_bg: Color32::from_rgb(41, 41, 41),            // #292929
                toggle_off_bg: Color32::from_rgb(36, 36, 36),
                toggle_off_border: Color32::from_rgb(154, 154, 154),
                toggle_off_knob: Color32::from_rgb(206, 206, 206),
                slider_track: Color32::from_rgb(110, 110, 110),
                slider_thumb_outer: Color32::from_rgb(69, 69, 69),
                slider_thumb_border: Color32::from_rgb(90, 90, 90),
                info_bg: Color32::from_rgb(36, 48, 58),
                info_border: Color32::from_rgb(62, 108, 138),
                danger_bg: Color32::from_rgb(64, 34, 36),
                danger_bg_hover: Color32::from_rgb(80, 40, 43),
                danger_border: Color32::from_rgb(138, 66, 70),
                danger_text: Color32::from_rgb(255, 178, 180),
            }
        } else {
            Self {
                dark: false,
                semibold_family: FontFamily::Proportional,
                backdrop: Color32::from_rgb(243, 243, 243),             // #F3F3F3
                card_bg: Color32::from_rgb(251, 251, 251),              // #FBFBFB
                card_bg_hover: Color32::from_rgb(246, 246, 246),        // #F6F6F6
                card_sub_bg: Color32::from_rgb(247, 247, 247),          // #F7F7F7
                card_border: Color32::from_rgb(229, 229, 229),          // #E5E5E5
                divider: Color32::from_rgba_unmultiplied(0, 0, 0, 16),
                text_primary: Color32::from_rgb(26, 26, 26),            // #1A1A1A
                text_secondary: Color32::from_rgb(92, 92, 92),          // #5C5C5C
                text_tertiary: Color32::from_rgb(134, 134, 134),        // #868686
                accent: Color32::from_rgb(0, 95, 184),                  // #005FB8
                accent_hover: Color32::from_rgb(24, 111, 194),
                accent_pressed: Color32::from_rgb(0, 79, 154),
                on_accent: Color32::from_rgb(255, 255, 255),
                control_bg: Color32::from_rgb(255, 255, 255),
                control_bg_hover: Color32::from_rgb(249, 249, 249),
                control_bg_pressed: Color32::from_rgb(242, 242, 242),
                control_border: Color32::from_rgb(218, 218, 218),
                control_border_strong: Color32::from_rgb(185, 185, 185),
                nav_selected_bg: Color32::from_rgb(234, 234, 234),      // #EAEAEA
                nav_hover_bg: Color32::from_rgb(237, 237, 237),         // #EDEDED
                toggle_off_bg: Color32::from_rgb(245, 245, 245),
                toggle_off_border: Color32::from_rgb(134, 134, 134),
                toggle_off_knob: Color32::from_rgb(92, 92, 92),
                slider_track: Color32::from_rgb(156, 156, 156),
                slider_thumb_outer: Color32::from_rgb(255, 255, 255),
                slider_thumb_border: Color32::from_rgb(206, 206, 206),
                info_bg: Color32::from_rgb(238, 246, 253),
                info_border: Color32::from_rgb(186, 214, 242),
                danger_bg: Color32::from_rgb(253, 236, 238),
                danger_bg_hover: Color32::from_rgb(250, 222, 226),
                danger_border: Color32::from_rgb(228, 168, 174),
                danger_text: Color32::from_rgb(168, 28, 38),
            }
        }
    }
}

fn read_first_font(candidates: &[&str]) -> Option<Vec<u8>> {
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path)
            && !bytes.is_empty()
        {
            return Some(bytes);
        }
    }
    None
}

/// Loads native Windows 11 typography (Segoe UI Regular, Semibold, and Symbol fallback) into
/// the `egui::Context` once per context lifetime. On non-Windows hosts (e.g. headless Linux
/// tests), falls back to system sans-serif fonts and `egui`'s bundled fonts.
pub fn install_win11_fonts(ctx: &egui::Context) {
    let flag_id = egui::Id::new("win11_fonts_installed_v1");
    let already_loaded = ctx.data(|d| d.get_temp::<bool>(flag_id).unwrap_or(false));
    if already_loaded {
        return;
    }

    let mut fonts = FontDefinitions::default();

    let regular_bytes = read_first_font(&[
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ]);

    let semibold_bytes = read_first_font(&[
        r"C:\Windows\Fonts\seguisb.ttf",
        r"C:\Windows\Fonts\segoeuib.ttf",
        "/usr/share/fonts/truetype/ubuntu/Ubuntu-M.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    ]);

    let symbol_bytes = read_first_font(&[
        r"C:\Windows\Fonts\seguisym.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ]);

    let mono_bytes = read_first_font(&[
        r"C:\Windows\Fonts\consola.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ]);

    let mut semibold_chain: Vec<String> = Vec::new();

    if let Some(bytes) = regular_bytes {
        fonts
            .font_data
            .insert("win11_regular".into(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "win11_regular".into());
    }

    if let Some(bytes) = semibold_bytes {
        fonts.font_data.insert(
            "win11_semibold_face".into(),
            Arc::new(FontData::from_owned(bytes)),
        );
        semibold_chain.push("win11_semibold_face".into());
    }

    if let Some(bytes) = symbol_bytes {
        fonts
            .font_data
            .insert("win11_symbol".into(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .push("win11_symbol".into());
    }

    if let Some(bytes) = mono_bytes {
        fonts
            .font_data
            .insert("win11_mono".into(), Arc::new(FontData::from_owned(bytes)));
        fonts
            .families
            .entry(FontFamily::Monospace)
            .or_default()
            .insert(0, "win11_mono".into());
    }

    // Build the dedicated Semibold family so headings & card titles use true Segoe UI Semibold,
    // falling back to Proportional (Regular + symbols + egui defaults) for any missing glyph.
    if let Some(prop) = fonts.families.get(&FontFamily::Proportional).cloned() {
        for name in prop {
            if !semibold_chain.contains(&name) {
                semibold_chain.push(name);
            }
        }
    }
    fonts.families.insert(
        FontFamily::Name(Arc::from(FONT_SEMIBOLD)),
        semibold_chain,
    );

    ctx.set_fonts(fonts);
    ctx.data_mut(|d| d.insert_temp(flag_id, true));
    ctx.request_repaint();
}

/// Applies Windows 11 Fluent Design 2 visuals, typography scale, and spacing to `ctx`.
pub fn apply_win11_theme(ctx: &egui::Context, dark: bool) -> Win11Palette {
    install_win11_fonts(ctx);
    let mut palette = Win11Palette::for_mode(dark);

    let sb_fam = semibold_family();
    let has_semibold = ctx.fonts(|f| f.families().contains(&sb_fam));
    if has_semibold {
        palette.semibold_family = sb_fam;
    }

    let mut style = (*ctx.style()).clone();

    // Windows 11 Fluent Type Ramp
    style
        .text_styles
        .insert(TextStyle::Heading, palette.semibold(26.0));
    style.text_styles.insert(TextStyle::Body, regular_font(13.5));
    style.text_styles.insert(TextStyle::Button, regular_font(13.5));
    style.text_styles.insert(TextStyle::Small, regular_font(12.0));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace));

    // Fluent spacing & slim Win11 scrollbars
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(14.0, 6.0);
    style.spacing.window_margin = Margin::same(0);
    style.spacing.scroll = egui::style::ScrollStyle {
        bar_width: 6.0,
        handle_min_length: 28.0,
        bar_inner_margin: 4.0,
        bar_outer_margin: 2.0,
        floating: true,
        floating_width: 3.0,
        floating_allocated_width: 6.0,
        ..egui::style::ScrollStyle::default()
    };

    let mut visuals = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = palette.backdrop;
    visuals.window_fill = palette.card_bg;
    visuals.extreme_bg_color = palette.control_bg;
    visuals.faint_bg_color = palette.card_sub_bg;
    visuals.override_text_color = Some(palette.text_primary);
    visuals.hyperlink_color = palette.accent;
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(8);

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(
        palette.accent.r(),
        palette.accent.g(),
        palette.accent.b(),
        if dark { 80 } else { 56 },
    );
    visuals.selection.stroke = Stroke::new(1.0_f32, palette.accent);

    // Noninteractive (separators, frames)
    visuals.widgets.noninteractive.bg_fill = palette.card_bg;
    visuals.widgets.noninteractive.weak_bg_fill = palette.card_bg;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, palette.divider);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    // Inactive controls (buttons, text inputs)
    visuals.widgets.inactive.bg_fill = palette.control_bg;
    visuals.widgets.inactive.weak_bg_fill = palette.control_bg;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, palette.control_border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(5);

    // Hovered controls
    visuals.widgets.hovered.bg_fill = palette.control_bg_hover;
    visuals.widgets.hovered.weak_bg_fill = palette.control_bg_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, palette.control_border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(5);
    visuals.widgets.hovered.expansion = 0.0;

    // Active / pressed controls
    visuals.widgets.active.bg_fill = palette.control_bg_pressed;
    visuals.widgets.active.weak_bg_fill = palette.control_bg_pressed;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, palette.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(5);
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = palette.control_bg_hover;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, palette.accent);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.open.corner_radius = CornerRadius::same(5);

    style.visuals = visuals;
    ctx.set_style(style);

    palette
}
