//! Ícone na área de notificação da barra de tarefas.

use super::{menu, run, shown, spawn_window, Cmd, Entry};
use anyhow::Result;
use std::{
    cell::Cell,
    sync::atomic::{AtomicPtr, Ordering},
    time::{Duration, Instant},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

const NOTICE: u32 = WM_APP + 1;
static WINDOW: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());

thread_local! {
    static ADDED: Cell<bool> = const { Cell::new(false) };
    static ICON: Cell<HICON> = const { Cell::new(std::ptr::null_mut()) };
    /// Mensagem que o Explorer envia ao recriar a barra de tarefas
    static REBORN: Cell<u32> = const { Cell::new(0) };
    static TOLD: Cell<Option<Instant>> = const { Cell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn icon() -> HICON {
    // SAFETY: o Windows aceita PNG como recurso de ícone; os dados são estáticos.
    unsafe {
        let side = GetSystemMetrics(SM_CXSMICON);
        let png: &[u8] = match side {
            ..=16 => include_bytes!("../../icones/vivaz-16.png"),
            17..=24 => include_bytes!("../../icones/vivaz-24.png"),
            25..=32 => include_bytes!("../../icones/vivaz-32.png"),
            _ => include_bytes!("../../icones/vivaz-48.png"),
        };
        CreateIconFromResourceEx(png.as_ptr(), png.len() as u32, 1, 0x0003_0000, side, side, 0)
    }
}

unsafe fn data(window: HWND) -> NOTIFYICONDATAW {
    let mut d: NOTIFYICONDATAW = std::mem::zeroed();
    d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = window;
    d.uID = 1;
    d
}

/// Põe, tira ou atualiza o ícone conforme os ajustes.
unsafe fn sync(window: HWND) {
    let mut d = data(window);
    if !shown() {
        if ADDED.replace(false) {
            Shell_NotifyIconW(NIM_DELETE, &d);
        }
        return;
    }
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    d.uCallbackMessage = NOTICE;
    d.hIcon = ICON.get();
    let name = crate::config::Config::load().ok().and_then(|c| super::title(&c));
    let tip = name.map_or_else(|| "Vivaz".into(), |n| format!("Vivaz · {n}"));
    let end = d.szTip.len() - 1;
    for (to, from) in d.szTip[..end].iter_mut().zip(tip.encode_utf16()) {
        *to = from;
    }
    // Falha enquanto a barra de tarefas não existe; o relógio tenta de novo
    let ok = Shell_NotifyIconW(if ADDED.get() { NIM_MODIFY } else { NIM_ADD }, &d) != 0;
    ADDED.set(ok);
}

unsafe fn fill(menu: HMENU, list: &[Entry], cmds: &mut Vec<Cmd>) {
    for e in list {
        // "&" marcaria a letra seguinte como atalho
        let label = wide(&e.label.replace('&', "&&"));
        let mut flags = MF_STRING | if e.checked { MF_CHECKED } else { 0 };
        if e.separator() {
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        } else if !e.children.is_empty() {
            let sub = CreatePopupMenu();
            fill(sub, &e.children, cmds);
            AppendMenuW(menu, flags | MF_POPUP, sub as usize, label.as_ptr());
        } else {
            if !e.enabled() {
                flags |= MF_GRAYED;
            }
            let id = e.cmd.as_ref().map_or(0, |c| {
                cmds.push(c.clone());
                cmds.len()
            });
            AppendMenuW(menu, flags, id, label.as_ptr());
        }
    }
}

unsafe fn popup(window: HWND) {
    let mut cmds = vec![];
    let root = CreatePopupMenu();
    fill(root, &menu(), &mut cmds);
    let mut at = POINT::default();
    GetCursorPos(&mut at);
    // Sem isto o menu não fecha ao clicar fora
    SetForegroundWindow(window);
    let id = TrackPopupMenu(root, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, 0, window, std::ptr::null());
    PostMessageW(window, WM_NULL, 0, 0);
    DestroyMenu(root); // leva os submenus junto
    if let Some(c) = (id as usize).checked_sub(1).and_then(|i| cmds.get(i)) {
        run(c.clone());
    }
}

unsafe extern "system" fn procedure(w: HWND, msg: u32, a: WPARAM, b: LPARAM) -> LRESULT {
    match msg {
        NOTICE => match b as u32 {
            WM_LBUTTONUP => run(Cmd::Open),
            WM_RBUTTONUP => popup(w),
            // O texto só importa quando alguém vai lê-lo
            WM_MOUSEMOVE if TOLD.get().is_none_or(|t| t.elapsed() > Duration::from_secs(2)) => {
                TOLD.set(Some(Instant::now()));
                sync(w);
            }
            _ => {}
        },
        WM_TIMER if shown() != ADDED.get() => sync(w),
        WM_CLOSE => {
            if ADDED.replace(false) {
                Shell_NotifyIconW(NIM_DELETE, &data(w));
            }
            DestroyWindow(w);
        }
        WM_DESTROY => {
            WINDOW.store(std::ptr::null_mut(), Ordering::Release);
            PostQuitMessage(0);
        }
        m if m != 0 && m == REBORN.get() => {
            ADDED.set(false);
            sync(w);
        }
        _ => return DefWindowProcW(w, msg, a, b),
    }
    0
}

pub fn start() {
    std::thread::spawn(|| {
        // SAFETY: janela, ícone e laço de mensagens pertencem a esta thread.
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: instance, lpszClassName: w!("VivazTray"), ..Default::default() };
            RegisterClassW(&class);
            ICON.set(icon());
            REBORN.set(RegisterWindowMessageW(w!("TaskbarCreated")));
            let null = std::ptr::null_mut();
            // Janela comum, nunca mostrada: as só de mensagens não recebem o aviso do Explorer
            let window = CreateWindowExW(WS_EX_TOOLWINDOW, class.lpszClassName, w!("VivazTray"), WS_POPUP, 0, 0, 0, 0, null, null, instance, null);
            if window.is_null() {
                log::warn!("bandeja: {}", std::io::Error::last_os_error());
                return;
            }
            WINDOW.store(window, Ordering::Release);
            sync(window);
            SetTimer(window, 1, 1000, None);
            let mut m: MSG = std::mem::zeroed();
            while GetMessageW(&mut m, null, 0, 0) > 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            DestroyIcon(ICON.get());
        }
    });
}

pub fn stop() {
    let window = WINDOW.load(Ordering::Acquire);
    if window.is_null() {
        return;
    }
    // SAFETY: a mensagem é ignorada se a janela já não existir.
    unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
    let start = Instant::now();
    while !WINDOW.load(Ordering::Acquire).is_null() && start.elapsed() < Duration::from_millis(500) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Traz a janela que já estiver aberta em vez de abrir outra.
pub fn open_window() -> Result<()> {
    // SAFETY: procura pela classe das janelas da interface e pelo título exato.
    unsafe {
        let w = FindWindowW(w!("Window Class"), w!("Vivaz"));
        if !w.is_null() && IsWindowVisible(w) != 0 {
            if IsIconic(w) != 0 {
                ShowWindow(w, SW_RESTORE);
            }
            SetForegroundWindow(w);
            return Ok(());
        }
    }
    spawn_window()
}
