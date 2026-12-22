#![cfg(windows)]
//! Real Windows 11 controls behind the macOS-style top-bar popovers:
//! - Master volume, mute, and audio output device switching (Core Audio + `IPolicyConfig`)
//! - Active network info, Wi-Fi scan/list, connect saved profile, disconnect (WLAN + IP Helper)
//! - Battery remaining time and Windows power scheme switching (`powrprof.dll`)

use crate::error::{OsError, OsResult};
use crate::types::{
    AudioOutputDevice, NetworkDetails, NetworkStatus, PowerDetails, PowerPlan, PowerStatus,
    WifiListAccess, WifiNetwork,
};
use std::collections::HashMap;
use std::ffi::c_void;
use windows::core::{GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR};
use windows::Win32::Foundation::{
    ERROR_BUFFER_OVERFLOW, ERROR_NO_MORE_ITEMS, HANDLE, HLOCAL, LocalFree, PROPERTYKEY,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IMMDeviceEnumerator, MMDeviceEnumerator, eCommunications, eConsole,
    eMultimedia, eRender,
};
use windows::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER,
    GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses, IF_TYPE_IEEE80211, IF_TYPE_PPP,
    IF_TYPE_PROP_VIRTUAL, IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL, IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::NetworkManagement::WiFi::{
    DOT11_BSS_TYPE, WLAN_AVAILABLE_NETWORK, WLAN_AVAILABLE_NETWORK_CONNECTED,
    WLAN_AVAILABLE_NETWORK_HAS_PROFILE, WLAN_AVAILABLE_NETWORK_LIST, WLAN_CONNECTION_ATTRIBUTES,
    WLAN_CONNECTION_PARAMETERS, WLAN_INTERFACE_INFO, WLAN_INTERFACE_INFO_LIST, WlanCloseHandle,
    WlanConnect, WlanDisconnect, WlanEnumInterfaces, WlanFreeMemory, WlanGetAvailableNetworkList,
    WlanOpenHandle, WlanQueryInterface, WlanScan, dot11_BSS_type_any,
    wlan_connection_mode_profile, wlan_interface_state_connected,
    wlan_intf_opcode_current_connection,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    STGM_READ,
};
use windows::Win32::System::Power::{
    ACCESS_SCHEME, GetSystemPowerStatus, PowerEnumerate, PowerGetActiveScheme,
    PowerReadFriendlyName, PowerSetActiveScheme, SYSTEM_POWER_STATUS,
};

/// `PKEY_Device_FriendlyName` = `{A45C254E-DF1C-4EFD-8020-67D146A850E0}`, pid 14.
const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xA45C_254E_DF1C_4EFD_8020_67D1_46A8_50E0),
    pid: 14,
};

const CLSID_POLICY_CONFIG_CLIENT: GUID =
    GUID::from_u128(0x870A_F99C_171D_4F9E_AF0D_E63D_F40C_2BC9);
const IID_IPOLICY_CONFIG: GUID = GUID::from_u128(0xF867_9F50_850A_41CF_9C72_430F_2902_90C8);

const VIRTUAL_METRIC_PENALTY: u64 = 100_000;

fn ensure_com() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
}

// ----------------------------------------------------------------------------------------
// Audio (Core Audio + IPolicyConfig)
// ----------------------------------------------------------------------------------------

pub fn set_master_volume(percent: u8) -> OsResult<()> {
    ensure_com();
    let scalar = (percent.min(100) as f32) / 100.0;
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| OsError::Api {
                context: "MMDeviceEnumerator",
                message: e.to_string(),
            })?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|e| OsError::Api {
                context: "GetDefaultAudioEndpoint",
                message: e.to_string(),
            })?;
        let volume: IAudioEndpointVolume =
            device.Activate(CLSCTX_ALL, None).map_err(|e| OsError::Api {
                context: "IAudioEndpointVolume",
                message: e.to_string(),
            })?;
        volume
            .SetMasterVolumeLevelScalar(scalar, std::ptr::null())
            .map_err(|e| OsError::Api {
                context: "SetMasterVolumeLevelScalar",
                message: e.to_string(),
            })?;
        if percent > 0 {
            let _ = volume.SetMute(false, std::ptr::null());
        }
    }
    Ok(())
}

