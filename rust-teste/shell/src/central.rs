//! central.cpp: a Central de Controle. Sequoia: painel de vidro com Wi-Fi/Bluetooth/AirDrop, Foco, Organizador Visual,
//! Espelhar Tela, Tela, Som e Tocando Agora. Tahoe/Golden Gate: sem painel, cada módulo é uma peça de vidro numa grade
//! de 4 colunas (cc_layout), com "Editar Controles" (o "−", arrastar e a galeria ao lado) e os módulos que se
//! expandem no lugar (Wi-Fi, Bluetooth, Foco, Tela, Som). Leopard: um menu branco do 10.5 com botões em gel.
#![allow(dead_code)]

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::Mutex;

use comum::ctxmenu::{self, Item as MItem};
use comum::windows::core::*;
use comum::windows::Devices::Radios::{Radio, RadioKind, RadioState};
use comum::windows::Foundation::Numerics::{Matrix3x2, Vector2, Vector3};
use comum::windows::Foundation::TypedEventHandler;
use comum::windows::Media::Control::*;
use comum::windows::Win32::Devices::Bluetooth::*;
use comum::windows::Win32::Devices::Display::*;
use comum::windows::Win32::Foundation::*;
use comum::windows::Win32::Graphics::Direct2D::Common::*;
use comum::windows::Win32::Graphics::Direct2D::*;
use comum::windows::Win32::Graphics::DirectWrite::*;
use comum::windows::Win32::Graphics::Dwm::*;
use comum::windows::Win32::Graphics::Gdi::*;
use comum::windows::Win32::Graphics::Imaging::*;
use comum::windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use comum::windows::Win32::Media::Audio::*;
use comum::windows::Win32::NetworkManagement::WiFi::*;
use comum::windows::Win32::System::Com::*;
use comum::windows::Win32::System::Registry::*;
use comum::windows::Win32::System::SystemInformation::{GetTickCount, GetTickCount64};
use comum::windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use comum::windows::Win32::System::WinRT::CreateStreamOverRandomAccessStream;
use comum::windows::Win32::System::Wmi::*;
use comum::windows::Win32::UI::Controls::WM_MOUSELEAVE;
use comum::windows::Win32::UI::Input::KeyboardAndMouse::*;
use comum::windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use comum::windows::Win32::UI::WindowsAndMessaging::*;
use comum::windows::UI::Color;
use comum::windows::UI::Composition::Desktop::DesktopWindowTarget;
use comum::windows::UI::Composition::*;
use comum::*;

use crate::missioncontrol;
use crate::bloqueio;
use crate::palco;
use crate::mesa;
use crate::ilha;
use crate::launchpad;
use crate::spotlight;
use crate::{anim, apps, backdrop, liquid, log, menubar, shell, ui, vidro};

const PW: f32 = 320.0;
const M: f32 = 10.0;
const G: f32 = 10.0;
const COL: f32 = (PW - 2.0 * M - G) / 2.0;
const CONN_H: f32 = 140.0;
const BLOCK: f32 = 64.0;
const EDIT: f32 = 40.0;
const RADIUS: f32 = 18.0;
const TILE_R: f32 = 12.0;
const WM_CC_FRAME: u32 = WM_APP + 70;
const WM_CC_UPDATE: u32 = WM_APP + 71;
/// conectar/desconectar um Bluetooth terminou: wParam 1 = pedido aceito (relê a lista), 0 = não é de áudio (ajustes)
const WM_CC_BT: u32 = WM_APP + 79;
const WM_VEIL_CLICK: u32 = WM_APP + 72;
const T_POLL: usize = 1;
// Tahoe (guia macOS26-Theme-Reference, seção 40): 4 colunas de 64 com 12 entre elas
const T_W: f32 = 308.0;
const T_M: f32 = 8.0;
const T_G: f32 = 12.0;
const T_CAP: f32 = 64.0;
const T_BAR: f32 = 64.0;
const T_EDIT: f32 = 24.0;
const T_CELL: f32 = (T_W - 2.0 * T_M - 3.0 * T_G) / 4.0;
const EDIT_ROWS: i32 = 2;
// botão do slider (seção 30): 20 × 16 em repouso; apertado cresce para 25 × 20 e vira vidro
const KN_W: f32 = 20.0;
const KN_H: f32 = 16.0;
const KN_LENS: f32 = 1.25;
const DET_TOP: f32 = 44.0;
const DET_ROW: f32 = 32.0;
const DET_SEP: f32 = 11.0;
const DET_LINK: f32 = 22.0;
const DET_HEAD: f32 = 16.0;
const PUSH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\PushNotifications";
const CDP: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CDP";

#[derive(Clone, Copy, PartialEq, Debug)]
enum HitId {
    WifiBtn,
    Wifi,
    BtBtn,
    Bt,
    Airdrop,
    Focus,
    Mission,
    Stage,
    Mirror,
    Display,
    Bright,
    Sound,
    Volume,
    Output,
    Play,
    Next,
    /// PR #186 (issue #184): o botão Anterior do Tocando Agora só era desenhado
    Prev,
    Edit,
    Dark,
    Shot,
    Remove,
    Extra,
    FocusText,
    DetPanel,
    DetSwitch,
    DetRow,
    DetSet,
    Night,
}
#[derive(Clone, Copy)]
struct Hit {
    id: HitId,
    r: RectF,
    arg: i32,
}
#[derive(Clone, Default)]
struct State {
    /// Wi-Fi, Bluetooth: 1 ligado, 0 desligado, -1 não existe, -2 carregando
    radio: [i32; 2],
    ssid: String,
    volume: f32,
    mute: bool,
    /// -1: o monitor não aceita (DDC/CI)
    bright: f32,
    focus: bool,
    airdrop: i32,
    title: String,
    artist: String,
    playing: bool,
    has_media: bool,
    art: Vec<u8>,
    art_w: u32,
    art_h: u32,
    art_new: bool,
}
static ST_MX: Mutex<Option<State>> = Mutex::new(None);
fn with_st<R>(f: impl FnOnce(&mut State) -> R) -> R {
    let mut g = ST_MX.lock().unwrap();
    f(g.get_or_insert_with(|| State { radio: [-2, -2], bright: -1.0, ..Default::default() }))
}
fn snapshot() -> State {
    with_st(|s| {
        let c = s.clone();
        s.art_new = false;
        c
    })
}
// ---- os controles do Tahoe: círculo 1×1, cápsula 2×1, Tocando Agora 2×2, Tela/Som 4×1
struct Ctl {
    id: &'static str,
    name: &'static str,
    cat: &'static str,
    w: i32,
    h: i32,
    sym: &'static str,
    fb: u16,
}
static CTLS: &[Ctl] = &[
    Ctl { id: "wifi", name: "Wi‑Fi", cat: "Conectividade", w: 2, h: 1, sym: "wifi", fb: 0xE701 },
    Ctl { id: "tocando", name: "Tocando Agora", cat: "Tocando Agora", w: 2, h: 2, sym: "play.fill", fb: 0xE768 },
    Ctl { id: "bluetooth", name: "Bluetooth", cat: "Conectividade", w: 2, h: 1, sym: "proprio.bluetooth", fb: 0xE702 },
    Ctl { id: "airdrop", name: "AirDrop", cat: "Conectividade", w: 2, h: 1, sym: "dot.radiowaves.left.and.right", fb: 0xE72D },
    Ctl { id: "mission", name: "Mission Control", cat: "Mesa e Finder", w: 1, h: 1, sym: "rectangle.3.group", fb: 0xE7C4 },
    Ctl { id: "organizador", name: "Organizador Visual", cat: "Mesa e Finder", w: 1, h: 1, sym: "squares.leading.rectangle", fb: 0xE7C4 },
    Ctl { id: "espelhar", name: "Espelhar Tela", cat: "Tela e Brilho", w: 1, h: 1, sym: "rectangle.on.rectangle", fb: 0xEC15 },
    Ctl { id: "escuro", name: "Modo Escuro", cat: "Tela e Brilho", w: 1, h: 1, sym: "circle.lefthalf.filled", fb: 0xE793 },
    Ctl { id: "captura", name: "Captura de Tela", cat: "Captura de Tela", w: 1, h: 1, sym: "camera.viewfinder", fb: 0xE722 },
    Ctl { id: "foco", name: "Foco", cat: "Foco", w: 2, h: 1, sym: "moon.fill", fb: 0xE708 },
    Ctl { id: "tela", name: "Tela", cat: "Tela e Brilho", w: 4, h: 1, sym: "sun.max", fb: 0xE706 },
    Ctl { id: "som", name: "Som", cat: "Sons", w: 4, h: 1, sym: "speaker.wave.3.fill", fb: 0xE767 },
    Ctl { id: "calculadora", name: "Calculadora", cat: "Utilitários", w: 1, h: 1, sym: "proprio.calculadora", fb: 0xE8EF },
    Ctl { id: "bloquear", name: "Bloquear Tela", cat: "Tela Bloqueada", w: 1, h: 1, sym: "lock.fill", fb: 0xE72E },
    Ctl { id: "mesa", name: "Mostrar Mesa", cat: "Mesa e Finder", w: 1, h: 1, sym: "menubar.dock.rectangle", fb: 0xE7F4 },
    Ctl { id: "launchpad", name: "Apps", cat: "Mesa e Finder", w: 1, h: 1, sym: "square.grid.3x3.fill", fb: 0xF0E2 },
    Ctl { id: "spotlight", name: "Spotlight", cat: "Mesa e Finder", w: 1, h: 1, sym: "magnifyingglass", fb: 0xE721 },
    Ctl { id: "monitor", name: "Monitor de Atividade", cat: "Utilitários", w: 1, h: 1, sym: "waveform.path.ecg", fb: 0xE9D9 },
    Ctl { id: "terminal", name: "Terminal", cat: "Utilitários", w: 1, h: 1, sym: "terminal", fb: 0xE756 },
    Ctl { id: "lupa", name: "Lupa", cat: "Acessibilidade", w: 1, h: 1, sym: "plus.magnifyingglass", fb: 0xE71E },
    Ctl { id: "teclado", name: "Teclado na Tela", cat: "Teclados", w: 1, h: 1, sym: "keyboard", fb: 0xE765 },
    Ctl { id: "alarme", name: "Alarme", cat: "Relógio", w: 1, h: 1, sym: "alarm", fb: 0xEA8F },
    Ctl { id: "cronometro", name: "Cronômetro", cat: "Relógio", w: 1, h: 1, sym: "stopwatch", fb: 0xE916 },
    Ctl { id: "temporizador", name: "Temporizador", cat: "Relógio", w: 1, h: 1, sym: "timer", fb: 0xE823 },
    Ctl { id: "luznoturna", name: "Night Shift", cat: "Tela e Brilho", w: 1, h: 1, sym: "sun.max", fb: 0xE706 },
    Ctl { id: "hdr", name: "HDR", cat: "Tela e Brilho", w: 1, h: 1, sym: "sparkles", fb: 0xE7F8 },
    Ctl { id: "ajustestela", name: "Ajustes de Tela", cat: "Tela e Brilho", w: 1, h: 1, sym: "display", fb: 0xE7F8 },
    Ctl { id: "bateria", name: "Modo de Baixo Consumo", cat: "Bateria", w: 1, h: 1, sym: "battery.25", fb: 0xE850 },
];
fn find_ctl(id: &str) -> Option<&'static Ctl> {
    CTLS.iter().find(|c| c.id == id)
}
const DEFAULT_LAYOUT: &str = "wifi|tocando|bluetooth|airdrop|organizador|espelhar|escuro|captura|foco|tela|som";
#[derive(Clone, Copy, PartialEq)]
enum Det {
    Wifi = 0,
    Bt = 1,
    Foco = 2,
    Tela = 3,
    Som = 4,
}
#[derive(Clone)]
struct Out {
    id: String,
    name: String,
    def: bool,
}
#[derive(Clone, Copy)]
struct Slot {
    c: &'static Ctl,
    r: RectF,
    idx: usize,
}
struct C {
    wnd: HWND,
    back: HWND,
    s: ui::GpuSurface,
    open: bool,
    glass: bool,
    menu: bool,
    open_at: f64,
    closed_at: u32,
    closing: bool,
    close_at: f64,
    tf_bold: Option<IDWriteTextFormat>,
    tf_small: Option<IDWriteTextFormat>,
    tf_tile: Option<IDWriteTextFormat>,
    tf_glyph: Option<IDWriteTextFormat>,
    art: Option<ID2D1Bitmap>,
    hits: Vec<Hit>,
    drag: Option<HitId>,
    drag_track: RectF,
    k_press: [f32; 2],
    k_stretch: [f32; 2],
    k_last_x: [f32; 2],
    k_hover: [f32; 2],
    hover: Ponto,
    k_frame: f64,
    preview: Vec<String>,
    drag_id: String,
    drag_pt: Ponto,
    drag_active: bool,
    editing: bool,
    detail: Option<Det>,
    detail_at: f64,
    detail_from: RectF,
    nets: Vec<String>,
    bts: Vec<BtDevice>,
    det_outs: Vec<Out>,
    luz: vidro::LuzSegue,
    luz_at: f64,
    press: Ponto,
    press_at: f64,
    release_at: f64,
    pressed_r: RectF,
    press_idx: i32,
    down_pt: Ponto,
    /// modo foto: onde a Central estaria (px de tela)
    foto: Option<(f32, f32)>,
}
static CS: Global<Option<C>> = Global::new(None);
fn c() -> &'static mut C {
    CS.get().get_or_insert_with(|| C {
        wnd: HWND::default(),
        back: HWND::default(),
        s: ui::GpuSurface::default(),
        open: false,
        glass: false,
        menu: false,
        open_at: 0.0,
        closed_at: 0,
        closing: false,
        close_at: 0.0,
        tf_bold: None,
        tf_small: None,
        tf_tile: None,
        tf_glyph: None,
        art: None,
        hits: Vec::new(),
        drag: None,
        drag_track: rf(0.0, 0.0, 0.0, 0.0),
        k_press: [0.0; 2],
        k_stretch: [0.0; 2],
        k_last_x: [-1.0; 2],
        k_hover: [0.0; 2],
        hover: pt(-1.0, -1.0),
        k_frame: 0.0,
        preview: Vec::new(),
        drag_id: String::new(),
        drag_pt: pt(0.0, 0.0),
        drag_active: false,
        editing: false,
        detail: None,
        detail_at: 0.0,
        detail_from: rf(0.0, 0.0, 0.0, 0.0),
        nets: Vec::new(),
        bts: Vec::new(),
        det_outs: Vec::new(),
        luz: vidro::LuzSegue::default(),
        luz_at: 0.0,
        press: pt(-1.0, -1.0),
        press_at: 0.0,
        release_at: 0.0,
        pressed_r: rf(0.0, 0.0, 0.0, 0.0),
        press_idx: -1,
        down_pt: pt(0.0, 0.0),
        foto: None,
    })
}
fn tahoe() -> bool {
    liquid::on()
}
fn sc() -> f32 {
    if c().foto.is_some() {
        return ui::foto_scale();
    }
    ui::scale(c().wnd)
}
fn inside(r: &RectF, p: Ponto) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}
fn step_knobs() -> bool {
    let st = c();
    let now = anim::now();
    let dt = (now - st.k_frame).clamp(1.0, 50.0) as f32;
    st.k_frame = now;
    let mut moving = false;
    for i in 0..2 {
        let id = if i == 0 { HitId::Bright } else { HitId::Volume };
        let em = st.hits.iter().any(|h| h.id == id && st.hover.x >= h.r.left - 6.0 && st.hover.x <= h.r.right + 6.0 && st.hover.y >= h.r.top - 10.0 && st.hover.y <= h.r.bottom + 10.0);
        let hv = if em || st.drag == Some(id) { 1.0 } else { 0.0 };
        st.k_hover[i] += (hv - st.k_hover[i]) * (1.0 - (-dt / if hv > 0.0 { 70.0 } else { 110.0 }).exp());
        if (hv - st.k_hover[i]).abs() < 0.004 {
            st.k_hover[i] = hv;
        }
        moving |= st.k_hover[i] != hv;
        let target = if st.drag == Some(id) { 1.0 } else { 0.0 };
        st.k_press[i] += (target - st.k_press[i]) * (1.0 - (-dt / if target > 0.0 { 55.0 } else { 80.0 }).exp());
        if (target - st.k_press[i]).abs() < 0.004 {
            st.k_press[i] = target;
        }
        st.k_stretch[i] *= (-dt / 90.0).exp();
        if st.k_stretch[i] < 0.003 {
            st.k_stretch[i] = 0.0;
        }
        moving |= st.k_press[i] != target || st.k_stretch[i] > 0.0;
    }
    moving
}
fn saved_ids() -> Vec<String> {
    let s = shell::setting("cc_layout", DEFAULT_LAYOUT);
    let mut v: Vec<String> = Vec::new();
    for id in s.split('|') {
        if find_ctl(id).is_some() && !v.iter().any(|x| x == id) {
            v.push(id.into());
        }
    }
    v
}
fn layout_ids() -> Vec<String> {
    if c().preview.is_empty() {
        saved_ids()
    } else {
        c().preview.clone()
    }
}
fn save_layout(v: &[String]) {
    shell::set_setting("cc_layout", &v.join("|"));
}
/// posições (DIP) de cada controle, em ordem, cada um no primeiro lugar livre (como no Mac); e a altura até o fim
fn layout_cc_for(ids: &[String]) -> (Vec<Slot>, f32) {
    let mut occ: Vec<[bool; 4]> = Vec::new();
    let mut bar_row: Vec<bool> = Vec::new();
    let mut ps: Vec<(&'static Ctl, usize, usize, usize)> = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        let Some(ct) = find_ctl(id) else { continue };
        let (w, h) = (ct.w as usize, ct.h as usize);
        let mut row = 0;
        loop {
            let mut placed = false;
            let mut col = 0;
            while col + w <= 4 && !placed {
                let free = (row..row + h).all(|r| (col..col + w).all(|k| r >= occ.len() || !occ[r][k]));
                if free {
                    while occ.len() < row + h {
                        occ.push([false; 4]);
                        bar_row.push(false);
                    }
                    for r in row..row + h {
                        for k in col..col + w {
                            occ[r][k] = true;
                        }
                        if w == 4 {
                            bar_row[r] = true;
                        }
                    }
                    ps.push((ct, row, col, i));
                    placed = true;
                }
                col += 1;
            }
            if placed {
                break;
            }
            row += 1;
        }
    }
    let mut ry = vec![0.0f32; occ.len() + 1];
    let mut y = T_M;
    for r in 0..occ.len() {
        ry[r] = y;
        y += if bar_row[r] { T_BAR } else { T_CAP } + T_G;
    }
    ry[occ.len()] = y;
    let out = ps
        .iter()
        .map(|&(ct, row, col, idx)| {
            let x = T_M + col as f32 * (T_CELL + T_G);
            let w = ct.w as f32 * T_CELL + (ct.w - 1) as f32 * T_G;
            Slot { c: ct, r: rf(x, ry[row], x + w, ry[row + ct.h as usize] - T_G), idx }
        })
        .collect();
    (out, if occ.is_empty() { T_M } else { y - T_G })
}
fn layout_cc() -> (Vec<Slot>, f32) {
    layout_cc_for(&layout_ids())
}
fn panel_w() -> f32 {
    if tahoe() {
        T_W
    } else {
        PW
    }
}
fn panel_h() -> f32 {
    if tahoe() {
        let (_, h) = layout_cc();
        let base = h + if c().editing { EDIT_ROWS as f32 * (T_CAP + T_G) } else { 0.0 } + T_G + T_EDIT + T_M;
        return if c().detail.is_some() { base.max(T_M + detail_h() + T_M) } else { base };
    }
    M + CONN_H + G + BLOCK + G + BLOCK + G + BLOCK + G + EDIT + M
}
fn panel_r() -> f32 {
    if liquid::on() {
        26.0
    } else if liquid::leopard() {
        6.0
    } else {
        RADIUS
    }
}
// ---- vidro por módulo (Tahoe): um recorte do fosco por peça, num alvo da Composição por cima do vidro do backdrop
struct Piece {
    c: ContainerVisual,
    geo: CompositionRoundedRectangleGeometry,
    tint: CompositionColorBrush,
}
struct TGlass {
    target: Option<DesktopWindowTarget>,
    root: Option<ContainerVisual>,
    pool: Vec<Piece>,
    used: usize,
}
static TG: Global<TGlass> = Global::new(TGlass { target: None, root: None, pool: Vec::new(), used: 0 });
fn ucol(t: Cor) -> Color {
    let c8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color { A: c8(t.a), R: c8(t.r), G: c8(t.g), B: c8(t.b) }
}
fn tglass_init(h: HWND) -> bool {
    let tg = TG.get();
    if tg.root.is_some() {
        return true;
    }
    let r = (|| -> Result<()> {
        let comp = backdrop::compositor().ok_or(Error::from(E_FAIL))?;
        unsafe {
            let on = BOOL(1);
            let _ = DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(17), &on as *const _ as *const c_void, 4);
        }
        let interop: ICompositorDesktopInterop = comp.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(h, true)? };
        let root = comp.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        target.SetRoot(&root)?;
        tg.target = Some(target);
        tg.root = Some(root);
        Ok(())
    })();
    r.is_ok()
}
fn tglass_begin() {
    TG.get().used = 0;
}
fn tglass_rect(r: RectF, rad: f32, t: Cor) {
    let tg = TG.get();
    let Some(root) = tg.root.clone() else { return };
    let _ = (|| -> Result<()> {
        if tg.used == tg.pool.len() {
            let comp = backdrop::compositor().ok_or(Error::from(E_FAIL))?;
            let cv = comp.CreateContainerVisual()?;
            let b = comp.CreateSpriteVisual()?;
            b.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
            if let Some(f) = backdrop::frost() {
                b.SetBrush(&f)?;
            }
            let tv = comp.CreateSpriteVisual()?;
            tv.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
            let tint = comp.CreateColorBrush()?;
            tv.SetBrush(&tint)?;
            cv.Children()?.InsertAtTop(&b)?;
            cv.Children()?.InsertAtTop(&tv)?;
            let geo = comp.CreateRoundedRectangleGeometry()?;
            cv.SetClip(&comp.CreateGeometricClipWithGeometry(&geo)?)?;
            root.Children()?.InsertAtTop(&cv)?;
            tg.pool.push(Piece { c: cv, geo, tint });
        }
        let p = &tg.pool[tg.used];
        tg.used += 1;
        p.c.SetIsVisible(true)?;
        p.c.SetOffset(Vector3 { X: r.left, Y: r.top, Z: 0.0 })?;
        let sz = Vector2 { X: r.right - r.left, Y: r.bottom - r.top };
        p.c.SetSize(sz)?;
        p.geo.SetSize(sz)?;
        p.geo.SetCornerRadius(Vector2 { X: rad, Y: rad })?;
        p.tint.SetColor(ucol(t))?;
        Ok(())
    })();
}
fn tglass_end(opacity: f32, visible: bool) {
    let tg = TG.get();
    let Some(root) = &tg.root else { return };
    for p in tg.pool.iter().skip(tg.used) {
        let _ = p.c.SetIsVisible(false);
    }
    let _ = root.SetOpacity(opacity);
    let _ = root.SetIsVisible(visible);
}
// ---- véu do Tahoe (central_veu=1): em volta da Central embaça, forte no canto de cima à direita
struct Veil {
    w: HWND,
    target: Option<DesktopWindowTarget>,
    root: Option<ContainerVisual>,
}
static VEIL: Global<Veil> = Global::new(Veil { w: HWND(std::ptr::null_mut()), target: None, root: None });
unsafe extern "system" fn veil_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    if m == WM_LBUTTONDOWN || m == WM_RBUTTONDOWN {
        let _ = PostMessageW(c().wnd, WM_VEIL_CLICK, WPARAM(0), LPARAM(0));
        return LRESULT(0);
    }
    DefWindowProcW(h, m, w, l)
}
fn veil_create(hi: HINSTANCE) {
    let v = VEIL.get();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(veil_proc), hInstance: hi, lpszClassName: w!("ShellCentralVeu"), ..Default::default() });
        v.w = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCentralVeu"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if v.w.0.is_null() {
            return;
        }
        let corner = 1u32;
        let _ = DwmSetWindowAttribute(v.w, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
        let none = 0xFFFF_FFFEu32;
        let _ = DwmSetWindowAttribute(v.w, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const c_void, 4);
    }
    let r = (|| -> Result<()> {
        let comp = backdrop::compositor().ok_or(Error::from(E_FAIL))?;
        unsafe {
            let on = BOOL(1);
            let _ = DwmSetWindowAttribute(v.w, DWMWINDOWATTRIBUTE(17), &on as *const _ as *const c_void, 4);
        }
        let interop: ICompositorDesktopInterop = comp.cast()?;
        let target = unsafe { interop.CreateDesktopWindowTarget(v.w, false)? };
        let root = comp.CreateContainerVisual()?;
        root.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let mask = |a0: f32, a1: f32, a2: f32| -> Result<CompositionRadialGradientBrush> {
            let rg = comp.CreateRadialGradientBrush()?;
            rg.SetEllipseCenter(Vector2 { X: 1.0, Y: 0.0 })?;
            rg.SetEllipseRadius(Vector2 { X: 1.0, Y: 1.0 })?;
            for (o, a) in [(0.0, a0), (0.5, a1), (1.0, a2)] {
                rg.ColorStops()?.Append(&comp.CreateColorGradientStopWithOffsetAndColor(o, Color { A: (a * 255.0) as u8, R: 255, G: 255, B: 255 })?)?;
            }
            Ok(rg)
        };
        let blur = comp.CreateSpriteVisual()?;
        blur.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let mb = comp.CreateMaskBrush()?;
        if let Some(f) = backdrop::frost() {
            mb.SetSource(&f)?;
        }
        mb.SetMask(&mask(1.0, 0.9, 0.0)?)?;
        blur.SetBrush(&mb)?;
        root.Children()?.InsertAtTop(&blur)?;
        target.SetRoot(&root)?;
        v.target = Some(target);
        v.root = Some(root);
        Ok(())
    })();
    if let Err(e) = r {
        log!("central: véu indisponível (0x{:08X})", e.code().0 as u32);
    }
}
fn veil_show(cc: RECT, below: HWND) {
    let v = VEIL.get();
    if v.root.is_none() {
        return;
    }
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x: cc.right - 1, y: cc.top }, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        let (ww, hh) = (cc.right - cc.left, cc.bottom - cc.top);
        let top = mi.rcMonitor.top + (menubar::top_inset() as f32 * comum::windows::Win32::UI::HiDpi::GetDpiForWindow(v.w) as f32 / 96.0).round() as i32;
        let r = RECT { left: mi.rcMonitor.left.max(cc.left - ww * 3 / 2), top, right: mi.rcMonitor.right, bottom: mi.rcMonitor.bottom.min(cc.bottom + hh * 2 / 3) };
        let _ = SetWindowPos(v.w, below, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}
