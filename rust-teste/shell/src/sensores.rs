//! Temperatura da CPU e da GPU para a barra de menus (Ajustes > Central de Controle > Uso do Sistema), como os apps de
//! monitor do Mac (Stats, iStat Menus). Lido na thread do status da barra (COM multithread), uma vez por segundo.
//!
//! GPU: NVIDIA pelo NVML do driver (nvml.dll, o mesmo do painel da Ilha). AMD e Intel não publicam a temperatura para
//! programas comuns: "–".
//! CPU: o Windows não dá a temperatura dos núcleos sem um driver do kernel. Por isso, em ordem:
//!  1. LibreHardwareMonitor ou OpenHardwareMonitor abertos (o WMI deles: root\LibreHardwareMonitor, classe Sensor),
//!     a leitura certa do sensor da CPU (Tctl/Tdie no Ryzen, Package na Intel);
//!  2. as zonas térmicas ACPI do Windows (o contador "Thermal Zone Information"), que muitas placas preenchem com a
//!     temperatura da CPU e algumas com um valor fixo.
//! Sem nenhuma das duas: "–".

use comum::windows::core::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use comum::windows::Win32::System::Performance::*;
use comum::windows::Win32::System::SystemInformation::GetTickCount;
use comum::windows::Win32::System::Variant::*;
use comum::windows::Win32::System::Wmi::*;

type NvInit = unsafe extern "C" fn() -> i32;
type NvHandle = unsafe extern "C" fn(u32, *mut *mut std::ffi::c_void) -> i32;
type NvTemp = unsafe extern "C" fn(*mut std::ffi::c_void, i32, *mut u32) -> i32;

#[derive(Default)]
pub struct Sensores {
    nv: Option<(*mut std::ffi::c_void, NvTemp)>,
    nv_tentou: bool,
    wmi: Option<IWbemServices>,
    wmi_at: u32,
    zona: Option<(isize, isize)>,
    zona_tentou: bool,
}

impl Sensores {
    /// °C da GPU (NVIDIA), -1 sem leitura
    pub fn gpu(&mut self) -> i32 {
        unsafe {
            if !self.nv_tentou {
                self.nv_tentou = true;
                self.nv = (|| {
                    let lib = LoadLibraryW(w!("nvml.dll")).or_else(|_| LoadLibraryW(w!("C:\\Program Files\\NVIDIA Corporation\\NVSMI\\nvml.dll"))).ok()?;
                    let init: NvInit = std::mem::transmute(GetProcAddress(lib, s!("nvmlInit_v2"))?);
                    let handle: NvHandle = std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetHandleByIndex_v2"))?);
                    let temp: NvTemp = std::mem::transmute(GetProcAddress(lib, s!("nvmlDeviceGetTemperature"))?);
                    if init() != 0 {
                        return None;
                    }
                    let mut dev = std::ptr::null_mut();
                    if handle(0, &mut dev) != 0 || dev.is_null() {
                        return None;
                    }
                    Some((dev, temp))
                })();
            }
            let Some((dev, temp)) = self.nv else { return -1 };
            let mut t = 0u32;
            if temp(dev, 0, &mut t) == 0 && t > 0 && t < 130 {
                t as i32
            } else {
                -1
            }
        }
    }

    /// °C da CPU, -1 sem leitura
    pub fn cpu(&mut self) -> i32 {
        let t = self.cpu_lhm();
        if t >= 0 {
            return t;
        }
        self.cpu_zona()
    }

