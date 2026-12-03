//! sistema.cpp + radios.cpp: o que as páginas do Ajustes leem e mudam no Windows. Só APIs públicas, exceto
//! IPolicyConfig (trocar o dispositivo de som padrão), a mesma interface que o próprio Windows usa.
#![allow(dead_code, non_snake_case)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::Mutex;

use comum::windows::core::*;
use comum::windows::Devices::Radios as wdr;
use comum::windows::Foundation::TypedEventHandler;
use comum::windows::Win32::Devices::Bluetooth::*;
use comum::windows::Win32::Devices::Display::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Printing::*;
use comum::windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use comum::windows::Win32::Media::Audio::*;
use comum::windows::Win32::NetworkManagement::IpHelper::*;
use comum::windows::Win32::NetworkManagement::NetManagement::*;
use comum::windows::Win32::NetworkManagement::WiFi::*;
use comum::windows::Win32::Networking::WinSock::{AF_INET, AF_UNSPEC, SOCKADDR_IN};
use comum::windows::Win32::Security::Authentication::Identity::{GetUserNameExW, NameDisplay};
use comum::windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use comum::windows::Win32::Security::*;
use comum::windows::Win32::Storage::FileSystem::*;

use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use comum::windows::Win32::System::Power::*;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::System::SystemInformation::*;
use comum::windows::Win32::System::Threading::*;
use comum::windows::Win32::System::WindowsProgramming::GetUserNameW;
use comum::windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use comum::windows::Win32::UI::Shell::*;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::{find_window, from_w, pc, w, wz};

fn reg_str(root: HKEY, key: &str, name: &str) -> String {
    let mut buf = [0u16; 512];
    let mut cb = (buf.len() * 2) as u32;
    let (k, n) = (wz(key), wz(name));
    unsafe {
        if RegGetValueW(root, pc(&k), pc(&n), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(buf.as_mut_ptr() as *mut c_void), Some(&mut cb)).is_err() {
            return String::new();
        }
    }
    from_w(&buf)
}
fn reg_dword(root: HKEY, key: &str, name: &str, def: u32) -> u32 {
    let (mut v, mut cb) = (def, 4u32);
    let (k, n) = (wz(key), wz(name));
    unsafe {
        let _ = RegGetValueW(root, pc(&k), pc(&n), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut c_void), Some(&mut cb));
    }
    v
}
fn reg_set_sz(root: HKEY, key: &str, name: &str, v: &str) {
    let (k, n, d) = (wz(key), wz(name), wz(v));
    unsafe {
        let _ = RegSetKeyValueW(root, pc(&k), pc(&n), REG_SZ.0, Some(d.as_ptr() as *const c_void), (d.len() * 2) as u32);
    }
}
/// espaços repetidos viram um (nome do processador)
fn trim(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ================= Som
#[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: IUnknown {
    fn GetMixFormat(&self, a: PCWSTR, b: *mut *mut c_void) -> HRESULT;
    fn GetDeviceFormat(&self, a: PCWSTR, b: i32, c: *mut *mut c_void) -> HRESULT;
    fn ResetDeviceFormat(&self, a: PCWSTR) -> HRESULT;
    fn SetDeviceFormat(&self, a: PCWSTR, b: *mut c_void, c: *mut c_void) -> HRESULT;
    fn GetProcessingPeriod(&self, a: PCWSTR, b: i32, c: *mut i64, d: *mut i64) -> HRESULT;
    fn SetProcessingPeriod(&self, a: PCWSTR, b: *mut i64) -> HRESULT;
    fn GetShareMode(&self, a: PCWSTR, b: *mut c_void) -> HRESULT;
    fn SetShareMode(&self, a: PCWSTR, b: *mut c_void) -> HRESULT;
    fn GetPropertyValue(&self, a: PCWSTR, b: *const c_void, c: *mut c_void) -> HRESULT;
    fn SetPropertyValue(&self, a: PCWSTR, b: *const c_void, c: *mut c_void) -> HRESULT;
    fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    fn SetEndpointVisibility(&self, a: PCWSTR, b: i32) -> HRESULT;
}
const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

fn enumerator() -> Option<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() }
}
fn endpoint_volume(flow: EDataFlow) -> Option<IAudioEndpointVolume> {
    unsafe {
        let d = enumerator()?.GetDefaultAudioEndpoint(flow, eConsole).ok()?;
        d.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()
    }
}
pub fn volume() -> f32 {
    endpoint_volume(eRender).and_then(|v| unsafe { v.GetMasterVolumeLevelScalar().ok() }).unwrap_or(0.0)
}
pub fn set_volume(f: f32) {
    if let Some(v) = endpoint_volume(eRender) {
        unsafe {
            let _ = v.SetMasterVolumeLevelScalar(f.clamp(0.0, 1.0), std::ptr::null());
            if f > 0.0 {
                let _ = v.SetMute(false, std::ptr::null());
            }
        }
    }
}
pub fn muted() -> bool {
    endpoint_volume(eRender).and_then(|v| unsafe { v.GetMute().ok() }).map(|b| b.as_bool()).unwrap_or(false)
}
pub fn set_muted(m: bool) {
    if let Some(v) = endpoint_volume(eRender) {
        unsafe {
            let _ = v.SetMute(m, std::ptr::null());
        }
    }
}
pub fn input_volume() -> f32 {
    endpoint_volume(eCapture).and_then(|v| unsafe { v.GetMasterVolumeLevelScalar().ok() }).unwrap_or(-1.0)
}
pub fn set_input_volume(f: f32) {
    if let Some(v) = endpoint_volume(eCapture) {
        unsafe {
            let _ = v.SetMasterVolumeLevelScalar(f.clamp(0.0, 1.0), std::ptr::null());
        }
    }
}
#[derive(Clone)]
pub struct AudioDev {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}
pub fn audio_devices(output: bool) -> Vec<AudioDev> {
    let mut r = Vec::new();
    let Some(e) = enumerator() else { return r };
    let flow = if output { eRender } else { eCapture };
    unsafe {
        let def = e.GetDefaultAudioEndpoint(flow, eConsole).ok().and_then(|d| d.GetId().ok()).map(|p| {
            let s = from_w(p.as_wide());
            CoTaskMemFree(Some(p.0 as *const c_void));
            s
        });
        let Ok(col) = e.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else { return r };
        for i in 0..col.GetCount().unwrap_or(0) {
            let Ok(d) = col.Item(i) else { continue };
            let Ok(idp) = d.GetId() else { continue };
            let id = from_w(idp.as_wide());
            CoTaskMemFree(Some(idp.0 as *const c_void));
            let mut name = String::new();
            if let Ok(ps) = d.OpenPropertyStore(STGM_READ) {
                let ps: IPropertyStore = ps;
                if let Ok(pv) = ps.GetValue(&comum::windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName) {
                    name = pv.to_string();

                }
            }
            r.push(AudioDev { is_default: def.as_deref() == Some(id.as_str()), id, name });
        }
    }
    r
}
pub fn set_default_audio(id: &str) -> bool {
    unsafe {
        let Ok(pcfg) = CoCreateInstance::<_, IPolicyConfig>(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL) else { return false };
        let i = wz(id);
        let ok = pcfg.SetDefaultEndpoint(pc(&i), eConsole).is_ok();
        let _ = pcfg.SetDefaultEndpoint(pc(&i), eMultimedia);
        let _ = pcfg.SetDefaultEndpoint(pc(&i), eCommunications);
        ok
    }
}

