use crate::theme::Win11Palette;
use egui::{
    Align, Color32, CornerRadius, Frame, Label, Layout, Margin, Painter, Pos2, Rect, Response,
    RichText, Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2, pos2, vec2,
};

/// Minimalist Fluent-style vector icons for sidebar navigation and section headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavIcon {
    SizeAndMagnification,
    AppearanceAndGlass,
    BehaviorAndAnimations,
    WindowsIntegration,
    StacksAndTrash,
}

/// Paints the small app badge (a stylized dock bar inside a rounded accent square).
pub fn paint_app_badge(painter: &Painter, rect: Rect, palette: &Win11Palette) {
    painter.rect_filled(rect, CornerRadius::same(7), palette.accent);
    let inner = rect.shrink(5.0);
    // Mini dock pill near the bottom of the badge
    let dock_h = inner.height() * 0.42;
    let dock_rect = Rect::from_min_max(
        pos2(inner.left(), inner.bottom() - dock_h),
        pos2(inner.right(), inner.bottom()),
    );
    painter.rect_filled(dock_rect, CornerRadius::same(4), palette.on_accent);
    // Three tiny icon dots inside the pill
    let cy = dock_rect.center().y;
    let r = (dock_h * 0.2).max(1.4);
    let step = dock_rect.width() * 0.26;
    for dx in [-step, 0.0, step] {
        painter.circle_filled(pos2(dock_rect.center().x + dx, cy), r, palette.accent);
    }
    // Tiny top island pill
    let island_w = inner.width() * 0.46;
    let island_h = (inner.height() * 0.16).max(2.5);
    let island_rect = Rect::from_center_size(
        pos2(inner.center().x, inner.top() + island_h * 0.8),
        vec2(island_w, island_h),
    );
    painter.rect_filled(island_rect, CornerRadius::same(2), palette.on_accent);
}

/// Paints a crisp 16x16 Fluent outline icon for a navigation tab.
pub fn paint_nav_icon(painter: &Painter, rect: Rect, icon: NavIcon, color: Color32) {
    let s = Stroke::new(1.45_f32, color);
    let c = rect.center();
    let w = rect.width();
    let h = rect.height();

    match icon {
        NavIcon::SizeAndMagnification => {
            // Magnifier / scale icon
            let glass_c = pos2(c.x - w * 0.10, c.y - h * 0.10);
            let r = w * 0.30;
            painter.circle_stroke(glass_c, r, s);
            let handle_start = pos2(glass_c.x + r * 0.72, glass_c.y + r * 0.72);
            let handle_end = pos2(rect.right() - w * 0.10, rect.bottom() - h * 0.10);
            painter.line_segment([handle_start, handle_end], Stroke::new(1.75_f32, color));
        }
        NavIcon::AppearanceAndGlass => {
            // Two overlapping rounded glass panes
            let back = Rect::from_min_size(
                pos2(rect.left() + w * 0.08, rect.top() + h * 0.08),
                vec2(w * 0.58, h * 0.58),
            );
            let front = Rect::from_min_size(
                pos2(rect.left() + w * 0.34, rect.top() + h * 0.34),
                vec2(w * 0.58, h * 0.58),
            );
            painter.rect_stroke(back, CornerRadius::same(3), s, StrokeKind::Inside);
            painter.rect_filled(
                front,
                CornerRadius::same(3),
                Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 36),
            );
            painter.rect_stroke(front, CornerRadius::same(3), s, StrokeKind::Inside);
        }
        NavIcon::BehaviorAndAnimations => {
            // Three horizontal Fluent slider lines with knobs
            let ys = [
                rect.top() + h * 0.22,
                c.y,
                rect.bottom() - h * 0.22,
            ];
            let xs = [
                rect.left() + w * 0.34,
                rect.left() + w * 0.68,
                rect.left() + w * 0.42,
            ];
            for (y, kx) in ys.into_iter().zip(xs) {
                painter.line_segment(
                    [pos2(rect.left() + w * 0.08, y), pos2(rect.right() - w * 0.08, y)],
                    Stroke::new(1.3_f32, color),
                );
                painter.circle_filled(pos2(kx, y), 2.3, color);
            }
        }
        NavIcon::WindowsIntegration => {
            // Classic Windows 11 four-pane square logo
            let gap = (w * 0.10).max(1.5);
            let pane = (w * 0.80 - gap) * 0.5;
            let x0 = c.x - pane - gap * 0.5;
            let y0 = c.y - pane - gap * 0.5;
            for (ix, iy) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                let r = Rect::from_min_size(
                    pos2(x0 + ix * (pane + gap), y0 + iy * (pane + gap)),
                    vec2(pane, pane),
                );
                painter.rect_filled(r, CornerRadius::same(1), color);
            }
        }
        NavIcon::StacksAndTrash => {
            // Stacked folder outline
            let body = Rect::from_min_max(
                pos2(rect.left() + w * 0.08, rect.top() + h * 0.28),
                pos2(rect.right() - w * 0.08, rect.bottom() - h * 0.12),
            );
            let tab = Rect::from_min_max(
                pos2(rect.left() + w * 0.08, rect.top() + h * 0.14),
                pos2(rect.left() + w * 0.48, rect.top() + h * 0.32),
            );
            painter.rect_stroke(tab, CornerRadius::same(2), s, StrokeKind::Inside);
            painter.rect_stroke(body, CornerRadius::same(3), s, StrokeKind::Inside);
        }
    }
}

