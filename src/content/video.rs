//! Vídeo e GIF via libmpv, com decodificação por hardware quando disponível.
//! Um mesmo arquivo em vários monitores é decodificado uma única vez.

use crate::lang::{tr, trf};
use super::{Content, Frame};
use crate::{
    config::{Props, Settings},
    gfx::{
        egl::Egl,
        Gl, Painter, Target,
    },
    wake::Waker,
};
use anyhow::{bail, Context, Result};
use glow::HasContext;
use libloading::Library;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ffi::{c_char, c_int, c_void, CStr, CString},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{channel, Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};

#[repr(C)]
struct RenderParam {
    kind: c_int,
    data: *mut c_void,
}

const PARAM_END: c_int = 0;
const PARAM_API_TYPE: c_int = 1;
const PARAM_GL_INIT: c_int = 2;
const PARAM_GL_FBO: c_int = 3;
const PARAM_FLIP_Y: c_int = 4;
#[cfg(unix)]
const PARAM_X11: c_int = 8;
#[cfg(unix)]
const PARAM_WAYLAND: c_int = 9;
const PARAM_BLOCK: c_int = 12;
const FORMAT_FLAG: c_int = 3;
const FORMAT_INT64: c_int = 4;
const UPDATE_FRAME: u64 = 1;
const EVENT_NONE: c_int = 0;
const EVENT_END_FILE: c_int = 7;
const END_FILE_ERROR: c_int = 4;
const EVENT_VIDEO_RECONFIG: c_int = 17;
const EVENT_PROPERTY_CHANGE: c_int = 22;

#[repr(C)]
struct EventProperty {
    name: *const c_char,
    format: c_int,
    data: *const c_void,
}

/// O que não muda durante o vídeo. Cada pergunta ao mpv acorda a thread dele, então basta uma vez.
#[derive(Clone, Copy)]
struct Meta {
    size: (u32, u32),
    fps: f64,
    duration: f64,
}

#[repr(C)]
struct GlInit {
    get_proc_address: unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    ctx: *mut c_void,
}

#[repr(C)]
struct GlFbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    userdata: u64,
    data: *mut c_void,
}

#[repr(C)]
struct EndFile {
    reason: c_int,
    error: c_int,
}

#[cfg(unix)]
unsafe fn open_mpv() -> Result<Library> {
    Library::new("libmpv.so.2")
        .context(tr!("libmpv não encontrada: instale o pacote libmpv2 (Debian/Ubuntu), mpv-libs (Fedora) ou mpv (Arch)", "libmpv not found: install libmpv2 (Debian/Ubuntu), mpv-libs (Fedora) or mpv (Arch)"))
}

/// Só aceita a DLL ao lado do programa, para não carregar uma qualquer do PATH.
#[cfg(windows)]
unsafe fn open_mpv() -> Result<Library> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().context(tr!("pasta do programa desconhecida", "unknown program folder"))?;
    Library::new(dir.join("libmpv-2.dll"))
        .context(tr!("para vídeos e sons, coloque libmpv-2.dll na mesma pasta do vivaz.exe", "for videos and sounds, put libmpv-2.dll in the same folder as vivaz.exe"))
}

macro_rules! mpv_api {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        struct Api { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* _lib: Library }
        impl Api {
            fn load() -> Result<Self> {
                // SAFETY: assinaturas conforme mpv/client.h e mpv/render.h (API 2.x);
                // os ponteiros valem enquanto `_lib` estiver aberta.
                unsafe {
                    let lib = open_mpv()?;
                    Ok(Self {
                        $($name: *lib.get(concat!("mpv_", stringify!($name), "\0").as_bytes())?,)*
                        _lib: lib,
                    })
                }
            }
        }
    };
}

mpv_api! {
    create() -> *mut c_void;
    initialize(*mut c_void) -> c_int;
    terminate_destroy(*mut c_void);
    set_option_string(*mut c_void, *const c_char, *const c_char) -> c_int;
    set_property_string(*mut c_void, *const c_char, *const c_char) -> c_int;
    get_property(*mut c_void, *const c_char, c_int, *mut c_void) -> c_int;
    command(*mut c_void, *const *const c_char) -> c_int;
    observe_property(*mut c_void, u64, *const c_char, c_int) -> c_int;
    set_wakeup_callback(*mut c_void, unsafe extern "C" fn(*mut c_void), *mut c_void);
    wait_event(*mut c_void, f64) -> *const Event;
    error_string(c_int) -> *const c_char;
    render_context_create(*mut *mut c_void, *mut c_void, *const RenderParam) -> c_int;
    render_context_set_update_callback(*mut c_void, unsafe extern "C" fn(*mut c_void), *mut c_void);
    render_context_update(*mut c_void) -> u64;
    render_context_render(*mut c_void, *const RenderParam) -> c_int;
    render_context_free(*mut c_void);
}