// ================= Wi-Fi
#[derive(Clone)]
pub struct WifiNet {
    pub ssid: String,
    pub signal: i32,
    pub secure: bool,
    pub known: bool,
    pub connected: bool,
}
static WLAN: Mutex<isize> = Mutex::new(0);
fn wlan() -> HANDLE {
    let mut g = WLAN.lock().unwrap();
    if *g == 0 {
        let (mut ver, mut h) = (0u32, HANDLE::default());
        if unsafe { WlanOpenHandle(2, None, &mut ver, &mut h) } == 0 {
            *g = h.0 as isize;
        }
    }
    HANDLE(*g as *mut c_void)
}
fn wlan_if() -> Option<GUID> {
    let h = wlan();
    if h.0.is_null() {
        return None;
    }
    unsafe {
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) != 0 || list.is_null() {
            return None;
        }
        let r = if (*list).dwNumberOfItems > 0 { Some((*list).InterfaceInfo[0].InterfaceGuid) } else { None };
        WlanFreeMemory(list as *const c_void);
        r
    }
}
fn ssid_text(s: &DOT11_SSID) -> String {
    String::from_utf8_lossy(&s.ucSSID[..(s.uSSIDLength as usize).min(32)]).to_string()
}
fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}
static WIFI_INFO: Mutex<Option<(HashMap<String, i32>, HashMap<String, String>)>> = Mutex::new(None);
pub fn wifi_present() -> bool {
    wlan_if().is_some()
}
pub fn wifi_current() -> String {
    let Some(g) = wlan_if() else { return String::new() };
    unsafe {
        let (mut sz, mut ca, mut t) = (0u32, std::ptr::null_mut::<c_void>(), WLAN_OPCODE_VALUE_TYPE::default());
        if WlanQueryInterface(wlan(), &g, wlan_intf_opcode_current_connection, None, &mut sz, &mut ca, Some(&mut t)) != 0 || ca.is_null() {
            return String::new();
        }
        let a = &*(ca as *const WLAN_CONNECTION_ATTRIBUTES);
        let s = if a.isState == wlan_interface_state_connected { ssid_text(&a.wlanAssociationAttributes.dot11Ssid) } else { String::new() };
        WlanFreeMemory(ca);
        s
    }
}
static LAST_SCAN: AtomicU32 = AtomicU32::new(0);
pub fn wifi_networks() -> Vec<WifiNet> {
    let mut r: Vec<WifiNet> = Vec::new();
    let Some(g) = wlan_if() else { return r };
    unsafe {
        let now = GetTickCount();
        if now.wrapping_sub(LAST_SCAN.load(Ordering::Relaxed)) > 8000 {
            LAST_SCAN.store(now, Ordering::Relaxed);
            let _ = WlanScan(wlan(), &g, None, None, None); // o resultado chega na próxima leitura
        }
        let mut list: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
        if WlanGetAvailableNetworkList(wlan(), &g, 0, None, &mut list) != 0 || list.is_null() {
            return r;
        }
        let mut info = WIFI_INFO.lock().unwrap();
        let (auth, prof) = info.get_or_insert_with(|| (HashMap::new(), HashMap::new()));
        let n = (*list).dwNumberOfItems as usize;
        let base = (*list).Network.as_ptr();
        for i in 0..n {
            let nw = &*base.add(i);
            let ssid = ssid_text(&nw.dot11Ssid);
            if ssid.is_empty() {
                continue;
            }
            let connected = nw.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0;
            let known = nw.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0;
            if known {
                prof.insert(ssid.clone(), from_w(&nw.strProfileName));
            }
            auth.insert(ssid.clone(), nw.dot11DefaultAuthAlgorithm.0);
            if let Some(it) = r.iter_mut().find(|x| x.ssid == ssid) {
                // a mesma rede aparece com e sem perfil: junta
                it.connected |= connected;
                it.known |= known;
                it.signal = it.signal.max(nw.wlanSignalQuality as i32);
                continue;
            }
            r.push(WifiNet { ssid, signal: nw.wlanSignalQuality as i32, secure: nw.bSecurityEnabled.as_bool(), known, connected });
        }
        WlanFreeMemory(list as *const c_void);
    }
    r.sort_by(|a, b| b.signal.cmp(&a.signal));
    r
}
pub fn wifi_connect(ssid: &str, password: &str, secure: bool) -> bool {
    let Some(g) = wlan_if() else { return false };
    let (auth, prof) = WIFI_INFO.lock().unwrap().clone().unwrap_or_default();
    let profile = match prof.get(ssid) {
        Some(p) if password.is_empty() => p.clone(),
        _ => {
            let a = auth.get(ssid).copied().unwrap_or(DOT11_AUTH_ALGO_RSNA_PSK.0);
            let au = if !secure {
                "open"
            } else if a == DOT11_AUTH_ALGO_WPA3_SAE.0 {
                "WPA3SAE"
            } else if a == DOT11_AUTH_ALGO_WPA_PSK.0 {
                "WPAPSK"
            } else {
                "WPA2PSK"
            };
            let enc = if secure { "AES" } else { "none" };
            let mut x = format!("<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\"><name>{0}</name><SSIDConfig><SSID><name>{0}</name></SSID></SSIDConfig><connectionType>ESS</connectionType><connectionMode>auto</connectionMode><MSM><security><authEncryption><authentication>{au}</authentication><encryption>{enc}</encryption><useOneX>false</useOneX></authEncryption>", xml_escape(ssid));
            if secure {
                x += &format!("<sharedKey><keyType>passPhrase</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>", xml_escape(password));
            }
            x += "</security></MSM></WLANProfile>";
            let xw = wz(&x);
            let mut reason = 0u32;
            if unsafe { WlanSetProfile(wlan(), &g, 0, pc(&xw), PCWSTR::null(), true, None, &mut reason) } != 0 {
                return false;
            }
            ssid.to_string()
        }
    };
    let pw = wz(&profile);
    let p = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: wlan_connection_mode_profile, strProfile: pc(&pw), dot11BssType: dot11_BSS_type_infrastructure, ..Default::default() };
    unsafe { WlanConnect(wlan(), &g, &p, None) == 0 }
}
pub fn wifi_disconnect() {
    if let Some(g) = wlan_if() {
        unsafe {
            let _ = WlanDisconnect(wlan(), &g, None);
        }
    }
}