    fn cpu_lhm(&mut self) -> i32 {
        unsafe {
            if self.wmi.is_none() {
                // o monitor pode ser aberto depois: tenta de novo a cada minuto
                let agora = GetTickCount();
                if self.wmi_at != 0 && agora.wrapping_sub(self.wmi_at) < 60_000 {
                    return -1;
                }
                self.wmi_at = agora | 1;
                let Ok(loc) = CoCreateInstance::<_, IWbemLocator>(&WbemLocator, None, CLSCTX_INPROC_SERVER) else { return -1 };
                for ns in ["ROOT\\LibreHardwareMonitor", "ROOT\\OpenHardwareMonitor"] {
                    if let Ok(sv) = loc.ConnectServer(&BSTR::from(ns), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None) {
                        let _ = CoSetProxyBlanket(&sv, 10, 0, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE);
                        self.wmi = Some(sv);
                        break;
                    }
                }
            }
            let Some(sv) = self.wmi.clone() else { return -1 };
            let Ok(en) = sv.ExecQuery(&BSTR::from("WQL"), &BSTR::from("SELECT Name, Value, Identifier FROM Sensor WHERE SensorType='Temperature'"), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None) else {
                self.wmi = None; // o monitor fechou
                return -1;
            };
            let (mut melhor, mut maior) = (-1.0f32, -1.0f32);
            loop {
                let mut o = [None];
                let mut n = 0u32;
                if en.Next(1000, &mut o, &mut n).is_err() || n == 0 {
                    break;
                }
                let Some(o) = o[0].take() else { break };
                let txt = |campo: PCWSTR| -> String {
                    let mut v = VARIANT::default();
                    if o.Get(campo, 0, &mut v, None, None).is_ok() {
                        BSTR::try_from(&v).map(|b| b.to_string()).unwrap_or_default()
                    } else {
                        String::new()
                    }
                };
                let id = txt(w!("Identifier")).to_lowercase();
                if !(id.starts_with("/amdcpu") || id.starts_with("/intelcpu") || id.starts_with("/cpu")) {
                    continue;
                }
                let mut v = VARIANT::default();
                if o.Get(w!("Value"), 0, &mut v, None, None).is_err() {
                    continue;
                }
                let Ok(val) = f64::try_from(&v) else { continue };
                let val = val as f32;
                if !(1.0..130.0).contains(&val) {
                    continue;
                }
                let nome = txt(w!("Name")).to_lowercase();
                // o sensor que o Mac e os monitores mostram: Tctl/Tdie no Ryzen, Package na Intel
                if nome.contains("tctl") || nome.contains("tdie") || nome.contains("package") {
                    melhor = melhor.max(val);
                }
                maior = maior.max(val);
            }
            let t = if melhor > 0.0 { melhor } else { maior };
            if t > 0.0 {
                t.round() as i32
            } else {
                -1
            }
        }
    }

    fn cpu_zona(&mut self) -> i32 {
        unsafe {
            if !self.zona_tentou {
                self.zona_tentou = true;
                let (mut pq, mut cn) = (0isize, 0isize);
                if PdhOpenQueryW(PCWSTR::null(), 0, &mut pq) == 0 {
                    if PdhAddEnglishCounterW(pq, w!("\\Thermal Zone Information(*)\\High Precision Temperature"), 0, &mut cn) == 0 {
                        PdhCollectQueryData(pq);
                        self.zona = Some((pq, cn));
                    } else {
                        let _ = PdhCloseQuery(pq);
                    }
                }
            }
            let Some((pq, cn)) = self.zona else { return -1 };
            if PdhCollectQueryData(pq) != 0 {
                return -1;
            }
            let (mut sz, mut n) = (0u32, 0u32);
            if PdhGetFormattedCounterArrayW(cn, PDH_FMT_DOUBLE, &mut sz, &mut n, None) != PDH_MORE_DATA || sz == 0 {
                return -1;
            }
            let mut buf = vec![0u8; sz as usize];
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(cn, PDH_FMT_DOUBLE, &mut sz, &mut n, Some(items)) != 0 {
                return -1;
            }
            let mut maior = -1.0f64;
            for i in 0..n as usize {
                let v = &(*items.add(i)).FmtValue;
                if v.CStatus == PDH_CSTATUS_VALID_DATA || v.CStatus == PDH_CSTATUS_NEW_DATA {
                    // décimos de Kelvin
                    let c = v.Anonymous.doubleValue / 10.0 - 273.15;
                    if (1.0..130.0).contains(&c) {
                        maior = maior.max(c);
                    }
                }
            }
            if maior > 0.0 {
                maior.round() as i32
            } else {
                -1
            }
        }
    }
}
