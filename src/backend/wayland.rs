//! Wayland via wlr-layer-shell (Sway, Hyprland, KDE Plasma, niri, river, COSMIC...).

use crate::lang::tr;
use super::{kwin, plasma, Backend, Output};
use crate::{
    config::{Layer, Settings},
    gfx::egl::{Egl, Native},
    wake::Waker,
};
use anyhow::{bail, Context, Result};
use khronos_egl as egl;
use std::{
    collections::{HashMap, HashSet},
    os::fd::AsRawFd,
    rc::Rc,
    time::Duration,
};
use wayland_client::{
    backend::ObjectId,
    delegate_noop, event_created_child,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_callback::{self, WlCallback},
        wl_compositor::WlCompositor,
        wl_output::{self, WlOutput},
        wl_pointer::{self, WlPointer},
        wl_region::WlRegion,
        wl_registry::{self, WlRegistry},
        wl_seat::{self, WlSeat},
        wl_surface::WlSurface,
    },
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
};
use wayland_egl::WlEglSurface;
use wayland_protocols::wp::{
    fractional_scale::v1::client::{
        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
        wp_fractional_scale_v1::{self, WpFractionalScaleV1},
    },
    viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter},
};
use wayland_protocols_plasma::{
    plasma_virtual_desktop::client::{
        org_kde_plasma_virtual_desktop::{self as plasma_desktop, OrgKdePlasmaVirtualDesktop},
        org_kde_plasma_virtual_desktop_management::{self as plasma_desktops, OrgKdePlasmaVirtualDesktopManagement},
    },
    plasma_window_management::client::{
        org_kde_plasma_window::{self as plasma_window, OrgKdePlasmaWindow},
        org_kde_plasma_window_management::{self as plasma_windows, OrgKdePlasmaWindowManagement},
    },
};
use wayland_protocols_wlr::{
    foreign_toplevel::v1::client::{
        zwlr_foreign_toplevel_handle_v1::{self as toplevel, ZwlrForeignToplevelHandleV1},
        zwlr_foreign_toplevel_manager_v1::{self as toplevel_manager, ZwlrForeignToplevelManagerV1},
    },
    layer_shell::v1::client::{
        zwlr_layer_shell_v1::{self, ZwlrLayerShellV1},
        zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1},
    },
};

struct Surface {
    wl: WlSurface,
    layer: ZwlrLayerSurfaceV1,
    viewport: Option<WpViewport>,
    fractional: Option<WpFractionalScaleV1>,
    /// Escala fracionária em 1/120; zero enquanto desconhecida
    scale120: u32,
    logical: [u32; 2],
    configured: bool,
    frame_pending: bool,
    window: Option<(WlEglSurface, egl::Surface)>,
    window_size: [u32; 2],
}

struct Monitor {
    global: u32,
    wl: WlOutput,
    name: String,
    scale: i32,
    /// Posição na área de trabalho
    pos: [i32; 2],
    /// O compositor já descreveu o monitor (evento `done`)
    ready: bool,
    surface: Option<Surface>,
    pointer: [f32; 2],
    pressed: bool,
}

impl Monitor {
    fn center(&self) -> [i32; 2] {
        let size = self.surface.as_ref().map_or([0, 0], |s| s.logical);
        [0, 1].map(|i| self.pos[i] + size[i] as i32 / 2)
    }

    fn pixel_size(&self) -> [u32; 2] {
        let Some(s) = &self.surface else { return [0, 0] };
        s.logical.map(|v| {
            if s.scale120 > 0 && s.viewport.is_some() {
                (v * s.scale120 + 60) / 120
            } else {
                v * self.scale as u32
            }
        })
    }
}

#[derive(Default)]
struct Toplevel {
    outputs: HashSet<ObjectId>,
    fullscreen: bool,
}