// ================= Rádios (Windows.Devices.Radios): Wi-Fi e Bluetooth ligados/desligados
pub const RADIO_WIFI: usize = 0;
pub const RADIO_BT: usize = 1;
static RSTATE: [AtomicI32; 2] = [AtomicI32::new(-2), AtomicI32::new(-2)];
static RSTARTED: AtomicBool = AtomicBool::new(false);
static RADIOS: Mutex<[Option<wdr::Radio>; 2]> = Mutex::new([None, None]);
fn radios_load() {
    let r = (|| -> Result<()> {
        let _ = wdr::Radio::RequestAccessAsync()?.get();
        let all = wdr::Radio::GetRadiosAsync()?.get()?;
        let mut found = [false; 2];
        for r in all {
            let k = match r.Kind()? {
                wdr::RadioKind::WiFi => 0,
                wdr::RadioKind::Bluetooth => 1,
                _ => continue,
            };
            if RADIOS.lock().unwrap()[k].is_some() {
                continue;
            }
            RSTATE[k].store((r.State()? == wdr::RadioState::On) as i32, Ordering::Relaxed);
            found[k] = true;
            let _ = r.StateChanged(&TypedEventHandler::new(move |s: &Option<wdr::Radio>, _| {
                if let Some(s) = s {
                    RSTATE[k].store((s.State()? == wdr::RadioState::On) as i32, Ordering::Relaxed);
                }
                crate::rebuild();
                Ok(())
            }));
            RADIOS.lock().unwrap()[k] = Some(r);
        }
        for k in 0..2 {
            if !found[k] {
                RSTATE[k].store(-1, Ordering::Relaxed);
            }
        }
        Ok(())
    })();
    if r.is_err() {
        RSTATE[0].store(-1, Ordering::Relaxed);
        RSTATE[1].store(-1, Ordering::Relaxed);
    }
    crate::rebuild();
}
/// 1 ligado, 0 desligado, -1 não existe (ainda carregando: -2)
pub fn radio_state(r: usize) -> i32 {
    if !RSTARTED.swap(true, Ordering::Relaxed) {
        std::thread::spawn(|| {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            radios_load();
        });
    }
    RSTATE[r].load(Ordering::Relaxed)
}
pub fn set_radio(which: usize, on: bool) {
    RSTATE[which].store(on as i32, Ordering::Relaxed); // a chave já muda; o evento confirma
    std::thread::spawn(move || {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let Some(r) = RADIOS.lock().unwrap()[which].clone() else { return };
        if let Ok(op) = r.SetStateAsync(if on { wdr::RadioState::On } else { wdr::RadioState::Off }) {
            let _ = op.get();
        }
        if let Ok(s) = r.State() {
            RSTATE[which].store((s == wdr::RadioState::On) as i32, Ordering::Relaxed);
        }
        crate::rebuild();
    });
}

// ================= Bluetooth
#[derive(Clone)]
pub struct BtDev {
    /// endereço Bluetooth (comum::bluetooth::conectar)
    pub addr: u64,
    pub name: String,
    pub connected: bool,
    pub cls: u32,
}
pub fn bluetooth_devices() -> Vec<BtDev> {
    let mut r = Vec::new();
    unsafe {
        let sp = BLUETOOTH_DEVICE_SEARCH_PARAMS { dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32, fReturnAuthenticated: TRUE, fReturnRemembered: TRUE, fReturnConnected: TRUE, ..Default::default() };
        let mut di = BLUETOOTH_DEVICE_INFO { dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32, ..Default::default() };
        let Ok(f) = BluetoothFindFirstDevice(&sp, &mut di) else { return r };
        loop {
            if di.fRemembered.as_bool() || di.fAuthenticated.as_bool() {
                r.push(BtDev { addr: di.Address.Anonymous.ullLong, name: from_w(&di.szName), connected: di.fConnected.as_bool(), cls: di.ulClassofDevice });
            }
            di.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
            if BluetoothFindNextDevice(f, &mut di).is_err() {
                break;
            }
        }
        let _ = BluetoothFindDeviceClose(f);
    }
    r.sort_by(|a, b| b.connected.cmp(&a.connected));
    r
}

// ================= Rede
#[derive(Clone)]
pub struct NetIf {
    pub name: String,
    pub kind: String,
    pub ip: String,
    pub up: bool,
}
pub fn interfaces() -> Vec<NetIf> {
    let mut r = Vec::new();
    let mut sz = 32u32 * 1024;
    let mut buf = vec![0u8; sz as usize];
    let fl = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    unsafe {
        let mut e = GetAdaptersAddresses(AF_UNSPEC.0 as u32, fl, None, Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH), &mut sz);
        if e == ERROR_BUFFER_OVERFLOW.0 {
            buf = vec![0u8; sz as usize];
            e = GetAdaptersAddresses(AF_UNSPEC.0 as u32, fl, None, Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH), &mut sz);
        }
        if e != 0 {
            return r;
        }
        let mut a = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
        while !a.is_null() {
            let ad = &*a;
            a = ad.Next;
            if ad.IfType != 6 && ad.IfType != 71 {
                continue; // IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211
            }
            let desc = if ad.Description.is_null() { String::new() } else { ad.Description.to_string().unwrap_or_default() };
            if ["Virtual", "Hyper-V", "Bluetooth", "VPN", "TAP", "WAN Miniport"].iter().any(|x| desc.contains(x)) {
                continue;
            }
            let name = if ad.FriendlyName.is_null() { desc.clone() } else { ad.FriendlyName.to_string().unwrap_or(desc.clone()) };
            let mut ip = String::new();
            let mut u = ad.FirstUnicastAddress;
            while !u.is_null() {
                let ua = &*u;
                u = ua.Next;
                let sa = ua.Address.lpSockaddr;
                if sa.is_null() || (*sa).sa_family != AF_INET {
                    continue;
                }
                let b = (*(sa as *const SOCKADDR_IN)).sin_addr.S_un.S_un_b;
                ip = format!("{}.{}.{}.{}", b.s_b1, b.s_b2, b.s_b3, b.s_b4);
                break;
            }
            r.push(NetIf { name, kind: if ad.IfType == 71 { "Wi\u{2011}Fi".into() } else { "Ethernet".into() }, up: ad.OperStatus == comum::windows::Win32::NetworkManagement::Ndis::IfOperStatusUp, ip });
        }
    }
    r.sort_by(|x, y| y.up.cmp(&x.up));
    r
}