pub fn set_master_mute(muted: bool) -> OsResult<()> {
    ensure_com();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| OsError::Api {
                context: "MMDeviceEnumerator",
                message: e.to_string(),
            })?;
        let device = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .map_err(|e| OsError::Api {
                context: "GetDefaultAudioEndpoint",
                message: e.to_string(),
            })?;
        let volume: IAudioEndpointVolume =
            device.Activate(CLSCTX_ALL, None).map_err(|e| OsError::Api {
                context: "IAudioEndpointVolume",
                message: e.to_string(),
            })?;
        volume
            .SetMute(muted, std::ptr::null())
            .map_err(|e| OsError::Api {
                context: "SetMute",
                message: e.to_string(),
            })?;
    }
    Ok(())
}

pub fn list_audio_outputs() -> Vec<AudioOutputDevice> {
    ensure_com();
    let mut out = Vec::new();
    unsafe {
        let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(
            &MMDeviceEnumerator,
            None,
            CLSCTX_ALL,
        ) else {
            return out;
        };
        let default_id = enumerator
            .GetDefaultAudioEndpoint(eRender, eConsole)
            .ok()
            .and_then(|d| read_device_id(&d));
        let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return out;
        };
        let count = collection.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(device) = collection.Item(i) else {
                continue;
            };
            let Some(id) = read_device_id(&device) else {
                continue;
            };
            let name = device
                .OpenPropertyStore(STGM_READ)
                .ok()
                .and_then(|store| store.GetValue(&PKEY_DEVICE_FRIENDLY_NAME).ok())
                .map(|v| v.to_string())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| "Saída de áudio".to_string());
            let is_default = default_id.as_deref() == Some(id.as_str());
            out.push(AudioOutputDevice {
                id,
                name,
                is_default,
            });
        }
    }
    out.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.cmp(&b.name)));
    out
}

unsafe fn read_device_id(device: &windows::Win32::Media::Audio::IMMDevice) -> Option<String> {
    let raw = unsafe { device.GetId() }.ok()?;
    let s = unsafe { raw.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(raw.0.cast())) };
    s.filter(|id| !id.is_empty())
}

#[repr(C)]
struct PolicyConfigVtbl {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(this: *mut c_void) -> u32,
    _slots: [usize; 10], // slots 3..=12
    set_default_endpoint: unsafe extern "system" fn(
        this: *mut c_void,
        wsz_device_id: PCWSTR,
        role: i32,
    ) -> HRESULT,
}

#[repr(C)]
struct PolicyConfigRaw {
    vtbl: *const PolicyConfigVtbl,
}

/// Switches the default Windows audio playback endpoint across Console, Multimedia and
/// Communications roles using the standard `IPolicyConfig` COM interface.
pub fn set_default_audio_output(device_id: &str) -> OsResult<()> {
    ensure_com();
    let wide_id = HSTRING::from(device_id);
    unsafe {
        let unk: IUnknown =
            CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL).map_err(|e| {
                OsError::Api {
                    context: "CoCreateInstance(CPolicyConfigClient)",
                    message: e.to_string(),
                }
            })?;
        let mut raw: *mut c_void = std::ptr::null_mut();
        unk.query(&IID_IPOLICY_CONFIG, &mut raw)
            .ok()
            .map_err(|e| OsError::Api {
                context: "QueryInterface(IPolicyConfig)",
                message: e.to_string(),
            })?;
        if raw.is_null() {
            return Err(OsError::Api {
                context: "IPolicyConfig",
                message: "null interface pointer".into(),
            });
        }
        let cfg = raw as *mut PolicyConfigRaw;
        let vtbl = (*cfg).vtbl;
        let set_fn = (*vtbl).set_default_endpoint;
        let mut last_err = None;
        for role in [eConsole.0, eMultimedia.0, eCommunications.0] {
            let hr = set_fn(raw, PCWSTR(wide_id.as_ptr()), role);
            if hr.is_err() {
                last_err = Some(hr);
            }
        }
        ((*vtbl).release)(raw);
        if let Some(hr) = last_err {
            return Err(OsError::Api {
                context: "IPolicyConfig::SetDefaultEndpoint",
                message: format!("HRESULT {:#010x}", hr.0 as u32),
            });
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------
// Network & Wi-Fi (WLAN API + IP Helper)
// ----------------------------------------------------------------------------------------

struct WlanGuard(HANDLE);

impl WlanGuard {
    fn open() -> Option<Self> {
        let mut negotiated = 0u32;
        let mut handle = HANDLE::default();
        let rc = unsafe { WlanOpenHandle(2, None, &mut negotiated, &mut handle) };
        (rc == 0).then_some(Self(handle))
    }
}

impl Drop for WlanGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = WlanCloseHandle(self.0, None);
        }
    }
}