struct Notify {
    ready: AtomicBool,
    waker: Waker,
}

unsafe extern "C" fn on_update(ctx: *mut c_void) {
    // SAFETY: `ctx` aponta para o Notify do Player, que vive mais que o contexto de renderização.
    let n = &*(ctx as *const Notify);
    n.ready.store(true, Ordering::Release);
    n.waker.wake();
}

unsafe extern "C" fn proc_address(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
    // SAFETY: `ctx` é o Egl mantido vivo pelo Player.
    let egl = &*(ctx as *const Egl);
    CStr::from_ptr(name).to_str().map_or(std::ptr::null_mut(), |n| egl.proc_address(n))
}

/// Uma instância do mpv com seu renderizador.
struct Core {
    api: Api,
    mpv: *mut c_void,
    render: *mut c_void,
    notify: Box<Notify>,
    gl: Gl,
    _egl: Rc<Egl>,
    /// Há um quadro pronto que ainda não foi desenhado
    primed: bool,
    file: CString,
    /// Quantas vezes o arquivo aparece na sequência aberta
    laps: usize,
    /// O arquivo está aberto; sem ele, o decodificador não ocupa memória de vídeo
    loaded: bool,
    /// Parado no fim do arquivo
    ended: bool,
    meta: Option<Meta>,
    error: Option<String>,
    /// Volume e mudo já aplicados
    sound: Option<(u8, bool)>,
}

pub type SharedPlayer = Rc<RefCell<Player>>;

impl Core {
    fn new(egl: &Rc<Egl>, gl: &Gl, waker: &Waker, file: &Path, s: &Settings, standby: bool) -> Result<Self> {
        let api = Api::load()?;
        // SAFETY: segue a ordem exigida pela libmpv; Drop libera tudo na ordem inversa.
        unsafe {
            let mpv = (api.create)();
            if mpv.is_null() {
                bail!(tr!("mpv_create falhou", "mpv_create failed"));
            }
            let mut p = Self {
                api,
                mpv,
                render: std::ptr::null_mut(),
                notify: Box::new(Notify { ready: AtomicBool::new(false), waker: waker.clone() }),
                gl: gl.clone(),
                _egl: egl.clone(),
                primed: false,
                file: path_arg(file)?,
                laps: LAPS,
                loaded: false,
                ended: false,
                meta: None,
                error: None,
                sound: None,
            };
            for (k, v) in [
                ("config", "no"),
                ("terminal", "no"),
                ("load-scripts", "no"),
                ("ytdl", "no"),
                ("osc", "no"),
                ("input-default-bindings", "no"),
                ("vo", "libmpv"),
                // Ao terminar, segura o último quadro até o outro decodificador assumir
                ("keep-open", "yes"),
                ("keep-open-pause", "no"),
                ("pause", if standby { "yes" } else { "no" }),
                // O arquivo é local: reserva grande só gastaria memória em dobro
                ("demuxer-max-bytes", "24MiB"),
                ("demuxer-max-back-bytes", "0"),
                ("image-display-duration", "inf"),
                ("audio-client-name", "Vivaz"),
                ("stop-screensaver", "no"),
                ("sid", "no"),
                ("idle", "yes"),
                ("hwdec", &s.hwdec),
                ("hwdec-extra-frames", "2"),
                // O quadro é desenhado no tamanho original: filtros caros não mudariam nada visível
                ("scale", "bilinear"),
                ("dscale", "bilinear"),
                ("cscale", "bilinear"),
                ("correct-downscaling", "no"),
                ("linear-downscaling", "no"),
                ("sigmoid-upscaling", "no"),
                ("dither-depth", "no"),
            ] {
                let (ck, cv) = (CString::new(k)?, CString::new(v)?);
                let r = (p.api.set_option_string)(p.mpv, ck.as_ptr(), cv.as_ptr());
                if r < 0 {
                    log::debug!("mpv: opção {k}={v}: {}", p.err(r));
                }
            }
            p.check((p.api.initialize)(p.mpv), "iniciando o mpv")?;

            let mut init = GlInit { get_proc_address: proc_address, ctx: Rc::as_ptr(egl) as *mut c_void };
            let mut params = vec![
                RenderParam { kind: PARAM_API_TYPE, data: c"opengl".as_ptr() as *mut c_void },
                RenderParam { kind: PARAM_GL_INIT, data: (&raw mut init).cast() },
            ];
            // O display nativo permite usar VA-API sem copiar os quadros.
            #[cfg(unix)]
            {
                use crate::gfx::egl::Native;
                match egl.native {
                Native::Wayland(d) => params.push(RenderParam { kind: PARAM_WAYLAND, data: d }),
                Native::X11(d, _) => params.push(RenderParam { kind: PARAM_X11, data: d }),
                Native::Headless => {}
                }
            }
            params.push(RenderParam { kind: PARAM_END, data: std::ptr::null_mut() });
            let r = (p.api.render_context_create)(&mut p.render, p.mpv, params.as_ptr());
            p.check(r, tr!("criando o renderizador do mpv", "creating the mpv renderer"))?;
            let ctx = (&raw const *p.notify) as *mut c_void;
            (p.api.render_context_set_update_callback)(p.render, on_update, ctx);

            (p.api.set_wakeup_callback)(p.mpv, on_update, ctx);
            (p.api.observe_property)(p.mpv, 1, c"eof-reached".as_ptr(), FORMAT_FLAG);
            p.apply(s);
            if !standby {
                p.load()?;
            }
            Ok(p)
        }
    }

