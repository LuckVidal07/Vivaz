//! Windows: uma janela por monitor, atrás dos ícones da área de trabalho.

use crate::lang::tr;
use super::{Backend, Output};
use crate::{
    config::Settings,
    gfx::{
        dx::{Device, Screen},
        egl::{Egl, Native},
    },
    wake::Waker,
};
use anyhow::{bail, Context, Result};
use std::{
    ffi::c_void,
    rc::Rc,
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};
use windows_sys::{
    core::{w, BOOL, GUID, PCWSTR},
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
            Gdi::*,
        },
        System::{
            LibraryLoader::GetModuleHandleW,
            Power::*,
            StationsAndDesktops::{CloseDesktop, OpenInputDesktop, DESKTOP_SWITCHDESKTOP},
        },
        UI::{Input::KeyboardAndMouse::GetAsyncKeyState, WindowsAndMessaging::*},
    },
};

struct Monitor {
    id: u32,
    name: String,
    rect: RECT,
    window: HWND,
    screen: Screen,
    pointer: [f32; 2],
    covered: bool,
    /// Uma janela maximizada esconde o papel de parede inteiro
    hidden: bool,
}

/// Onde pendurar as janelas: o pai e, se existir, a camada de ícones que deve ficar por cima.
#[derive(Clone, Copy, PartialEq)]
struct Desktop {
    parent: HWND,
    icons: HWND,
}

pub struct Windows {
    // As telas são soltas em `drop`, antes do dispositivo e do contexto
    device: Rc<Device>,
    egl: Rc<Egl>,
    desktop: Desktop,
    monitors: Vec<Monitor>,
    pressed: bool,
    next_id: u32,
    checked: Instant,
    display: Display,
    /// Última janela registrada como causa de pausa
    blamed: HWND,
}

/// Acompanha se o Windows desligou a tela.
struct Display {
    state: Box<AtomicU32>,
    handle: *mut c_void,
}

impl Display {
    fn watch() -> Self {
        unsafe extern "system" fn changed(state: *const c_void, kind: u32, data: *const c_void) -> u32 {
            if kind == PBT_POWERSETTINGCHANGE && !data.is_null() {
                let s = &*data.cast::<POWERBROADCAST_SETTING>();
                if s.DataLength >= 4 {
                    let v = s.Data.as_ptr().cast::<u32>().read_unaligned();
                    (*state.cast::<AtomicU32>()).store(v, Ordering::Relaxed);
                }
            }
            0
        }
        // GUID_CONSOLE_DISPLAY_STATE: 0 = desligada, 1 = ligada, 2 = escurecida
        let setting = GUID::from_u128(0x6fe69556_704a_47a0_8f24_c28d936fda47);
        let mut this = Self { state: Box::new(AtomicU32::new(1)), handle: std::ptr::null_mut() };
        let mut to = DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS { Callback: Some(changed), Context: (&raw const *this.state).cast_mut().cast() };
        // SAFETY: o sistema copia `to`; `state` fica no mesmo endereço até o cancelamento em `drop`.
        let e = unsafe { PowerSettingRegisterNotification(&setting, DEVICE_NOTIFY_CALLBACK, (&raw mut to).cast(), &raw mut this.handle) };
        if e != 0 {
            log::debug!("sem aviso de tela desligada (erro {e})");
            this.handle = std::ptr::null_mut();
        }
        this
    }

    fn off(&self) -> bool {
        self.state.load(Ordering::Relaxed) == 0
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: registrado em `watch`; depois disto o aviso não é mais chamado.
            unsafe { PowerSettingUnregisterNotification(self.handle as _) };
        }
    }
}

/// Se a sessão está bloqueada: a área de trabalho ativa passa a ser a do sistema.
fn locked() -> bool {
    // SAFETY: abre e fecha um identificador próprio.
    unsafe {
        let d = OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP);
        if d.is_null() {
            return true;
        }
        CloseDesktop(d);
        false
    }
}