fn ssid_to_string(len: u32, bytes: &[u8; 32]) -> String {
    let n = (len as usize).min(bytes.len());
    String::from_utf8_lossy(&bytes[..n]).trim().to_string()
}

fn primary_adapter_name() -> Option<String> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    let mut buf: Vec<u64> = Vec::new();
    for _ in 0..4 {
        buf.resize((size as usize).div_ceil(8).max(1), 0);
        let rc = unsafe {
            GetAdaptersAddresses(
                0,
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
            return None;
        }
        let mut best: Option<(u64, String)> = None;
        let mut cur = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !cur.is_null() {
            let adapter = unsafe { &*cur };
            cur = adapter.Next;
            if adapter.OperStatus != IfOperStatusUp || adapter.FirstGatewayAddress.is_null() {
                continue;
            }
            if matches!(adapter.IfType, IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_TUNNEL) {
                continue;
            }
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
            let friendly = unsafe { adapter.FriendlyName.to_string() }.unwrap_or_default();
            if best.as_ref().is_none_or(|(r, _)| rank < *r) {
                best = Some((
                    rank,
                    if friendly.is_empty() {
                        if adapter.IfType == IF_TYPE_IEEE80211 {
                            "Wi-Fi".to_string()
                        } else {
                            "Ethernet".to_string()
                        }
                    } else {
                        friendly
                    },
                ));
            }
        }
        return best.map(|(_, name)| name);
    }
    None
}

pub fn query_network_details(status: NetworkStatus, trigger_scan: bool) -> NetworkDetails {
    let mut details = NetworkDetails {
        status,
        active_name: primary_adapter_name(),
        has_wifi_adapter: false,
        wifi_networks: Vec::new(),
        wifi_access: WifiListAccess::Available,
    };
    let Some(wlan) = WlanGuard::open() else {
        return details;
    };
    unsafe {
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(wlan.0, None, &mut list) != 0 || list.is_null() {
            return details;
        }
        let count = (*list).dwNumberOfItems as usize;
        details.has_wifi_adapter = count > 0;
        let first = std::ptr::addr_of!((*list).InterfaceInfo) as *const WLAN_INTERFACE_INFO;
        let mut by_ssid: HashMap<String, WifiNetwork> = HashMap::new();
        // With several adapters, one that can list networks is enough.
        let mut listed = false;

        for i in 0..count {
            let info = &*first.add(i);
            let guid = info.InterfaceGuid;
            if trigger_scan {
                let _ = WlanScan(wlan.0, &guid, None, None, None);
            }
            if info.isState == wlan_interface_state_connected {
                let mut size = 0u32;
                let mut data: *mut c_void = std::ptr::null_mut();
                if WlanQueryInterface(
                    wlan.0,
                    &guid,
                    wlan_intf_opcode_current_connection,
                    None,
                    &mut size,
                    &mut data,
                    None,
                ) == 0
                    && !data.is_null()
                {
                    if size as usize >= std::mem::size_of::<WLAN_CONNECTION_ATTRIBUTES>() {
                        let attrs = &*(data as *const WLAN_CONNECTION_ATTRIBUTES);
                        let ssid = ssid_to_string(
                            attrs.wlanAssociationAttributes.dot11Ssid.uSSIDLength,
                            &attrs.wlanAssociationAttributes.dot11Ssid.ucSSID,
                        );
                        if !ssid.is_empty() && matches!(status, NetworkStatus::Wifi { .. }) {
                            details.active_name = Some(ssid);
                        }
                    }
                    WlanFreeMemory(data);
                }
            }
            let mut avail: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
            let rc = WlanGetAvailableNetworkList(wlan.0, &guid, 0, None, &mut avail);
            if rc != 0 && !listed {
                tracing::debug!("WlanGetAvailableNetworkList failed: {rc:#x}");
                details.wifi_access = WifiListAccess::from_wlan_code(rc);
            }
            if rc == 0 && !avail.is_null() {
                listed = true;
                details.wifi_access = WifiListAccess::Available;
                let net_count = (*avail).dwNumberOfItems as usize;
                let net_first =
                    std::ptr::addr_of!((*avail).Network) as *const WLAN_AVAILABLE_NETWORK;
                for j in 0..net_count {
                    let net = &*net_first.add(j);
                    let ssid = ssid_to_string(net.dot11Ssid.uSSIDLength, &net.dot11Ssid.ucSSID);
                    if ssid.is_empty() {
                        continue;
                    }
                    let signal_percent = net.wlanSignalQuality.min(100) as u8;
                    let connected = (net.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED) != 0;
                    let has_profile = (net.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE) != 0;
                    let secured = net.bSecurityEnabled.as_bool();
                    let entry = WifiNetwork {
                        ssid: ssid.clone(),
                        signal_percent,
                        secured,
                        connected,
                        has_profile,
                    };
                    by_ssid
                        .entry(ssid)
                        .and_modify(|existing| {
                            existing.connected |= entry.connected;
                            existing.has_profile |= entry.has_profile;
                            if entry.signal_percent > existing.signal_percent {
                                existing.signal_percent = entry.signal_percent;
                            }
                        })
                        .or_insert(entry);
                }
                WlanFreeMemory(avail as *const c_void);
            }
        }
        WlanFreeMemory(list as *const c_void);

        let mut networks: Vec<WifiNetwork> = by_ssid.into_values().collect();
        networks.sort_by(|a, b| {
            b.connected
                .cmp(&a.connected)
                .then_with(|| b.has_profile.cmp(&a.has_profile))
                .then_with(|| b.signal_percent.cmp(&a.signal_percent))
                .then_with(|| a.ssid.cmp(&b.ssid))
        });
        networks.truncate(7);
        details.wifi_networks = networks;
    }
    details
}