    fn err(&self, code: c_int) -> String {
        // SAFETY: mpv_error_string sempre devolve uma string estática.
        unsafe { CStr::from_ptr((self.api.error_string)(code)).to_string_lossy().into_owned() }
    }

    fn check(&self, code: c_int, what: &str) -> Result<()> {
        if code < 0 {
            bail!("{what}: {}", self.err(code));
        }
        Ok(())
    }

    fn set(&self, key: &str, value: &str) {
        let (Ok(k), Ok(v)) = (CString::new(key), CString::new(value)) else { return };
        // SAFETY: strings válidas durante a chamada.
        let r = unsafe { (self.api.set_property_string)(self.mpv, k.as_ptr(), v.as_ptr()) };
        if r < 0 {
            log::warn!("mpv: {key}={value}: {}", self.err(r));
        }
    }

    fn int(&self, key: &CStr) -> Option<i64> {
        let mut v = 0i64;
        // SAFETY: MPV_FORMAT_INT64 escreve um i64.
        let r = unsafe { (self.api.get_property)(self.mpv, key.as_ptr(), FORMAT_INT64, (&raw mut v).cast()) };
        (r >= 0).then_some(v)
    }

    pub fn apply(&mut self, s: &Settings) {
        // Escolher a faixa de som de novo, mesmo igual, pode interromper a reprodução
        let new = Some((s.volume, s.muted));
        let old = std::mem::replace(&mut self.sound, new);
        if old == new {
            return;
        }
        self.set("volume", &s.volume.to_string());
        if old.is_some_and(|o| o.1 == s.muted) {
            return;
        }
        self.set("mute", if s.muted { "yes" } else { "no" });
        // Sem som, não ocupa um canal no mixer nem decodifica áudio.
        self.set("aid", if s.muted { "no" } else { "auto" });
    }

