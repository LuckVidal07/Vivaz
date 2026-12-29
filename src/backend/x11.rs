//! X11: uma janela por monitor, no fundo da pilha e transparente a cliques.

use crate::lang::tr;
use super::{Backend, Output};
use crate::{
    config::{Settings, X11Mode},
    gfx::egl::{Egl, Native},
    wake::Waker,
};
use anyhow::{bail, Context, Result};
use khronos_egl as egl;
use std::{
    os::fd::AsRawFd,
    rc::Rc,
    time::{Duration, Instant},
};
use x11_dl::xlib;
use x11rb::{
    connection::Connection,
    protocol::{
        randr::{self, ConnectionExt as _},
        shape::{self, ConnectionExt as _},
        xproto::*,
        Event,
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_ACTIVE_WINDOW,
        _NET_WM_NAME,
        _NET_WM_STATE,
        _NET_WM_STATE_BELOW,
        _NET_WM_STATE_FULLSCREEN,
        _NET_WM_STATE_MAXIMIZED_HORZ,
        _NET_WM_STATE_MAXIMIZED_VERT,
        _NET_WM_WINDOW_OPACITY,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_STICKY,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        UTF8_STRING,
    }
}

struct Monitor {
    id: u32,
    name: String,
    rect: [i32; 4],
    window: Window,
    surface: egl::Surface,
    pointer: [f32; 2],
    covered: bool,
    /// Uma janela maximizada e opaca esconde o papel de parede
    hidden: bool,
}

/// Display do Xlib, exigido pelo EGL. O resto usa a conexão do x11rb.
struct Display(xlib::Xlib, *mut xlib::Display);

impl Drop for Display {
    fn drop(&mut self) {
        // SAFETY: aberto em `new` e fechado uma única vez.
        unsafe { (self.0.XCloseDisplay)(self.1) };
    }
}

pub struct X11 {
    egl: Rc<Egl>,
    _display: Display,
    conn: RustConnection,
    atoms: Atoms,
    root: Window,
    mode: X11Mode,
    monitors: Vec<Monitor>,
    pressed: bool,
    next_id: u32,
    checked: Instant,
}

impl X11 {
    pub fn new(s: &Settings) -> Result<Self> {
        let (conn, screen) = x11rb::connect(None).context(tr!("conectando ao X11", "connecting to X11"))?;
        let atoms = Atoms::new(&conn)?.reply()?;
        let sc = &conn.setup().roots[screen];
        let (root, visual) = (sc.root, sc.root_visual);
        let version = conn.randr_query_version(1, 5)?.reply().context(tr!("RandR não disponível", "RandR not available"))?;
        if (version.major_version, version.minor_version) < (1, 5) {
            bail!(tr!("é necessário RandR 1.5 ou mais novo", "RandR 1.5 or newer is required"));
        }
        conn.randr_select_input(root, randr::NotifyMask::SCREEN_CHANGE | randr::NotifyMask::OUTPUT_CHANGE)?;

        // SAFETY: o display do Xlib é guardado em `Self` e solto depois do EGL.
        let (display, egl) = unsafe {
            let x = xlib::Xlib::open().context(tr!("libX11 não encontrada", "libX11 not found"))?;
            let d = (x.XOpenDisplay)(std::ptr::null());
            if d.is_null() {
                bail!(tr!("XOpenDisplay falhou", "XOpenDisplay failed"));
            }
            let display = Display(x, d);
            let egl = Egl::new(Native::X11(d.cast(), visual))?;
            (display, egl)
        };
        let mut this = Self {
            egl,
            _display: display,
            conn,
            atoms,
            root,
            mode: s.x11_mode,
            monitors: vec![],
            pressed: false,
            next_id: 1,
            checked: Instant::now(),
        };
        this.rebuild()?;
        Ok(this)
    }

    /// Ajusta as janelas aos monitores atuais, mantendo as que não mudaram.
    fn rebuild(&mut self) -> Result<()> {
        let mut old = std::mem::take(&mut self.monitors);
        for m in self.conn.randr_get_monitors(self.root, true)?.reply()?.monitors {
            let name = String::from_utf8_lossy(&self.conn.get_atom_name(m.name)?.reply()?.name).into_owned();
            let rect = [m.x as i32, m.y as i32, m.width as i32, m.height as i32];
            if let Some(i) = old.iter().position(|o| o.name == name && o.rect == rect) {
                self.monitors.push(old.remove(i));
                continue;
            }
            let window = self.create_window(rect)?;
            // SAFETY: a janela existe no servidor (create_window sincroniza) até `destroy`.
            let surface = unsafe { self.egl.create_surface(window as usize as *mut _)? };
            self.monitors.push(Monitor {
                id: self.next_id,
                name,
                rect,
                window,
                surface,
                pointer: [0.5, 0.5],
                covered: false,
                hidden: false,
            });
            self.next_id += 1;
        }
        self.destroy(old)
    }