// ================= Energia
const SUB_VIDEO: GUID = GUID::from_u128(0x7516b95f_f776_4464_8c53_06167f40cc99);
const VIDEO_OFF: GUID = GUID::from_u128(0x3c0bc021_c8a8_4e07_a973_6b14cbcb2b7e);
const SUB_SLEEP: GUID = GUID::from_u128(0x238c9fa8_0aad_41ed_83f4_97be242c8f20);
const SLEEP_IDLE: GUID = GUID::from_u128(0x29f6c1db_86da_48c5_9fdb_f2b67b1f44da);
const MODE_SAVER: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const MODE_PERF: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);
/// issue #508: a página Bateria lia o plano de energia (serviço de energia do Windows) a cada desenho, três vezes, e
/// um botão animando desenha 60 vezes por segundo: a página travava. As leituras valem 2 s; gravar limpa
static ENERGIA_CACHE: Mutex<Vec<(String, i32, u32)>> = Mutex::new(Vec::new());
fn energia_lida(chave: &str, f: impl FnOnce() -> i32) -> i32 {
    let agora = unsafe { GetTickCount() };
    if let Some(v) = ENERGIA_CACHE.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|x| x.0 == chave && agora.wrapping_sub(x.2) < 2000).map(|x| x.1) {
        return v;
    }
    let v = f();
    let mut c = ENERGIA_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    c.retain(|x| x.0 != chave);
    c.push((chave.to_string(), v, agora));
    v
}
fn energia_mudou() {
    ENERGIA_CACHE.lock().unwrap_or_else(|e| e.into_inner()).clear();
}
fn read_power(sub: &GUID, set: &GUID) -> i32 {
    energia_lida(&format!("{sub:?}{set:?}"), || read_power_agora(sub, set))
}
fn read_power_agora(sub: &GUID, set: &GUID) -> i32 {
    unsafe {
        let mut scheme: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut scheme).is_err() {
            return 0;
        }
        let mut v = 0u32;
        let _ = PowerReadACValueIndex(None, Some(scheme), Some(sub), Some(set), &mut v);
        let _ = LocalFree(HLOCAL(scheme as *mut c_void));
        (v / 60) as i32
    }
}
fn write_power(sub: &GUID, set: &GUID, minutes: i32) {
    energia_mudou();
    unsafe {
        let mut scheme: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut scheme).is_err() {
            return;
        }
        let _ = PowerWriteACValueIndex(None, scheme, Some(sub), Some(set), (minutes * 60) as u32);
        let _ = PowerWriteDCValueIndex(None, scheme, Some(sub), Some(set), (minutes * 60) as u32);
        let _ = PowerSetActiveScheme(None, Some(scheme)); // aplica
        let _ = LocalFree(HLOCAL(scheme as *mut c_void));
    }
}
fn powrprof(nome: &str) -> Option<unsafe extern "system" fn() -> isize> {
    unsafe {
        let m = LoadLibraryW(w!("powrprof.dll")).ok()?;
        let n = format!("{nome}\0");
        GetProcAddress(m, PCSTR(n.as_ptr()))
    }
}
/// 0 economia, 1 equilibrado, 2 desempenho
pub fn power_mode() -> i32 {
    energia_lida("modo", power_mode_agora)
}
fn power_mode_agora() -> i32 {
    let Some(f) = powrprof("PowerGetEffectiveOverlayScheme") else { return 1 };
    let get: unsafe extern "system" fn(*mut GUID) -> u32 = unsafe { std::mem::transmute(f) };
    let mut g = GUID::zeroed();
    if unsafe { get(&mut g) } != 0 {
        return 1;
    }
    if g == MODE_SAVER {
        0
    } else if g == MODE_PERF {
        2
    } else {
        1
    }
}
pub fn set_power_mode(m: i32) {
    energia_mudou();
    if let Some(f) = powrprof("PowerSetActiveOverlayScheme") {
        let set: unsafe extern "system" fn(GUID) -> u32 = unsafe { std::mem::transmute(f) };
        unsafe {
            set(match m {
                0 => MODE_SAVER,
                2 => MODE_PERF,
                _ => GUID::zeroed(),
            });
        }
    }
}
pub fn display_off_minutes() -> i32 {
    read_power(&SUB_VIDEO, &VIDEO_OFF)
}
pub fn set_display_off_minutes(m: i32) {
    write_power(&SUB_VIDEO, &VIDEO_OFF, m)
}
pub fn sleep_minutes() -> i32 {
    read_power(&SUB_SLEEP, &SLEEP_IDLE)
}
pub fn set_sleep_minutes(m: i32) {
    write_power(&SUB_SLEEP, &SLEEP_IDLE, m)
}
pub fn has_battery() -> Option<(i32, bool)> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe {
        if GetSystemPowerStatus(&mut s).is_err() || s.BatteryFlag & 128 != 0 || s.BatteryFlag == 255 {
            return None;
        }
    }
    Some((s.BatteryLifePercent as i32, s.BatteryFlag & 8 != 0))
}

// ================= Telas (brilho por DDC/CI: lento, em segundo plano)
static BRIGHT: AtomicI32 = AtomicI32::new(-2000); // milésimos; -2000 = ainda não lido, -1000 = não aceita
static BRIGHT_WANT: AtomicI32 = AtomicI32::new(-1);
static BRIGHT_BUSY: AtomicBool = AtomicBool::new(false);
fn with_monitor(f: impl FnOnce(HANDLE)) {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut n = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(mon, &mut n).is_err() || n == 0 {
            return;
        }
        let mut pm = vec![PHYSICAL_MONITOR::default(); n as usize];
        if GetPhysicalMonitorsFromHMONITOR(mon, &mut pm).is_err() {
            return;
        }
        f(pm[0].hPhysicalMonitor);
        let _ = DestroyPhysicalMonitors(&pm);
    }
}
/// -1 se o monitor não aceita (DDC/CI)
pub fn brightness() -> f32 {
    if BRIGHT.load(Ordering::Relaxed) == -2000 {
        BRIGHT.store(-1000, Ordering::Relaxed);
        std::thread::spawn(|| {
            with_monitor(|h| unsafe {
                let (mut mn, mut cur, mut mx) = (0u32, 0u32, 100u32);
                if GetMonitorBrightness(h, &mut mn, &mut cur, &mut mx) != 0 && mx > mn {
                    BRIGHT.store(((cur - mn) as f32 / (mx - mn) as f32 * 1000.0) as i32, Ordering::Relaxed);
                }
            });
            if BRIGHT.load(Ordering::Relaxed) >= 0 {
                crate::rebuild();
            }
        });
    }
    let b = BRIGHT.load(Ordering::Relaxed);
    if b < 0 {
        -1.0
    } else {
        b as f32 / 1000.0
    }
}
pub fn set_brightness(v: f32) {
    let v = v.clamp(0.0, 1.0);
    BRIGHT.store((v * 1000.0) as i32, Ordering::Relaxed);
    BRIGHT_WANT.store((v * 1000.0) as i32, Ordering::Relaxed);
    if !BRIGHT_BUSY.swap(true, Ordering::Relaxed) {
        std::thread::spawn(|| {
            loop {
                let v = BRIGHT_WANT.swap(-1, Ordering::Relaxed);
                if v < 0 {
                    break;
                }
                with_monitor(|h| unsafe {
                    let (mut mn, mut cur, mut mx) = (0u32, 0u32, 100u32);
                    if GetMonitorBrightness(h, &mut mn, &mut cur, &mut mx) != 0 {
                        SetMonitorBrightness(h, mn + ((v as f32 / 1000.0) * (mx - mn) as f32).round() as u32);
                    }
                });
            }
            BRIGHT_BUSY.store(false, Ordering::Relaxed);
        });
    }
}
#[derive(Clone, Copy, PartialEq)]
pub struct Mode {
    pub w: i32,
    pub h: i32,
}
fn devmode() -> DEVMODEW {
    DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() }
}
pub fn resolutions() -> Vec<Mode> {
    let mut r: Vec<Mode> = Vec::new();
    let mut dm = devmode();
    let mut i = 0;
    while unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_DISPLAY_SETTINGS_MODE(i), &mut dm) }.as_bool() {
        i += 1;
        if dm.dmBitsPerPel != 32 {
            continue;
        }
        let m = Mode { w: dm.dmPelsWidth as i32, h: dm.dmPelsHeight as i32 };
        if m.w < 1024 || r.contains(&m) {
            continue;
        }
        r.push(m);
    }
    r.sort_by(|a, b| if a.w != b.w { b.w.cmp(&a.w) } else { b.h.cmp(&a.h) });
    r
}
fn current_dm() -> DEVMODEW {
    let mut dm = devmode();
    unsafe {
        let _ = EnumDisplaySettingsW(PCWSTR::null(), ENUM_CURRENT_SETTINGS, &mut dm);
    }
    dm
}
pub fn current_resolution() -> Mode {
    let dm = current_dm();
    Mode { w: dm.dmPelsWidth as i32, h: dm.dmPelsHeight as i32 }
}
pub fn set_resolution(m: Mode) -> bool {
    let mut dm = current_dm();
    dm.dmPelsWidth = m.w as u32;
    dm.dmPelsHeight = m.h as u32;
    dm.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT;
    unsafe { ChangeDisplaySettingsExW(PCWSTR::null(), Some(&dm), None, CDS_UPDATEREGISTRY, None) == DISP_CHANGE_SUCCESSFUL }
}
pub fn refresh_rate() -> i32 {
    current_dm().dmDisplayFrequency as i32
}
pub fn refresh_rates() -> Vec<i32> {
    let cur = current_resolution();
    let mut r = Vec::new();
    let mut dm = devmode();
    let mut i = 0;
    while unsafe { EnumDisplaySettingsW(PCWSTR::null(), ENUM_DISPLAY_SETTINGS_MODE(i), &mut dm) }.as_bool() {
        i += 1;
        let f = dm.dmDisplayFrequency as i32;
        if dm.dmPelsWidth as i32 == cur.w && dm.dmPelsHeight as i32 == cur.h && dm.dmBitsPerPel == 32 && f > 1 && !r.contains(&f) {
            r.push(f);
        }
    }
    r.sort_by(|a, b| b.cmp(a));
    r
}
pub fn set_refresh_rate(hz: i32) -> bool {
    let mut dm = current_dm();
    dm.dmDisplayFrequency = hz as u32;
    dm.dmFields = DM_DISPLAYFREQUENCY;
    unsafe { ChangeDisplaySettingsExW(PCWSTR::null(), Some(&dm), None, CDS_UPDATEREGISTRY, None) == DISP_CHANGE_SUCCESSFUL }
}
pub fn scale_factor() -> f32 {
    unsafe { comum::windows::Win32::UI::HiDpi::GetDpiForSystem() as f32 / 96.0 }
}

