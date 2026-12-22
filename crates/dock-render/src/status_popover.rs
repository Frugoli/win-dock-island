//! Native macOS-style vibrant glass popovers for the top status bar icons (Network, Sound,
//! Battery, Control Center, and Calendar). Rendered directly on the Dock's GPU overlay under
//! each icon so they open instantaneously with zero bottom-screen flicker.

use crate::atlas::{TextWeight, TextureAtlas};
use crate::palette::GlassPalette;
use crate::scene::{
    panel, push_symbol, push_text, solid, MenuColors, SpriteInstance, TextAlign,
};
use crate::symbols::StatusSymbol;
use dock_core::{top_bar_height, Rect};

const POPOVER_RADIUS: f32 = 14.0;
const POPOVER_SHADOW_PAD: f32 = 18.0;
const POPOVER_TOP_GAP: f32 = 8.0;
const PAD: f32 = 12.0;
const ROW_H: f32 = 30.0;
const FOOTER_ROW_H: f32 = 26.0;
const HEADER_H: f32 = 24.0;
const SECTION_H: f32 = 20.0;
const SEP_H: f32 = 11.0;
const SLIDER_H: f32 = 24.0;

const ACCENT_GREEN: [f32; 4] = [0.20, 0.78, 0.35, 1.0];
const ACCENT_RED: [f32; 4] = [1.0, 0.27, 0.23, 1.0];

/// Which top-bar popover is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusPopoverKind {
    Network,
    Sound,
    Battery,
    ControlCenter,
    Calendar,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusPopoverAudioDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusPopoverWifiNetwork {
    pub ssid: String,
    pub signal_percent: u8,
    pub secured: bool,
    pub connected: bool,
    pub has_profile: bool,
}

/// What the Network popover says while it has no Wi-Fi network to list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StatusPopoverWifiNotice {
    #[default]
    Searching,
    NoneFound,
    LocationDenied,
    RadioOff,
    Unavailable,
}