fn veil_opacity(o: f32) {
    if let Some(r) = &VEIL.get().root {
        let _ = r.SetOpacity(o);
    }
}
fn veil_hide() {
    let w = VEIL.get().w;
    if !w.0.is_null() {
        unsafe {
            let _ = ShowWindow(w, SW_HIDE);
        }
    }
}
// ================= leituras do Windows
fn reg_dw(key: &str, name: &str, def: u32) -> u32 {
    let (k, n) = (wz(key), wz(name));
    let mut v = def;
    let mut cb = 4u32;
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, pc(&k), pc(&n), RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as *mut c_void), Some(&mut cb));
    }
    v
}
fn reg_set_dw(key: &str, name: &str, v: u32) {
    if shell::foto() {
        return;
    }
    let (k, n) = (wz(key), wz(name));
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, pc(&k), pc(&n), REG_DWORD.0, Some(&v as *const _ as *const c_void), 4);
    }
}
fn ssid() -> String {
    unsafe {
        let (mut ver, mut h) = (0u32, HANDLE::default());
        if WlanOpenHandle(2, None, &mut ver, &mut h) != 0 {
            return String::new();
        }
        let mut r = String::new();
        let mut conectado = false;
        let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
        if WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null() {
            let items = std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), (*list).dwNumberOfItems as usize);
            for info in items {
                if !r.is_empty() {
                    break;
                }
                if info.isState != wlan_interface_state_connected {
                    continue;
                }
                conectado = true;
                let (mut sz, mut ca) = (0u32, std::ptr::null_mut::<c_void>());
                if WlanQueryInterface(h, &info.InterfaceGuid, wlan_intf_opcode_current_connection, None, &mut sz, &mut ca, None) == 0 && !ca.is_null() {
                    let s = &(*(ca as *const WLAN_CONNECTION_ATTRIBUTES)).wlanAssociationAttributes.dot11Ssid;
                    r = String::from_utf8_lossy(&s.ucSSID[..s.uSSIDLength as usize]).into_owned();
                    WlanFreeMemory(ca);
                }
            }
            WlanFreeMemory(list as *const c_void);
        }
        WlanCloseHandle(h, None);
        if r.is_empty() && conectado {
            r = tr("Conectado");
        }
        r
    }
}
fn endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        en.GetDefaultAudioEndpoint(eRender, eConsole).ok()?.Activate(CLSCTX_ALL, None).ok()
    }
}
/// troca a saída de som padrão (a mesma interface que o Windows usa nos ajustes de som)
#[allow(non_snake_case)]
mod policy {
    use super::*;
#[windows_core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
pub unsafe trait IPolicyConfig: IUnknown {
    fn GetMixFormat(&self, a: PCWSTR, b: *mut *mut c_void) -> HRESULT;
    fn GetDeviceFormat(&self, a: PCWSTR, b: i32, c: *mut *mut c_void) -> HRESULT;
    fn ResetDeviceFormat(&self, a: PCWSTR) -> HRESULT;
    fn SetDeviceFormat(&self, a: PCWSTR, b: *mut c_void, c: *mut c_void) -> HRESULT;
    fn GetProcessingPeriod(&self, a: PCWSTR, b: i32, c: *mut i64, d: *mut i64) -> HRESULT;
    fn SetProcessingPeriod(&self, a: PCWSTR, b: *mut i64) -> HRESULT;
    fn GetShareMode(&self, a: PCWSTR, b: *mut c_void) -> HRESULT;
    fn SetShareMode(&self, a: PCWSTR, b: *mut c_void) -> HRESULT;
    fn GetPropertyValue(&self, a: PCWSTR, k: *const PROPERTYKEY, v: *mut c_void) -> HRESULT;
    fn SetPropertyValue(&self, a: PCWSTR, k: *const PROPERTYKEY, v: *mut c_void) -> HRESULT;
    fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
    fn SetEndpointVisibility(&self, id: PCWSTR, v: i32) -> HRESULT;
}
    pub fn set_default_output(id: &str) {
        if shell::foto() {
            return;
        }
        unsafe {
            if let Ok(p) = CoCreateInstance::<_, IPolicyConfig>(&super::CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL) {
                let w_ = wz(id);
                for r in [eConsole, eMultimedia, eCommunications] {
                    let _ = p.SetDefaultEndpoint(pc(&w_), r);
                }
            }
        }
    }
    
}
pub(crate) use policy::set_default_output;
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
fn outputs() -> Vec<Out> {
    let mut r = Vec::new();
    unsafe {
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return r };
        let def = en.GetDefaultAudioEndpoint(eRender, eConsole).and_then(|d| d.GetId()).map(|p| {
            let s = from_w(p.as_wide());
            CoTaskMemFree(Some(p.0 as *const c_void));
            s
        });
        let def = def.unwrap_or_default();
        let Ok(col) = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return r };
        let n = col.GetCount().unwrap_or(0);
        for i in 0..n {
            let Ok(x) = col.Item(i) else { continue };
            let Ok(idp) = x.GetId() else { continue };
            let id = from_w(idp.as_wide());
            CoTaskMemFree(Some(idp.0 as *const c_void));
            let name = x.OpenPropertyStore(STGM_READ).map(|ps| prop_text(&ps, &comum::windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName)).unwrap_or_default();
            r.push(Out { def: id == def, id, name });
        }
    }
    r
}
fn with_monitor(f: impl FnOnce(HANDLE)) {
    unsafe {
        let mon = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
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
/// brilho do monitor pelo DDC/CI (0..1), ou -1
fn ddc_brilho() -> f32 {
    let mut b = -1.0;
    with_monitor(|h| unsafe {
        let (mut mn, mut cur, mut mx) = (0u32, 0u32, 100u32);
        if GetMonitorBrightness(h, &mut mn, &mut cur, &mut mx) != 0 && mx > mn {
            b = (cur - mn) as f32 / (mx - mn) as f32;
        }
    });
    b
}
// brilho da tela embutida de notebook (issue #25): pelo WMI (root\WMI, WmiMonitorBrightness/WmiSetBrightness)
fn wmi_abre() -> Option<IWbemServices> {
    unsafe {
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
        let sv = loc.ConnectServer(&BSTR::from("ROOT\\WMI"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None).ok()?;
        let _ = CoSetProxyBlanket(&sv, 10, 0, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE);
        Some(sv)
    }
}
fn wmi_primeiro(sv: &IWbemServices, q: &str) -> Option<IWbemClassObject> {
    unsafe {
        let en = sv.ExecQuery(&BSTR::from("WQL"), &BSTR::from(q), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None).ok()?;
        let mut o = [None];
        let mut n = 0u32;
        if en.Next(3000, &mut o, &mut n).is_err() || n == 0 {
            return None;
        }
        o[0].take()
    }
}
fn wmi_brilho_le(sv: &IWbemServices) -> f32 {
    let Some(o) = wmi_primeiro(sv, "SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE") else { return -1.0 };
    unsafe {
        let mut v = VARIANT::default();
        if o.Get(w!("CurrentBrightness"), 0, &mut v, None, None).is_ok() {
            if let Ok(x) = i32::try_from(&v) {
                return (x as f32 / 100.0).clamp(0.0, 1.0);
            }
        }
    }
    -1.0
}
fn wmi_brilho_grava(sv: &IWbemServices, f: f32) -> bool {
    let Some(o) = wmi_primeiro(sv, "SELECT * FROM WmiMonitorBrightnessMethods WHERE Active=TRUE") else { return false };
    unsafe {
        (|| -> Result<()> {
            let mut path = VARIANT::default();
            o.Get(w!("__PATH"), 0, &mut path, None, None)?;
            let path = BSTR::try_from(&path)?;
            let mut cls = None;
            sv.GetObject(&BSTR::from("WmiMonitorBrightnessMethods"), WBEM_GENERIC_FLAG_TYPE(0), None, Some(&mut cls), None)?;
            let cls = cls.ok_or(Error::from(E_FAIL))?;
            let mut def = None;
            cls.GetMethod(w!("WmiSetBrightness"), 0, &mut def, std::ptr::null_mut())?;
            let inn = def.ok_or(Error::from(E_FAIL))?.SpawnInstance(0)?;
            inn.Put(w!("Timeout"), 0, &VARIANT::from(0i32), 0)?;
            inn.Put(w!("Brightness"), 0, &VARIANT::from((f.clamp(0.0, 1.0) * 100.0).round() as u8), 0)?;
            sv.ExecMethod(&path, &BSTR::from("WmiSetBrightness"), WBEM_GENERIC_FLAG_TYPE(0), None, &inn, None, None)?;
            Ok(())
        })()
        .is_ok()
    }
}
/// brilho (DDC/CI é lento): gravado numa thread que sempre usa o último valor pedido
static BRIGHT_WANT: AtomicU32 = AtomicU32::new(u32::MAX);
static BRIGHT_BUSY: AtomicBool = AtomicBool::new(false);
static BRIGHT_WMI: AtomicBool = AtomicBool::new(false);
static BRILHO_TEM: AtomicI32 = AtomicI32::new(-1);
fn bright_pedir(v: f32) {
    if shell::foto() {
        return;
    }
    BRIGHT_WANT.store(v.to_bits(), Ordering::Relaxed);
    if BRIGHT_BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    std::thread::spawn(|| unsafe {
        let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut sv: Option<IWbemServices> = None;
        loop {
            let b = BRIGHT_WANT.swap(u32::MAX, Ordering::Relaxed);
            if b == u32::MAX {
                break;
            }
            let v = f32::from_bits(b);
            if BRIGHT_WMI.load(Ordering::Relaxed) {
                if sv.is_none() {
                    sv = wmi_abre();
                }
                if let Some(s) = &sv {
                    wmi_brilho_grava(s, v);
                }
                continue;
            }
            with_monitor(|h| {
                let (mut mn, mut cur, mut mx) = (0u32, 0u32, 100u32);
                if GetMonitorBrightness(h, &mut mn, &mut cur, &mut mx) != 0 {
                    SetMonitorBrightness(h, mn + (v * (mx - mn) as f32).round() as u32);
                }
            });
        }
        drop(sv);
        if ci.is_ok() {
            CoUninitialize();
        }
        BRIGHT_BUSY.store(false, Ordering::Relaxed);
    });
}
fn read_fast_agora() {
    let s = ssid();
    let (mut vol, mut mute) = (0.0, false);
    if let Some(v) = endpoint() {
        unsafe {
            vol = v.GetMasterVolumeLevelScalar().unwrap_or(0.0);
            mute = v.GetMute().map(|m| m.as_bool()).unwrap_or(false);
        }
    }
    let focus = reg_dw(PUSH, "ToastEnabled", 1) == 0;
    let air = reg_dw(CDP, "NearShareChannelUserAuthzPolicy", 0) as i32;
    with_st(|st| {
        st.ssid = s;
        st.volume = vol;
        st.mute = mute;
        st.focus = focus;
        st.airdrop = air;
    });
}
static FAST_PEDIDOS: AtomicI32 = AtomicI32::new(0);
/// leituras rápidas: ao abrir e a cada segundo; fora da interface, uma de cada vez
fn read_fast() {
    if shell::foto() {
        read_fast_agora();
        return;
    }
    if FAST_PEDIDOS.fetch_add(1, Ordering::Relaxed) > 0 {
        return;
    }
    let w = c().wnd.0 as isize;
    std::thread::spawn(move || unsafe {
        let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
        loop {
            let n = FAST_PEDIDOS.load(Ordering::Relaxed);
            read_fast_agora();
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(0), LPARAM(0));
            if FAST_PEDIDOS.fetch_sub(n, Ordering::Relaxed) == n {
                break;
            }
        }
        if ci.is_ok() {
            CoUninitialize();
        }
    });
}
static RADIOS: Mutex<[Option<Radio>; 2]> = Mutex::new([None, None]);
/// Wi-Fi/Bluetooth ligados ou não (Windows.Devices.Radios)
fn load_radios(w: isize) {
    let r = (|| -> Result<()> {
        let _ = Radio::RequestAccessAsync()?.get();
        for r in Radio::GetRadiosAsync()?.get()? {
            let k = match r.Kind()? {
                RadioKind::WiFi => 0,
                RadioKind::Bluetooth => 1,
                _ => continue,
            };
            if RADIOS.lock().unwrap()[k].is_some() {
                continue;
            }
            let on = r.State()? == RadioState::On;
            with_st(|s| s.radio[k] = on as i32);
            let _ = r.StateChanged(&TypedEventHandler::new(move |s: &Option<Radio>, _| {
                if let Some(s) = s {
                    let on = s.State()? == RadioState::On;
                    with_st(|st| st.radio[k] = on as i32);
                }
                unsafe {
                    let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(0), LPARAM(0));
                }
                Ok(())
            }));
            RADIOS.lock().unwrap()[k] = Some(r);
        }
        Ok(())
    })();
    let _ = r;
    let rs = RADIOS.lock().unwrap();
    with_st(|s| {
        for k in 0..2 {
            if rs[k].is_none() {
                s.radio[k] = -1;
            }
        }
    });
}
fn set_radio(k: usize, on: bool) {
    with_st(|s| s.radio[k] = on as i32);
    if shell::foto() {
        return;
    }
    let w = c().wnd.0 as isize;
    std::thread::spawn(move || {
        let r = RADIOS.lock().unwrap()[k].clone();
        if let Some(r) = r {
            if let Ok(op) = r.SetStateAsync(if on { RadioState::On } else { RadioState::Off }) {
                let _ = op.get();
            }
        }
        unsafe {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(0), LPARAM(0));
        }
    });
}
/// a capa do que está tocando (WIC a partir do stream do WinRT), BGRA pré-multiplicado
pub(crate) fn decode_thumb(stream: &comum::windows::Storage::Streams::IRandomAccessStreamWithContentType) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let is: IStream = CreateStreamOverRandomAccessStream(stream).ok()?;
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let dec = f.CreateDecoderFromStream(&is, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
        let fr = dec.GetFrame(0).ok()?;
        let cv = f.CreateFormatConverter().ok()?;
        cv.Initialize(&fr, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let (mut w, mut h) = (0, 0);
        cv.GetSize(&mut w, &mut h).ok()?;
        let mut px = vec![0u8; (w * h * 4) as usize];
        cv.CopyPixels(std::ptr::null(), w * 4, &mut px).ok()?;
        Some((w, h, px))
    }
}
fn read_media_agora() {
    let r = (|| -> Result<()> {
        let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?;
        let Ok(s) = mgr.GetCurrentSession() else {
            with_st(|st| {
                st.has_media = false;
                st.title.clear();
                st.artist.clear();
            });
            return Ok(());
        };
        let p = s.TryGetMediaPropertiesAsync()?.get()?;
        let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        let (title, artist) = (p.Title()?.to_string(), p.Artist()?.to_string());
        let changed = with_st(|st| title != st.title || !st.has_media);
        let mut art = None;
        if changed {
            if let Ok(th) = p.Thumbnail() {
                if let Ok(stream) = th.OpenReadAsync().and_then(|o| o.get()) {
                    art = decode_thumb(&stream);
                }
            }
        }
        with_st(|st| {
            st.has_media = true;
            st.playing = playing;
            st.title = title;
            st.artist = artist;
            if changed {
                let (w, h, px) = art.unwrap_or_default();
                st.art = px;
                st.art_w = w;
                st.art_h = h;
                st.art_new = true;
            }
        });
        Ok(())
    })();
    let _ = r;
}
static MEDIA_BUSY: AtomicBool = AtomicBool::new(false);
fn read_media() {
    if shell::foto() {
        read_media_agora();
        return;
    }
    if MEDIA_BUSY.swap(true, Ordering::Relaxed) {
        return;
    }
    let w = c().wnd.0 as isize;
    std::thread::spawn(move || {
        read_media_agora();
        MEDIA_BUSY.store(false, Ordering::Relaxed);
        unsafe {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(0), LPARAM(0));
        }
    });
}
/// 0 tocar/pausar, 1 próxima, 2 anterior. PR #186: quando o app recusa (os navegadores devolvem false no TrySkip),
/// a tecla de mídia vai para quem estiver tocando
fn media_command(cmd: i32) {
    std::thread::spawn(move || {
        let aceito = (|| -> Result<bool> {
            let s = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.get()?.GetCurrentSession()?;
            Ok(match cmd {
                1 => s.TrySkipNextAsync()?.get()?,
                2 => s.TrySkipPreviousAsync()?.get()?,
                _ => s.TryTogglePlayPauseAsync()?.get()?,
            })
        })()
        .unwrap_or(false);
        if !aceito && cmd != 0 {
            let vk = if cmd == 1 { VK_MEDIA_NEXT_TRACK.0 } else { VK_MEDIA_PREV_TRACK.0 };
            key(vk, false);
            key(vk, true);
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        shell::na_interface(Box::new(read_media));
    });
}
fn key(vk: u16, up: bool) {
    let i = INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwExtraInfo: shell::KEY_MARK, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } } };
    unsafe {
        SendInput(&[i], std::mem::size_of::<INPUT>() as i32);
    }
}
// ================= desenho
#[derive(Clone, Copy)]
struct Pal {
    tint: Cor,
    tile: Cor,
    tile_line: Cor,
    text: Cor,
    text2: Cor,
    off: Cor,
    off_glyph: Cor,
    track: Cor,
    fill: Cor,
    knob_icon: Cor,
}
fn colors() -> Pal {
    if liquid::leopard() {
        return Pal { tint: col(1.0, 1.0, 1.0, 0.96), tile: col(0.0, 0.0, 0.0, 0.045), tile_line: col(0.0, 0.0, 0.0, 0.16), text: col(0.0, 0.0, 0.0, 0.92), text2: col(0.0, 0.0, 0.0, 0.55), off: col(1.0, 1.0, 1.0, 1.0), off_glyph: col(0.25, 0.25, 0.27, 1.0), track: col(0.0, 0.0, 0.0, 0.2), fill: col(0.24, 0.47, 0.87, 1.0), knob_icon: col(0.0, 0.0, 0.0, 0.6) };
    }
    if ui::dark() {
        return Pal { tint: col(0.11, 0.11, 0.12, 0.42), tile: col(1.0, 1.0, 1.0, 0.09), tile_line: col(1.0, 1.0, 1.0, 0.10), text: col(1.0, 1.0, 1.0, 0.94), text2: col(1.0, 1.0, 1.0, 0.55), off: col(1.0, 1.0, 1.0, 0.16), off_glyph: col(1.0, 1.0, 1.0, 0.9), track: col(1.0, 1.0, 1.0, 0.14), fill: col(1.0, 1.0, 1.0, 0.95), knob_icon: col(0.0, 0.0, 0.0, 0.55) };
    }
    Pal { tint: col(0.96, 0.96, 0.97, 0.42), tile: col(1.0, 1.0, 1.0, 0.55), tile_line: col(0.0, 0.0, 0.0, 0.06), text: col(0.0, 0.0, 0.0, 0.88), text2: col(0.0, 0.0, 0.0, 0.50), off: col(0.0, 0.0, 0.0, 0.10), off_glyph: col(0.0, 0.0, 0.0, 0.75), track: col(0.0, 0.0, 0.0, 0.09), fill: col(1.0, 1.0, 1.0, 1.0), knob_icon: col(0.0, 0.0, 0.0, 0.55) }
}
unsafe fn text(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, s: &str, r: RectF, tf: &IDWriteTextFormat, cl: Cor) {
    br.SetColor(&cl);
    dc.DrawText(&w(s), tf, &r, br, D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
}
unsafe fn sym(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, name: &str, fb: u16, r: RectF, cl: Cor) {
    br.SetColor(&cl);
    // Bluetooth e Calculadora: desenhados aqui com a altura e o peso dos símbolos SF (issue #8)
    if name == "proprio.bluetooth" || name == "proprio.calculadora" {
        let (cx, cy, hh) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0, (r.right - r.left).min(r.bottom - r.top));
        let props = D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, ..Default::default() };
        let ss = ui::d2d().CreateStrokeStyle(&props, None).ok();
        if name == "proprio.bluetooth" {
            let (h, a, wd) = (hh * 0.40, hh * 0.21, hh * 0.085);
            if let Ok(g) = ui::d2d().CreatePathGeometry() {
                if let Ok(sk) = g.Open() {
                    sk.BeginFigure(pt(cx - a, cy - h * 0.5), D2D1_FIGURE_BEGIN_HOLLOW);
                    sk.AddLines(&[pt(cx + a, cy + h * 0.5), pt(cx, cy + h), pt(cx, cy - h), pt(cx + a, cy - h * 0.5), pt(cx - a, cy + h * 0.5)]);
                    sk.EndFigure(D2D1_FIGURE_END_OPEN);
                    let _ = sk.Close();
                    dc.DrawGeometry(&g, br, wd, ss.as_ref());
                }
            }
        } else {
            let (wd, q, arm) = (hh * 0.085, hh * 0.25, hh * 0.15);
            dc.DrawLine(pt(cx - q - arm, cy - q), pt(cx - q + arm, cy - q), br, wd, ss.as_ref());
            dc.DrawLine(pt(cx - q, cy - q - arm), pt(cx - q, cy - q + arm), br, wd, ss.as_ref());
            dc.DrawLine(pt(cx + q - arm, cy + q), pt(cx + q + arm, cy + q), br, wd, ss.as_ref());
            dc.DrawLine(pt(cx + hh * 0.30, cy - hh * 0.40), pt(cx - hh * 0.30, cy + hh * 0.40), br, wd, ss.as_ref());
        }
        return;
    }
    let rt: ID2D1RenderTarget = dc.cast().unwrap();
    if simbolo::draw(&rt, name, r, &br.cast().unwrap()) {
        return;
    }
    // sem o SVG: o glifo da Segoe Fluent no tamanho do quadro. Antes era um formato fixo de 14 pt: os controles sem SVG
    // (Alarme, Cronômetro, Terminal...) ficavam miúdos perto dos vizinhos com SVG (issue #99). Um formato por tamanho,
    // em cache (a Central redesenha bastante).
    let s = (r.right - r.left).max(r.bottom - r.top);
    static FMTS: Global<Option<std::collections::HashMap<i32, IDWriteTextFormat>>> = Global::new(None);
    let tf = FMTS.get().get_or_insert_with(Default::default).entry((s * 2.0).round() as i32).or_insert_with(|| {
        // meio ponto de resolução basta
        let tf = ui::format(s, DWRITE_FONT_WEIGHT_NORMAL, true, DWRITE_TEXT_ALIGNMENT_CENTER);
        let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        let _ = tf.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        tf
    });
    let (cx, cy) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
    dc.DrawText(&[fb], &*tf, &rf(cx - s / 2.0, cy - s / 2.0, cx + s / 2.0, cy + s / 2.0), br, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
}
fn rt_of(dc: &ID2D1DeviceContext) -> ID2D1RenderTarget {
    dc.cast().unwrap()
}
unsafe fn leo_grad(dc: &ID2D1DeviceContext, r: RectF, rad: f32, st: &[(f32, Cor)], ellipse: bool) {
    let stops: Vec<D2D1_GRADIENT_STOP> = st.iter().map(|(p, c)| D2D1_GRADIENT_STOP { position: *p, color: *c }).collect();
    let Ok(gs) = rt_of(dc).CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
    let Ok(lb) = dc.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: pt(0.0, r.top), endPoint: pt(0.0, r.bottom) }, None, &gs) else { return };
    if ellipse {
        dc.FillEllipse(&ell(pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), (r.right - r.left) / 2.0, (r.bottom - r.top) / 2.0), &lb);
    } else {
        dc.FillRoundedRectangle(&comum::rr(r, rad, rad), &lb);
    }
}
/// gel do Aqua: azul (ligado) ou perolado (desligado), com o brilho forte na metade de cima
unsafe fn leo_gel(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, r: RectF, rad: f32, blue: bool, ellipse: bool) {
    let st = if blue {
        [(0.0, col(0.66, 0.80, 0.98, 1.0)), (0.5, col(0.38, 0.60, 0.93, 1.0)), (0.5, col(0.22, 0.45, 0.86, 1.0)), (1.0, col(0.56, 0.80, 1.0, 1.0))]
    } else {
        [(0.0, col(1.0, 1.0, 1.0, 1.0)), (0.5, col(0.94, 0.94, 0.94, 1.0)), (0.5, col(0.86, 0.86, 0.86, 1.0)), (1.0, col(0.98, 0.98, 0.98, 1.0))]
    };
    br.SetColor(&col(0.0, 0.0, 0.0, 0.10));
    if ellipse {
        dc.FillEllipse(&ell(pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0 + 1.0), (r.right - r.left) / 2.0, (r.bottom - r.top) / 2.0), br);
    } else {
        dc.FillRoundedRectangle(&comum::rr(rf(r.left, r.top + 1.0, r.right, r.bottom + 1.0), rad, rad), br);
    }
    leo_grad(dc, r, rad, &st, ellipse);
    br.SetColor(&if blue { col(0.12, 0.27, 0.58, 0.9) } else { col(0.0, 0.0, 0.0, 0.40) });
    let e = rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5);
    if ellipse {
        dc.DrawEllipse(&ell(pt((e.left + e.right) / 2.0, (e.top + e.bottom) / 2.0), (e.right - e.left) / 2.0, (e.bottom - e.top) / 2.0), br, 1.0, None);
    } else {
        dc.DrawRoundedRectangle(&comum::rr(e, rad - 0.5, rad - 0.5), br, 1.0, None);
    }
}
fn leo_fmt(size: f32, bold: bool, center: bool) -> IDWriteTextFormat {
    let f = ui::format_face("Lucida Sans Unicode", size, if bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL });
    unsafe {
        let _ = f.SetWordWrapping(if center { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
        if center {
            let _ = f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
        }
        trimming(&f);
    }
    f
}
unsafe fn trimming(f: &IDWriteTextFormat) {
    let t = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
    let dots = ui::dw().CreateEllipsisTrimmingSign(f).ok();
    let _ = f.SetTrimming(&t, dots.as_ref());
}
unsafe fn tile(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, p: &Pal, r: RectF) {
    let rt = rt_of(dc);
    if liquid::on() {
        let (h, w) = (r.bottom - r.top, r.right - r.left);
        let mut rad = (h / 2.0).min(24.0);
        // macOS 27: cantos maiores nos botões (~27) e no Tocando Agora (~28), menores em Tela e Som (~18)
        if liquid::golden() {
            rad = if w > 200.0 {
                18.0
            } else if h > 100.0 {
                28.0
            } else {
                (h / 2.0).min(27.0)
            };
        }
        liquid::tile(&rt, r, rad, ui::dark(), 1.0);
        return;
    }
    if liquid::leopard() {
        br.SetColor(&p.tile);
        dc.FillRoundedRectangle(&comum::rr(r, 5.0, 5.0), br);
        br.SetColor(&col(0.0, 0.0, 0.0, 0.13));
        dc.DrawRoundedRectangle(&comum::rr(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), 4.5, 4.5), br, 1.0, None);
        br.SetColor(&col(0.0, 0.0, 0.0, 0.07));
        dc.DrawLine(pt(r.left + 5.0, r.top + 1.5), pt(r.right - 5.0, r.top + 1.5), br, 1.0, None);
        return;
    }
    br.SetColor(&p.tile);
    dc.FillRoundedRectangle(&comum::rr(r, TILE_R, TILE_R), br);
    br.SetColor(&p.tile_line);
    dc.DrawRoundedRectangle(&comum::rr(rf(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), TILE_R, TILE_R), br, 1.0, None);
}
/// círculo de liga/desliga (azul quando ligado) com o símbolo branco
#[allow(clippy::too_many_arguments)]
unsafe fn circle(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, p: &Pal, cc: Ponto, r: f32, on: bool, sy: &str, fb: u16, on_color: Cor) {
    let rt = rt_of(dc);
    if liquid::leopard() {
        leo_gel(dc, br, rf(cc.x - r, cc.y - r, cc.x + r, cc.y + r), r, on, true);
        let s = r * 0.58;
        sym(dc, br, sy, fb, rf(cc.x - s, cc.y - s, cc.x + s, cc.y + s), if on { col(1.0, 1.0, 1.0, 1.0) } else { p.off_glyph });
        return;
    }
    if liquid::on() && !on {
        liquid::tile(&rt, rf(cc.x - r, cc.y - r, cc.x + r, cc.y + r), r, ui::dark(), 1.3);
    } else if liquid::on() {
        br.SetColor(&col(1.0, 1.0, 1.0, 0.97));
        dc.FillEllipse(&ell(cc, r, r), br);
        let s = r * 0.45; // o glifo ocupa ~45% do raio, como no Mac (era 0,62: grande demais, issue #99)
        sym(dc, br, sy, fb, rf(cc.x - s, cc.y - s, cc.x + s, cc.y + s), on_color);
        return;
    } else {
        br.SetColor(&if on { on_color } else { p.off });
        dc.FillEllipse(&ell(cc, r, r), br);
    }
    let s = r * 0.45; // idem (Sequoia e os círculos apagados do Tahoe)
    sym(dc, br, sy, fb, rf(cc.x - s, cc.y - s, cc.x + s, cc.y + s), if on { col(1.0, 1.0, 1.0, 1.0) } else { p.off_glyph });
}
/// controle deslizante grosso do Sequoia: trilho translúcido, parte cheia branca e botão redondo na ponta
unsafe fn slider(dc: &ID2D1DeviceContext, br: &ID2D1SolidColorBrush, p: &Pal, t: RectF, v: f32, sy: &str, fb: u16) {
    let h = t.bottom - t.top;
    let rad = h / 2.0;
    if liquid::leopard() {
        let (cy, s) = ((t.top + t.bottom) / 2.0, 7.0);
        sym(dc, br, sy, fb, rf(t.left, cy - s, t.left + 2.0 * s, cy + s), p.text2);
        let tr = rf(t.left + 2.0 * s + 10.0, cy - 3.0, t.right - 4.0, cy + 3.0);
        leo_grad(dc, tr, 3.0, &[(0.0, col(0.62, 0.62, 0.64, 1.0)), (1.0, col(0.86, 0.86, 0.87, 1.0))], false);
        let x = tr.left + v.clamp(0.0, 1.0) * (tr.right - tr.left);
        if x > tr.left + 1.0 {
            leo_grad(dc, rf(tr.left, tr.top, x, tr.bottom), 3.0, &[(0.0, col(0.30, 0.52, 0.90, 1.0)), (0.5, col(0.42, 0.66, 0.96, 1.0)), (1.0, col(0.62, 0.82, 1.0, 1.0))], false);
        }
        br.SetColor(&col(0.0, 0.0, 0.0, 0.35));
        dc.DrawRoundedRectangle(&comum::rr(rf(tr.left + 0.5, tr.top + 0.5, tr.right - 0.5, tr.bottom - 0.5), 2.5, 2.5), br, 1.0, None);
        leo_gel(dc, br, rf(x - 8.0, cy - 8.0, x + 8.0, cy + 8.0), 8.0, false, true);
        return;
    }
    if liquid::on() {
        let (cy, s, mid) = ((t.top + t.bottom) / 2.0, 8.0, (t.left + t.right) / 2.0);
        let tw = 219f32.min(t.right - t.left - 2.0 * (2.0 * s + 10.0));
        let tr = rf(mid - tw / 2.0, cy - 2.0, mid + tw / 2.0, cy + 2.0);
        sym(dc, br, sy, fb, rf(tr.left - 10.0 - 2.0 * s, cy - s, tr.left - 10.0, cy + s), p.text);
        sym(dc, br, sy, fb, rf(tr.right + 10.0, cy - s, tr.right + 10.0 + 2.0 * s, cy + s), p.text);
        br.SetColor(&track_color());
        dc.FillRoundedRectangle(&comum::rr(tr, 2.0, 2.0), br);
        let x = tr.left + v.clamp(0.0, 1.0) * (tr.right - tr.left);
        br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
        dc.FillRoundedRectangle(&comum::rr(rf(tr.left, tr.top, x.max(tr.left + 4.0), tr.bottom), 2.0, 2.0), br);
        return;
    }
    br.SetColor(&p.track);
    dc.FillRoundedRectangle(&comum::rr(t, rad, rad), br);
    let x = t.left + h + v * (t.right - t.left - h);
    br.SetColor(&p.fill);
    dc.FillRoundedRectangle(&comum::rr(rf(t.left, t.top, x, t.bottom), rad, rad), br);
    br.SetColor(&col(0.0, 0.0, 0.0, 0.18));
    dc.FillEllipse(&ell(pt(x - rad, (t.top + t.bottom) / 2.0 + 0.5), rad + 0.6, rad + 0.6), br);
    br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
    dc.FillEllipse(&ell(pt(x - rad, (t.top + t.bottom) / 2.0), rad, rad), br);
    let s = h * 0.30;
    sym(dc, br, sy, fb, rf(t.left + h * 0.5 - s, (t.top + t.bottom) / 2.0 - s, t.left + h * 0.5 + s, (t.top + t.bottom) / 2.0 + s), p.knob_icon);
}
/// trilho #E8E8E8 (claro) / #232323 (escuro), lido do ControlCenter.car (guia, seção 21)
fn track_color() -> Cor {
    if ui::dark() {
        col(0x23 as f32 / 255.0, 0x23 as f32 / 255.0, 0x23 as f32 / 255.0, 1.0)
    } else {
        col(0xE8 as f32 / 255.0, 0xE8 as f32 / 255.0, 0xE8 as f32 / 255.0, 1.0)
    }
}
fn motion() -> anim::Panel {
    if c().foto.is_some() {
        return anim::Panel::default();
    }
    let now = anim::now();
    if tahoe() {
        if c().open {
            anim::cc_in(now - c().open_at)
        } else {
            anim::cc_out(now - c().close_at)
        }
    } else if c().open {
        anim::panel_in(now - c().open_at)
    } else {
        anim::panel_out(now - c().close_at)
    }
}
fn push_opacity(dc: &ID2D1DeviceContext, op: f32, clip: Option<RectF>) {
    let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: clip.unwrap_or(rf(-1e7, -1e7, 1e7, 1e7)), geometricMask: std::mem::ManuallyDrop::new(None), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: op, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
    unsafe { dc.PushLayer(&lp, None) };
}
unsafe fn push_geo(dc: &ID2D1DeviceContext, g: &ID2D1Geometry, op: f32) {
    let lp = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(-1e7, -1e7, 1e7, 1e7), geometricMask: std::mem::ManuallyDrop::new(Some(g.clone())), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: mat::ident(), opacity: op, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
    dc.PushLayer(&lp, None);
}
/// a capa em cantos arredondados (preenchendo a caixa)
unsafe fn draw_art(dc: &ID2D1DeviceContext, art: RectF, rad: f32, side: f32) {
    let Some(b) = c().art.clone() else { return };
    let Ok(rg) = ui::d2d().CreateRoundedRectangleGeometry(&comum::rr(art, rad, rad)) else { return };
    push_geo(dc, &rg.cast().unwrap(), 1.0);
    let s = b.GetSize();
    let k = (side / s.width).max(side / s.height);
    let (cx, cy) = ((art.left + art.right) / 2.0, (art.top + art.bottom) / 2.0);
    dc.DrawBitmap(&b, Some(&rf(cx - s.width * k / 2.0, cy - s.height * k / 2.0, cx + s.width * k / 2.0, cy + s.height * k / 2.0)), 1.0, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None);
    dc.PopLayer();
}
fn refresh_art(dc: &ID2D1DeviceContext, st: &State) {
    if st.art_new {
        c().art = if st.art.is_empty() { None } else { ui::bitmap(&rt_of(dc), st.art_w, st.art_h, &st.art) };
    }
}
fn paint() {
    let cs = c();
    if !cs.open && !cs.closing && cs.foto.is_none() {
        return;
    }
    if tahoe() {
        paint_tahoe();
        return;
    }
    tglass_end(1.0, false);
    let k = sc();
    let (wpx, hpx) = ((PW * k).round() as i32, (panel_h() * k).round() as i32);
    if let Some(fp) = cs.foto {
        cs.s.foto_pos = fp;
    }
    let Some(dc) = ui::gpu_begin(&mut cs.s, wpx, hpx, k) else { return };
    unsafe {
        paint_sequoia(&dc, wpx);
    }
    ui::gpu_end(&mut cs.s);
    if cs.foto.is_some() {
        return;
    }
    let mo = motion();
    let (pvx, pvy) = (wpx as f32 * 0.80, 0.0);
    ui::gpu_scale(&cs.s, mo.scale, pvx, pvy);
    if cs.glass && !liquid::leopard() {
        backdrop::fade(cs.back, mo.fade, mo.scale, pvx, pvy);
    }
}
unsafe fn paint_sequoia(dc: &ID2D1DeviceContext, _wpx: i32) {
    let cs = c();
    let st = snapshot();
    refresh_art(dc, &st);
    let p = colors();
    let mo = motion();
    let Ok(br) = dc.CreateSolidColorBrush(&p.tint, None) else { return };
    let r_ = panel_r();
    let leo = liquid::leopard();
    let ph = panel_h();
    // na foto, o vidro da janela de baixo (o fundo desfocado do backdrop)
    if cs.foto.is_some() && !leo {
        backdrop::foto_vidro(dc, rf(0.0, 0.0, PW, ph), r_, p.tint);
    }
    push_opacity(dc, mo.fade, None);
    // Leopard: as fontes em Lucida (só durante este desenho)
    thread_local! {
        static LEO: (IDWriteTextFormat, IDWriteTextFormat, IDWriteTextFormat) = {
            let t = leo_fmt(10.0, false, true);
            unsafe {
                let _ = t.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                let _ = t.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, 12.0, 9.5);
            }
            (leo_fmt(13.0, true, false), leo_fmt(11.0, false, false), t)
        };
    }
    let (tf_bold, tf_small, tf_tile) = if leo { LEO.with(|l| (l.0.clone(), l.1.clone(), l.2.clone())) } else { (cs.tf_bold.clone().unwrap(), cs.tf_small.clone().unwrap(), cs.tf_tile.clone().unwrap()) };
    if leo {
        if !cs.back.0.is_null() && IsWindowVisible(cs.back).as_bool() {
            let _ = ShowWindow(cs.back, SW_HIDE);
        }
        // o menu do 10.5: preso embaixo da barra (topo reto), cantos de baixo arredondados
        if let Ok(pg) = ui::d2d().CreatePathGeometry() {
            if let Ok(sk) = pg.Open() {
                let (w_, h_) = (PW, ph);
                sk.BeginFigure(pt(0.0, 0.0), D2D1_FIGURE_BEGIN_FILLED);
                sk.AddLine(pt(w_, 0.0));
                sk.AddLine(pt(w_, h_ - r_));
                sk.AddArc(&D2D1_ARC_SEGMENT { point: pt(w_ - r_, h_), size: D2D_SIZE_F { width: r_, height: r_ }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL });
                sk.AddLine(pt(r_, h_));
                sk.AddArc(&D2D1_ARC_SEGMENT { point: pt(0.0, h_ - r_), size: D2D_SIZE_F { width: r_, height: r_ }, rotationAngle: 0.0, sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE, arcSize: D2D1_ARC_SIZE_SMALL });
                sk.EndFigure(D2D1_FIGURE_END_CLOSED);
                let _ = sk.Close();
                br.SetColor(&p.tint);
                dc.FillGeometry(&pg, &br, None);
                br.SetColor(&col(0.0, 0.0, 0.0, 0.28));
                dc.DrawGeometry(&pg, &br, 1.0, None);
            }
        }
    } else if !cs.glass && cs.foto.is_none() {
        dc.FillRoundedRectangle(&comum::rr(rf(0.0, 0.0, PW, ph), r_, r_), &br);
    }
    if leo {
    } else if liquid::on() {
        if !backdrop::liquid() {
            liquid::rim0(&rt_of(dc), rf(0.0, 0.0, PW, ph), r_, ui::dark());
        }
    } else {
        br.SetColor(&if ui::dark() { col(0.0, 0.0, 0.0, 0.45) } else { col(0.0, 0.0, 0.0, 0.12) });
        dc.DrawRoundedRectangle(&comum::rr(rf(0.5, 0.5, PW - 0.5, ph - 0.5), r_, r_), &br, 1.0, None);
        br.SetColor(&if ui::dark() { col(1.0, 1.0, 1.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.5) });
        dc.DrawRoundedRectangle(&comum::rr(rf(1.5, 1.5, PW - 1.5, ph - 1.5), r_ - 1.0, r_ - 1.0), &br, 1.0, None);
    }
    cs.hits.clear();
    let blue = col(0.04, 0.52, 1.0, 1.0);
    let hit = |id: HitId, r: RectF| c().hits.push(Hit { id, r, arg: -1 });
    // conectividade
    let conn = rf(M, M, M + COL, M + CONN_H);
    tile(dc, &br, &p, conn);
    let wifi_sub = if st.radio[0] == 0 {
        tr("Desligado")
    } else if !st.ssid.is_empty() {
        st.ssid.clone()
    } else if st.radio[0] == -1 {
        tr("Ethernet")
    } else {
        tr("Não conectado")
    };
    let bt_sub = match st.radio[1] {
        1 => tr("Ativado"),
        0 => tr("Desativado"),
        -1 => tr("Indisponível"),
        _ => "…".into(),
    };
    let air_sub = match st.airdrop {
        2 => tr("Todos"),
        1 => tr("Só Meus Dispositivos"),
        _ => tr("Desativado"),
    };
    let rows = [
        (HitId::WifiBtn, HitId::Wifi, "wifi", 0xE701u16, "Wi‑Fi".to_string(), wifi_sub, st.radio[0] == 1),
        (HitId::BtBtn, HitId::Bt, "proprio.bluetooth", 0xE702, "Bluetooth".into(), bt_sub, st.radio[1] == 1),
        (HitId::Airdrop, HitId::Airdrop, "dot.radiowaves.left.and.right", 0xE72D, "AirDrop".into(), air_sub, st.airdrop > 0),
    ];
    for (i, row) in rows.iter().enumerate() {
        let cy = conn.top + 26.0 + i as f32 * 44.0;
        let cc = pt(conn.left + 26.0, cy);
        circle(dc, &br, &p, cc, 15.0, row.6, row.2, row.3, blue);
        text(dc, &br, &row.4, rf(cc.x + 22.0, cy - 15.0, conn.right - 6.0, cy + 1.0), &tf_bold, p.text);
        text(dc, &br, &row.5, rf(cc.x + 22.0, cy + 1.0, conn.right - 6.0, cy + 15.0), &tf_small, p.text2);
        hit(row.0, rf(cc.x - 16.0, cy - 16.0, cc.x + 16.0, cy + 16.0));
        hit(row.1, rf(cc.x + 18.0, cy - 18.0, conn.right, cy + 18.0));
    }
    // Foco
    let x2 = M + COL + G;
    let focus = rf(x2, M, PW - M, M + 65.0);
    tile(dc, &br, &p, focus);
    circle(dc, &br, &p, pt(focus.left + 26.0, (focus.top + focus.bottom) / 2.0), 15.0, st.focus, "moon.fill", 0xE708, col(0.37, 0.36, 0.90, 1.0));
    text(dc, &br, &tr("Foco"), rf(focus.left + 48.0, focus.top, focus.right - 6.0, focus.bottom), &tf_bold, p.text);
    hit(HitId::Focus, focus);
    // Organizador Visual e Espelhar Tela
    let sw = (COL - G) / 2.0;
    let mc = rf(x2, M + 75.0, x2 + sw, M + CONN_H);
    let mir = rf(x2 + sw + G, M + 75.0, PW - M, M + CONN_H);
    for (r, sy, fb, label, id) in [(mc, "squares.leading.rectangle", 0xE7C4u16, tr("Organizador\nVisual"), HitId::Stage), (mir, "rectangle.on.rectangle", 0xEC15, tr("Espelhar\nTela"), HitId::Mirror)] {
        tile(dc, &br, &p, r);
        let aceso = id == HitId::Stage && palco::on();
        if aceso {
            if leo {
                leo_gel(dc, &br, r, 5.0, true, false);
            } else {
                br.SetColor(&col(0.04, 0.47, 1.0, 0.85));
                dc.FillRoundedRectangle(&comum::rr(r, 12.0, 12.0), &br);
            }
        }
        let cx = (r.left + r.right) / 2.0;
        sym(dc, &br, sy, fb, rf(cx - 10.0, r.top + 12.0, cx + 10.0, r.top + 28.0), if aceso { col(1.0, 1.0, 1.0, 1.0) } else { p.text });
        text(dc, &br, &label, rf(r.left + 2.0, r.top + 30.0, r.right - 2.0, r.bottom - 4.0), &tf_tile, p.text);
        hit(id, r);
    }
    // Tela (brilho)
    let mut y = M + CONN_H + G;
    let disp = rf(M, y, PW - M, y + BLOCK);
    tile(dc, &br, &p, disp);
    text(dc, &br, &tr("Tela"), rf(disp.left + 12.0, disp.top + 6.0, disp.right - 12.0, disp.top + 26.0), &tf_bold, p.text);
    hit(HitId::Display, rf(disp.left, disp.top, disp.right, disp.top + 28.0));
    let bt = rf(disp.left + 12.0, disp.top + 32.0, disp.right - 12.0, disp.top + 54.0);
    slider(dc, &br, &p, bt, if st.bright >= 0.0 { st.bright } else { 1.0 }, "sun.max", 0xE706);
    if st.bright >= 0.0 {
        hit(HitId::Bright, bt);
    }
    // Som e a saída de áudio
    y += BLOCK + G;
    let snd = rf(M, y, PW - M, y + BLOCK);
    tile(dc, &br, &p, snd);
    text(dc, &br, &tr("Som"), rf(snd.left + 12.0, snd.top + 6.0, snd.right - 12.0, snd.top + 26.0), &tf_bold, p.text);
    hit(HitId::Sound, rf(snd.left, snd.top, snd.right - 50.0, snd.top + 28.0));
    let vt = rf(snd.left + 12.0, snd.top + 32.0, snd.right - 50.0, snd.top + 54.0);
    slider(dc, &br, &p, vt, if st.mute { 0.0 } else { st.volume }, if st.mute || st.volume == 0.0 { "speaker.fill" } else { "speaker.wave.2.fill" }, 0xE767);
    hit(HitId::Volume, vt);
    let oc = pt(snd.right - 26.0, (vt.top + vt.bottom) / 2.0);
    circle(dc, &br, &p, oc, 14.0, false, "airplay.audio", 0xE7F5, blue);
    hit(HitId::Output, rf(oc.x - 16.0, oc.y - 16.0, oc.x + 16.0, oc.y + 16.0));
    // Tocando agora
    y += BLOCK + G;
    let med = rf(M, y, PW - M, y + BLOCK);
    tile(dc, &br, &p, med);
    let art = rf(med.left + 10.0, med.top + 10.0, med.left + 54.0, med.top + 54.0);
    if cs.art.is_some() && st.has_media {
        draw_art(dc, art, 7.0, 44.0);
    } else {
        br.SetColor(&p.off);
        dc.FillRoundedRectangle(&comum::rr(art, 7.0, 7.0), &br);
        sym(dc, &br, "music.note", 0xEC4F, rf(art.left + 13.0, art.top + 12.0, art.right - 13.0, art.bottom - 12.0), col(1.0, 0.24, 0.33, 1.0));
    }
    let title = if st.has_media && !st.title.is_empty() { st.title.clone() } else { tr("Nada tocando") };
    text(dc, &br, &title, rf(art.right + 10.0, if st.has_media { med.top + 14.0 } else { med.top }, med.right - 70.0, if st.has_media { med.top + 32.0 } else { med.bottom }), &tf_bold, p.text);
    if st.has_media {
        text(dc, &br, &st.artist, rf(art.right + 10.0, med.top + 32.0, med.right - 70.0, med.top + 48.0), &tf_small, p.text2);
    }
    let ctl = if st.has_media { p.text } else { p.text2 };
    let cy = (med.top + med.bottom) / 2.0;
    sym(dc, &br, if st.playing { "pause.fill" } else { "play.fill" }, 0xE768, rf(med.right - 58.0, cy - 8.0, med.right - 44.0, cy + 8.0), ctl);
    sym(dc, &br, "forward.fill", 0xE893, rf(med.right - 32.0, cy - 7.0, med.right - 12.0, cy + 7.0), ctl);
    hit(HitId::Play, rf(med.right - 64.0, med.top, med.right - 38.0, med.bottom));
    hit(HitId::Next, rf(med.right - 38.0, med.top, med.right, med.bottom));
    // Editar controles
    y += BLOCK + G;
    let ed = rf(M, y, M + EDIT, y + EDIT);
    tile(dc, &br, &p, ed);
    sym(dc, &br, "slider.horizontal.3", 0xE713, rf(ed.left + 11.0, ed.top + 12.0, ed.right - 11.0, ed.bottom - 12.0), p.text);
    hit(HitId::Edit, ed);
    dc.PopLayer();
}
/// o monitor em que a Central abriu (0: o principal)
static CC_MON: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
fn place() {
    let cs = c();
    if cs.wnd.0.is_null() {
        return;
    }
    let k = sc();
    let (wpx, hpx) = ((panel_w() * k).round() as i32, (panel_h() * k).round() as i32);
    unsafe {
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        // Discord (build-66): aberta pela barra de outro monitor, abre lá (abria sempre no principal)
        let prim = HMONITOR(CC_MON.load(Ordering::Relaxed) as *mut c_void);
        let prim = if prim.0.is_null() || !GetMonitorInfoW(prim, &mut mi).as_bool() { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) } else { prim };
        let _ = GetMonitorInfoW(prim, &mut mi);
        let barra = if mi.dwFlags & MONITORINFOF_PRIMARY != 0 { menubar::height() } else { menubar::reserved_on(prim) };
        let mut x = mi.rcMonitor.right - wpx - (8.0 * k).round() as i32;
        let mut y = mi.rcMonitor.top + barra + (6.0 * k).round() as i32;
        // Tahoe (seção 40): os módulos começam 12 abaixo da barra e terminam a 14 da borda direita
        if tahoe() {
            x = mi.rcMonitor.right - wpx - ((14.0 - T_M) * k).round() as i32;
            y = mi.rcMonitor.top + barra + ((12.0 - T_M) * k).round() as i32;
        }
        if liquid::leopard() {
            y = mi.rcMonitor.top + barra;
        }
        let baixo = menubar::reserved_bottom(prim);
        if baixo > 0 {
            y = mi.rcMonitor.top.max(mi.rcMonitor.bottom - baixo - hpx - (6.0 * k).round() as i32);
        }
        let _ = SetWindowPos(cs.wnd, HWND_TOPMOST, x, y, wpx, hpx, SWP_NOACTIVATE);
        let _ = SetWindowPos(cs.back, cs.wnd, x, y, wpx, hpx, SWP_NOACTIVATE | if liquid::leopard() { SET_WINDOW_POS_FLAGS(0) } else { SWP_SHOWWINDOW });
        if tahoe() && shell::setting("central_veu", "0") == "1" {
            veil_opacity(0.0);
            veil_show(RECT { left: x, top: y, right: x + wpx, bottom: y + hpx }, cs.back);
        } else {
            veil_hide();
        }
    }
    if cs.glass {
        if tahoe() {
            backdrop::set(cs.back, 0.0, 0.0, 0.0, colors().tint);
        } else {
            backdrop::set(cs.back, wpx as f32, hpx as f32, panel_r() * k, colors().tint);
        }
    }
}
// ---- Tahoe: módulo expandido no lugar (guia, seções 47, 53 e 55)
const FOCO_MODOS: [&str; 4] = ["Não Perturbe", "Trabalho", "Sono", "Reduzir Interrupções"];
fn detail_h() -> f32 {
    let cs = c();
    let ssid_vazio = with_st(|s| s.ssid.is_empty());
    let mut h = DET_TOP;
    match cs.detail {
        Some(Det::Wifi) => h += if ssid_vazio { 0.0 } else { DET_HEAD + DET_ROW } + 22.0 + cs.nets.len().clamp(1, 6) as f32 * DET_ROW,
        Some(Det::Bt) => h += DET_HEAD + cs.bts.len().clamp(1, 6) as f32 * DET_ROW,
        Some(Det::Foco) => h += 4.0 * DET_ROW,
        Some(Det::Tela) => h += 30.0 + 12.0 + 69.0,
        Some(Det::Som) => h += 30.0 + DET_HEAD + cs.det_outs.len().max(1) as f32 * DET_ROW,
        None => return 0.0,
    }
    h + DET_SEP + DET_LINK + 10.0
}
static DET_LOADING: AtomicBool = AtomicBool::new(false);
static DET_LIST: Mutex<(Vec<String>, Vec<BtDevice>)> = Mutex::new((Vec::new(), Vec::new()));
/// PR #178: Bluetooth com a bateria (a Central mostra, a barra de menus pode mostrar a dos escolhidos)
#[derive(Clone, Default)]
pub struct BtDevice {
    pub address: u64,
    pub name: String,
    pub connected: bool,
    /// -1: sem leitura
    pub battery: i32,
}
static BT_LOADING: AtomicBool = AtomicBool::new(false);
/// quando a lista do Bluetooth foi pedida (GetTickCount64)
static BT_READ_AT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// O Windows publica o nível no nó do dispositivo BLE ou no perfil Hands-Free clássico.
fn read_windows_bt_batteries(devices: &mut Vec<BtDevice>) {
    use comum::windows::Win32::Devices::DeviceAndDriverInstallation::*;
    use comum::windows::Win32::Devices::Properties::*;
    let battery_key = DEVPROPKEY { fmtid: GUID::from_values(0x104ea319, 0x6ee2, 0x4701, [0xbd, 0x47, 0x8d, 0xdb, 0xf4, 0x25, 0xbb, 0xe5]), pid: 2 };
    let address_key = DEVPROPKEY { fmtid: GUID::from_values(0x2bd67d8b, 0x8beb, 0x48d5, [0x87, 0xe0, 0x6c, 0xda, 0x34, 0x28, 0x04, 0x0a]), pid: 1 };
    let name_key = DEVPROPKEY { fmtid: GUID::from_values(0xb725f130, 0x47ef, 0x101a, [0xa5, 0xf1, 0x02, 0x60, 0x8c, 0x9e, 0xeb, 0xac]), pid: 10 };
    let flags = CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT;
    for en in ["BTHENUM", "BTHLE"] {
        let le = en == "BTHLE";
        let enw = HSTRING::from(en);
        unsafe {
            let mut count = 0u32;
            if CM_Get_Device_ID_List_SizeW(&mut count, &enw, flags) != CR_SUCCESS || count <= 1 {
                continue;
            }
            let mut ids = vec![0u16; count as usize];
            if CM_Get_Device_ID_ListW(&enw, &mut ids, flags) != CR_SUCCESS {
                continue;
            }
            for id in ids.split(|&c| c == 0).filter(|s| !s.is_empty()) {
                let idz: Vec<u16> = id.iter().copied().chain(std::iter::once(0)).collect();
                let mut node = 0u32;
                if CM_Locate_DevNodeW(&mut node, PCWSTR(idz.as_ptr()), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
                    continue;
                }
                let (mut status, mut problem) = (CM_DEVNODE_STATUS_FLAGS(0), CM_PROB(0));
                if CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) != CR_SUCCESS || (status.0 & DN_STARTED.0) == 0 || (status.0 & DN_DEVICE_DISCONNECTED.0) != 0 {
                    continue;
                }
                let mut ty = DEVPROPTYPE(0);
                let mut level = 0u8;
                let mut size = 1u32;
                if CM_Get_DevNode_PropertyW(node, &battery_key, &mut ty, Some(&mut level as *mut u8), &mut size, 0) != CR_SUCCESS || ty != DEVPROP_TYPE_BYTE || size != 1 || level > 100 {
                    continue;
                }
                let mut text = [0u16; 32];
                size = std::mem::size_of_val(&text) as u32;
                if CM_Get_DevNode_PropertyW(node, &address_key, &mut ty, Some(text.as_mut_ptr() as *mut u8), &mut size, 0) != CR_SUCCESS || ty != DEVPROP_TYPE_STRING {
                    continue;
                }
                let s = from_w(&text);
                if s.len() != 12 {
                    continue;
                }
                let Ok(address) = u64::from_str_radix(&s, 16) else { continue };
                if address == 0 {
                    continue;
                }
                if let Some(found) = devices.iter_mut().find(|d| d.address == address) {
                    if le || found.connected {
                        found.connected = true;
                        found.battery = level as i32;
                    }
                } else if le {
                    let mut name = [0u16; 256];
                    size = std::mem::size_of_val(&name) as u32;
                    if CM_Get_DevNode_PropertyW(node, &name_key, &mut ty, Some(name.as_mut_ptr() as *mut u8), &mut size, 0) == CR_SUCCESS && ty == DEVPROP_TYPE_STRING && name[0] != 0 {
                        devices.push(BtDevice { address, name: from_w(&name), connected: true, battery: level as i32 });
                    }
                }
            }
        }
    }
}
fn read_bt_battery(device: &comum::windows::Devices::Bluetooth::BluetoothLEDevice) -> i32 {
    use comum::windows::Devices::Bluetooth::BluetoothCacheMode;
    use comum::windows::Devices::Bluetooth::GenericAttributeProfile::*;
    use comum::windows::Foundation::AsyncStatus;
    let r = || -> Result<i32> {
        let services = device.GetGattServicesForUuidWithCacheModeAsync(GattServiceUuids::Battery()?, BluetoothCacheMode::Cached)?.get()?;
        if services.Status()? != GattCommunicationStatus::Success {
            return Ok(-1);
        }
        for service in services.Services()? {
            let chars = service.GetCharacteristicsForUuidWithCacheModeAsync(GattCharacteristicUuids::BatteryLevel()?, BluetoothCacheMode::Cached)?.get()?;
            if chars.Status()? != GattCommunicationStatus::Success {
                continue;
            }
            for ch in chars.Characteristics()? {
                let read = ch.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached)?;
                // até 2 s por leitura (o dispositivo pode estar dormindo)
                let t0 = unsafe { GetTickCount64() };
                while read.Status()? == AsyncStatus::Started && unsafe { GetTickCount64() } - t0 < 2000 {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                if read.Status()? != AsyncStatus::Completed {
                    let _ = read.Cancel();
                    continue;
                }
                let value = read.GetResults()?;
                if value.Status()? != GattCommunicationStatus::Success {
                    continue;
                }
                let buf = value.Value()?;
                if buf.Length()? != 1 {
                    continue;
                }
                let level = comum::windows::Storage::Streams::DataReader::FromBuffer(&buf)?.ReadByte()? as i32;
                if level <= 100 {
                    return Ok(level);
                }
            }
        }
        Ok(-1)
    };
    r().unwrap_or(-1)
}
/// os dispositivos BLE conectados (fones, controles...), com a bateria do Windows ou lida pelo GATT
fn add_bluetooth_devices(devices: &mut Vec<BtDevice>) {
    use comum::windows::Devices::Bluetooth::*;
    use comum::windows::Devices::Enumeration::*;
    use comum::windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
    unsafe {
        if RoInitialize(RO_INIT_MULTITHREADED).is_err() {
            return;
        }
    }
    let battery_key = HSTRING::from("System.Devices.BatteryLife");
    let mut r = || -> Result<()> {
        let selector = BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected)?;
        let props = comum::windows::Foundation::Collections::IIterable::<HSTRING>::try_from(vec![battery_key.clone()])?;
        let all = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&selector, &props, DeviceInformationKind::AssociationEndpoint)?.get()?;
        for info in all {
            let mut um = || -> Result<()> {
                let device = BluetoothLEDevice::FromIdAsync(&info.Id()?)?.get()?;
                if device.ConnectionStatus()? != BluetoothConnectionStatus::Connected {
                    return Ok(());
                }
                let address = device.BluetoothAddress()?;
                let i = match devices.iter().position(|d| d.address == address) {
                    Some(i) => i,
                    None => {
                        let name = info.Name()?.to_string();
                        if name.is_empty() {
                            return Ok(());
                        }
                        devices.push(BtDevice { address, name, connected: true, battery: -1 });
                        devices.len() - 1
                    }
                };
                devices[i].connected = true;
                if devices[i].battery < 0 {
                    let mut level = 255i32;
                    if let Ok(v) = info.Properties().and_then(|p| p.Lookup(&battery_key)) {
                        if let Ok(pv) = v.cast::<comum::windows::Foundation::IPropertyValue>() {
                            if let Ok(b) = pv.GetUInt8() {
                                level = b as i32;
                            }
                        }
                    }
                    devices[i].battery = if level <= 100 { level } else { read_bt_battery(&device) };
                }
                Ok(())
            };
            let _ = um(); // o dispositivo pode desconectar enquanto a lista está sendo lida
        }
        Ok(())
    };
    let _ = r(); // sem a enumeração BLE: fica a lista do Win32
    unsafe { RoUninitialize() };
}
fn load_detail_agora(kind: Det) {
    unsafe {
        if kind == Det::Wifi {
            let mut v: Vec<(String, u32)> = Vec::new();
            let (mut ver, mut h) = (0u32, HANDLE::default());
            if WlanOpenHandle(2, None, &mut ver, &mut h) == 0 {
                let mut list: *mut WLAN_INTERFACE_INFO_LIST = std::ptr::null_mut();
                if WlanEnumInterfaces(h, None, &mut list) == 0 && !list.is_null() {
                    for info in std::slice::from_raw_parts((*list).InterfaceInfo.as_ptr(), (*list).dwNumberOfItems as usize) {
                        let mut nl: *mut WLAN_AVAILABLE_NETWORK_LIST = std::ptr::null_mut();
                        if WlanGetAvailableNetworkList(h, &info.InterfaceGuid, 0, None, &mut nl) != 0 || nl.is_null() {
                            continue;
                        }
                        for n in std::slice::from_raw_parts((*nl).Network.as_ptr(), (*nl).dwNumberOfItems as usize) {
                            if n.dot11Ssid.uSSIDLength == 0 {
                                continue;
                            }
                            let name = String::from_utf8_lossy(&n.dot11Ssid.ucSSID[..n.dot11Ssid.uSSIDLength as usize]).into_owned();
                            if let Some(e) = v.iter_mut().find(|e| e.0 == name) {
                                e.1 = e.1.max(n.wlanSignalQuality);
                            } else {
                                v.push((name, n.wlanSignalQuality));
                            }
                        }
                        WlanFreeMemory(nl as *const c_void);
                    }
                    WlanFreeMemory(list as *const c_void);
                }
                WlanCloseHandle(h, None);
            }
            v.sort_by(|a, b| b.1.cmp(&a.1));
            let ss = with_st(|s| s.ssid.clone());
            DET_LIST.lock().unwrap().0 = v.into_iter().map(|e| e.0).filter(|n| *n != ss).collect();
        } else if kind == Det::Bt {
            let mut r: Vec<BtDevice> = Vec::new();
            let sp = BLUETOOTH_DEVICE_SEARCH_PARAMS { dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_SEARCH_PARAMS>() as u32, fReturnAuthenticated: TRUE, fReturnRemembered: TRUE, fReturnConnected: TRUE, ..Default::default() };
            let mut di = BLUETOOTH_DEVICE_INFO { dwSize: std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32, ..Default::default() };
            if let Ok(f) = BluetoothFindFirstDevice(&sp, &mut di) {
                loop {
                    if di.fRemembered.as_bool() || di.fAuthenticated.as_bool() {
                        r.push(BtDevice { address: di.Address.Anonymous.ullLong, name: from_w(&di.szName), connected: di.fConnected.as_bool(), battery: -1 });
                    }
                    di.dwSize = std::mem::size_of::<BLUETOOTH_DEVICE_INFO>() as u32;
                    if BluetoothFindNextDevice(f, &mut di).is_err() {
                        break;
                    }
                }
                let _ = BluetoothFindDeviceClose(f);
            }
            read_windows_bt_batteries(&mut r);
            if !shell::foto() {
                add_bluetooth_devices(&mut r); // (WinRT: só fora da foto, que roda na thread da interface)
            }
            r.sort_by(|a, b| b.connected.cmp(&a.connected));
            DET_LIST.lock().unwrap().1 = r;
        }
    }
}
fn load_detail(kind: Det) {
    let carregando: &'static AtomicBool = if kind == Det::Bt { &BT_LOADING } else { &DET_LOADING };
    if kind == Det::Bt {
        if BT_LOADING.swap(true, Ordering::Relaxed) {
            return;
        }
        BT_READ_AT.store(unsafe { GetTickCount64() }, Ordering::Relaxed);
    } else {
        DET_LOADING.store(true, Ordering::Relaxed);
    }
    if shell::foto() {
        load_detail_agora(kind);
        carregando.store(false, Ordering::Relaxed);
        pega_detail();
        return;
    }
    let w = c().wnd.0 as isize;
    std::thread::spawn(move || {
        load_detail_agora(kind);
        carregando.store(false, Ordering::Relaxed);
        unsafe {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(1), LPARAM(0));
        }
    });
}
fn pega_detail() {
    let l = DET_LIST.lock().unwrap();
    c().nets = l.0.clone();
    c().bts = l.1.clone();
}
fn open_detail(kind: Det, from: RectF) {
    let cs = c();
    cs.detail = Some(kind);
    cs.detail_at = anim::now();
    cs.detail_from = from;
    if kind == Det::Som {
        cs.det_outs = outputs();
    }
    if kind == Det::Wifi || kind == Det::Bt {
        load_detail(kind);
    }
    place();
    ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
}
fn close_detail() {
    if c().detail.is_none() {
        return;
    }
    c().detail = None;
    place();
}
/// o modo de Foco ligado (foco_modo) ou -1
fn foco_modo(focus: bool) -> i32 {
    if focus {
        shell::setting("foco_modo", "0").parse::<i32>().unwrap_or(0).clamp(0, 3)
    } else {
        -1
    }
}
/// 0..1: quanto o bloco apertado cresceu (escala ~1,06, mola ágil)
fn press_grow() -> f32 {
    let cs = c();
    if anim::reduce_motion() {
        return 0.0;
    }
    let now = anim::now();
    if cs.press.x >= 0.0 {
        return anim::spring(((now - cs.press_at) / 1000.0) as f32, 0.5, 0.85);
    }
    let t = ((now - cs.release_at) / 1000.0) as f32;
    if t < 0.6 {
        1.0 - anim::spring(t, 0.5, 0.85)
    } else {
        0.0
    }
}
fn paint_tahoe() {
    let cs = c();
    let k = sc();
    let (w_, h_) = (T_W, panel_h());
    let (wpx, hpx) = ((w_ * k).round() as i32, (h_ * k).round() as i32);
    if let Some(fp) = cs.foto {
        cs.s.foto_pos = fp;
    }
    let Some(dc) = ui::gpu_begin(&mut cs.s, wpx, hpx, k) else { return };
    let mo = motion();
    let mut pieces: Vec<backdrop::Piece> = Vec::new();
    unsafe {
        paint_tahoe_on(&dc, k, w_, mo.fade, &mut pieces);
    }
    ui::gpu_end(&mut cs.s);
    if cs.foto.is_some() {
        return;
    }
    let real = backdrop::real();
    tglass_end(mo.fade, !real);
    veil_opacity(mo.fade);
    let (cx, cy) = (wpx as f32 * 0.80, 0.0);
    ui::gpu_scale(&cs.s, mo.scale, cx, cy);
    if cs.glass {
        if real {
            backdrop::set_pieces(cs.back, wpx as f32, hpx as f32, &pieces, tahoe_tint(), 4.5);
        } else {
            backdrop::set(cs.back, 0.0, 0.0, 0.0, colors().tint);
        }
        backdrop::fade(cs.back, mo.fade, mo.scale, cx, cy);
    }
}
/// vidro "clear" da Central do macOS 26, medido na tela (seções 52 e 60): 31 % de um cinza 0,29 por cima do desfoque
fn tahoe_tint() -> Cor {
    if ui::dark() {
        col(0.29, 0.29, 0.30, 0.31)
    } else {
        col(0.27, 0.27, 0.28, 0.33)
    }
}
#[allow(clippy::too_many_lines)]
unsafe fn paint_tahoe_on(dc: &ID2D1DeviceContext, k: f32, w_: f32, fade: f32, pieces: &mut Vec<backdrop::Piece>) {
    let cs = c();
    let st = snapshot();
    refresh_art(dc, &st);
    let dark = ui::dark();
    let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) else { return };
    push_opacity(dc, fade, None);
    cs.hits.clear();
    tglass_begin();
    let white = col(1.0, 1.0, 1.0, 0.96);
    let white2 = col(1.0, 1.0, 1.0, 0.72);
    let tint = tahoe_tint();
    let blue = col(0.04, 0.52, 1.0, 1.0);
    let real = backdrop::real();
    let grow = press_grow();
    let em_foto = cs.foto.is_some();
    let (tf_bold, tf_small, tf_tile) = (cs.tf_bold.clone().unwrap(), cs.tf_small.clone().unwrap(), cs.tf_tile.clone().unwrap());
    let rt = rt_of(dc);
    // uma peça de vidro: vidro (Composição; na foto, o fundo desfocado) e contorno (D2D)
    let piece = |mut r: RectF, mut rad: f32, pieces: &mut Vec<backdrop::Piece>| {
        let cs = c();
        let hov = inside(&r, cs.hover);
        let prs = inside(&r, cs.press);
        if prs {
            cs.pressed_r = r;
        }
        if grow > 0.001 && cs.pressed_r.right > cs.pressed_r.left && r.left == cs.pressed_r.left && r.top == cs.pressed_r.top {
            let (gx, gy) = ((r.right - r.left) * 0.03 * grow, (r.bottom - r.top) * 0.03 * grow);
            r = rf(r.left - gx, r.top - gy, r.right + gx, r.bottom + gy);
            rad += gx.min(gy);
        }
        if em_foto {
            backdrop::foto_vidro(dc, r, rad, tint);
        } else {
            let pr = rf(r.left * k, r.top * k, r.right * k, r.bottom * k);
            if real {
                pieces.push(backdrop::Piece { r: pr, radius: rad * k, ..Default::default() });
            } else {
                tglass_rect(pr, rad * k, tint);
            }
        }
        br.SetColor(&col(1.0, 1.0, 1.0, if dark { 0.03 } else { 0.06 }));
        dc.FillRoundedRectangle(&comum::rr(r, rad, rad), &br);
        let (lpx, lpy) = if cs.luz.x >= 0.0 { (cs.luz.x, cs.luz.y) } else { (cs.hover.x, cs.hover.y) };
        let (lx, ly) = if hov { (((lpx - r.left) / (r.right - r.left).max(1.0)).clamp(0.0, 1.0), ((lpy - r.top) / (r.bottom - r.top).max(1.0)).clamp(0.0, 1.0)) } else { (-1.0, -1.0) };
        let spec = if hov {
            if prs || grow > 0.5 {
                1.3
            } else {
                1.0
            }
        } else {
            0.0
        };
        liquid::rim(&rt, r, rad, dark, 1.0, spec, lx, ly);
    };
    let circle_btn = |cc: Ponto, r: f32, on: bool, sy: &str, fb: u16, on_color: Cor| {
        if on {
            br.SetColor(&col(1.0, 1.0, 1.0, 0.98));
            dc.FillEllipse(&ell(cc, r, r), &br);
        }
        let s = r * 0.56;
        sym(dc, &br, sy, fb, rf(cc.x - s, cc.y - s, cc.x + s, cc.y + s), if on { on_color } else { white });
    };
    let hit = |id: HitId, r: RectF, arg: i32| c().hits.push(Hit { id, r, arg });
    let wifi_sub = if st.radio[0] == 0 {
        tr("Desligado")
    } else if !st.ssid.is_empty() {
        st.ssid.clone()
    } else if st.radio[0] == -1 {
        tr("Ethernet")
    } else {
        tr("Não conectado")
    };
    let bt_sub = match st.radio[1] {
        1 => tr("Ativado"),
        0 => tr("Desativado"),
        -1 => tr("Indisponível"),
        _ => "…".into(),
    };
    let air_sub = match st.airdrop {
        2 => tr("Todos"),
        1 => tr("Só Contatos"),
        _ => tr("Desativado"),
    };
    #[allow(clippy::too_many_arguments)]
    let capsule = |r: RectF, btn: HitId, txt: HitId, sy: &str, fb: u16, title: &str, sub: &str, on: bool, on_color: Cor, pieces: &mut Vec<backdrop::Piece>| {
        piece(r, (r.bottom - r.top) / 2.0, pieces);
        let cc = pt(r.left + T_CAP / 2.0, (r.top + r.bottom) / 2.0);
        circle_btn(cc, 21.0, on, sy, fb, on_color);
        if sub.is_empty() {
            text(dc, &br, title, rf(cc.x + 28.0, r.top, r.right - 10.0, r.bottom), &tf_bold, white);
        } else {
            text(dc, &br, title, rf(cc.x + 28.0, cc.y - 16.0, r.right - 10.0, cc.y + 1.0), &tf_bold, white);
            // vibrancy (seção 1.2): o texto secundário escuro é "plus-lighter"
            if dark {
                dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_ADD);
                text(dc, &br, sub, rf(cc.x + 28.0, cc.y + 1.0, r.right - 10.0, cc.y + 16.0), &tf_small, col(1.0, 1.0, 1.0, 0.55));
                dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
            } else {
                text(dc, &br, sub, rf(cc.x + 28.0, cc.y + 1.0, r.right - 10.0, cc.y + 16.0), &tf_small, white2);
            }
        }
        hit(btn, rf(cc.x - 22.0, cc.y - 22.0, cc.x + 22.0, cc.y + 22.0), -1);
        if txt != btn {
            hit(txt, rf(cc.x + 24.0, r.top, r.right, r.bottom), -1);
        }
    };
    let circle_c = |r: RectF, id: HitId, sy: &str, fb: u16, on: bool, on_color: Cor, arg: i32, pieces: &mut Vec<backdrop::Piece>| {
        let cr = (r.right - r.left).min(r.bottom - r.top) / 2.0;
        let cc = pt((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        piece(rf(cc.x - cr, cc.y - cr, cc.x + cr, cc.y + cr), cr, pieces);
        circle_btn(cc, if on { cr - 1.0 } else { cr }, on, sy, fb, on_color);
        hit(id, rf(cc.x - cr, cc.y - cr, cc.x + cr, cc.y + cr), arg);
    };
    let now_playing = |med: RectF, pieces: &mut Vec<backdrop::Piece>| {
        piece(med, 30.0, pieces);
        let art = rf(med.left + 16.0, med.top + 14.0, med.left + 62.0, med.top + 60.0);
        if c().art.is_some() && st.has_media {
            draw_art(dc, art, 9.0, 46.0);
        } else {
            br.SetColor(&col(1.0, 1.0, 1.0, 0.16));
            dc.FillRoundedRectangle(&comum::rr(art, 9.0, 9.0), &br);
        }
        let title = if st.has_media && !st.title.is_empty() { st.title.clone() } else { tr("Nada Tocando") };
        text(dc, &br, &title, rf(med.left + 16.0, med.top + 66.0, med.right - 12.0, med.top + 84.0), &tf_bold, white);
        if st.has_media {
            text(dc, &br, &st.artist, rf(med.left + 16.0, med.top + 84.0, med.right - 12.0, med.top + 100.0), &tf_small, white2);
        }
        let (my, mcx) = (med.bottom - 22.0, (med.left + med.right) / 2.0);
        let ctl = if st.has_media { white } else { white2 };
        sym(dc, &br, "backward.fill", 0xE892, rf(mcx - 46.0, my - 7.0, mcx - 26.0, my + 7.0), ctl);
        sym(dc, &br, if st.playing { "pause.fill" } else { "play.fill" }, 0xE768, rf(mcx - 8.0, my - 9.0, mcx + 8.0, my + 9.0), ctl);
        sym(dc, &br, "forward.fill", 0xE893, rf(mcx + 26.0, my - 7.0, mcx + 46.0, my + 7.0), ctl);
        hit(HitId::Prev, rf(mcx - 54.0, my - 18.0, mcx - 20.0, my + 18.0), -1);
        hit(HitId::Play, rf(mcx - 18.0, my - 18.0, mcx + 18.0, my + 18.0), -1);
        hit(HitId::Next, rf(mcx + 20.0, my - 18.0, mcx + 54.0, my + 18.0), -1);
    };
    let draw_track = |tr_: RectF, kx: f32| {
        br.SetColor(&track_color());
        dc.FillRoundedRectangle(&comum::rr(tr_, 2.5, 2.5), &br);
        br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
        dc.FillRoundedRectangle(&comum::rr(rf(tr_.left, tr_.top, kx.max(tr_.left + 5.0), tr_.bottom), 2.5, 2.5), &br);
    };
    // Tela e Som: blocos largos com trilho fino e ícone nas duas pontas
    #[allow(clippy::too_many_arguments)]
    let bar = |r: RectF, label: &str, head: HitId, track: HitId, v: f32, sl: &str, fl: u16, sr: &str, fr: u16, output: bool, pieces: &mut Vec<backdrop::Piece>| {
        piece(r, 26.0, pieces);
        text(dc, &br, label, rf(r.left + 16.0, r.top + 8.0, r.right - 16.0, r.top + 28.0), &tf_bold, white);
        hit(head, rf(r.left, r.top, r.right - if output { 50.0 } else { 0.0 }, r.top + 28.0), -1);
        let (cy, right) = (r.top + 43.0, r.right - if output { 48.0 } else { 16.0 });
        sym(dc, &br, sl, fl, rf(r.left + 14.0, cy - 6.5, r.left + 27.0, cy + 6.5), white);
        sym(dc, &br, sr, fr, rf(right - 16.0, cy - 8.0, right, cy + 8.0), white);
        let tr_ = rf(r.left + 36.0, cy - 2.5, right - 26.0, cy + 2.5);
        let kx = tr_.left + KN_W / 2.0 + v.clamp(0.0, 1.0) * (tr_.right - tr_.left - KN_W);
        draw_track(tr_, kx);
        let ki = if track == HitId::Bright { 0 } else { 1 };
        let cs = c();
        // macOS 27: o botão aparece com o ponteiro em cima (fade) e arrastando vira lente (issue #20)
        let k_vis = if liquid::golden() { cs.k_hover[ki].max(cs.k_press[ki]) } else { 1.0 };
        if k_vis > 0.001 {
            if k_vis < 0.999 {
                push_opacity(dc, k_vis, None);
            }
            let prs = cs.k_press[ki].clamp(0.0, 1.0);
            let gr = 1.0 + (KN_LENS - 1.0) * prs;
            let (kw, kh) = (KN_W * gr * (1.0 + cs.k_stretch[ki]), KN_H * gr * (1.0 - cs.k_stretch[ki] * 0.35));
            let krad = kh / 2.0;
            let kr = rf(kx - kw / 2.0, cy - kh / 2.0, kx + kw / 2.0, cy + kh / 2.0);
            let krr = comum::rr(kr, krad, krad);
            for sdw in (1..=3).rev() {
                let g = sdw as f32 * 1.1;
                br.SetColor(&col(0.0, 0.0, 0.0, (0.12 + 0.06 * prs) / (sdw + 1) as f32));
                dc.FillRoundedRectangle(&comum::rr(rf(kr.left - g, kr.top - g + 1.5, kr.right + g, kr.bottom + g + 1.5), krad + g, krad + g), &br);
            }
            if prs < 0.999 {
                br.SetColor(&col(1.0, 1.0, 1.0, 1.0 - prs));
                dc.FillRoundedRectangle(&krr, &br);
            }
            if prs > 0.001 {
                if let Ok(geo) = ui::d2d().CreateRoundedRectangleGeometry(&krr) {
                    push_geo(dc, &geo.cast().unwrap(), prs);
                    br.SetColor(&col(1.0, 1.0, 1.0, if dark { 0.10 } else { 0.28 }));
                    dc.FillRoundedRectangle(&krr, &br);
                    let mut old = Matrix3x2::default();
                    dc.GetTransform(&mut old);
                    dc.SetTransform(&mat::mul(&mat::scale(1.18, 1.9, kx, cy), &old)); // refração: o trilho ampliado
                    draw_track(tr_, kx);
                    dc.SetTransform(&old);
                    vidro::borda(&rt, kr, krad, 1.0, dark, 1.2, true, 1.0, -1.0, -1.0);
                    dc.PopLayer();
                }
            }
            if k_vis < 0.999 {
                dc.PopLayer();
            }
        }
        hit(track, rf(tr_.left - 2.0, cy - 14.0, tr_.right + 2.0, cy + 14.0), -1);
        if output {
            let oc = pt(r.right - 26.0, cy);
            br.SetColor(&col(1.0, 1.0, 1.0, 0.20));
            dc.FillEllipse(&ell(oc, 14.0, 14.0), &br);
            sym(dc, &br, "airplay.audio", 0xE7F5, rf(oc.x - 8.0, oc.y - 8.0, oc.x + 8.0, oc.y + 8.0), white);
            hit(HitId::Output, rf(oc.x - 16.0, oc.y - 16.0, oc.x + 16.0, oc.y + 16.0), -1);
        }
    };
    if let Some(det) = cs.detail {
        // o bloco de origem cresce até a largura toda e a altura do conteúdo (mola ~0,25 s, sem quique)
        let e = if anim::reduce_motion() || em_foto { 1.0 } else { anim::spring(((anim::now() - cs.detail_at) / 1000.0) as f32, 0.22, 0.92).min(1.0) };
        let full = rf(T_M, T_M, w_ - T_M, T_M + detail_h());
        let lerp = |a: f32, b: f32| a + (b - a) * e;
        let f0 = cs.detail_from;
        let prr = rf(lerp(f0.left, full.left), lerp(f0.top, full.top), lerp(f0.right, full.right), lerp(f0.bottom, full.bottom));
        hit(HitId::DetPanel, prr, -1);
        piece(prr, 26.0, pieces);
        let ca = ((e - 0.35) / 0.65).clamp(0.0, 1.0);
        push_opacity(dc, ca, Some(prr));
        let (l_, r_) = (full.left + 14.0, full.right - 14.0);
        thread_local!(static TF_T: IDWriteTextFormat = ui::fmt(16.0, DWRITE_FONT_WEIGHT_BOLD));
        let tf_t = TF_T.with(|t| t.clone());
        // as linhas do detalhe (nome, "Ajustes de…", "Nenhuma rede…") à esquerda e no meio da altura, como no Mac:
        // com o formato dos blocos (centrado, em cima) o nome ficava solto no meio (teste ao vivo, 27/11/2026)
        thread_local!(static TF_ROW: IDWriteTextFormat = ui::fmt(13.0, DWRITE_FONT_WEIGHT_NORMAL));
        let tf_row = TF_ROW.with(|t| t.clone());
        let titles = ["Wi‑Fi", "Bluetooth", "Foco", "Tela", "Som"];
        text(dc, &br, &tr(titles[det as usize]), rf(l_, full.top + 10.0, r_ - 60.0, full.top + 34.0), &tf_t, white);
        let sw = |on: bool| {
            let s = rf(r_ - 54.0, full.top + 10.0, r_, full.top + 34.0);
            br.SetColor(&if on { blue } else { col(1.0, 1.0, 1.0, 0.22) });
            dc.FillRoundedRectangle(&comum::rr(s, 12.0, 12.0), &br);
            let kx = if on { s.right - 20.0 } else { s.left + 20.0 };
            br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
            dc.FillRoundedRectangle(&comum::rr(rf(kx - 18.0, s.top + 2.0, kx + 18.0, s.bottom - 2.0), 10.0, 10.0), &br);
            hit(HitId::DetSwitch, s, -1);
        };
        let mut y = full.top + DET_TOP;
        let head = |s: &str, y: &mut f32| {
            text(dc, &br, s, rf(l_, *y, r_, *y + DET_HEAD), &tf_small, white2);
            *y += DET_HEAD;
        };
        #[allow(clippy::too_many_arguments)]
        let row = |name: &str, sy: &str, fb: u16, on: bool, on_color: Cor, arg: i32, lock: bool, y: &mut f32| {
            let cy = *y + DET_ROW / 2.0;
            let cc = pt(l_ + 13.0, cy);
            br.SetColor(&if on { on_color } else { col(1.0, 1.0, 1.0, 0.18) });
            dc.FillEllipse(&ell(cc, 13.0, 13.0), &br);
            sym(dc, &br, sy, fb, rf(cc.x - 7.0, cy - 7.0, cc.x + 7.0, cy + 7.0), white);
            text(dc, &br, name, rf(l_ + 34.0, *y, r_ - if lock { 22.0 } else { 0.0 }, *y + DET_ROW), &tf_row, white);
            if lock {
                sym(dc, &br, "lock.fill", 0xE72E, rf(r_ - 14.0, cy - 6.0, r_ - 2.0, cy + 6.0), white2);
            }
            hit(HitId::DetRow, rf(full.left + 4.0, *y, full.right - 4.0, *y + DET_ROW), arg);
            *y += DET_ROW;
        };
        let tail = |link: &str, y: &mut f32| {
            br.SetColor(&col(1.0, 1.0, 1.0, 0.14));
            dc.FillRectangle(&rf(l_, *y + 5.0, r_, *y + 5.0 + 1.0 / k), &br);
            *y += DET_SEP;
            text(dc, &br, link, rf(l_, *y, r_, *y + DET_LINK), &tf_row, white);
            hit(HitId::DetSet, rf(full.left + 4.0, *y, full.right - 4.0, *y + DET_LINK), -1);
        };
        let sliderd = |track: HitId, v: f32, sl: &str, fl: u16, sr: &str, fr: u16, y: &mut f32| {
            let cy = *y + 12.0;
            sym(dc, &br, sl, fl, rf(l_, cy - 7.0, l_ + 14.0, cy + 7.0), white);
            sym(dc, &br, sr, fr, rf(r_ - 16.0, cy - 8.0, r_, cy + 8.0), white);
            let tr_ = rf(l_ + 24.0, cy - 2.5, r_ - 26.0, cy + 2.5);
            let kx = tr_.left + KN_W / 2.0 + v.clamp(0.0, 1.0) * (tr_.right - tr_.left - KN_W);
            draw_track(tr_, kx);
            dc.FillRoundedRectangle(&comum::rr(rf(kx - KN_W / 2.0, cy - KN_H / 2.0, kx + KN_W / 2.0, cy + KN_H / 2.0), KN_H / 2.0, KN_H / 2.0), &br);
            hit(track, rf(tr_.left - 2.0, cy - 14.0, tr_.right + 2.0, cy + 14.0), -1);
            *y += 30.0;
        };
        let (nets, bts) = (cs.nets.clone(), cs.bts.clone());
        let loading = DET_LOADING.load(Ordering::Relaxed);
        match det {
            Det::Wifi => {
                sw(st.radio[0] == 1);
                if !st.ssid.is_empty() {
                    head(&tr("Rede Conhecida"), &mut y);
                    row(&st.ssid, "wifi", 0xE701, true, blue, -1, true, &mut y);
                }
                text(dc, &br, &tr("Outras Redes"), rf(l_, y, r_, y + 22.0), &tf_bold, white2);
                y += 22.0;
                if nets.is_empty() {
                    text(dc, &br, &tr(if loading { "Procurando…" } else { "Nenhuma rede encontrada" }), rf(l_, y, r_, y + DET_ROW), &tf_row, white2);
                    y += DET_ROW;
                }
                for (i, n) in nets.iter().take(6).enumerate() {
                    row(n, "wifi", 0xE701, false, blue, i as i32, true, &mut y);
                }
                tail(&tr("Ajustes de Wi‑Fi…"), &mut y);
            }
            Det::Bt => {
                sw(st.radio[1] == 1);
                head(&tr("Dispositivos"), &mut y);
                if bts.is_empty() {
                    text(dc, &br, &tr(if BT_LOADING.load(Ordering::Relaxed) { "Procurando…" } else { "Nenhum dispositivo" }), rf(l_, y, r_, y + DET_ROW), &tf_row, white2);
                    y += DET_ROW;
                }
                for (i, b) in bts.iter().take(6).enumerate() {
                    let ligado = st.radio[1] == 1;
                    let label = if ligado && b.connected && b.battery >= 0 { format!("{}%  {}", b.battery, b.name) } else { b.name.clone() };
                    row(&label, "headphones", 0xE702, b.connected && ligado, blue, i as i32, false, &mut y);
                }
                tail(&tr("Ajustes de Bluetooth…"), &mut y);
            }
            Det::Foco => {
                let cur = foco_modo(st.focus);
                let syms = ["moon.fill", "briefcase.fill", "bed.double.fill", "person.crop.circle.fill"];
                for i in 0..4 {
                    row(&tr(FOCO_MODOS[i]), syms[i], 0xE708, cur == i as i32, col(0.37, 0.36, 0.90, 1.0), i as i32, false, &mut y);
                }
                tail(&tr("Ajustes de Foco…"), &mut y);
            }
            Det::Tela => {
                sliderd(HitId::Bright, if st.bright >= 0.0 { st.bright } else { 1.0 }, "sun.min", 0xE706, "sun.max", 0xE706, &mut y);
                y += 12.0;
                let cw = (r_ - l_ - 14.0) / 2.0;
                let card = |cr: RectF, sy: &str, fb: u16, name: &str, on: bool, id: HitId| {
                    br.SetColor(&col(1.0, 1.0, 1.0, if on { 0.30 } else { 0.12 }));
                    dc.FillRoundedRectangle(&comum::rr(cr, 14.0, 14.0), &br);
                    sym(dc, &br, sy, fb, rf(cr.left + 12.0, cr.top + 10.0, cr.left + 32.0, cr.top + 30.0), white);
                    text(dc, &br, name, rf(cr.left + 12.0, cr.bottom - 28.0, cr.right - 8.0, cr.bottom - 8.0), &tf_tile, white);
                    hit(id, cr, -1);
                };
                card(rf(l_, y, l_ + cw, y + 69.0), "circle.lefthalf.filled", 0xE793, &tr("Modo Escuro"), dark, HitId::Dark);
                card(rf(r_ - cw, y, r_, y + 69.0), "sun.max", 0xE706, "Night Shift", false, HitId::Night);
                y += 69.0;
                tail(&tr("Ajustes de Tela…"), &mut y);
            }
            Det::Som => {
                sliderd(HitId::Volume, if st.mute { 0.0 } else { st.volume }, "speaker.fill", 0xE74F, "speaker.wave.3.fill", 0xE767, &mut y);
                head(&tr("Saída"), &mut y);
                for (i, o) in cs.det_outs.clone().iter().enumerate() {
                    row(&o.name, "speaker.wave.2.fill", 0xE767, o.def, blue, i as i32, false, &mut y);
                }
                tail(&tr("Ajustes de Som…"), &mut y);
            }
        }
        dc.PopLayer();
    } else {
        let (mut slots, body_h) = layout_cc();
        if cs.drag_active {
            let did = cs.drag_id.clone();
            slots.sort_by_key(|s| s.c.id == did); // o arrastado por último (por cima)
        }
        for sl in &slots {
            let id = sl.c.id;
            let mut r = sl.r;
            if cs.drag_active && id == cs.drag_id {
                let (hw, hh) = ((r.right - r.left) / 2.0, (r.bottom - r.top) / 2.0);
                r = rf(cs.drag_pt.x - hw, cs.drag_pt.y - hh, cs.drag_pt.x + hw, cs.drag_pt.y + hh);
            }
            match id {
                "wifi" => capsule(r, HitId::WifiBtn, HitId::Wifi, sl.c.sym, sl.c.fb, "Wi‑Fi", &wifi_sub, st.radio[0] == 1, blue, pieces),
                "bluetooth" => capsule(r, HitId::BtBtn, HitId::Bt, sl.c.sym, sl.c.fb, "Bluetooth", &bt_sub, st.radio[1] == 1, blue, pieces),
                "airdrop" => capsule(r, HitId::Airdrop, HitId::Airdrop, sl.c.sym, sl.c.fb, "AirDrop", &air_sub, st.airdrop > 0, blue, pieces),
                "foco" => capsule(r, HitId::Focus, HitId::FocusText, sl.c.sym, sl.c.fb, &tr("Foco"), "", st.focus, col(0.37, 0.36, 0.90, 1.0), pieces),
                "tocando" => now_playing(r, pieces),
                "tela" => bar(r, &tr("Tela"), HitId::Display, HitId::Bright, if st.bright >= 0.0 { st.bright } else { 1.0 }, "sun.min", 0xE706, "sun.max", 0xE706, false, pieces),
                "som" => bar(r, &tr("Som"), HitId::Sound, HitId::Volume, if st.mute { 0.0 } else { st.volume }, "speaker.fill", 0xE74F, "speaker.wave.3.fill", 0xE767, true, pieces),
                "mission" => circle_c(r, HitId::Mission, sl.c.sym, sl.c.fb, false, blue, -1, pieces),
                "organizador" => circle_c(r, HitId::Stage, sl.c.sym, sl.c.fb, palco::on(), blue, -1, pieces),
                "espelhar" => circle_c(r, HitId::Mirror, sl.c.sym, sl.c.fb, false, blue, -1, pieces),
                "escuro" => circle_c(r, HitId::Dark, sl.c.sym, sl.c.fb, dark, col(0.1, 0.1, 0.12, 1.0), -1, pieces),
                "captura" => circle_c(r, HitId::Shot, sl.c.sym, sl.c.fb, false, blue, -1, pieces),
                _ => circle_c(r, HitId::Extra, sl.c.sym, sl.c.fb, false, blue, sl.idx as i32, pieces),
            }
        }
        let mut y_end = body_h;
        if cs.editing {
            // lugares vazios (círculos apagados) onde os controles novos entram
            for rr in 0..EDIT_ROWS {
                for kk in 0..4 {
                    let cx = T_M + kk as f32 * (T_CELL + T_G) + T_CELL / 2.0;
                    let cyy = y_end + T_G + rr as f32 * (T_CAP + T_G) + T_CAP / 2.0;
                    let cr = T_CAP / 2.0 - 2.0;
                    br.SetColor(&col(1.0, 1.0, 1.0, if dark { 0.06 } else { 0.14 }));
                    dc.FillEllipse(&ell(pt(cx, cyy), cr, cr), &br);
                    br.SetColor(&col(1.0, 1.0, 1.0, if dark { 0.14 } else { 0.30 }));
                    dc.DrawEllipse(&ell(pt(cx, cyy), cr - 0.5, cr - 0.5), &br, 1.0, None);
                }
            }
            y_end += EDIT_ROWS as f32 * (T_CAP + T_G);
            // o "−" de cada controle
            for sl in &slots {
                if cs.drag_active && cs.drag_id == sl.c.id {
                    continue;
                }
                let rr = if sl.c.w == 1 && sl.c.h == 1 { (sl.r.right - sl.r.left) / 2.0 } else { 26f32.min((sl.r.bottom - sl.r.top) / 2.0) };
                let mc = pt(sl.r.left + rr * 0.29 + 2.0, sl.r.top + rr * 0.29 + 2.0);
                br.SetColor(&col(0.42, 0.42, 0.45, 0.96));
                dc.FillEllipse(&ell(mc, 10.0, 10.0), &br);
                br.SetColor(&col(1.0, 1.0, 1.0, 0.9));
                dc.DrawEllipse(&ell(mc, 10.0, 10.0), &br, 1.0, None);
                dc.FillRectangle(&rf(mc.x - 5.0, mc.y - 1.0, mc.x + 5.0, mc.y + 1.0), &br);
                hit(HitId::Remove, rf(mc.x - 13.0, mc.y - 13.0, mc.x + 13.0, mc.y + 13.0), sl.idx as i32);
            }
        }
        // Editar Controles (pílula de 112 × 24); editando: Concluído
        let y7 = y_end + T_G;
        let ed_label = tr(if cs.editing { "Concluído" } else { "Editar Controles" });
        let ew = 112.0;
        let ed = rf(w_ / 2.0 - ew / 2.0, y7, w_ / 2.0 + ew / 2.0, y7 + T_EDIT);
        piece(ed, T_EDIT / 2.0, pieces);
        let _ = tf_tile.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
        text(dc, &br, &ed_label, ed, &tf_tile, white);
        let _ = tf_tile.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        hit(HitId::Edit, ed, -1);
    }
    dc.PopLayer();
}
// ---- galeria de controles (Editar Controles do macOS 26): janela de vidro ao lado da Central
struct Gal {
    w: HWND,
    back: HWND,
    press_item: i32,
    press_pt: Ponto,
    dragging: bool,
    s: ui::GpuSurface,
    glass: bool,
    open: bool,
    cat: String,
    query: String,
    scroll: f32,
    content_h: f32,
    hits: Vec<(i32, i32, RectF)>,
    cats: Vec<&'static str>,
    tf: Option<[IDWriteTextFormat; 5]>,
}
static GAL: Global<Option<Gal>> = Global::new(None);
fn gal() -> &'static mut Gal {
    GAL.get().get_or_insert_with(|| Gal { w: HWND::default(), back: HWND::default(), press_item: -1, press_pt: pt(0.0, 0.0), dragging: false, s: ui::GpuSurface::default(), glass: false, open: false, cat: String::new(), query: String::new(), scroll: 0.0, content_h: 0.0, hits: Vec::new(), cats: Vec::new(), tf: None })
}
const GW: f32 = 600.0;
const GH: f32 = 520.0;
const SW_: f32 = 184.0;
const FOOT: f32 = 48.0;
fn gal_match(ct: &Ctl) -> bool {
    let g = gal();
    if !g.cat.is_empty() && g.cat != ct.cat {
        return false;
    }
    g.query.is_empty() || tr(ct.name).to_lowercase().contains(&g.query.to_lowercase())
}
fn gal_paint() {
    let g = gal();
    if !g.open {
        return;
    }
    let k = ui::scale(g.w);
    let (wpx, hpx) = ((GW * k).round() as i32, (GH * k).round() as i32);
    let Some(dc) = ui::gpu_begin(&mut g.s, wpx, hpx, k) else { return };
    unsafe {
        let dark = ui::dark();
        let Ok(br) = dc.CreateSolidColorBrush(&col(1.0, 1.0, 1.0, 1.0), None) else { return };
        let [tf_label, tf_side, tf_head, tf_foot, tf_btn] = g.tf.clone().unwrap();
        let tx = if dark { col(1.0, 1.0, 1.0, 0.94) } else { col(0.0, 0.0, 0.0, 0.86) };
        let tx2 = if dark { col(1.0, 1.0, 1.0, 0.55) } else { col(0.0, 0.0, 0.0, 0.5) };
        // como as folhas do macOS 26: fundo bem mais opaco por cima do desfoque (issue #8)
        br.SetColor(&if !g.glass {
            if dark {
                col(0.16, 0.16, 0.17, 0.96)
            } else {
                col(0.96, 0.96, 0.97, 0.97)
            }
        } else if dark {
            col(0.14, 0.14, 0.16, 0.78)
        } else {
            col(0.97, 0.97, 0.98, 0.80)
        });
        dc.FillRoundedRectangle(&comum::rr(rf(0.0, 0.0, GW, GH), 24.0, 24.0), &br);
        br.SetColor(&if dark { col(0.0, 0.0, 0.0, 0.14) } else { col(1.0, 1.0, 1.0, 0.30) });
        dc.FillRoundedRectangle(&comum::rr(rf(8.0, 8.0, SW_, GH - 8.0), 16.0, 16.0), &br);
        g.hits.clear();
        let sr = rf(18.0, 18.0, SW_ - 10.0, 46.0);
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(1.0, 1.0, 1.0, 0.75) });
        dc.FillRoundedRectangle(&comum::rr(sr, 14.0, 14.0), &br);
        sym(&dc, &br, "magnifyingglass", 0xE721, rf(sr.left + 9.0, sr.top + 8.0, sr.left + 21.0, sr.top + 20.0), tx2);
        let q = if g.query.is_empty() { tr("Buscar Controles") } else { g.query.clone() };
        text(&dc, &br, &q, rf(sr.left + 28.0, sr.top, sr.right - 8.0, sr.bottom), &tf_side, if g.query.is_empty() { tx2 } else { tx });
        let mut y = 58.0;
        for i in -1..g.cats.len() as i32 {
            let r = rf(16.0, y, SW_ - 8.0, y + 28.0);
            let sel = if i < 0 { g.cat.is_empty() } else { g.cat == g.cats[i as usize] };
            if sel {
                br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.14) } else { col(0.0, 0.0, 0.0, 0.08) });
                dc.FillRoundedRectangle(&comum::rr(r, 9.0, 9.0), &br);
            }
            let name = if i < 0 { tr("Todos os Controles") } else { tr(g.cats[i as usize]) };
            text(&dc, &br, &name, rf(r.left + 12.0, r.top, r.right - 6.0, r.bottom), &tf_side, tx);
            g.hits.push((0, i, r));
            y += 29.0;
        }
        let ids = layout_ids();
        let area = rf(SW_ + 8.0, 8.0, GW - 8.0, GH - FOOT);
        dc.PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        let (x0, cw) = (SW_ + 22.0, (GW - SW_ - 44.0) / 4.0);
        y = 20.0 - g.scroll;
        let top0 = y;
        let rt = rt_of(&dc);
        for cname in g.cats.clone() {
            let list: Vec<usize> = (0..CTLS.len()).filter(|&i| CTLS[i].cat == cname && gal_match(&CTLS[i])).collect();
            if list.is_empty() {
                continue;
            }
            text(&dc, &br, &tr(cname), rf(x0, y, GW - 20.0, y + 22.0), &tf_head, tx);
            y += 28.0;
            for (kk, &li) in list.iter().enumerate() {
                if kk > 0 && kk % 4 == 0 {
                    y += 100.0;
                }
                let ct = &CTLS[li];
                let (cx, cy) = (x0 + (kk % 4) as f32 * cw + cw / 2.0, y + 30.0);
                let inn = ids.iter().any(|x| x == ct.id);
                let shape = if ct.w >= 2 { rf(cx - 46.0, cy - 22.0, cx + 46.0, cy + 22.0) } else { rf(cx - 26.0, cy - 26.0, cx + 26.0, cy + 26.0) };
                liquid::tile(&rt, shape, (shape.bottom - shape.top) / 2.0, dark, 1.3);
                let sb = if ct.w >= 2 { rf(shape.left + 12.0, cy - 9.0, shape.left + 30.0, cy + 9.0) } else { rf(cx - 11.0, cy - 11.0, cx + 11.0, cy + 11.0) };
                sym(&dc, &br, ct.sym, ct.fb, sb, tx);
                if ct.w >= 2 {
                    text(&dc, &br, &tr(ct.name), rf(shape.left + 34.0, shape.top, shape.right - 6.0, shape.bottom), &tf_side, tx);
                }
                text(&dc, &br, &tr(ct.name), rf(cx - cw / 2.0 + 2.0, cy + 30.0, cx + cw / 2.0 - 2.0, cy + 62.0), &tf_label, tx2);
                if inn {
                    let m = pt(shape.right - 4.0, shape.top + 4.0);
                    br.SetColor(&col(0.04, 0.52, 1.0, 1.0));
                    dc.FillEllipse(&ell(m, 8.0, 8.0), &br);
                    br.SetColor(&col(1.0, 1.0, 1.0, 1.0));
                    dc.DrawLine(pt(m.x - 3.5, m.y), pt(m.x - 1.0, m.y + 2.5), &br, 1.6, None);
                    dc.DrawLine(pt(m.x - 1.0, m.y + 2.5), pt(m.x + 3.5, m.y - 2.5), &br, 1.6, None);
                }
                g.hits.push((1, li as i32, rf(cx - cw / 2.0, y, cx + cw / 2.0, y + 96.0)));
            }
            y += 108.0;
        }
        g.content_h = y + g.scroll - top0;
        dc.PopAxisAlignedClip();
        br.SetColor(&if dark { col(1.0, 1.0, 1.0, 0.10) } else { col(0.0, 0.0, 0.0, 0.08) });
        dc.FillRectangle(&rf(SW_ + 8.0, GH - FOOT, GW - 8.0, GH - FOOT + 1.0), &br);
        text(&dc, &br, &tr("Clique ou arraste um controle para a Central de Controle."), rf(SW_ + 22.0, GH - FOOT, GW - 90.0, GH - 4.0), &tf_foot, tx2);
        let ok = rf(GW - 78.0, GH - FOOT + 10.0, GW - 18.0, GH - 12.0);
        br.SetColor(&col(0.04, 0.52, 1.0, 1.0));
        dc.FillRoundedRectangle(&comum::rr(ok, 13.0, 13.0), &br);
        text(&dc, &br, &tr("OK"), ok, &tf_btn, col(1.0, 1.0, 1.0, 1.0));
        g.hits.push((2, 0, ok));
        liquid::rim0(&rt, rf(0.0, 0.0, GW, GH), 24.0, dark);
    }
    ui::gpu_end(&mut g.s);
    if g.glass {
        backdrop::set(g.back, wpx as f32, hpx as f32, 24.0 * k, if ui::dark() { col(0.13, 0.13, 0.15, 0.86) } else { col(0.96, 0.96, 0.98, 0.86) });
    }
}
fn gal_show() {
    let g = gal();
    if g.w.0.is_null() {
        return;
    }
    let mut cats: Vec<&'static str> = Vec::new();
    for ct in CTLS {
        if !cats.contains(&ct.cat) {
            cats.push(ct.cat);
        }
    }
    cats.sort_by_key(|a| tr(a).to_lowercase());
    g.cats = cats;
    g.cat.clear();
    g.query.clear();
    g.scroll = 0.0;
    g.open = true;
    let k = ui::scale(g.w);
    let (wpx, hpx) = ((GW * k).round() as i32, (GH * k).round() as i32);
    unsafe {
        let mut cr = RECT::default();
        let _ = GetWindowRect(c().wnd, &mut cr);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(c().wnd, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        let x = (mi.rcWork.left + 8).max(cr.left - wpx - (18.0 * k).round() as i32);
        let _ = SetWindowPos(g.w, HWND_TOPMOST, x, cr.top, wpx, hpx, SWP_NOACTIVATE);
        let _ = SetWindowPos(g.back, g.w, x, cr.top, wpx, hpx, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        gal_paint();
        if g.glass {
            backdrop::fade(g.back, 1.0, 1.0, wpx as f32 / 2.0, hpx as f32 / 2.0);
        }
        let _ = ShowWindow(g.w, SW_SHOW);
        let _ = SetForegroundWindow(g.w);
        let _ = SetFocus(g.w);
    }
}
fn gal_hide() {
    let g = gal();
    if !g.open {
        return;
    }
    g.open = false;
    unsafe {
        if !g.w.0.is_null() {
            let _ = ShowWindow(g.w, SW_HIDE);
        }
        if !g.back.0.is_null() {
            let _ = ShowWindow(g.back, SW_HIDE);
        }
    }
}
fn lp_pt(h: HWND, l: LPARAM) -> Ponto {
    let k = ui::scale(h);
    pt(get_x_lparam(l) as f32 / k, get_y_lparam(l) as f32 / k)
}
unsafe extern "system" fn gal_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let g = gal();
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            gal_paint();
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let p = lp_pt(h, lp);
            for &(kind, v, r) in g.hits.clone().iter() {
                if !inside(&r, p) || (kind == 1 && p.y >= GH - FOOT) {
                    continue;
                }
                match kind {
                    0 => {
                        g.cat = if v < 0 { String::new() } else { g.cats[v as usize].into() };
                        g.scroll = 0.0;
                        gal_paint();
                    }
                    1 => {
                        g.press_item = v;
                        g.press_pt = p;
                        g.dragging = false;
                        SetCapture(h);
                    }
                    _ => end_edit(),
                }
                return LRESULT(0);
            }
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            if g.press_item < 0 || wp.0 & 1 == 0 {
                return LRESULT(0);
            }
            let p = lp_pt(h, lp);
            if !g.dragging && (p.x - g.press_pt.x).hypot(p.y - g.press_pt.y) < 6.0 {
                return LRESULT(0);
            }
            g.dragging = true;
            SetCursor(LoadCursorW(None, IDC_HAND).unwrap_or_default());
            let mut sp = POINT { x: get_x_lparam(lp), y: get_y_lparam(lp) };
            let _ = ClientToScreen(h, &mut sp);
            gallery_drag(CTLS[g.press_item as usize].id, sp);
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if g.press_item < 0 {
                return LRESULT(0);
            }
            let it = g.press_item;
            g.press_item = -1;
            if GetCapture() == h {
                let _ = ReleaseCapture();
            }
            if g.dragging {
                g.dragging = false;
                let mut sp = POINT { x: get_x_lparam(lp), y: get_y_lparam(lp) };
                let _ = ClientToScreen(h, &mut sp);
                gallery_drop(sp);
            } else {
                toggle_ctl(CTLS[it as usize].id);
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            let view = GH - FOOT - 16.0;
            let dz = ((wp.0 >> 16) as u16 as i16) as f32 / 120.0;
            g.scroll = (g.scroll - dz * 60.0).clamp(0.0, (g.content_h - view).max(0.0));
            gal_paint();
            return LRESULT(0);
        }
        WM_CHAR => {
            if wp.0 == 8 {
                g.query.pop();
            } else if wp.0 >= 32 {
                if let Some(ch) = char::from_u32(wp.0 as u32) {
                    g.query.push(ch);
                }
            } else {
                return LRESULT(0);
            }
            g.scroll = 0.0;
            gal_paint();
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if wp.0 == VK_ESCAPE.0 as usize {
                end_edit();
            }
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            if wp.0 & 0xFFFF == WA_INACTIVE as usize && g.open {
                let to = HWND(lp.0 as *mut c_void);
                if to != c().wnd && to != g.back {
                    log!("galeria: perdeu o foco para {:?}", to.0);
                    end_edit();
                    close();
                }
            }
            return LRESULT(0);
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_ACTIVATE as isize),
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}
unsafe extern "system" fn noact_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(h, m, w, l)
}
fn gal_create(hi: HINSTANCE) {
    let g = gal();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(gal_proc), hInstance: hi, lpszClassName: w!("ShellCentralGaleria"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(noact_proc), hInstance: hi, lpszClassName: w!("ShellCentralGaleriaFundo"), ..Default::default() });
        g.w = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCentralGaleria"), w!("Controles"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        g.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCentralGaleriaFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if g.w.0.is_null() || g.back.0.is_null() {
            return;
        }
        g.glass = backdrop::attach(g.back);
        let corner = 1u32;
        let _ = DwmSetWindowAttribute(g.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
        let none = 0xFFFF_FFFEu32;
        let _ = DwmSetWindowAttribute(g.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const c_void, 4);
    }
    apps::ours().push(g.w);
    apps::ours().push(g.back);
    g.s.hwnd = g.w;
    gal_formats();
}
fn gal_formats() {
    let tfs = [
        ui::format(10.5, DWRITE_FONT_WEIGHT_NORMAL, false, DWRITE_TEXT_ALIGNMENT_CENTER),
        ui::fmt(12.5, DWRITE_FONT_WEIGHT_NORMAL),
        ui::fmt(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD),
        ui::fmt(11.5, DWRITE_FONT_WEIGHT_NORMAL),
        ui::format(12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, DWRITE_TEXT_ALIGNMENT_CENTER),
    ];
    unsafe {
        for tf in &tfs[1..] {
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = tf.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        let _ = tfs[0].SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
    }
    gal().tf = Some(tfs);
}
// ---- arrastar (editando): dentro da Central muda a ordem; da galeria, põe no lugar onde cair
/// prévia com `id` no lugar mais perto de `p` (os outros se rearrumam como no Mac)
fn drag_preview(id: &str, p: Ponto) {
    let h_before = panel_h();
    let mut base = saved_ids();
    base.retain(|x| x != id);
    let mut best = Vec::new();
    let mut bd = f32::MAX;
    for kk in 0..=base.len() {
        let mut v = base.clone();
        v.insert(kk, id.into());
        for sl in layout_cc_for(&v).0 {
            if sl.c.id != id {
                continue;
            }
            let (cx, cy) = ((sl.r.left + sl.r.right) / 2.0, (sl.r.top + sl.r.bottom) / 2.0);
            let dd = (cx - p.x).powi(2) + (cy - p.y).powi(2);
            if dd < bd {
                bd = dd;
                best = v.clone();
            }
        }
    }
    let cs = c();
    cs.preview = best;
    cs.drag_id = id.into();
    cs.drag_pt = p;
    cs.drag_active = true;
    if (panel_h() - h_before).abs() > 0.5 {
        place();
    }
    // o desenho vai no próximo quadro da tela, não a cada movimento do mouse (issue #10)
    if tahoe() {
        ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
    } else {
        paint();
    }
}
fn drag_cancel() {
    let cs = c();
    if !cs.drag_active && cs.preview.is_empty() {
        return;
    }
    cs.drag_active = false;
    cs.preview.clear();
    cs.drag_id.clear();
    place();
    paint();
}
fn drag_commit() {
    let cs = c();
    if !cs.drag_active {
        return;
    }
    let v = std::mem::take(&mut cs.preview);
    cs.drag_active = false;
    cs.drag_id.clear();
    save_layout(&v);
    place();
    paint();
    gal_paint();
}
fn gallery_drag(id: &str, screen: POINT) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(c().wnd, &mut r);
        if !c().open || !PtInRect(&r, screen).as_bool() {
            drag_cancel();
            return;
        }
    }
    let k = sc();
    drag_preview(id, pt((screen.x - r.left) as f32 / k, (screen.y - r.top) as f32 / k));
}
fn gallery_drop(screen: POINT) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetWindowRect(c().wnd, &mut r);
        if c().drag_active && PtInRect(&r, screen).as_bool() {
            drag_commit();
        } else {
            drag_cancel();
        }
    }
}
fn start_edit() {
    if !tahoe() {
        return;
    }
    c().editing = true;
    place();
    paint();
    gal_show();
}
fn end_edit() {
    let cs = c();
    if !cs.editing {
        return;
    }
    log!("central: fim da edição");
    cs.editing = false;
    gal_hide();
    if cs.open {
        place();
        paint();
        unsafe {
            let _ = SetForegroundWindow(cs.wnd);
        }
    }
}
fn toggle_ctl(id: &str) {
    let mut v = layout_ids();
    if let Some(i) = v.iter().position(|x| x == id) {
        v.remove(i);
    } else {
        v.push(id.into());
    }
    save_layout(&v);
    place();
    paint();
    gal_paint();
}
/// issue #154: liga ou desliga o HDR (cor avançada do Windows) nas telas que aceitam, como o atalho do Seelen e do
/// MyDockFinder. Se alguma está com HDR, desliga em todas; senão, liga. Sem tela HDR: false (abre os Ajustes de Tela).
fn alterna_hdr() -> bool {
    use comum::windows::Win32::Devices::Display::*;
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != ERROR_SUCCESS || np == 0 {
            return false;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None) != ERROR_SUCCESS {
            return false;
        }
        paths.truncate(np as usize);
        let mut aceitam = Vec::new();
        let mut algum_ligado = false;
        for p in &paths {
            let mut gi = DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO::default();
            gi.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO;
            gi.header.size = std::mem::size_of::<DISPLAYCONFIG_GET_ADVANCED_COLOR_INFO>() as u32;
            gi.header.adapterId = p.targetInfo.adapterId;
            gi.header.id = p.targetInfo.id;
            if DisplayConfigGetDeviceInfo(&mut gi.header) != ERROR_SUCCESS.0 as i32 {
                continue;
            }
            let bits = gi.Anonymous.value;
            if bits & 1 == 0 {
                continue; // advancedColorSupported
            }
            aceitam.push(p.targetInfo);
            if bits & 2 != 0 {
                algum_ligado = true; // advancedColorEnabled
            }
        }
        if aceitam.is_empty() {
            return false;
        }
        for t in &aceitam {
            let mut ss = DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE::default();
            ss.header.r#type = DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE;
            ss.header.size = std::mem::size_of::<DISPLAYCONFIG_SET_ADVANCED_COLOR_STATE>() as u32;
            ss.header.adapterId = t.adapterId;
            ss.header.id = t.id;
            ss.Anonymous.value = if algum_ligado { 0 } else { 1 }; // enableAdvancedColor
            let r = DisplayConfigSetDeviceInfo(&ss.header);
            log!("central: HDR {} na tela {} ({r})", if algum_ligado { "desligado" } else { "ligado" }, t.id);
        }
        true
    }
}
/// controle da galeria clicado (fora da edição)
fn run_extra(id: &str) {
    close();
    let open = |t: &str| shell::abrir(Some("open"), t, "", "", SW_SHOWNORMAL);
    let dir = shell::dir();
    match id {
        "calculadora" => open(&format!("{dir}\\{}", nomes::EXE_CALCULATOR)),
        "terminal" => open(&format!("{dir}\\{}", nomes::EXE_TERMINAL)),
        "monitor" => shell::open_monitor(),
        "bloquear" => bloqueio::lock(),
        "mesa" => mesa::win_key('D' as u16),
        "launchpad" => launchpad::toggle(),
        "spotlight" => spotlight::toggle(),
        "lupa" => open("magnify.exe"),
        "teclado" => open("osk.exe"),
        "alarme" | "cronometro" | "temporizador" => {
            // o Relógio do WacOS, na aba do controle (issue #99)
            let exe = format!("{dir}\\{}", nomes::EXE_CLOCK);
            if std::path::Path::new(&exe).exists() {
                shell::abrir(Some("open"), &exe, id, "", SW_SHOWNORMAL);
            } else {
                open("ms-clock:"); // instalação antiga, sem o Relógio
            }
        }
        "luznoturna" => open("ms-settings:nightlight"),
        "hdr" => {
            if !alterna_hdr() {
                open("ms-settings:display");
            }
        }
        "ajustestela" => open("ms-settings:display"),
        "bateria" => open("ms-settings:batterysaver"),
        _ => {}
    }
}
fn hide_now() {
    let cs = c();
    cs.closing = false;
    unsafe {
        let _ = ShowWindow(cs.wnd, SW_HIDE);
        let _ = ShowWindow(cs.back, SW_HIDE);
    }
    veil_hide();
}
fn close() {
    let cs = c();
    if !cs.open {
        return;
    }
    if cs.editing {
        cs.editing = false;
        gal_hide();
    }
    cs.open = false;
    cs.detail = None; // da próxima vez abre na grade
    menubar::sound_changed(false); // a cápsula do ícone da barra sai
    cs.closed_at = unsafe { GetTickCount() };
    cs.drag = None;
    unsafe {
        let _ = KillTimer(cs.wnd, T_POLL);
    }
    if shell::setting("animar_paineis", "1") != "1" {
        hide_now();
        return;
    }
    cs.closing = true;
    cs.close_at = anim::now();
    ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
}
fn set_volume(v: f32) {
    let v = v.clamp(0.0, 1.0);
    if !shell::foto() {
        crate::som::volume_pedir(v); // numa thread, com a marca do Shell (issue #269)
    }
    with_st(|s| {
        s.volume = v;
        s.mute = v <= 0.001;
    });
}
fn drag_to(x: f32) {
    let cs = c();
    let Some(drag) = cs.drag else { return };
    let h = if tahoe() { KN_W } else { cs.drag_track.bottom - cs.drag_track.top };
    if tahoe() {
        let ki = if drag == HitId::Bright { 0 } else { 1 };
        if cs.k_last_x[ki] >= 0.0 {
            cs.k_stretch[ki] = 0.32f32.min(cs.k_stretch[ki].max((x - cs.k_last_x[ki]).abs() * 0.018));
        }
        cs.k_last_x[ki] = x;
        ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
    }
    let t = cs.drag_track;
    let v = ((x - t.left - h / 2.0) / (t.right - t.left - h).max(1.0)).clamp(0.0, 1.0);
    if drag == HitId::Volume {
        set_volume(v);
    } else {
        with_st(|s| s.bright = v);
        bright_pedir(v);
    }
    // issues #329/#269: um mouse de 1000 Hz mandava 1000 WM_MOUSEMOVE por segundo, e cada um redesenhava a Central
    // inteira. Agora o desenho espera o próximo quadro da tela: um por quadro, com o valor mais novo
    ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
}
fn open_settings(page: &str) {
    close();
    shell::open_settings(page);
}
fn set_tema_escuro(escuro: bool) {
    if shell::foto() {
        return;
    }
    let light: u32 = if escuro { 0 } else { 1 };
    unsafe {
        let mut kk = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), 0, KEY_SET_VALUE, &mut kk).is_ok() {
            let b = light.to_le_bytes();
            let _ = RegSetValueExW(kk, w!("AppsUseLightTheme"), 0, REG_DWORD, Some(&b));
            let _ = RegSetValueExW(kk, w!("SystemUsesLightTheme"), 0, REG_DWORD, Some(&b));
            let _ = RegCloseKey(kk);
        }
    }
    shell::set_setting("tema", "auto");
    std::thread::spawn(|| unsafe {
        let s = w!("ImmersiveColorSet");
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(s.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None);
    });
}
fn click(p: Ponto) {
    let cs = c();
    let Some(hit) = cs.hits.iter().rev().find(|h| inside(&h.r, p)).copied() else {
        if cs.detail.is_some() {
            close_detail();
            paint();
        }
        return;
    };
    if let (Some(det), true) = (cs.detail, tahoe()) {
        let st0 = snapshot();
        match hit.id {
            HitId::DetSwitch => {
                if det == Det::Wifi && st0.radio[0] >= 0 {
                    set_radio(0, st0.radio[0] != 1);
                }
                if det == Det::Bt && st0.radio[1] >= 0 {
                    set_radio(1, st0.radio[1] != 1);
                }
                paint();
                return;
            }
            HitId::DetSet => {
                open_settings(["wifi", "bluetooth", "notificacoes", "telas", "som"][det as usize]);
                return;
            }
            HitId::DetRow => {
                match det {
                    Det::Wifi => {
                        if hit.arg >= 0 {
                            close();
                            shell::abrir(Some("open"), "ms-availablenetworks:", "", "", SW_SHOWNORMAL);
                        } else {
                            open_settings("wifi");
                        }
                    }
                    Det::Bt => {
                        // clicar no nome conecta (ou desconecta), como no Mac: fones e caixas de som pelo driver de
                        // áudio Bluetooth do Windows (comum::bluetooth); o resto abre os ajustes, como antes
                        let dev = cs.bts.get(hit.arg as usize).cloned();
                        match dev {
                            Some(d) if st0.radio[1] == 1 && d.address != 0 => {
                                let w = cs.wnd.0 as isize;
                                if let Some(b) = cs.bts.get_mut(hit.arg as usize) {
                                    b.connected = !b.connected; // já mostra o novo estado; a lista relida confirma
                                }
                                paint();
                                std::thread::spawn(move || {
                                    let ok = comum::bluetooth::conectar(d.address, !d.connected);
                                    if ok {
                                        std::thread::sleep(std::time::Duration::from_secs(4));
                                    }
                                    unsafe {
                                        let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_BT, WPARAM(ok as usize), LPARAM(0));
                                    }
                                });
                            }
                            _ => open_settings("bluetooth"),
                        }
                    }
                    Det::Foco => {
                        // um modo: liga o Foco (notificações silenciadas) nele; o mesmo de novo desliga
                        let on = foco_modo(st0.focus) != hit.arg;
                        reg_set_dw(PUSH, "ToastEnabled", if on { 0 } else { 1 });
                        if on {
                            shell::set_setting("foco_modo", &hit.arg.to_string());
                        }
                        with_st(|s| s.focus = on);
                        paint();
                    }
                    Det::Som => {
                        if let Some(o) = cs.det_outs.get(hit.arg as usize).cloned() {
                            set_default_output(&o.id);
                            read_fast();
                            cs.det_outs = outputs();
                            paint();
                        }
                    }
                    _ => {}
                }
                return;
            }
            HitId::Night => {
                close();
                shell::abrir(Some("open"), "ms-settings:nightlight", "", "", SW_SHOWNORMAL);
                return;
            }
            HitId::DetPanel => return,
            _ => {}
        }
    }
    if cs.editing {
        // editando: o "−", o Concluído, e pressionar um controle para arrastar
        if hit.id != HitId::Remove && hit.id != HitId::Edit {
            for sl in layout_cc().0 {
                if inside(&sl.r, p) {
                    cs.press_idx = sl.idx as i32;
                    cs.down_pt = p;
                    unsafe {
                        SetCapture(cs.wnd);
                    }
                }
            }
            return;
        }
        if hit.id == HitId::Remove {
            if let Some(id) = layout_ids().get(hit.arg as usize).cloned() {
                toggle_ctl(&id);
            }
        } else {
            end_edit();
        }
        return;
    }
    if hit.id == HitId::Extra {
        if let Some(id) = layout_ids().get(hit.arg as usize).cloned() {
            run_extra(&id);
        }
        return;
    }
    if hit.id == HitId::Edit && tahoe() {
        start_edit();
        return;
    }
    let st = snapshot();
    match hit.id {
        HitId::WifiBtn => {
            if st.radio[0] >= 0 {
                set_radio(0, st.radio[0] != 1);
            }
        }
        HitId::BtBtn => {
            if st.radio[1] >= 0 {
                set_radio(1, st.radio[1] != 1);
            }
        }
        HitId::Wifi | HitId::Bt | HitId::FocusText | HitId::Display | HitId::Sound => {
            let det = match hit.id {
                HitId::Wifi => Det::Wifi,
                HitId::Bt => Det::Bt,
                HitId::FocusText => Det::Foco,
                HitId::Display => Det::Tela,
                _ => Det::Som,
            };
            if tahoe() {
                open_detail(det, hit.r);
                paint();
                return;
            }
            open_settings(["wifi", "bluetooth", "notificacoes", "telas", "som"][det as usize]);
            return;
        }
        HitId::Airdrop => {
            close();
            shell::abrir(Some("open"), "ms-settings:crossdevice", "", "", SW_SHOWNORMAL);
            return;
        }
        HitId::Focus => {
            reg_set_dw(PUSH, "ToastEnabled", if st.focus { 1 } else { 0 });
            with_st(|s| s.focus = !st.focus);
        }
        HitId::Mission => {
            close();
            missioncontrol::toggle();
            return;
        }
        HitId::Stage => {
            palco::toggle();
            paint();
            return;
        }
        HitId::Mirror => {
            // Win+K: Transmitir (o Espelhamento de Tela do Windows)
            close();
            key(VK_LWIN.0, false);
            key('K' as u16, false);
            key('K' as u16, true);
            key(VK_LWIN.0, true);
            return;
        }
        HitId::Bright | HitId::Volume => {
            cs.drag = Some(hit.id);
            cs.drag_track = hit.r;
            cs.k_last_x = [-1.0, -1.0];
            cs.k_frame = anim::now();
            ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
            unsafe {
                SetCapture(cs.wnd);
            }
            drag_to(p.x);
            return;
        }
        HitId::Output => {
            let outs = outputs();
            let mut items = vec![MItem::new(tr("Saída"), 0).disabled(true)];
            for (i, o) in outs.iter().enumerate() {
                items.push(MItem::new(o.name.clone(), i as i32 + 1).checked(o.def));
            }
            items.push(MItem::sep());
            items.push(MItem::new(tr("Ajustes de Som…"), 1000));
            let mut wr = RECT::default();
            unsafe {
                let _ = GetWindowRect(cs.wnd, &mut wr);
            }
            let k = sc();
            let pp = POINT { x: wr.left + (hit.r.left * k) as i32, y: wr.top + (hit.r.bottom * k) as i32 };
            cs.menu = true;
            let id = ctxmenu::show_items(cs.wnd, pp, &items);
            cs.menu = false;
            if id == 1000 {
                open_settings("som");
                return;
            }
            if id > 0 && (id as usize) <= outs.len() {
                set_default_output(&outs[id as usize - 1].id);
                read_fast();
            }
            unsafe {
                let _ = SetForegroundWindow(cs.wnd);
            }
        }
        HitId::Play => media_command(0),
        HitId::Next => media_command(1),
        HitId::Prev => media_command(2),
        HitId::Edit => {
            open_settings("central");
            return;
        }
        HitId::Dark => set_tema_escuro(!ui::dark()),
        HitId::Shot => {
            // Captura de Tela (a barra do Cmd+Shift+5)
            close();
            unsafe {
                let w_ = FindWindowW(w!("SequoiaCapturaMsg"), PCWSTR::null()).unwrap_or_default();
                if !w_.0.is_null() {
                    let mut pid = 0;
                    GetWindowThreadProcessId(w_, Some(&mut pid));
                    let _ = AllowSetForegroundWindow(pid);
                    let _ = PostMessageW(w_, RegisterWindowMessageW(w!("SequoiaCaptura")), WPARAM(5), LPARAM(0));
                } else {
                    shell::abrir(Some("open"), &format!("{}\\{}", shell::dir(), nomes::EXE_SCREENSHOT), "/5", "", SW_SHOWNORMAL);
                }
            }
            return;
        }
        _ => {}
    }
    paint();
}
unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let cs = c();
    match m {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            paint();
            return LRESULT(0);
        }
        WM_CC_FRAME => {
            let mut knobs = step_knobs();
            let now = anim::now();
            knobs |= cs.luz.passo(cs.hover.x, cs.hover.y, ((now - cs.luz_at) / 1000.0) as f32);
            cs.luz_at = now;
            paint();
            if cs.closing && motion().done {
                hide_now();
                ui::frame_clock(h, WM_CC_FRAME, false);
            } else if cs.open && motion().done && !knobs && !(cs.detail.is_some() && anim::now() - cs.detail_at < 450.0) && cs.press.x < 0.0 && press_grow() < 0.001 {
                ui::frame_clock(h, WM_CC_FRAME, false);
            }
            ui::frame_ack(h, WM_CC_FRAME);
            return LRESULT(0);
        }
        WM_CC_BT => {
            if w.0 == 1 {
                if cs.detail == Some(Det::Bt) {
                    load_detail(Det::Bt);
                }
            } else {
                open_settings("bluetooth");
            }
            return LRESULT(0);
        }
        WM_CC_UPDATE => {
            if w.0 == 1 && cs.detail.is_some() {
                pega_detail();
                place();
            }
            paint();
            return LRESULT(0);
        }
        WM_VEIL_CLICK => {
            close();
            return LRESULT(0);
        }
        WM_TIMER => {
            if w.0 == T_POLL && cs.open && cs.drag.is_none() {
                if cs.detail == Some(Det::Bt) && unsafe { GetTickCount64() }.saturating_sub(BT_READ_AT.load(Ordering::Relaxed)) >= 30000 {
                    load_detail(Det::Bt);
                }
                read_fast();
                read_media();
                paint();
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => {
            cs.hover = pt(-1.0, -1.0);
            if tahoe() {
                paint();
                ui::frame_clock(h, WM_CC_FRAME, true);
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            if tahoe() && !cs.editing {
                cs.press = lp_pt(h, l);
                cs.press_at = anim::now();
                ui::frame_clock(h, WM_CC_FRAME, true);
            }
            click(lp_pt(h, l));
            return LRESULT(0);
        }
        WM_MOUSEMOVE => {
            let p = lp_pt(h, l);
            if tahoe() {
                if cs.hover.x < 0.0 {
                    let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut t);
                }
                cs.hover = p;
                if cs.drag.is_none() {
                    cs.luz_at = anim::now();
                    ui::frame_clock(h, WM_CC_FRAME, true);
                }
            }
            if cs.drag.is_some() && w.0 & 1 != 0 {
                drag_to(p.x);
            } else if cs.editing && cs.press_idx >= 0 && w.0 & 1 != 0 {
                if !cs.drag_active && (p.x - cs.down_pt.x).hypot(p.y - cs.down_pt.y) < 6.0 {
                    return LRESULT(0);
                }
                if let Some(id) = saved_ids().get(cs.press_idx as usize).cloned() {
                    drag_preview(&id, p);
                }
            }
            return LRESULT(0);
        }
        WM_LBUTTONUP => {
            if cs.press.x >= 0.0 {
                cs.press = pt(-1.0, -1.0);
                cs.release_at = anim::now();
                ui::frame_clock(h, WM_CC_FRAME, true);
            }
            if cs.press_idx >= 0 {
                cs.press_idx = -1;
                if GetCapture() == h {
                    let _ = ReleaseCapture();
                }
                if cs.drag_active {
                    drag_commit();
                }
                return LRESULT(0);
            }
            if let Some(d) = cs.drag {
                if d == HitId::Volume {
                    shell::sound("Pop"); // como no Mac: o estalo no volume novo ao soltar
                }
                cs.drag = None;
                let _ = ReleaseCapture();
                cs.k_frame = anim::now();
                ui::frame_clock(h, WM_CC_FRAME, true);
                paint();
            }
            return LRESULT(0);
        }
        WM_MOUSEWHEEL => {
            // rolar em cima do painel muda o volume
            let v = with_st(|s| s.volume);
            let dz = ((w.0 >> 16) as u16 as i16) as f32 / 120.0;
            set_volume(v + dz * 0.04);
            paint();
            return LRESULT(0);
        }
        WM_KEYDOWN => {
            if w.0 == VK_ESCAPE.0 as usize {
                if cs.editing {
                    end_edit();
                } else if cs.detail.is_some() {
                    close_detail();
                    paint();
                } else {
                    close();
                }
            }
            return LRESULT(0);
        }
        WM_ACTIVATE => {
            let to = HWND(l.0 as *mut c_void);
            if w.0 & 0xFFFF == WA_INACTIVE as usize && !cs.menu && !(cs.editing && (to == gal().w || to == gal().back)) {
                close();
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}
fn formats() {
    let cs = c();
    let b = ui::fmt(13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD);
    let s = ui::fmt(11.0, DWRITE_FONT_WEIGHT_NORMAL);
    let t = ui::format(11.0, DWRITE_FONT_WEIGHT_MEDIUM, false, DWRITE_TEXT_ALIGNMENT_CENTER);
    let g = ui::format(14.0, DWRITE_FONT_WEIGHT_NORMAL, true, DWRITE_TEXT_ALIGNMENT_CENTER);
    unsafe {
        for tf in [&b, &s, &g] {
            let _ = tf.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = tf.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
        }
        let _ = t.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
        // texto que não cabe termina em "…" (como no Mac)
        trimming(&b);
        trimming(&s);
    }
    cs.tf_bold = Some(b);
    cs.tf_small = Some(s);
    cs.tf_tile = Some(t);
    cs.tf_glyph = Some(g);
}
pub fn create(hi: HINSTANCE) -> bool {
    let cs = c();
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hi, lpszClassName: w!("ShellCentral"), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(noact_proc), hInstance: hi, lpszClassName: w!("ShellCentralFundo"), ..Default::default() });
        cs.wnd = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCentral"), w!("Central de Controle"), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        cs.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, w!("ShellCentralFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
        if cs.wnd.0.is_null() || cs.back.0.is_null() {
            return false;
        }
        cs.glass = backdrop::attach(cs.back);
        if cs.glass {
            tglass_init(cs.back);
            veil_create(hi);
        }
        if !cs.glass {
            let _ = DestroyWindow(cs.back);
            cs.back = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("ShellCentralFundo"), w!(""), WS_POPUP, 0, 0, 10, 10, None, None, hi, None).unwrap_or_default();
            let corner = 2u32;
            let _ = DwmSetWindowAttribute(cs.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
            ui::acrylic(cs.back, if ui::dark() { 0x4020_1E1E } else { 0x40F6_F6F6 });
        } else {
            let corner = 1u32;
            let _ = DwmSetWindowAttribute(cs.back, DWMWINDOWATTRIBUTE(33), &corner as *const _ as *const c_void, 4);
        }
        let none = 0xFFFF_FFFEu32;
        let _ = DwmSetWindowAttribute(cs.back, DWMWINDOWATTRIBUTE(34), &none as *const _ as *const c_void, 4);
    }
    apps::ours().push(cs.wnd);
    apps::ours().push(cs.back);
    cs.s.hwnd = cs.wnd;
    formats();
    let w = cs.wnd.0 as isize;
    std::thread::spawn(move || load_radios(w));
    gal_create(hi);
    true
}
pub fn is_open() -> bool {
    c().open
}
/// nenhuma tela aceita brilho (as teclas F14/F15 voltam para os outros programas)
pub fn sem_brilho() -> bool {
    BRILHO_TEM.load(Ordering::Relaxed) == 0
}
/// brilho pelas teclas (F14/F15; issue #38): 16 passos, pelo DDC/CI (ou WMI), e o aviso na Ilha
pub fn brilho_passo(dir: i32) {
    if shell::foto() {
        return;
    }
    static ULT: Mutex<(f32, u64)> = Mutex::new((-1.0, 0));
    let w = c().wnd.0 as isize;
    std::thread::spawn(move || {
        let mut u = ULT.lock().unwrap();
        let mut b = if unsafe { GetTickCount64() } - u.1 < 4000 { u.0 } else { -1.0 };
        if b < 0.0 {
            b = ddc_brilho();
            if b < 0.0 {
                unsafe {
                    let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
                    if let Some(sv) = wmi_abre() {
                        b = wmi_brilho_le(&sv);
                    }
                    if ci.is_ok() {
                        CoUninitialize();
                    }
                }
                BRIGHT_WMI.store(b >= 0.0, Ordering::Relaxed);
            } else {
                BRIGHT_WMI.store(false, Ordering::Relaxed);
            }
        }
        BRILHO_TEM.store((b >= 0.0) as i32, Ordering::Relaxed);
        if b < 0.0 {
            log!("brilho: tecla, mas o monitor não aceita DDC/CI (ligue o DDC/CI no menu dele); F14/F15 voltam para os outros programas");
            return;
        }
        b = ((b * 16.0 + dir as f32).round() / 16.0).clamp(0.0, 1.0);
        *u = (b, unsafe { GetTickCount64() });
        with_st(|s| s.bright = b);
        bright_pedir(b);
        let pct = (b * 100.0).round() as i32;
        shell::na_interface(Box::new(move || ilha::brilho(pct)));
        unsafe {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(0), LPARAM(0));
        }
    });
}
fn ler_brilho() -> f32 {
    let mut b = ddc_brilho();
    if b < 0.0 {
        unsafe {
            let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
            if let Some(sv) = wmi_abre() {
                b = wmi_brilho_le(&sv);
            }
            if ci.is_ok() {
                CoUninitialize();
            }
        }
        BRIGHT_WMI.store(b >= 0.0, Ordering::Relaxed);
    } else {
        BRIGHT_WMI.store(false, Ordering::Relaxed);
    }
    BRILHO_TEM.store((b >= 0.0) as i32, Ordering::Relaxed);
    b
}
// ---- a Central de Controle dentro da Ilha (página do painel, 01/12/2026): o mesmo estado e as mesmas ações daqui
/// o que a Ilha mostra: Wi-Fi e Bluetooth (1 ligado, 0 desligado, -1 não existe, -2 carregando), a rede, o volume, o
/// mudo, o brilho (-1: o monitor não aceita), o Foco (não perturbe) e o modo escuro
pub struct IlhaCc {
    pub radio: [i32; 2],
    pub ssid: String,
    pub volume: f32,
    pub mute: bool,
    pub bright: f32,
    pub focus: bool,
    pub escuro: bool,
}
pub fn ilha_estado() -> IlhaCc {
    with_st(|s| IlhaCc { radio: s.radio, ssid: s.ssid.clone(), volume: s.volume, mute: s.mute, bright: s.bright, focus: s.focus, escuro: ui::dark() })
}
/// a página abriu: lê o rápido (rede, volume, foco), os rádios e o brilho numa thread; `w` recebe `msg` ao chegar
pub fn ilha_atualiza(w: isize, msg: u32) {
    if shell::foto() {
        read_fast_agora();
        return;
    }
    read_fast();
    let cw = c().wnd.0 as isize;
    std::thread::spawn(move || unsafe {
        let ci = CoInitializeEx(None, COINIT_MULTITHREADED);
        if with_st(|s| s.radio.contains(&-2)) {
            load_radios(cw);
        }
        let b = ler_brilho();
        with_st(|s| s.bright = b);
        let _ = PostMessageW(HWND(w as *mut c_void), msg, WPARAM(0), LPARAM(0));
        if ci.is_ok() {
            CoUninitialize();
        }
    });
}
pub fn ilha_radio(k: usize, on: bool) {
    if k < 2 && with_st(|s| s.radio[k] >= 0) {
        set_radio(k, on);
    }
}
pub fn ilha_volume(v: f32) {
    set_volume(v);
}
pub fn ilha_brilho(v: f32) {
    let v = v.clamp(0.0, 1.0);
    if with_st(|s| s.bright >= 0.0) {
        with_st(|s| s.bright = v);
        bright_pedir(v);
    }
}
pub fn ilha_foco() {
    let f = with_st(|s| s.focus);
    if !shell::foto() {
        reg_set_dw(PUSH, "ToastEnabled", if f { 1 } else { 0 });
    }
    with_st(|s| s.focus = !f);
}
pub fn ilha_escuro() {
    set_tema_escuro(!ui::dark());
}
pub fn toggle() {
    let cs = c();
    if cs.open {
        close();
        return;
    }
    if unsafe { GetTickCount() }.wrapping_sub(cs.closed_at) < 300 {
        return; // o clique no ícone acabou de fechar (perdeu o foco): não reabre
    }
    read_fast();
    read_media();
    // brilho: lido numa thread (DDC/CI demora); o painel abre já e o controle aparece quando chegar
    let w = cs.wnd.0 as isize;
    std::thread::spawn(move || {
        let b = ler_brilho();
        with_st(|s| s.bright = b);
        unsafe {
            let _ = PostMessageW(HWND(w as *mut c_void), WM_CC_UPDATE, WPARAM(0), LPARAM(0));
        }
    });
    // o monitor do ponteiro (o clique na barra dele); só um com barra de menus, senão o principal
    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let m = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let ok = GetMonitorInfoW(m, &mut mi).as_bool() && (mi.dwFlags & MONITORINFOF_PRIMARY != 0 || menubar::reserved_on(m) > 0);
        CC_MON.store(if ok { m.0 as isize } else { 0 }, Ordering::Relaxed);
    }
    cs.open = true;
    menubar::sound_changed(false);
    cs.closing = false;
    cs.open_at = anim::now();
    place();
    paint();
    unsafe {
        let _ = ShowWindow(cs.wnd, SW_SHOW);
        let _ = SetForegroundWindow(cs.wnd);
        let _ = SetFocus(cs.wnd);
        SetTimer(cs.wnd, T_POLL, 1000, None);
    }
    ui::frame_clock(cs.wnd, WM_CC_FRAME, true);
}
/// modo foto: a Central aberta (como no PC: embaixo do ícone da barra, à direita) na tela da foto; `detalhe` abre um
/// módulo expandido (wifi, bluetooth, foco, tela, som); `editando` mostra o Editar Controles
pub fn foto(tela_w: f32, detalhe: Option<&str>, editando: bool) {
    let cs = c();
    formats();
    let k = ui::foto_scale();
    // leituras na hora (só leitura: nada muda no PC)
    let _ = std::panic::catch_unwind(|| load_radios(0));
    read_fast_agora();
    // a mídia numa thread própria, com prazo: o .get() das chamadas assíncronas do GSMTC nesta thread (STA, sem
    // laço de mensagens no modo foto) podia esperar para sempre e a foto não saía
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        read_media_agora();
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(std::time::Duration::from_secs(3));
    let b = ler_brilho();
    with_st(|s| s.bright = b);
    cs.open = true;
    cs.editing = editando && tahoe();
    if let Some(d) = detalhe {
        let det = match d {
            "wifi" => Some(Det::Wifi),
            "bluetooth" => Some(Det::Bt),
            "foco" => Some(Det::Foco),
            "tela" => Some(Det::Tela),
            "som" => Some(Det::Som),
            _ => None,
        };
        if let (Some(det), true) = (det, tahoe()) {
            cs.detail = Some(det);
            if det == Det::Som {
                cs.det_outs = outputs();
            }
            load_detail(det);
        }
    }
    let (wd, hd) = (panel_w(), panel_h());
    let mut x = tela_w - wd - 8.0;
    let mut y = menubar::bar_pt() + 6.0;
    if tahoe() {
        x = tela_w - wd - (14.0 - T_M);
        y = menubar::bar_pt() + (12.0 - T_M);
    }
    if liquid::leopard() {
        y = menubar::bar_pt();
    }
    let _ = hd;
    cs.foto = Some((x * k, y * k));
    paint();
}

/// PR #178: relê o Bluetooth (com a bateria) se a última leitura tem mais de 10 s
pub fn refresh_bluetooth_batteries() {
    let at = BT_READ_AT.load(Ordering::Relaxed);
    if at == 0 || unsafe { GetTickCount64() }.saturating_sub(at) >= 10000 {
        load_detail(Det::Bt);
    }
}
/// os dispositivos conectados que têm a bateria lida
pub fn bluetooth_batteries() -> Vec<BtDevice> {
    DET_LIST.lock().unwrap().1.iter().filter(|d| d.connected && d.battery >= 0).cloned().collect()
}