    fn run(&self, args: &[&CStr]) {
        let mut ptrs: Vec<*const c_char> = args.iter().map(|a| a.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        // SAFETY: lista terminada em nulo, com strings vivas durante a chamada.
        let r = unsafe { (self.api.command)(self.mpv, ptrs.as_ptr()) };
        if r < 0 {
            log::debug!("mpv: comando: {}", self.err(r));
        }
    }

    /// Abre o arquivo; pausado, para no primeiro quadro.
    fn load(&mut self) -> Result<()> {
        (self.primed, self.ended, self.meta) = (false, false, None);
        let list = if self.laps > 1 { repeated(&self.file)? } else { self.file.clone() };
        let ptrs = [c"loadfile".as_ptr(), list.as_ptr(), std::ptr::null()];
        // SAFETY: lista terminada em nulo, com strings vivas durante a chamada.
        self.check(unsafe { (self.api.command)(self.mpv, ptrs.as_ptr()) }, tr!("abrindo o vídeo", "opening the video"))?;
        self.loaded = true;
        Ok(())
    }

    /// Libera tudo sem parar o vídeo que está na tela: encerrar o mpv leva dezenas de milissegundos.
    fn retire(mut self) {
        struct Old(*mut c_void, unsafe extern "C" fn(*mut c_void), Library, #[allow(dead_code)] Box<Notify>);
        // SAFETY: a API do mpv pode ser usada de qualquer thread; o renderizador, preso ao OpenGL, já foi solto.
        unsafe impl Send for Old {}
        // SAFETY: mesma ordem de `drop`; a biblioteca aberta de novo mantém o código carregado até o fim.
        unsafe {
            let Ok(lib) = open_mpv() else { return };
            (self.api.render_context_free)(self.render);
            self.render = std::ptr::null_mut();
            let notify = Box::new(Notify { ready: AtomicBool::new(false), waker: self.notify.waker.clone() });
            let old = Old(self.mpv, self.api.terminate_destroy, lib, std::mem::replace(&mut self.notify, notify));
            self.mpv = std::ptr::null_mut();
            std::thread::spawn(move || {
                let old = old;
                (old.1)(old.0);
                drop(old.2);
            });
        }
    }

    /// Volta ao começo e espera lá, pronto para assumir.
    fn rewind(&mut self) {
        (self.primed, self.ended) = (false, false);
        self.set("pause", "yes");
        self.run(&[c"seek", c"0", c"absolute+exact"]);
    }

    fn position(&self) -> f64 {
        self.double(c"time-pos")
    }

    fn double(&self, key: &CStr) -> f64 {
        let mut v = 0f64;
        // SAFETY: MPV_FORMAT_DOUBLE escreve um f64.
        unsafe { (self.api.get_property)(self.mpv, key.as_ptr(), 5, (&raw mut v).cast()) };
        v
    }

    /// Duração do quadro atual, se ele for o último do vídeo.
    fn last_frame(&self) -> Option<Duration> {
        let Meta { fps, duration: total, .. } = self.meta?;
        let known = (1.0..=1000.0).contains(&fps) && total > 0.0;
        (known && self.position() + 1.5 / fps >= total).then(|| Duration::from_secs_f64(1.0 / fps))
    }

    /// Processa eventos e anota se há quadro novo.
    fn poll(&mut self) {
        // SAFETY: o evento vale até a próxima chamada de wait_event.
        unsafe {
            loop {
                let e = &*(self.api.wait_event)(self.mpv, 0.0);
                if e.id == EVENT_NONE {
                    break;
                }
                if e.id == EVENT_VIDEO_RECONFIG {
                    self.meta = None;
                }
                if e.id == EVENT_PROPERTY_CHANGE && !e.data.is_null() {
                    // Só `eof-reached` é observado
                    let p = &*(e.data as *const EventProperty);
                    if p.format == FORMAT_FLAG && !p.data.is_null() {
                        self.ended = *(p.data as *const c_int) != 0;
                    }
                }
                if e.id == EVENT_END_FILE && !e.data.is_null() {
                    let end = &*(e.data as *const EndFile);
                    if end.reason == END_FILE_ERROR && self.laps > 1 {
                        log::debug!("mpv: sequência recusada; abrindo o arquivo direto");
                        self.laps = 1;
                        if let Err(e) = self.load() {
                            self.error = Some(format!("{e:#}"));
                        }
                    } else if end.reason == END_FILE_ERROR {
                        let msg = trf!("falha ao reproduzir o vídeo: {}", "could not play the video: {}", self.err(end.error));
                        log::error!("{msg}");
                        self.error = Some(msg);
                    }
                }
            }
            if self.notify.ready.swap(false, Ordering::Acquire) {
                self.primed |= (self.api.render_context_update)(self.render) & UPDATE_FRAME != 0;
            }
        }
    }

    /// Desenha o quadro atual na textura. Devolve se havia o que desenhar.
    fn draw(&mut self, target: &mut Option<Target>) -> Result<bool> {
        self.primed = false;
        if self.meta.is_none() {
            if let (Some(w), Some(h)) = (self.int(c"dwidth"), self.int(c"dheight")) {
                let max = unsafe { self.gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) } as i64;
                let size = (w.clamp(1, max) as u32, h.clamp(1, max) as u32);
                self.meta = Some(Meta { size, fps: self.double(c"container-fps"), duration: self.double(c"duration") });
            }
        }
        let Some(Meta { size, .. }) = self.meta else {
            self.render_to(None)?; // consome o quadro para o mpv não ficar esperando
            return Ok(false);
        };
        if target.as_ref().map(|t| (t.tex.width, t.tex.height)) != Some(size) {
            *target = Some(Target::new(&self.gl, size.0, size.1)?);
        }
        let t = target.as_ref().unwrap();
        self.render_to(Some((t.fbo.0.get() as c_int, size)))?;
        Ok(true)
    }

    fn render_to(&self, target: Option<(c_int, (u32, u32))>) -> Result<()> {
        let mut tmp = None;
        let (fbo, (w, h)) = match target {
            Some(t) => t,
            None => (tmp.insert(Target::new(&self.gl, 16, 16)?).fbo.0.get() as c_int, (16, 16)),
        };
        let mut fbo = GlFbo { fbo, w: w as c_int, h: h as c_int, internal_format: 0 };
        let (mut flip, mut block): (c_int, c_int) = (0, 0);
        let params = [
            RenderParam { kind: PARAM_GL_FBO, data: (&raw mut fbo).cast() },
            RenderParam { kind: PARAM_FLIP_Y, data: (&raw mut flip).cast() },
            RenderParam { kind: PARAM_BLOCK, data: (&raw mut block).cast() },
            RenderParam { kind: PARAM_END, data: std::ptr::null_mut() },
        ];
        // SAFETY: os parâmetros vivem durante a chamada e o contexto GL é o atual.
        let r = unsafe { (self.api.render_context_render)(self.render, params.as_ptr()) };
        self.check(r, tr!("desenhando o vídeo", "drawing the video"))
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        // SAFETY: o contexto de renderização precisa ser liberado antes do mpv.
        unsafe {
            if !self.render.is_null() {
                (self.api.render_context_free)(self.render);
            }
            if !self.mpv.is_null() {
                (self.api.terminate_destroy)(self.mpv);
            }
        }
    }
}

/// Antecedência, em segundos, com que o decodificador reserva abre o arquivo.
const AHEAD: f64 = 5.0;

/// Vídeo em repetição contínua.
///
/// Reposicionar um decodificador leva cerca de um quarto de segundo, que apareceria como uma travada a
/// cada volta. Por isso o mpv recebe uma sequência com muitas voltas; perto do fim dela, outro
/// decodificador abre a mesma sequência e assume.
pub struct Player {
    active: Core,
    /// Só existe perto do fim da sequência
    standby: Option<Core>,
    /// Não foi possível abrir o reserva
    alone: bool,
    make: Box<dyn Fn() -> Result<Core>>,
    target: Option<Target>,
    /// Aumenta a cada quadro novo
    serial: u64,
    paused: bool,
    settings: Settings,
    /// Quando o último quadro termina de ser exibido
    ends: Option<Instant>,
}

impl Player {
    fn new(egl: &Rc<Egl>, gl: &Gl, waker: &Waker, file: &Path, s: &Settings) -> Result<Self> {
        let active = Core::new(egl, gl, waker, file, s, false)?;
        let (egl, gl, waker, file, first) = (egl.clone(), gl.clone(), waker.clone(), file.to_path_buf(), s.clone());
        let make = Box::new(move || Core::new(&egl, &gl, &waker, &file, &first, true));
        Ok(Self { active, standby: None, alone: false, make, target: None, serial: 0, paused: false, settings: s.clone(), ends: None })
    }

