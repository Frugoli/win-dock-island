use chrono::{DateTime, Datelike, Duration as ChronoDuration, Local, NaiveDate};
use dock_core::Rect;
use dock_render::{
    BatteryIndicator, StatusBarContent, StatusBarScene, StatusItemKind, StatusPopoverAction,
    StatusPopoverAudioDevice, StatusPopoverCalendar, StatusPopoverCalendarCell, StatusPopoverHit,
    StatusPopoverKind, StatusPopoverLayout, StatusPopoverModel, StatusPopoverPowerPlan,
    StatusPopoverWifiNetwork, StatusSymbol, TextureAtlas,
};
use dock_win32::{
    AudioOutputDevice, NetworkDetails, NetworkStatus, OsBridge, PowerDetails, PowerStatus,
    StatusFlyout, StatusFlyoutAnchor, VolumeStatus,
};

const WEEKDAYS_PT: [&str; 7] = ["Dom", "Seg", "Ter", "Qua", "Qui", "Sex", "Sáb"];
const WEEKDAYS_FULL_PT: [&str; 7] = [
    "Domingo",
    "Segunda-feira",
    "Terça-feira",
    "Quarta-feira",
    "Quinta-feira",
    "Sexta-feira",
    "Sábado",
];
const MONTHS_PT: [&str; 12] = [
    "jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez",
];
const MONTHS_FULL_PT: [&str; 12] = [
    "Janeiro",
    "Fevereiro",
    "Março",
    "Abril",
    "Maio",
    "Junho",
    "Julho",
    "Agosto",
    "Setembro",
    "Outubro",
    "Novembro",
    "Dezembro",
];

const POPOVER_OPEN_SPEED: f32 = 8.5;

/// Side effect requested by a status popover action that must be handled by `DockController`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusPopoverEffect {
    None,
    OpenDockSettings,
    FocusMoved,
}

#[derive(Debug, Clone)]
struct ActivePopover {
    kind: StatusPopoverKind,
    anchor_rect: Rect,
    appear: f32,
    hovered: Option<StatusPopoverAction>,
    dragging_volume: bool,
    calendar_year: i32,
    calendar_month: u32,
    /// Counts down after opening Network so results of the async `WlanScan` are picked up.
    wifi_rescan_timer: Option<f32>,
}

/// Controls the top-right status icons (Tray, Network, Volume, Battery, Control Center, Clock)
/// and their native macOS-style popovers backed by real Windows 11 APIs.
#[derive(Debug, Clone, Default)]
pub struct StatusBarController {
    pub power: PowerStatus,
    pub network: NetworkStatus,
    pub volume: Option<VolumeStatus>,
    audio_outputs: Vec<AudioOutputDevice>,
    network_details: NetworkDetails,
    power_details: PowerDetails,
    popover: Option<ActivePopover>,
}

impl StatusBarController {
    pub fn new() -> Self {
        Self::default()
    }

    /// Cheap: the Windows bridge answers network/volume from a background snapshot.
    pub fn refresh_os(&mut self, os: &dyn OsBridge) {
        self.power = os.query_power_status();
        self.network = os.query_network_status();
        if !self.is_dragging_volume() {
            self.volume = os.query_volume_status();
        }
    }

    pub fn is_popover_open(&self) -> bool {
        self.popover.is_some()
    }

    pub fn active_popover_kind(&self) -> Option<StatusPopoverKind> {
        self.popover.as_ref().map(|p| p.kind)
    }

    pub fn is_dragging_volume(&self) -> bool {
        self.popover.as_ref().is_some_and(|p| p.dragging_volume)
    }

    pub fn close_popover(&mut self) {
        self.popover = None;
    }

    pub fn cancel_drag(&mut self) {
        if let Some(p) = self.popover.as_mut() {
            p.dragging_volume = false;
        }
    }

