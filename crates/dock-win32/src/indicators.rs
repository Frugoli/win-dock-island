#![cfg(windows)]
//! Network and volume state for the status icons (macOS menu bar extras), read on a background
//! thread.
//!
//! The Dock's UI thread polls the OS every second (`poll_os_state`). IP Helper, WLAN and Core
//! Audio calls go through system services and can stall for a moment, so they run on this
//! thread and the bridge only reads the last snapshot (never blocks the Dock).

use crate::indicator_snapshot::IndicatorSnapshot;
use crate::types::{NetworkStatus, VolumeStatus};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, HANDLE};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::NetworkManagement::IpHelper::{
    GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST,
    GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IF_TYPE_IEEE80211, IF_TYPE_PPP,
    IF_TYPE_PROP_VIRTUAL, IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::NetworkManagement::WiFi::{
    wlan_interface_state_connected, wlan_intf_opcode_current_connection, WlanCloseHandle,
    WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface,
    WLAN_CONNECTION_ATTRIBUTES, WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
};

const VOLUME_EVERY: Duration = Duration::from_secs(1);
const NETWORK_EVERY: Duration = Duration::from_secs(3);
const TICK: Duration = Duration::from_millis(250);
/// VPN/virtual adapters lose to a physical one, like the underlying Wi-Fi icon on Windows 11.
const VIRTUAL_METRIC_PENALTY: u64 = 100_000;

/// Owns the background thread; dropping it stops the thread at its next tick.
pub struct IndicatorPoller {
    snapshot: Arc<IndicatorSnapshot>,
    stop: Arc<AtomicBool>,
}

impl IndicatorPoller {
    /// Spawns the background polling thread without blocking the caller so Dock startup never
    /// stalls waiting for Core Audio or WLAN services on a cold Windows boot.
    pub fn start() -> Self {
        let snapshot = Arc::new(IndicatorSnapshot::default());
        let stop = Arc::new(AtomicBool::new(false));
        let (shared, flag) = (snapshot.clone(), stop.clone());
        if let Err(err) = std::thread::Builder::new()
            .name("dock-indicators".into())
            .spawn(move || run(shared, flag))
        {
            tracing::warn!("could not start the status indicators thread: {err}");
        }
        Self { snapshot, stop }
    }

    /// Whether network and volume were both read at least once.
    pub fn is_ready(&self) -> bool {
        self.snapshot.is_ready()
    }

    pub fn network(&self) -> NetworkStatus {
        self.snapshot.network()
    }

    pub fn volume(&self) -> Option<VolumeStatus> {
        self.snapshot.volume()
    }

    /// Updates the cached volume immediately after a user slider/mute change so the top-bar
    /// icon never waits for the 1 s background poll or briefly snaps back.
    pub fn set_volume_snapshot(&self, volume: VolumeStatus) {
        self.snapshot.set_volume(Some(volume));
    }

    /// Reads the default output device right now (after switching it). May block: never call it
    /// on the Dock's UI thread. COM must be initialized on the calling thread.
    pub fn refresh_volume(&self) -> Option<VolumeStatus> {
        let volume = AudioReader::default().read();
        self.snapshot.set_volume(volume);
        volume
    }

    /// Reads the primary connection right now (after connecting or disconnecting). May block,
    /// like [`Self::refresh_volume`].
    pub fn refresh_network(&self) -> NetworkStatus {
        let network = read_network(&mut WlanReader::default());
        self.snapshot.set_network(network);
        network
    }
}

impl Drop for IndicatorPoller {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn run(shared: Arc<IndicatorSnapshot>, stop: Arc<AtomicBool>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    {
        let mut audio = AudioReader::default();
        let mut wlan = WlanReader::default();
        let mut next_volume = Instant::now();
        let mut next_network = Instant::now();
        while !stop.load(Ordering::SeqCst) {
            let now = Instant::now();
            if now >= next_volume {
                shared.poll_volume(|| audio.read());
                next_volume = now + VOLUME_EVERY;
            }
            if now >= next_network {
                shared.poll_network(|| read_network(&mut wlan));
                next_network = now + NETWORK_EVERY;
            }
            std::thread::sleep(TICK);
        }
        // COM objects and the WLAN handle are released before CoUninitialize.
    }
    unsafe { CoUninitialize() };
}

/// Master volume of the default playback device (Core Audio).
#[derive(Default)]
struct AudioReader {
    enumerator: Option<IMMDeviceEnumerator>,
}

impl AudioReader {
    fn read(&mut self) -> Option<VolumeStatus> {
        if self.enumerator.is_none() {
            self.enumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() };
        }
        let status = self.enumerator.as_ref().and_then(|enumerator| unsafe {
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            let level = volume.GetMasterVolumeLevelScalar().ok()?;
            let muted = volume.GetMute().ok()?.as_bool();
            Some(VolumeStatus {
                percent: (level.clamp(0.0, 1.0) * 100.0).round() as u8,
                muted,
            })
        });
        if status.is_none() {
            // No output device, or the audio service restarted: start over next time.
            self.enumerator = None;
        }
        status
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LinkKind {
    Wifi,
    Wired,
}

fn read_network(wlan: &mut WlanReader) -> NetworkStatus {
    match primary_link() {
        Some(LinkKind::Wifi) => NetworkStatus::Wifi {
            signal_percent: wlan.signal_quality().unwrap_or(100),
        },
        Some(LinkKind::Wired) => NetworkStatus::Ethernet,
        None => NetworkStatus::Disconnected,
    }
}

/// The adapter that carries the traffic: up, with a default gateway and the lowest route metric
/// (virtual/VPN adapters lose to physical ones).
fn primary_link() -> Option<LinkKind> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    // u64 storage keeps the adapter list 8-byte aligned.
    let mut buf: Vec<u64> = Vec::new();
    for _ in 0..4 {
        buf.resize((size as usize).div_ceil(8).max(1), 0);
        let rc = unsafe {
            GetAdaptersAddresses(
                0, // AF_UNSPEC: IPv4 and IPv6 gateways
                flags,
                None,
                Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
                &mut size,
            )
        };
        if rc == ERROR_BUFFER_OVERFLOW.0 {
            continue;
        }
        if rc != 0 {
            // ERROR_NO_DATA: no adapter at all.
            return None;
        }
        let mut best: Option<(u64, LinkKind)> = None;
        let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !cur.is_null() {
            let adapter = unsafe { &*cur };
            cur = adapter.Next;
            if adapter.OperStatus != IfOperStatusUp || adapter.FirstGatewayAddress.is_null() {
                continue;
            }
            let kind = match adapter.IfType {
                IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_TUNNEL => continue,
                IF_TYPE_IEEE80211 => LinkKind::Wifi,
                _ => LinkKind::Wired,
            };
            let metric = match (adapter.Ipv4Metric, adapter.Ipv6Metric) {
                (0, 0) => u32::MAX,
                (0, v6) => v6,
                (v4, _) => v4,
            } as u64;
            let penalty = match adapter.IfType {
                IF_TYPE_PPP | IF_TYPE_PROP_VIRTUAL => VIRTUAL_METRIC_PENALTY,
                _ => 0,
            };
            let rank = metric + penalty;
            if best.is_none_or(|(r, _)| rank < r) {
                best = Some((rank, kind));
            }
        }
        return best.map(|(_, kind)| kind);
    }
    None
}

/// Wi-Fi signal quality through the WLAN AutoConfig service (absent on some PCs/VMs).
#[derive(Default)]
struct WlanReader {
    handle: Option<HANDLE>,
}

impl WlanReader {
    fn signal_quality(&mut self) -> Option<u8> {
        if self.handle.is_none() {
            let mut negotiated = 0u32;
            let mut handle = HANDLE::default();
            let rc = unsafe { WlanOpenHandle(2, None, &mut negotiated, &mut handle) };
            if rc != 0 {
                return None;
            }
            self.handle = Some(handle);
        }
        let handle = self.handle?;
        unsafe {
            let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
            if WlanEnumInterfaces(handle, None, &mut list) != 0 || list.is_null() {
                // The service restarted (stale handle): reopen next time.
                self.close();
                return None;
            }
            let count = (*list).dwNumberOfItems as usize;
            let first = std::ptr::addr_of!((*list).InterfaceInfo) as *const WLAN_INTERFACE_INFO;
            let mut quality = None;
            for i in 0..count {
                let info = &*first.add(i);
                if info.isState != wlan_interface_state_connected {
                    continue;
                }
                let mut size = 0u32;
                let mut data: *mut c_void = std::ptr::null_mut();
                let rc = WlanQueryInterface(
                    handle,
                    &info.InterfaceGuid,
                    wlan_intf_opcode_current_connection,
                    None,
                    &mut size,
                    &mut data,
                    None,
                );
                if rc == 0 && !data.is_null() {
                    if size as usize >= std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
                        let attrs = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
                        quality = Some(attrs.wlanAssociationAttributes.wlanSignalQuality.min(100) as u8);
                    }
                    WlanFreeMemory(data);
                }
                if quality.is_some() {
                    break;
                }
            }
            WlanFreeMemory(list as *const c_void);
            quality
        }
    }

    fn close(&mut self) {
        if let Some(handle) = self.handle.take() {
            unsafe {
                let _ = WlanCloseHandle(handle, None);
            }
        }
    }
}

impl Drop for WlanReader {
    fn drop(&mut self) {
        self.close();
    }
}