    fn destroy(&self, list: Vec<Monitor>) -> Result<()> {
        for m in list {
            self.egl.destroy_surface(m.surface);
            self.conn.destroy_window(m.window)?;
        }
        self.conn.flush()?;
        Ok(())
    }

    fn create_window(&self, [x, y, w, h]: [i32; 4]) -> Result<Window> {
        let (c, a) = (&self.conn, &self.atoms);
        let win = c.generate_id()?;
        let aux = CreateWindowAux::new()
            .background_pixel(0)
            .override_redirect(u32::from(self.mode == X11Mode::Override))
            .event_mask(EventMask::NO_EVENT);
        c.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            win,
            self.root,
            x as i16,
            y as i16,
            w as u16,
            h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &aux,
        )?;
        let atom = AtomEnum::ATOM;
        c.change_property32(
            PropMode::REPLACE,
            win,
            a._NET_WM_WINDOW_TYPE,
            atom,
            &[a._NET_WM_WINDOW_TYPE_DESKTOP],
        )?;
        c.change_property32(
            PropMode::REPLACE,
            win,
            a._NET_WM_STATE,
            atom,
            &[
                a._NET_WM_STATE_BELOW,
                a._NET_WM_STATE_STICKY,
                a._NET_WM_STATE_SKIP_TASKBAR,
                a._NET_WM_STATE_SKIP_PAGER,
            ],
        )?;
        c.change_property8(PropMode::REPLACE, win, AtomEnum::WM_CLASS, AtomEnum::STRING, b"vivaz\0Vivaz\0")?;
        c.change_property8(PropMode::REPLACE, win, AtomEnum::WM_NAME, AtomEnum::STRING, b"Vivaz")?;
        c.change_property8(PropMode::REPLACE, win, a._NET_WM_NAME, a.UTF8_STRING, b"Vivaz")?;
        // Região de entrada vazia: os cliques chegam ao que estiver embaixo.
        c.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, win, 0, 0, &[])?;
        c.map_window(win)?;
        c.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::BELOW))?;
        c.sync()?;
        Ok(win)
    }

    fn update_pointer(&mut self) -> Result<()> {
        let p = self.conn.query_pointer(self.root)?.reply()?;
        self.pressed = p.mask.contains(KeyButMask::BUTTON1);
        let (px, py) = (p.root_x as i32, p.root_y as i32);
        for m in &mut self.monitors {
            let [x, y, w, h] = m.rect;
            if (x..x + w).contains(&px) && (y..y + h).contains(&py) {
                m.pointer = [(px - x) as f32 / w as f32, (py - y) as f32 / h as f32];
            }
        }
        Ok(())
    }

    /// Retângulo da janela ativa, se estiver em tela cheia.
    fn fullscreen_rect(&self) -> Result<Option<[i32; 4]>> {
        let get = |w, prop, ty| -> Result<Vec<u32>> {
            let r = self.conn.get_property(false, w, prop, ty, 0, 64)?.reply()?;
            Ok(r.value32().map(Iterator::collect).unwrap_or_default())
        };
        let active = get(self.root, self.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW)?;
        let Some(&win) = active.first().filter(|w| **w != 0) else { return Ok(None) };
        if !get(win, self.atoms._NET_WM_STATE, AtomEnum::ATOM)?.contains(&self.atoms._NET_WM_STATE_FULLSCREEN) {
            return Ok(None);
        }
        let g = self.conn.get_geometry(win)?.reply()?;
        let t = self.conn.translate_coordinates(win, self.root, 0, 0)?.reply()?;
        Ok(Some([t.dst_x as i32, t.dst_y as i32, g.width as i32, g.height as i32]))
    }

    /// Centro da janela ativa, se estiver maximizada e não deixar ver o que há atrás.
    fn maximized_center(&self) -> Result<Option<[i32; 2]>> {
        let get = |w, p, t| -> Result<Vec<u32>> {
            Ok(self.conn.get_property(false, w, p, t, 0, 64)?.reply()?.value32().into_iter().flatten().collect())
        };
        let Some(&win) = get(self.root, self.atoms._NET_ACTIVE_WINDOW, AtomEnum::WINDOW)?.first().filter(|w| **w != 0) else {
            return Ok(None);
        };
        let state = get(win, self.atoms._NET_WM_STATE, AtomEnum::ATOM)?;
        let max = [self.atoms._NET_WM_STATE_MAXIMIZED_HORZ, self.atoms._NET_WM_STATE_MAXIMIZED_VERT];
        let g = self.conn.get_geometry(win)?.reply()?;
        // Janelas de 32 bits ou com opacidade definida podem ser transparentes
        let clear = g.depth == 32 || !get(win, self.atoms._NET_WM_WINDOW_OPACITY, AtomEnum::CARDINAL)?.is_empty();
        if clear || !max.iter().all(|a| state.contains(a)) {
            return Ok(None);
        }
        let t = self.conn.translate_coordinates(win, self.root, g.width as i16 / 2, g.height as i16 / 2)?.reply()?;
        Ok(Some([t.dst_x as i32, t.dst_y as i32]))
    }
}