    /// Advances popover appear animation and any pending Wi-Fi scan refresh.
    /// Returns `true` while animating.
    pub fn tick(&mut self, dt: f32, os: &dyn OsBridge) -> bool {
        let Some(pop) = self.popover.as_mut() else {
            return false;
        };
        let mut animating = false;
        if pop.appear < 1.0 {
            pop.appear = (pop.appear + dt.max(0.0) * POPOVER_OPEN_SPEED).min(1.0);
            animating = true;
        }
        let mut should_refresh_wifi = false;
        if let Some(rem) = pop.wifi_rescan_timer.as_mut() {
            *rem -= dt.max(0.0);
            if *rem <= 0.0 {
                pop.wifi_rescan_timer = None;
                should_refresh_wifi = true;
            }
        }
        if should_refresh_wifi {
            self.network = os.query_network_status();
            self.network_details = os.query_network_details(false);
        }
        animating
    }

    /// macOS menu bar clock in pt-BR: "Dom 20 dez 15:45" (or "3:45 PM").
    pub fn format_clock(now: DateTime<Local>, clock_24h: bool) -> String {
        let weekday = WEEKDAYS_PT[now.weekday().num_days_from_sunday() as usize];
        let month = MONTHS_PT[now.month0() as usize];
        let time = if clock_24h {
            now.format("%H:%M").to_string()
        } else {
            now.format("%-I:%M %p").to_string()
        };
        format!("{weekday} {} {month} {time}", now.day())
    }

    pub fn battery_indicator(power: PowerStatus) -> Option<BatteryIndicator> {
        if !power.has_battery {
            return None;
        }
        Some(BatteryIndicator {
            percent: power.percent?.min(100),
            charging: power.charging,
        })
    }

    pub fn network_symbol(network: NetworkStatus) -> StatusSymbol {
        match network {
            NetworkStatus::Disconnected => StatusSymbol::WifiOff,
            NetworkStatus::Ethernet => StatusSymbol::Ethernet,
            wifi @ NetworkStatus::Wifi { .. } => StatusSymbol::Wifi {
                bars: wifi.wifi_bars().unwrap_or(3),
            },
        }
    }

    pub fn volume_symbol(volume: VolumeStatus) -> StatusSymbol {
        if volume.muted {
            StatusSymbol::SpeakerMuted
        } else {
            StatusSymbol::Speaker { waves: volume.waves() }
        }
    }

    pub fn content(&self, now: DateTime<Local>, clock_24h: bool) -> StatusBarContent {
        StatusBarContent {
            network: Some(Self::network_symbol(self.network)),
            volume: self.volume.map(Self::volume_symbol),
            battery: Self::battery_indicator(self.power),
            clock_text: Self::format_clock(now, clock_24h),
        }
    }

    pub fn active_status_item(&self) -> Option<StatusItemKind> {
        self.popover.as_ref().map(|p| match p.kind {
            StatusPopoverKind::Network => StatusItemKind::Network,
            StatusPopoverKind::Sound => StatusItemKind::Volume,
            StatusPopoverKind::Battery => StatusItemKind::Battery,
            StatusPopoverKind::ControlCenter => StatusItemKind::ControlCenter,
            StatusPopoverKind::Calendar => StatusItemKind::Clock,
        })
    }

    /// `gap` is the Dock's `window_gap` (top bar geometry); `cursor` highlights the hovered icon.
    pub fn build_scene(
        &self,
        screen_width: f32,
        gap: f32,
        now: DateTime<Local>,
        clock_24h: bool,
        atlas: &TextureAtlas,
        cursor: Option<(f32, f32)>,
    ) -> StatusBarScene {
        let mut scene = StatusBarScene::build(
            screen_width,
            gap,
            self.content(now, clock_24h),
            atlas,
            cursor,
        );
        scene.active = self.active_status_item();
        scene
    }