/// Windows 11 `NavigationView` sidebar item with left accent indicator pill.
pub fn nav_item(
    ui: &mut Ui,
    palette: &Win11Palette,
    icon: NavIcon,
    label: &str,
    selected: bool,
) -> Response {
    let desired = vec2(ui.available_width(), 38.0);
    let (rect, response) = ui.allocate_exact_size(desired, Sense::click());

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let bg = if selected {
            palette.nav_selected_bg
        } else if response.hovered() {
            palette.nav_hover_bg
        } else {
            Color32::TRANSPARENT
        };
        if bg != Color32::TRANSPARENT {
            painter.rect_filled(rect, CornerRadius::same(5), bg);
        }

        // Signature Windows 11 left vertical accent indicator pill (3 x 16 px)
        if selected {
            let pill = Rect::from_center_size(
                pos2(rect.left() + 3.5, rect.center().y),
                vec2(3.0, 16.0),
            );
            painter.rect_filled(pill, CornerRadius::same(2), palette.accent);
        }

        let icon_color = if selected {
            palette.accent
        } else if response.hovered() {
            palette.text_primary
        } else {
            palette.text_secondary
        };
        let icon_rect = Rect::from_center_size(
            pos2(rect.left() + 24.0, rect.center().y),
            vec2(16.0, 16.0),
        );
        paint_nav_icon(painter, icon_rect, icon, icon_color);

        let font = if selected {
            palette.semibold(13.5)
        } else {
            palette.regular(13.5)
        };
        let text_color = if selected || response.hovered() {
            palette.text_primary
        } else {
            palette.text_secondary
        };
        painter.text(
            pos2(rect.left() + 44.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            font,
            text_color,
        );
    }

    response
}

/// Section title displayed above a group of Win11 SettingsCards.
pub fn section_header(ui: &mut Ui, palette: &Win11Palette, title: &str) {
    ui.add_space(14.0);
    ui.label(
        RichText::new(title)
            .font(palette.semibold(14.0))
            .color(palette.text_primary),
    );
    ui.add_space(6.0);
}

/// First section header at the top of a tab (less top margin).
pub fn first_section_header(ui: &mut Ui, palette: &Win11Palette, title: &str) {
    ui.label(
        RichText::new(title)
            .font(palette.semibold(14.0))
            .color(palette.text_primary),
    );
    ui.add_space(6.0);
}

