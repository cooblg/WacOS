//! Conectar e desconectar um dispositivo Bluetooth já emparelhado com um clique, como no Mac (o nome na Central de
//! Controle e nos Ajustes do Sistema). Antes o clique só abria os ajustes do Windows.
//!
//! Fones, caixas de som e headsets (A2DP/HFP): o pedido que o próprio driver de áudio Bluetooth do Windows atende,
//! KSPROPSETID_BtAudio com KSPROPERTY_ONESHOT_RECONNECT / KSPROPERTY_ONESHOT_DISCONNECT, enviado ao filtro KS de cada
//! perfil de áudio do aparelho (o mesmo caminho do botão Conectar dos ajustes do Windows; sem administrador). O filtro é
//! achado pelo endpoint de áudio (também os desconectados) cujo id do outro lado do conector traz o endereço Bluetooth.
//! Mouse, teclado e controle não têm esse pedido (ligam sozinhos quando o aparelho liga): `conectar` devolve false e
//! quem chamou abre os ajustes do Windows, como antes.

use windows::core::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::*;
use windows::Win32::System::Com::*;

// {7FA06C40-B8F6-4C7E-8556-E8C33A12E54D}
const KSPROPSETID_BTAUDIO: GUID = GUID::from_values(0x7fa06c40, 0xb8f6, 0x4c7e, [0x85, 0x56, 0xe8, 0xc3, 0x3a, 0x12, 0xe5, 0x4d]);
const KSPROPERTY_ONESHOT_RECONNECT: u32 = 0;
const KSPROPERTY_ONESHOT_DISCONNECT: u32 = 1;

/// os filtros KS de áudio do aparelho com esse endereço (um por perfil: A2DP, Hands-Free)
unsafe fn filtros(en: &IMMDeviceEnumerator, endereco: u64) -> Vec<IMMDevice> {
    let addr = format!("{:012x}", endereco & 0xFFFF_FFFF_FFFF);
    let mut ids: Vec<String> = Vec::new();
    let mut out = Vec::new();
    let Ok(col) = en.EnumAudioEndpoints(eAll, DEVICE_STATE(DEVICE_STATE_ACTIVE.0 | DEVICE_STATE_UNPLUGGED.0)) else { return out };
    let n = col.GetCount().unwrap_or(0);
    for i in 0..n {
        let Ok(dev) = col.Item(i) else { continue };
        let Ok(topo) = dev.Activate::<IDeviceTopology>(CLSCTX_ALL, None) else { continue };
        let Ok(conn) = topo.GetConnector(0) else { continue };
        let Ok(p) = conn.GetDeviceIdConnectedTo() else { continue };
        let id = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        // \\?\BTHENUM#{0000110b-...}_VID&...#7&...&0&<endereço>_C00000000#...  (A2DP; o Hands-Free usa bthhfenum)
        let l = id.to_lowercase();
        if !l.contains(&addr) || ids.contains(&l) {
            continue;
        }
        ids.push(l);
        if let Ok(f) = en.GetDevice(&HSTRING::from(id.as_str())) {
            out.push(f);
        }
    }
    out
}

/// true = é um aparelho de áudio e o pedido foi aceito (a conexão em si leva alguns segundos)
pub fn conectar(endereco: u64, ligar: bool) -> bool {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return false };
        let mut ok = false;
        for f in filtros(&en, endereco) {
            let Ok(ks) = f.Activate::<IKsControl>(CLSCTX_ALL, None) else { continue };
            let prop = KSIDENTIFIER {
                Anonymous: KSIDENTIFIER_0 {
                    Anonymous: KSIDENTIFIER_0_0 {
                        Set: KSPROPSETID_BTAUDIO,
                        Id: if ligar { KSPROPERTY_ONESHOT_RECONNECT } else { KSPROPERTY_ONESHOT_DISCONNECT },
                        Flags: KSPROPERTY_TYPE_GET,
                    },
                },
            };
            let mut ret = 0u32;
            if ks.KsProperty(&prop, std::mem::size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut ret).is_ok() {
                ok = true;
            }
        }
        ok
    }
}

/// é um aparelho de áudio (tem filtro de áudio Bluetooth): o clique conecta/desconecta em vez de abrir os ajustes
pub fn eh_audio(endereco: u64) -> bool {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return false };
        !filtros(&en, endereco).is_empty()
    }
}

/// um aparelho emparelhado: endereço, nome e se está conectado agora
#[derive(Clone)]
pub struct Pareado {
    pub endereco: u64,
    pub nome: String,
    pub conectado: bool,
}
/// os aparelhos emparelhados, lidos na hora (rápido: só a lista do Windows, sem bateria), os conectados primeiro
pub fn pareados() -> Vec<Pareado> {
    use windows::Win32::Devices::Bluetooth::*;
    use windows::Win32::Foundation::TRUE;
    let mut r = Vec::new();
    unsafe {
        let sp = BLUETOOTH_DEVICE_SEARCH_PARAMS {
            dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32,
            fReturnAuthenticated: TRUE,
            fReturnRemembered: TRUE,
            fReturnConnected: TRUE,
            ..Default::default()
        };
        let mut di = BLUETOOTH_DEVICE_INFO { dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32, ..Default::default() };
        if let Ok(f) = BluetoothFindFirstDevice(&sp, &mut di) {
            loop {
                if di.fRemembered.as_bool() || di.fAuthenticated.as_bool() {
                    r.push(Pareado { endereco: di.Address.Anonymous.ullLong, nome: crate::util::from_w(&di.szName), conectado: di.fConnected.as_bool() });
                }
                di.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
                if BluetoothFindNextDevice(f, &mut di).is_err() {
                    break;
                }
            }
            let _ = BluetoothFindDeviceClose(f);
        }
    }
    r.sort_by(|a, b| b.conectado.cmp(&a.conectado));
    r
}