    /// Builds the render model for the currently open popover (if any).
    pub fn build_popover_model(
        &self,
        scene: &StatusBarScene,
        gap: f32,
        now: DateTime<Local>,
        clock_24h: bool,
    ) -> Option<StatusPopoverModel> {
        let pop = self.popover.as_ref()?;
        let item_kind = self.active_status_item()?;
        let anchor_rect = scene
            .item(item_kind)
            .map(|i| i.rect)
            .unwrap_or(pop.anchor_rect);

        let network_connected = self.network != NetworkStatus::Disconnected;
        let network_is_wifi = matches!(self.network, NetworkStatus::Wifi { .. });
        let network_subtitle = match self.network {
            NetworkStatus::Wifi { signal_percent } => format!("Wi-Fi · {signal_percent}%"),
            NetworkStatus::Ethernet => "Cabo Ethernet conectado".to_string(),
            NetworkStatus::Disconnected => "Sem conexão com a internet".to_string(),
        };

        let battery_subtitle = format_battery_subtitle(&self.power_details, self.power);

        let calendar = (pop.kind == StatusPopoverKind::Calendar)
            .then(|| build_calendar(now, clock_24h, pop.calendar_year, pop.calendar_month));

        Some(StatusPopoverModel {
            kind: pop.kind,
            anchor_rect,
            gap,
            appear: pop.appear,
            hovered: pop.hovered.clone(),
            network_symbol: Self::network_symbol(self.network),
            network_connected,
            network_is_wifi,
            has_wifi_adapter: self.network_details.has_wifi_adapter,
            active_network_name: self.network_details.active_name.clone(),
            network_subtitle,
            wifi_networks: self
                .network_details
                .wifi_networks
                .iter()
                .map(|n| StatusPopoverWifiNetwork {
                    ssid: n.ssid.clone(),
                    signal_percent: n.signal_percent,
                    secured: n.secured,
                    connected: n.connected,
                    has_profile: n.has_profile,
                })
                .collect(),
            volume_percent: self.volume.map(|v| v.percent),
            volume_muted: self.volume.is_some_and(|v| v.muted),
            audio_outputs: self
                .audio_outputs
                .iter()
                .map(|d| StatusPopoverAudioDevice {
                    id: d.id.clone(),
                    name: d.name.clone(),
                    is_default: d.is_default,
                })
                .collect(),
            battery_percent: self.power.percent,
            battery_charging: self.power.charging,
            battery_subtitle,
            power_plans: self
                .power_details
                .plans
                .iter()
                .map(|p| StatusPopoverPowerPlan {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    active: p.active,
                })
                .collect(),
            calendar,
        })
    }

    /// Which native popover a top-bar icon opens (`None` for TrayOverflow, which uses Explorer).
    pub fn popover_for(kind: StatusItemKind) -> Option<StatusPopoverKind> {
        match kind {
            StatusItemKind::TrayOverflow => None,
            StatusItemKind::Network => Some(StatusPopoverKind::Network),
            StatusItemKind::Volume => Some(StatusPopoverKind::Sound),
            StatusItemKind::Battery => Some(StatusPopoverKind::Battery),
            StatusItemKind::ControlCenter => Some(StatusPopoverKind::ControlCenter),
            StatusItemKind::Clock => Some(StatusPopoverKind::Calendar),
        }
    }

    /// Where Windows flyouts (`TrayOverflow`, `Notifications`) anchor, in physical pixels.
    pub fn flyout_anchor(scene: &StatusBarScene, scale: f32) -> Option<StatusFlyoutAnchor> {
        let bounds = scene.bounds()?;
        let tray = scene
            .item(StatusItemKind::TrayOverflow)
            .map(|i| i.rect)
            .unwrap_or(bounds);
        let px = |v: f32| (v * scale).round() as i32;
        Some(StatusFlyoutAnchor {
            icons_right: px(bounds.right()),
            icons_bottom: px(bounds.bottom()),
            tray_center_x: px(tray.center_x()),
            scale,
        })
    }