/// Janela descrita pelo KDE, que informa a posição em vez dos monitores
#[derive(Default)]
struct PlasmaWindow {
    flags: u32,
    rect: [i32; 4],
    /// Áreas de trabalho virtuais em que aparece
    desktops: HashSet<String>,
}

/// Janelas do KDE, que não tem o protocolo comum para acompanhá-las
#[derive(Default)]
struct Plasma {
    windows: HashMap<ObjectId, PlasmaWindow>,
    /// Área de trabalho virtual atual
    desktop: Option<String>,
    showing_desktop: bool,
}

impl Plasma {
    const MINIMIZED: u32 = 0x2;
    const MAXIMIZED: u32 = 0x4;
    const FULLSCREEN: u32 = 0x8;
    const ON_ALL_DESKTOPS: u32 = 0x40;
    const SHADED: u32 = 0x4000;

    /// Se uma janela à vista, no estado `state`, ocupa o monitor cujo centro é `center`.
    fn covers(&self, state: u32, center: [i32; 2]) -> bool {
        !self.showing_desktop
            && self.windows.values().any(|w| {
                let here = w.flags & Self::ON_ALL_DESKTOPS != 0
                    || w.desktops.is_empty()
                    || self.desktop.as_ref().is_none_or(|d| w.desktops.contains(d));
                w.flags & state != 0
                    && w.flags & (Self::MINIMIZED | Self::SHADED) == 0
                    && here
                    && (0..2).all(|i| (w.rect[i]..w.rect[i] + w.rect[i + 2]).contains(&center[i]))
            })
    }
}

struct State {
    qh: QueueHandle<State>,
    compositor: WlCompositor,
    layer_shell: ZwlrLayerShellV1,
    viewporter: Option<WpViewporter>,
    fractional: Option<WpFractionalScaleManagerV1>,
    monitors: Vec<Monitor>,
    toplevels: HashMap<ObjectId, Toplevel>,
    plasma: Plasma,
    pointer: Option<WlPointer>,
    /// Monitor sob o mouse
    hover: Option<u32>,
    layer: Layer,
    /// Camada das configurações, usada enquanto o Plasma esconde o que está atrás dele
    wanted: Layer,
    click_through: bool,
    /// No KDE, a posição do mouse que atravessa o wallpaper
    kwin: Option<kwin::Pointer>,
    /// No KDE, mostra os ícones na frente do wallpaper
    icons: Option<plasma::Desktop>,
    /// Janelas EGL a destruir fora do tratamento de eventos
    trash: Vec<Surface>,
}

pub struct Wayland {
    // A ordem importa: o EGL precisa ser solto antes da conexão.
    egl: Rc<Egl>,
    state: State,
    queue: EventQueue<State>,
    conn: Connection,
}

fn layer_of(l: Layer) -> zwlr_layer_shell_v1::Layer {
    match l {
        Layer::Background => zwlr_layer_shell_v1::Layer::Background,
        Layer::Bottom => zwlr_layer_shell_v1::Layer::Bottom,
    }
}

/// Sem região de entrada, o compositor entrega o mouse à superfície de trás. Vale a partir do próximo commit.
fn accept_mouse(compositor: &WlCompositor, qh: &QueueHandle<State>, wl: &WlSurface, yes: bool) {
    if yes {
        wl.set_input_region(None);
    } else {
        let empty = compositor.create_region(qh, ());
        wl.set_input_region(Some(&empty));
        empty.destroy();
    }
}

