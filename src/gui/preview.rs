//! Renderiza a cena em edição numa thread própria, com contexto OpenGL separado da interface.

use crate::lang::trf;
use crate::{
    audio::Audio,
    config::{Props, Settings},
    content::{scene::Scene, Content, Frame},
    gfx::{
        egl::{Egl, Native},
        Painter, Target,
    },
    manifest::Wallpaper,
};
use anyhow::Result;
use eframe::egui::{self, ColorImage};
use std::{
    rc::Rc,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Shared {
    scene: Option<(Wallpaper, Props)>,
    size: [u32; 2],
    pointer: [f32; 2],
    /// Instante do último pedido de quadro; sem pedidos, a thread dorme
    wanted: Option<Instant>,
    image: Option<ColorImage>,
    error: Option<String>,
    quit: bool,
}

pub struct Preview(Arc<(Mutex<Shared>, Condvar)>);

impl Preview {
    pub fn start(ctx: egui::Context) -> Self {
        let s: Arc<(Mutex<Shared>, Condvar)> = Arc::default();
        let t = s.clone();
        std::thread::spawn(move || {
            if let Err(e) = run(&t, &ctx) {
                t.0.lock().unwrap().error = Some(trf!("prévia indisponível: {e:#}", "preview unavailable: {e:#}"));
                ctx.request_repaint();
            }
        });
        Self(s)
    }

    pub fn set_scene(&self, w: Wallpaper, props: Props) {
        self.0 .0.lock().unwrap().scene = Some((w, props));
        self.0 .1.notify_one();
    }

    /// Pede quadros neste tamanho e devolve o mais recente, se houver um novo.
    pub fn frame(&self, size: [u32; 2], pointer: Option<[f32; 2]>) -> Option<ColorImage> {
        let mut s = self.0 .0.lock().unwrap();
        s.size = size;
        s.pointer = pointer.unwrap_or(s.pointer);
        s.wanted = Some(Instant::now());
        self.0 .1.notify_one();
        s.image.take()
    }

    pub fn error(&self) -> Option<String> {
        self.0 .0.lock().unwrap().error.clone()
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.0 .0.lock().unwrap().quit = true;
        self.0 .1.notify_one();
    }
}

fn run(shared: &(Mutex<Shared>, Condvar), ctx: &egui::Context) -> Result<()> {
    {
        // O contexto OpenGL só nasce quando o editor é aberto pela primeira vez
        let mut s = shared.0.lock().unwrap();
        while !s.quit && s.wanted.is_none() {
            s = shared.1.wait(s).unwrap();
        }
        if s.quit {
            return Ok(());
        }
    }
    // SAFETY: o modo sem janela não depende de display nativo.
    let egl = unsafe { Egl::new(Native::Headless)? };
    let gl = Rc::new(egl.gl());
    let painter = Painter::new(gl.clone())?;
    let settings = Settings::default();
    let mut scene: Option<Scene> = None;
    let mut target: Option<Target> = None;
    let (mut time, mut last, mut index) = (0.0, Instant::now(), 0);
    loop {
        let (new, size, pointer) = {
            let mut s = shared.0.lock().unwrap();
            // Fora da aba do editor ninguém pede quadros
            while !s.quit && s.scene.is_none() && s.wanted.is_none_or(|w| w.elapsed() > Duration::from_millis(500)) {
                s = shared.1.wait(s).unwrap();
            }
            if s.quit {
                return Ok(());
            }
            (s.scene.take(), s.size, s.pointer)
        };
        if let Some((w, props)) = new {
            let r = match &mut scene {
                Some(s) => s.replace(&w, &props),
                None => Scene::new(&gl, &w, &props).map(|s| scene = Some(s)),
            };
            shared.0.lock().unwrap().error = r.err().map(|e| format!("{e:#}"));
        }
        let start = Instant::now();
        let dt = start.duration_since(last).as_secs_f32().min(0.1);
        last = start;
        time += dt as f64;
        index += 1;
        if let Some(s) = scene.as_mut().filter(|_| size[0] > 0 && size[1] > 0) {
            if target.as_ref().map(|t| [t.tex.width, t.tex.height]) != Some(size) {
                target = Some(Target::new(&gl, size[0], size[1])?);
            }
            let t = target.as_ref().unwrap();
            // Batida fictícia, para ver efeitos que reagem à música
            let bass = ((time * 2.0).fract() as f32 * -4.0).exp();
            let audio = Audio { bass, mid: bass * 0.7, treble: bass * 0.5, volume: bass, ..Default::default() };
            s.draw(
                &painter,
                &Frame {
                    fbo: Some(t.fbo),
                    top_first: false,
                    size,
                    time,
                    shader_time: time as f32,
                    dt,
                    index,
                    pointer,
                    pressed: false,
                    audio: &audio,
                    settings: &settings,
                },
            )?;
            let px = t.read_rgba();
            let img = ColorImage::from_rgba_premultiplied([size[0] as usize, size[1] as usize], &px);
            shared.0.lock().unwrap().image = Some(img);
            ctx.request_repaint();
        }
        std::thread::sleep(Duration::from_millis(33).saturating_sub(start.elapsed()));
    }
}
