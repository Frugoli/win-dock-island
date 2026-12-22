use crate::status_services::{Lane, ServiceCommand, ServiceUpdate, StatusServices, WakeFn};
use chrono::{DateTime, Datelike, Duration as ChronoDuration, Local, NaiveDate};
use dock_core::Rect;
use dock_render::{
    BatteryIndicator, StatusBarContent, StatusBarScene, StatusItemKind, StatusPopoverAction,
    StatusPopoverAudioDevice, StatusPopoverCalendar, StatusPopoverCalendarCell, StatusPopoverHit,
    StatusPopoverKind, StatusPopoverLayout, StatusPopoverModel, StatusPopoverPowerPlan,
    StatusPopoverWifiNetwork, StatusPopoverWifiNotice, StatusSymbol, TextureAtlas,
};
use dock_win32::{
    AudioOutputDevice, NetworkDetails, NetworkStatus, OsBridge, PowerDetails, PowerStatus,
    StatusFlyout, StatusFlyoutAnchor, VolumeStatus, WifiListAccess,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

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
/// How often an open popover follows volume and network changes made elsewhere.
const LIVE_REFRESH_EVERY: Duration = Duration::from_millis(500);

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
    /// Last value sent by the current slider press (`None`: nothing sent yet).
    sent_volume: Option<u8>,
    calendar_year: i32,
    calendar_month: u32,
    /// When to pick up the results of an async `WlanScan`, connection or disconnection.
    network_requery_at: Option<Instant>,
    next_live_refresh: Instant,
}

impl ActivePopover {
    fn shows_network(&self) -> bool {
        matches!(self.kind, StatusPopoverKind::Network | StatusPopoverKind::ControlCenter)
    }

    fn is_live(&self) -> bool {
        self.shows_network() || self.kind == StatusPopoverKind::Sound
    }
}

/// Controls the top-right status icons (Tray, Network, Volume, Battery, Control Center, Clock)
/// and their native macOS-style popovers backed by real Windows 11 APIs. Everything that may
/// block goes through [`StatusServices`]; its results are applied by [`Self::tick`].
#[derive(Default)]
pub struct StatusBarController {
    pub power: PowerStatus,
    pub network: NetworkStatus,
    pub volume: Option<VolumeStatus>,
    /// `network` and `volume` hold real values (not yet in the first moments after a boot).
    pub indicators_ready: bool,
    services: StatusServices,
    /// `None` until they were listed once.
    audio_outputs: Option<Vec<AudioOutputDevice>>,
    network_details: NetworkDetails,
    power_details: PowerDetails,
    popover: Option<ActivePopover>,
    /// An audio command finished: read the volume again once the audio lane is idle.
    volume_outdated: bool,
    /// A service result changed something since the last tick.
    changed: bool,
}

impl StatusBarController {
    pub fn new() -> Self {
        Self::default()
    }

    /// Cheap: the Windows bridge answers network/volume from a background snapshot.
    pub fn refresh_os(&mut self, os: &dyn OsBridge) {
        self.power = os.query_power_status();
        self.indicators_ready = os.status_indicators_ready();
        let network = os.query_network_status();
        if network != self.network {
            self.network = network;
            // The open popover also shows the name and the list, which are now outdated.
            if self.popover.as_ref().is_some_and(|p| p.shows_network()) {
                self.request(ServiceCommand::QueryNetwork { scan: false }, os);
            }
        }
        self.refresh_volume(os);
    }

    fn refresh_volume(&mut self, os: &dyn OsBridge) {
        // Until the last command is done, what the user chose is newer than what Windows says.
        if !self.is_dragging_volume() && !self.services.is_busy(Lane::Audio) {
            self.volume = os.query_volume_status();
            self.volume_outdated = false;
        }
    }

    /// Runs the blocking OS calls on worker threads from now on. `wake` is called from them
    /// when [`Self::tick`] has something to apply.
    pub fn start_services(&mut self, os: Arc<dyn OsBridge>, wake: WakeFn) {
        self.services.start(os, wake);
    }

    fn request(&mut self, command: ServiceCommand, os: &dyn OsBridge) {
        self.services.submit(command, os);
        self.apply_service_updates(Instant::now(), os);
    }