/// Authentic Windows 11 `SettingsCard` surface container.
pub fn settings_card(ui: &mut Ui, palette: &Win11Palette, add_contents: impl FnOnce(&mut Ui)) {
    Frame::default()
        .fill(palette.card_bg)
        .stroke(Stroke::new(1.0_f32, palette.card_border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(16, 13))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
    ui.add_space(4.0);
}

/// Subtle 1 px hairline divider inside a grouped `SettingsCard`.
pub fn card_divider(ui: &mut Ui, palette: &Win11Palette) {
    ui.add_space(8.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().line_segment(
            [
                pos2(rect.left() - 16.0, rect.center().y),
                pos2(rect.right() + 16.0, rect.center().y),
            ],
            Stroke::new(1.0_f32, palette.divider),
        );
    }
    ui.add_space(8.0);
}

/// Animated Windows 11 pill ToggleSwitch (`40 x 20 px`).
pub fn toggle_switch(ui: &mut Ui, palette: &Win11Palette, on: &mut bool) -> Response {
    let desired = vec2(40.0, 20.0);
    let (rect, mut response) = ui.allocate_exact_size(desired, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }

    if ui.is_rect_visible(rect) {
        let enabled = ui.is_enabled();
        let how_on = ui.ctx().animate_bool_with_time(response.id, *on, 0.14);
        let painter = ui.painter();
        let radius = rect.height() * 0.5;

        let alpha_scale = if enabled { 1.0 } else { 0.45 };
        let scale_alpha = |c: Color32| -> Color32 {
            Color32::from_rgba_unmultiplied(
                c.r(),
                c.g(),
                c.b(),
                ((c.a() as f32) * alpha_scale).round() as u8,
            )
        };

        if *on {
            let fill = if response.is_pointer_button_down_on() {
                palette.accent_pressed
            } else if response.hovered() {
                palette.accent_hover
            } else {
                palette.accent
            };
            painter.rect_filled(rect, CornerRadius::same(radius as u8), scale_alpha(fill));
        } else {
            let fill = if response.hovered() {
                palette.control_bg_hover
            } else {
                palette.toggle_off_bg
            };
            painter.rect_filled(rect, CornerRadius::same(radius as u8), scale_alpha(fill));
            painter.rect_stroke(
                rect,
                CornerRadius::same(radius as u8),
                Stroke::new(1.25_f32, scale_alpha(palette.toggle_off_border)),
                StrokeKind::Inside,
            );
        }

        let knob_r = if response.hovered() && enabled { 6.5 } else { 5.8 };
        let knob_x = egui::lerp((rect.left() + 10.0)..=(rect.right() - 10.0), how_on);
        let knob_color = if *on {
            palette.on_accent
        } else {
            palette.toggle_off_knob
        };
        painter.circle_filled(
            pos2(knob_x, rect.center().y),
            knob_r,
            scale_alpha(knob_color),
        );
    }

    response
}

/// Draws a standard Win11 Settings toggle row (Title + optional subtitle on the left,
/// `"Ativado"/"Desativado"` + `toggle_switch` on the right).
pub fn toggle_row(
    ui: &mut Ui,
    palette: &Win11Palette,
    title: &str,
    description: Option<&str>,
    value: &mut bool,
) -> Response {
    let enabled = ui.is_enabled();
    let total_w = ui.available_width();
    let right_col_w = 114.0;
    let left_col_w = (total_w - right_col_w - 12.0).max(160.0);

    let mut toggle_resp: Option<Response> = None;
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            vec2(left_col_w, 0.0),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.add(
                    Label::new(
                        RichText::new(title)
                            .font(palette.regular(13.5))
                            .color(if enabled {
                                palette.text_primary
                            } else {
                                palette.text_tertiary
                            }),
                    )
                    .wrap(),
                );
                if let Some(desc) = description {
                    ui.add_space(1.5);
                    ui.add(
                        Label::new(
                            RichText::new(desc)
                                .font(palette.regular(12.0))
                                .color(if enabled {
                                    palette.text_secondary
                                } else {
                                    palette.text_tertiary
                                }),
                        )
                        .wrap(),
                    );
                }
            },
        );

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let resp = toggle_switch(ui, palette, value);
            ui.add_space(8.0);
            let state_text = if *value { "Ativado" } else { "Desativado" };
            ui.label(
                RichText::new(state_text)
                    .font(palette.regular(12.5))
                    .color(if enabled {
                        palette.text_secondary
                    } else {
                        palette.text_tertiary
                    }),
            );
            toggle_resp = Some(resp);
        });
    });

    toggle_resp.expect("toggle_switch always runs")
}

/// Convenience: a standalone `SettingsCard` containing a single `toggle_row`.
pub fn toggle_card(
    ui: &mut Ui,
    palette: &Win11Palette,
    title: &str,
    description: Option<&str>,
    value: &mut bool,
) -> Response {
    let mut resp = None;
    settings_card(ui, palette, |ui| {
        resp = Some(toggle_row(ui, palette, title, description, value));
    });
    resp.expect("toggle_row always runs")
}