// ================= Imagem de fundo
fn desktop_wallpaper() -> Option<IDesktopWallpaper> {
    unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL).ok() }
}
pub fn wallpaper() -> String {
    let Some(dw) = desktop_wallpaper() else {
        // sem o Explorador (Shell com explorer=0) a interface não existe: o registro tem o mesmo caminho
        return reg_str(HKEY_CURRENT_USER, "Control Panel\\Desktop", "WallPaper");
    };
    unsafe {
        let Ok(mon) = dw.GetMonitorDevicePathAt(0) else { return String::new() };
        let r = dw.GetWallpaper(PCWSTR(mon.0)).map(|p| {
            let s = from_w(p.as_wide());
            CoTaskMemFree(Some(p.0 as *const c_void));
            s
        });
        CoTaskMemFree(Some(mon.0 as *const c_void));
        r.unwrap_or_default()
    }
}
// ---- papel de parede por monitor (pedido no Discord, 04/12/2026)
// Com mais de um monitor, a página Papel de Parede tem "Aplicar em": Todos os monitores (o de sempre) ou um monitor só.
// Um monitor só: o Windows recebe pelo IDesktopWallpaper::SetWallpaper(id do monitor) e a mesa do Shell (que desenha o
// papel ela mesma) lê %APPDATA%\Shell\papel-monitores.txt, uma linha por monitor: "\\.\DISPLAYn|l,t,r,b|caminho".
// O arquivo leva TODOS os monitores (os outros com o papel que tinham), porque o registro (WallPaper) passa a ter o
// último escolhido e não serve mais de papel "geral". "Todos os monitores" apaga o arquivo e volta ao de antes.
#[derive(Clone)]
pub struct MonPapel {
    pub device: String, // \\.\DISPLAYn
    pub nome: String,   // nome do monitor (DeviceString)
    pub r: RECT,
    pub primary: bool,
}
/// 0 = todos os monitores; n = o n-ésimo de wall_monitors() (1 em diante)
pub static WALL_ALVO: AtomicI32 = AtomicI32::new(0);
pub fn wall_monitors() -> Vec<MonPapel> {
    unsafe extern "system" fn cb(hm: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut Vec<MonPapel>);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hm, &mut mi as *mut _ as *mut MONITORINFO).as_bool() {
            let device = from_w(&mi.szDevice);
            let mut dd = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
            let nome = if EnumDisplayDevicesW(PCWSTR(mi.szDevice.as_ptr()), 0, &mut dd, 0).as_bool() && dd.DeviceString[0] != 0 { from_w(&dd.DeviceString) } else { String::new() };
            v.push(MonPapel { device, nome, r: mi.monitorInfo.rcMonitor, primary: mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0 });
        }
        TRUE
    }
    let mut v: Vec<MonPapel> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cb), LPARAM(&mut v as *mut _ as isize));
    }
    // o principal primeiro, depois da esquerda para a direita (a ordem que o usuário vê em Telas)
    v.sort_by_key(|m| (!m.primary, m.r.left, m.r.top));
    v
}
fn papel_mon_file() -> std::path::PathBuf {
    comum::data_path("papel-monitores.txt")
}
/// as linhas do papel-monitores.txt: (device, rect, caminho)
pub fn papel_monitores() -> Vec<(String, RECT, String)> {
    let Ok(t) = std::fs::read_to_string(papel_mon_file()) else { return Vec::new() };
    t.lines()
        .filter_map(|l| {
            let mut it = l.trim_start_matches('\u{feff}').splitn(3, '|');
            let (d, r, p) = (it.next()?, it.next()?, it.next()?);
            let n: Vec<i32> = r.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            (n.len() == 4 && !p.is_empty()).then(|| (d.to_string(), RECT { left: n[0], top: n[1], right: n[2], bottom: n[3] }, p.to_string()))
        })
        .collect()
}
fn papel_de(m: &MonPapel, lista: &[(String, RECT, String)]) -> Option<String> {
    lista.iter().find(|(d, _, _)| d.eq_ignore_ascii_case(&m.device)).or_else(|| lista.iter().find(|(_, r, _)| *r == m.r)).map(|x| x.2.clone())
}
/// o id do IDesktopWallpaper do monitor com este retângulo
fn dw_monitor_id(dw: &IDesktopWallpaper, r: &RECT) -> Option<Vec<u16>> {
    unsafe {
        let n = dw.GetMonitorDevicePathCount().ok()?;
        for i in 0..n {
            let Ok(id) = dw.GetMonitorDevicePathAt(i) else { continue };
            let s: Vec<u16> = id.as_wide().iter().copied().chain(std::iter::once(0)).collect();
            CoTaskMemFree(Some(id.0 as *const c_void));
            if dw.GetMonitorRECT(PCWSTR(s.as_ptr())).is_ok_and(|mr| mr == *r) {
                return Some(s);
            }
        }
    }
    None
}
/// o papel de parede que o alvo escolhido mostra (todos = o geral de sempre)
pub fn wallpaper_alvo() -> String {
    let alvo = WALL_ALVO.load(Ordering::Relaxed);
    if alvo > 0 {
        let mons = wall_monitors();
        if let Some(m) = mons.get(alvo as usize - 1) {
            if let Some(p) = papel_de(m, &papel_monitores()) {
                return p;
            }
        }
    }
    wallpaper()
}
fn set_wallpaper_monitor(p: &str, idx: usize) -> bool {
    let mons = wall_monitors();
    let Some(alvo) = mons.get(idx) else { return false };
    let lista = papel_monitores();
    let geral = wallpaper();
    let mut out = String::new();
    for m in &mons {
        let cam = if m.device == alvo.device { p.to_string() } else { papel_de(m, &lista).unwrap_or_else(|| geral.clone()) };
        out += &format!("{}|{},{},{},{}|{}\r\n", m.device, m.r.left, m.r.top, m.r.right, m.r.bottom, cam);
    }
    let _ = std::fs::write(papel_mon_file(), out);
    let pw = wz(p);
    unsafe {
        let ok = match desktop_wallpaper() {
            Some(dw) => match dw_monitor_id(&dw, &alvo.r) {
                Some(id) => dw.SetWallpaper(PCWSTR(id.as_ptr()), pc(&pw)).is_ok(),
                None => false,
            },
            None => true, // sem o Explorador só a mesa do Shell mostra o papel: o arquivo basta
        };
        // avisa o Shell: ele relê o arquivo (o 'PAPL' com o papel geral só força a recarga, os monitores do arquivo
        // têm o papel deles)
        if let Some(sh) = find_window("ShellMensagens") {
            let gw = wz(&geral);
            let cd = comum::windows::Win32::System::DataExchange::COPYDATASTRUCT { dwData: 0x4C504150, cbData: (gw.len() * 2) as u32, lpData: gw.as_ptr() as *mut c_void };
            let mut r = 0usize;
            SendMessageTimeoutW(sh, WM_COPYDATA, WPARAM(0), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 300, Some(&mut r));
        }
        ok
    }
}
pub fn set_wallpaper(p: &str) -> bool {
    let alvo = WALL_ALVO.load(Ordering::Relaxed);
    if alvo > 0 && wall_monitors().len() > 1 {
        return set_wallpaper_monitor(p, alvo as usize - 1);
    }
    // todos os monitores: o papel por monitor deixa de valer
    let _ = std::fs::remove_file(papel_mon_file());
    // avisa o Shell primeiro: a área de trabalho dele mostra o novo na hora (o Explorador demora para gravar)
    let pw = wz(p);
    unsafe {
        if let Some(sh) = find_window("ShellMensagens") {
            let cd = comum::windows::Win32::System::DataExchange::COPYDATASTRUCT { dwData: 0x4C504150, cbData: (pw.len() * 2) as u32, lpData: pw.as_ptr() as *mut c_void };
            let mut r = 0usize;
            SendMessageTimeoutW(sh, WM_COPYDATA, WPARAM(0), LPARAM(&cd as *const _ as isize), SMTO_ABORTIFHUNG, 300, Some(&mut r));
        }
        match desktop_wallpaper() {
            Some(dw) => dw.SetWallpaper(PCWSTR::null(), pc(&pw)).is_ok(),
            None => SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(pw.as_ptr() as *mut c_void), SPIF_UPDATEINIFILE | SPIF_SENDWININICHANGE).is_ok(),
        }
    }
}
/// DESKTOP_WALLPAPER_POSITION (sem o Explorador: lido do registro)
pub fn wallpaper_fit() -> i32 {
    if let Some(dw) = desktop_wallpaper() {
        return unsafe { dw.GetPosition().map(|p| p.0).unwrap_or(DWPOS_FILL.0) };
    }
    let style: i32 = reg_str(HKEY_CURRENT_USER, "Control Panel\\Desktop", "WallpaperStyle").trim().parse().unwrap_or(10);
    let tile: i32 = reg_str(HKEY_CURRENT_USER, "Control Panel\\Desktop", "TileWallpaper").trim().parse().unwrap_or(0);
    match style {
        0 => {
            if tile != 0 {
                DWPOS_TILE.0
            } else {
                DWPOS_CENTER.0
            }
        }
        2 => DWPOS_STRETCH.0,
        6 => DWPOS_FIT.0,
        22 => DWPOS_SPAN.0,
        _ => DWPOS_FILL.0,
    }
}
pub fn set_wallpaper_fit(pos: i32) {
    if let Some(dw) = desktop_wallpaper() {
        unsafe {
            let _ = dw.SetPosition(DESKTOP_WALLPAPER_POSITION(pos));
        }
        return;
    }
    let (style, tile) = match DESKTOP_WALLPAPER_POSITION(pos) {
        DWPOS_CENTER => ("0", "0"),
        DWPOS_TILE => ("0", "1"),
        DWPOS_STRETCH => ("2", "0"),
        DWPOS_FIT => ("6", "0"),
        DWPOS_SPAN => ("22", "0"),
        _ => ("10", "0"),
    };
    reg_set_sz(HKEY_CURRENT_USER, "Control Panel\\Desktop", "WallpaperStyle", style);
    reg_set_sz(HKEY_CURRENT_USER, "Control Panel\\Desktop", "TileWallpaper", tile);
    let cur = wz(&wallpaper()); // reaplica para avisar (a mesa do Shell relê o registro)
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(cur.as_ptr() as *mut c_void), SPIF_UPDATEINIFILE | SPIF_SENDWININICHANGE);
    }
}
fn scan_wall(dir: &std::path::Path, depth: i32, r: &mut Vec<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if r.len() >= 120 {
            return;
        }
        let p = e.path();
        let Ok(md) = e.metadata() else { continue };
        if md.is_dir() {
            if depth > 0 {
                scan_wall(&p, depth - 1, r);
            }
            continue;
        }
        let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        if ["jpg", "jpeg", "png"].contains(&ext.as_str()) && md.len() > 100 * 1024 {
            r.push(p.to_string_lossy().to_string());
        }
    }
}
pub fn wallpaper_choices() -> Vec<String> {
    let mut r = Vec::new();
    // só pastas de papel de parede (não as fotos e capturas de tela da pasta Imagens) e a do fundo atual
    let cur = wallpaper();
    if let Some(d) = std::path::Path::new(&cur).parent() {
        if !cur.is_empty() {
            scan_wall(d, 0, &mut r);
        }
    }
    if let Some(pics) = known_folder(&FOLDERID_Pictures) {
        if let Ok(rd) = std::fs::read_dir(&pics) {
            for e in rd.flatten() {
                if !e.path().is_dir() {
                    continue;
                }
                let n = e.file_name().to_string_lossy().to_lowercase();
                if ["wallpaper", "papel", "papéis", "fundo", "background"].iter().any(|k| n.contains(k)) {
                    scan_wall(&e.path(), 1, &mut r);
                }
            }
        }
    }
    r.sort();
    r.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    let mut win = [0u16; 260];
    let n = unsafe { GetWindowsDirectoryW(Some(&mut win)) } as usize;
    scan_wall(&std::path::Path::new(&String::from_utf16_lossy(&win[..n])).join("Web\\Wallpaper"), 1, &mut r);
    r
}
pub fn known_folder(id: &GUID) -> Option<String> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = from_w(p.as_wide());
        CoTaskMemFree(Some(p.0 as *const c_void));
        Some(s)
    }
}