unsafe fn child(parent: HWND, class: PCWSTR) -> HWND {
    FindWindowExW(parent, std::ptr::null_mut(), class, std::ptr::null())
}

fn find_desktop() -> Result<Desktop> {
    // SAFETY: só consulta janelas e pede ao Explorer que separe a camada do papel de parede.
    unsafe {
        let progman = FindWindowW(w!("Progman"), std::ptr::null());
        if progman.is_null() {
            bail!(tr!("a área de trabalho do Explorer não foi encontrada", "the Explorer desktop was not found"));
        }
        // Pedir a camada quando ela já existe a recria e derruba quem estiver usando,
        // como outro programa de papel de parede.
        let ready = |icons: HWND| !icons.is_null() && !child(progman, w!("WorkerW")).is_null();
        if !ready(child(progman, w!("SHELLDLL_DefView"))) && classic_layer().is_none() {
            // Mensagem não documentada, usada por todos os programas deste tipo
            for flag in [0, 1] {
                SendMessageTimeoutW(progman, 0x052C, 0xD, flag, SMTO_NORMAL, 1000, std::ptr::null_mut());
            }
        }
        // Windows 11 24H2 em diante: os ícones são filhos diretos do Progman
        let icons = child(progman, w!("SHELLDLL_DefView"));
        if !icons.is_null() {
            return Ok(Desktop { parent: progman, icons });
        }
        let back = classic_layer().context(tr!("a camada do papel de parede não foi encontrada", "the wallpaper layer was not found"))?;
        Ok(Desktop { parent: back, icons: std::ptr::null_mut() })
    }
}

/// Antes do 24H2: um WorkerW vazio logo depois daquele que contém os ícones.
unsafe fn classic_layer() -> Option<HWND> {
    let mut top = std::ptr::null_mut();
    loop {
        top = FindWindowExW(std::ptr::null_mut(), top, w!("WorkerW"), std::ptr::null());
        if top.is_null() {
            return None;
        }
        if !child(top, w!("SHELLDLL_DefView")).is_null() {
            let back = FindWindowExW(std::ptr::null_mut(), top, w!("WorkerW"), std::ptr::null());
            return (!back.is_null()).then_some(back);
        }
    }
}

fn monitors() -> Vec<(String, RECT)> {
    unsafe extern "system" fn add(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        let mut i: MONITORINFOEXW = std::mem::zeroed();
        i.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(m, (&raw mut i).cast()) != 0 {
            let n = i.szDevice.iter().position(|c| *c == 0).unwrap_or(i.szDevice.len());
            let name = String::from_utf16_lossy(&i.szDevice[..n]).trim_start_matches(r"\\.\").to_string();
            (*(out as *mut Vec<(String, RECT)>)).push((name, i.monitorInfo.rcMonitor));
        }
        1
    }
    let mut list: Vec<(String, RECT)> = vec![];
    // SAFETY: `list` vive durante a chamada, que é síncrona.
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(add), &raw mut list as LPARAM) };
    list.sort_by(|a, b| a.0.cmp(&b.0));
    list
}

/// Monitores com alguma janela maximizada, opaca e visível.
fn maximized_windows() -> Vec<HMONITOR> {
    unsafe extern "system" fn check(w: HWND, out: LPARAM) -> BOOL {
        if IsWindowVisible(w) == 0 || IsZoomed(w) == 0 || IsIconic(w) != 0 {
            return 1;
        }
        // Aplicativos suspensos ou noutra área de trabalho virtual contam como visíveis, mas ficam ocultos
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(w, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
        let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
        // Janelas com transparência deixam ver o fundo
        if cloaked == 0 && ex & (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW) == 0 {
            (*(out as *mut Vec<HMONITOR>)).push(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST));
        }
        1
    }
    let mut list: Vec<HMONITOR> = vec![];
    // SAFETY: a enumeração é síncrona e `list` vive durante ela.
    unsafe { EnumWindows(Some(check), &raw mut list as LPARAM) };
    list
}