impl Wayland {
    pub fn new(s: &Settings) -> Result<Self> {
        let conn = Connection::connect_to_env().context(tr!("conectando ao Wayland", "connecting to Wayland"))?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
        let qh = queue.handle();
        let Ok(layer_shell) = globals.bind(&qh, 1..=4, ()) else {
            bail!(tr!(
                "este compositor não oferece o protocolo wlr-layer-shell, necessário para desenhar \
                 atrás das janelas.\nO GNOME no Wayland não o implementa: use uma sessão X11 ou outro \
                 compositor (KDE Plasma, Hyprland, Sway, niri, COSMIC...).",
                "this compositor does not offer the wlr-layer-shell protocol, needed to draw \
                 behind the windows.\nGNOME on Wayland does not implement it: use an X11 session or another \
                 compositor (KDE Plasma, Hyprland, Sway, niri, COSMIC...)."
            ));
        };
        let mut state = State {
            compositor: globals.bind(&qh, 4..=6, ()).context("wl_compositor")?,
            layer_shell,
            viewporter: globals.bind(&qh, 1..=1, ()).ok(),
            fractional: globals.bind(&qh, 1..=1, ()).ok(),
            monitors: vec![],
            toplevels: HashMap::new(),
            plasma: Plasma::default(),
            pointer: None,
            hover: None,
            layer: s.effective_layer(),
            click_through: s.click_through,
            kwin: crate::desktop::in_kde().then(kwin::Pointer::new),
            icons: crate::desktop::in_kde().then(plasma::Desktop::new),
            wanted: s.effective_layer(),
            trash: vec![],
            qh: qh.clone(),
        };
        let _: Option<WlSeat> = globals.bind(&qh, 1..=5, ()).ok();
        // O KDE não tem o protocolo comum para acompanhar as janelas, só o próprio
        if globals.bind::<ZwlrForeignToplevelManagerV1, _, _>(&qh, 1..=3, ()).is_err() {
            let _: Option<OrgKdePlasmaWindowManagement> = globals.bind(&qh, 13..=16, ()).ok();
            let _: Option<OrgKdePlasmaVirtualDesktopManagement> = globals.bind(&qh, 1..=2, ()).ok();
        }
        for g in globals.contents().clone_list() {
            if g.interface == WlOutput::interface().name {
                state.add_output(globals.registry(), g.name, g.version);
            }
        }
        // Primeiro os dados dos monitores, depois a configuração das superfícies.
        queue.roundtrip(&mut state)?;
        queue.roundtrip(&mut state)?;
        // SAFETY: a conexão vive em `Self` e é solta depois do EGL.
        let egl = unsafe { Egl::new(Native::Wayland(conn.backend().display_ptr().cast()))? };
        Ok(Self { egl, state, queue, conn })
    }

    fn passing(&self) -> Option<&kwin::Pointer> {
        self.state.kwin.as_ref().filter(|_| self.state.click_through)
    }

    fn cleanup(&mut self) {
        for mut s in self.state.trash.drain(..) {
            if let Some((_window, surface)) = s.window.take() {
                self.egl.destroy_surface(surface);
            }
            if let Some(f) = &s.fractional {
                f.destroy();
            }
            if let Some(v) = &s.viewport {
                v.destroy();
            }
            s.layer.destroy();
            s.wl.destroy();
        }
    }
}

