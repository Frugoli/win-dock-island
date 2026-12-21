use chrono::{DateTime, Datelike, Local};
use dock_render::{
    BatteryIndicator, StatusBarContent, StatusBarScene, StatusItemKind, StatusSymbol, TextureAtlas,
};
use dock_win32::{
    NetworkStatus, OsBridge, PowerStatus, StatusFlyout, StatusFlyoutAnchor, VolumeStatus,
};

const WEEKDAYS_PT: [&str; 7] = ["Dom", "Seg", "Ter", "Qua", "Qui", "Sex", "Sáb"];
const MONTHS_PT: [&str; 12] = [
    "jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez",
];

/// Controls the top-right status icons: Tray, Network, Volume, Battery and Clock, each one on
/// its own (like the macOS menu bar extras) instead of a single capsule.
#[derive(Debug, Clone, Default)]
pub struct StatusBarController {
    pub power: PowerStatus,
    pub network: NetworkStatus,
    pub volume: Option<VolumeStatus>,
}

impl StatusBarController {
    pub fn new() -> Self {
        Self::default()
    }

    /// Cheap: the Windows bridge answers network/volume from a background snapshot.
    pub fn refresh_os(&mut self, os: &dyn OsBridge) {
        self.power = os.query_power_status();
        self.network = os.query_network_status();
        self.volume = os.query_volume_status();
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
        StatusBarScene::build(screen_width, gap, self.content(now, clock_24h), atlas, cursor)
    }

    /// The Windows 11 flyout each icon opens, like its macOS menu: Wi-Fi shows its network
    /// list, volume and battery Quick Settings (volume slider, energy saver), the clock the
    /// Notification Center, the "^" the hidden tray icons.
    pub fn flyout_for(kind: StatusItemKind, network: NetworkStatus) -> StatusFlyout {
        match kind {
            StatusItemKind::TrayOverflow => StatusFlyout::TrayOverflow,
            // Quick Settings has no Ethernet page: the main one.
            StatusItemKind::Network if network == NetworkStatus::Ethernet => StatusFlyout::QuickSettings,
            StatusItemKind::Network => StatusFlyout::NetworkList,
            StatusItemKind::Volume | StatusItemKind::Battery => StatusFlyout::QuickSettings,
            StatusItemKind::Clock => StatusFlyout::Notifications,
        }
    }

    /// Where the flyouts open, in physical pixels (`scale`: the screen's DPI scale): under the
    /// icons, right-aligned with them, the hidden tray icons centered under the "^".
    pub fn flyout_anchor(scene: &StatusBarScene, scale: f32) -> Option<StatusFlyoutAnchor> {
        let bounds = scene.bounds()?;
        let tray = scene.item(StatusItemKind::TrayOverflow).map(|i| i.rect).unwrap_or(bounds);
        let px = |v: f32| (v * scale).round() as i32;
        Some(StatusFlyoutAnchor {
            icons_right: px(bounds.right()),
            icons_bottom: px(bounds.bottom()),
            tray_center_x: px(tray.center_x()),
            scale,
        })
    }

    /// Handles a left click at `(px, py)`. Returns `true` if a status icon consumed it.
    pub fn handle_click(&mut self, scene: &StatusBarScene, px: f32, py: f32, os: &dyn OsBridge) -> bool {
        match scene.hit_test(px, py) {
            Some(kind) => {
                if let Err(err) = os.open_status_flyout(Self::flyout_for(kind, self.network)) {
                    tracing::warn!("could not open the {kind:?} flyout: {err}");
                }
                true
            }
            None => false,
        }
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
            Some(BatteryIndicator { percent: 92, charging: true })
        );
        assert_eq!(
            StatusBarController::network_symbol(NetworkStatus::Wifi { signal_percent: 40 }),
            StatusSymbol::Wifi { bars: 2 }
        );
        assert_eq!(StatusBarController::network_symbol(NetworkStatus::Ethernet), StatusSymbol::Ethernet);
        assert_eq!(
            StatusBarController::network_symbol(NetworkStatus::Disconnected),
            StatusSymbol::WifiOff
        );
        assert_eq!(
            StatusBarController::volume_symbol(VolumeStatus { percent: 80, muted: true }),
            StatusSymbol::SpeakerMuted
        );
        assert_eq!(
            StatusBarController::volume_symbol(VolumeStatus { percent: 10, muted: false }),
            StatusSymbol::Speaker { waves: 1 }
        );
    }

    #[test]
    fn each_status_icon_opens_its_windows11_flyout() {
        let os = MockOsBridge::new();
        let mut ctrl = StatusBarController::new();
        ctrl.refresh_os(&os);
        assert_eq!(ctrl.network, NetworkStatus::Wifi { signal_percent: 80 });
        assert!(ctrl.volume.is_some());

        let atlas = TextureAtlas::new(512, 512);
        let scene = ctrl.build_scene(1920.0, 8.0, Local::now(), true, &atlas, None);
        assert_eq!(scene.items.len(), 5);
        for item in &scene.items {
            assert!(ctrl.handle_click(&scene, item.rect.center_x(), item.rect.center_y(), &os));
        }
        assert!(!ctrl.handle_click(&scene, 10.0, 10.0, &os));

        assert_eq!(
            os.state.lock().opened_flyouts,
            vec![
                StatusFlyout::TrayOverflow,
                StatusFlyout::NetworkList,
                StatusFlyout::QuickSettings,
                StatusFlyout::QuickSettings,
                StatusFlyout::Notifications,
            ]
        );
        // Never the bare shortcuts: those open the flyouts where the native taskbar was.
        assert!(os.state.lock().triggered_shortcuts.is_empty());
    }

    #[test]
    fn network_icon_opens_the_wifi_list_except_on_ethernet() {
        let flyout = |n| StatusBarController::flyout_for(StatusItemKind::Network, n);
        assert_eq!(flyout(NetworkStatus::Wifi { signal_percent: 30 }), StatusFlyout::NetworkList);
        assert_eq!(flyout(NetworkStatus::Disconnected), StatusFlyout::NetworkList);
        assert_eq!(flyout(NetworkStatus::Ethernet), StatusFlyout::QuickSettings);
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
        // The icons end `window_gap` from the right edge, under the top bar's center line.
        assert_eq!(anchor.icons_right, 2 * (1720 - 8));
        assert_eq!(anchor.icons_bottom, (bounds.bottom() * 2.0).round() as i32);
        assert_eq!(anchor.tray_center_x, (tray.center_x() * 2.0).round() as i32);
        assert_eq!(anchor.scale, 2.0);

        let empty = StatusBarScene { items: Vec::new(), battery: None, hovered: None };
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
            vec![StatusItemKind::TrayOverflow, StatusItemKind::Network, StatusItemKind::Clock]
        );
        assert_eq!(scene.items[1].symbol, Some(StatusSymbol::Ethernet));
    }
}