// ================= Sobre
#[derive(Clone, Default)]
pub struct Info {
    pub computer: String,
    pub cpu: String,
    pub gpu: String,
    pub windows: String,
    pub build: String,
    pub model: String,
    pub ram: String,
    pub user: String,
    pub full_name: String,
}
static INFO: std::sync::OnceLock<Info> = std::sync::OnceLock::new();
pub fn about() -> &'static Info {
    INFO.get_or_init(|| {
        let mut i = Info::default();
        unsafe {
            let mut buf = [0u16; 256];
            let mut n = 256u32;
            if GetComputerNameExW(ComputerNameDnsHostname, PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
                i.computer = from_w(&buf);
            }
            i.cpu = trim(&reg_str(HKEY_LOCAL_MACHINE, "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0", "ProcessorNameString"));
            let mut dd = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
            let mut k = 0;
            while EnumDisplayDevicesW(PCWSTR::null(), k, &mut dd, 0).as_bool() {
                k += 1;
                if dd.StateFlags & DISPLAY_DEVICE_PRIMARY_DEVICE != 0 {
                    i.gpu = from_w(&dd.DeviceString);
                    break;
                }
            }
            let mut kb = 0u64;
            if GetPhysicallyInstalledSystemMemory(&mut kb).is_ok() {
                i.ram = format!("{} GB", (kb + 512 * 1024) / (1024 * 1024));
            }
            let cv = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
            let mut product = reg_str(HKEY_LOCAL_MACHINE, cv, "ProductName");
            let build: i32 = reg_str(HKEY_LOCAL_MACHINE, cv, "CurrentBuild").trim().parse().unwrap_or(0);
            if build >= 22000 && product.starts_with("Windows 10") {
                product.replace_range(0..10, "Windows 11"); // o registro ainda diz 10
            }
            i.windows = format!("{product} {}", reg_str(HKEY_LOCAL_MACHINE, cv, "DisplayVersion"));
            i.build = format!("{build}.{}", reg_dword(HKEY_LOCAL_MACHINE, cv, "UBR", 0));
            let bios = "HARDWARE\\DESCRIPTION\\System\\BIOS";
            let (mut maker, mut model) = (reg_str(HKEY_LOCAL_MACHINE, bios, "SystemManufacturer"), reg_str(HKEY_LOCAL_MACHINE, bios, "SystemProductName"));
            if model.is_empty() || model.contains("System Product") || model.contains("To be filled") {
                maker = reg_str(HKEY_LOCAL_MACHINE, bios, "BaseBoardManufacturer");
                model = reg_str(HKEY_LOCAL_MACHINE, bios, "BaseBoardProduct");
            }
            i.model = trim(&format!("{maker} {model}"));
            let mut n = 256u32;
            if GetUserNameW(PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
                i.user = from_w(&buf);
            }
            let mut n = 256u32;
            buf = [0u16; 256];
            i.full_name = if GetUserNameExW(NameDisplay, PWSTR(buf.as_mut_ptr()), &mut n).as_bool() && buf[0] != 0 { from_w(&buf) } else { i.user.clone() };
        }
        i
    })
}
#[derive(Clone)]
pub struct Disk {
    pub root: String,
    pub label: String,
    pub total: u64,
    pub free: u64,
}
pub fn disks() -> Vec<Disk> {
    let mut r = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for k in 0..26 {
        if mask & (1 << k) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + k as u8) as char);
        let rw = wz(&root);
        unsafe {
            if GetDriveTypeW(pc(&rw)) != 3 {
                continue; // DRIVE_FIXED
            }
            let (mut fr, mut tot) = (0u64, 0u64);
            if GetDiskFreeSpaceExW(pc(&rw), Some(&mut fr), Some(&mut tot), None).is_err() {
                continue;
            }
            let mut label = [0u16; 260];
            let _ = GetVolumeInformationW(pc(&rw), Some(&mut label), None, None, None, None);
            r.push(Disk { root, label: from_w(&label), total: tot, free: fr });
        }
    }
    r
}