impl Backend for Wayland {
    fn name(&self) -> &'static str {
        "Wayland"
    }

    fn egl(&self) -> &Rc<Egl> {
        &self.egl
    }

    fn outputs(&self) -> Vec<Output> {
        self.state
            .monitors
            .iter()
            .filter(|m| m.surface.as_ref().is_some_and(|s| s.configured))
            .map(|m| (m, m.center()))
            .map(|(m, center)| Output {
                rect: [0; 4],
                order: self.state.monitors.iter().filter(|o| o.global < m.global).count(),
                id: m.global,
                name: m.name.clone(),
                size: m.pixel_size(),
                pointer: self.passing().and_then(|k| k.at(&m.name)).unwrap_or(m.pointer),
                pressed: m.pressed,
                // Atrás de uma janela maximizada não há o que mostrar
                can_draw: m.surface.as_ref().is_some_and(|s| !s.frame_pending)
                    && !self.state.plasma.covers(Plasma::MAXIMIZED, center),
                covered: self.state.plasma.covers(Plasma::FULLSCREEN, center)
                    || self.state.toplevels.values().any(|t| t.fullscreen && t.outputs.contains(&m.wl.id())),
            })
            .collect()
    }

    fn wait(&mut self, waker: &Waker, timeout: Duration) -> Result<()> {
        let done = self.queue.dispatch_pending(&mut self.state)?;
        self.queue.flush()?;
        if done == 0 {
            if let Some(guard) = self.queue.prepare_read() {
                let fd = guard.connection_fd().as_raw_fd();
                if waker.wait(fd, timeout)? {
                    match guard.read() {
                        Err(wayland_client::backend::WaylandError::Io(e))
                            if e.kind() == std::io::ErrorKind::WouldBlock => {}
                        r => {
                            r.context(tr!("a conexão com o compositor foi encerrada", "the connection to the compositor was closed"))?;
                        }
                    }
                }
            }
            self.queue.dispatch_pending(&mut self.state)?;
        }
        self.state.update_layer();
        self.cleanup();
        self.conn.flush()?;
        Ok(())
    }

    fn make_current(&mut self, id: u32) -> Result<()> {
        let m = self.state.monitors.iter_mut().find(|m| m.global == id).context(tr!("monitor removido", "monitor removed"))?;
        let size = m.pixel_size();
        let output_scale = m.scale;
        let s = m.surface.as_mut().context(tr!("superfície fechada", "surface closed"))?;
        if s.window.is_none() {
            let win = WlEglSurface::new(s.wl.id(), size[0] as i32, size[1] as i32)?;
            // SAFETY: a wl_egl_window é guardada junto da superfície EGL criada a partir dela.
            let surface = unsafe { self.egl.create_surface(win.ptr() as *mut _)? };
            s.window = Some((win, surface));
            s.window_size = [0, 0];
            self.egl.make_current(Some(surface))?;
            // O ritmo vem dos frame callbacks; o swap nunca deve bloquear.
            self.egl.swap_interval(0);
        }
        let (win, surface) = s.window.as_ref().unwrap();
        self.egl.make_current(Some(*surface))?;
        if s.window_size != size {
            win.resize(size[0] as i32, size[1] as i32, 0, 0);
            s.window_size = size;
        }
        match &s.viewport {
            Some(v) if s.scale120 > 0 => {
                s.wl.set_buffer_scale(1);
                v.set_destination(s.logical[0] as i32, s.logical[1] as i32);
            }
            _ => s.wl.set_buffer_scale(output_scale),
        }
        Ok(())
    }

    fn present(&mut self, id: u32) -> Result<()> {
        let m = self.state.monitors.iter_mut().find(|m| m.global == id).context(tr!("monitor removido", "monitor removed"))?;
        let s = m.surface.as_mut().context(tr!("superfície fechada", "surface closed"))?;
        let (_, surface) = s.window.as_ref().context(tr!("superfície sem janela", "surface has no window"))?;
        s.wl.frame(&self.state.qh, id);
        s.frame_pending = true;
        self.egl.swap(*surface)
    }

    fn follow_pointer(&mut self, on: bool) {
        let on = on && self.state.click_through;
        if let Some(k) = &mut self.state.kwin {
            k.follow(on);
        }
    }

    fn configure(&mut self, s: &Settings) -> Result<()> {
        if self.state.click_through != s.click_through {
            self.state.click_through = s.click_through;
            for m in &mut self.state.monitors {
                (m.pointer, m.pressed) = ([0.5, 0.5], false);
                if let Some(surf) = &m.surface {
                    accept_mouse(&self.state.compositor, &self.state.qh, &surf.wl, !s.click_through);
                    surf.wl.commit();
                }
            }
        }
        self.state.wanted = s.effective_layer();
        self.state.update_layer();
        Ok(())
    }

    fn layer(&self) -> Layer {
        self.state.layer
    }

    fn reveal(&mut self) {
        if let Some(i) = &self.state.icons {
            i.check();
        }
    }
}