    /// Handles a left click on the top-right status icons. Returns `true` if an icon consumed it.
    pub fn handle_click(
        &mut self,
        scene: &StatusBarScene,
        px: f32,
        py: f32,
        os: &dyn OsBridge,
    ) -> bool {
        let Some(kind) = scene.hit_test(px, py) else {
            return false;
        };
        let Some(popover_kind) = Self::popover_for(kind) else {
            // TrayOverflow ("^"): third-party hidden icons live in Explorer's tray flyout.
            self.popover = None;
            if let Err(err) = os.open_status_flyout(StatusFlyout::TrayOverflow) {
                tracing::warn!("could not open the tray overflow flyout: {err}");
            }
            return true;
        };

        if self.popover.as_ref().is_some_and(|p| p.kind == popover_kind) {
            self.popover = None;
            return true;
        }
        let anchor_rect = scene
            .item(kind)
            .map(|i| i.rect)
            .unwrap_or_else(|| Rect::new(px, py, 0.0, 0.0));
        self.open_popover(popover_kind, anchor_rect, os);
        true
    }

    fn open_popover(&mut self, kind: StatusPopoverKind, anchor_rect: Rect, os: &dyn OsBridge) {
        self.refresh_os(os);
        let now = Local::now();
        let wifi_rescan_timer = match kind {
            StatusPopoverKind::Sound => {
                self.audio_outputs = os.list_audio_outputs();
                None
            }
            StatusPopoverKind::Network => {
                self.network_details = os.query_network_details(true);
                self.network_details.has_wifi_adapter.then_some(2.2)
            }
            StatusPopoverKind::Battery => {
                self.power_details = os.query_power_details();
                None
            }
            StatusPopoverKind::ControlCenter => {
                self.network_details = os.query_network_details(false);
                None
            }
            StatusPopoverKind::Calendar => None,
        };
        self.popover = Some(ActivePopover {
            kind,
            anchor_rect,
            appear: 0.0,
            hovered: None,
            dragging_volume: false,
            calendar_year: now.year(),
            calendar_month: now.month(),
            wifi_rescan_timer,
        });
    }

    /// Updates hover state or active volume slider drag when the cursor moves.
    pub fn on_mouse_move(
        &mut self,
        px: f32,
        py: f32,
        layout: Option<&StatusPopoverLayout>,
        os: &dyn OsBridge,
    ) {
        let Some(layout) = layout else {
            return;
        };
        if self.is_dragging_volume() {
            if let Some(pct) = layout.volume_percent_at(px) {
                self.apply_volume_percent(pct, os);
            }
            return;
        }
        if let Some(pop) = self.popover.as_mut() {
            pop.hovered = match layout.hit_test(px, py) {
                StatusPopoverHit::Button(action) => Some(action),
                _ => None,
            };
        }
    }

    /// Handles a left mouse button press while a popover is open.
    pub fn on_popover_mouse_down(
        &mut self,
        px: f32,
        py: f32,
        layout: &StatusPopoverLayout,
        scene: Option<&StatusBarScene>,
        os: &dyn OsBridge,
    ) -> StatusPopoverEffect {
        match layout.hit_test(px, py) {
            StatusPopoverHit::VolumeSlider(_) => {
                if let Some(pop) = self.popover.as_mut() {
                    pop.dragging_volume = true;
                }
                if let Some(pct) = layout.volume_percent_at(px) {
                    self.apply_volume_percent(pct, os);
                }
                StatusPopoverEffect::None
            }
            StatusPopoverHit::Button(action) => self.execute_action(action, scene, os),
            StatusPopoverHit::Inside => StatusPopoverEffect::None,
            StatusPopoverHit::Outside => {
                self.popover = None;
                StatusPopoverEffect::None
            }
        }
    }

    pub fn on_mouse_up(&mut self) {
        if let Some(pop) = self.popover.as_mut() {
            pop.dragging_volume = false;
        }
    }