/// Custom Windows 11 Fluent Slider with 4 px track, accent progress fill, and concentric thumb.
pub fn fluent_slider_f32(
    ui: &mut Ui,
    palette: &Win11Palette,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: Option<f32>,
) -> Response {
    let desired = vec2(ui.available_width().max(120.0), 26.0);
    let (rect, mut response) = ui.allocate_exact_size(desired, Sense::click_and_drag());

    let min = *range.start();
    let max = *range.end();
    let span = (max - min).max(f32::EPSILON);

    let thumb_r = 9.0;
    let track_left = rect.left() + thumb_r;
    let track_right = rect.right() - thumb_r;
    let track_w = (track_right - track_left).max(1.0);

    if ui.is_enabled()
        && (response.dragged() || response.clicked())
        && let Some(pointer) = response.interact_pointer_pos()
    {
        let t = ((pointer.x - track_left) / track_w).clamp(0.0, 1.0);
        let mut new_val = min + t * span;
        if let Some(s) = step
            && s > 0.0
        {
            new_val = (new_val / s).round() * s;
        }
        new_val = new_val.clamp(min, max);
        if (*value - new_val).abs() > 1e-5 {
            *value = new_val;
            response.mark_changed();
        }
    }

    if ui.is_rect_visible(rect) {
        let enabled = ui.is_enabled();
        let painter = ui.painter();
        let cy = rect.center().y;
        let t = ((*value - min) / span).clamp(0.0, 1.0);
        let thumb_x = track_left + t * track_w;

        let alpha = if enabled { 1.0 } else { 0.42 };
        let dim = |c: Color32| -> Color32 {
            Color32::from_rgba_unmultiplied(
                c.r(),
                c.g(),
                c.b(),
                ((c.a() as f32) * alpha).round() as u8,
            )
        };

        // Full inactive track (4 px height)
        let track_rect = Rect::from_min_max(
            pos2(track_left, cy - 2.0),
            pos2(track_right, cy + 2.0),
        );
        painter.rect_filled(track_rect, CornerRadius::same(2), dim(palette.slider_track));

        // Accent filled segment
        if thumb_x > track_left {
            let fill_rect = Rect::from_min_max(
                pos2(track_left, cy - 2.0),
                pos2(thumb_x, cy + 2.0),
            );
            painter.rect_filled(fill_rect, CornerRadius::same(2), dim(palette.accent));
        }

        // Concentric Fluent thumb: outer ring + inner accent dot that expands on hover/drag
        let center = pos2(thumb_x, cy);
        painter.circle_filled(center, thumb_r, dim(palette.slider_thumb_outer));
        painter.circle_stroke(
            center,
            thumb_r,
            Stroke::new(1.0_f32, dim(palette.slider_thumb_border)),
        );

        let inner_r = if !enabled {
            4.5
        } else if response.dragged() {
            4.2
        } else if response.hovered() {
            6.0
        } else {
            5.0
        };
        painter.circle_filled(center, inner_r, dim(palette.accent));
    }

    response
}

/// Standard Win11 slider row inside a card: title + formatted value badge on top,
/// optional subtitle, and full-width Fluent slider below.
#[allow(clippy::too_many_arguments)]
pub fn slider_row_f32(
    ui: &mut Ui,
    palette: &Win11Palette,
    title: &str,
    description: Option<&str>,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    step: Option<f32>,
    formatted_value: &str,
) -> Response {
    let enabled = ui.is_enabled();
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(title)
                .font(palette.regular(13.5))
                .color(if enabled {
                    palette.text_primary
                } else {
                    palette.text_tertiary
                }),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            value_badge(ui, palette, formatted_value, enabled);
        });
    });

    if let Some(desc) = description {
        ui.add_space(1.5);
        ui.add(
            Label::new(
                RichText::new(desc)
                    .font(palette.regular(12.0))
                    .color(if enabled {
                        palette.text_secondary
                    } else {
                        palette.text_tertiary
                    }),
            )
            .wrap(),
        );
    }

    ui.add_space(4.0);
    fluent_slider_f32(ui, palette, value, range, step)
}