fn same(a: &RECT, b: &RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

impl Windows {
    pub fn new(_: &Settings) -> Result<Self> {
        let desktop = find_desktop()?;
        // SAFETY: tudo acontece na thread do laço principal.
        let egl = unsafe { Egl::new(Native::Desktop)? };
        let device = Device::new(&egl)?;
        let mut this =
            Self { device, egl, desktop, monitors: vec![], pressed: false, next_id: 1, checked: Instant::now(), display: Display::watch(), blamed: std::ptr::null_mut() };
        this.rebuild()?;
        Ok(this)
    }

    fn rebuild(&mut self) -> Result<()> {
        let mut old = std::mem::take(&mut self.monitors);
        for (name, rect) in monitors() {
            // SAFETY: consulta simples.
            let alive = |m: &Monitor| unsafe { IsWindow(m.window) } != 0;
            if let Some(i) = old.iter().position(|o| o.name == name && same(&o.rect, &rect) && alive(o)) {
                self.monitors.push(old.remove(i));
                continue;
            }
            let window = self.create_window(&rect)?;
            let size = [(rect.right - rect.left) as u32, (rect.bottom - rect.top) as u32];
            let screen = Screen::new(&self.device, window, size)?;
            self.monitors.push(Monitor {
                id: self.next_id,
                name,
                rect,
                window,
                screen,
                pointer: [0.5, 0.5],
                covered: false,
                hidden: false,
            });
            self.next_id += 1;
        }
        self.destroy(old);
        Ok(())
    }

    fn destroy(&self, list: Vec<Monitor>) {
        for m in list {
            drop(m.screen);
            // SAFETY: janela criada por nós; se o Explorer já a destruiu, a chamada só falha.
            unsafe { DestroyWindow(m.window) };
        }
    }

    fn create_window(&self, r: &RECT) -> Result<HWND> {
        attach_window(self.desktop, r)
    }
}

/// Traz a janela de volta para logo abaixo dos ícones, se outra camada passou à frente.
/// O Explorer e outros programas de papel de parede reordenam ou recriam a camada do sistema.
pub fn keep_above(window: HWND) {
    // SAFETY: só consulta e reordena janelas irmãs.
    unsafe {
        let icons = child(GetParent(window), w!("SHELLDLL_DefView"));
        let mut next = if icons.is_null() { std::ptr::null_mut() } else { GetWindow(icons, GW_HWNDNEXT) };
        while !next.is_null() && next != window {
            let mut class = [0u16; 16];
            let n = GetClassNameW(next, class.as_mut_ptr(), 16).max(0) as usize;
            if String::from_utf16_lossy(&class[..n]) == "WorkerW" && IsWindowVisible(next) != 0 {
                log::info!("a camada do sistema cobriu o papel de parede; reposicionando");
                SetWindowPos(window, icons, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                return;
            }
            next = GetWindow(next, GW_HWNDNEXT);
        }
    }
}

/// Janela na camada do papel de parede, para o processo de páginas web.
pub fn desktop_window([x, y, w, h]: [i32; 4]) -> Result<HWND> {
    attach_window(find_desktop()?, &RECT { left: x, top: y, right: x + w, bottom: y + h })
}

fn attach_window(desktop: Desktop, r: &RECT) -> Result<HWND> {
    {
        // SAFETY: sequência padrão de criação; os ponteiros vivem durante as chamadas.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                style: CS_OWNDC,
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: instance,
                hbrBackground: GetStockObject(BLACK_BRUSH),
                lpszClassName: w!("VivazWallpaper"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let ex = WS_EX_LAYERED | WS_EX_NOREDIRECTIONBITMAP | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT;
            let null = std::ptr::null_mut();
            let win = CreateWindowExW(ex, class.lpszClassName, w!("Vivaz"), WS_POPUP, r.left, r.top, w, h, null, null, instance, null);
            if win.is_null() {
                return Err(std::io::Error::last_os_error()).context(tr!("criando a janela", "creating the window"));
            }
            SetLayeredWindowAttributes(win, 0, 255, LWA_ALPHA);
            SetWindowLongPtrW(win, GWL_STYLE, WS_CHILD as isize);
            if SetParent(win, desktop.parent).is_null() {
                let e = std::io::Error::last_os_error();
                DestroyWindow(win);
                return Err(e).context(tr!("entrando na área de trabalho", "attaching to the desktop"));
            }
            let mut at = POINT { x: r.left, y: r.top };
            ScreenToClient(desktop.parent, &mut at);
            // Logo abaixo dos ícones e acima do papel de parede do sistema
            let after = if desktop.icons.is_null() { HWND_TOP } else { desktop.icons };
            SetWindowPos(win, after, at.x, at.y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            Ok(win)
        }
    }
}

impl Windows {

    /// Retângulo do aplicativo em primeiro plano, se não for a própria área de trabalho.
    fn foreground(&self) -> Option<RECT> {
        // SAFETY: consultas simples; os buffers são locais.
        unsafe {
            let win = GetForegroundWindow();
            if win.is_null() || win == GetShellWindow() || IsWindowVisible(win) == 0 {
                return None;
            }
            let mut class = [0u16; 64];
            let n = GetClassNameW(win, class.as_mut_ptr(), 64).max(0) as usize;
            if matches!(String::from_utf16_lossy(&class[..n]).as_str(), "WorkerW" | "Progman") {
                return None;
            }
            // Maximizada com moldura não é tela cheia: a barra de tarefas continua visível
            let mut r = RECT::default();
            (GetWindowRect(win, &mut r) != 0).then_some(r)
        }
    }

    /// Retângulo do aplicativo em primeiro plano, se ele esconder mesmo o que há atrás.
    fn covering(&mut self) -> Option<RECT> {
        let r = self.foreground()?;
        // SAFETY: consultas simples; os buffers são locais.
        unsafe {
            let win = GetForegroundWindow();
            let (mut shell, mut owner, mut cloaked) = (0u32, 0u32, 0u32);
            // Miniaturas da barra de tarefas, visão de tarefas e menus do Windows usam janelas do
            // tamanho da tela, quase todas transparentes
            GetWindowThreadProcessId(GetShellWindow(), &mut shell);
            GetWindowThreadProcessId(win, &mut owner);
            DwmGetWindowAttribute(win, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
            let ex = GetWindowLongPtrW(win, GWL_EXSTYLE) as u32;
            let clear = ex & (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) != 0;
            if owner == shell || cloaked != 0 || clear {
                return None;
            }
            // Registra quem está cobrindo, uma vez por janela, para explicar uma pausa inesperada
            let whole = self.monitors.iter().any(|m| r.left <= m.rect.left && r.top <= m.rect.top && r.right >= m.rect.right && r.bottom >= m.rect.bottom);
            if whole && self.blamed != win {
                self.blamed = win;
                let mut class = [0u16; 64];
                let n = GetClassNameW(win, class.as_mut_ptr(), 64).max(0) as usize;
                log::info!("tela cheia: janela {} do processo {owner}", String::from_utf16_lossy(&class[..n]));
            }
            Some(r)
        }
    }
}

impl Backend for Windows {
    fn name(&self) -> &'static str {
        "Windows"
    }

    fn egl(&self) -> &Rc<Egl> {
        &self.egl
    }

    fn outputs(&self) -> Vec<Output> {
        self.monitors
            .iter()
            .enumerate()
            .map(|(order, m)| Output {
                rect: [m.rect.left, m.rect.top, m.rect.right - m.rect.left, m.rect.bottom - m.rect.top],
                order,
                id: m.id,
                name: m.name.clone(),
                size: [(m.rect.right - m.rect.left) as u32, (m.rect.bottom - m.rect.top) as u32],
                pointer: m.pointer,
                pressed: self.pressed,
                can_draw: !m.hidden,
                covered: m.covered,
            })
            .collect()
    }

    fn wait(&mut self, waker: &Waker, timeout: Duration) -> Result<()> {
        waker.wait_messages(timeout);
        // SAFETY: laço de mensagens das janelas desta thread.
        unsafe {
            let mut m: MSG = std::mem::zeroed();
            while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&m);
            }
            let mut p = POINT::default();
            if GetCursorPos(&mut p) != 0 {
                for m in &mut self.monitors {
                    let r = &m.rect;
                    if (r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y) {
                        m.pointer = [
                            (p.x - r.left) as f32 / (r.right - r.left) as f32,
                            (p.y - r.top) as f32 / (r.bottom - r.top) as f32,
                        ];
                    }
                }
            }
            // Só conta o clique dado na própria área de trabalho
            self.pressed = GetAsyncKeyState(1) < 0 && self.foreground().is_none();
        }
        if self.checked.elapsed() > Duration::from_millis(500) {
            self.checked = Instant::now();
            let full = self.covering();
            for m in &mut self.monitors {
                m.covered = full.as_ref().is_some_and(|f| {
                    let r = &m.rect;
                    f.left <= r.left && f.top <= r.top && f.right >= r.right && f.bottom >= r.bottom
                });
            }
            let dark = self.display.off() || locked();
            let maximized = maximized_windows();
            for m in &mut self.monitors {
                // SAFETY: consulta simples.
                let here = unsafe { MonitorFromRect(&m.rect, MONITOR_DEFAULTTONULL) };
                m.hidden = dark || maximized.contains(&here);
            }
            for m in &self.monitors {
                keep_above(m.window);
            }
            // Monitores mudaram, ou o Explorer reiniciou e levou as janelas junto
            let now = monitors();
            let changed = now.len() != self.monitors.len()
                || now.iter().zip(&self.monitors).any(|((n, r), m)| *n != m.name || !same(r, &m.rect));
            // SAFETY: consulta simples.
            let lost = self.monitors.iter().any(|m| unsafe { IsWindow(m.window) } == 0)
                || unsafe { IsWindow(self.desktop.parent) } == 0;
            if changed || lost {
                match find_desktop() {
                    Ok(d) => {
                        self.desktop = d;
                        self.rebuild()?;
                    }
                    Err(e) => log::debug!("aguardando o Explorer: {e:#}"),
                }
            }
        }
        Ok(())
    }

    fn make_current(&mut self, id: u32) -> Result<()> {
        self.monitors.iter().find(|m| m.id == id).context(tr!("monitor removido", "monitor removed"))?.screen.wait();
        self.egl.make_current()
    }

    fn present(&mut self, id: u32) -> Result<()> {
        let m = self.monitors.iter().find(|m| m.id == id).context(tr!("monitor removido", "monitor removed"))?;
        // Com vários monitores, esperar o vsync de cada um dividiria a taxa de quadros.
        m.screen.present(u32::from(self.monitors.len() == 1))
    }

    fn direct(&self, id: u32) -> Option<glow::Framebuffer> {
        self.monitors.iter().find(|m| m.id == id).and_then(|m| m.screen.direct())
    }

    fn framebuffer(&self, id: u32) -> Option<glow::Framebuffer> {
        self.monitors.iter().find(|m| m.id == id).map(|m| m.screen.target())
    }

    fn configure(&mut self, _: &Settings) -> Result<()> {
        Ok(())
    }
}

impl Drop for Windows {
    fn drop(&mut self) {
        let list = std::mem::take(&mut self.monitors);
        self.destroy(list);
        // SAFETY: pede ao Explorer que redesenhe o papel de parede original.
        unsafe {
            let flags = RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN;
            RedrawWindow(self.desktop.parent, std::ptr::null(), std::ptr::null_mut(), flags);
        }
    }
}