    fn apply_volume_percent(&mut self, percent: u8, os: &dyn OsBridge) {
        let pct = percent.min(100);
        let unchanged = self
            .volume
            .is_some_and(|v| v.percent == pct && (pct == 0 || !v.muted));
        if unchanged {
            return;
        }
        if let Err(err) = os.set_volume_percent(pct) {
            tracing::warn!("failed to set volume to {pct}%: {err}");
        }
        let muted = if pct > 0 {
            false
        } else {
            self.volume.is_some_and(|v| v.muted)
        };
        self.volume = Some(VolumeStatus { percent: pct, muted });
    }

    fn execute_action(
        &mut self,
        action: StatusPopoverAction,
        scene: Option<&StatusBarScene>,
        os: &dyn OsBridge,
    ) -> StatusPopoverEffect {
        match action {
            StatusPopoverAction::ToggleMute => {
                let next_muted = !self.volume.is_some_and(|v| v.muted);
                if let Err(err) = os.set_volume_muted(next_muted) {
                    tracing::warn!("failed to toggle mute: {err}");
                }
                let pct = self.volume.map(|v| v.percent).unwrap_or(50);
                self.volume = Some(VolumeStatus {
                    percent: pct,
                    muted: next_muted,
                });
                StatusPopoverEffect::None
            }
            StatusPopoverAction::SelectAudioOutput(id) => {
                if let Err(err) = os.set_default_audio_output(&id) {
                    tracing::warn!("failed to switch audio output: {err}");
                }
                self.audio_outputs = os.list_audio_outputs();
                self.volume = os.query_volume_status();
                StatusPopoverEffect::None
            }
            StatusPopoverAction::ConnectWifi(ssid) => {
                if let Err(err) = os.connect_wifi(&ssid) {
                    tracing::warn!("failed to connect Wi-Fi '{ssid}': {err}");
                }
                self.network = os.query_network_status();
                self.network_details = os.query_network_details(false);
                if let Some(pop) = self.popover.as_mut() {
                    pop.wifi_rescan_timer = Some(2.0);
                }
                StatusPopoverEffect::None
            }
            StatusPopoverAction::DisconnectWifi => {
                if let Err(err) = os.disconnect_wifi() {
                    tracing::warn!("failed to disconnect Wi-Fi: {err}");
                }
                self.network = os.query_network_status();
                self.network_details = os.query_network_details(false);
                StatusPopoverEffect::None
            }
            StatusPopoverAction::RefreshWifi => {
                self.network = os.query_network_status();
                self.network_details = os.query_network_details(true);
                if let Some(pop) = self.popover.as_mut() {
                    pop.wifi_rescan_timer = Some(2.0);
                }
                StatusPopoverEffect::None
            }
            StatusPopoverAction::SelectPowerPlan(plan_id) => {
                if let Err(err) = os.set_power_plan(&plan_id) {
                    tracing::warn!("failed to switch power plan: {err}");
                }
                self.power_details = os.query_power_details();
                StatusPopoverEffect::None
            }
            StatusPopoverAction::SwitchPopover(next_kind) => {
                let item_kind = match next_kind {
                    StatusPopoverKind::Network => StatusItemKind::Network,
                    StatusPopoverKind::Sound => StatusItemKind::Volume,
                    StatusPopoverKind::Battery => StatusItemKind::Battery,
                    StatusPopoverKind::ControlCenter => StatusItemKind::ControlCenter,
                    StatusPopoverKind::Calendar => StatusItemKind::Clock,
                };
                let anchor = scene
                    .and_then(|s| s.item(item_kind))
                    .map(|i| i.rect)
                    .or_else(|| self.popover.as_ref().map(|p| p.anchor_rect))
                    .unwrap_or_default();
                self.open_popover(next_kind, anchor, os);
                StatusPopoverEffect::None
            }
            StatusPopoverAction::OpenUri(uri) => {
                self.popover = None;
                if let Err(err) = os.open_uri(&uri) {
                    tracing::warn!("failed to open '{uri}': {err}");
                }
                StatusPopoverEffect::FocusMoved
            }
            StatusPopoverAction::TriggerProjectMenu => {
                self.popover = None;
                if let Err(err) = os.trigger_project_menu() {
                    tracing::warn!("failed to open project menu: {err}");
                }
                StatusPopoverEffect::FocusMoved
            }
            StatusPopoverAction::OpenNotifications => {
                self.popover = None;
                if let Err(err) = os.open_status_flyout(StatusFlyout::Notifications) {
                    tracing::warn!("failed to open notifications: {err}");
                }
                StatusPopoverEffect::FocusMoved
            }
            StatusPopoverAction::OpenDockSettings => {
                self.popover = None;
                StatusPopoverEffect::OpenDockSettings
            }
            StatusPopoverAction::CalendarPrevMonth => {
                if let Some(pop) = self.popover.as_mut() {
                    if pop.calendar_month <= 1 {
                        pop.calendar_month = 12;
                        pop.calendar_year -= 1;
                    } else {
                        pop.calendar_month -= 1;
                    }
                }
                StatusPopoverEffect::None
            }
            StatusPopoverAction::CalendarNextMonth => {
                if let Some(pop) = self.popover.as_mut() {
                    if pop.calendar_month >= 12 {
                        pop.calendar_month = 1;
                        pop.calendar_year += 1;
                    } else {
                        pop.calendar_month += 1;
                    }
                }
                StatusPopoverEffect::None
            }
            StatusPopoverAction::CalendarToday => {
                let now = Local::now();
                if let Some(pop) = self.popover.as_mut() {
                    pop.calendar_year = now.year();
                    pop.calendar_month = now.month();
                }
                StatusPopoverEffect::None
            }
        }
    }
}