/// Integer slider row wrapper (e.g. milliseconds or item count).
#[allow(clippy::too_many_arguments)]
pub fn slider_row_u32(
    ui: &mut Ui,
    palette: &Win11Palette,
    title: &str,
    description: Option<&str>,
    value: &mut u32,
    range: std::ops::RangeInclusive<u32>,
    step: u32,
    formatted_value: &str,
) -> Response {
    let mut as_f32 = *value as f32;
    let f_range = (*range.start() as f32)..=(*range.end() as f32);
    let resp = slider_row_f32(
        ui,
        palette,
        title,
        description,
        &mut as_f32,
        f_range,
        Some(step.max(1) as f32),
        formatted_value,
    );
    let rounded = as_f32.round().clamp(*range.start() as f32, *range.end() as f32) as u32;
    *value = rounded;
    resp
}

/// Subtle Fluent value pill shown on the right of slider headers.
pub fn value_badge(ui: &mut Ui, palette: &Win11Palette, text: &str, enabled: bool) {
    Frame::default()
        .fill(palette.card_sub_bg)
        .stroke(Stroke::new(1.0_f32, palette.card_border))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text)
                    .font(palette.semibold(12.0))
                    .color(if enabled {
                        palette.text_primary
                    } else {
                        palette.text_tertiary
                    }),
            );
        });
}

/// Clean Windows 11 segmented selector for short mutually-exclusive options.
pub fn segmented_choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    palette: &Win11Palette,
    current: &mut T,
    options: &[(T, &str)],
) -> bool {
    let mut changed = false;
    Frame::default()
        .fill(palette.card_sub_bg)
        .stroke(Stroke::new(1.0_f32, palette.card_border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(3.0, 3.0);
                for &(val, label) in options {
                    let selected = *current == val;
                    let text_galley = ui.painter().layout_no_wrap(
                        label.to_string(),
                        if selected {
                            palette.semibold(12.5)
                        } else {
                            palette.regular(12.5)
                        },
                        palette.text_primary,
                    );
                    let desired = vec2((text_galley.size().x + 18.0).max(64.0), 28.0);
                    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
                    if resp.clicked() && !selected {
                        *current = val;
                        changed = true;
                    }
                    if ui.is_rect_visible(rect) {
                        let painter = ui.painter();
                        if selected {
                            painter.rect_filled(rect, CornerRadius::same(4), palette.control_bg_hover);
                            painter.rect_stroke(
                                rect,
                                CornerRadius::same(4),
                                Stroke::new(1.0_f32, palette.control_border),
                                StrokeKind::Inside,
                            );
                            // Bottom accent indicator bar (signature WinUI 3 pivot/segment style)
                            let bar = Rect::from_center_size(
                                pos2(rect.center().x, rect.bottom() - 2.0),
                                vec2((rect.width() * 0.42).min(28.0), 2.5),
                            );
                            painter.rect_filled(bar, CornerRadius::same(1), palette.accent);
                        } else if resp.hovered() {
                            painter.rect_filled(rect, CornerRadius::same(4), palette.nav_hover_bg);
                        }

                        let text_color = if selected {
                            palette.text_primary
                        } else if resp.hovered() {
                            palette.text_primary
                        } else {
                            palette.text_secondary
                        };
                        painter.text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            label,
                            if selected {
                                palette.semibold(12.5)
                            } else {
                                palette.regular(12.5)
                            },
                            text_color,
                        );
                    }
                }
            });
        });
    changed
}