impl Backend for X11 {
    fn name(&self) -> &'static str {
        "X11"
    }

    fn egl(&self) -> &Rc<Egl> {
        &self.egl
    }

    fn outputs(&self) -> Vec<Output> {
        self.monitors
            .iter()
            .enumerate()
            .map(|(order, m)| Output {
                rect: m.rect,
                order,
                id: m.id,
                name: m.name.clone(),
                size: [m.rect[2] as u32, m.rect[3] as u32],
                pointer: m.pointer,
                pressed: self.pressed,
                can_draw: !m.hidden,
                covered: m.covered,
            })
            .collect()
    }

    fn wait(&mut self, waker: &Waker, timeout: Duration) -> Result<()> {
        self.conn.flush()?;
        let mut changed = false;
        let mut event = self.conn.poll_for_event()?;
        if event.is_none() {
            waker.wait(self.conn.stream().as_raw_fd(), timeout)?;
            event = self.conn.poll_for_event()?;
        }
        while let Some(e) = event {
            changed |= matches!(e, Event::RandrScreenChangeNotify(_) | Event::RandrNotify(_));
            event = self.conn.poll_for_event()?;
        }
        if changed {
            self.rebuild()?;
        }
        self.update_pointer().context(tr!("a conexão com o X11 foi encerrada", "the connection to X11 was closed"))?;
        if self.checked.elapsed() > Duration::from_millis(500) {
            self.checked = Instant::now();
            // A janela ativa pode fechar no meio da consulta; nesse caso, nada está cobrindo.
            let full = self.fullscreen_rect().ok().flatten();
            let max = self.maximized_center().ok().flatten();
            for m in &mut self.monitors {
                let [x, y, w, h] = m.rect;
                m.hidden = max.is_some_and(|[cx, cy]| (x..x + w).contains(&cx) && (y..y + h).contains(&cy));
                m.covered = full
                    .is_some_and(|[fx, fy, fw, fh]| fx <= x && fy <= y && fx + fw >= x + w && fy + fh >= y + h);
            }
        }
        Ok(())
    }

    fn make_current(&mut self, id: u32) -> Result<()> {
        let m = self.monitors.iter().find(|m| m.id == id).context(tr!("monitor removido", "monitor removed"))?;
        self.egl.make_current(Some(m.surface))?;
        // Com vários monitores, esperar o vsync de cada um dividiria a taxa de quadros.
        self.egl.swap_interval(i32::from(self.monitors.len() == 1));
        Ok(())
    }

    fn present(&mut self, id: u32) -> Result<()> {
        let m = self.monitors.iter().find(|m| m.id == id).context(tr!("monitor removido", "monitor removed"))?;
        self.egl.swap(m.surface)
    }

    fn configure(&mut self, s: &Settings) -> Result<()> {
        if self.mode != s.x11_mode {
            self.mode = s.x11_mode;
            let old = std::mem::take(&mut self.monitors);
            self.destroy(old)?;
            self.rebuild()?;
        }
        Ok(())
    }
}

impl Drop for X11 {
    fn drop(&mut self) {
        let list = std::mem::take(&mut self.monitors);
        let _ = self.destroy(list);
    }
}