// ================= Itens de início (HKCU Run + StartupApproved, como no Gerenciador de Tarefas)
const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APPROVED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
#[derive(Clone)]
pub struct Startup {
    pub name: String,
    pub command: String,
    pub enabled: bool,
}
/// issue #508: cada linha de Itens de Início relia a lista inteira do Registro a cada desenho (o botão animando
/// desenha 60 vezes por segundo): a lista vale 2 s, e ligar/desligar muda a guardada na hora
static INICIO_CACHE: Mutex<Option<(Vec<Startup>, u32)>> = Mutex::new(None);
pub fn startup_items() -> Vec<Startup> {
    let agora = unsafe { GetTickCount() };
    if let Some((v, at)) = INICIO_CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        if agora.wrapping_sub(*at) < 2000 {
            return v.clone();
        }
    }
    let v = startup_items_agora();
    *INICIO_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some((v.clone(), agora));
    v
}
fn startup_items_agora() -> Vec<Startup> {
    let mut r = Vec::new();
    unsafe {
        let mut k = HKEY::default();
        let rk = wz(RUN);
        if RegOpenKeyExW(HKEY_CURRENT_USER, pc(&rk), 0, KEY_READ, &mut k).is_err() {
            return r;
        }
        let ap = wz(APPROVED);
        for i in 0.. {
            let mut name = [0u16; 256];
            let mut data = vec![0u8; 16384];
            let (mut nn, mut cb, mut ty) = (256u32, data.len() as u32, 0u32);
            let e = RegEnumValueW(k, i, PWSTR(name.as_mut_ptr()), &mut nn, None, Some(&mut ty), Some(data.as_mut_ptr()), Some(&mut cb));
            if e == ERROR_NO_MORE_ITEMS {
                break;
            }
            // valor grande demais ou nome longo: pula só ele (antes a lista parava ali)
            if e.is_err() || cb as usize > data.len() {
                if i > 4096 {
                    break;
                }
                continue;
            }
            if ty != REG_SZ.0 && ty != REG_EXPAND_SZ.0 {
                continue;
            }
            let cmd: Vec<u16> = data[..cb as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let mut s = Startup { name: String::from_utf16_lossy(&name[..nn as usize]), command: from_w(&cmd), enabled: true };
            let mut st = [0u8; 12];
            let mut sc = 12u32;
            if RegGetValueW(HKEY_CURRENT_USER, pc(&ap), PCWSTR(name.as_ptr()), RRF_RT_REG_BINARY, None, Some(st.as_mut_ptr() as *mut c_void), Some(&mut sc)).is_ok() && sc >= 1 {
                s.enabled = st[0] & 1 == 0;
            }
            r.push(s);
        }
        let _ = RegCloseKey(k);
    }
    r.sort_by_key(|s| s.name.to_lowercase());
    r
}
pub fn set_startup_enabled(name: &str, on: bool) {
    if let Some((v, _)) = INICIO_CACHE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        if let Some(x) = v.iter_mut().find(|x| x.name == name) {
            x.enabled = on;
        }
    }
    let mut st = [0u8; 12];
    st[0] = if on { 2 } else { 3 };
    unsafe {
        if !on {
            let ft = GetSystemTimeAsFileTime();
            st[4..8].copy_from_slice(&ft.dwLowDateTime.to_le_bytes());
            st[8..12].copy_from_slice(&ft.dwHighDateTime.to_le_bytes());
        }
        let mut k = HKEY::default();
        let ap = wz(APPROVED);
        if RegCreateKeyExW(HKEY_CURRENT_USER, pc(&ap), 0, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut k, None).is_err() {
            return;
        }
        let n = wz(name);
        let _ = RegSetValueExW(k, pc(&n), 0, REG_BINARY, Some(&st));
        let _ = RegCloseKey(k);
    }
}