/// Authentic Windows 11 circular RadioButton row with title and optional subtitle.
pub fn radio_row<T: Copy + PartialEq>(
    ui: &mut Ui,
    palette: &Win11Palette,
    current: &mut T,
    value: T,
    title: &str,
    description: Option<&str>,
) -> bool {
    let selected = *current == value;
    let mut clicked = false;

    let row_resp = ui
        .horizontal(|ui| {
            let (circle_rect, circle_resp) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
            if circle_resp.clicked() {
                clicked = true;
            }
            if ui.is_rect_visible(circle_rect) {
                let painter = ui.painter();
                let center = circle_rect.center();
                let outer_r = 9.0;
                if selected {
                    painter.circle_filled(center, outer_r, palette.accent);
                    let dot_r = if circle_resp.hovered() { 4.8 } else { 4.2 };
                    painter.circle_filled(center, dot_r, palette.on_accent);
                } else {
                    let fill = if circle_resp.hovered() {
                        palette.control_bg_hover
                    } else {
                        palette.toggle_off_bg
                    };
                    painter.circle_filled(center, outer_r, fill);
                    painter.circle_stroke(
                        center,
                        outer_r,
                        Stroke::new(1.25_f32, palette.toggle_off_border),
                    );
                }
            }

            ui.add_space(6.0);
            let label_resp = ui
                .vertical(|ui| {
                    let r1 = ui.add(
                        Label::new(
                            RichText::new(title)
                                .font(if selected {
                                    palette.semibold(13.5)
                                } else {
                                    palette.regular(13.5)
                                })
                                .color(palette.text_primary),
                        )
                        .wrap()
                        .sense(Sense::click()),
                    );
                    if r1.clicked() {
                        clicked = true;
                    }
                    if let Some(desc) = description {
                        ui.add_space(1.0);
                        let r2 = ui.add(
                            Label::new(
                                RichText::new(desc)
                                    .font(palette.regular(12.0))
                                    .color(palette.text_secondary),
                            )
                            .wrap()
                            .sense(Sense::click()),
                        );
                        if r2.clicked() {
                            clicked = true;
                        }
                    }
                })
                .response;
            if label_resp.clicked() {
                clicked = true;
            }
        })
        .response;

    if row_resp.clicked() {
        clicked = true;
    }
    if clicked && !selected {
        *current = value;
        return true;
    }
    false
}

/// Compact Fluent button styles matching Windows 11 WinUI 3 buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FluentButtonKind {
    Secondary,
    Accent,
    Danger,
}

pub fn fluent_button(
    ui: &mut Ui,
    palette: &Win11Palette,
    label: &str,
    kind: FluentButtonKind,
    min_width: Option<f32>,
) -> Response {
    let font = if kind == FluentButtonKind::Accent {
        palette.semibold(13.0)
    } else {
        palette.regular(13.0)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), palette.text_primary);
    let w = (galley.size().x + 28.0).max(min_width.unwrap_or(0.0));
    let (rect, response) = ui.allocate_exact_size(vec2(w, 32.0), Sense::click());

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let (bg, border, fg) = match kind {
            FluentButtonKind::Secondary => {
                let bg = if response.is_pointer_button_down_on() {
                    palette.control_bg_pressed
                } else if response.hovered() {
                    palette.control_bg_hover
                } else {
                    palette.control_bg
                };
                let border = if response.hovered() {
                    palette.control_border_strong
                } else {
                    palette.control_border
                };
                (bg, border, palette.text_primary)
            }
            FluentButtonKind::Accent => {
                let bg = if response.is_pointer_button_down_on() {
                    palette.accent_pressed
                } else if response.hovered() {
                    palette.accent_hover
                } else {
                    palette.accent
                };
                (bg, bg, palette.on_accent)
            }
            FluentButtonKind::Danger => {
                let bg = if response.hovered() {
                    palette.danger_bg_hover
                } else {
                    palette.danger_bg
                };
                (bg, palette.danger_border, palette.danger_text)
            }
        };

        painter.rect_filled(rect, CornerRadius::same(5), bg);
        painter.rect_stroke(
            rect,
            CornerRadius::same(5),
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, font, fg);
    }

    response
}

/// Windows 11 Fluent TextBox with bottom accent focus underline.
pub fn fluent_text_input(
    ui: &mut Ui,
    palette: &Win11Palette,
    text: &mut String,
    placeholder: &str,
) -> Response {
    let mut resp_out = None;
    let frame = Frame::default()
        .fill(palette.control_bg)
        .stroke(Stroke::new(1.0_f32, palette.control_border))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(10, 6));

    let inner = frame.show(ui, |ui| {
        let resp = ui.add(
            TextEdit::singleline(text)
                .frame(false)
                .desired_width(ui.available_width())
                .hint_text(
                    RichText::new(placeholder)
                        .font(palette.regular(13.0))
                        .color(palette.text_tertiary),
                ),
        );
        resp_out = Some(resp);
    });

    let resp = resp_out.expect("text edit always runs");
    if ui.is_rect_visible(inner.response.rect) {
        let r = inner.response.rect;
        let underline_color = if resp.has_focus() {
            palette.accent
        } else {
            palette.control_border_strong
        };
        let thickness = if resp.has_focus() { 2.0 } else { 1.0 };
        ui.painter().line_segment(
            [
                pos2(r.left() + 4.0, r.bottom() - thickness * 0.5),
                pos2(r.right() - 4.0, r.bottom() - thickness * 0.5),
            ],
            Stroke::new(thickness, underline_color),
        );
    }
    resp
}