    pub fn apply(&mut self, s: &Settings) {
        self.settings = s.clone();
        self.active.apply(s);
        if let Some(c) = &mut self.standby {
            c.apply(s);
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused != paused {
            self.active.set("pause", if paused { "yes" } else { "no" });
            self.paused = paused;
        }
    }

    pub fn error(&self) -> Option<&str> {
        self.active.error.as_deref()
    }

    pub fn has_frame(&self) -> bool {
        self.serial > 0
    }

    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// Posição atual dentro do arquivo, em segundos.
    pub fn position(&self) -> f64 {
        let lap = self.active.meta.map_or(0.0, |m| m.duration / self.active.laps as f64);
        let at = self.active.position();
        if lap > 0.0 { at % lap } else { at }
    }

    /// Quando `update` precisa ser chamado de novo, mesmo sem aviso do mpv.
    pub fn deadline(&self) -> Option<Instant> {
        self.ends.filter(|_| !self.paused)
    }

    /// Desenha o quadro novo, se houver, e troca de decodificador ao chegar ao fim.
    pub fn update(&mut self) -> Result<()> {
        let before = self.serial;
        self.active.poll();
        if self.active.primed && self.active.draw(&mut self.target)? {
            self.serial += 1;
            self.ends = self.active.last_frame().map(|d| Instant::now() + d);
            let left = self.active.meta.map_or(0.0, |m| m.duration) - self.active.position();
            if self.standby.is_none() && left < AHEAD * 2.0 && !self.alone {
                match (self.make)() {
                    Ok(mut c) => {
                        c.apply(&self.settings);
                        self.standby = Some(c);
                    }
                    Err(e) => {
                        log::warn!("repetição contínua indisponível: {e:#}");
                        self.alone = true;
                    }
                }
            }
        }
        let duration = self.active.meta.map_or(0.0, |m| m.duration);
        let long = duration > AHEAD * 3.0;
        if let Some(c) = &mut self.standby {
            if !c.loaded && (!long || (self.serial != before && duration - self.active.position() < AHEAD)) {
                c.load()?;
            }
            c.poll();
        }
        // O aviso de fim do mpv chega um quadro atrasado; o previsto evita repetir o último quadro
        let over = self.ends.is_some_and(|t| Instant::now() >= t) || self.active.ended;
        if self.paused || !over {
            return Ok(());
        }
        match &mut self.standby {
            Some(next) if next.loaded && next.primed => {
                self.ends = None;
                next.set("pause", "no");
                std::mem::swap(&mut self.active, next);
                if self.active.draw(&mut self.target)? {
                    self.serial += 1;
                }
                if !long {
                    next.rewind();
                } else if let Some(old) = self.standby.take() {
                    old.retire();
                }
            }
            Some(_) => {} // vídeo muito curto: espera o outro ficar pronto
            None => {
                self.active.rewind();
                self.active.set("pause", "no");
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct VideoPool(HashMap<PathBuf, Weak<RefCell<Player>>>);

impl VideoPool {
    pub fn get(&mut self, egl: &Rc<Egl>, gl: &Gl, waker: &Waker, file: &Path, s: &Settings) -> Result<SharedPlayer> {
        if let Some(p) = self.0.get(file).and_then(Weak::upgrade) {
            if p.borrow().error().is_none() {
                return Ok(p);
            }
        }
        let p = Rc::new(RefCell::new(Player::new(egl, gl, waker, file, s)?));
        self.0.insert(file.into(), Rc::downgrade(&p));
        Ok(p)
    }

    pub fn deadline(&mut self) -> Option<Instant> {
        self.active().iter().filter_map(|p| p.borrow().deadline()).min()
    }

    pub fn active(&mut self) -> Vec<SharedPlayer> {
        self.0.retain(|_, w| w.strong_count() > 0);
        self.0.values().filter_map(Weak::upgrade).collect()
    }
}

/// Um monitor exibindo um player, possivelmente compartilhado.
pub struct Video {
    player: SharedPlayer,
    shown: u64,
}

impl Video {
    pub fn new(player: SharedPlayer) -> Self {
        Self { player, shown: 0 }
    }
}

impl Content for Video {
    fn top_first(&self) -> bool {
        true
    }

    fn pending(&self) -> bool {
        self.player.borrow().serial != self.shown
    }

    fn draw(&mut self, painter: &Painter, f: &Frame) -> Result<()> {
        let p = self.player.borrow();
        painter.begin(f.fbo, f.size[0], f.size[1]);
        painter.clear();
        if let Some(t) = &p.target {
            painter.blit(&t.tex, f.screen(), f.settings.fit, f.top_first);
        }
        self.shown = p.serial;
        Ok(())
    }

    fn set_props(&mut self, _: &Props) -> Result<()> {
        Ok(())
    }

    fn player(&self) -> Option<&SharedPlayer> {
        Some(&self.player)
    }
}

/// Voltas que o mpv emenda sozinho antes de outro decodificador assumir. O mpv percorre a lista a todo
/// momento: com mil voltas, só isso gastava mais CPU que decodificar o vídeo.
const LAPS: usize = 40;

/// O mesmo arquivo em sequência, no formato EDL do mpv: ele passa de uma volta à outra sem parar.
fn repeated(path: &CStr) -> Result<CString> {
    let path = path.to_bytes();
    let mut lap = format!("%{}%", path.len()).into_bytes();
    lap.extend(path);
    let mut all = b"edl://".to_vec();
    all.extend(vec![lap; LAPS].join(&b';'));
    Ok(CString::new(all)?)
}

fn path_arg(p: &Path) -> Result<CString> {
    #[cfg(unix)]
    let bytes = std::os::unix::ffi::OsStrExt::as_bytes(p.as_os_str()).to_vec();
    // No Windows o mpv espera UTF-8
    #[cfg(windows)]
    let bytes = p.to_string_lossy().into_owned().into_bytes();
    Ok(CString::new(bytes)?)
}

/// O mpv precisa de um arquivo: a mídia sai do pacote para o cache.
fn extract(key: &str, name: &str, data: &[u8]) -> Result<PathBuf> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let dir = crate::paths::cache().join("midia");
    std::fs::create_dir_all(&dir)?;
    let mut h = DefaultHasher::new();
    (key, name, data.len()).hash(&mut h);
    let ext: String = Path::new(name)
        .extension()
        .map(|e| e.to_string_lossy().chars().filter(char::is_ascii_alphanumeric).take(5).collect())
        .unwrap_or_default();
    let p = dir.join(format!("{:016x}.{ext}", h.finish()));
    if std::fs::metadata(&p).map(|m| m.len()).ok() != Some(data.len() as u64) {
        // Troca atômica: outro processo pode estar extraindo o mesmo arquivo
        let tmp = dir.join(format!(".{}-{:016x}", std::process::id(), h.finish()));
        std::fs::write(&tmp, data)?;
        std::fs::rename(&tmp, &p)?;
    }
    Ok(p)
}

/// Vídeo usado como textura dentro de uma cena, sempre sem som.
pub struct Clip {
    player: Player,
    pub target: Target,
}

impl Clip {
    pub fn new(egl: &Rc<Egl>, gl: &Gl, waker: &Waker, key: &str, name: &str, data: &[u8], size: [u32; 2]) -> Result<Self> {
        let file = extract(key, name, data)?;
        Self::start(egl, gl, waker, &file, size)
    }

    /// Arquivo do usuário, cujo tamanho só se sabe ao abrir.
    pub fn open(egl: &Rc<Egl>, gl: &Gl, waker: &Waker, file: &Path) -> Result<Self> {
        Self::start(egl, gl, waker, file, [1920, 1080])
    }

    fn start(egl: &Rc<Egl>, gl: &Gl, waker: &Waker, file: &Path, size: [u32; 2]) -> Result<Self> {
        let settings = Settings { muted: true, ..Default::default() };
        let player = Player::new(egl, gl, waker, file, &settings)?;
        Ok(Self { player, target: Target::new(gl, size[0], size[1])? })
    }

    /// Traz o quadro mais recente para a textura da cena.
    pub fn update(&mut self) -> Result<()> {
        let before = self.player.serial;
        self.player.update()?;
        if self.player.serial == before {
            return Ok(());
        }
        let (Some(from), gl) = (&self.player.target, &self.player.active.gl) else { return Ok(()) };
        let (a, b) = (&from.tex, &self.target.tex);
        unsafe {
            gl.disable(glow::BLEND);
            gl.disable(glow::SCISSOR_TEST);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(from.fbo));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.target.fbo));
            let r = |t: &crate::gfx::Texture| (t.width as i32, t.height as i32);
            let ((aw, ah), (bw, bh)) = (r(a), r(b));
            gl.blit_framebuffer(0, 0, aw, ah, 0, 0, bw, bh, glow::COLOR_BUFFER_BIT, glow::LINEAR);
        }
        Ok(())
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.player.set_paused(paused);
    }
}

/// Instância do mpv que só toca som.
struct Voice {
    api: Api,
    mpv: *mut c_void,
    paths: Vec<PathBuf>,
}

// SAFETY: a API do mpv pode ser usada de qualquer thread, e a instância tem um dono só.
unsafe impl Send for Voice {}

/// Som ambiente de uma cena, sem imagem. Abre e fecha noutra thread: o mpv leva dezenas de milissegundos
/// nisso, e a imagem pararia ao ligar ou desligar o som.
pub struct Sound {
    voice: RefCell<Option<Voice>>,
    opening: RefCell<Option<Receiver<Result<Voice>>>>,
    /// Volume e pausa desejados
    state: Cell<(i32, bool)>,
    /// Som pedido antes de o mpv abrir
    queued: Cell<Option<usize>>,
}

thread_local! {
    static SOUNDS: RefCell<HashMap<String, Weak<Sound>>> = RefCell::default();
}

impl Voice {
    fn new(key: &str, files: &[(String, Vec<u8>)], looped: bool, start: bool) -> Result<Self> {
        let paths = files.iter().map(|(name, data)| extract(key, name, data)).collect::<Result<Vec<_>>>()?;
        let api = Api::load()?;
        // SAFETY: mesma ordem de chamadas do Player; Drop encerra a instância.
        unsafe {
            let mpv = (api.create)();
            if mpv.is_null() {
                bail!(tr!("mpv_create falhou", "mpv_create failed"));
            }
            let s = Self { api, mpv, paths };
            for (k, v) in [
                (c"config", c"no"),
                (c"terminal", c"no"),
                (c"load-scripts", c"no"),
                (c"ytdl", c"no"),
                (c"vid", c"no"),
                (c"vo", c"null"),
                (c"idle", c"yes"),
                (c"volume", c"0"),
                // Começa parado, até a cena dizer o volume e se está à vista
                (c"pause", c"yes"),
                (c"audio-client-name", c"Vivaz"),
                (c"loop-playlist", if looped { c"inf" } else { c"no" }),
            ] {
                (s.api.set_option_string)(s.mpv, k.as_ptr(), v.as_ptr());
            }
            if (s.api.initialize)(s.mpv) < 0 {
                bail!(tr!("o mpv não iniciou", "mpv did not start"));
            }
            for p in s.paths.iter().filter(|_| start) {
                s.load(p, c"append-play");
            }
            Ok(s)
        }
    }

