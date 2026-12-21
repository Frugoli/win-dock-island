use crossbeam_channel::Sender;
use dock_core::{
    DockConfig, DockPosition, MultiWindowClick, StackDisplayStyle,
    StackFolderConfig, StackSortBy, ThemeMode, VisualPreset,
};
use egui::{Color32, CornerRadius, RichText, Stroke, Ui, Visuals};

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
}

#[derive(Debug, Clone, PartialEq)]
pub enum SettingsEvent {
    ConfigChanged(DockConfig),
    ResetDefaults,
    RestoreNativeTaskbarNow,
    CloseRequested,
}

/// Interactive macOS-style "Ajustes do Dock" panel backed by `egui`.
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

    pub fn apply_macos_theme(ctx: &egui::Context, dark: bool) {
        let mut visuals = if dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };
        visuals.selection.bg_fill = if dark {
            Color32::from_rgb(10, 132, 255)
        } else {
            Color32::from_rgb(0, 122, 255)
        };
        visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
        visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
        visuals.widgets.active.corner_radius = CornerRadius::same(8);
        visuals.window_corner_radius = CornerRadius::same(12);
        if dark {
            visuals.panel_fill = Color32::from_rgb(30, 31, 36);
            visuals.extreme_bg_color = Color32::from_rgb(22, 23, 27);
            visuals.widgets.noninteractive.bg_stroke =
                Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 24));
        } else {
            visuals.panel_fill = Color32::from_rgb(245, 246, 249);
            visuals.extreme_bg_color = Color32::from_rgb(255, 255, 255);
        }
        ctx.set_visuals(visuals);
    }

    pub fn emit_change(&mut self) {
        self.draft = self.draft.clone().sanitized();
        let _ = self.tx.send(SettingsEvent::ConfigChanged(self.draft.clone()));
    }

    pub fn reset_to_defaults(&mut self) {
        self.draft = DockConfig::default();
        self.status_banner = Some("Configurações padrão do macOS restauradas.".to_string());
        let _ = self.tx.send(SettingsEvent::ResetDefaults);
        let _ = self.tx.send(SettingsEvent::ConfigChanged(self.draft.clone()));
    }

    pub fn add_draft_stack(&mut self) -> bool {
        let name = self.new_stack_name.trim();
        let path = self.new_stack_path.trim();
        if name.is_empty() || path.is_empty() {
            self.status_banner = Some("Informe nome e caminho da pasta para adicionar o Stack.".into());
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

    /// Renders the complete macOS System Settings -> Desktop & Dock UI.
    pub fn draw_ui(&mut self, ctx: &egui::Context) {
        let dark = self.draft.is_dark(self.system_is_dark);
        Self::apply_macos_theme(ctx, dark);

        let before = self.draft.clone();

        egui::SidePanel::left("dock_settings_sidebar")
            .resizable(false)
            .exact_width(210.0)
            .show(ctx, |ui| {
                ui.add_space(12.0);
                ui.label(RichText::new("Ajustes do Dock").size(17.0).strong());
                ui.label(RichText::new("Win Dock Island • macOS Style").weak().size(11.5));
                ui.add_space(12.0);
                ui.separator();
                ui.add_space(8.0);

                for tab in SettingsTab::ALL {
                    let selected = self.active_tab == tab;
                    if ui.selectable_label(selected, tab.label()).clicked() {
                        self.active_tab = tab;
                    }
                    ui.add_space(4.0);
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(10.0);
                    if ui.button("Restaurar Padrões").clicked() {
                        self.reset_to_defaults();
                    }
                    ui.add_space(4.0);
                    if ui.button("Fechar").clicked() {
                        self.request_close();
                    }
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(10.0);
            ui.heading(self.active_tab.label());
            ui.add_space(6.0);
            if let Some(ref banner) = self.status_banner {
                ui.label(RichText::new(banner).color(Color32::from_rgb(76, 175, 255)));
                ui.add_space(6.0);
            }
            ui.separator();
            ui.add_space(10.0);

            egui::ScrollArea::vertical().show(ui, |ui| match self.active_tab {
                SettingsTab::SizeAndMagnification => self.draw_size_and_magnification(ui),
                SettingsTab::AppearanceAndGlass => self.draw_appearance_and_glass(ui),
                SettingsTab::BehaviorAndAnimations => self.draw_behavior_and_animations(ui),
                SettingsTab::WindowsIntegration => self.draw_windows_integration(ui),
                SettingsTab::StacksAndTrash => self.draw_stacks_and_trash(ui),
            });
        });

        if self.draft != before {
            self.emit_change();
        }
    }

    fn draw_size_and_magnification(&mut self, ui: &mut Ui) {
        ui.label("Tamanho dos ícones");
        ui.add(egui::Slider::new(&mut self.draft.icon_size, 32.0..=96.0).suffix(" px"));
        ui.add_space(10.0);

        ui.checkbox(
            &mut self.draft.magnification_enabled,
            "Ativar ampliação (efeito lupa do macOS)",
        );
        ui.add_enabled_ui(self.draft.magnification_enabled, |ui| {
            ui.label("Escala máxima da lupa");
            ui.add(egui::Slider::new(&mut self.draft.magnification_scale, 1.0..=2.2).suffix("x"));
            ui.label("Raio de influência dos ícones vizinhos");
            ui.add(
                egui::Slider::new(&mut self.draft.magnification_radius_slots, 1.2..=5.0)
                    .suffix(" ícones"),
            );
        });
        ui.add_space(12.0);

        ui.label("Posição na tela");
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.draft.position, DockPosition::Bottom, "Inferior");
            ui.radio_value(&mut self.draft.position, DockPosition::Left, "Esquerda");
            ui.radio_value(&mut self.draft.position, DockPosition::Right, "Direita");
        });
    }

    fn draw_appearance_and_glass(&mut self, ui: &mut Ui) {
        ui.label("Tema de cores");
        ui.horizontal(|ui| {
            ui.radio_value(&mut self.draft.theme, ThemeMode::Auto, "Automático (Win11)");
            ui.radio_value(&mut self.draft.theme, ThemeMode::Light, "Claro");
            ui.radio_value(&mut self.draft.theme, ThemeMode::Dark, "Escuro");
        });
        ui.add_space(10.0);

        ui.label("Estilo de vidro (Preset)");
        ui.horizontal(|ui| {
            ui.radio_value(
                &mut self.draft.visual_preset,
                VisualPreset::SonomaGlass,
                "Sonoma / Sequoia Glass",
            );
            ui.radio_value(
                &mut self.draft.visual_preset,
                VisualPreset::LiquidGlass,
                "Liquid Glass",
            );
            ui.radio_value(
                &mut self.draft.visual_preset,
                VisualPreset::Win11Mica,
                "Win11 Mica",
            );
        });
        ui.add_space(10.0);

        ui.label("Opacidade do vidro");
        ui.add(egui::Slider::new(&mut self.draft.glass_opacity, 0.15..=0.95));
        ui.label("Arredondamento das bordas");
        ui.add(egui::Slider::new(&mut self.draft.corner_radius, 6.0..=36.0).suffix(" px"));
        ui.label("Margem da borda da tela");
        ui.add(egui::Slider::new(&mut self.draft.edge_margin, 0.0..=32.0).suffix(" px"));
    }

    fn draw_behavior_and_animations(&mut self, ui: &mut Ui) {
        ui.checkbox(
            &mut self.draft.auto_hide,
            "Ocultar e mostrar o Dock automaticamente",
        );
        ui.add_enabled_ui(self.draft.auto_hide, |ui| {
            ui.label("Atraso ao encostar na borda");
            ui.add(egui::Slider::new(&mut self.draft.auto_hide_delay_ms, 0..=1000).suffix(" ms"));
        });
        ui.add_space(10.0);

        ui.checkbox(
            &mut self.draft.animate_opening,
            "Animar abertura de aplicativos (Bounce)",
        );
        ui.checkbox(
            &mut self.draft.show_indicators,
            "Mostrar indicadores de aplicativos abertos",
        );
        ui.checkbox(
            &mut self.draft.show_recents,
            "Mostrar aplicativos recentes no Dock",
        );
        ui.checkbox(
            &mut self.draft.show_window_previews,
            "Mostrar miniaturas de janelas ao passar o mouse",
        );
        ui.checkbox(
            &mut self.draft.bounce_on_attention,
            "Saltar o ícone quando um aplicativo pedir atenção",
        );
        ui.add_space(12.0);

        ui.label(RichText::new("Ao clicar em um aplicativo com várias janelas").strong());
        ui.radio_value(
            &mut self.draft.multi_window_click,
            MultiWindowClick::LastActive,
            "Mostrar a última janela usada (clicar de novo alterna entre elas)",
        );
        ui.radio_value(
            &mut self.draft.multi_window_click,
            MultiWindowClick::ShowPreviews,
            "Mostrar as miniaturas das janelas (Windows 11)",
        );
        ui.radio_value(
            &mut self.draft.multi_window_click,
            MultiWindowClick::AllWindows,
            "Trazer todas as janelas para a frente (macOS)",
        );
        ui.add_space(10.0);

        ui.label("Itens recentes nas Listas de Atalhos (clique direito)");
        ui.add(egui::Slider::new(&mut self.draft.jump_list_max_items, 0..=20).suffix(" itens"));
    }

    fn draw_windows_integration(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Botões do Windows 11 no Dock").strong());
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.draft.show_start_button, "Iniciar");
            ui.checkbox(&mut self.draft.show_search_button, "Pesquisar");
            ui.checkbox(&mut self.draft.show_task_view_button, "Visão de Tarefas");
            ui.checkbox(&mut self.draft.show_widgets_button, "Widgets");
        });
        ui.label(
            RichText::new("Clique direito em Iniciar abre o menu de acesso rápido (Win + X).")
                .weak()
                .size(11.5),
        );
        ui.add_space(12.0);

        ui.checkbox(
            &mut self.draft.start_with_windows,
            "Iniciar automaticamente com o Windows 11",
        );
        ui.checkbox(
            &mut self.draft.hide_native_taskbar,
            "Ocultar barra de tarefas nativa do Windows 11 enquanto o Dock rodar",
        );
        ui.checkbox(
            &mut self.draft.reserve_work_area,
            "Reservar área de trabalho (evita que janelas maximizadas cubram o Dock)",
        );
        ui.label(
            "Espaço das janelas (estilo macOS): distância entre as janelas maximizadas e as \
             bordas da tela, o Dock e a barra do topo; também afasta a ilha e os ícones do topo",
        );
        ui.add(
            egui::Slider::new(&mut self.draft.window_gap, 0.0..=dock_core::MAX_WINDOW_GAP)
                .step_by(1.0)
                .suffix(" px"),
        );
        ui.checkbox(
            &mut self.draft.round_window_corners,
            "Cantos arredondados em todas as janelas (estilo macOS)",
        );
        ui.label(
            RichText::new(
                "O Windows nunca arredonda janelas maximizadas: maximizar faz a janela ocupar a \
                 área toda como uma janela normal, igual ao botão verde do Mac. Maximizar de novo \
                 volta ao tamanho anterior. Janelas encaixadas (Snap) lado a lado ficam \
                 separadas pelo espaço das janelas, com cantos redondos.",
            )
            .weak()
            .size(11.5),
        );
        ui.add_space(10.0);

        ui.checkbox(
            &mut self.draft.show_status_pill,
            "Mostrar ícones de status no canto superior direito (Bandeja, Rede, Volume, Bateria e Relógio)",
        );
        ui.checkbox(&mut self.draft.clock_24h, "Formato de relógio 24 horas");
        ui.add_space(12.0);

        if ui
            .button("Restaurar barra de tarefas nativa agora (emergência)")
            .clicked()
        {
            self.draft.hide_native_taskbar = false;
            self.status_banner = Some("Barra de tarefas nativa do Windows restaurada.".into());
            let _ = self.tx.send(SettingsEvent::RestoreNativeTaskbarNow);
        }
    }

    fn draw_stacks_and_trash(&mut self, ui: &mut Ui) {
        ui.checkbox(
            &mut self.draft.show_trash,
            "Exibir Lixeira funcional do Windows na extremidade do Dock",
        );
        ui.add_space(10.0);
        ui.label(RichText::new("Pastas configuradas (Stacks)").strong());
        ui.add_space(4.0);

        let mut remove_idx = None;
        for (idx, stack) in self.draft.stacks.iter_mut().enumerate() {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&stack.name).strong());
                    ui.label(RichText::new(&stack.path).weak());
                    if ui.button("Remover").clicked() {
                        remove_idx = Some(idx);
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("Exibição:");
                    ui.radio_value(&mut stack.display_style, StackDisplayStyle::Auto, "Auto");
                    ui.radio_value(&mut stack.display_style, StackDisplayStyle::Fan, "Leque");
                    ui.radio_value(&mut stack.display_style, StackDisplayStyle::Grid, "Grade");
                });
            });
            ui.add_space(4.0);
        }
        if let Some(idx) = remove_idx {
            self.remove_draft_stack(idx);
        }

        ui.add_space(8.0);
        ui.label(RichText::new("Adicionar nova pasta Stack").strong());
        ui.horizontal(|ui| {
            ui.label("Nome:");
            ui.text_edit_singleline(&mut self.new_stack_name);
        });
        ui.horizontal(|ui| {
            ui.label("Caminho:");
            ui.text_edit_singleline(&mut self.new_stack_path);
        });
        if ui.button("Adicionar Stack").clicked() {
            self.add_draft_stack();
        }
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
            panel.draft.theme = if dark { ThemeMode::Dark } else { ThemeMode::Light };
            for tab in SettingsTab::ALL {
                panel.active_tab = tab;
                let output = ctx.run(egui::RawInput::default(), |ctx| {
                    panel.draw_ui(ctx);
                });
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
}