/// Windows 11 InfoBar notification banner with accent icon and dismiss button.
/// Returns `true` if the user clicked the dismiss button.
pub fn info_bar(ui: &mut Ui, palette: &Win11Palette, message: &str) -> bool {
    let mut dismissed = false;
    Frame::default()
        .fill(palette.info_bg)
        .stroke(Stroke::new(1.0_f32, palette.info_border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // Accent info circle badge
                let (icon_rect, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                if ui.is_rect_visible(icon_rect) {
                    let p = ui.painter();
                    let c = icon_rect.center();
                    p.circle_filled(c, 8.5, palette.accent);
                    p.text(
                        c,
                        egui::Align2::CENTER_CENTER,
                        "i",
                        palette.semibold(11.5),
                        palette.on_accent,
                    );
                }

                ui.add_space(4.0);
                let text_w = (ui.available_width() - 32.0).max(120.0);
                ui.allocate_ui_with_layout(
                    vec2(text_w, 0.0),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        ui.add(
                            Label::new(
                                RichText::new(message)
                                    .font(palette.regular(13.0))
                                    .color(palette.text_primary),
                            )
                            .wrap(),
                        );
                    },
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (close_rect, close_resp) =
                        ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                    if close_resp.clicked() {
                        dismissed = true;
                    }
                    if ui.is_rect_visible(close_rect) {
                        let p = ui.painter();
                        if close_resp.hovered() {
                            p.rect_filled(close_rect, CornerRadius::same(4), palette.nav_hover_bg);
                        }
                        let c = close_rect.center();
                        let d = 4.2;
                        let st = Stroke::new(1.4_f32, palette.text_secondary);
                        p.line_segment([pos2(c.x - d, c.y - d), pos2(c.x + d, c.y + d)], st);
                        p.line_segment([pos2(c.x + d, c.y - d), pos2(c.x - d, c.y + d)], st);
                    }
                });
            });
        });
    ui.add_space(10.0);
    dismissed
}

/// Interactive pill toggle chip used for the 4 Windows 11 Dock shortcut buttons.
pub fn chip_toggle(ui: &mut Ui, palette: &Win11Palette, label: &str, active: &mut bool) -> Response {
    let font = if *active {
        palette.semibold(12.5)
    } else {
        palette.regular(12.5)
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), palette.text_primary);
    let desired = vec2(galley.size().x + 34.0, 32.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired, Sense::click());
    if resp.clicked() {
        *active = !*active;
        resp.mark_changed();
    }

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let (bg, border, fg) = if *active {
            let tint = Color32::from_rgba_unmultiplied(
                palette.accent.r(),
                palette.accent.g(),
                palette.accent.b(),
                if palette.dark { 46 } else { 30 },
            );
            (tint, palette.accent, palette.text_primary)
        } else {
            let bg = if resp.hovered() {
                palette.control_bg_hover
            } else {
                palette.control_bg
            };
            (bg, palette.control_border, palette.text_secondary)
        };

        p.rect_filled(rect, CornerRadius::same(6), bg);
        p.rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0_f32, border), StrokeKind::Inside);

        // Small status dot / check indicator on the left
        let dot_c = pos2(rect.left() + 14.0, rect.center().y);
        if *active {
            p.circle_filled(dot_c, 4.0, palette.accent);
        } else {
            p.circle_stroke(dot_c, 4.0, Stroke::new(1.2_f32, palette.toggle_off_border));
        }

        p.text(
            pos2(rect.left() + 25.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            font,
            fg,
        );
    }

    resp
}

#[allow(dead_code)]
fn _assert_pos2(_: Pos2, _: Vec2) {}