// ================= Aparência
const PERSONALIZE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
/// 0 claro, 1 escuro
pub fn theme() -> i32 {
    if reg_dword(HKEY_CURRENT_USER, PERSONALIZE, "AppsUseLightTheme", 1) != 0 {
        0
    } else {
        1
    }
}
pub fn set_theme(t: i32) {
    let light: u32 = (t == 0) as u32;
    unsafe {
        let mut k = HKEY::default();
        let p = wz(PERSONALIZE);
        if RegOpenKeyExW(HKEY_CURRENT_USER, pc(&p), 0, KEY_SET_VALUE, &mut k).is_err() {
            return;
        }
        let _ = RegSetValueExW(k, w!("AppsUseLightTheme"), 0, REG_DWORD, Some(&light.to_le_bytes()));
        let _ = RegSetValueExW(k, w!("SystemUsesLightTheme"), 0, REG_DWORD, Some(&light.to_le_bytes()));
        let _ = RegCloseKey(k);
    }
    std::thread::spawn(|| unsafe {
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(w!("ImmersiveColorSet").as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
    });
}

// ================= Teclado, mouse, janelas
fn spi_get<T: Default>(a: SYSTEM_PARAMETERS_INFO_ACTION) -> T {
    let mut v = T::default();
    unsafe {
        let _ = SystemParametersInfoW(a, 0, Some(&mut v as *mut T as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
    v
}
fn spi_set(a: SYSTEM_PARAMETERS_INFO_ACTION, ui: u32, pv: Option<*mut c_void>) {
    unsafe {
        let _ = SystemParametersInfoW(a, ui, pv, SPIF_UPDATEINIFILE | SPIF_SENDWININICHANGE);
    }
}
pub fn key_repeat() -> i32 {
    spi_get::<u32>(SPI_GETKEYBOARDSPEED) as i32
}
pub fn set_key_repeat(v: i32) {
    spi_set(SPI_SETKEYBOARDSPEED, v.clamp(0, 31) as u32, None)
}
pub fn key_delay() -> i32 {
    spi_get::<i32>(SPI_GETKEYBOARDDELAY)
}
pub fn set_key_delay(v: i32) {
    spi_set(SPI_SETKEYBOARDDELAY, v.clamp(0, 3) as u32, None)
}
pub fn mouse_speed() -> i32 {
    spi_get::<i32>(SPI_GETMOUSESPEED)
}
pub fn set_mouse_speed(v: i32) {
    spi_set(SPI_SETMOUSESPEED, 0, Some(v.clamp(1, 20) as isize as *mut c_void))
}
pub fn double_click_ms() -> i32 {
    unsafe { comum::windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() as i32 }
}
pub fn set_double_click_ms(ms: i32) {
    spi_set(SPI_SETDOUBLECLICKTIME, ms.clamp(200, 900) as u32, None)
}
pub fn buttons_swapped() -> bool {
    unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 }
}
pub fn set_buttons_swapped(s: bool) {
    spi_set(SPI_SETMOUSEBUTTONSWAP, s as u32, None)
}
pub fn wheel_lines() -> i32 {
    spi_get::<u32>(SPI_GETWHEELSCROLLLINES) as i32
}
pub fn set_wheel_lines(n: i32) {
    spi_set(SPI_SETWHEELSCROLLLINES, n.clamp(1, 20) as u32, None)
}
/// o valor gravado (com o Shell rodando o do momento fica desligado: quem encaixa é o Shell, ver src\shell\encaixe.cpp)
pub fn snap_enabled() -> bool {
    !reg_str(HKEY_CURRENT_USER, "Control Panel\\Desktop", "WindowArrangementActive").starts_with('0')
}
pub fn set_snap_enabled(on: bool) {
    spi_set(SYSTEM_PARAMETERS_INFO_ACTION(0x0083), on as u32, None);
    if on && find_window("ShellMensagens").is_some() {
        unsafe {
            let _ = SystemParametersInfoW(SYSTEM_PARAMETERS_INFO_ACTION(0x0083), 0, None, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); // gravado ligado; na sessão o Shell encaixa
        }
    }
}

// ================= Usuários e impressoras
pub fn local_users() -> Vec<String> {
    let mut r = Vec::new();
    unsafe {
        let mut buf: *mut u8 = std::ptr::null_mut();
        let (mut read, mut total) = (0u32, 0u32);
        if NetUserEnum(PCWSTR::null(), 1, FILTER_NORMAL_ACCOUNT, &mut buf, u32::MAX, &mut read, &mut total, None) == 0 && !buf.is_null() {
            let u = std::slice::from_raw_parts(buf as *const USER_INFO_1, read as usize);
            for x in u {
                if x.usri1_flags.0 & UF_ACCOUNTDISABLE.0 == 0 {
                    r.push(x.usri1_name.to_string().unwrap_or_default());
                }
            }
            NetApiBufferFree(Some(buf as *const c_void));
        }
    }
    r
}
pub fn printers() -> Vec<String> {
    let mut r = Vec::new();
    unsafe {
        let (mut need, mut n) = (0u32, 0u32);
        let _ = EnumPrintersW(PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS, PCWSTR::null(), 4, None, &mut need, &mut n);
        if need == 0 {
            return r;
        }
        let mut buf = vec![0u8; need as usize];
        if EnumPrintersW(PRINTER_ENUM_LOCAL | PRINTER_ENUM_CONNECTIONS, PCWSTR::null(), 4, Some(&mut buf), &mut need, &mut n).is_err() {
            return r;
        }
        let p = std::slice::from_raw_parts(buf.as_ptr() as *const PRINTER_INFO_4W, n as usize);
        for x in p {
            r.push(x.pPrinterName.to_string().unwrap_or_default());
        }
    }
    r
}
pub fn default_printer() -> String {
    let mut buf = [0u16; 512];
    let mut n = 512u32;
    unsafe {
        if GetDefaultPrinterW(PWSTR(buf.as_mut_ptr()), &mut n).as_bool() {
            from_w(&buf)
        } else {
            String::new()
        }
    }
}
pub fn set_printer_default(name: &str) {
    let n = wz(name);
    unsafe {
        let _ = SetDefaultPrinterW(pc(&n));
    }
}
/// o caminho da foto da conta (vazio se não houver)
pub fn account_picture_path() -> &'static str {
    static P: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    P.get_or_init(|| unsafe {
        let mut tok = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).is_err() {
            return String::new();
        }
        let mut buf = [0u8; 256];
        let mut n = 0u32;
        let mut path = String::new();
        if GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as *mut c_void), 256, &mut n).is_ok() {
            let tu = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut sid = PWSTR::null();
            if ConvertSidToStringSidW(tu.User.Sid, &mut sid).is_ok() {
                let key = format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AccountPicture\\Users\\{}", sid.to_string().unwrap_or_default());
                for img in ["Image448", "Image240", "Image192", "Image208"] {
                    let p = reg_str(HKEY_LOCAL_MACHINE, &key, img);
                    if !p.is_empty() && std::path::Path::new(&p).exists() {
                        path = p;
                        break;
                    }
                }
                let _ = LocalFree(HLOCAL(sid.0 as *mut c_void));
            }
        }
        let _ = CloseHandle(tok);
        path
    })
}
#[allow(unused)]
fn _uso() {
    let _ = w("");
}
