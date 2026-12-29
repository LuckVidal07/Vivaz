//! Laço principal do daemon: decide o que cada monitor mostra e quando desenhar.

use crate::lang::{tr, trf};
use crate::{
    audio::{Audio, Capture},
    backend::{Backend, Output},
    config::{Config, Layer, Props},
    content::{video::VideoPool, web::Place, Content, Frame, Loader},
    gfx::Painter,
    ipc::{Job, OutputStatus, Request, Response, Status},
    manifest::Wallpaper,
    mem,
    power,
    wake::Waker,
};
use anyhow::{anyhow, bail, Result};
use glow::HasContext;
use std::{
    path::PathBuf,
    rc::Rc,
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

/// Espera máxima sem eventos, para reavaliar bateria, playlist e tela cheia.
const IDLE: Duration = Duration::from_secs(1);

/// Quanto esperar depois de uma troca para devolver a memória que o carregamento usou.
const SETTLE: Duration = Duration::from_secs(3);

struct Screen {
    info: Output,
    content: Option<Box<dyn Content>>,
    /// Último wallpaper que se tentou carregar
    wanted: Option<PathBuf>,
    error: Option<String>,
    dirty: bool,
    paused: bool,
    /// Nada do papel de parede aparece: janela maximizada, tela bloqueada ou monitor desligado
    hidden: bool,
    next: Instant,
    last: Option<Instant>,
    time: f64,
    /// Instante em que o tempo dos shaders foi zerado
    epoch: f64,
    index: u32,
    frames: u32,
    since: Instant,
    fps: f32,
}

impl Screen {
    fn new(info: Output) -> Self {
        let now = Instant::now();
        Self {
            info,
            content: None,
            wanted: None,
            error: None,
            dirty: false,
            paused: false,
            hidden: false,
            next: now,
            last: None,
            time: 0.0,
            epoch: 0.0,
            index: 0,
            frames: 0,
            since: now,
            fps: 0.0,
        }
    }

    fn wants_frame(&self) -> bool {
        self.dirty || (!self.paused && self.content.as_ref().is_some_and(|c| c.pending()))
    }
}

pub struct Engine {
    /// Camada em que as páginas web foram abertas
    layer: Layer,
    // `screens` e `loader` usam o OpenGL e precisam ser soltos antes do backend.
    screens: Vec<Screen>,
    loader: Loader,
    backend: Box<dyn Backend>,
    cfg: Config,
    waker: Waker,
    renderer: String,
    capture: Option<Capture>,
    paused: bool,
    battery: bool,
    battery_checked: Instant,
    rotated: Instant,
    /// Quando devolver ao sistema a memória livre
    trim: Option<Instant>,
    quit: bool,
}

impl Engine {
    pub fn new(backend: Box<dyn Backend>, cfg: Config, waker: Waker) -> Result<Self> {
        let egl = backend.egl().clone();
        let gl = Rc::new(egl.gl());
        let renderer = unsafe { gl.get_parameter_string(glow::RENDERER) };
        log::info!("{} · {renderer}", backend.name());
        Ok(Self {
            screens: vec![],
            loader: Loader { painter: Painter::new(gl)?, egl, waker: waker.clone(), videos: VideoPool::default(), place: None },
            layer: backend.layer(),
            backend,
            cfg,
            waker,
            renderer,
            capture: None,
            paused: false,
            battery: power::on_battery(),
            battery_checked: Instant::now(),
            rotated: Instant::now(),
            trim: None,
            quit: false,
        })
    }

    pub fn run(&mut self, jobs: &Receiver<Job>) -> Result<()> {
        self.sync_screens();
        while !self.quit {
            let timeout = self.timeout();
            self.backend.wait(&self.waker, timeout)?;
            self.follow_layer()?;
            self.sync_screens();
            while let Ok((req, reply)) = jobs.try_recv() {
                let (t, what) = (Instant::now(), format!("{req:?}"));
                let result = self.handle(req);
                slow(t, &what);
                let error = result.err().map(|e| format!("{e:#}"));
                let _ = reply.send(Response { error, status: Some(self.status()) });
            }
            self.housekeeping();
            self.render();
        }
        Ok(())
    }

    /// A página web tem janela própria, que nasce na camada certa e não muda depois.
    fn follow_layer(&mut self) -> Result<()> {
        let layer = self.backend.layer();
        if self.layer == layer {
            return Ok(());
        }
        self.layer = layer;
        for i in 0..self.screens.len() {
            if self.screens[i].content.as_ref().is_some_and(|c| c.own_window().is_some()) {
                if let Err(e) = self.assign(i, true) {
                    log::error!("{}: {e:#}", self.screens[i].info.name);
                }
            }
        }
        Ok(())
    }

    fn period(&self) -> Duration {
        Duration::from_secs_f64(1.0 / self.cfg.settings.fps.max(1) as f64)
    }

    fn timeout(&mut self) -> Duration {
        let now = Instant::now();
        let video = self.loader.videos.deadline().map(|t| t.saturating_duration_since(now));
        self.screens
            .iter()
            .filter(|s| s.info.can_draw && s.wants_frame())
            .map(|s| s.next.saturating_duration_since(now))
            .chain(self.screens.iter().filter(|s| !s.paused).filter_map(|s| s.content.as_ref()?.own_window()))
            .chain(video)
            .min()
            .unwrap_or(IDLE)
            .min(IDLE)
    }

    fn sync_screens(&mut self) {
        let outputs = self.backend.outputs();
        self.screens.retain(|s| outputs.iter().any(|o| o.id == s.info.id));
        for o in outputs {
            match self.screens.iter_mut().find(|s| s.info.id == o.id) {
                Some(s) => {
                    s.dirty |= s.info.size != o.size;
                    s.info = o;
                }
                None => {
                    log::info!("monitor {} ({}x{})", o.name, o.size[0], o.size[1]);
                    self.screens.push(Screen::new(o));
                    let i = self.screens.len() - 1;
                    if let Err(e) = self.assign(i, false) {
                        log::error!("{}: {e:#}", self.screens[i].info.name);
                    }
                }
            }
        }
    }

    /// Carrega o wallpaper configurado para um monitor. Se falhar, `change` traz o anterior de volta.
    fn assign(&mut self, i: usize, force: bool) -> Result<()> {
        let s = &mut self.screens[i];
        let want = self.cfg.outputs.get(&s.info.name).or(self.cfg.wallpaper.as_ref()).cloned();
        if s.wanted == want && !force {
            return Ok(());
        }
        s.wanted = want.clone();
        s.error = None;
        self.trim = Some(Instant::now() + SETTLE);
        let Some(path) = want else {
            s.dirty = s.content.take().is_some(); // limpa a tela
            return Ok(());
        };
        self.loader.place = Some(Place {
            order: s.info.order,
            rect: s.info.rect,
            x11: self.backend.name() == "X11",
            bottom: self.layer == Layer::Bottom,
            click_through: self.cfg.settings.click_through,
            fps: self.cfg.settings.fps,
        });
        let gl = self.loader.painter.gl.clone();
        let loaded = Wallpaper::load(&path).and_then(|w| {
            let props = w.effective_props(&self.cfg.props_for(&w.path));
            // O driver não devolve a memória do pico: o antigo sai antes de o novo entrar. A tela segue
            // com o último quadro, e se o novo falhar `change` recarrega o anterior.
            if s.content.take().is_some() {
                unsafe { gl.finish() };
            }
            self.loader.load(&w, &props, &self.cfg.settings)
        });
        match loaded {
            Ok(c) => {
                s.content = Some(c);
                s.paused = false; // a próxima verificação avisa o conteúdo novo
                s.dirty = true;
                s.time = 0.0;
                s.epoch = 0.0;
                s.index = 0;
                s.next = Instant::now();
                Ok(())
            }
            Err(e) => {
                s.error = Some(format!("{e:#}"));
                Err(e)
            }
        }
    }

    fn assign_all(&mut self, force: bool) -> Result<()> {
        let mut result = Ok(());
        for i in 0..self.screens.len() {
            if let Err(e) = self.assign(i, force) {
                result = Err(e);
            }
        }
        result
    }

    /// Aplica uma mudança de configuração, desfazendo-a se o wallpaper não carregar.
    fn change(&mut self, edit: impl FnOnce(&mut Config)) -> Result<()> {
        let old = self.cfg.clone();
        edit(&mut self.cfg);
        if let Err(e) = self.assign_all(false) {
            self.cfg = old;
            // Os monitores que falharam seguem com o conteúdo anterior.
            for s in &mut self.screens {
                if s.error.take().is_some() && s.content.is_some() {
                    s.wanted = self.cfg.outputs.get(&s.info.name).or(self.cfg.wallpaper.as_ref()).cloned();
                }
            }
            let _ = self.assign_all(false);
            return Err(e);
        }
        self.cfg.save()
    }

    fn handle(&mut self, req: Request) -> Result<()> {
        match req {
            Request::Status => Ok(()),
            Request::Set { path, output } => {
                let path = Wallpaper::load(&path)?.path;
                if let Some(o) = &output {
                    if !self.screens.iter().any(|s| s.info.name == *o) {
                        bail!(trf!("monitor \"{o}\" não encontrado (veja `vivaz status`)", "monitor \"{o}\" not found (see `vivaz status`)"));
                    }
                }
                self.rotated = Instant::now();
                self.backend.reveal();
                // Reaplicar o mesmo wallpaper recarrega os arquivos, que podem ter sido editados
                for s in self.screens.iter_mut().filter(|s| s.wanted.as_ref() == Some(&path)) {
                    s.wanted = None;
                }
                self.change(|c| match output {
                    Some(o) => {
                        c.outputs.insert(o, path);
                    }
                    None => {
                        c.outputs.clear();
                        c.wallpaper = Some(path);
                    }
                })
            }
            Request::Clear { output } => self.change(|c| match output {
                Some(o) => {
                    c.outputs.remove(&o);
                }
                None => {
                    c.outputs.clear();
                    c.wallpaper = None;
                    c.playlist.enabled = false;
                }
            }),
            Request::Property { path, key, value } => self.set_property(path, key, value),
            Request::Settings { mut settings } => {
                settings.sanitize();
                let old = &self.cfg.settings;
                // A página web só lê a opção do mouse ao abrir
                let web = self.screens.iter().any(|s| s.content.as_ref().is_some_and(|c| c.own_window().is_some()));
                let reload = settings.hwdec != old.hwdec || (web && settings.click_through != old.click_through);
                self.cfg.settings = settings;
                crate::lang::set(self.cfg.settings.language);
                crate::tray::show(self.cfg.settings.tray);
                self.backend.configure(&self.cfg.settings)?;
                self.sync_screens();
                for p in self.loader.videos.active() {
                    p.borrow_mut().apply(&self.cfg.settings);
                }
                for s in &mut self.screens {
                    s.dirty = s.content.is_some();
                    if let Some(c) = &mut s.content {
                        c.set_fps(self.cfg.settings.fps);
                    }
                }
                if reload {
                    self.reload()?;
                }
                self.cfg.save()
            }
            Request::Playlist { playlist } => {
                self.cfg.playlist = playlist;
                self.rotated = Instant::now();
                self.cfg.save()
            }
            Request::Pause { paused } => {
                self.paused = paused.unwrap_or(!self.paused);
                Ok(())
            }
            Request::Next => self.next_wallpaper(),
            Request::Reload => {
                let new = Config::load()?;
                self.backend.configure(&new.settings)?;
                self.cfg = new;
                self.sync_screens();
                self.reload()
            }
            Request::Quit => {
                self.quit = true;
                Ok(())
            }
        }
    }

    fn reload(&mut self) -> Result<()> {
        // Solta os players para que os vídeos sejam reabertos com as novas opções.
        for s in &mut self.screens {
            s.content = None;
        }
        self.assign_all(true)
    }

    fn set_property(&mut self, path: PathBuf, key: String, value: Option<crate::manifest::PropValue>) -> Result<()> {
        let w = Wallpaper::load(&path)?;
        let def = w
            .manifest
            .properties
            .get(&key)
            .ok_or_else(|| anyhow!(trf!("\"{}\" não tem a propriedade \"{key}\"", "\"{}\" has no property \"{key}\"", w.manifest.title)))?;
        let id = w.path.to_string_lossy().into_owned();
        let mut user: Props = self.cfg.props_for(&w.path);
        match value {
            Some(v) => {
                let v = def.check(&v).map_err(|e| e.context(trf!("propriedade \"{key}\"", "property \"{key}\"")))?;
                user.insert(key, v);
            }
            None => {
                user.remove(&key);
            }
        }
        let props = w.effective_props(&user);
        for s in self.screens.iter_mut().filter(|s| s.wanted.as_ref() == Some(&w.path)) {
            if let Some(c) = &mut s.content {
                c.set_props(&props)?;
                s.dirty = true;
            }
        }
        self.cfg.properties.insert(id, user);
        self.cfg.save()
    }

    fn next_wallpaper(&mut self) -> Result<()> {
        self.rotated = Instant::now();
        let items = self.cfg.playlist.items.clone();
        if items.is_empty() {
            bail!(tr!("a playlist está vazia", "the playlist is empty"));
        }
        let current = items.iter().position(|p| Some(p) == self.cfg.wallpaper.as_ref());
        let mut last = Ok(());
        // Pula itens que não carregam (arquivo apagado, por exemplo).
        for n in 1..=items.len() {
            let i = match current {
                Some(c) if self.cfg.playlist.shuffle && items.len() > 1 => {
                    (c + fastrand::usize(1..items.len())) % items.len()
                }
                Some(c) => (c + n) % items.len(),
                None if self.cfg.playlist.shuffle => fastrand::usize(..items.len()),
                None => n - 1,
            };
            let path = items[i].clone();
            last = self.change(|c| {
                c.outputs.clear();
                c.wallpaper = Some(path);
            });
            match &last {
                Ok(()) => return Ok(()),
                Err(e) => log::warn!("playlist: {}: {e:#}", items[i].display()),
            }
        }
        last
    }

    fn housekeeping(&mut self) {
        if self.trim.is_some_and(|t| Instant::now() >= t) {
            self.trim = None;
            mem::trim();
        }
        if self.battery_checked.elapsed() > Duration::from_secs(5) {
            self.battery_checked = Instant::now();
            self.battery = power::on_battery();
        }
        let s = &self.cfg.settings;
        let all = self.paused || (s.pause_on_battery && self.battery);
        for scr in &mut self.screens {
            // No Wayland só se sabe pela falta de resposta do compositor, que é breve entre quadros
            scr.hidden = !scr.info.can_draw && (scr.hidden || scr.last.is_none_or(|l| l.elapsed() > IDLE * 2));
            let paused = all || scr.hidden || (s.pause_on_fullscreen && scr.info.covered);
            if scr.paused != paused {
                log::debug!("{}: {}", scr.info.name, if paused { "pausado" } else { "retomado" });
                scr.paused = paused;
                scr.last = None;
                if let Some(c) = &mut scr.content {
                    c.set_paused(paused);
                }
            }
        }
        for scr in &mut self.screens {
            if let Some(e) = scr.content.as_mut().and_then(|c| c.failure()) {
                log::error!("{}: {e}", scr.info.name);
                scr.error = Some(e);
            }
        }
        let p = &self.cfg.playlist;
        let interval = Duration::from_secs(p.interval_minutes.max(1) as u64 * 60);
        if p.enabled && !all && p.items.len() > 1 && self.rotated.elapsed() >= interval {
            if let Err(e) = self.next_wallpaper() {
                log::error!("playlist: {e:#}");
            }
        }
        self.backend.follow_pointer(self.screens.iter().any(|s| !s.paused && s.content.is_some()));
        let audio = self.cfg.settings.audio_reactive
            && self.screens.iter().any(|s| !s.paused && s.content.as_ref().is_some_and(|c| c.wants_audio()));
        if audio != self.capture.is_some() {
            self.capture = audio.then(Capture::start);
        }
        // Um vídeo só para quando todos os monitores que o mostram estão pausados.
        for player in self.loader.videos.active() {
            let shows = |s: &&mut Screen| {
                s.content.as_ref().and_then(|c| c.player()).is_some_and(|p| Rc::ptr_eq(p, &player))
            };
            let playing = self.screens.iter_mut().filter(shows).any(|s| !s.paused);
            let mut p = player.borrow_mut();
            p.set_paused(!playing);
            let result = p.update();
            let error = result.err().map(|e| format!("{e:#}")).or_else(|| p.error().map(Into::into));
            drop(p);
            if error.is_some() {
                for s in self.screens.iter_mut().filter(shows) {
                    s.error = error.clone();
                }
            }
        }
    }

    fn render(&mut self) {
        let period = self.period();
        let audio = self.capture.as_ref().map(Capture::get).unwrap_or_default();
        for s in self.screens.iter_mut().filter(|s| !s.paused) {
            if let Some(c) = &mut s.content {
                c.tick(&audio, s.info.pointer, s.info.pressed);
            }
        }
        for s in &mut self.screens {
            let now = Instant::now();
            if now.duration_since(s.since) >= Duration::from_secs(1) {
                s.fps = s.frames as f32 / now.duration_since(s.since).as_secs_f32();
                (s.frames, s.since) = (0, now);
            }
            // Vídeos têm ritmo próprio: limitá-los pularia quadros de forma irregular
            let video = s.content.as_ref().is_some_and(|c| c.player().is_some());
            let period = if video { period.min(Duration::from_millis(4)) } else { period };
            // A folga evita perder um vsync quando o aviso chega um pouco antes do prazo.
            // Vale também para os ajustes: arrastar um controle não pode mudar o ritmo da animação.
            if !s.info.can_draw || !s.wants_frame() || now + period / 5 < s.next {
                continue;
            }
            s.next = (s.next + period).max(now);
            let result = draw(&mut *self.backend, &self.loader.painter, &self.cfg, s, &audio, now);
            slow(now, "quadro");
            if let Err(e) = result {
                log::error!("{}: {e:#}", s.info.name);
                s.error = Some(format!("{e:#}"));
                s.next = now + IDLE;
            }
        }
    }

    fn status(&self) -> Status {
        Status {
            version: env!("CARGO_PKG_VERSION").into(),
            backend: self.backend.name().into(),
            renderer: self.renderer.clone(),
            paused: self.paused,
            outputs: self
                .screens
                .iter()
                .map(|s| OutputStatus {
                    name: s.info.name.clone(),
                    width: s.info.size[0],
                    height: s.info.size[1],
                    wallpaper: s.wanted.clone(),
                    paused: s.paused && !s.hidden,
                    web: s.content.as_ref().is_some_and(|c| c.own_window().is_some()),
                    hidden: s.hidden,
                    fps: s.fps,
                    error: s.error.clone(),
                })
                .collect(),
        }
    }
}

/// Avisa no registro de depuração quando algo atrasa o próximo quadro.
fn slow(since: Instant, what: &str) {
    let t = since.elapsed();
    if t > Duration::from_millis(12) {
        log::debug!("{} ms: {}", t.as_millis(), what.chars().take(120).collect::<String>());
    }
}

fn draw(
    backend: &mut dyn Backend,
    painter: &Painter,
    cfg: &Config,
    s: &mut Screen,
    audio: &Audio,
    now: Instant,
) -> Result<()> {
    let dt = s.last.map_or(0.0, |l| now.duration_since(l).as_secs_f32().min(0.1));
    backend.make_current(s.info.id)?;
    let direct = s.content.as_ref().filter(|c| c.top_first()).and_then(|_| backend.direct(s.info.id));
    let target = direct.or_else(|| backend.framebuffer(s.info.id));
    // Um float perde precisão com as horas e a animação trepidaria. Zera quando a tela esteve coberta ou
    // pausada, para o salto não aparecer; à vista de todos, só depois de um dia inteiro.
    let age = s.time - s.epoch;
    let unseen = s.last.is_none_or(|l| now.duration_since(l) > IDLE);
    if (unseen && age > 1800.0) || age > 86400.0 {
        s.epoch = s.time;
    }
    if !s.paused {
        s.time += dt as f64;
        s.last = Some(now);
    }
    match &mut s.content {
        Some(c) => c.draw(
            painter,
            &Frame {
                fbo: target,
                top_first: direct.is_some(),
                size: s.info.size,
                time: s.time,
                shader_time: (s.time - s.epoch) as f32,
                dt,
                index: s.index,
                pointer: s.info.pointer,
                pressed: s.info.pressed,
                audio,
                settings: &cfg.settings,
            },
        )?,
        None => {
            painter.begin(target, s.info.size[0], s.info.size[1]);
            painter.clear();
        }
    }
    s.index = s.index.wrapping_add(1);
    s.frames += 1;
    s.dirty = false;
    backend.present(s.info.id)
}