    fn load(&self, path: &Path, how: &CStr) {
        let Ok(p) = path_arg(path) else { return };
        let args = [c"loadfile".as_ptr(), p.as_ptr(), how.as_ptr(), std::ptr::null()];
        // SAFETY: lista terminada em nulo, viva durante a chamada.
        unsafe { (self.api.command)(self.mpv, args.as_ptr()) };
    }

    fn play(&self, i: usize) {
        if let Some(p) = self.paths.get(i) {
            self.load(p, c"replace");
        }
    }

    fn set(&self, key: &CStr, value: &CStr) {
        // SAFETY: strings válidas durante a chamada.
        unsafe { (self.api.set_property_string)(self.mpv, key.as_ptr(), value.as_ptr()) };
    }

    fn volume(&self, v: i32) {
        self.set(c"volume", &CString::new(v.to_string()).unwrap());
    }

    fn pause(&self, on: bool) {
        self.set(c"pause", if on { c"yes" } else { c"no" });
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        // SAFETY: a instância foi criada em `new` e não é mais usada.
        unsafe { (self.api.terminate_destroy)(self.mpv) }
    }
}

impl Sound {
    /// A mesma cena em vários monitores toca uma vez só.
    pub fn shared(key: &str, files: Vec<(String, Vec<u8>)>, looped: bool, start: bool) -> Rc<Self> {
        if let Some(s) = SOUNDS.with_borrow(|m| m.get(key).and_then(Weak::upgrade)) {
            return s;
        }
        let (tx, rx) = channel();
        let name = key.to_owned();
        std::thread::spawn(move || {
            // Se a cena já saiu, o som é encerrado aqui mesmo
            let _ = tx.send(Voice::new(&name, &files, looped, start));
        });
        let s = Rc::new(Self {
            voice: RefCell::default(),
            opening: RefCell::new(Some(rx)),
            state: Default::default(),
            queued: Cell::default(),
        });
        SOUNDS.with_borrow_mut(|m| m.insert(key.into(), Rc::downgrade(&s)));
        s
    }