/// Connects to `ssid` using its saved Windows profile; returns `Ok(false)` when no saved profile
/// exists (the caller then opens `ms-settings:network-wifi` so the user can enter a password).
pub fn connect_wifi_saved(ssid: &str) -> OsResult<bool> {
    let Some(wlan) = WlanGuard::open() else {
        return Ok(false);
    };
    unsafe {
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(wlan.0, None, &mut list) != 0 || list.is_null() {
            return Ok(false);
        }
        let count = (*list).dwNumberOfItems as usize;
        let first = std::ptr::addr_of!((*list).InterfaceInfo) as *const WLAN_INTERFACE_INFO;
        let mut target: Option<(GUID, String)> = None;
        let mut already_connected = false;

        for i in 0..count {
            let info = &*first.add(i);
            let mut avail: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
            if WlanGetAvailableNetworkList(wlan.0, &info.InterfaceGuid, 0, None, &mut avail) == 0
                && !avail.is_null()
            {
                let net_count = (*avail).dwNumberOfItems as usize;
                let net_first =
                    std::ptr::addr_of!((*avail).Network) as *const WLAN_AVAILABLE_NETWORK;
                for j in 0..net_count {
                    let net = &*net_first.add(j);
                    let net_ssid =
                        ssid_to_string(net.dot11Ssid.uSSIDLength, &net.dot11Ssid.ucSSID);
                    let has_profile = (net.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE) != 0;
                    if net_ssid == ssid && (net.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED) != 0 {
                        // Connecting again would drop the current connection first.
                        already_connected = true;
                        break;
                    }
                    if net_ssid == ssid && has_profile {
                        let end = net
                            .strProfileName
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(net.strProfileName.len());
                        let profile = String::from_utf16_lossy(&net.strProfileName[..end]);
                        if !profile.is_empty() {
                            target = Some((info.InterfaceGuid, profile));
                            break;
                        }
                    }
                }
                WlanFreeMemory(avail as *const c_void);
            }
            if target.is_some() || already_connected {
                break;
            }
        }
        WlanFreeMemory(list as *const c_void);

        if already_connected {
            return Ok(true);
        }
        let Some((guid, profile)) = target else {
            return Ok(false);
        };
        let profile_w = HSTRING::from(profile);
        let params = WLAN_CONNECTION_PARAMETERS {
            wlanConnectionMode: wlan_connection_mode_profile,
            strProfile: PCWSTR(profile_w.as_ptr()),
            pDot11Ssid: std::ptr::null_mut(),
            pDesiredBssidList: std::ptr::null_mut(),
            dot11BssType: DOT11_BSS_TYPE(dot11_BSS_type_any.0),
            dwFlags: 0,
        };
        let rc = WlanConnect(wlan.0, &guid, &params, None);
        if rc != 0 {
            return Err(OsError::Api {
                context: "WlanConnect",
                message: format!("error code {rc}"),
            });
        }
    }
    Ok(true)
}

