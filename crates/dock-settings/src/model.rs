use crate::theme::{Win11Palette, apply_win11_theme};
use crate::widgets::{
    FluentButtonKind, NavIcon, card_divider, chip_toggle, first_section_header, fluent_button,
    fluent_text_input, info_bar, nav_item, paint_app_badge, radio_row, section_header,
    segmented_choice, settings_card, slider_row_f32, slider_row_u32, toggle_card, toggle_row,
};
use crossbeam_channel::Sender;
use dock_core::{
    DockConfig, DockPosition, MultiWindowClick, StackDisplayStyle, StackFolderConfig, StackSortBy,
    ThemeMode, VisualPreset,
};
use egui::{Align, Frame, Label, Layout, Margin, RichText, Sense, Stroke, Ui, vec2};

const SIDEBAR_WIDTH: f32 = 246.0;
const CONTENT_MAX_WIDTH: f32 = 760.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    SizeAndMagnification,
    AppearanceAndGlass,
    BehaviorAndAnimations,
    WindowsIntegration,
    StacksAndTrash,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 5] = [
        SettingsTab::SizeAndMagnification,
        SettingsTab::AppearanceAndGlass,
        SettingsTab::BehaviorAndAnimations,
        SettingsTab::WindowsIntegration,
        SettingsTab::StacksAndTrash,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsTab::SizeAndMagnification => "Tamanho e Ampliação",
            SettingsTab::AppearanceAndGlass => "Aparência e Vidro",
            SettingsTab::BehaviorAndAnimations => "Comportamento e Efeitos",
            SettingsTab::WindowsIntegration => "Sistema Windows 11",
            SettingsTab::StacksAndTrash => "Stacks e Lixeira",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            SettingsTab::SizeAndMagnification => {
                "Ajuste a escala dos ícones, o efeito lupa e o posicionamento do Dock."
            }
            SettingsTab::AppearanceAndGlass => {
                "Personalize o tema, o material translúcido, os cantos e o espaçamento."
            }
            SettingsTab::BehaviorAndAnimations => {
                "Controle a ocultação automática, as animações e o comportamento de clique."
            }
            SettingsTab::WindowsIntegration => {
                "Gerencie atalhos do sistema, barra de tarefas nativa, janelas e ícones de status."
            }
            SettingsTab::StacksAndTrash => {
                "Configure a Lixeira e as pastas de acesso rápido exibidas no Dock."
            }
        }
    }

    fn icon(self) -> NavIcon {
        match self {
            SettingsTab::SizeAndMagnification => NavIcon::SizeAndMagnification,
            SettingsTab::AppearanceAndGlass => NavIcon::AppearanceAndGlass,
            SettingsTab::BehaviorAndAnimations => NavIcon::BehaviorAndAnimations,
            SettingsTab::WindowsIntegration => NavIcon::WindowsIntegration,
            SettingsTab::StacksAndTrash => NavIcon::StacksAndTrash,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SettingsEvent {
    ConfigChanged(DockConfig),
    ResetDefaults,
    RestoreNativeTaskbarNow,
    CloseRequested,
}

/// Interactive Windows 11 Fluent-style "Ajustes do Dock" panel backed by `egui`.
/// Designed to run on demand (0 MB in background when closed) and stream live config changes.
pub struct SettingsPanel {
    pub draft: DockConfig,
    pub active_tab: SettingsTab,
    pub system_is_dark: bool,
    pub new_stack_name: String,
    pub new_stack_path: String,
    pub status_banner: Option<String>,
    /// Set by the "Fechar" button; the window host closes the window on the next frame.
    pub close_requested: bool,
    tx: Sender<SettingsEvent>,
}

impl SettingsPanel {
    pub fn new(initial: DockConfig, system_is_dark: bool, tx: Sender<SettingsEvent>) -> Self {
        Self {
            draft: initial.sanitized(),
            active_tab: SettingsTab::SizeAndMagnification,
            system_is_dark,
            new_stack_name: String::new(),
            new_stack_path: String::new(),
            status_banner: None,
            close_requested: false,
            tx,
        }
    }

    /// Returns whether the panel should currently render in Dark Mode.
    pub fn effective_dark(&self) -> bool {
        self.draft.is_dark(self.system_is_dark)
    }

    /// "Fechar" button or the window's close box: tells the Dock (so it can flush the config
    /// to disk) and asks the window host to destroy the window.
    pub fn request_close(&mut self) {
        self.close_requested = true;
        let _ = self.tx.send(SettingsEvent::CloseRequested);
    }

    /// Replaces the draft with a config changed elsewhere (Dock menus) without echoing it back.
    pub fn sync_external(&mut self, config: DockConfig, system_is_dark: bool) {
        self.draft = config.sanitized();
        self.system_is_dark = system_is_dark;
    }

    /// Applies the Windows 11 Fluent Design 2 theme to `ctx`.
    pub fn apply_theme(ctx: &egui::Context, dark: bool) -> Win11Palette {
        apply_win11_theme(ctx, dark)
    }

    /// Kept for compatibility with any caller invoking the previous theme entry point.
    pub fn apply_macos_theme(ctx: &egui::Context, dark: bool) {
        let _ = apply_win11_theme(ctx, dark);
    }

    pub fn emit_change(&mut self) {
        self.draft = self.draft.clone().sanitized();
        let _ = self.tx.send(SettingsEvent::ConfigChanged(self.draft.clone()));
    }

    pub fn reset_to_defaults(&mut self) {
        self.draft = DockConfig::default();
        self.status_banner = Some("Configurações padrão do Dock restauradas.".to_string());
        let _ = self.tx.send(SettingsEvent::ResetDefaults);
        let _ = self.tx.send(SettingsEvent::ConfigChanged(self.draft.clone()));
    }

    pub fn add_draft_stack(&mut self) -> bool {
        let name = self.new_stack_name.trim();
        let path = self.new_stack_path.trim();
        if name.is_empty() || path.is_empty() {
            self.status_banner =
                Some("Informe nome e caminho da pasta para adicionar o Stack.".into());
            return false;
        }
        let id = name
            .to_ascii_lowercase()
            .replace(|c: char| !c.is_ascii_alphanumeric(), "_");
        self.draft.stacks.push(StackFolderConfig {
            id,
            name: name.to_string(),
            path: path.to_string(),
            display_style: StackDisplayStyle::Auto,
            sort_by: StackSortBy::DateModified,
            max_items: 24,
        });
        self.new_stack_name.clear();
        self.new_stack_path.clear();
        self.status_banner = Some("Pasta adicionada aos Stacks do Dock.".into());
        self.emit_change();
        true
    }

    pub fn remove_draft_stack(&mut self, idx: usize) -> bool {
        if idx < self.draft.stacks.len() {
            self.draft.stacks.remove(idx);
            self.emit_change();
            true
        } else {
            false
        }
    }

    /// Renders the complete Windows 11 Settings-style "Ajustes do Dock" UI.
    pub fn draw_ui(&mut self, ctx: &egui::Context) {
        let dark = self.effective_dark();
        let palette = Self::apply_theme(ctx, dark);

        let before = self.draft.clone();

        // Windows 11 NavigationView sidebar
        let sidebar_frame = Frame::default()
            .fill(palette.backdrop)
            .inner_margin(Margin {
                left: 12,
                right: 12,
                top: 16,
                bottom: 14,
            });

        egui::SidePanel::left("dock_settings_sidebar")
            .resizable(false)
            .exact_width(SIDEBAR_WIDTH)
            .frame(sidebar_frame)
            .show_separator_line(true)
            .show(ctx, |ui| {
                self.draw_sidebar(ui, &palette);
            });

        // Main Settings page surface
        let content_frame = Frame::default()
            .fill(palette.backdrop)
            .inner_margin(Margin {
                left: 26,
                right: 26,
                top: 22,
                bottom: 18,
            });

        egui::CentralPanel::default()
            .frame(content_frame)
            .show(ctx, |ui| {
                let content_w = ui.available_width().min(CONTENT_MAX_WIDTH);

                // Fixed page header (Win11 Settings style)
                ui.allocate_ui_with_layout(
                    vec2(content_w, 0.0),
                    Layout::top_down(Align::LEFT),
                    |ui| {
                        ui.label(
                            RichText::new(self.active_tab.label())
                                .font(palette.semibold(26.0))
                                .color(palette.text_primary),
                        );
                        ui.add_space(3.0);
                        ui.add(
                            Label::new(
                                RichText::new(self.active_tab.subtitle())
                                    .font(palette.regular(12.5))
                                    .color(palette.text_secondary),
                            )
                            .wrap(),
                        );
                        ui.add_space(14.0);

                        if let Some(banner) = self.status_banner.clone()
                            && info_bar(ui, &palette, &banner)
                        {
                            self.status_banner = None;
                        }
                    },
                );

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let scroll_w = ui.available_width().min(CONTENT_MAX_WIDTH);
                        ui.allocate_ui_with_layout(
                            vec2(scroll_w, 0.0),
                            Layout::top_down(Align::LEFT),
                            |ui| {
                                match self.active_tab {
                                    SettingsTab::SizeAndMagnification => {
                                        self.draw_size_and_magnification(ui, &palette);
                                    }
                                    SettingsTab::AppearanceAndGlass => {
                                        self.draw_appearance_and_glass(ui, &palette);
                                    }
                                    SettingsTab::BehaviorAndAnimations => {
                                        self.draw_behavior_and_animations(ui, &palette);
                                    }
                                    SettingsTab::WindowsIntegration => {
                                        self.draw_windows_integration(ui, &palette);
                                    }
                                    SettingsTab::StacksAndTrash => {
                                        self.draw_stacks_and_trash(ui, &palette);
                                    }
                                }
                                ui.add_space(14.0);
                            },
                        );
                    });
            });

        if self.draft != before {
            self.emit_change();
        }
    }

    fn draw_sidebar(&mut self, ui: &mut Ui, palette: &Win11Palette) {
        // App identity header
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            let (badge_rect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
            if ui.is_rect_visible(badge_rect) {
                paint_app_badge(ui.painter(), badge_rect, palette);
            }
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(
                    RichText::new("Ajustes do Dock")
                        .font(palette.semibold(14.5))
                        .color(palette.text_primary),
                );
                ui.label(
                    RichText::new("Win Dock Island")
                        .font(palette.regular(11.5))
                        .color(palette.text_secondary),
                );
            });
        });

        ui.add_space(18.0);

        // Navigation items
        for tab in SettingsTab::ALL {
            let selected = self.active_tab == tab;
            if nav_item(ui, palette, tab.icon(), tab.label(), selected).clicked() {
                self.active_tab = tab;
            }
            ui.add_space(3.0);
        }

        // Bottom actions pinned to footer
        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
            let full_w = ui.available_width();
            if fluent_button(ui, palette, "Fechar", FluentButtonKind::Secondary, Some(full_w))
                .clicked()
            {
                self.request_close();
            }
            ui.add_space(6.0);
            if fluent_button(
                ui,
                palette,
                "Restaurar padrões",
                FluentButtonKind::Secondary,
                Some(full_w),
            )
            .clicked()
            {
                self.reset_to_defaults();
            }
            ui.add_space(10.0);
            let (div_rect, _) = ui.allocate_exact_size(vec2(full_w, 1.0), Sense::hover());
            if ui.is_rect_visible(div_rect) {
                ui.painter().line_segment(
                    [
                        egui::pos2(div_rect.left() + 4.0, div_rect.center().y),
                        egui::pos2(div_rect.right() - 4.0, div_rect.center().y),
                    ],
                    Stroke::new(1.0_f32, palette.divider),
                );
            }
        });
    }

    fn draw_size_and_magnification(&mut self, ui: &mut Ui, palette: &Win11Palette) {
        first_section_header(ui, palette, "Dimensão e posição");

        settings_card(ui, palette, |ui| {
            let badge = format!("{:.0} px", self.draft.icon_size);
            slider_row_f32(
                ui,
                palette,
                "Tamanho dos ícones",
                Some("Define a largura e altura base dos ícones no Dock."),
                &mut self.draft.icon_size,
                32.0..=96.0,
                Some(1.0),
                &badge,
            );
        });

        settings_card(ui, palette, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Posição na tela")
                            .font(palette.regular(13.5))
                            .color(palette.text_primary),
                    );
                    ui.add_space(1.5);
                    ui.label(
                        RichText::new("Escolha em qual borda do monitor o Dock ficará encaixado.")
                            .font(palette.regular(12.0))
                            .color(palette.text_secondary),
                    );
                });
            });
            ui.add_space(8.0);
            segmented_choice(
                ui,
                palette,
                &mut self.draft.position,
                &[
                    (DockPosition::Bottom, "Inferior"),
                    (DockPosition::Left, "Esquerda"),
                    (DockPosition::Right, "Direita"),
                ],
            );
        });

        section_header(ui, palette, "Ampliação (efeito lupa)");

        settings_card(ui, palette, |ui| {
            toggle_row(
                ui,
                palette,
                "Ativar ampliação (efeito lupa do macOS)",
                Some("Aumenta suavemente os ícones próximos ao cursor do mouse."),
                &mut self.draft.magnification_enabled,
            );

            card_divider(ui, palette);

            ui.add_enabled_ui(self.draft.magnification_enabled, |ui| {
                let scale_badge = format!("{:.2}x", self.draft.magnification_scale);
                slider_row_f32(
                    ui,
                    palette,
                    "Escala máxima da lupa",
                    Some("Fator de aumento aplicado ao ícone diretamente sob o cursor."),
                    &mut self.draft.magnification_scale,
                    1.0..=2.2,
                    Some(0.05),
                    &scale_badge,
                );

                ui.add_space(10.0);

                let radius_badge = format!("{:.1} ícones", self.draft.magnification_radius_slots);
                slider_row_f32(
                    ui,
                    palette,
                    "Raio de influência dos ícones vizinhos",
                    Some("Quantos ícones ao redor acompanham a curva de ampliação."),
                    &mut self.draft.magnification_radius_slots,
                    1.2..=5.0,
                    Some(0.1),
                    &radius_badge,
                );
            });
        });
    }

    fn draw_appearance_and_glass(&mut self, ui: &mut Ui, palette: &Win11Palette) {
        first_section_header(ui, palette, "Tema e material");

        settings_card(ui, palette, |ui| {
            ui.label(
                RichText::new("Tema de cores")
                    .font(palette.regular(13.5))
                    .color(palette.text_primary),
            );
            ui.add_space(1.5);
            ui.label(
                RichText::new("Sincronize com o tema claro/escuro do Windows 11 ou fixe manualmente.")
                    .font(palette.regular(12.0))
                    .color(palette.text_secondary),
            );
            ui.add_space(8.0);
            segmented_choice(
                ui,
                palette,
                &mut self.draft.theme,
                &[
                    (ThemeMode::Auto, "Automático (Win11)"),
                    (ThemeMode::Light, "Claro"),
                    (ThemeMode::Dark, "Escuro"),
                ],
            );
        });

        settings_card(ui, palette, |ui| {
            ui.label(
                RichText::new("Estilo de vidro (Preset)")
                    .font(palette.regular(13.5))
                    .color(palette.text_primary),
            );
            ui.add_space(1.5);
            ui.label(
                RichText::new("Define a translucidez, o brilho especular e o contraste da cápsula.")
                    .font(palette.regular(12.0))
                    .color(palette.text_secondary),
            );
            ui.add_space(8.0);
            segmented_choice(
                ui,
                palette,
                &mut self.draft.visual_preset,
                &[
                    (VisualPreset::SonomaGlass, "Sonoma / Sequoia Glass"),
                    (VisualPreset::LiquidGlass, "Liquid Glass"),
                    (VisualPreset::Win11Mica, "Win11 Mica"),
                ],
            );
        });

        section_header(ui, palette, "Ajuste fino do vidro e geometria");

        settings_card(ui, palette, |ui| {
            let opacity_badge = format!("{:.0}%", self.draft.glass_opacity * 100.0);
            slider_row_f32(
                ui,
                palette,
                "Opacidade do vidro",
                Some("Controla a densidade da coloração translúcida do fundo do Dock."),
                &mut self.draft.glass_opacity,
                0.15..=0.95,
                Some(0.01),
                &opacity_badge,
            );

            card_divider(ui, palette);

            let corner_badge = format!("{:.0} px", self.draft.corner_radius);
            slider_row_f32(
                ui,
                palette,
                "Arredondamento das bordas",
                Some("Raio dos cantos da cápsula do Dock."),
                &mut self.draft.corner_radius,
                6.0..=36.0,
                Some(1.0),
                &corner_badge,
            );

            card_divider(ui, palette);

            let margin_badge = format!("{:.0} px", self.draft.edge_margin);
            slider_row_f32(
                ui,
                palette,
                "Margem da borda da tela",
                Some("Distância entre o Dock e a extremidade do monitor."),
                &mut self.draft.edge_margin,
                0.0..=32.0,
                Some(1.0),
                &margin_badge,
            );
        });
    }

    fn draw_behavior_and_animations(&mut self, ui: &mut Ui, palette: &Win11Palette) {
        first_section_header(ui, palette, "Ocultação automática");

        settings_card(ui, palette, |ui| {
            toggle_row(
                ui,
                palette,
                "Ocultar e mostrar o Dock automaticamente",
                Some("Recolhe o Dock quando fora de uso e revela ao encostar na borda."),
                &mut self.draft.auto_hide,
            );

            card_divider(ui, palette);

            ui.add_enabled_ui(self.draft.auto_hide, |ui| {
                let delay_badge = format!("{} ms", self.draft.auto_hide_delay_ms);
                slider_row_u32(
                    ui,
                    palette,
                    "Atraso ao encostar na borda",
                    Some("Tempo de espera antes de exibir o Dock ao tocar na borda da tela."),
                    &mut self.draft.auto_hide_delay_ms,
                    0..=1000,
                    10,
                    &delay_badge,
                );
            });
        });

        section_header(ui, palette, "Animações e indicadores");

        toggle_card(
            ui,
            palette,
            "Animar abertura de aplicativos (Bounce)",
            Some("Faz o ícone saltar suavemente enquanto o aplicativo está iniciando."),
            &mut self.draft.animate_opening,
        );
        toggle_card(
            ui,
            palette,
            "Mostrar indicadores de aplicativos abertos",
            Some("Exibe um marcador discreto sob os aplicativos que possuem janelas ativas."),
            &mut self.draft.show_indicators,
        );
        toggle_card(
            ui,
            palette,
            "Mostrar aplicativos recentes no Dock",
            Some("Mantém aplicativos recentes não fixados em uma seção separada."),
            &mut self.draft.show_recents,
        );
        toggle_card(
            ui,
            palette,
            "Mostrar miniaturas de janelas ao passar o mouse",
            Some("Exibe pré-visualizações ao vivo das janelas ao pairar sobre um ícone."),
            &mut self.draft.show_window_previews,
        );
        toggle_card(
            ui,
            palette,
            "Saltar o ícone quando um aplicativo pedir atenção",
            Some("Anima o ícone quando uma janela sinalizar um alerta ou notificação."),
            &mut self.draft.bounce_on_attention,
        );

        section_header(ui, palette, "Janelas e listas de atalhos");

        settings_card(ui, palette, |ui| {
            ui.label(
                RichText::new("Ao clicar em um aplicativo com várias janelas")
                    .font(palette.semibold(13.5))
                    .color(palette.text_primary),
            );
            ui.add_space(8.0);

            radio_row(
                ui,
                palette,
                &mut self.draft.multi_window_click,
                MultiWindowClick::LastActive,
                "Mostrar a última janela usada",
                Some("Clicar novamente alterna entre as janelas abertas do aplicativo."),
            );
            ui.add_space(8.0);
            radio_row(
                ui,
                palette,
                &mut self.draft.multi_window_click,
                MultiWindowClick::ShowPreviews,
                "Mostrar as miniaturas das janelas (Windows 11)",
                Some("Abre o seletor visual de miniaturas para escolher qual janela focar."),
            );
            ui.add_space(8.0);
            radio_row(
                ui,
                palette,
                &mut self.draft.multi_window_click,
                MultiWindowClick::AllWindows,
                "Trazer todas as janelas para a frente (macOS)",
                Some("Restaura e exibe todas as janelas do aplicativo simultaneamente."),
            );
        });

        settings_card(ui, palette, |ui| {
            let mut items_u32 = self.draft.jump_list_max_items as u32;
            let badge = format!("{items_u32} itens");
            slider_row_u32(
                ui,
                palette,
                "Itens recentes nas Listas de Atalhos (clique direito)",
                Some("Quantidade máxima de arquivos ou tarefas exibidos no menu de contexto."),
                &mut items_u32,
                0..=20,
                1,
                &badge,
            );
            self.draft.jump_list_max_items = items_u32 as usize;
        });
    }

    fn draw_windows_integration(&mut self, ui: &mut Ui, palette: &Win11Palette) {
        first_section_header(ui, palette, "Botões do Windows 11 no Dock");

        settings_card(ui, palette, |ui| {
            ui.label(
                RichText::new("Atalhos nativos exibidos no Dock")
                    .font(palette.regular(13.5))
                    .color(palette.text_primary),
            );
            ui.add_space(2.0);
            ui.add(
                Label::new(
                    RichText::new(
                        "Clique direito em Iniciar abre o menu de acesso rápido (Win + X).",
                    )
                    .font(palette.regular(12.0))
                    .color(palette.text_secondary),
                )
                .wrap(),
            );
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                chip_toggle(ui, palette, "Iniciar", &mut self.draft.show_start_button);
                chip_toggle(ui, palette, "Pesquisar", &mut self.draft.show_search_button);
                chip_toggle(
                    ui,
                    palette,
                    "Visão de Tarefas",
                    &mut self.draft.show_task_view_button,
                );
                chip_toggle(ui, palette, "Widgets", &mut self.draft.show_widgets_button);
            });
        });

        section_header(ui, palette, "Sistema e área de trabalho");

        toggle_card(
            ui,
            palette,
            "Iniciar automaticamente com o Windows 11",
            Some("Executa o Dock automaticamente ao entrar na sua conta do Windows."),
            &mut self.draft.start_with_windows,
        );
        toggle_card(
            ui,
            palette,
            "Ocultar barra de tarefas nativa do Windows 11 enquanto o Dock rodar",
            Some("Mantém a barra nativa oculta durante o uso e restaura ao encerrar o app."),
            &mut self.draft.hide_native_taskbar,
        );
        toggle_card(
            ui,
            palette,
            "Reservar área de trabalho",
            Some("Evita que janelas maximizadas cubram o Dock e a barra do topo."),
            &mut self.draft.reserve_work_area,
        );

        section_header(ui, palette, "Janelas (estilo macOS)");

        settings_card(ui, palette, |ui| {
            let gap_badge = format!("{:.0} px", self.draft.window_gap);
            slider_row_f32(
                ui,
                palette,
                "Espaço das janelas (estilo macOS)",
                Some(
                    "Distância entre as janelas maximizadas e as bordas da tela, o Dock e a barra \
                     do topo; também afasta a ilha e os ícones do topo.",
                ),
                &mut self.draft.window_gap,
                0.0..=dock_core::MAX_WINDOW_GAP,
                Some(1.0),
                &gap_badge,
            );

            card_divider(ui, palette);

            toggle_row(
                ui,
                palette,
                "Cantos arredondados em todas as janelas (estilo macOS)",
                Some(
                    "O Windows nunca arredonda janelas maximizadas: maximizar faz a janela ocupar \
                     a área toda como uma janela normal, igual ao botão verde do Mac. Maximizar de \
                     novo volta ao tamanho anterior. Janelas encaixadas (Snap) lado a lado ficam \
                     separadas pelo espaço das janelas, com cantos redondos.",
                ),
                &mut self.draft.round_window_corners,
            );
        });

        section_header(ui, palette, "Barra de status no topo");

        settings_card(ui, palette, |ui| {
            toggle_row(
                ui,
                palette,
                "Mostrar ícones de status no canto superior direito",
                Some("Exibe Bandeja, Rede, Volume, Bateria e Relógio na barra superior."),
                &mut self.draft.show_status_pill,
            );

            card_divider(ui, palette);

            toggle_row(
                ui,
                palette,
                "Formato de relógio 24 horas",
                Some("Usa o formato 00:00–23:59 no relógio da barra de status."),
                &mut self.draft.clock_24h,
            );
        });

        section_header(ui, palette, "Recuperação");

        settings_card(ui, palette, |ui| {
            ui.label(
                RichText::new("Restaurar barra de tarefas nativa (emergência)")
                    .font(palette.regular(13.5))
                    .color(palette.text_primary),
            );
            ui.add_space(2.0);
            ui.add(
                Label::new(
                    RichText::new(
                        "Exibe imediatamente a barra de tarefas padrão do Windows 11 e desmarca a \
                         ocultação automática.",
                    )
                    .font(palette.regular(12.0))
                    .color(palette.text_secondary),
                )
                .wrap(),
            );
            ui.add_space(10.0);
            if fluent_button(
                ui,
                palette,
                "Restaurar barra de tarefas nativa agora",
                FluentButtonKind::Danger,
                None,
            )
            .clicked()
            {
                self.draft.hide_native_taskbar = false;
                self.status_banner = Some("Barra de tarefas nativa do Windows restaurada.".into());
                let _ = self.tx.send(SettingsEvent::RestoreNativeTaskbarNow);
            }
        });
    }

    fn draw_stacks_and_trash(&mut self, ui: &mut Ui, palette: &Win11Palette) {
        first_section_header(ui, palette, "Lixeira");

        toggle_card(
            ui,
            palette,
            "Exibir Lixeira funcional do Windows na extremidade do Dock",
            Some("Permite abrir, arrastar itens e esvaziar a Lixeira diretamente pelo Dock."),
            &mut self.draft.show_trash,
        );

        section_header(ui, palette, "Pastas configuradas (Stacks)");

        if self.draft.stacks.is_empty() {
            settings_card(ui, palette, |ui| {
                ui.label(
                    RichText::new("Nenhuma pasta Stack configurada no momento.")
                        .font(palette.regular(13.0))
                        .color(palette.text_secondary),
                );
            });
        } else {
            let mut remove_idx = None;
            for (idx, stack) in self.draft.stacks.iter_mut().enumerate() {
                settings_card(ui, palette, |ui| {
                    ui.horizontal(|ui| {
                        let info_w = (ui.available_width() - 104.0).max(160.0);
                        ui.allocate_ui_with_layout(
                            vec2(info_w, 0.0),
                            Layout::top_down(Align::LEFT),
                            |ui| {
                                ui.label(
                                    RichText::new(&stack.name)
                                        .font(palette.semibold(13.5))
                                        .color(palette.text_primary),
                                );
                                ui.add_space(1.5);
                                ui.add(
                                    Label::new(
                                        RichText::new(&stack.path)
                                            .font(palette.regular(12.0))
                                            .color(palette.text_secondary),
                                    )
                                    .wrap(),
                                );
                            },
                        );

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if fluent_button(
                                ui,
                                palette,
                                "Remover",
                                FluentButtonKind::Secondary,
                                Some(86.0),
                            )
                            .clicked()
                            {
                                remove_idx = Some(idx);
                            }
                        });
                    });

                    card_divider(ui, palette);

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Estilo de exibição")
                                .font(palette.regular(12.5))
                                .color(palette.text_secondary),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            segmented_choice(
                                ui,
                                palette,
                                &mut stack.display_style,
                                &[
                                    (StackDisplayStyle::Auto, "Auto"),
                                    (StackDisplayStyle::Fan, "Leque"),
                                    (StackDisplayStyle::Grid, "Grade"),
                                ],
                            );
                        });
                    });
                });
            }
            if let Some(idx) = remove_idx {
                self.remove_draft_stack(idx);
            }
        }

        section_header(ui, palette, "Adicionar nova pasta Stack");

        settings_card(ui, palette, |ui| {
            ui.label(
                RichText::new("Nome")
                    .font(palette.semibold(12.5))
                    .color(palette.text_primary),
            );
            ui.add_space(4.0);
            fluent_text_input(ui, palette, &mut self.new_stack_name, "Ex.: Documentos");

            ui.add_space(10.0);

            ui.label(
                RichText::new("Caminho da pasta")
                    .font(palette.semibold(12.5))
                    .color(palette.text_primary),
            );
            ui.add_space(4.0);
            fluent_text_input(
                ui,
                palette,
                &mut self.new_stack_path,
                r"Ex.: %USERPROFILE%\Documents",
            );

            ui.add_space(12.0);

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if fluent_button(
                    ui,
                    palette,
                    "Adicionar Stack",
                    FluentButtonKind::Accent,
                    Some(136.0),
                )
                .clicked()
                {
                    self.add_draft_stack();
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::unbounded;

    #[test]
    fn settings_panel_renders_every_tab_headlessly_and_emits_events() {
        let (tx, rx) = unbounded();
        let mut panel = SettingsPanel::new(DockConfig::default(), true, tx);
        let ctx = egui::Context::default();

        // Render all 5 tabs in both dark and light mode via real egui layout passes
        for dark in [true, false] {
            panel.system_is_dark = dark;
            panel.draft.theme = if dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            };
            for tab in SettingsTab::ALL {
                panel.active_tab = tab;
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(900.0, 640.0),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        panel.draw_ui(ctx);
                    },
                );
                assert!(!output.shapes.is_empty());
            }
        }

        // Stack management validation & addition
        assert!(!panel.add_draft_stack());
        assert!(panel.status_banner.is_some());

        panel.new_stack_name = "Documentos".into();
        panel.new_stack_path = r"%USERPROFILE%\Documents".into();
        assert!(panel.add_draft_stack());
        assert_eq!(panel.draft.stacks.len(), 2);
        assert!(matches!(rx.try_recv(), Ok(SettingsEvent::ConfigChanged(_))));

        assert!(panel.remove_draft_stack(1));
        assert!(!panel.remove_draft_stack(99));
        assert_eq!(panel.draft.stacks.len(), 1);

        // Reset defaults emits ResetDefaults + ConfigChanged
        panel.draft.icon_size = 88.0;
        panel.reset_to_defaults();
        assert_eq!(panel.draft.icon_size, DockConfig::default().icon_size);
        let events: Vec<SettingsEvent> = rx.try_iter().collect();
        assert!(events.iter().any(|e| matches!(e, SettingsEvent::ResetDefaults)));

        // External changes (Dock context menu) update the draft without echoing an event
        let mut external = DockConfig::default();
        external.auto_hide = true;
        external.show_task_view_button = false;
        panel.sync_external(external.clone(), false);
        assert!(panel.draft.auto_hide && !panel.draft.show_task_view_button);
        assert!(rx.try_recv().is_err());
        assert!(!panel.close_requested);
    }

    #[test]
    fn settings_panel_handles_narrow_viewport_and_empty_stacks() {
        let (tx, _rx) = unbounded();
        let mut cfg = DockConfig::default();
        cfg.stacks.clear();
        let mut panel = SettingsPanel::new(cfg, false, tx);
        panel.status_banner = Some("Aviso de teste".into());
        let ctx = egui::Context::default();

        for tab in SettingsTab::ALL {
            panel.active_tab = tab;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(700.0, 500.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    panel.draw_ui(ctx);
                },
            );
            assert!(!output.shapes.is_empty());
        }

        // Verify that fonts install cleanly and subsequent frames activate the Win11 semibold family
        let mut second_pass_ok = false;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(880.0, 620.0),
                )),
                ..Default::default()
            },
            |ctx| {
                let palette = SettingsPanel::apply_theme(ctx, true);
                second_pass_ok = palette.semibold_family == crate::theme::semibold_family();
                panel.draw_ui(ctx);
            },
        );
        assert!(second_pass_ok);
    }
}