    /// Assume o mpv assim que ele abre, com o que foi pedido enquanto isso.
    fn ready(&self) {
        let mut opening = self.opening.borrow_mut();
        let voice = match opening.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => return,
            Some(Ok(Ok(v))) => Some(v),
            Some(Ok(Err(e))) => {
                log::warn!("som: {e:#}");
                None
            }
            Some(Err(TryRecvError::Disconnected)) => None,
        };
        *opening = None;
        if let Some(v) = &voice {
            let (volume, paused) = self.state.get();
            v.volume(volume);
            v.pause(paused);
            if let Some(i) = self.queued.take() {
                v.play(i);
            }
        }
        *self.voice.borrow_mut() = voice;
    }

    /// Toca um dos sons desde o começo.
    pub fn play(&self, i: usize) {
        self.ready();
        match &*self.voice.borrow() {
            Some(v) => v.play(i),
            None => self.queued.set(Some(i)),
        }
    }

    pub fn busy(&self) -> bool {
        self.ready();
        let voice = self.voice.borrow();
        let Some(v) = &*voice else { return true };
        let mut idle: c_int = 0;
        // SAFETY: MPV_FORMAT_FLAG escreve um int.
        let r = unsafe { (v.api.get_property)(v.mpv, c"idle-active".as_ptr(), FORMAT_FLAG, (&raw mut idle).cast()) };
        r >= 0 && idle == 0
    }

    /// Volume de 0 a 1; negativo mantém o atual.
    pub fn set(&self, volume: f32, paused: bool) {
        self.ready();
        let old = self.state.get();
        let new = (if volume < 0.0 { old.0 } else { (volume * 100.0) as i32 }, paused);
        self.state.set(new);
        if let Some(v) = &*self.voice.borrow() {
            if new.0 != old.0 {
                v.volume(new.0);
            }
            if new.1 != old.1 {
                v.pause(new.1);
            }
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        if let Some(v) = self.voice.take() {
            std::thread::spawn(move || drop(v));
        }
    }
}