pub fn disconnect_wifi() -> OsResult<()> {
    let Some(wlan) = WlanGuard::open() else {
        return Ok(());
    };
    unsafe {
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(wlan.0, None, &mut list) != 0 || list.is_null() {
            return Ok(());
        }
        let count = (*list).dwNumberOfItems as usize;
        let first = std::ptr::addr_of!((*list).InterfaceInfo) as *const WLAN_INTERFACE_INFO;
        for i in 0..count {
            let info = &*first.add(i);
            if info.isState == wlan_interface_state_connected {
                let _ = WlanDisconnect(wlan.0, &info.InterfaceGuid, None);
            }
        }
        WlanFreeMemory(list as *const c_void);
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------
// Power & Battery (powrprof.dll)
// ----------------------------------------------------------------------------------------

fn format_guid(g: &GUID) -> String {
    format!("{g:?}")
}

fn parse_guid(s: &str) -> Option<GUID> {
    GUID::try_from(s).ok()
}

pub fn query_power_details(status: PowerStatus) -> PowerDetails {
    let remaining_secs = unsafe {
        let mut sps = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut sps).is_ok()
            && !status.charging
            && sps.BatteryLifeTime != u32::MAX
            && sps.BatteryLifeTime > 0
        {
            Some(sps.BatteryLifeTime)
        } else {
            None
        }
    };
    PowerDetails {
        status,
        remaining_secs,
        plans: list_power_plans(),
    }
}

pub fn list_power_plans() -> Vec<PowerPlan> {
    let mut plans = Vec::new();
    unsafe {
        let mut active_ptr: *mut GUID = std::ptr::null_mut();
        let active_guid = if PowerGetActiveScheme(None, &mut active_ptr).is_ok()
            && !active_ptr.is_null()
        {
            let g = *active_ptr;
            let _ = LocalFree(Some(HLOCAL(active_ptr.cast())));
            Some(g)
        } else {
            None
        };

        let mut index = 0u32;
        loop {
            let mut guid = GUID::default();
            let mut size = std::mem::size_of::<GUID>() as u32;
            let rc = PowerEnumerate(
                None,
                None,
                None,
                ACCESS_SCHEME,
                index,
                Some((&mut guid as *mut GUID).cast()),
                &mut size,
            );
            if rc == ERROR_NO_MORE_ITEMS {
                break;
            }
            if rc.is_err() {
                break;
            }
            let name = read_power_plan_name(&guid).unwrap_or_else(|| "Plano de energia".into());
            plans.push(PowerPlan {
                id: format_guid(&guid),
                name,
                active: active_guid == Some(guid),
            });
            index += 1;
        }
    }
    plans
}

unsafe fn read_power_plan_name(guid: &GUID) -> Option<String> {
    let mut size = 0u32;
    let _ = unsafe { PowerReadFriendlyName(None, Some(guid), None, None, None, &mut size) };
    if size < 2 {
        return None;
    }
    let mut bytes = vec![0u8; size as usize];
    let rc = unsafe {
        PowerReadFriendlyName(
            None,
            Some(guid),
            None,
            None,
            Some(bytes.as_mut_ptr()),
            &mut size,
        )
    };
    if rc.is_err() {
        return None;
    }
    let u16s: Vec<u16> = bytes[..(size as usize).min(bytes.len())]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let end = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
    let name = String::from_utf16_lossy(&u16s[..end]).trim().to_string();
    (!name.is_empty()).then_some(name)
}

pub fn set_power_plan(plan_id: &str) -> OsResult<()> {
    let guid = parse_guid(plan_id).ok_or_else(|| OsError::Api {
        context: "PowerSetActiveScheme",
        message: format!("invalid power plan GUID '{plan_id}'"),
    })?;
    let rc = unsafe { PowerSetActiveScheme(None, Some(&guid)) };
    if rc.is_err() {
        return Err(OsError::Api {
            context: "PowerSetActiveScheme",
            message: format!("error {:?}", rc),
        });
    }
    Ok(())
}
