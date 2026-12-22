//! Runs the blocking OS calls behind the status popovers and the autostart option (Core Audio,
//! WLAN, power plans, Task Scheduler) away from the Dock's UI thread.
//!
//! Commands of the same [`Lane`] run in order, on one thread; different lanes never wait for
//! each other. Commands still waiting are coalesced: dragging the volume slider over a slow
//! audio driver only sends the latest value.

use dock_win32::{AudioOutputDevice, NetworkDetails, OsBridge, PowerDetails};
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The results of `WlanScan` arrive within a few seconds of asking for it.
const SCAN_FOLLOW_UP: Duration = Duration::from_millis(2_200);
/// Connecting and disconnecting are asynchronous too.
const CONNECTION_FOLLOW_UP: Duration = Duration::from_millis(2_000);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceCommand {
    SetVolume(u8),
    SetMuted(bool),
    SelectAudioOutput(String),
    ListAudioOutputs,
    QueryNetwork { scan: bool },
    ConnectWifi(String),
    DisconnectWifi,
    QueryPower,
    SetPowerPlan(String),
    SetAutostart { enabled: bool, exe_path: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ServiceUpdate {
    /// A volume command finished: `query_volume_status` has the outcome.
    Volume,
    AudioOutputs(Vec<AudioOutputDevice>),
    Network {
        details: NetworkDetails,
        /// Something asynchronous was started: query again after this long.
        follow_up: Option<Duration>,
    },
    Power(PowerDetails),
    Autostart { enabled: bool, ok: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Audio,
    Network,
    Power,
    Autostart,
}

const LANES: [(Lane, &str); 4] = [
    (Lane::Audio, "dock-audio"),
    (Lane::Network, "dock-network"),
    (Lane::Power, "dock-power"),
    (Lane::Autostart, "dock-autostart"),
];

impl ServiceCommand {
    fn lane(&self) -> Lane {
        match self {
            Self::SetVolume(_)
            | Self::SetMuted(_)
            | Self::SelectAudioOutput(_)
            | Self::ListAudioOutputs => Lane::Audio,
            Self::QueryNetwork { .. } | Self::ConnectWifi(_) | Self::DisconnectWifi => {
                Lane::Network
            }
            Self::QueryPower | Self::SetPowerPlan(_) => Lane::Power,
            Self::SetAutostart { .. } => Lane::Autostart,
        }
    }

    fn run(self, os: &dyn OsBridge) -> ServiceUpdate {
        let network = |scan: bool, follow_up: Option<Duration>| ServiceUpdate::Network {
            details: os.query_network_details(scan),
            follow_up,
        };
        match self {
            Self::SetVolume(percent) => {
                if let Err(err) = os.set_volume_percent(percent) {
                    tracing::warn!("failed to set volume to {percent}%: {err}");
                }
                ServiceUpdate::Volume
            }
            Self::SetMuted(muted) => {
                if let Err(err) = os.set_volume_muted(muted) {
                    tracing::warn!("failed to toggle mute: {err}");
                }
                ServiceUpdate::Volume
            }
            Self::SelectAudioOutput(id) => {
                if let Err(err) = os.set_default_audio_output(&id) {
                    tracing::warn!("failed to switch audio output: {err}");
                }
                ServiceUpdate::AudioOutputs(os.list_audio_outputs())
            }
            Self::ListAudioOutputs => ServiceUpdate::AudioOutputs(os.list_audio_outputs()),
            Self::QueryNetwork { scan } => network(scan, scan.then_some(SCAN_FOLLOW_UP)),
            Self::ConnectWifi(ssid) => {
                if let Err(err) = os.connect_wifi(&ssid) {
                    tracing::warn!("failed to connect to the selected Wi-Fi network: {err}");
                }
                network(false, Some(CONNECTION_FOLLOW_UP))
            }
            Self::DisconnectWifi => {
                if let Err(err) = os.disconnect_wifi() {
                    tracing::warn!("failed to disconnect Wi-Fi: {err}");
                }
                network(false, Some(CONNECTION_FOLLOW_UP))
            }
            Self::QueryPower => ServiceUpdate::Power(os.query_power_details()),
            Self::SetPowerPlan(id) => {
                if let Err(err) = os.set_power_plan(&id) {
                    tracing::warn!("failed to switch power plan: {err}");
                }
                ServiceUpdate::Power(os.query_power_details())
            }
            Self::SetAutostart { enabled, exe_path } => {
                let result = os.set_autostart(enabled, &exe_path);
                if let Err(err) = &result {
                    tracing::warn!("failed to update Windows autostart: {err}");
                }
                ServiceUpdate::Autostart { enabled, ok: result.is_ok() }
            }
        }
    }
}

/// Queues `command`, replacing the last one waiting when only the newest matters.
fn enqueue(queue: &mut VecDeque<ServiceCommand>, command: ServiceCommand) {
    use ServiceCommand::*;
    match (queue.back_mut(), command) {
        (Some(QueryNetwork { scan }), QueryNetwork { scan: also }) => *scan |= also,
        (Some(last), command)
            if matches!(
                (&*last, &command),
                (SetVolume(_), SetVolume(_))
                    | (SetMuted(_), SetMuted(_))
                    | (SelectAudioOutput(_), SelectAudioOutput(_))
                    | (ListAudioOutputs, ListAudioOutputs)
                    | (QueryPower, QueryPower)
                    | (SetPowerPlan(_), SetPowerPlan(_))
                    | (SetAutostart { .. }, SetAutostart { .. })
            ) =>
        {
            *last = command;
        }
        (_, command) => queue.push_back(command),
    }
}

/// Called from a worker thread when an update is ready to be collected.
pub type WakeFn = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct LaneState {
    queue: VecDeque<ServiceCommand>,
    /// A command is being executed right now.
    running: bool,
    /// The worker thread exists.
    started: bool,
    /// Finish what is queued, then end the thread.
    closing: bool,
}

impl LaneState {
    fn is_busy(&self) -> bool {
        self.running || !self.queue.is_empty()
    }
}

#[derive(Default)]
struct LaneSlot {
    state: Mutex<LaneState>,
    changed: Condvar,
}

struct Shared {
    os: Arc<dyn OsBridge>,
    wake: WakeFn,
    updates: Mutex<Vec<ServiceUpdate>>,
    lanes: [LaneSlot; LANES.len()],
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn execute(&self, command: ServiceCommand) {
        let name = format!("{:?}", command.lane());
        match catch_unwind(AssertUnwindSafe(|| command.run(self.os.as_ref()))) {
            Ok(update) => lock(&self.updates).push(update),
            Err(_) => tracing::error!("a {name} service command panicked"),
        }
    }

    fn work(&self, lane: Lane) {
        self.os.prepare_service_thread();
        let slot = &self.lanes[lane as usize];
        loop {
            let command = {
                let mut state = lock(&slot.state);
                loop {
                    if let Some(command) = state.queue.pop_front() {
                        state.running = true;
                        break command;
                    }
                    if state.closing {
                        return;
                    }
                    state = slot.changed.wait(state).unwrap_or_else(|e| e.into_inner());
                }
            };
            // The update is stored before the lane stops being busy: not busy = all delivered.
            self.execute(command);
            lock(&slot.state).running = false;
            slot.changed.notify_all();
            (self.wake)();
        }
    }
}

/// Without [`Self::start`] every command runs right away on the calling thread (headless runs
/// and tests).
#[derive(Default)]
pub struct StatusServices {
    shared: Option<Arc<Shared>>,
    inline_updates: Vec<ServiceUpdate>,
}

impl StatusServices {
    /// Moves the commands to worker threads (each lane's thread starts on its first command).
    pub fn start(&mut self, os: Arc<dyn OsBridge>, wake: WakeFn) {
        self.close();
        self.shared = Some(Arc::new(Shared {
            os,
            wake,
            updates: Mutex::default(),
            lanes: Default::default(),
        }));
    }

    pub fn submit(&mut self, command: ServiceCommand, os: &dyn OsBridge) {
        let Some(shared) = &self.shared else {
            self.inline_updates.push(command.run(os));
            return;
        };
        let lane = command.lane();
        let slot = &shared.lanes[lane as usize];
        let mut state = lock(&slot.state);
        enqueue(&mut state.queue, command);
        if !state.started {
            let worker = shared.clone();
            let spawned = std::thread::Builder::new()
                .name(LANES[lane as usize].1.into())
                .spawn(move || worker.work(lane));
            match spawned {
                Ok(_) => state.started = true,
                Err(err) => {
                    // Slow, but it still works. The next command tries again.
                    tracing::warn!("could not start the {lane:?} service thread: {err}");
                    let queue = std::mem::take(&mut state.queue);
                    drop(state);
                    queue.into_iter().for_each(|command| shared.execute(command));
                    return;
                }
            }
        }
        drop(state);
        slot.changed.notify_all();
    }

    /// A command of `lane` is waiting or running.
    pub fn is_busy(&self, lane: Lane) -> bool {
        self.shared
            .as_ref()
            .is_some_and(|s| lock(&s.lanes[lane as usize].state).is_busy())
    }

    pub fn has_updates(&self) -> bool {
        !self.inline_updates.is_empty()
            || self.shared.as_ref().is_some_and(|s| !lock(&s.updates).is_empty())
    }

    pub fn take_updates(&mut self) -> Vec<ServiceUpdate> {
        let mut updates = std::mem::take(&mut self.inline_updates);
        if let Some(shared) = &self.shared {
            updates.append(&mut lock(&shared.updates));
        }
        updates
    }

    /// Waits until `lane` has nothing left to do. Returns `false` on timeout.
    pub fn wait_idle(&self, lane: Lane, timeout: Duration) -> bool {
        let Some(shared) = &self.shared else { return true };
        let slot = &shared.lanes[lane as usize];
        let deadline = Instant::now() + timeout;
        let mut state = lock(&slot.state);
        while state.is_busy() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            state = slot
                .changed
                .wait_timeout(state, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        true
    }

    fn close(&mut self) {
        if let Some(shared) = self.shared.take() {
            for slot in &shared.lanes {
                lock(&slot.state).closing = true;
                slot.changed.notify_all();
            }
        }
    }
}

impl Drop for StatusServices {
    fn drop(&mut self) {
        self.close();
    }
}

/// First retry after a failed autostart update; doubles each time.
const AUTOSTART_RETRY: Duration = Duration::from_secs(30);
const AUTOSTART_MAX_FAILURES: u32 = 5;

/// Keeps the Windows logon autostart equal to the `start_with_windows` option. All writes go
/// through one worker, so the startup sync can never undo a later toggle, and a value only
/// counts as applied once Windows accepted it.
#[derive(Default)]
pub struct AutostartSync {
    services: StatusServices,
    /// Value found at startup: written only by [`Self::start`], after the Dock is visible.
    deferred: Option<bool>,
    wanted: Option<bool>,
    requested: Option<bool>,
    applied: Option<bool>,
    failures: u32,
    retry_at: Option<Instant>,
}

impl AutostartSync {
    pub fn new(deferred: Option<bool>) -> Self {
        Self { deferred, ..Self::default() }
    }

    /// From now on nothing is deferred and the writes happen on a worker thread.
    pub fn start(&mut self, os: Arc<dyn OsBridge>) {
        self.services.start(os, Arc::new(|| {}));
        self.deferred = None;
        self.requested = None;
    }

    /// Applies `wanted` unless it already is (or just failed). Cheap: called periodically.
    pub fn sync(&mut self, wanted: bool, exe_path: &str, now: Instant, os: &dyn OsBridge) {
        self.collect(now);
        if self.deferred == Some(wanted) {
            return;
        }
        self.deferred = None;
        if self.wanted != Some(wanted) {
            self.wanted = Some(wanted);
            self.failures = 0;
            self.retry_at = None;
        }
        // The last request decides the final state, whatever was applied before it.
        if self.requested.or(self.applied) == Some(wanted)
            || self.failures >= AUTOSTART_MAX_FAILURES
            || self.retry_at.is_some_and(|at| now < at)
        {
            return;
        }
        self.requested = Some(wanted);
        let exe_path = exe_path.to_string();
        self.services
            .submit(ServiceCommand::SetAutostart { enabled: wanted, exe_path }, os);
        self.collect(now);
    }

    fn collect(&mut self, now: Instant) {
        for update in self.services.take_updates() {
            let ServiceUpdate::Autostart { enabled, ok } = update else { continue };
            self.applied = ok.then_some(enabled);
            if self.requested != Some(enabled) {
                continue; // a newer request is on its way
            }
            self.requested = None;
            if ok {
                self.failures = 0;
                self.retry_at = None;
            } else {
                self.retry_at = Some(now + AUTOSTART_RETRY * 2u32.pow(self.failures.min(8)));
                self.failures += 1;
            }
        }
    }

    /// Lets a write in progress finish before the process exits.
    pub fn finish(&self, timeout: Duration) -> bool {
        self.services.wait_idle(Lane::Autostart, timeout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dock_win32::MockOsBridge;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn slow_mock(delay_ms: u64) -> Arc<MockOsBridge> {
        let mock = Arc::new(MockOsBridge::new());
        mock.state.lock().service_delay = Duration::from_millis(delay_ms);
        mock
    }

    #[test]
    fn waiting_commands_are_coalesced_to_the_latest_value() {
        let mut queue = VecDeque::new();
        for pct in 0..=100 {
            enqueue(&mut queue, ServiceCommand::SetVolume(pct));
        }
        enqueue(&mut queue, ServiceCommand::SetMuted(true));
        enqueue(&mut queue, ServiceCommand::SetVolume(7));
        assert_eq!(
            Vec::from(std::mem::take(&mut queue)),
            vec![
                ServiceCommand::SetVolume(100),
                ServiceCommand::SetMuted(true),
                ServiceCommand::SetVolume(7),
            ],
            "the order between different commands is kept"
        );
        // A requested scan is never lost to a plain query.
        enqueue(&mut queue, ServiceCommand::QueryNetwork { scan: true });
        enqueue(&mut queue, ServiceCommand::QueryNetwork { scan: false });
        assert_eq!(Vec::from(queue), vec![ServiceCommand::QueryNetwork { scan: true }]);
    }

    #[test]
    fn slow_services_never_run_on_the_calling_thread_nor_block_other_lanes() {
        let mock = slow_mock(150);
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = wakes.clone();
        let mut services = StatusServices::default();
        services.start(
            mock.clone(),
            Arc::new(move || {
                counter.fetch_add(1, Ordering::SeqCst);
            }),
        );
        let start = Instant::now();
        for pct in 1..=100 {
            services.submit(ServiceCommand::SetVolume(pct), mock.as_ref());
        }
        services.submit(ServiceCommand::QueryNetwork { scan: true }, mock.as_ref());
        assert!(services.wait_idle(Lane::Network, Duration::from_secs(10)));
        assert!(services.wait_idle(Lane::Audio, Duration::from_secs(10)));

        let state = mock.state.lock();
        // Only the newest value waits while another one is being applied.
        let most = start.elapsed().as_millis() / 150 + 2;
        assert!(state.set_volume_calls.len() as u128 <= most, "{:?}", state.set_volume_calls);
        assert_eq!(state.set_volume_calls.last(), Some(&100));
        let me = std::thread::current().id();
        assert!(!state.service_threads.is_empty());
        assert!(state.service_threads.iter().all(|&id| id != me));
        drop(state);
        assert!(services.has_updates());
        assert!(services.take_updates().len() >= 2);
        // (The last wake follows the end of the command.)
        let deadline = Instant::now() + Duration::from_secs(5);
        while wakes.load(Ordering::SeqCst) < 2 {
            assert!(Instant::now() < deadline, "the UI thread was never woken up");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn toggle_during_the_startup_sync_wins() {
        let mock = slow_mock(100);
        let mut sync = AutostartSync::new(Some(true));
        sync.sync(true, "app.exe", Instant::now(), mock.as_ref());
        assert_eq!(mock.state.lock().set_autostart_calls, 0, "deferred until the Dock is visible");
        sync.start(mock.clone());
        sync.sync(true, "app.exe", Instant::now(), mock.as_ref());
        // The user turns it off while the startup sync is still writing.
        sync.sync(false, "app.exe", Instant::now(), mock.as_ref());
        assert!(sync.finish(Duration::from_secs(10)));
        assert!(!mock.state.lock().autostart_enabled);
        let calls = mock.state.lock().set_autostart_calls;
        sync.sync(false, "app.exe", Instant::now(), mock.as_ref());
        assert!(sync.finish(Duration::from_secs(10)));
        assert_eq!(mock.state.lock().set_autostart_calls, calls, "already applied");
        assert_eq!(sync.applied, Some(false));
    }

    #[test]
    fn failed_autostart_is_retried_later_and_not_forever() {
        let mock = MockOsBridge::new();
        mock.state.lock().autostart_failures = 1;
        let mut sync = AutostartSync::default();
        let t0 = Instant::now();
        let calls = || mock.state.lock().set_autostart_calls;
        sync.sync(true, "app.exe", t0, &mock);
        assert_eq!((calls(), sync.applied), (1, None), "a failure is not `applied`");
        sync.sync(true, "app.exe", t0 + Duration::from_secs(5), &mock);
        assert_eq!(calls(), 1, "not on every poll");
        sync.sync(true, "app.exe", t0 + AUTOSTART_RETRY, &mock);
        assert_eq!((calls(), sync.applied), (2, Some(true)));

        // Refused for good: gives up, until the user changes the option again.
        mock.state.lock().autostart_failures = usize::MAX;
        for hour in 1..50 {
            sync.sync(false, "app.exe", t0 + Duration::from_secs(3600 * hour), &mock);
        }
        assert_eq!(calls(), 2 + AUTOSTART_MAX_FAILURES as usize);
        mock.state.lock().autostart_failures = 0;
        sync.sync(true, "app.exe", t0 + Duration::from_secs(3600 * 50), &mock);
        assert_eq!(sync.applied, Some(true));
    }

    /// Every service on the real machine, from the worker threads. Changes nothing: it writes
    /// back the volume and mute state it finds.
    #[cfg(windows)]
    #[test]
    #[ignore = "talks to the real audio, WLAN and power services"]
    fn real_services_work_from_their_threads() {
        let os = dock_win32::create_platform_bridge();
        let deadline = Instant::now() + Duration::from_secs(20);
        while !os.status_indicators_ready() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        let before = os.query_volume_status();
        let mut services = StatusServices::default();
        services.start(os.clone(), Arc::new(|| {}));
        let start = Instant::now();
        if let Some(volume) = before.filter(|v| !v.muted) {
            services.submit(ServiceCommand::SetVolume(volume.percent), os.as_ref());
            services.submit(ServiceCommand::SetMuted(false), os.as_ref());
        }
        services.submit(ServiceCommand::ListAudioOutputs, os.as_ref());
        services.submit(ServiceCommand::QueryNetwork { scan: false }, os.as_ref());
        services.submit(ServiceCommand::QueryPower, os.as_ref());
        println!("submitted in {:?}", start.elapsed());
        for lane in [Lane::Audio, Lane::Network, Lane::Power] {
            assert!(services.wait_idle(lane, Duration::from_secs(20)));
            println!("{lane:?} idle after {:?}", start.elapsed());
        }
        assert_eq!(os.query_volume_status(), before);
        let (mut outputs, mut network, mut plans) = (0, false, 0);
        for update in services.take_updates() {
            match update {
                ServiceUpdate::AudioOutputs(list) => outputs = list.len(),
                ServiceUpdate::Network { details, .. } => {
                    network = details.status == os.query_network_status()
                }
                ServiceUpdate::Power(details) => plans = details.plans.len(),
                _ => {}
            }
        }
        println!("{outputs} outputs, {plans} power plans");
        assert_eq!(outputs > 0, before.is_some());
        assert!(network && plans > 0);
    }
}