    fn apply_service_updates(&mut self, now: Instant, os: &dyn OsBridge) {
        for update in self.services.take_updates() {
            self.changed = true;
            match update {
                ServiceUpdate::Volume => self.volume_outdated = true,
                ServiceUpdate::AudioOutputs(outputs) => {
                    self.audio_outputs = Some(outputs);
                    self.volume_outdated = true;
                }
                ServiceUpdate::Network { details, follow_up } => {
                    if let Some(delay) = follow_up
                        && details.has_wifi_adapter
                        && let Some(pop) = self.popover.as_mut().filter(|p| p.shows_network())
                    {
                        pop.network_requery_at = Some(now + delay);
                    }
                    self.network = details.status;
                    self.network_details = details;
                }
                ServiceUpdate::Power(details) => self.power_details = details,
                ServiceUpdate::Autostart { .. } => {}
            }
        }
        if self.volume_outdated {
            let before = self.volume;
            self.refresh_volume(os);
            self.changed |= before != self.volume;
        }
    }

    /// [`Self::tick`] has something to do even while nothing is animating.
    pub fn has_pending_work(&self) -> bool {
        self.services.has_updates()
            || self.volume_outdated
            || self.popover.as_ref().is_some_and(|p| p.is_live())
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

    /// Applies the results of the services, advances the popover appear animation and keeps its
    /// data current. Returns `true` while animating or when something changed (redraw).
    pub fn tick(&mut self, dt: f32, now: Instant, os: &dyn OsBridge) -> bool {
        self.apply_service_updates(now, os);
        let animating = self.tick_popover(dt, now, os);
        std::mem::take(&mut self.changed) || animating
    }

    fn tick_popover(&mut self, dt: f32, now: Instant, os: &dyn OsBridge) -> bool {
        let Some(pop) = self.popover.as_mut() else {
            return false;
        };
        let mut animating = false;
        if pop.appear < 1.0 {
            pop.appear = (pop.appear + dt.max(0.0) * POPOVER_OPEN_SPEED).min(1.0);
            animating = true;
        }
        let requery = pop.network_requery_at.is_some_and(|at| now >= at);
        if requery {
            pop.network_requery_at = None;
        }
        let refresh = pop.is_live() && now >= pop.next_live_refresh;
        if refresh {
            pop.next_live_refresh = now + LIVE_REFRESH_EVERY;
        }
        if requery {
            self.request(ServiceCommand::QueryNetwork { scan: false }, os);
        }
        if refresh {
            let before = (self.power, self.network, self.volume);
            self.refresh_os(os);
            self.changed |= before != (self.power, self.network, self.volume);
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
            // "No network" would be a guess before the first reading.
            network: self.indicators_ready.then(|| Self::network_symbol(self.network)),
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
            wifi_notice: self.wifi_notice(pop),
            volume_percent: self.volume.map(|v| v.percent),
            volume_muted: self.volume.is_some_and(|v| v.muted),
            audio_outputs: self
                .audio_outputs
                .iter()
                .flatten()
                .map(|d| StatusPopoverAudioDevice {
                    id: d.id.clone(),
                    name: d.name.clone(),
                    is_default: d.is_default,
                })
                .collect(),
            audio_outputs_loading: self.audio_outputs.is_none(),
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

    fn wifi_notice(&self, pop: &ActivePopover) -> StatusPopoverWifiNotice {
        match self.network_details.wifi_access {
            WifiListAccess::LocationDenied => StatusPopoverWifiNotice::LocationDenied,
            WifiListAccess::RadioOff => StatusPopoverWifiNotice::RadioOff,
            WifiListAccess::Unavailable => StatusPopoverWifiNotice::Unavailable,
            WifiListAccess::Available
                if pop.network_requery_at.is_some() || self.services.is_busy(Lane::Network) =>
            {
                StatusPopoverWifiNotice::Searching
            }
            WifiListAccess::Available => StatusPopoverWifiNotice::NoneFound,
        }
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

    /// Handles a left click on the top-right status icons. Returns `None` if no icon was hit.
    pub fn handle_click(
        &mut self,
        scene: &StatusBarScene,
        px: f32,
        py: f32,
        os: &dyn OsBridge,
    ) -> Option<StatusPopoverEffect> {
        let kind = scene.hit_test(px, py)?;
        let Some(popover_kind) = Self::popover_for(kind) else {
            // TrayOverflow ("^"): third-party hidden icons live in Explorer's tray flyout.
            self.popover = None;
            return Some(match os.open_status_flyout(StatusFlyout::TrayOverflow) {
                Ok(_) => StatusPopoverEffect::FocusMoved,
                Err(err) => {
                    tracing::warn!("could not open the tray overflow flyout: {err}");
                    StatusPopoverEffect::None
                }
            });
        };

        if self.popover.as_ref().is_some_and(|p| p.kind == popover_kind) {
            self.popover = None;
            return Some(StatusPopoverEffect::None);
        }
        let anchor_rect = scene
            .item(kind)
            .map(|i| i.rect)
            .unwrap_or_else(|| Rect::new(px, py, 0.0, 0.0));
        self.open_popover(popover_kind, anchor_rect, os);
        Some(StatusPopoverEffect::None)
    }

    fn open_popover(&mut self, kind: StatusPopoverKind, anchor_rect: Rect, os: &dyn OsBridge) {
        self.refresh_os(os);
        let now = Local::now();
        self.popover = Some(ActivePopover {
            kind,
            anchor_rect,
            appear: 0.0,
            hovered: None,
            dragging_volume: false,
            sent_volume: None,
            calendar_year: now.year(),
            calendar_month: now.month(),
            network_requery_at: None,
            next_live_refresh: Instant::now() + LIVE_REFRESH_EVERY,
        });
        // The popover shows right away with what is already known; the rest follows.
        match kind {
            StatusPopoverKind::Sound => self.request(ServiceCommand::ListAudioOutputs, os),
            StatusPopoverKind::Network => {
                self.request(ServiceCommand::QueryNetwork { scan: true }, os)
            }
            StatusPopoverKind::Battery => self.request(ServiceCommand::QueryPower, os),
            StatusPopoverKind::ControlCenter => {
                self.request(ServiceCommand::QueryNetwork { scan: false }, os)
            }
            StatusPopoverKind::Calendar => {}
        }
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
                    pop.sent_volume = None;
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
        // Compared with what this press sent, never with `self.volume`: another app may have
        // changed the volume since it was last read.
        let Some(pop) = self.popover.as_mut() else { return };
        if pop.sent_volume.replace(pct) == Some(pct) {
            return;
        }
        let muted = if pct > 0 {
            false
        } else {
            self.volume.is_some_and(|v| v.muted)
        };
        self.volume = Some(VolumeStatus { percent: pct, muted });
        self.request(ServiceCommand::SetVolume(pct), os);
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
                let pct = self.volume.map(|v| v.percent).unwrap_or(50);
                self.volume = Some(VolumeStatus {
                    percent: pct,
                    muted: next_muted,
                });
                self.request(ServiceCommand::SetMuted(next_muted), os);
                StatusPopoverEffect::None
            }
            StatusPopoverAction::SelectAudioOutput(id) => {
                for device in self.audio_outputs.iter_mut().flatten() {
                    device.is_default = device.id == id;
                }
                self.request(ServiceCommand::SelectAudioOutput(id), os);
                StatusPopoverEffect::None
            }
            StatusPopoverAction::ConnectWifi(ssid) => {
                // Connecting again would drop the current connection first.
                let networks = &self.network_details.wifi_networks;
                if !networks.iter().any(|n| n.connected && n.ssid == ssid) {
                    self.request(ServiceCommand::ConnectWifi(ssid), os);
                }
                StatusPopoverEffect::None
            }
            StatusPopoverAction::DisconnectWifi => {
                self.request(ServiceCommand::DisconnectWifi, os);
                StatusPopoverEffect::None
            }
            StatusPopoverAction::RefreshWifi => {
                self.request(ServiceCommand::QueryNetwork { scan: true }, os);
                StatusPopoverEffect::None
            }
            StatusPopoverAction::SelectPowerPlan(plan_id) => {
                self.request(ServiceCommand::SetPowerPlan(plan_id), os);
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
        assert!(ctrl.handle_click(&scene, net.center_x(), net.center_y(), &os).is_some());
        assert_eq!(ctrl.active_popover_kind(), Some(StatusPopoverKind::Network));

        // Volume switches directly to Sound popover (distinct from Network!)
        let vol = scene.item(StatusItemKind::Volume).unwrap().rect;
        assert!(ctrl.handle_click(&scene, vol.center_x(), vol.center_y(), &os).is_some());
        assert_eq!(ctrl.active_popover_kind(), Some(StatusPopoverKind::Sound));

        // Battery opens Battery popover
        let bat = scene.item(StatusItemKind::Battery).unwrap().rect;
        assert!(ctrl.handle_click(&scene, bat.center_x(), bat.center_y(), &os).is_some());
        assert_eq!(ctrl.active_popover_kind(), Some(StatusPopoverKind::Battery));

        // Control Center opens ControlCenter popover
        let cc = scene.item(StatusItemKind::ControlCenter).unwrap().rect;
        assert!(ctrl.handle_click(&scene, cc.center_x(), cc.center_y(), &os).is_some());
        assert_eq!(ctrl.active_popover_kind(), Some(StatusPopoverKind::ControlCenter));

        // Clock opens Calendar popover
        let clk = scene.item(StatusItemKind::Clock).unwrap().rect;
        assert!(ctrl.handle_click(&scene, clk.center_x(), clk.center_y(), &os).is_some());
        assert_eq!(ctrl.active_popover_kind(), Some(StatusPopoverKind::Calendar));

        // Clicking Clock again toggles it closed
        assert!(ctrl.handle_click(&scene, clk.center_x(), clk.center_y(), &os).is_some());
        assert_eq!(ctrl.active_popover_kind(), None);

        // Never opened Windows Quick Settings (zero bottom-screen flicker!)
        assert!(os.state.lock().opened_flyouts.is_empty());

        // TrayOverflow ("^") still opens Explorer's hidden icons flyout
        let tray = scene.item(StatusItemKind::TrayOverflow).unwrap().rect;
        assert!(ctrl.handle_click(&scene, tray.center_x(), tray.center_y(), &os).is_some());
        assert_eq!(os.state.lock().opened_flyouts, vec![StatusFlyout::TrayOverflow]);
    }

    #[test]
    fn flyouts_are_anchored_under_the_icons_in_physical_pixels() {
        let ctrl = StatusBarController {
            network: NetworkStatus::Ethernet,
            indicators_ready: true,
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

    fn open(ctrl: &mut StatusBarController, kind: StatusPopoverKind, os: &dyn OsBridge) {
        ctrl.refresh_os(os);
        ctrl.open_popover(kind, Rect::new(1700.0, 8.0, 24.0, 24.0), os);
    }

    fn act(ctrl: &mut StatusBarController, action: StatusPopoverAction, os: &dyn OsBridge) {
        assert_eq!(ctrl.execute_action(action, None, os), StatusPopoverEffect::None);
    }

    fn model(ctrl: &StatusBarController) -> StatusPopoverModel {
        let atlas = TextureAtlas::new(512, 512);
        let now = Local::now();
        let scene = ctrl.build_scene(1920.0, 8.0, now, true, &atlas, None);
        ctrl.build_popover_model(&scene, 8.0, now, true).unwrap()
    }

    /// Runs `tick` like the UI loop until `done`.
    fn tick_until(
        ctrl: &mut StatusBarController,
        os: &dyn OsBridge,
        done: impl Fn(&StatusBarController) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(ctrl) {
            assert!(Instant::now() < deadline, "timed out");
            ctrl.tick(0.0, Instant::now(), os);
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn wifi_scan_results_arrive_on_time_even_when_ticks_are_rare() {
        let os = MockOsBridge::new();
        let mut ctrl = StatusBarController::new();
        open(&mut ctrl, StatusPopoverKind::Network, &os);
        assert_eq!(os.state.lock().network_queries, vec![true], "scan requested");
        assert!(ctrl.has_pending_work(), "the loop must keep ticking");
        let t0 = Instant::now();
        while ctrl.tick(0.05, t0, &os) {} // open animation done

        // The scan finds a new network. One late tick is enough, whatever its capped `dt` says.
        os.state.lock().wifi_networks[0].ssid = "Vizinho".into();
        assert!(ctrl.tick(0.05, t0 + Duration::from_millis(2_500), &os), "redraw");
        assert_eq!(os.state.lock().network_queries, vec![true, false]);
        assert_eq!(model(&ctrl).wifi_networks[0].ssid, "Vizinho");
        assert!(!ctrl.tick(0.05, t0 + Duration::from_millis(2_550), &os), "idle again");

        ctrl.close_popover();
        assert!(!ctrl.has_pending_work());
    }

    #[test]
    fn slow_disconnection_and_outside_changes_reach_the_open_popover() {
        let os = MockOsBridge::new();
        os.state.lock().finish_wifi_change(Some("Casa_5G"));
        os.state.lock().wifi_changes_pending = true;
        for kind in [StatusPopoverKind::Network, StatusPopoverKind::ControlCenter] {
            let mut ctrl = StatusBarController::new();
            open(&mut ctrl, kind, &os);
            ctrl.popover.as_mut().unwrap().network_requery_at = None; // (the opening scan's)
            act(&mut ctrl, StatusPopoverAction::DisconnectWifi, &os);
            assert!(ctrl.popover.as_ref().unwrap().network_requery_at.is_some());
            // WLAN only accepted the request: still connected.
            assert!(model(&ctrl).network_connected);
            os.state.lock().finish_wifi_change(None);
            let t0 = Instant::now();
            ctrl.tick(1.0, t0 + Duration::from_millis(2_100), &os);
            let shown = model(&ctrl);
            assert!(!shown.network_connected && shown.active_network_name.is_none(), "{kind:?}");
            assert!(shown.wifi_networks.iter().all(|n| !n.connected));

            // Windows reconnects by itself later: name and list follow the icon.
            os.state.lock().finish_wifi_change(Some("Casa_5G"));
            assert!(ctrl.tick(1.0, t0 + Duration::from_secs(8), &os));
            let shown = model(&ctrl);
            assert!(shown.network_is_wifi);
            assert_eq!(shown.active_network_name.as_deref(), Some("Casa_5G"), "{kind:?}");
            assert!(shown.wifi_networks.iter().any(|n| n.connected));
        }
    }

    #[test]
    fn connecting_to_the_current_network_does_nothing() {
        let os = MockOsBridge::new();
        os.state.lock().finish_wifi_change(Some("Casa_5G"));
        let mut ctrl = StatusBarController::new();
        open(&mut ctrl, StatusPopoverKind::Network, &os);
        act(&mut ctrl, StatusPopoverAction::ConnectWifi("Casa_5G".into()), &os);
        assert!(os.state.lock().connected_wifi_ssids.is_empty());
        act(&mut ctrl, StatusPopoverAction::ConnectWifi("Escritorio".into()), &os);
        assert_eq!(os.state.lock().connected_wifi_ssids, vec!["Escritorio"]);
    }

    #[test]
    fn refused_or_empty_wifi_list_does_not_search_forever() {
        use StatusPopoverWifiNotice as Notice;
        for (access, notice) in [
            (WifiListAccess::LocationDenied, Notice::LocationDenied),
            (WifiListAccess::RadioOff, Notice::RadioOff),
            (WifiListAccess::Unavailable, Notice::Unavailable),
        ] {
            let os = MockOsBridge::new();
            os.state.lock().wifi_networks.clear();
            os.state.lock().wifi_access = access;
            let mut ctrl = StatusBarController::new();
            open(&mut ctrl, StatusPopoverKind::Network, &os);
            assert_eq!(model(&ctrl).wifi_notice, notice);
        }
        let os = MockOsBridge::new();
        os.state.lock().wifi_networks.clear();
        let mut ctrl = StatusBarController::new();
        open(&mut ctrl, StatusPopoverKind::Network, &os);
        assert_eq!(model(&ctrl).wifi_notice, Notice::Searching, "the scan is running");
        ctrl.tick(1.0, Instant::now() + Duration::from_secs(3), &os);
        assert_eq!(model(&ctrl).wifi_notice, Notice::NoneFound);
    }

    #[test]
    fn switching_the_audio_output_shows_the_volume_of_the_new_device() {
        let os = MockOsBridge::new();
        let headset = VolumeStatus { percent: 23, muted: true };
        os.state.lock().device_volumes.insert("out:headset".into(), headset);
        let mut ctrl = StatusBarController::new();
        open(&mut ctrl, StatusPopoverKind::Sound, &os);
        assert_ne!(ctrl.volume, Some(headset));
        act(&mut ctrl, StatusPopoverAction::SelectAudioOutput("out:headset".into()), &os);
        assert_eq!(ctrl.volume, Some(headset));
        let shown = model(&ctrl);
        assert_eq!((shown.volume_percent, shown.volume_muted), (Some(23), true));
        assert!(shown.audio_outputs.iter().all(|d| d.is_default == (d.id == "out:headset")));
    }

    #[test]
    fn slider_press_always_reaches_windows_and_outside_changes_show_up() {
        let os = MockOsBridge::new();
        let mut ctrl = StatusBarController::new();
        open(&mut ctrl, StatusPopoverKind::Sound, &os);
        let shown = ctrl.volume.unwrap().percent;
        // Another app changes the volume; the user clicks where the slider still is.
        os.state.lock().volume = Some(VolumeStatus { percent: 5, muted: false });
        ctrl.popover.as_mut().unwrap().dragging_volume = true;
        ctrl.apply_volume_percent(shown, &os);
        ctrl.apply_volume_percent(shown, &os);
        assert_eq!(os.state.lock().set_volume_calls, vec![shown], "sent, once per value");
        assert_eq!(os.state.lock().volume.unwrap().percent, shown);
        ctrl.on_mouse_up();

        // With the popover open, a change made elsewhere shows within half a second.
        os.state.lock().volume = Some(VolumeStatus { percent: 61, muted: false });
        assert!(ctrl.tick(1.0, Instant::now() + LIVE_REFRESH_EVERY, &os));
        assert_eq!(model(&ctrl).volume_percent, Some(61));
    }

    #[test]
    fn slow_drivers_never_block_the_popover_nor_the_slider() {
        let os = Arc::new(MockOsBridge::new());
        os.state.lock().service_delay = Duration::from_millis(80);
        let mut ctrl = StatusBarController::new();
        ctrl.start_services(os.clone(), Arc::new(|| {}));

        let start = Instant::now();
        for kind in [
            StatusPopoverKind::Network,
            StatusPopoverKind::ControlCenter,
            StatusPopoverKind::Battery,
            StatusPopoverKind::Sound,
        ] {
            open(&mut ctrl, kind, os.as_ref());
        }
        assert!(model(&ctrl).audio_outputs_loading);
        ctrl.popover.as_mut().unwrap().dragging_volume = true;
        for pct in 0..=90 {
            ctrl.apply_volume_percent(pct, os.as_ref());
            ctrl.tick(0.016, Instant::now(), os.as_ref());
            assert_eq!(ctrl.volume.unwrap().percent, pct, "the thumb follows the cursor");
        }
        ctrl.on_mouse_up();
        // Old values still on their way never pull the thumb back.
        ctrl.refresh_os(os.as_ref());
        assert_eq!(ctrl.volume.unwrap().percent, 90);

        tick_until(&mut ctrl, os.as_ref(), |c| {
            !c.services.is_busy(Lane::Audio) && !c.services.has_updates() && !c.volume_outdated
        });
        assert_eq!(ctrl.volume.unwrap().percent, 90);
        assert!(!model(&ctrl).audio_outputs.is_empty() && !model(&ctrl).audio_outputs_loading);
        let state = os.state.lock();
        assert_eq!(state.volume.unwrap().percent, 90);
        // At most one per finished call, however fast the cursor moves.
        let most = start.elapsed().as_millis() / 80 + 2;
        assert!(state.set_volume_calls.len() as u128 <= most, "{:?}", state.set_volume_calls);
        let ui = std::thread::current().id();
        assert!(state.service_threads.iter().all(|&id| id != ui));
    }

    #[test]
    fn network_icon_waits_for_the_first_reading() {
        let os = MockOsBridge::new();
        os.state.lock().indicators_pending = true;
        os.state.lock().network = NetworkStatus::Disconnected;
        let mut ctrl = StatusBarController::new();
        ctrl.refresh_os(&os);
        assert_eq!(ctrl.content(Local::now(), true).network, None);
        os.state.lock().indicators_pending = false;
        ctrl.refresh_os(&os);
        assert_eq!(ctrl.content(Local::now(), true).network, Some(StatusSymbol::WifiOff));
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