fn format_battery_subtitle(details: &PowerDetails, status: PowerStatus) -> String {
    if status.charging {
        if status.percent == Some(100) {
            "Totalmente carregada".to_string()
        } else {
            "Carregando · Conectado à energia".to_string()
        }
    } else if let Some(secs) = details.remaining_secs {
        let mins = secs / 60;
        let h = mins / 60;
        let m = mins % 60;
        if h > 0 {
            format!("Na bateria · {h} h {m:02} min restantes")
        } else {
            format!("Na bateria · {m} min restantes")
        }
    } else {
        "Na bateria".to_string()
    }
}

pub fn build_calendar(
    now: DateTime<Local>,
    clock_24h: bool,
    year: i32,
    month: u32,
) -> StatusPopoverCalendar {
    let time_text = if clock_24h {
        now.format("%H:%M").to_string()
    } else {
        now.format("%-I:%M %p").to_string()
    };
    let weekday = WEEKDAYS_FULL_PT[now.weekday().num_days_from_sunday() as usize];
    let month_name_now = MONTHS_FULL_PT[now.month0() as usize].to_lowercase();
    let full_date_text = format!("{weekday}, {} de {month_name_now}", now.day());

    let month_clamped = month.clamp(1, 12);
    let month_title = format!("{} {year}", MONTHS_FULL_PT[(month_clamped - 1) as usize]);
    let is_current_month = year == now.year() && month_clamped == now.month();

    let first = NaiveDate::from_ymd_opt(year, month_clamped, 1)
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
    let lead = first.weekday().num_days_from_sunday() as i64;
    let grid_start = first - ChronoDuration::days(lead);
    let today = now.date_naive();

    let cells = (0..42)
        .map(|i| {
            let d = grid_start + ChronoDuration::days(i);
            StatusPopoverCalendarCell {
                day: d.day(),
                in_month: d.month() == month_clamped && d.year() == year,
                is_today: d == today,
            }
        })
        .collect();

    StatusPopoverCalendar {
        time_text,
        full_date_text,
        month_title,
        is_current_month,
        cells,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use dock_win32::MockOsBridge;

    #[test]
    fn formats_the_macos_clock_in_portuguese() {
        let dt = Local.with_ymd_and_hms(2026, 12, 20, 15, 45, 0).unwrap();
        assert_eq!(StatusBarController::format_clock(dt, true), "Dom 20 dez 15:45");
        assert_eq!(StatusBarController::format_clock(dt, false), "Dom 20 dez 3:45 PM");
        let sat = Local.with_ymd_and_hms(2027, 1, 2, 9, 5, 0).unwrap();
        assert_eq!(StatusBarController::format_clock(sat, true), "Sáb 2 jan 09:05");
    }

    #[test]
    fn maps_os_state_to_status_symbols() {
        assert_eq!(StatusBarController::battery_indicator(PowerStatus::default()), None);
        assert_eq!(
            StatusBarController::battery_indicator(PowerStatus {
                has_battery: true,
                percent: Some(92),
                charging: true,
            }),
            Some(BatteryIndicator {
                percent: 92,
                charging: true,
            })
        );
        assert_eq!(
            StatusBarController::network_symbol(NetworkStatus::Wifi { signal_percent: 40 }),
            StatusSymbol::Wifi { bars: 2 }
        );
        assert_eq!(
            StatusBarController::network_symbol(NetworkStatus::Ethernet),
            StatusSymbol::Ethernet
        );
        assert_eq!(
            StatusBarController::network_symbol(NetworkStatus::Disconnected),
            StatusSymbol::WifiOff
        );
        assert_eq!(
            StatusBarController::volume_symbol(VolumeStatus {
                percent: 80,
                muted: true,
            }),
            StatusSymbol::SpeakerMuted
        );
        assert_eq!(
            StatusBarController::volume_symbol(VolumeStatus {
                percent: 10,
                muted: false,
            }),
            StatusSymbol::Speaker { waves: 1 }
        );
    }

    #[test]
    fn network_and_sound_open_distinct_native_popovers_without_win11_quick_settings() {
        let os = MockOsBridge::new();
        let mut ctrl = StatusBarController::new();
        ctrl.refresh_os(&os);
        let atlas = TextureAtlas::new(512, 512);
        let scene = ctrl.build_scene(1920.0, 8.0, Local::now(), true, &atlas, None);
        assert_eq!(scene.items.len(), 6);

        // Network opens Network popover
        let net = scene.item(StatusItemKind::Network).unwrap().rect;
        assert!(ctrl.handle_click(&scene, net.center_x(), net.center_y(), &os));
        assert_eq!(ctrl.active_popover_kind(), Some(StatusPopoverKind::Network));

        // Volume switches directly to Sound popover (distinct from Network!)
        let vol = scene.item(StatusItemKind::Volume).unwrap().rect;
        assert!(ctrl.handle_click(&scene, vol.center_x(), vol.center_y(), &os));
        assert_eq!(ctrl.active_popover_kind(), Some(StatusPopoverKind::Sound));

        // Battery opens Battery popover
        let bat = scene.item(StatusItemKind::Battery).unwrap().rect;
        assert!(ctrl.handle_click(&scene, bat.center_x(), bat.center_y(), &os));
        assert_eq!(ctrl.active_popover_kind(), Some(StatusPopoverKind::Battery));

        // Control Center opens ControlCenter popover
        let cc = scene.item(StatusItemKind::ControlCenter).unwrap().rect;
        assert!(ctrl.handle_click(&scene, cc.center_x(), cc.center_y(), &os));
        assert_eq!(ctrl.active_popover_kind(), Some(StatusPopoverKind::ControlCenter));

        // Clock opens Calendar popover
        let clk = scene.item(StatusItemKind::Clock).unwrap().rect;
        assert!(ctrl.handle_click(&scene, clk.center_x(), clk.center_y(), &os));
        assert_eq!(ctrl.active_popover_kind(), Some(StatusPopoverKind::Calendar));

        // Clicking Clock again toggles it closed
        assert!(ctrl.handle_click(&scene, clk.center_x(), clk.center_y(), &os));
        assert_eq!(ctrl.active_popover_kind(), None);

        // Never opened Windows Quick Settings (zero bottom-screen flicker!)
        assert!(os.state.lock().opened_flyouts.is_empty());

        // TrayOverflow ("^") still opens Explorer's hidden icons flyout
        let tray = scene.item(StatusItemKind::TrayOverflow).unwrap().rect;
        assert!(ctrl.handle_click(&scene, tray.center_x(), tray.center_y(), &os));
        assert_eq!(os.state.lock().opened_flyouts, vec![StatusFlyout::TrayOverflow]);
    }

    #[test]
    fn flyouts_are_anchored_under_the_icons_in_physical_pixels() {
        let ctrl = StatusBarController {
            network: NetworkStatus::Ethernet,
            ..StatusBarController::new()
        };
        let atlas = TextureAtlas::new(512, 512);
        let scene = ctrl.build_scene(1720.0, 8.0, Local::now(), true, &atlas, None);
        let bounds = scene.bounds().unwrap();
        let tray = scene.item(StatusItemKind::TrayOverflow).unwrap().rect;

        let anchor = StatusBarController::flyout_anchor(&scene, 2.0).unwrap();
        assert_eq!(anchor.icons_right, (bounds.right() * 2.0).round() as i32);
        assert_eq!(anchor.icons_right, 2 * (1720 - 8));
        assert_eq!(anchor.icons_bottom, (bounds.bottom() * 2.0).round() as i32);
        assert_eq!(anchor.tray_center_x, (tray.center_x() * 2.0).round() as i32);
        assert_eq!(anchor.scale, 2.0);

        let empty = StatusBarScene {
            items: Vec::new(),
            battery: None,
            hovered: None,
            active: None,
        };
        assert_eq!(StatusBarController::flyout_anchor(&empty, 1.0), None);
    }

    #[test]
    fn no_battery_and_no_audio_device_hide_their_icons() {
        let os = MockOsBridge::new();
        {
            let mut st = os.state.lock();
            st.power = PowerStatus::default();
            st.volume = None;
            st.network = NetworkStatus::Ethernet;
        }
        let mut ctrl = StatusBarController::new();
        ctrl.refresh_os(&os);
        let atlas = TextureAtlas::new(512, 512);
        let scene = ctrl.build_scene(1920.0, 8.0, Local::now(), true, &atlas, None);
        let kinds: Vec<StatusItemKind> = scene.items.iter().map(|i| i.kind).collect();
        assert_eq!(
            kinds,
            vec![
                StatusItemKind::TrayOverflow,
                StatusItemKind::Network,
                StatusItemKind::ControlCenter,
                StatusItemKind::Clock,
            ]
        );
        assert_eq!(scene.items[1].symbol, Some(StatusSymbol::Ethernet));
    }

    #[test]
    fn calendar_grid_builds_42_cells_and_marks_today() {
        let now = Local.with_ymd_and_hms(2026, 12, 21, 20, 6, 0).unwrap();
        let cal = build_calendar(now, true, 2026, 12);
        assert_eq!(cal.time_text, "20:06");
        assert_eq!(cal.month_title, "Dezembro 2026");
        assert!(cal.is_current_month);
        assert_eq!(cal.cells.len(), 42);
        assert_eq!(cal.cells.iter().filter(|c| c.is_today).count(), 1);
        assert_eq!(cal.cells.iter().find(|c| c.is_today).unwrap().day, 21);

        let next = build_calendar(now, true, 2027, 1);
        assert_eq!(next.month_title, "Janeiro 2027");
        assert!(!next.is_current_month);
        assert_eq!(next.cells.iter().filter(|c| c.is_today).count(), 0);
    }
}