impl Drop for Wayland {
    fn drop(&mut self) {
        // O fundo do Plasma volta antes de o wallpaper sair
        self.state.icons = None;
        for m in &mut self.state.monitors {
            self.state.trash.extend(m.surface.take());
        }
        self.cleanup();
        let _ = self.conn.flush();
    }
}

impl State {
    fn add_output(&mut self, registry: &WlRegistry, name: u32, version: u32) {
        self.monitors.push(Monitor {
            global: name,
            wl: registry.bind(name, version.min(4), &self.qh, name),
            name: format!("monitor-{name}"),
            scale: 1, pos: [0, 0],
            ready: false,
            surface: None,
            pointer: [0.5, 0.5],
            pressed: false,
        });
    }

    /// Atrás dos ícones só quando o Plasma já deixa ver o wallpaper e não há cliques a receber.
    fn update_layer(&mut self) {
        let behind = self.click_through && self.icons.as_ref().is_some_and(|i| i.ready());
        let layer = if behind { Layer::Background } else { self.wanted };
        if self.layer == layer {
            return;
        }
        self.layer = layer;
        for surf in self.monitors.iter().filter_map(|m| m.surface.as_ref()) {
            if surf.layer.version() >= 2 {
                surf.layer.set_layer(layer_of(layer));
                surf.wl.commit();
            }
        }
    }

    fn create_surface(&mut self, global: u32) {
        let qh = &self.qh;
        let Some(m) = self.monitors.iter_mut().find(|m| m.global == global) else { return };
        if m.surface.is_some() {
            return;
        }
        let wl = self.compositor.create_surface(qh, ());
        let layer =
            self.layer_shell.get_layer_surface(&wl, Some(&m.wl), layer_of(self.layer), crate::desktop::namespace().to_string_lossy().into(), qh, global);
        layer.set_anchor(Anchor::all());
        layer.set_size(0, 0);
        layer.set_exclusive_zone(-1); // ignora painéis: ocupa a tela toda
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        if let Some(i) = &self.icons {
            i.check();
        }
        let viewport = self.viewporter.as_ref().map(|v| v.get_viewport(&wl, qh, ()));
        let fractional = self.fractional.as_ref().map(|f| f.get_fractional_scale(&wl, qh, global));
        accept_mouse(&self.compositor, qh, &wl, !self.click_through);
        wl.commit();
        m.surface = Some(Surface {
            wl,
            layer,
            viewport,
            fractional,
            scale120: 0,
            logical: [0, 0],
            configured: false,
            frame_pending: false,
            window: None,
            window_size: [0, 0],
        });
    }

