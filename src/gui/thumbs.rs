//! Miniaturas: usa a prévia do wallpaper ou renderiza uma em outro processo.

use crate::lang::tr;
use crate::manifest::{Kind, Wallpaper};
use anyhow::{bail, Result};
use eframe::egui::{self, ColorImage, TextureHandle};
use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        mpsc::{channel, Receiver, Sender},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

const WIDTH: u32 = 480;
/// Miniaturas guardadas além das que estão à vista; cada uma ocupa até 1 MB de memória de vídeo.
const KEEP: usize = 48;
/// Sem ser desenhada por este tempo, a miniatura saiu da tela (a janela se redesenha a cada segundo).
const UNSEEN: Duration = Duration::from_secs(3);

pub struct Thumbs {
    ctx: egui::Context,
    jobs: Sender<Wallpaper>,
    done: Receiver<(PathBuf, Option<ColorImage>)>,
    /// `None` = na fila; `Some(None)` = falhou
    map: HashMap<PathBuf, Option<Option<TextureHandle>>>,
    /// Quando cada miniatura foi pedida pela última vez
    seen: HashMap<PathBuf, Instant>,
}

impl Thumbs {
    pub fn start(ctx: egui::Context) -> Self {
        let (jobs, rx) = channel::<Wallpaper>();
        let (tx, done) = channel();
        let rx = Arc::new(Mutex::new(rx));
        for _ in 0..2 {
            let (rx, tx, ctx) = (rx.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || loop {
                let Ok(w) = rx.lock().unwrap().recv() else { return };
                let img = load(&w).map_err(|e| log::warn!("prévia de {}: {e:#}", w.path.display())).ok();
                if tx.send((w.path, img)).is_err() {
                    return;
                }
                ctx.request_repaint();
            });
        }
        Self { ctx, jobs, done, map: HashMap::new(), seen: HashMap::new() }
    }

    pub fn get(&mut self, w: &Wallpaper) -> Option<TextureHandle> {
        while let Ok((path, img)) = self.done.try_recv() {
            let t = img.map(|i| self.ctx.load_texture(path.to_string_lossy(), i, egui::TextureOptions::LINEAR));
            self.map.insert(path, Some(t));
            self.evict();
        }
        self.seen.insert(w.path.clone(), Instant::now());
        if !self.map.contains_key(&w.path) {
            self.map.insert(w.path.clone(), None);
            let _ = self.jobs.send(w.clone());
        }
        self.map[&w.path].clone().flatten()
    }

    /// Solta as miniaturas que saíram da tela há mais tempo; ao voltar, são lidas de novo.
    fn evict(&mut self) {
        let loaded = self.map.iter().filter(|(_, t)| matches!(t, Some(Some(_))));
        let mut list: Vec<_> = loaded.map(|(p, _)| (self.seen.get(p).copied(), p.clone())).collect();
        if list.len() <= KEEP {
            return;
        }
        list.sort();
        let extra = list.len() - KEEP;
        for (at, p) in list.into_iter().take(extra) {
            if at.is_none_or(|t| t.elapsed() > UNSEEN) {
                self.map.remove(&p);
                self.seen.remove(&p);
            }
        }
    }

    pub fn forget(&mut self, path: &Path) {
        self.map.remove(path);
    }

    pub fn failed(&self, w: &Wallpaper) -> bool {
        matches!(self.map.get(&w.path), Some(Some(None)))
    }
}

fn load(w: &Wallpaper) -> Result<ColorImage> {
    let preview = w.manifest.preview.as_ref().and_then(|p| w.resolve(p).ok());
    let source = match (preview, w.manifest.kind) {
        (Some(p), _) => p,
        (None, Kind::Image) => w.main_file()?,
        (None, Kind::Unsupported | Kind::Web) => bail!(tr!("sem prévia", "no preview")),
        (None, _) => render(w)?,
    };
    let img = image::ImageReader::open(&source)?.with_guessed_format()?.decode()?;
    let img = img.thumbnail(WIDTH, WIDTH).into_rgba8();
    Ok(ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img))
}

/// Outro processo isola a interface de falhas de driver ou de shaders pesados.
fn render(w: &Wallpaper) -> Result<PathBuf> {
    let mut h = DefaultHasher::new();
    w.path.hash(&mut h);
    let stamp = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
    stamp(&w.path).hash(&mut h);
    stamp(&w.path.join("wallpaper.toml")).hash(&mut h);
    w.main_file().ok().and_then(|f| stamp(&f)).hash(&mut h);
    let dir = crate::paths::cache().join("previas");
    let file = dir.join(format!("{:016x}.png", h.finish()));
    if !file.exists() {
        let tmp = file.with_extension("tmp.png");
        let time = if w.manifest.kind == Kind::Video { "0.5" } else { "8" };
        let out = Command::new(std::env::current_exe()?)
            .args(["render", "--size", "640x360", "--time", time, "-o"])
            .arg(&tmp)
            .arg("--")
            .arg(&w.path)
            .stdin(Stdio::null())
            .output()?;
        if !out.status.success() {
            bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
        }
        fs::rename(tmp, &file)?;
    }
    Ok(file)
}