impl StatusPopoverWifiNotice {
    /// Text of the row, and the settings page that solves it (the row is then a button).
    pub fn text_and_uri(self) -> (&'static str, Option<&'static str>) {
        match self {
            Self::Searching => ("Procurando redes Wi-Fi…", None),
            Self::NoneFound => ("Nenhuma rede Wi-Fi encontrada", None),
            Self::LocationDenied => {
                ("Permita a localização para ver as redes…", Some("ms-settings:privacy-location"))
            }
            Self::RadioOff => ("Wi-Fi desligado. Ativar…", Some("ms-settings:network-wifi")),
            Self::Unavailable => {
                ("Não foi possível listar as redes…", Some("ms-settings:network-wifi"))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusPopoverPowerPlan {
    pub id: String,
    pub name: String,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusPopoverCalendarCell {
    pub day: u32,
    pub in_month: bool,
    pub is_today: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusPopoverCalendar {
    pub time_text: String,
    pub full_date_text: String,
    pub month_title: String,
    pub is_current_month: bool,
    /// 42 cells (6 weeks × 7 days, Sunday..Saturday).
    pub cells: Vec<StatusPopoverCalendarCell>,
}

/// Interactive actions emitted by clicking controls inside a status popover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusPopoverAction {
    ToggleMute,
    SelectAudioOutput(String),
    ConnectWifi(String),
    DisconnectWifi,
    RefreshWifi,
    SelectPowerPlan(String),
    SwitchPopover(StatusPopoverKind),
    OpenUri(String),
    TriggerProjectMenu,
    OpenNotifications,
    OpenDockSettings,
    CalendarPrevMonth,
    CalendarNextMonth,
    CalendarToday,
}

/// Complete render data for an open status bar popover.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusPopoverModel {
    pub kind: StatusPopoverKind,
    /// Screen-space rect of the status icon that opened this popover.
    pub anchor_rect: Rect,
    /// Dock `window_gap`, used to align right edge and top bar bottom.
    pub gap: f32,
    /// Open animation progress (`0.0..=1.0`).
    pub appear: f32,
    /// Currently hovered action button (if any).
    pub hovered: Option<StatusPopoverAction>,
    // Network data
    pub network_symbol: StatusSymbol,
    pub network_connected: bool,
    pub network_is_wifi: bool,
    pub has_wifi_adapter: bool,
    pub active_network_name: Option<String>,
    pub network_subtitle: String,
    pub wifi_networks: Vec<StatusPopoverWifiNetwork>,
    /// Shown instead of the list while `wifi_networks` is empty.
    pub wifi_notice: StatusPopoverWifiNotice,
    // Sound data
    pub volume_percent: Option<u8>,
    pub volume_muted: bool,
    pub audio_outputs: Vec<StatusPopoverAudioDevice>,
    /// The output devices were not read yet (`audio_outputs` is empty meanwhile).
    pub audio_outputs_loading: bool,
    // Battery data
    pub battery_percent: Option<u8>,
    pub battery_charging: bool,
    pub battery_subtitle: String,
    pub power_plans: Vec<StatusPopoverPowerPlan>,
    // Calendar data
    pub calendar: Option<StatusPopoverCalendar>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatusPopoverButton {
    pub rect: Rect,
    pub action: StatusPopoverAction,
}

/// Laid-out hit-testable geometry of the open status popover.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusPopoverLayout {
    pub kind: StatusPopoverKind,
    pub container_rect: Rect,
    pub volume_slider_rect: Option<Rect>,
    pub buttons: Vec<StatusPopoverButton>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StatusPopoverHit {
    VolumeSlider(Rect),
    Button(StatusPopoverAction),
    Inside,
    Outside,
}

impl StatusPopoverLayout {
    pub fn hit_test(&self, px: f32, py: f32) -> StatusPopoverHit {
        if let Some(slider) = self.volume_slider_rect
            && slider.contains(px, py)
        {
            return StatusPopoverHit::VolumeSlider(slider);
        }
        if let Some(btn) = self.buttons.iter().find(|b| b.rect.contains(px, py)) {
            return StatusPopoverHit::Button(btn.action.clone());
        }
        if self.container_rect.contains(px, py) {
            StatusPopoverHit::Inside
        } else {
            StatusPopoverHit::Outside
        }
    }

    pub fn volume_percent_at(&self, px: f32) -> Option<u8> {
        let slider = self.volume_slider_rect?;
        let t = ((px - slider.x) / slider.width.max(1.0)).clamp(0.0, 1.0);
        Some((t * 100.0).round() as u8)
    }
}

fn with_alpha(mut c: [f32; 4], mul: f32) -> [f32; 4] {
    c[3] *= mul;
    c
}

fn surface_fill(is_dark: bool, alpha: f32) -> [f32; 4] {
    if is_dark {
        [1.0, 1.0, 1.0, 0.08 * alpha]
    } else {
        [0.0, 0.0, 0.0, 0.06 * alpha]
    }
}

fn hover_fill(is_dark: bool, alpha: f32) -> [f32; 4] {
    if is_dark {
        [1.0, 1.0, 1.0, 0.14 * alpha]
    } else {
        [0.0, 0.0, 0.0, 0.10 * alpha]
    }
}

fn muted_text(is_dark: bool, alpha: f32) -> [f32; 4] {
    if is_dark {
        [1.0, 1.0, 1.0, 0.58 * alpha]
    } else {
        [0.0, 0.0, 0.0, 0.55 * alpha]
    }
}

fn popover_rect(
    screen_width: f32,
    screen_height: f32,
    anchor: Rect,
    gap: f32,
    width: f32,
    height: f32,
) -> Rect {
    let margin = gap.max(8.0);
    let top = top_bar_height(gap).max(anchor.bottom()) + POPOVER_TOP_GAP;
    // Right-align with the clicked icon (like macOS menu bar popovers), clamped to screen edges.
    let x = (anchor.right() - width)
        .min(screen_width - margin - width)
        .max(margin)
        .round();
    let y = top.min((screen_height - margin - height).max(margin)).round();
    Rect::new(x, y, width, height)
}

fn wifi_bars(signal_percent: u8) -> u8 {
    match signal_percent {
        67.. => 3,
        34..=66 => 2,
        _ => 1,
    }
}

/// Renders `model` into `sprites` and returns its hit-testable layout.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_status_popover(
    sprites: &mut Vec<SpriteInstance>,
    atlas: &mut TextureAtlas,
    screen_width: f32,
    screen_height: f32,
    model: &StatusPopoverModel,
    palette: &GlassPalette,
    colors: &MenuColors,
    is_dark: bool,
    white_uv: [f32; 4],
) -> StatusPopoverLayout {
    let appear = model.appear.clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - appear).powi(3);
    let alpha = ease;
    let slide_y = (1.0 - ease) * -6.0;

    let mut ctx = DrawCtx {
        sprites,
        atlas,
        palette,
        colors,
        is_dark,
        alpha,
        white_uv,
        hovered: model.hovered.as_ref(),
        buttons: Vec::new(),
        volume_slider_rect: None,
    };

    let (w, h) = measure_popover(model);
    let mut rect = popover_rect(screen_width, screen_height, model.anchor_rect, model.gap, w, h);
    rect.y += slide_y;

    ctx.sprites.push(panel(
        rect,
        with_alpha(colors.panel, alpha),
        POPOVER_RADIUS,
        POPOVER_SHADOW_PAD,
        colors.rim * alpha,
        white_uv,
    ));

    match model.kind {
        StatusPopoverKind::Sound => ctx.draw_sound(rect, model),
        StatusPopoverKind::Network => ctx.draw_network(rect, model),
        StatusPopoverKind::Battery => ctx.draw_battery(rect, model),
        StatusPopoverKind::ControlCenter => ctx.draw_control_center(rect, model),
        StatusPopoverKind::Calendar => ctx.draw_calendar(rect, model),
    }

    StatusPopoverLayout {
        kind: model.kind,
        container_rect: rect,
        volume_slider_rect: ctx.volume_slider_rect,
        buttons: ctx.buttons,
    }
}

fn measure_popover(model: &StatusPopoverModel) -> (f32, f32) {
    match model.kind {
        StatusPopoverKind::Sound => {
            let device_rows = model.audio_outputs.len().clamp(1, 6) as f32;
            let h = PAD
                + HEADER_H
                + 8.0
                + SLIDER_H
                + SEP_H
                + SECTION_H
                + device_rows * ROW_H
                + SEP_H
                + FOOTER_ROW_H * 2.0
                + PAD;
            (292.0, h)
        }
        StatusPopoverKind::Network => {
            let active_card_h = 46.0;
            let wifi_section = if model.has_wifi_adapter {
                let rows = model.wifi_networks.len().clamp(1, 7) as f32;
                SEP_H + SECTION_H + rows * ROW_H
            } else {
                0.0
            };
            let h = PAD
                + HEADER_H
                + 8.0
                + active_card_h
                + wifi_section
                + SEP_H
                + FOOTER_ROW_H * 2.0
                + PAD;
            (296.0, h)
        }
        StatusPopoverKind::Battery => {
            let plan_section = if model.power_plans.is_empty() {
                0.0
            } else {
                SEP_H + SECTION_H + (model.power_plans.len().min(5) as f32) * ROW_H
            };
            let h = PAD
                + HEADER_H
                + 20.0 // subtitle
                + 16.0 // bar
                + plan_section
                + SEP_H
                + FOOTER_ROW_H
                + PAD;
            (278.0, h)
        }
        StatusPopoverKind::ControlCenter => {
            let tile_h = 54.0;
            let tile_gap = 8.0;
            let sound_block = if model.volume_percent.is_some() {
                10.0 + 54.0
            } else {
                0.0
            };
            let h = PAD
                + HEADER_H
                + 8.0
                + tile_h * 2.0
                + tile_gap
                + sound_block
                + 10.0
                + 32.0
                + PAD;
            (304.0, h)
        }
        StatusPopoverKind::Calendar => {
            let h = PAD
                + 28.0 // big time
                + 18.0 // full date
                + SEP_H
                + 26.0 // month nav
                + 20.0 // weekday header
                + 6.0 * 26.0 // 6 calendar rows
                + SEP_H
                + FOOTER_ROW_H * 2.0
                + PAD;
            (286.0, h)
        }
    }
}

struct DrawCtx<'a> {
    sprites: &'a mut Vec<SpriteInstance>,
    atlas: &'a mut TextureAtlas,
    palette: &'a GlassPalette,
    colors: &'a MenuColors,
    is_dark: bool,
    alpha: f32,
    white_uv: [f32; 4],
    hovered: Option<&'a StatusPopoverAction>,
    buttons: Vec<StatusPopoverButton>,
    volume_slider_rect: Option<Rect>,
}

impl<'a> DrawCtx<'a> {
    fn is_hovered(&self, action: &StatusPopoverAction) -> bool {
        self.hovered == Some(action)
    }

    fn text_col(&self) -> [f32; 4] {
        with_alpha(self.colors.text, self.alpha)
    }

    fn sub_col(&self) -> [f32; 4] {
        muted_text(self.is_dark, self.alpha)
    }

    fn accent(&self) -> [f32; 4] {
        with_alpha(self.palette.accent_rgba, self.alpha)
    }

    fn push_sep(&mut self, rect: Rect, y: f32) -> f32 {
        self.sprites.push(solid(
            Rect::new(rect.x + PAD, y + SEP_H * 0.5, rect.width - PAD * 2.0, 1.0),
            with_alpha(self.colors.separator, self.alpha),
            0.0,
            self.white_uv,
        ));
        y + SEP_H
    }

    fn push_section(&mut self, rect: Rect, y: f32, title: &str) -> f32 {
        push_text(
            self.sprites,
            self.atlas,
            title,
            rect.x + PAD + 2.0,
            y + SECTION_H * 0.5,
            11.5,
            TextWeight::Semibold,
            with_alpha(self.colors.header, self.alpha),
            TextAlign::Left,
            rect.width - PAD * 2.0,
        );
        y + SECTION_H
    }

    fn push_footer_button(&mut self, rect: Rect, y: f32, label: &str, action: StatusPopoverAction) -> f32 {
        let row = Rect::new(rect.x + 6.0, y, rect.width - 12.0, FOOTER_ROW_H);
        let hl = self.is_hovered(&action);
        if hl {
            self.sprites.push(solid(
                row,
                with_alpha(self.colors.highlight, self.alpha),
                6.0,
                self.white_uv,
            ));
        }
        let color = if hl {
            with_alpha(self.colors.highlight_text, self.alpha)
        } else {
            self.text_col()
        };
        push_text(
            self.sprites,
            self.atlas,
            label,
            row.x + 8.0,
            row.center_y(),
            12.5,
            TextWeight::Regular,
            color,
            TextAlign::Left,
            row.width - 16.0,
        );
        self.buttons.push(StatusPopoverButton { rect: row, action });
        y + FOOTER_ROW_H
    }

    fn push_volume_slider(&mut self, area: Rect, percent: u8, muted: bool) {
        let mute_btn = Rect::new(area.x, area.y, SLIDER_H, SLIDER_H);
        let mute_action = StatusPopoverAction::ToggleMute;
        let mute_hl = self.is_hovered(&mute_action);
        let mute_bg = if muted {
            with_alpha(ACCENT_RED, self.alpha * 0.85)
        } else if mute_hl {
            hover_fill(self.is_dark, self.alpha)
        } else {
            surface_fill(self.is_dark, self.alpha)
        };
        self.sprites
            .push(solid(mute_btn, mute_bg, SLIDER_H * 0.5, self.white_uv));
        let speaker_sym = if muted || percent == 0 {
            StatusSymbol::SpeakerMuted
        } else {
            StatusSymbol::Speaker {
                waves: match percent {
                    1..=33 => 1,
                    34..=66 => 2,
                    _ => 3,
                },
            }
        };
        let icon_color = if muted {
            [1.0, 1.0, 1.0, self.alpha]
        } else {
            self.text_col()
        };
        let sym_x = mute_btn.center_x() - speaker_sym.size().0 * 0.5;
        push_symbol(
            self.sprites,
            self.atlas,
            speaker_sym,
            sym_x,
            mute_btn.center_y(),
            icon_color,
        );
        self.buttons.push(StatusPopoverButton {
            rect: mute_btn,
            action: mute_action,
        });

        let track_x = mute_btn.right() + 8.0;
        let track_w = (area.right() - track_x).max(40.0);
        let track_h = 20.0;
        let track_y = area.center_y() - track_h * 0.5;
        let track = Rect::new(track_x, track_y, track_w, track_h);
        self.volume_slider_rect = Some(track);

        // Capsule background track
        self.sprites.push(solid(
            track,
            surface_fill(self.is_dark, self.alpha * 1.25),
            track_h * 0.5,
            self.white_uv,
        ));

        let level = if muted {
            0.0
        } else {
            (percent.min(100) as f32) / 100.0
        };
        let fill_w = (track.width * level).max(if level > 0.0 { track_h } else { 0.0 });
        if fill_w > 0.5 {
            let fill_color = if self.is_dark {
                [0.95, 0.96, 0.98, 0.92 * self.alpha]
            } else {
                self.accent()
            };
            self.sprites.push(solid(
                Rect::new(track.x, track.y, fill_w.min(track.width), track_h),
                fill_color,
                track_h * 0.5,
                self.white_uv,
            ));
        }

        // Circular thumb knob (macOS style)
        let knob = 16.0;
        let knob_x = (track.x + (track.width - knob) * level)
            .clamp(track.x + 2.0, track.right() - knob - 2.0);
        let knob_y = track.center_y() - knob * 0.5;
        self.sprites.push(solid(
            Rect::new(knob_x, knob_y, knob, knob),
            [1.0, 1.0, 1.0, self.alpha],
            knob * 0.5,
            self.white_uv,
        ));
    }

    fn draw_sound(&mut self, rect: Rect, model: &StatusPopoverModel) {
        let mut y = rect.y + PAD;
        let pct = model.volume_percent.unwrap_or(0);
        let pct_label = if model.volume_muted {
            "Mudo".to_string()
        } else {
            format!("{pct}%")
        };

        push_text(
            self.sprites,
            self.atlas,
            "Som",
            rect.x + PAD,
            y + HEADER_H * 0.5,
            13.5,
            TextWeight::Semibold,
            self.text_col(),
            TextAlign::Left,
            140.0,
        );
        push_text(
            self.sprites,
            self.atlas,
            &pct_label,
            rect.right() - PAD,
            y + HEADER_H * 0.5,
            12.5,
            TextWeight::Regular,
            self.sub_col(),
            TextAlign::Right,
            80.0,
        );
        y += HEADER_H + 8.0;

        self.push_volume_slider(
            Rect::new(rect.x + PAD, y, rect.width - PAD * 2.0, SLIDER_H),
            pct,
            model.volume_muted,
        );
        y += SLIDER_H;

        y = self.push_sep(rect, y);
        y = self.push_section(rect, y, "Saída");

        if model.audio_outputs.is_empty() {
            push_text(
                self.sprites,
                self.atlas,
                if model.audio_outputs_loading {
                    "Carregando…"
                } else {
                    "Nenhum dispositivo de saída"
                },
                rect.x + PAD + 4.0,
                y + ROW_H * 0.5,
                12.5,
                TextWeight::Regular,
                self.sub_col(),
                TextAlign::Left,
                rect.width - PAD * 2.0,
            );
            y += ROW_H;
        } else {
            for dev in model.audio_outputs.iter().take(6) {
                let row = Rect::new(rect.x + 6.0, y, rect.width - 12.0, ROW_H);
                let action = StatusPopoverAction::SelectAudioOutput(dev.id.clone());
                let hl = self.is_hovered(&action);
                if hl {
                    self.sprites.push(solid(
                        row,
                        hover_fill(self.is_dark, self.alpha),
                        7.0,
                        self.white_uv,
                    ));
                }
                let badge = Rect::new(row.x + 6.0, row.center_y() - 11.0, 22.0, 22.0);
                let badge_bg = if dev.is_default {
                    self.accent()
                } else {
                    surface_fill(self.is_dark, self.alpha)
                };
                self.sprites
                    .push(solid(badge, badge_bg, 11.0, self.white_uv));
                let sym = StatusSymbol::Speaker { waves: 2 };
                push_symbol(
                    self.sprites,
                    self.atlas,
                    sym,
                    badge.center_x() - sym.size().0 * 0.5,
                    badge.center_y(),
                    if dev.is_default {
                        [1.0, 1.0, 1.0, self.alpha]
                    } else {
                        self.text_col()
                    },
                );
                let text_x = badge.right() + 8.0;
                let max_w = row.right() - text_x - if dev.is_default { 24.0 } else { 8.0 };
                push_text(
                    self.sprites,
                    self.atlas,
                    &dev.name,
                    text_x,
                    row.center_y(),
                    12.5,
                    if dev.is_default {
                        TextWeight::Semibold
                    } else {
                        TextWeight::Regular
                    },
                    self.text_col(),
                    TextAlign::Left,
                    max_w,
                );
                if dev.is_default {
                    push_text(
                        self.sprites,
                        self.atlas,
                        "✓",
                        row.right() - 12.0,
                        row.center_y(),
                        12.0,
                        TextWeight::Semibold,
                        self.accent(),
                        TextAlign::Center,
                        f32::INFINITY,
                    );
                }
                self.buttons.push(StatusPopoverButton { rect: row, action });
                y += ROW_H;
            }
        }

        y = self.push_sep(rect, y);
        y = self.push_footer_button(
            rect,
            y,
            "Mixer de volume…",
            StatusPopoverAction::OpenUri("ms-settings:apps-volume".into()),
        );
        let _ = self.push_footer_button(
            rect,
            y,
            "Configurações de som…",
            StatusPopoverAction::OpenUri("ms-settings:sound".into()),
        );
    }

    fn draw_network(&mut self, rect: Rect, model: &StatusPopoverModel) {
        let mut y = rect.y + PAD;
        let title = if model.has_wifi_adapter { "Wi-Fi" } else { "Rede" };
        push_text(
            self.sprites,
            self.atlas,
            title,
            rect.x + PAD,
            y + HEADER_H * 0.5,
            13.5,
            TextWeight::Semibold,
            self.text_col(),
            TextAlign::Left,
            140.0,
        );

        if model.has_wifi_adapter {
            let refresh_action = StatusPopoverAction::RefreshWifi;
            let refresh_rect = Rect::new(rect.right() - PAD - 68.0, y + 1.0, 68.0, 22.0);
            let hl = self.is_hovered(&refresh_action);
            self.sprites.push(solid(
                refresh_rect,
                if hl {
                    hover_fill(self.is_dark, self.alpha)
                } else {
                    surface_fill(self.is_dark, self.alpha)
                },
                11.0,
                self.white_uv,
            ));
            push_text(
                self.sprites,
                self.atlas,
                "Atualizar",
                refresh_rect.center_x(),
                refresh_rect.center_y(),
                11.0,
                TextWeight::Regular,
                self.text_col(),
                TextAlign::Center,
                refresh_rect.width - 8.0,
            );
            self.buttons.push(StatusPopoverButton {
                rect: refresh_rect,
                action: refresh_action,
            });
        }
        y += HEADER_H + 8.0;

        // Active connection card
        let card = Rect::new(rect.x + PAD, y, rect.width - PAD * 2.0, 46.0);
        self.sprites.push(solid(
            card,
            surface_fill(self.is_dark, self.alpha),
            10.0,
            self.white_uv,
        ));
        let badge = Rect::new(card.x + 10.0, card.center_y() - 14.0, 28.0, 28.0);
        let badge_bg = if model.network_connected {
            self.accent()
        } else {
            surface_fill(self.is_dark, self.alpha * 1.4)
        };
        self.sprites
            .push(solid(badge, badge_bg, 14.0, self.white_uv));
        push_symbol(
            self.sprites,
            self.atlas,
            model.network_symbol,
            badge.center_x() - model.network_symbol.size().0 * 0.5,
            badge.center_y(),
            if model.network_connected {
                [1.0, 1.0, 1.0, self.alpha]
            } else {
                self.text_col()
            },
        );

        let show_disconnect = model.network_connected && model.network_is_wifi;
        let right_reserve = if show_disconnect { 84.0 } else { 10.0 };
        let name_x = badge.right() + 10.0;
        let name_max_w = (card.right() - name_x - right_reserve).max(40.0);
        let active_title = model
            .active_network_name
            .as_deref()
            .unwrap_or(if model.network_connected { "Conectado" } else { "Desconectado" });
        push_text(
            self.sprites,
            self.atlas,
            active_title,
            name_x,
            card.y + 15.0,
            12.5,
            TextWeight::Semibold,
            self.text_col(),
            TextAlign::Left,
            name_max_w,
        );
        push_text(
            self.sprites,
            self.atlas,
            &model.network_subtitle,
            name_x,
            card.y + 32.0,
            11.0,
            TextWeight::Regular,
            self.sub_col(),
            TextAlign::Left,
            name_max_w,
        );
        if show_disconnect {
            let disc_action = StatusPopoverAction::DisconnectWifi;
            let disc_rect = Rect::new(card.right() - 78.0, card.center_y() - 11.0, 70.0, 22.0);
            let hl = self.is_hovered(&disc_action);
            self.sprites.push(solid(
                disc_rect,
                if hl {
                    with_alpha(ACCENT_RED, self.alpha * 0.85)
                } else {
                    surface_fill(self.is_dark, self.alpha * 1.4)
                },
                11.0,
                self.white_uv,
            ));
            push_text(
                self.sprites,
                self.atlas,
                "Desconectar",
                disc_rect.center_x(),
                disc_rect.center_y(),
                10.5,
                TextWeight::Regular,
                if hl { [1.0, 1.0, 1.0, self.alpha] } else { self.text_col() },
                TextAlign::Center,
                disc_rect.width - 6.0,
            );
            self.buttons.push(StatusPopoverButton {
                rect: disc_rect,
                action: disc_action,
            });
        }
        y += 46.0;

        if model.has_wifi_adapter {
            y = self.push_sep(rect, y);
            y = self.push_section(rect, y, "Redes disponíveis");
            if model.wifi_networks.is_empty() {
                let (text, uri) = model.wifi_notice.text_and_uri();
                if let Some(uri) = uri {
                    let row = Rect::new(rect.x + 6.0, y, rect.width - 12.0, ROW_H);
                    let action = StatusPopoverAction::OpenUri(uri.into());
                    if self.is_hovered(&action) {
                        self.sprites.push(solid(
                            row,
                            hover_fill(self.is_dark, self.alpha),
                            7.0,
                            self.white_uv,
                        ));
                    }
                    self.buttons.push(StatusPopoverButton { rect: row, action });
                }
                push_text(
                    self.sprites,
                    self.atlas,
                    text,
                    rect.x + PAD + 4.0,
                    y + ROW_H * 0.5,
                    12.0,
                    TextWeight::Regular,
                    self.sub_col(),
                    TextAlign::Left,
                    rect.width - PAD * 2.0,
                );
                y += ROW_H;
            } else {
                for net in model.wifi_networks.iter().take(7) {
                    let row = Rect::new(rect.x + 6.0, y, rect.width - 12.0, ROW_H);
                    let action = StatusPopoverAction::ConnectWifi(net.ssid.clone());
                    let hl = self.is_hovered(&action);
                    if hl {
                        self.sprites.push(solid(
                            row,
                            hover_fill(self.is_dark, self.alpha),
                            7.0,
                            self.white_uv,
                        ));
                    }
                    let b = Rect::new(row.x + 6.0, row.center_y() - 11.0, 22.0, 22.0);
                    self.sprites.push(solid(
                        b,
                        if net.connected {
                            self.accent()
                        } else {
                            surface_fill(self.is_dark, self.alpha)
                        },
                        11.0,
                        self.white_uv,
                    ));
                    let sym = StatusSymbol::Wifi {
                        bars: wifi_bars(net.signal_percent),
                    };
                    push_symbol(
                        self.sprites,
                        self.atlas,
                        sym,
                        b.center_x() - sym.size().0 * 0.5,
                        b.center_y(),
                        if net.connected {
                            [1.0, 1.0, 1.0, self.alpha]
                        } else {
                            self.text_col()
                        },
                    );
                    let tx = b.right() + 8.0;
                    let right_icons = if net.connected { 24.0 } else { 0.0 }
                        + if net.secured { 18.0 } else { 0.0 };
                    push_text(
                        self.sprites,
                        self.atlas,
                        &net.ssid,
                        tx,
                        row.center_y(),
                        12.5,
                        if net.connected {
                            TextWeight::Semibold
                        } else {
                            TextWeight::Regular
                        },
                        self.text_col(),
                        TextAlign::Left,
                        (row.right() - tx - right_icons - 8.0).max(40.0),
                    );
                    let mut rx = row.right() - 8.0;
                    if net.connected {
                        push_text(
                            self.sprites,
                            self.atlas,
                            "✓",
                            rx - 6.0,
                            row.center_y(),
                            12.0,
                            TextWeight::Semibold,
                            self.accent(),
                            TextAlign::Center,
                            f32::INFINITY,
                        );
                        rx -= 18.0;
                    }
                    if net.secured {
                        let lock = StatusSymbol::Lock;
                        push_symbol(
                            self.sprites,
                            self.atlas,
                            lock,
                            rx - lock.size().0,
                            row.center_y(),
                            self.sub_col(),
                        );
                    }
                    // Connecting to the current network would only drop it: not a button.
                    if !net.connected {
                        self.buttons.push(StatusPopoverButton { rect: row, action });
                    }
                    y += ROW_H;
                }
            }
        }

        y = self.push_sep(rect, y);
        let net_uri = if model.has_wifi_adapter {
            "ms-settings:network-wifi"
        } else {
            "ms-settings:network-ethernet"
        };
        y = self.push_footer_button(
            rect,
            y,
            "Configurações de rede…",
            StatusPopoverAction::OpenUri(net_uri.into()),
        );
        let _ = self.push_footer_button(
            rect,
            y,
            "Bluetooth e dispositivos…",
            StatusPopoverAction::OpenUri("ms-settings:bluetooth".into()),
        );
    }

    fn draw_battery(&mut self, rect: Rect, model: &StatusPopoverModel) {
        let mut y = rect.y + PAD;
        let pct = model.battery_percent.unwrap_or(0).min(100);

        push_text(
            self.sprites,
            self.atlas,
            "Bateria",
            rect.x + PAD,
            y + HEADER_H * 0.5,
            13.5,
            TextWeight::Semibold,
            self.text_col(),
            TextAlign::Left,
            140.0,
        );
        push_text(
            self.sprites,
            self.atlas,
            &format!("{pct}%"),
            rect.right() - PAD,
            y + HEADER_H * 0.5,
            13.5,
            TextWeight::Semibold,
            self.text_col(),
            TextAlign::Right,
            60.0,
        );
        y += HEADER_H;

        push_text(
            self.sprites,
            self.atlas,
            &model.battery_subtitle,
            rect.x + PAD,
            y + 9.0,
            11.5,
            TextWeight::Regular,
            self.sub_col(),
            TextAlign::Left,
            rect.width - PAD * 2.0,
        );
        y += 20.0;

        // Visual charge bar
        let bar = Rect::new(rect.x + PAD, y + 3.0, rect.width - PAD * 2.0, 8.0);
        self.sprites.push(solid(
            bar,
            surface_fill(self.is_dark, self.alpha * 1.4),
            4.0,
            self.white_uv,
        ));
        let fill_col = if model.battery_charging {
            with_alpha(ACCENT_GREEN, self.alpha)
        } else if pct <= 20 {
            with_alpha(ACCENT_RED, self.alpha)
        } else {
            self.accent()
        };
        let fill_w = (bar.width * (pct as f32 / 100.0)).max(6.0);
        self.sprites.push(solid(
            Rect::new(bar.x, bar.y, fill_w.min(bar.width), bar.height),
            fill_col,
            4.0,
            self.white_uv,
        ));
        y += 16.0;

        if !model.power_plans.is_empty() {
            y = self.push_sep(rect, y);
            y = self.push_section(rect, y, "Plano de energia");
            for plan in model.power_plans.iter().take(5) {
                let row = Rect::new(rect.x + 6.0, y, rect.width - 12.0, ROW_H);
                let action = StatusPopoverAction::SelectPowerPlan(plan.id.clone());
                let hl = self.is_hovered(&action);
                if hl {
                    self.sprites.push(solid(
                        row,
                        hover_fill(self.is_dark, self.alpha),
                        7.0,
                        self.white_uv,
                    ));
                }
                if plan.active {
                    push_text(
                        self.sprites,
                        self.atlas,
                        "✓",
                        row.x + 14.0,
                        row.center_y(),
                        12.0,
                        TextWeight::Semibold,
                        self.accent(),
                        TextAlign::Center,
                        f32::INFINITY,
                    );
                }
                push_text(
                    self.sprites,
                    self.atlas,
                    &plan.name,
                    row.x + 28.0,
                    row.center_y(),
                    12.5,
                    if plan.active {
                        TextWeight::Semibold
                    } else {
                        TextWeight::Regular
                    },
                    self.text_col(),
                    TextAlign::Left,
                    row.width - 36.0,
                );
                self.buttons.push(StatusPopoverButton { rect: row, action });
                y += ROW_H;
            }
        }

        y = self.push_sep(rect, y);
        let _ = self.push_footer_button(
            rect,
            y,
            "Configurações de energia e bateria…",
            StatusPopoverAction::OpenUri("ms-settings:powersleep".into()),
        );
    }

    fn draw_control_center(&mut self, rect: Rect, model: &StatusPopoverModel) {
        let mut y = rect.y + PAD;
        push_text(
            self.sprites,
            self.atlas,
            "Central de Controle",
            rect.x + PAD,
            y + HEADER_H * 0.5,
            13.5,
            TextWeight::Semibold,
            self.text_col(),
            TextAlign::Left,
            rect.width - PAD * 2.0,
        );
        y += HEADER_H + 8.0;

        let gap = 8.0;
        let tile_w = (rect.width - PAD * 2.0 - gap) * 0.5;
        let tile_h = 54.0;

        let net_title = if model.has_wifi_adapter { "Wi-Fi" } else { "Rede" };
        let net_sub = model
            .active_network_name
            .as_deref()
            .unwrap_or(if model.network_connected { "Conectado" } else { "Desconectado" });

        let tiles = [
            (
                Rect::new(rect.x + PAD, y, tile_w, tile_h),
                model.network_symbol,
                model.network_connected,
                net_title,
                net_sub,
                StatusPopoverAction::SwitchPopover(StatusPopoverKind::Network),
            ),
            (
                Rect::new(rect.x + PAD + tile_w + gap, y, tile_w, tile_h),
                StatusSymbol::Bluetooth,
                false,
                "Bluetooth",
                "Dispositivos",
                StatusPopoverAction::OpenUri("ms-settings:bluetooth".into()),
            ),
            (
                Rect::new(rect.x + PAD, y + tile_h + gap, tile_w, tile_h),
                StatusSymbol::Display,
                false,
                "Projetar",
                "Telas (Win+P)",
                StatusPopoverAction::TriggerProjectMenu,
            ),
            (
                Rect::new(rect.x + PAD + tile_w + gap, y + tile_h + gap, tile_w, tile_h),
                StatusSymbol::Moon,
                false,
                "Luz Noturna",
                "Cor e brilho",
                StatusPopoverAction::OpenUri("ms-settings:nightlight".into()),
            ),
        ];

        for (tile, symbol, active, title, sub, action) in tiles {
            let hl = self.is_hovered(&action);
            self.sprites.push(solid(
                tile,
                if hl {
                    hover_fill(self.is_dark, self.alpha)
                } else {
                    surface_fill(self.is_dark, self.alpha)
                },
                11.0,
                self.white_uv,
            ));
            let circle = Rect::new(tile.x + 10.0, tile.center_y() - 14.0, 28.0, 28.0);
            self.sprites.push(solid(
                circle,
                if active {
                    self.accent()
                } else {
                    surface_fill(self.is_dark, self.alpha * 1.4)
                },
                14.0,
                self.white_uv,
            ));
            push_symbol(
                self.sprites,
                self.atlas,
                symbol,
                circle.center_x() - symbol.size().0 * 0.5,
                circle.center_y(),
                if active {
                    [1.0, 1.0, 1.0, self.alpha]
                } else {
                    self.text_col()
                },
            );
            let tx = circle.right() + 8.0;
            let mw = (tile.right() - tx - 8.0).max(20.0);
            push_text(
                self.sprites,
                self.atlas,
                title,
                tx,
                tile.y + 19.0,
                12.0,
                TextWeight::Semibold,
                self.text_col(),
                TextAlign::Left,
                mw,
            );
            push_text(
                self.sprites,
                self.atlas,
                sub,
                tx,
                tile.y + 36.0,
                10.5,
                TextWeight::Regular,
                self.sub_col(),
                TextAlign::Left,
                mw,
            );
            self.buttons.push(StatusPopoverButton { rect: tile, action });
        }

        y += tile_h * 2.0 + gap;

        if let Some(pct) = model.volume_percent {
            y += 10.0;
            let card = Rect::new(rect.x + PAD, y, rect.width - PAD * 2.0, 54.0);
            self.sprites.push(solid(
                card,
                surface_fill(self.is_dark, self.alpha),
                11.0,
                self.white_uv,
            ));
            push_text(
                self.sprites,
                self.atlas,
                "Som",
                card.x + 10.0,
                card.y + 13.0,
                11.5,
                TextWeight::Semibold,
                self.text_col(),
                TextAlign::Left,
                100.0,
            );
            let pct_text = if model.volume_muted {
                "Mudo".to_string()
            } else {
                format!("{pct}%")
            };
            push_text(
                self.sprites,
                self.atlas,
                &pct_text,
                card.right() - 10.0,
                card.y + 13.0,
                11.0,
                TextWeight::Regular,
                self.sub_col(),
                TextAlign::Right,
                60.0,
            );
            self.push_volume_slider(
                Rect::new(card.x + 10.0, card.y + 24.0, card.width - 20.0, SLIDER_H),
                pct,
                model.volume_muted,
            );
            y += 54.0;
        }

        y += 10.0;
        let btn_w = (rect.width - PAD * 2.0 - gap) * 0.5;
        let footer_btns = [
            (
                Rect::new(rect.x + PAD, y, btn_w, 32.0),
                "Configurações",
                StatusPopoverAction::OpenUri("ms-settings:".into()),
            ),
            (
                Rect::new(rect.x + PAD + btn_w + gap, y, btn_w, 32.0),
                "Ajustes do Dock",
                StatusPopoverAction::OpenDockSettings,
            ),
        ];
        for (b, label, action) in footer_btns {
            let hl = self.is_hovered(&action);
            self.sprites.push(solid(
                b,
                if hl {
                    hover_fill(self.is_dark, self.alpha)
                } else {
                    surface_fill(self.is_dark, self.alpha)
                },
                9.0,
                self.white_uv,
            ));
            push_text(
                self.sprites,
                self.atlas,
                label,
                b.center_x(),
                b.center_y(),
                12.0,
                TextWeight::Regular,
                self.text_col(),
                TextAlign::Center,
                b.width - 10.0,
            );
            self.buttons.push(StatusPopoverButton { rect: b, action });
        }
    }

    fn draw_calendar(&mut self, rect: Rect, model: &StatusPopoverModel) {
        let Some(cal) = model.calendar.as_ref() else {
            return;
        };
        let mut y = rect.y + PAD;

        push_text(
            self.sprites,
            self.atlas,
            &cal.time_text,
            rect.x + PAD,
            y + 14.0,
            22.0,
            TextWeight::Semibold,
            self.text_col(),
            TextAlign::Left,
            rect.width - PAD * 2.0,
        );
        y += 28.0;

        push_text(
            self.sprites,
            self.atlas,
            &cal.full_date_text,
            rect.x + PAD,
            y + 8.0,
            12.0,
            TextWeight::Regular,
            self.sub_col(),
            TextAlign::Left,
            rect.width - PAD * 2.0,
        );
        y += 18.0;

        y = self.push_sep(rect, y);

        // Month navigation row
        push_text(
            self.sprites,
            self.atlas,
            &cal.month_title,
            rect.x + PAD + 2.0,
            y + 13.0,
            13.0,
            TextWeight::Semibold,
            self.text_col(),
            TextAlign::Left,
            150.0,
        );

        let next_btn = Rect::new(rect.right() - PAD - 24.0, y + 1.0, 24.0, 24.0);
        let prev_btn = Rect::new(next_btn.x - 28.0, y + 1.0, 24.0, 24.0);
        for (btn, label, action) in [
            (prev_btn, "‹", StatusPopoverAction::CalendarPrevMonth),
            (next_btn, "›", StatusPopoverAction::CalendarNextMonth),
        ] {
            let hl = self.is_hovered(&action);
            if hl {
                self.sprites.push(solid(
                    btn,
                    hover_fill(self.is_dark, self.alpha),
                    6.0,
                    self.white_uv,
                ));
            }
            push_text(
                self.sprites,
                self.atlas,
                label,
                btn.center_x(),
                btn.center_y() - 1.0,
                16.0,
                TextWeight::Semibold,
                self.text_col(),
                TextAlign::Center,
                f32::INFINITY,
            );
            self.buttons.push(StatusPopoverButton { rect: btn, action });
        }

        if !cal.is_current_month {
            let today_btn = Rect::new(prev_btn.x - 46.0, y + 2.0, 42.0, 22.0);
            let action = StatusPopoverAction::CalendarToday;
            let hl = self.is_hovered(&action);
            self.sprites.push(solid(
                today_btn,
                if hl {
                    hover_fill(self.is_dark, self.alpha)
                } else {
                    surface_fill(self.is_dark, self.alpha)
                },
                6.0,
                self.white_uv,
            ));
            push_text(
                self.sprites,
                self.atlas,
                "Hoje",
                today_btn.center_x(),
                today_btn.center_y(),
                11.0,
                TextWeight::Regular,
                self.text_col(),
                TextAlign::Center,
                today_btn.width - 4.0,
            );
            self.buttons.push(StatusPopoverButton {
                rect: today_btn,
                action,
            });
        }
        y += 26.0;

        // Weekday labels
        let col_w = (rect.width - PAD * 2.0) / 7.0;
        for (i, wd) in ["D", "S", "T", "Q", "Q", "S", "S"].iter().enumerate() {
            push_text(
                self.sprites,
                self.atlas,
                wd,
                rect.x + PAD + (i as f32 + 0.5) * col_w,
                y + 10.0,
                11.0,
                TextWeight::Semibold,
                self.sub_col(),
                TextAlign::Center,
                col_w,
            );
        }
        y += 20.0;

        // 6×7 calendar cells
        let row_h = 26.0;
        for (idx, cell) in cal.cells.iter().take(42).enumerate() {
            let row = (idx / 7) as f32;
            let col = (idx % 7) as f32;
            let cx = rect.x + PAD + (col + 0.5) * col_w;
            let cy = y + (row + 0.5) * row_h;
            if cell.is_today {
                let dot = 22.0;
                self.sprites.push(solid(
                    Rect::new(cx - dot * 0.5, cy - dot * 0.5, dot, dot),
                    self.accent(),
                    dot * 0.5,
                    self.white_uv,
                ));
            }
            let color = if cell.is_today {
                [1.0, 1.0, 1.0, self.alpha]
            } else if cell.in_month {
                self.text_col()
            } else {
                with_alpha(self.colors.disabled, self.alpha)
            };
            push_text(
                self.sprites,
                self.atlas,
                &cell.day.to_string(),
                cx,
                cy,
                12.0,
                if cell.is_today {
                    TextWeight::Semibold
                } else {
                    TextWeight::Regular
                },
                color,
                TextAlign::Center,
                col_w,
            );
        }
        y += 6.0 * row_h;

        y = self.push_sep(rect, y);
        y = self.push_footer_button(
            rect,
            y,
            "Central de Notificações (Win+N)",
            StatusPopoverAction::OpenNotifications,
        );
        let _ = self.push_footer_button(
            rect,
            y,
            "Data e hora…",
            StatusPopoverAction::OpenUri("ms-settings:dateandtime".into()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::menu_colors;
    use dock_core::VisualPreset;

    fn sample_model(kind: StatusPopoverKind) -> StatusPopoverModel {
        StatusPopoverModel {
            kind,
            anchor_rect: Rect::new(1780.0, 14.0, 38.0, 26.0),
            gap: 8.0,
            appear: 1.0,
            hovered: None,
            network_symbol: StatusSymbol::Wifi { bars: 3 },
            network_connected: true,
            network_is_wifi: true,
            has_wifi_adapter: true,
            active_network_name: Some("Casa_5G".into()),
            network_subtitle: "Conectado · 88%".into(),
            wifi_networks: vec![
                StatusPopoverWifiNetwork {
                    ssid: "Casa_5G".into(),
                    signal_percent: 88,
                    secured: true,
                    connected: true,
                    has_profile: true,
                },
                StatusPopoverWifiNetwork {
                    ssid: "Visitantes".into(),
                    signal_percent: 45,
                    secured: false,
                    connected: false,
                    has_profile: false,
                },
            ],
            wifi_notice: StatusPopoverWifiNotice::Searching,
            volume_percent: Some(72),
            volume_muted: false,
            audio_outputs: vec![
                StatusPopoverAudioDevice {
                    id: "out:1".into(),
                    name: "Alto-falantes".into(),
                    is_default: true,
                },
                StatusPopoverAudioDevice {
                    id: "out:2".into(),
                    name: "Headset USB".into(),
                    is_default: false,
                },
            ],
            audio_outputs_loading: false,
            battery_percent: Some(84),
            battery_charging: false,
            battery_subtitle: "Na bateria · 3 h 15 min restantes".into(),
            power_plans: vec![
                StatusPopoverPowerPlan {
                    id: "balanced".into(),
                    name: "Equilibrado".into(),
                    active: true,
                },
                StatusPopoverPowerPlan {
                    id: "saver".into(),
                    name: "Economia de energia".into(),
                    active: false,
                },
            ],
            calendar: Some(StatusPopoverCalendar {
                time_text: "20:06".into(),
                full_date_text: "Segunda-feira, 21 de dezembro".into(),
                month_title: "Dezembro 2026".into(),
                is_current_month: true,
                cells: (1..=42)
                    .map(|d| StatusPopoverCalendarCell {
                        day: ((d - 1) % 31) + 1,
                        in_month: d <= 31,
                        is_today: d == 21,
                    })
                    .collect(),
            }),
        }
    }

    #[test]
    fn empty_wifi_list_says_why_and_links_to_the_right_settings_page() {
        use StatusPopoverWifiNotice::*;
        let mut atlas = TextureAtlas::new(1024, 1024);
        let palette = GlassPalette::resolve(VisualPreset::default(), true, 0.72);
        let colors = menu_colors(true, &palette);
        let white_uv = atlas.white_uv();
        let mut texts = std::collections::HashSet::new();
        for (notice, uri) in [
            (Searching, None),
            (NoneFound, None),
            (LocationDenied, Some("ms-settings:privacy-location")),
            (RadioOff, Some("ms-settings:network-wifi")),
            (Unavailable, Some("ms-settings:network-wifi")),
        ] {
            let (text, link) = notice.text_and_uri();
            assert!(texts.insert(text), "{notice:?} repeats another text");
            assert_eq!(link, uri);
            // Fits its row (drawn at 12 px) without being cut.
            let width = atlas.measure_text(text, 12.0, TextWeight::Regular);
            assert!(width <= 296.0 - PAD * 2.0, "{text}: {width}");

            let mut model = sample_model(StatusPopoverKind::Network);
            model.wifi_networks.clear();
            model.wifi_notice = notice;
            let layout = build_status_popover(
                &mut Vec::new(),
                &mut atlas,
                1920.0,
                1080.0,
                &model,
                &palette,
                &colors,
                true,
                white_uv,
            );
            let footer = layout.buttons.len() - 2;
            let row = layout.buttons[..footer].iter().find_map(|b| match &b.action {
                StatusPopoverAction::OpenUri(uri) => Some(uri.as_str()),
                _ => None,
            });
            assert_eq!(row, uri, "{notice:?}");
        }
    }

    #[test]
    fn every_popover_renders_at_the_top_and_exposes_distinct_controls() {
        let mut atlas = TextureAtlas::new(1024, 1024);
        let palette = GlassPalette::resolve(VisualPreset::default(), true, 0.72);
        let colors = menu_colors(true, &palette);
        let white_uv = atlas.white_uv();

        for kind in [
            StatusPopoverKind::Sound,
            StatusPopoverKind::Network,
            StatusPopoverKind::Battery,
            StatusPopoverKind::ControlCenter,
            StatusPopoverKind::Calendar,
        ] {
            let mut sprites = Vec::new();
            let layout = build_status_popover(
                &mut sprites,
                &mut atlas,
                1920.0,
                1080.0,
                &sample_model(kind),
                &palette,
                &colors,
                true,
                white_uv,
            );
            assert!(!sprites.is_empty(), "{kind:?} produced no sprites");
            // Always sits right under the top bar (never at the bottom of the screen).
            assert!(layout.container_rect.y >= 54.0 && layout.container_rect.y <= 80.0);
            assert!(layout.container_rect.right() <= 1920.0 - 8.0 + 0.5);
            assert!(!layout.buttons.is_empty());

            match kind {
                StatusPopoverKind::Sound => {
                    let slider = layout.volume_slider_rect.expect("sound slider");
                    assert_eq!(layout.volume_percent_at(slider.x), Some(0));
                    assert_eq!(layout.volume_percent_at(slider.center_x()), Some(50));
                    assert_eq!(layout.volume_percent_at(slider.right()), Some(100));
                    assert!(layout
                        .buttons
                        .iter()
                        .any(|b| b.action == StatusPopoverAction::SelectAudioOutput("out:2".into())));
                }
                StatusPopoverKind::Network => {
                    assert!(layout.volume_slider_rect.is_none());
                    assert!(layout
                        .buttons
                        .iter()
                        .any(|b| b.action == StatusPopoverAction::ConnectWifi("Visitantes".into())));
                    assert!(layout
                        .buttons
                        .iter()
                        .any(|b| b.action == StatusPopoverAction::DisconnectWifi));
                    // The current network is listed, but clicking it does nothing.
                    assert!(!layout
                        .buttons
                        .iter()
                        .any(|b| b.action == StatusPopoverAction::ConnectWifi("Casa_5G".into())));
                }
                StatusPopoverKind::Battery => {
                    assert!(layout
                        .buttons
                        .iter()
                        .any(|b| b.action == StatusPopoverAction::SelectPowerPlan("saver".into())));
                }
                StatusPopoverKind::ControlCenter => {
                    assert!(layout.volume_slider_rect.is_some());
                    assert!(layout
                        .buttons
                        .iter()
                        .any(|b| b.action == StatusPopoverAction::OpenDockSettings));
                    assert!(layout
                        .buttons
                        .iter()
                        .any(|b| b.action == StatusPopoverAction::TriggerProjectMenu));
                }
                StatusPopoverKind::Calendar => {
                    assert!(layout
                        .buttons
                        .iter()
                        .any(|b| b.action == StatusPopoverAction::CalendarNextMonth));
                    assert!(layout
                        .buttons
                        .iter()
                        .any(|b| b.action == StatusPopoverAction::OpenNotifications));
                }
            }
        }
    }
}