    fn surface(&mut self, global: u32) -> Option<&mut Surface> {
        self.monitors.iter_mut().find(|m| m.global == global)?.surface.as_mut()
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(s: &mut Self, r: &WlRegistry, e: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {
        match e {
            wl_registry::Event::Global { name, interface, version } if interface == WlOutput::interface().name => {
                s.add_output(r, name, version);
            }
            wl_registry::Event::GlobalRemove { name } => {
                if let Some(i) = s.monitors.iter().position(|m| m.global == name) {
                    let mut m = s.monitors.remove(i);
                    s.trash.extend(m.surface.take());
                    if m.wl.version() >= 3 {
                        m.wl.release();
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for State {
    fn event(s: &mut Self, o: &WlOutput, e: wl_output::Event, id: &u32, _: &Connection, _: &QueueHandle<Self>) {
        let Some(m) = s.monitors.iter_mut().find(|m| m.global == *id) else { return };
        match e {
            wl_output::Event::Name { name } => m.name = name,
            wl_output::Event::Scale { factor } => m.scale = factor.max(1),
            wl_output::Event::Geometry { x, y, .. } => m.pos = [x, y],
            wl_output::Event::Done => m.ready = true,
            // A versão 1 do protocolo não tem o evento `done`
            wl_output::Event::Mode { .. } if o.version() < 2 => m.ready = true,
            _ => {}
        }
        if m.ready {
            s.create_surface(*id);
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, u32> for State {
    fn event(s: &mut Self, l: &ZwlrLayerSurfaceV1, e: zwlr_layer_surface_v1::Event, id: &u32, _: &Connection, _: &QueueHandle<Self>) {
        match e {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                l.ack_configure(serial);
                if let Some(surf) = s.surface(*id).filter(|x| x.layer == *l && width > 0 && height > 0) {
                    surf.logical = [width, height];
                    surf.configured = true;
                }
            }
            zwlr_layer_surface_v1::Event::Closed => {
                if let Some(m) = s.monitors.iter_mut().find(|m| m.surface.as_ref().is_some_and(|x| x.layer == *l)) {
                    s.trash.extend(m.surface.take());
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<WlCallback, u32> for State {
    fn event(s: &mut Self, _: &WlCallback, e: wl_callback::Event, id: &u32, _: &Connection, _: &QueueHandle<Self>) {
        if let (wl_callback::Event::Done { .. }, Some(surf)) = (e, s.surface(*id)) {
            surf.frame_pending = false;
        }
    }
}

impl Dispatch<WpFractionalScaleV1, u32> for State {
    fn event(s: &mut Self, _: &WpFractionalScaleV1, e: wp_fractional_scale_v1::Event, id: &u32, _: &Connection, _: &QueueHandle<Self>) {
        if let (wp_fractional_scale_v1::Event::PreferredScale { scale }, Some(surf)) = (e, s.surface(*id)) {
            surf.scale120 = scale;
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(s: &mut Self, seat: &WlSeat, e: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = e {
            let has = c.contains(wl_seat::Capability::Pointer);
            if has && s.pointer.is_none() {
                s.pointer = Some(seat.get_pointer(qh, ()));
            } else if !has {
                if let Some(p) = s.pointer.take().filter(|p| p.version() >= 3) {
                    p.release();
                }
            }
        }
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(s: &mut Self, _: &WlPointer, e: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let (x, y) = match e {
            wl_pointer::Event::Enter { surface, surface_x, surface_y, .. } => {
                s.hover = s
                    .monitors
                    .iter()
                    .find(|m| m.surface.as_ref().is_some_and(|x| x.wl == surface))
                    .map(|m| m.global);
                (surface_x, surface_y)
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => (surface_x, surface_y),
            wl_pointer::Event::Leave { .. } => {
                s.hover = None;
                s.monitors.iter_mut().for_each(|m| m.pressed = false);
                return;
            }
            wl_pointer::Event::Button { state, .. } => {
                let hover = s.hover;
                if let Some(m) = s.monitors.iter_mut().find(|m| Some(m.global) == hover) {
                    m.pressed = state == WEnum::Value(wl_pointer::ButtonState::Pressed);
                }
                return;
            }
            _ => return,
        };
        let hover = s.hover;
        if let Some(m) = s.monitors.iter_mut().find(|m| Some(m.global) == hover) {
            if let Some(surf) = &m.surface {
                m.pointer = [x as f32 / surf.logical[0].max(1) as f32, y as f32 / surf.logical[1].max(1) as f32];
            }
        }
    }
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(s: &mut Self, _: &ZwlrForeignToplevelManagerV1, e: toplevel_manager::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let toplevel_manager::Event::Toplevel { toplevel } = e {
            s.toplevels.insert(toplevel.id(), Toplevel::default());
        }
    }

    event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        toplevel_manager::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(s: &mut Self, h: &ZwlrForeignToplevelHandleV1, e: toplevel::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let Some(t) = s.toplevels.get_mut(&h.id()) else { return };
        match e {
            toplevel::Event::OutputEnter { output } => {
                t.outputs.insert(output.id());
            }
            toplevel::Event::OutputLeave { output } => {
                t.outputs.remove(&output.id());
            }
            toplevel::Event::State { state } => {
                let has = |v: toplevel::State| {
                    state.chunks_exact(4).any(|c| u32::from_ne_bytes(c.try_into().unwrap()) == v as u32)
                };
                // Exige foco: uma janela em tela cheia noutra área de trabalho não cobre nada.
                t.fullscreen = has(toplevel::State::Fullscreen) && has(toplevel::State::Activated);
            }
            toplevel::Event::Closed => {
                s.toplevels.remove(&h.id());
                h.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<OrgKdePlasmaWindowManagement, ()> for State {
    fn event(s: &mut Self, m: &OrgKdePlasmaWindowManagement, e: plasma_windows::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match e {
            plasma_windows::Event::WindowWithUuid { uuid, .. } => {
                s.plasma.windows.insert(m.get_window_by_uuid(uuid, qh, ()).id(), PlasmaWindow::default());
            }
            plasma_windows::Event::ShowDesktopChanged { state } => s.plasma.showing_desktop = state != 0,
            _ => {}
        }
    }
}

impl Dispatch<OrgKdePlasmaWindow, ()> for State {
    fn event(s: &mut Self, w: &OrgKdePlasmaWindow, e: plasma_window::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let Some(p) = s.plasma.windows.get_mut(&w.id()) else { return };
        match e {
            plasma_window::Event::StateChanged { flags } => p.flags = flags,
            plasma_window::Event::Geometry { x, y, width, height } => p.rect = [x, y, width as i32, height as i32],
            plasma_window::Event::VirtualDesktopEntered { id } => {
                p.desktops.insert(id);
            }
            plasma_window::Event::VirtualDesktopLeft { is } => {
                p.desktops.remove(&is);
            }
            plasma_window::Event::Unmapped => {
                s.plasma.windows.remove(&w.id());
                w.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<OrgKdePlasmaVirtualDesktopManagement, ()> for State {
    fn event(_: &mut Self, m: &OrgKdePlasmaVirtualDesktopManagement, e: plasma_desktops::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let plasma_desktops::Event::DesktopCreated { desktop_id, .. } = e {
            m.get_virtual_desktop(desktop_id.clone(), qh, desktop_id);
        }
    }
}

impl Dispatch<OrgKdePlasmaVirtualDesktop, String> for State {
    fn event(s: &mut Self, _: &OrgKdePlasmaVirtualDesktop, e: plasma_desktop::Event, id: &String, _: &Connection, _: &QueueHandle<Self>) {
        if let plasma_desktop::Event::Activated = e {
            s.plasma.desktop = Some(id.clone());
        }
    }
}

delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlRegion);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ZwlrLayerShellV1);
delegate_noop!(State: WpViewporter);
delegate_noop!(State: WpViewport);
delegate_noop!(State: WpFractionalScaleManagerV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plasma_window_covers_only_what_is_visible() {
        let mut p = Plasma { desktop: Some("a".into()), ..Default::default() };
        let id = ObjectId::null();
        let full = Plasma::FULLSCREEN;
        p.windows.insert(id.clone(), PlasmaWindow { flags: full, rect: [0, 0, 1920, 1080], desktops: ["a".into()].into() });
        assert!(p.covers(full, [960, 540]));
        assert!(!p.covers(full, [2880, 540]), "outro monitor");
        assert!(!p.covers(Plasma::MAXIMIZED, [960, 540]));
        p.showing_desktop = true;
        assert!(!p.covers(full, [960, 540]));
        p.showing_desktop = false;
        p.desktop = Some("b".into());
        assert!(!p.covers(full, [960, 540]), "outra área de trabalho");
        p.windows.get_mut(&id).unwrap().flags |= Plasma::ON_ALL_DESKTOPS;
        assert!(p.covers(full, [960, 540]));
        p.windows.get_mut(&id).unwrap().flags |= Plasma::MINIMIZED;
        assert!(!p.covers(full, [960, 540]));
    }
}
