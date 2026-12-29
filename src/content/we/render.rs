//! Desenho de camadas, efeitos e partículas das cenas do Wallpaper Engine.
//!
//! Toda textura, inclusive as que renderizamos, guarda o topo da imagem na primeira linha.
//! Por isso as projeções invertem o eixo vertical.

use crate::lang::{tr, trf};
use super::{
    assets::{num, Assets},
    particles::{Sprite, Style},
    shader::{Combos, Shader},
    tex::{self, Format},
    value::{Dyn, Env},
};
use crate::{
    content::{scene::system_font, video::Clip},
    gfx::{egl::Egl, Gl, Painter, PixelFormat, Program, Target, Texture},
    wake::Waker,
};
use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use anyhow::{bail, Context, Result};
use glam::{Mat4, Vec3};
use glow::HasContext;
use serde_json::Value;
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    rc::{Rc, Weak},
};

/// `seen` é a fração da cena que aparece em cada eixo; o resto fica fora do monitor.
pub fn scene_projection(size: [f32; 2], seen: [f32; 2]) -> Mat4 {
    let cut = |i: usize| size[i] * (1.0 - seen[i]) / 2.0;
    Mat4::orthographic_rh_gl(cut(0), size[0] - cut(0), size[1] - cut(1), cut(1), -1e5, 1e5)
}

pub fn layer_projection(size: [f32; 2]) -> Mat4 {
    let [w, h] = size.map(|v| v / 2.0);
    Mat4::orthographic_rh_gl(-w, w, h, -h, -1e5, 1e5)
}

type Vertex = [f32; 5];

fn corners(size: [f32; 2]) -> [[f32; 4]; 6] {
    let [w, h] = size.map(|v| v / 2.0);
    let (a, b, c, d) = ([-w, h, 0.0, 0.0], [w, h, 1.0, 0.0], [-w, -h, 0.0, 1.0], [w, -h, 1.0, 1.0]);
    [a, b, c, c, b, d]
}

/// Retângulo centrado na origem; `uv` = x, y, largura e altura na textura.
pub fn quad(size: [f32; 2], uv: [f32; 4]) -> Vec<Vertex> {
    corners(size).map(|[x, y, u, v]| [x, y, 0.0, uv[0] + u * uv[2], uv[1] + v * uv[3]]).to_vec()
}

/// Pixels da cena que a camada pode tocar: x, y, largura e altura; `None` se está toda fora.
pub fn covered(size: [f32; 2], mvp: &Mat4, px: [u32; 2]) -> Option<[i32; 4]> {
    let at = corners(size).map(|[x, y, ..]| mvp.project_point3(Vec3::new(x, y, 0.0)));
    let mut out = [0; 4];
    for k in 0..2 {
        let side = px[k] as f32;
        let v = at.map(|p| (p[k] * 0.5 + 0.5) * side);
        if v.iter().any(|v| !v.is_finite()) {
            return Some([0, 0, px[0] as i32, px[1] as i32]);
        }
        // Dois pixels de folga para a filtragem
        let a = (v.iter().copied().fold(f32::MAX, f32::min).floor() - 2.0).clamp(0.0, side);
        let b = (v.iter().copied().fold(f32::MIN, f32::max).ceil() + 2.0).clamp(0.0, side);
        if b <= a {
            return None;
        }
        (out[k], out[k + 2]) = (a as i32, (b - a) as i32);
    }
    Some(out)
}

/// Retângulo cujas coordenadas de textura apontam para onde ele aparece na cena.
pub fn projected_quad(size: [f32; 2], mvp: &Mat4) -> Vec<Vertex> {
    corners(size)
        .map(|[x, y, ..]| {
            let p = mvp.project_point3(Vec3::new(x, y, 0.0));
            [x, y, 0.0, p.x * 0.5 + 0.5, p.y * 0.5 + 0.5]
        })
        .to_vec()
}

pub fn translucent(gl: &Gl) {
    unsafe {
        gl.enable(glow::BLEND);
        gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA, glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
    }
}

pub fn additive(gl: &Gl) {
    unsafe {
        gl.enable(glow::BLEND);
        gl.blend_func_separate(glow::SRC_ALPHA, glow::ONE, glow::ZERO, glow::ONE);
    }
}

// ---------------------------------------------------------------- texturas

/// Contorno da parte visível de um quadro: retângulo, de 0 a 1 a partir do canto superior esquerdo, e o
/// quanto cortar dos cantos.
pub type Hull = [f32; 5];
const WHOLE: Hull = [0.0, 0.0, 1.0, 1.0, 0.0];

/// Procura os pixels com alguma opacidade na área `x, y, w, h` da imagem.
fn hull(img: &tex::Image, rect: [f32; 4]) -> Hull {
    let (step, at) = match img.format {
        PixelFormat::Rgba => (4, 3),
        PixelFormat::Rg => (2, 1),
        PixelFormat::R => (1, 0),
        _ => return WHOLE,
    };
    let [x, y, w, h] = rect.map(|v| v.round() as i64);
    let (iw, ih) = (img.width as i64, img.height as i64);
    if x < 0 || y < 0 || w < 8 || h < 8 || x + w > iw || y + h > ih || img.data.len() < (iw * ih) as usize * step {
        return WHOLE;
    }
    let seen = |i: i64, j: i64| img.data[((y + j) * iw + x + i) as usize * step + at] > 0;
    let (mut a, mut b) = ([w, h], [-1, -1]);
    let mut rows = vec![];
    for j in 0..h {
        let Some(l) = (0..w).find(|i| seen(*i, j)) else { continue };
        let r = (0..w).rev().find(|i| seen(*i, j)).unwrap_or(l);
        rows.push((j, l, r));
        (a, b) = ([a[0].min(l), a[1].min(j)], [b[0].max(r), b[1].max(j)]);
    }
    if rows.is_empty() {
        return [0.5, 0.5, 0.5, 0.5, 0.0];
    }
    // Um pixel e meio de folga para a filtragem
    let lo = [0, 1].map(|k| (a[k] as f32 - 1.5).max(0.0));
    let hi = [0, 1].map(|k| (b[k] as f32 + 2.5).min([w, h][k] as f32));
    let mut cut = 0.5f32;
    for (j, l, r) in rows {
        let (top, bottom) = ((j as f32 - 1.5 - lo[1]) / (hi[1] - lo[1]), (hi[1] - j as f32 - 2.5) / (hi[1] - lo[1]));
        let side = ((l as f32 - 1.5 - lo[0]) / (hi[0] - lo[0])).min((hi[0] - r as f32 - 2.5) / (hi[0] - lo[0]));
        cut = cut.min(side.max(0.0) + top.min(bottom).max(0.0));
    }
    [lo[0] / w as f32, lo[1] / h as f32, hi[0] / w as f32, hi[1] / h as f32, cut]
}

pub struct Loaded {
    pages: Vec<Texture>,
    /// Contorno de cada quadro da animação
    hulls: Vec<Hull>,
    /// Vídeo no lugar das imagens
    clip: Option<Rc<RefCell<Clip>>>,
    /// Textura trocada em tempo real, como a capa do disco
    live: Option<Rc<RefCell<Texture>>>,
    format: Format,
    content: [u32; 2],
    frames: Vec<tex::Frame>,
    duration: f32,
    variants: Vec<(String, String)>,
    /// Versão escolhida pelas propriedades atuais
    chosen: Cell<usize>,
}

pub type TexRef = Rc<Loaded>;

impl Loaded {
    fn new(gl: &Gl, t: tex::Tex) -> Result<Self> {
        let max = unsafe { gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) } as u32;
        let mut pages = vec![];
        for i in &t.images {
            if i.width > max || i.height > max {
                bail!(tr!("textura maior que o limite da GPU", "texture larger than the GPU limit"));
            }
            let mut levels = vec![(i.width, i.height, &i.data[..])];
            levels.extend(i.mips.iter().map(|(w, h, d)| (*w, *h, &d[..])));
            let p = Texture::from_levels(gl, i.format, &levels)?;
            if !t.clamp && t.frames.is_empty() {
                p.set_repeat();
            }
            if t.nearest {
                p.set_nearest();
            }
            pages.push(p);
        }
        let duration = t.frames.iter().map(|f| f.time).sum();
        let hulls = t.frames.iter().map(|f| t.images.get(f.image).map_or(WHOLE, |i| hull(i, f.rect))).collect();
        Ok(Self { pages, hulls, clip: None, live: None, format: t.format, content: t.content, frames: t.frames, duration, variants: t.variants, chosen: Cell::new(0) })
    }

    /// Se é sempre a mesma imagem.
    pub fn still(&self) -> bool {
        self.clip.is_none() && self.live.is_none() && self.frames.is_empty() && self.variants.is_empty()
    }

    pub fn format(&self) -> Format {
        self.format
    }

    pub fn content(&self) -> [u32; 2] {
        self.content
    }

    fn frame(&self, time: f64) -> Option<&tex::Frame> {
        let mut t = (time % self.duration.max(0.001) as f64) as f32;
        self.frames.iter().find(|f| {
            t -= f.time;
            t < 0.0
        })
        .or(self.frames.last())
    }

    /// Quantidade de quadros e velocidade média, se for animada.
    pub fn animation(&self) -> Option<(usize, f32)> {
        (self.frames.len() > 1).then(|| (self.frames.len(), self.frames.len() as f32 / self.duration.max(0.001)))
    }

    pub fn at(&self, time: f64) -> glow::Texture {
        if let Some(l) = &self.live {
            return l.borrow().id;
        }
        match &self.clip {
            Some(c) => c.borrow().target.tex.id,
            None => self.pages[self.frame(time).map_or(self.chosen.get(), |f| f.image)].id,
        }
    }

    fn rect(&self, f: &tex::Frame) -> [f32; 4] {
        let p = &self.pages[f.image];
        let (w, h) = (p.width as f32, p.height as f32);
        [f.rect[0] / w, f.rect[1] / h, f.rect[2] / w, f.rect[3] / h]
    }

    pub fn uv(&self, time: f64) -> [f32; 4] {
        match self.frame(time) {
            Some(f) => self.rect(f),
            None => {
                let k = self.fill();
                [0.0, 0.0, k[0], k[1]]
            }
        }
    }

    /// Fração da textura ocupada pela imagem; o resto é preenchimento até potência de dois.
    pub fn fill(&self) -> [f32; 2] {
        if self.frames.is_empty() {
            let page = self.page();
            std::array::from_fn(|i| (self.content[i] as f32 / page[i]).min(1.0))
        } else {
            [1.0; 2]
        }
    }

    /// Tamanho real dos pixels: imagens embutidas em PNG ou JPG vêm sem preenchimento.
    fn page(&self) -> [f32; 2] {
        self.pages.first().map_or(self.content.map(|v| v as f32), |p| [p.width as f32, p.height as f32])
    }

    fn resolution(&self) -> [f32; 4] {
        let ([w, h], k) = (self.page(), self.fill());
        [w, h, w * k[0], h * k[1]]
    }
}

pub struct Textures {
    cache: HashMap<String, TexRef>,
    media: Option<(Rc<Egl>, Waker, String)>,
    clips: Vec<Rc<RefCell<Clip>>>,
    /// Texturas já lidas do disco, à espera de ir para a GPU
    ready: HashMap<String, Result<tex::Tex>>,
    native: bool,
    shaders: HashMap<String, Rc<Shader>>,
    /// Capa atual e anterior
    art: [Rc<RefCell<Texture>>; 2],
    pub wants_media: bool,
    fonts: HashMap<String, Rc<FontVec>>,
    white: Texture,
    dot: TexRef,
    /// Resultado final de cada camada, para efeitos que leem outra
    pub composites: RefCell<HashMap<i64, (glow::Texture, [u32; 2])>>,
}

fn blank(gl: &Gl) -> Result<Rc<RefCell<Texture>>> {
    Ok(Rc::new(RefCell::new(Texture::new(gl, 1, 1, Some(&[0, 0, 0, 0]))?)))
}

/// Nome da textura que o usuário ou o sistema fornece no lugar da original.
pub fn user_texture(v: &Value) -> Option<(&str, bool)> {
    match v {
        Value::String(s) if !s.is_empty() => Some((s, false)),
        o => Some((o["name"].as_str()?, o["type"] == "system")),
    }
}

/// Quanto ler adiantado, em bytes já descompactados. O que passar disso é lido na hora de usar, para
/// uma cena pesada não ocupar centenas de megabytes de uma vez.
const AHEAD: usize = 64 << 20;

impl Textures {
    /// Textura do sistema, como a capa do que está tocando.
    pub fn system(&mut self, name: &str) -> Option<TexRef> {
        let slot = match name {
            "$mediaThumbnail" => &self.art[0],
            "$mediaPreviousThumbnail" => &self.art[1],
            _ => return None,
        };
        self.wants_media = true;
        let side = crate::media::ART;
        Some(Rc::new(Loaded {
            pages: vec![],
            hulls: vec![],
            clip: None,
            live: Some(slot.clone()),
            format: Format::Rgba,
            content: [side; 2],
            frames: vec![],
            duration: 0.0,
            variants: vec![],
            chosen: Cell::new(0),
        }))
    }

    /// Troca a capa; a anterior fica disponível para transições.
    pub fn set_art(&mut self, gl: &Gl, art: Option<&crate::media::Art>) -> Result<()> {
        let new = match art {
            Some(a) => Texture::new(gl, a.size, a.size, Some(&a.rgba))?,
            None => Texture::new(gl, 1, 1, Some(&[0, 0, 0, 0]))?,
        };
        let old = self.art[0].replace(new);
        self.art[1].replace(old);
        Ok(())
    }

    /// Imagem, GIF ou vídeo escolhido pelo usuário.
    pub fn load_file(&mut self, gl: &Gl, path: &std::path::Path) -> Result<TexRef> {
        let key = format!("arquivo:{}", path.display());
        if let Some(t) = self.cache.get(&key) {
            return Ok(t.clone());
        }
        let video = crate::manifest::kind_of_file(path) == Some(crate::manifest::Kind::Video);
        let mut t = Loaded {
            pages: vec![],
            hulls: vec![],
            clip: None,
            live: None,
            format: Format::Rgba,
            content: [1920, 1080],
            frames: vec![],
            duration: 0.0,
            variants: vec![],
            chosen: Cell::new(0),
        };
        if video {
            let (egl, waker, _) = self.media.as_ref().context(tr!("vídeo indisponível", "video not available"))?;
            let clip = Rc::new(RefCell::new(Clip::open(egl, gl, waker, path)?));
            self.clips.push(clip.clone());
            t.clip = Some(clip);
        } else {
            let img = image::ImageReader::open(path)?.with_guessed_format()?.decode()?.into_rgba8();
            t.content = [img.width(), img.height()];
            t.pages = vec![Texture::new(gl, img.width(), img.height(), Some(&img))?];
        }
        let t = Rc::new(t);
        self.cache.insert(key, t.clone());
        Ok(t)
    }

    pub fn new(gl: &Gl, media: Option<(Rc<Egl>, Waker, String)>) -> Result<Self> {
        let n = 64;
        let rgba = (0..n * n)
            .flat_map(|i| {
                let d = |v: u32| (v as f32 + 0.5) / n as f32 * 2.0 - 1.0;
                let r = (1.0 - d(i % n).hypot(d(i / n))).max(0.0);
                [255, 255, 255, (r * r * 255.0) as u8]
            })
            .collect();
        let dot = tex::Tex {
            format: Format::Rgba,
            nearest: false,
            clamp: true,
            content: [n; 2],
            images: vec![tex::Image::rgba(n, n, rgba)],
            frames: vec![],
            variants: vec![],
            video: None,
        };
        Ok(Self {
            cache: HashMap::new(),
            media,
            clips: vec![],
            ready: HashMap::new(),
            native: Texture::compressed_support(gl),
            shaders: HashMap::new(),
            art: [blank(gl)?, blank(gl)?],
            wants_media: false,
            fonts: HashMap::new(),
            white: Texture::new(gl, 1, 1, Some(&[255; 4]))?,
            dot: Rc::new(Loaded::new(gl, dot)?),
            composites: RefCell::default(),
        })
    }

    pub fn white(&self) -> glow::Texture {
        self.white.id
    }

    /// Lê e decodifica em paralelo as texturas do pacote; o envio à GPU continua numa thread só.
    pub fn prefetch(&mut self, a: &Assets) {
        let names = a.packed("materials/", ".tex");
        let next = std::sync::atomic::AtomicUsize::new(0);
        let held = std::sync::atomic::AtomicUsize::new(0);
        let out = std::sync::Mutex::new(&mut self.ready);
        let native = self.native;
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8).min(names.len());
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| loop {
                    if held.load(std::sync::atomic::Ordering::Relaxed) >= AHEAD {
                        return;
                    }
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(name) = names.get(i) else { return };
                    if let Some(d) = a.read_packed(&format!("materials/{name}.tex")) {
                        let t = tex::decode(&d, native);
                        held.fetch_add(t.as_ref().map_or(0, tex::Tex::bytes), std::sync::atomic::Ordering::Relaxed);
                        out.lock().unwrap().insert(name.clone(), t);
                    }
                });
            }
        });
    }

    /// Descarta o que foi lido e nenhum objeto usou.
    pub fn end_prefetch(&mut self) {
        self.ready = HashMap::new();
    }

    /// Compila cada combinação de shader e recursos uma vez só por cena.
    fn shader(&mut self, gl: &Gl, a: &Assets, name: &str, combos: &Combos, bound: &[usize]) -> Result<Rc<Shader>> {
        let key = format!("{name}|{combos:?}|{bound:?}");
        if let Some(s) = self.shaders.get(&key) {
            return Ok(s.clone());
        }
        let s = Rc::new(Shader::load(gl, a, name, combos, bound)?);
        self.shaders.insert(key, s.clone());
        Ok(s)
    }

    pub fn load(&mut self, gl: &Gl, a: &Assets, name: &str) -> Result<TexRef> {
        if let Some(t) = self.cache.get(name) {
            return Ok(t.clone());
        }
        let read = match self.ready.remove(name) {
            Some(r) => Ok(r),
            None => a.get(&format!("materials/{name}.tex")).map(|d| tex::decode(&d, self.native)),
        };
        let t = match read {
            Ok(d) => d.with_context(|| trf!("textura {name}", "texture {name}"))?,
            Err(e) => {
                // Texturas utilitárias simples podem ser refeitas aqui
                let rgba = match name {
                    "util/white" => vec![255; 4],
                    "util/black" => vec![0, 0, 0, 255],
                    "util/flatnormal" => vec![128, 128, 255, 255],
                    "util/noise" | "util/clouds_256" | "util/perlin_256" => noise(),
                    _ => return Err(e),
                };
                let n = ((rgba.len() / 4) as f64).sqrt() as u32;
                tex::Tex {
                    format: Format::Rgba,
                    nearest: false,
                    clamp: false,
                    content: [n; 2],
                    images: vec![tex::Image::rgba(n, n, rgba)],
                    frames: vec![],
                    variants: vec![],
                    video: None,
                }
            }
        };
        let (mut t, video) = {
            let mut t = t;
            let v = t.video.take();
            (Loaded::new(gl, t).with_context(|| trf!("textura {name}", "texture {name}"))?, v)
        };
        if let Some(data) = video.filter(|_| t.pages.is_empty()) {
            let (egl, waker, key) = self.media.as_ref().context(tr!("vídeo indisponível", "video not available"))?;
            let clip = Clip::new(egl, gl, waker, key, &format!("{name}.mp4"), &data, t.content)
                .with_context(|| trf!("vídeo {name}", "video {name}"))?;
            // A textura do alvo é compartilhada pelo identificador; o Clip continua dono dela
            let clip = Rc::new(RefCell::new(clip));
            self.clips.push(clip.clone());
            t.clip = Some(clip);
        }
        let t = Rc::new(t);
        self.cache.insert(name.into(), t.clone());
        Ok(t)
    }

    /// Aplica as propriedades do usuário às texturas que têm mais de uma versão.
    pub fn choose(&self, props: &serde_json::Map<String, Value>) {
        for t in self.cache.values().filter(|t| !t.variants.is_empty()) {
            let hit = t.variants.iter().position(|(name, want)| {
                props.get(name).is_some_and(|v| v.as_str().map_or_else(|| v.to_string(), String::from) == *want)
            });
            // A posição 0 é a imagem padrão
            t.chosen.set(hit.map_or(0, |i| i + 1).min(t.pages.len().saturating_sub(1)));
        }
    }

    pub fn update_clips(&self) {
        for c in &self.clips {
            if let Err(e) = c.borrow_mut().update() {
                log::debug!("vídeo na cena: {e:#}");
            }
        }
    }

    pub fn pause_clips(&self, paused: bool) {
        self.clips.iter().for_each(|c| c.borrow_mut().set_paused(paused));
    }

    pub fn font(&mut self, a: &Assets, name: &str) -> Result<Rc<FontVec>> {
        if let Some(f) = self.fonts.get(name) {
            return Ok(f.clone());
        }
        let system = name.strip_prefix("systemfont_").map(|n| n.replace('_', " "));
        let own = a.find(name).filter(|_| system.is_none()).and_then(|d| FontVec::try_from_vec(d).ok());
        let f = Rc::new(match own {
            Some(f) => f,
            None => system_font(system.as_deref())?,
        });
        self.fonts.insert(name.into(), f.clone());
        Ok(f)
    }

    /// Texto branco com transparência; `align` 0.5 = à esquerda, 0 = centro, -0.5 = à direita.
    #[allow(clippy::too_many_arguments)]
    pub fn text(&self, gl: &Gl, font: &FontVec, text: &str, points: f32, max_width: f32, align: f32, pad: f32) -> Result<TexRef> {
        // O original usa pontos a 300 dpi; aqui, convertidos de "em" para a altura que o ab_glyph usa
        let em = (points * 300.0 / 72.0).clamp(4.0, 1600.0);
        let px = em * font.height_unscaled() / font.units_per_em().unwrap_or(1000.0);
        let f = font.as_scaled(PxScale::from(px));
        let measure = |s: &str| -> f32 { s.chars().map(|c| f.h_advance(f.glyph_id(c))).sum() };
        let mut lines: Vec<String> = vec![];
        for l in text.chars().take(4000).collect::<String>().lines() {
            let mut cur = String::new();
            for w in l.split_inclusive(' ') {
                if max_width > 0.0 && !cur.is_empty() && measure(&cur) + measure(w.trim_end()) > max_width {
                    lines.push(std::mem::take(&mut cur));
                }
                cur += w;
            }
            lines.push(cur);
        }
        let pad = pad.clamp(1.0, 256.0);
        let step = f.height() + f.line_gap();
        let widest = lines.iter().map(|l| measure(l.trim_end())).fold(0.0, f32::max);
        let w = (widest + pad * 2.0).ceil().clamp(1.0, 8192.0) as u32;
        let h = (step * lines.len().max(1) as f32 + pad * 2.0).ceil().clamp(1.0, 8192.0) as u32;
        let mut rgba: Vec<u8> = [255, 255, 255, 0].repeat(w as usize * h as usize);
        for (n, l) in lines.iter().enumerate() {
            let mut x = pad + (widest - measure(l.trim_end())) * (0.5 - align);
            let y = pad + n as f32 * step + f.ascent();
            for c in l.chars() {
                let id = f.glyph_id(c);
                if let Some(o) = font.outline_glyph(id.with_scale_and_position(px, ab_glyph::point(x, y))) {
                    let b = o.px_bounds();
                    o.draw(|gx, gy, a| {
                        let (x, y) = (gx as i32 + b.min.x as i32, gy as i32 + b.min.y as i32);
                        if x >= 0 && y >= 0 && (x as u32) < w && (y as u32) < h {
                            let p = &mut rgba[(y as usize * w as usize + x as usize) * 4 + 3];
                            *p = (*p).max((a * 255.0) as u8);
                        }
                    });
                }
                x += f.h_advance(id);
            }
        }
        let t = tex::Tex {
            format: Format::Rgba,
            nearest: false,
            clamp: true,
            content: [w, h],
            images: vec![tex::Image::rgba(w, h, rgba)],
            frames: vec![],
            variants: vec![],
            video: None,
        };
        Ok(Rc::new(Loaded::new(gl, t)?))
    }
}

/// Ruído suave que se repete sem emendas.
fn noise() -> Vec<u8> {
    let n = 256usize;
    let grid = |f: usize, seed: u64| -> Vec<f32> {
        let mut r = fastrand::Rng::with_seed(seed);
        (0..f * f).map(|_| r.f32()).collect()
    };
    let octaves: Vec<(usize, Vec<f32>)> = [4usize, 8, 16, 32].iter().map(|f| (*f, grid(*f, *f as u64))).collect();
    (0..n * n)
        .flat_map(|i| {
            let (mut v, mut amp) = (0.0, 0.53);
            for (f, g) in &octaves {
                let (x, y) = ((i % n * f) as f32 / n as f32, (i / n * f) as f32 / n as f32);
                let (ix, iy) = (x as usize, y as usize);
                let s = |t: f32| t * t * (3.0 - 2.0 * t);
                let (fx, fy) = (s(x.fract()), s(y.fract()));
                let at = |x: usize, y: usize| g[y % f * f + x % f];
                let a = at(ix, iy) + (at(ix + 1, iy) - at(ix, iy)) * fx;
                let b = at(ix, iy + 1) + (at(ix + 1, iy + 1) - at(ix, iy + 1)) * fx;
                v += (a + (b - a) * fy) * amp;
                amp *= 0.5;
            }
            let b = (v * 255.0) as u8;
            [b, b, b, 255]
        })
        .collect()
}

// ---------------------------------------------------------------- geometria

const IMAGE_VERT: &str = "#version 300 es
precision highp float;
layout(location = 0) in vec3 aPos;
layout(location = 1) in vec2 aUv;
uniform mat4 uMvp;
uniform mat4 uWorld;
out vec2 vUv;
out vec3 vWorld;
void main() { gl_Position = uMvp * vec4(aPos, 1.0); vUv = aUv; vWorld = (uWorld * vec4(aPos, 1.0)).xyz; }";

const IMAGE_FRAG: &str = "
uniform sampler2D uTex;
uniform sampler2D uBack;
uniform vec4 uTint;
uniform int uFormat;
uniform int uBlend;
uniform sampler2D uRelief;
uniform int uReliefKind; // 0 = plano, 1 = dois canais, 2 = compactado
uniform int uLights;     // -1 = sem iluminação
uniform vec3 uAmbient;
uniform vec4 uLightPos[4]; // posição e alcance
uniform vec3 uLightColor[4];
in vec2 vUv;
in vec3 vWorld;
out vec4 color;
void main() {
    vec4 c = texture(uTex, vUv);
    if (uFormat == 1) c = c.rrrg;
    if (uFormat == 2) c = vec4(1.0, 1.0, 1.0, c.r);
    c *= uTint;
    if (uLights >= 0) {
        vec3 n = vec3(0.0, 0.0, 1.0);
        if (uReliefKind > 0) {
            vec4 t = texture(uRelief, vUv);
            n.xy = (uReliefKind == 1 ? t.xy : t.wy) * 2.0 - 1.0;
            n.z = sqrt(clamp(1.0 - dot(n.xy, n.xy), 0.0, 1.0));
        }
        vec3 light = uAmbient;
        for (int i = 0; i < uLights; i++) {
            vec3 d = uLightPos[i].xyz - vWorld;
            float l = length(d), a = clamp(1.0 - l / uLightPos[i].w, 0.0, 1.0);
            light += uLightColor[i] * a * a * max(dot(n, d / max(l, 0.001)), 0.0);
        }
        c.rgb *= light;
    }
    if (uBlend > 0) {
        vec3 bg = texelFetch(uBack, ivec2(gl_FragCoord.xy), 0).rgb;
        c = vec4(ApplyBlending(uBlend, bg, c.rgb, c.a), 1.0);
    }
    color = c;
}";

const SPRITE_VERT: &str = "#version 300 es
precision highp float;
layout(location = 0) in vec4 aPos;   // centro e tamanho
layout(location = 1) in vec3 aShape; // eixo do rastro e rotação
layout(location = 2) in vec4 aColor;
layout(location = 3) in vec4 aRect;
layout(location = 4) in vec4 aHull;  // parte visível, a partir do canto superior esquerdo
layout(location = 5) in float aCut;  // quanto cortar dos cantos
uniform mat4 uView;
uniform bool uTrail;
out vec2 vUv;
out vec4 vColor;
void main() {
    // Octógono: esquerda, baixo e cima, direita
    int k = gl_VertexID >> 1;
    vec2 c = vec2(k == 0 ? 0.0 : k == 1 ? aCut : k == 2 ? 1.0 - aCut : 1.0, k == 0 || k == 3 ? aCut : 0.0);
    if ((gl_VertexID & 1) == 1) c.y = 1.0 - c.y;
    c = mix(vec2(aHull.x, 1.0 - aHull.w), vec2(aHull.z, 1.0 - aHull.y), c);
    vec2 q = c - 0.5, p;
    if (uTrail) {
        float l = max(length(aShape.xy), 0.001);
        vec2 d = aShape.xy / l;
        p = d * q.y * max(l, aPos.w) + vec2(d.y, -d.x) * q.x * aPos.w;
    } else {
        float s = sin(aShape.z), k = cos(aShape.z);
        p = mat2(k, s, -s, k) * q * aPos.w;
    }
    gl_Position = uView * vec4(aPos.xy + p, 0.0, 1.0);
    vUv = aRect.xy + vec2(c.x, 1.0 - c.y) * aRect.zw;
    vColor = aColor;
}";

const SPRITE_FRAG: &str = "#version 300 es
precision highp float;
uniform sampler2D uTex;
uniform int uFormat;
uniform float uBright;
uniform sampler2D uNormal;
uniform bool uNormalRg;
uniform sampler2D uBack;
uniform float uRefract; // zero = sem refração
in vec2 vUv;
in vec4 vColor;
out vec4 color;
void main() {
    vec4 c = texture(uTex, vUv);
    if (uFormat == 1) c = c.rrrg;
    if (uFormat == 2) c = vec4(1.0, 1.0, 1.0, c.r);
    c *= vColor * vec4(vec3(uBright), 1.0);
    if (uRefract != 0.0) {
        // Mapas compactados guardam x no alfa, y no verde e a máscara no vermelho
        vec4 t = texture(uNormal, vUv);
        vec3 n = uNormalRg ? vec3(t.xy * 2.0 - 1.0, 1.0) : vec3(t.wy * 2.0 - 1.0, t.r);
        vec2 size = vec2(textureSize(uBack, 0));
        c.rgb *= texture(uBack, clamp(gl_FragCoord.xy / size + n.xy * n.z * uRefract * vColor.a, 0.0, 1.0)).rgb;
    }
    color = c;
}";

/// Camadas simples, várias por desenho: posição já na tela, textura e cor.
const FLAT_VERT: &str = "#version 300 es
precision highp float;
layout(location = 0) in vec4 aPosUv;
layout(location = 1) in vec4 aColor;
out vec2 vUv;
out vec4 vColor;
void main() { gl_Position = vec4(aPosUv.xy, 0.0, 1.0); vUv = aPosUv.zw; vColor = aColor; }";

const FLAT_FRAG: &str = "#version 300 es
precision highp float;
uniform sampler2D uTex;
uniform int uFormat;
in vec2 vUv;
in vec4 vColor;
out vec4 color;
void main() {
    vec4 c = texture(uTex, vUv);
    if (uFormat == 1) c = c.rrrg;
    if (uFormat == 2) c = vec4(1.0, 1.0, 1.0, c.r);
    color = c * vColor;
}";

const GLOW_FRAG: &str = "#version 300 es
precision highp float;
uniform sampler2D uTex;
uniform vec4 uParams; // direção do desfoque, limiar e força
uniform int uMode;
in vec2 vUv;
out vec4 color;
void main() {
    if (uMode == 0) {
        vec3 c = texture(uTex, vUv).rgb;
        float l = max(c.r, max(c.g, c.b));
        color = vec4(c * clamp((l - uParams.z) / max(1.0 - uParams.z, 0.01), 0.0, 1.0), 1.0);
    } else if (uMode == 1) {
        vec3 s = vec3(0.0);
        float t = 0.0;
        for (int i = -8; i <= 8; i++) {
            float w = exp(-float(i * i) / 32.0);
            s += texture(uTex, vUv + uParams.xy * float(i)).rgb * w;
            t += w;
        }
        color = vec4(s / t, 1.0);
    } else {
        color = vec4(texture(uTex, vUv).rgb * uParams.w, 1.0);
    }
}";

/// Luzes que incidem sobre uma camada.
pub struct Lighting {
    pub ambient: [f32; 3],
    /// Posição na cena, alcance e cor já multiplicada pela intensidade
    pub lights: Vec<([f32; 4], [f32; 3])>,
    pub world: Mat4,
    pub relief: Option<TexRef>,
}

/// Camadas simples à espera de uma que não possa ir junto.
struct Flat {
    tex: glow::Texture,
    format: Format,
    adds: bool,
    data: Vec<[f32; 8]>,
}

pub struct Batch {
    gl: Gl,
    flat: Program,
    flat_vao: glow::VertexArray,
    waiting: RefCell<Option<Flat>>,
    /// Alvo em meia resolução para partículas grandes; `None` depois de a GPU recusar
    soft: RefCell<Option<Option<Target>>>,
    /// Vale para o próximo desenho de imagem
    pub light: RefCell<Option<Lighting>>,
    image: Program,
    sprite: Program,
    glow: Program,
    vao: glow::VertexArray,
    sprite_vao: glow::VertexArray,
    vbo: glow::Buffer,
    /// Retângulos inteiros já na GPU, por tamanho e atributos
    quads: RefCell<HashMap<QuadKey, (glow::VertexArray, glow::Buffer)>>,
}

type QuadKey = ([u32; 2], Option<u32>, Option<u32>);

/// Onde a cena está sendo desenhada.
#[derive(Clone, Copy)]
pub struct Canvas {
    pub fbo: glow::Framebuffer,
    pub px: [u32; 2],
}

impl Canvas {
    fn bind(self, gl: &Gl) {
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
            gl.viewport(0, 0, self.px[0] as i32, self.px[1] as i32);
        }
    }
}

fn bytes(v: &[f32]) -> &[u8] {
    // SAFETY: todo f32 é uma sequência válida de bytes, com alinhamento menos exigente.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), size_of_val(v)) }
}

impl Batch {
    pub fn new(gl: &Gl) -> Result<Self> {
        let frag = format!(
            "#version 300 es\nprecision highp float;\nprecision highp int;\n{}{}",
            include_str!("glsl/common_blending.h"),
            IMAGE_FRAG
        );
        let image = Program::new(gl, IMAGE_VERT, &frag)?;
        let sprite = Program::new(gl, SPRITE_VERT, SPRITE_FRAG)?;
        let glow = Program::new(gl, IMAGE_VERT, GLOW_FRAG)?;
        unsafe {
            let vao = gl.create_vertex_array().map_err(anyhow::Error::msg)?;
            let sprite_vao = gl.create_vertex_array().map_err(anyhow::Error::msg)?;
            let vbo = gl.create_buffer().map_err(anyhow::Error::msg)?;
            gl.bind_vertex_array(Some(sprite_vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            for (i, n, at) in [(0, 4, 0), (1, 3, 16), (2, 4, 28), (3, 4, 44), (4, 4, 60), (5, 1, 76)] {
                gl.enable_vertex_attrib_array(i);
                gl.vertex_attrib_pointer_f32(i, n, glow::FLOAT, false, 80, at);
                gl.vertex_attrib_divisor(i, 1);
            }
            let flat_vao = gl.create_vertex_array().map_err(anyhow::Error::msg)?;
            gl.bind_vertex_array(Some(flat_vao));
            for (i, at) in [(0, 0), (1, 16)] {
                gl.enable_vertex_attrib_array(i);
                gl.vertex_attrib_pointer_f32(i, 4, glow::FLOAT, false, 32, at);
            }
            gl.bind_vertex_array(None);
            let flat = Program::new(gl, FLAT_VERT, FLAT_FRAG)?;
            Ok(Self { flat, flat_vao, waiting: RefCell::default(), soft: RefCell::new(Some(None)), gl: gl.clone(), light: RefCell::default(), image, sprite, glow, vao, sprite_vao, vbo, quads: RefCell::default() })
        }
    }

    /// Envia triângulos com posição e UV para os atributos indicados.
    fn triangles(&self, v: &[Vertex], pos: Option<u32>, uv: Option<u32>) {
        let gl = &self.gl;
        unsafe {
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes(v.as_flattened()), glow::STREAM_DRAW);
            for (loc, n, at) in [(pos, 3, 0), (uv, 2, 12)] {
                if let Some(l) = loc {
                    gl.enable_vertex_attrib_array(l);
                    gl.vertex_attrib_pointer_f32(l, n, glow::FLOAT, false, 20, at);
                }
            }
            gl.draw_arrays(glow::TRIANGLES, 0, v.len() as i32);
            for l in [pos, uv].into_iter().flatten() {
                gl.disable_vertex_attrib_array(l);
            }
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
        }
    }

    /// Retângulo com a textura inteira, enviado uma vez só.
    fn whole(&self, size: [f32; 2], pos: Option<u32>, uv: Option<u32>) {
        let gl = &self.gl;
        let key = (size.map(f32::to_bits), pos, uv);
        let mut all = self.quads.borrow_mut();
        // SAFETY: objetos deste contexto, apagados em `drop` ou ao esvaziar a lista.
        unsafe {
            if !all.contains_key(&key) {
                // Tamanhos animados não devem se acumular
                if all.len() > 256 {
                    self.forget(&mut all);
                }
                let (Ok(vao), Ok(vbo)) = (gl.create_vertex_array(), gl.create_buffer()) else { return };
                gl.bind_vertex_array(Some(vao));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes(quad(size, [0.0, 0.0, 1.0, 1.0]).as_flattened()), glow::STATIC_DRAW);
                for (loc, n, at) in [(pos, 3, 0), (uv, 2, 12)] {
                    if let Some(l) = loc {
                        gl.enable_vertex_attrib_array(l);
                        gl.vertex_attrib_pointer_f32(l, n, glow::FLOAT, false, 20, at);
                    }
                }
                gl.bind_buffer(glow::ARRAY_BUFFER, None);
                all.insert(key, (vao, vbo));
            }
            gl.bind_vertex_array(Some(all[&key].0));
            gl.draw_arrays(glow::TRIANGLES, 0, 6);
        }
    }

    unsafe fn forget(&self, all: &mut HashMap<QuadKey, (glow::VertexArray, glow::Buffer)>) {
        for (_, (a, b)) in all.drain() {
            self.gl.delete_vertex_array(a);
            self.gl.delete_buffer(b);
        }
    }

    fn bind(&self, unit: u32, id: glow::Texture) {
        unsafe {
            self.gl.active_texture(glow::TEXTURE0 + unit);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(id));
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn image(
        &self,
        _: &Painter,
        v: &[Vertex],
        mvp: &Mat4,
        tex: glow::Texture,
        format: Format,
        tint: [f32; 4],
        blend: i32,
        back: Option<&Texture>,
    ) {
        self.image.bind();
        self.image.set_mat4("uMvp", &mvp.to_cols_array());
        self.image.set("uTint", &tint);
        self.image.set_int("uFormat", format_id(format));
        self.image.set_int("uBlend", if back.is_some() { blend } else { 0 });
        self.image.set_int("uRelief", 2);
        match self.light.take() {
            Some(l) => {
                self.image.set_mat4("uWorld", &l.world.to_cols_array());
                self.image.set_int("uLights", l.lights.len().min(4) as i32);
                self.image.set("uAmbient", &l.ambient);
                for (i, (pos, color)) in l.lights.iter().take(4).enumerate() {
                    self.image.set(&format!("uLightPos[{i}]"), pos);
                    self.image.set(&format!("uLightColor[{i}]"), color);
                }
                let kind = l.relief.as_ref().map_or(0, |t| if t.format == Format::Rg { 1 } else { 2 });
                self.image.set_int("uReliefKind", kind);
                self.bind(2, l.relief.as_ref().map_or(tex, |t| t.at(0.0)));
            }
            None => {
                self.image.set_int("uLights", -1);
                self.bind(2, tex);
            }
        }
        self.image.set_int("uTex", 0);
        self.image.set_int("uBack", 1);
        self.bind(1, back.map_or(tex, |b| b.id));
        self.bind(0, tex);
        self.triangles(v, Some(0), Some(1));
    }

    /// Guarda uma camada simples para sair no mesmo desenho das vizinhas com a mesma textura.
    #[allow(clippy::too_many_arguments)]
    pub fn add(&self, on: Canvas, v: &[Vertex], mvp: &Mat4, tex: glow::Texture, format: Format, tint: [f32; 4], adds: bool) {
        if self.waiting.borrow().as_ref().is_some_and(|w| (w.tex, w.format, w.adds) != (tex, format, adds)) {
            self.flush(on);
        }
        let mut w = self.waiting.borrow_mut();
        let w = w.get_or_insert_with(|| Flat { tex, format, adds, data: vec![] });
        w.data.extend(v.iter().map(|v| {
            let p = mvp.transform_point3(Vec3::new(v[0], v[1], v[2]));
            [p.x, p.y, v[3], v[4], tint[0], tint[1], tint[2], tint[3]]
        }));
    }

    /// Desenha o que estava guardado. Precisa vir antes de qualquer outro desenho na cena.
    pub fn flush(&self, on: Canvas) {
        let Some(w) = self.waiting.take() else { return };
        let gl = &self.gl;
        on.bind(gl);
        if w.adds { additive(gl) } else { translucent(gl) }
        self.flat.bind();
        self.flat.set_int("uTex", 0);
        self.flat.set_int("uFormat", format_id(w.format));
        self.bind(0, w.tex);
        unsafe {
            gl.bind_vertex_array(Some(self.flat_vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes(w.data.as_flattened()), glow::STREAM_DRAW);
            gl.draw_arrays(glow::TRIANGLES, 0, w.data.len() as i32);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
        }
    }

    /// Se as partículas são tão ampliadas que meia resolução mostra o mesmo, e cobrem a tela muitas vezes.
    fn is_soft(&self, m: &Material, list: &[Sprite], style: &Style, zoom: f32, px: [u32; 2]) -> bool {
        if *style != Style::Sprite || m.refract.is_some() {
            return false;
        }
        let texels = m.tex.frames.first().map_or(m.tex.content[0] as f32, |f| f.rect[2]);
        let screen = (px[0] * px[1]) as f32;
        let area: f32 = list.iter().map(|s| (s.size * zoom).powi(2).min(screen)).sum();
        area > screen * 3.0 && list.iter().all(|s| s.size * zoom >= texels * 1.8)
    }

    pub fn particles(&self, view: &Mat4, m: &Material, list: &[Sprite], style: &Style, back: &Texture, on: Canvas) {
        let px = on.px;
        if list.is_empty() {
            return;
        }
        let n = m.tex.frames.len();
        let still = [0.0, 0.0, m.tex.fill()[0], m.tex.fill()[1]];
        let rect = |s: &Sprite| {
            if n == 0 { still } else { m.tex.rect(&m.tex.frames[((s.phase * n as f32) as usize).min(n - 1)]) }
        };
        let mut data: Vec<[f32; 20]> = Vec::with_capacity(list.len());
        // Reduzida, a textura mistura pixels distantes: o contorno só vale em tamanho real ou maior
        let zoom = view.x_axis.truncate().length() * px[0] as f32 / 2.0;
        let shape = |s: &Sprite| {
            if n == 0 || !matches!(style, Style::Sprite | Style::Trail(..)) {
                return WHOLE;
            }
            let i = ((s.phase * n as f32) as usize).min(n - 1);
            if s.size * zoom < m.tex.frames[i].rect[2] { WHOLE } else { m.tex.hulls.get(i).copied().unwrap_or(WHOLE) }
        };
        let mut push = |c: Vec3, s: &Sprite, axis: [f32; 2]| {
            // Menos de meio tom em 8 bits: não mudaria nenhum pixel
            if s.color[3] * m.bright.max(1.0) < 0.5 / 255.0 {
                return;
            }
            let (r, h, k) = (rect(s), shape(s), s.color);
            data.push([
                c.x, c.y, c.z, s.size, axis[0], axis[1], s.rot, k[0], k[1], k[2], k[3],
                r[0], r[1] + s.span[0] * r[3], r[2], (s.span[1] - s.span[0]) * r[3], h[0], h[1], h[2], h[3], h[4],
            ]);
        };
        match style {
            Style::Rope => {
                for w in list.windows(2) {
                    let d = w[1].center - w[0].center;
                    push((w[0].center + w[1].center) * 0.5, &w[0], [d.x, d.y]);
                }
            }
            Style::Trail(..) | Style::Ribbon(_) => {
                for s in list {
                    push(s.center - Vec3::new(s.axis[0], s.axis[1], 0.0) * 0.5, s, s.axis);
                }
            }
            Style::Sprite => list.iter().for_each(|s| push(s.center, s, [0.0; 2])),
        }
        if data.is_empty() {
            return;
        }
        let gl = &self.gl;
        let half = px.map(|v| v.div_ceil(2));
        let mut soft = self.soft.borrow_mut();
        if soft.is_some() && self.is_soft(m, list, style, zoom, px) {
            let have = soft.as_ref().and_then(|s| s.as_ref()).map(|t| [t.tex.width, t.tex.height]);
            if have != Some(half) {
                *soft = Target::only_float(gl, half[0], half[1]).ok().map(Some);
            }
        }
        let low = soft.as_ref().and_then(|s| s.as_ref()).filter(|t| [t.tex.width, t.tex.height] == half && self.is_soft(m, list, style, zoom, px));
        match low {
            Some(t) => {
                Canvas { fbo: t.fbo, px: half }.bind(gl);
                unsafe {
                    gl.clear_color(0.0, 0.0, 0.0, 0.0);
                    gl.clear(glow::COLOR_BUFFER_BIT);
                }
            }
            None => on.bind(gl),
        }
        if m.additive { additive(gl) } else { translucent(gl) }
        self.sprite.bind();
        self.sprite.set_mat4("uView", &view.to_cols_array());
        self.sprite.set_int("uTrail", (*style != Style::Sprite) as i32);
        self.sprite.set_int("uFormat", format_id(m.tex.format));
        self.sprite.set("uBright", &[m.bright]);
        self.sprite.set_int("uTex", 0);
        self.sprite.set_int("uNormal", 1);
        self.sprite.set_int("uBack", 2);
        self.sprite.set("uRefract", &[m.refract.as_ref().map_or(0.0, |r| r.1)]);
        self.sprite.set_int("uNormalRg", m.refract.as_ref().is_some_and(|r| r.0.format == Format::Rg) as i32);
        let normal = m.refract.as_ref().map_or(m.tex.at(0.0), |r| r.0.at(0.0));
        self.bind(2, back.id);
        self.bind(1, normal);
        self.bind(0, m.tex.at(0.0));
        unsafe {
            gl.bind_vertex_array(Some(self.sprite_vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes(data.as_flattened()), glow::STREAM_DRAW);
            gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 8, data.len() as i32);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
        }
        if let Some(t) = low {
            // A cor já saiu multiplicada pela opacidade
            on.bind(gl);
            unsafe {
                gl.enable(glow::BLEND);
                gl.blend_func_separate(glow::ONE, glow::ONE_MINUS_SRC_ALPHA, glow::ZERO, glow::ONE);
            }
            self.flat.bind();
            self.flat.set_int("uTex", 0);
            self.flat.set_int("uFormat", 0);
            self.bind(0, t.tex.id);
            let full: Vec<[f32; 8]> = [[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [-1.0, 1.0], [1.0, -1.0], [1.0, 1.0]]
                .iter()
                .map(|[x, y]: &[f32; 2]| [*x, *y, x * 0.5 + 0.5, y * 0.5 + 0.5, 1.0, 1.0, 1.0, 1.0])
                .collect();
            unsafe {
                gl.bind_vertex_array(Some(self.flat_vao));
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
                gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes(full.as_flattened()), glow::STREAM_DRAW);
                gl.draw_arrays(glow::TRIANGLES, 0, 6);
                gl.bind_buffer(glow::ARRAY_BUFFER, None);
            }
        }
    }

    pub fn bloom(&self, p: &Painter, scene: &Target, tmp: &[Target; 2], strength: f32, threshold: f32) {
        let (w, h) = (tmp[0].tex.width, tmp[0].tex.height);
        let full = quad([2.0, 2.0], [0.0, 1.0, 1.0, -1.0]);
        let pass = |to: &Target, from: &Texture, mode: i32, params: [f32; 4]| {
            p.begin(Some(to.fbo), to.tex.width, to.tex.height);
            if mode == 2 {
                additive(&self.gl);
            }
            self.glow.bind();
            self.glow.set_mat4("uMvp", &Mat4::IDENTITY.to_cols_array());
            self.glow.set("uParams", &params);
            self.glow.set_int("uMode", mode);
            self.glow.set_int("uTex", 0);
            self.bind(0, from.id);
            self.triangles(&full, Some(0), Some(1));
        };
        pass(&tmp[0], &scene.tex, 0, [0.0, 0.0, threshold, 0.0]);
        pass(&tmp[1], &tmp[0].tex, 1, [1.5 / w as f32, 0.0, 0.0, 0.0]);
        pass(&tmp[0], &tmp[1].tex, 1, [0.0, 1.5 / h as f32, 0.0, 0.0]);
        pass(scene, &tmp[0].tex, 2, [0.0, 0.0, 0.0, strength * 0.5]);
    }

    /// Leva a cena pronta à tela, ignorando o alfa.
    pub fn present(&self, p: &Painter, tex: &Texture, size: [f32; 2], screen: [f32; 2], top_first: bool) {
        let up = if top_first { -2.0 } else { 2.0 };
        let m = Mat4::from_scale(Vec3::new(2.0 / screen[0], up / screen[1], 1.0));
        unsafe { self.gl.color_mask(true, true, true, false) };
        self.image(p, &quad(size, [0.0, 0.0, 1.0, 1.0]), &m, tex.id, Format::Rgba, [1.0; 4], 0, None);
        unsafe { self.gl.color_mask(true, true, true, true) };
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        unsafe {
            self.forget(&mut self.quads.borrow_mut());
            self.gl.delete_vertex_array(self.vao);
            self.gl.delete_vertex_array(self.flat_vao);
            self.gl.delete_vertex_array(self.sprite_vao);
            self.gl.delete_buffer(self.vbo);
        }
    }
}

fn format_id(f: Format) -> i32 {
    match f {
        Format::Rgba => 0,
        Format::Rg => 1,
        Format::R => 2,
    }
}

/// Aparência de um sistema de partículas.
pub struct Material {
    tex: TexRef,
    additive: bool,
    bright: f32,
    /// Mapa de relevo e força da distorção do fundo
    refract: Option<(TexRef, f32)>,
}

impl Material {
    pub fn refracts(&self) -> bool {
        self.refract.is_some()
    }
}

impl Material {
    pub fn sprite(gl: &Gl, a: &Assets, t: &mut Textures, pass: &Value) -> Option<Self> {
        if pass["textures"][0].as_str().is_some_and(|t| t.starts_with("_rt_")) {
            return None;
        }
        let refracts = pass["combos"]["REFRACT"].as_i64().unwrap_or(0) != 0;
        let normal = pass["textures"][1].as_str().filter(|_| refracts).and_then(|n| t.load(gl, a, n).ok());
        let tex = match pass["textures"][0].as_str().map(|n| t.load(gl, a, n)) {
            Some(Ok(tex)) => tex,
            Some(Err(e)) => {
                log::debug!("{e:#}; usando um ponto suave");
                t.dot.clone()
            }
            None => t.dot.clone(),
        };
        let c = &pass["constantshadervalues"];
        let bright = ["ui_editor_properties_overbright", "overbright", "Overbright"]
            .iter()
            .find(|k| !c[**k].is_null())
            .map_or(1.0, |k| num(&c[*k], 1.0));
        let amount = ["ui_editor_properties_refract_amount", "refractamount"].iter().find(|k| !c[**k].is_null()).map_or(0.05, |k| num(&c[*k], 0.05));
        Some(Self { tex, additive: pass["blending"] == "additive", bright, refract: normal.map(|n| (n, amount)) })
    }
}

// ---------------------------------------------------------------- efeitos

/// Alvos temporários, compartilhados por todas as camadas do mesmo tamanho: elas são desenhadas uma de cada vez.
#[derive(Default)]
pub struct Pool(RefCell<HashMap<([u32; 2], usize), Weak<Target>>>);

impl Pool {
    fn get(&self, gl: &Gl, size: [u32; 2], slot: usize) -> Result<Rc<Target>> {
        let mut all = self.0.borrow_mut();
        if let Some(t) = all.get(&(size, slot)).and_then(Weak::upgrade) {
            return Ok(t);
        }
        all.retain(|_, t| t.strong_count() > 0);
        let t = Rc::new(Target::new(gl, size[0], size[1])?);
        all.insert((size, slot), Rc::downgrade(&t));
        Ok(t)
    }
}

/// Par de alvos onde os efeitos de uma camada se alternam.
#[derive(Default)]
pub struct Layers {
    targets: Option<[Rc<Target>; 2]>,
    cur: usize,
    /// Resultado dos primeiros efeitos, quando não mudam com o tempo
    cache: Option<(u64, Target)>,
    cached: bool,
}

impl Layers {
    /// Sem `pool`, os alvos são só desta camada, e outra pode ler o resultado depois.
    pub fn ensure(&mut self, gl: &Gl, size: [u32; 2], pool: Option<&Pool>) -> Result<()> {
        let have = self.targets.as_ref().map(|t| [t[0].tex.width, t[0].tex.height]);
        // Tolera variações pequenas, comuns em camadas com escala animada
        if have.is_none_or(|h| (0..2).any(|i| size[i] > h[i] + h[i] / 4 + 2 || size[i] * 2 < h[i])) {
            let new = |slot| match pool {
                Some(p) => p.get(gl, size, slot),
                None => Ok(Rc::new(Target::new(gl, size[0], size[1])?)),
            };
            self.targets = Some([new(0)?, new(1)?]);
        }
        Ok(())
    }

    pub fn size(&self) -> [u32; 2] {
        self.targets.as_ref().map_or([0; 2], |t| [t[0].tex.width, t[0].tex.height])
    }

    /// Parte do resultado guardado, se ainda vale.
    pub fn resume(&mut self, key: u64) -> bool {
        self.cur = 0;
        self.cached = self.cache.as_ref().is_some_and(|c| c.0 == key);
        self.cached
    }

    /// Guarda o resultado atual para os próximos quadros.
    pub fn save(&mut self, gl: &Gl, key: u64) -> Result<()> {
        let size = self.size();
        if self.cache.as_ref().map(|c| [c.1.tex.width, c.1.tex.height]) != Some(size) {
            self.cache = Some((0, Target::new(gl, size[0], size[1])?));
        }
        let (Some(c), Some(t)) = (&mut self.cache, &self.targets) else { return Ok(()) };
        c.0 = key;
        let (w, h) = (size[0] as i32, size[1] as i32);
        // SAFETY: alvos do mesmo tamanho, no contexto atual.
        unsafe {
            gl.disable(glow::BLEND);
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(t[self.cur].fbo));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(c.1.fbo));
            gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
        }
        self.cached = true;
        Ok(())
    }

    pub fn begin(&mut self, p: &Painter) {
        self.cur = 0;
        self.cached = false;
        let t = &self.targets.as_ref().unwrap()[0];
        p.begin(Some(t.fbo), t.tex.width, t.tex.height);
        unsafe {
            p.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            p.gl.clear(glow::COLOR_BUFFER_BIT);
        }
    }

    pub fn current(&self) -> Option<&Texture> {
        if self.cached {
            return self.cache.as_ref().map(|c| &c.1.tex);
        }
        self.targets.as_ref().map(|t| &t[self.cur].tex)
    }
}

enum Slot {
    Tex(TexRef),
    Named(String),
    Previous,
    /// Imagem da camada antes deste efeito
    Input,
    Composite(i64),
    Backdrop,
}

enum Step {
    Copy { from: String, to: String },
    Draw { shader: Rc<Shader>, slots: BTreeMap<usize, Slot>, constants: Vec<(String, Dyn)>, target: Option<String> },
}

pub struct Effect {
    pub id: i64,
    pub name: String,
    pub visible: Dyn,
    steps: Vec<Step>,
    fbos: Vec<(String, f32)>,
    targets: HashMap<String, Rc<Target>>,
    size: [u32; 2],
    /// Lê buffers próprios com o que ficou do quadro anterior
    feedback: bool,
}

pub struct Pass<'a> {
    pub painter: &'a Painter,
    pub batch: &'a Batch,
    pub env: &'a Env,
    pub textures: &'a Textures,
    pub size: [f32; 2],
    pub mvp: &'a Mat4,
    pub time: f64,
    pub shader_time: f32,
    pub dt: f32,
    pub pointer: [f32; 2],
    pub parallax: [f32; 2],
    pub screen: [u32; 2],
    pub copy: &'a Texture,
    pub pool: &'a Pool,
    /// Desenhar o último passo já na cena, com esta mistura
    pub onto: Option<Onto>,
}

#[derive(Clone, Copy)]
pub struct Onto {
    pub fbo: glow::Framebuffer,
    pub adds: bool,
}

fn composite_id(name: &str) -> Option<i64> {
    name.strip_prefix("_rt_imageLayerComposite_")?.split('_').next()?.parse().ok()
}

/// Se algum buffer é lido antes de ser desenhado no mesmo quadro.
fn reads_old(steps: &[Step], fbos: &[(String, f32)]) -> bool {
    let mut done: Vec<&String> = vec![];
    for s in steps {
        match s {
            Step::Copy { .. } => return true,
            Step::Draw { slots, target, .. } => {
                let old = |s: &Slot| matches!(s, Slot::Named(n) if fbos.iter().any(|f| f.0 == *n) && !done.contains(&n));
                if slots.values().any(old) {
                    return true;
                }
                done.extend(target);
            }
        }
    }
    false
}

impl Effect {
    pub fn load(gl: &Gl, a: &Assets, tex: &mut Textures, o: &Value, own: i64, files: &dyn Fn(&str) -> Option<std::path::PathBuf>, scripts: &mut dyn FnMut(&Dyn)) -> Result<Self> {
        let file = o["file"].as_str().context(tr!("efeito sem arquivo", "effect has no file"))?;
        let def = a.json(file)?;
        let id = o["id"].as_i64().unwrap_or(0);
        let visible = Dyn::new(format!("e{id}.visible"), &o["visible"], true.into());
        if visible.script.is_some() {
            scripts(&visible);
        }
        let mut steps = vec![];
        // A contagem de passos da cena pula os comandos
        let mut n = 0;
        for p in def["passes"].as_array().context(tr!("efeito sem passos", "effect has no passes"))? {
            let name = |k: &str| p[k].as_str().map(String::from);
            if p["command"].is_string() {
                if p["command"] == "copy" {
                    if let (Some(from), Some(to)) = (name("source"), name("target")) {
                        steps.push(Step::Copy { from, to });
                    }
                }
                continue;
            }
            let over = &o["passes"][n];
            n += 1;
            let mat = a.json(p["material"].as_str().context(tr!("passo sem material", "pass has no material"))?)?;
            let mat = &mat["passes"][0];
            let mut slots: BTreeMap<usize, Slot> = BTreeMap::new();
            for list in [&mat["textures"], &over["textures"]] {
                for (i, t) in list.as_array().into_iter().flatten().enumerate() {
                    let Some(t) = t.as_str().filter(|t| !t.is_empty()) else { continue };
                    let slot = if let Some(c) = composite_id(t) {
                        if c == own { Slot::Input } else { Slot::Composite(c) }
                    } else if t == "_rt_FullFrameBuffer" {
                        Slot::Backdrop
                    } else if t.starts_with("_rt_") || t.starts_with("_alias_") {
                        Slot::Named(t.into())
                    } else {
                        match tex.load(gl, a, t) {
                            Ok(t) => Slot::Tex(t),
                            Err(e) => {
                                log::debug!("{e:#}");
                                continue;
                            }
                        }
                    };
                    slots.insert(i, slot);
                }
            }
            for list in [&mat["usertextures"], &over["usertextures"]] {
                for (i, t) in list.as_array().into_iter().flatten().enumerate() {
                    let Some((name, system)) = user_texture(t) else { continue };
                    let t = if system { tex.system(name) } else { files(name).and_then(|f| tex.load_file(gl, &f).ok()) };
                    if let Some(t) = t {
                        slots.insert(i, Slot::Tex(t));
                    }
                }
            }
            for b in p["bind"].as_array().into_iter().flatten() {
                let i = b["index"].as_u64().unwrap_or(0) as usize;
                match b["name"].as_str() {
                    Some("previous") => slots.insert(i, Slot::Previous),
                    Some(n) => slots.insert(i, Slot::Named(n.into())),
                    None => None,
                };
            }
            slots.entry(0).or_insert(Slot::Previous);
            let mut combos = Combos::new();
            for list in [&mat["combos"], &over["combos"]] {
                for (k, v) in list.as_object().into_iter().flatten() {
                    combos.insert(k.to_uppercase(), num(v, 0.0) as i64);
                }
            }
            let name_ = mat["shader"].as_str().context(tr!("material sem shader", "material has no shader"))?;
            let bound: Vec<usize> = slots.keys().copied().collect();
            let shader = tex.shader(gl, a, name_, &combos, &bound)?;
            for (i, t) in &shader.textures {
                if !slots.contains_key(i) {
                    if t == "_rt_FullFrameBuffer" {
                        slots.insert(*i, Slot::Backdrop);
                    } else if let Ok(t) = tex.load(gl, a, t) {
                        slots.insert(*i, Slot::Tex(t));
                    }
                }
            }
            let mut values: BTreeMap<String, Dyn> = BTreeMap::new();
            for list in [&mat["constantshadervalues"], &over["constantshadervalues"]] {
                for (k, v) in list.as_object().into_iter().flatten() {
                    let uniform = shader.materials.get(k).or_else(|| {
                        shader.materials.iter().find(|(m, _)| m.eq_ignore_ascii_case(k)).map(|(_, u)| u)
                    });
                    if let Some(u) = uniform {
                        let d = Dyn::new(format!("e{id}.{n}.{k}"), v, Value::Null);
                        if d.script.is_some() {
                            scripts(&d);
                        }
                        values.insert(u.clone(), d);
                    }
                }
            }
            steps.push(Step::Draw {
                shader,
                slots,
                constants: values.into_iter().collect(),
                target: name("target"),
            });
        }
        let fbos = def["fbos"].as_array().into_iter().flatten();
        let fbos: Vec<(String, f32)> = fbos.filter_map(|f| Some((f["name"].as_str()?.to_string(), num(&f["scale"], 1.0).max(0.1)))).collect();
        let feedback = reads_old(&steps, &fbos);
        Ok(Self {
            id,
            name: o["name"].as_str().unwrap_or("").into(),
            visible,
            steps,
            fbos,
            targets: HashMap::new(),
            size: [0; 2],
            feedback,
        })
    }

    pub fn uses_audio(&self) -> bool {
        self.steps.iter().any(|s| matches!(s, Step::Draw { shader, .. } if shader.uniforms.iter().any(|u| u.0.contains("AudioSpectrum"))))
    }

    /// Se o resultado só depende da imagem de entrada e de valores fixos.
    pub fn fixed(&self) -> bool {
        const MOVING: [&str; 7] = ["g_Time", "g_Frame", "g_Daytime", "g_Pointer", "g_Parallax", "g_Audio", "g_Effect"];
        !self.visible.dynamic()
            && self.steps.iter().all(|s| match s {
                // Cópias entre buffers guardam quadros anteriores
                Step::Copy { .. } => false,
                Step::Draw { shader, slots, constants, .. } => {
                    shader.uniforms.iter().all(|u| !MOVING.iter().any(|m| u.0.starts_with(m)))
                        && constants.iter().all(|c| !c.1.dynamic())
                        && slots.values().all(|s| match s {
                            Slot::Tex(t) => t.still(),
                            Slot::Named(_) | Slot::Previous | Slot::Input => true,
                            Slot::Composite(_) | Slot::Backdrop => false,
                        })
                }
            })
    }

    /// Se o último passo pode ir direto para a cena, sem passar pelo alvo da camada.
    pub fn direct(&self) -> bool {
        match self.steps.last() {
            Some(Step::Draw { shader, target, .. }) => {
                shader.movable && target.as_ref().is_none_or(|t| !self.fbos.iter().any(|f| f.0 == *t))
            }
            _ => false,
        }
    }

    /// Se lê a cena desenhada até aqui.
    pub fn reads_scene(&self) -> bool {
        self.steps.iter().any(|s| matches!(s, Step::Draw { slots, .. } if slots.values().any(|s| matches!(s, Slot::Backdrop))))
    }

    /// Se acumula quadros anteriores e por isso não pode deixar de rodar.
    pub fn remembers(&self) -> bool {
        self.feedback
    }

    /// Outras camadas cujo resultado este efeito lê.
    pub fn composites(&self) -> Vec<i64> {
        self.steps
            .iter()
            .filter_map(|s| if let Step::Draw { slots, .. } = s { Some(slots.values()) } else { None })
            .flatten()
            .filter_map(|s| if let Slot::Composite(id) = s { Some(*id) } else { None })
            .collect()
    }

    pub fn run(&mut self, c: &Pass, layers: &mut Layers) -> Result<()> {
        let gl = &c.painter.gl;
        let base = layers.current().map(|t| [t.width, t.height]).context(tr!("camada sem alvo", "layer has no target"))?;
        if self.size != base {
            self.targets.clear();
            for (i, (name, scale)) in self.fbos.iter().enumerate() {
                let s = base.map(|v| ((v as f32 / scale) as u32).max(1));
                let t = if self.feedback { Rc::new(Target::new(gl, s[0], s[1])?) } else { c.pool.get(gl, s, i + 2)? };
                self.targets.insert(name.clone(), t);
            }
            self.size = base;
        }
        let input = layers.current().unwrap().id;
        for (n, step) in self.steps.iter().enumerate() {
            let onto = c.onto.filter(|_| n + 1 == self.steps.len());
            let (shader, slots, constants, target) = match step {
                Step::Copy { from, to } => {
                    let (Some(a), Some(b)) = (self.targets.get(from), self.targets.get(to)) else { continue };
                    let r = |t: &Target| (t.tex.width as i32, t.tex.height as i32);
                    let ((aw, ah), (bw, bh)) = (r(a), r(b));
                    unsafe {
                        gl.disable(glow::BLEND);
                        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(a.fbo));
                        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(b.fbo));
                        gl.blit_framebuffer(0, 0, aw, ah, 0, 0, bw, bh, glow::COLOR_BUFFER_BIT, glow::LINEAR);
                    }
                    continue;
                }
                Step::Draw { shader, slots, constants, target } => (shader, slots, constants, target),
            };
            let named = target.as_ref().and_then(|t| self.targets.get(t));
            let next = 1 - layers.cur;
            let out = match named {
                Some(t) => &**t,
                None => &*layers.targets.as_ref().unwrap()[next],
            };
            match onto {
                Some(o) => {
                    c.painter.next(o.fbo, c.screen[0], c.screen[1]);
                    if o.adds { additive(gl) } else { translucent(gl) }
                }
                None => c.painter.next(out.fbo, out.tex.width, out.tex.height),
            }
            let prog = &shader.program;
            prog.bind();
            let mut res: [Option<[f32; 4]>; 8] = [None; 8];
            let of = |w: u32, h: u32| [w as f32, h as f32, w as f32, h as f32];
            for (i, s) in slots.iter().filter(|(i, _)| **i < 8) {
                let (id, r) = match s {
                    Slot::Tex(t) => (t.at(c.time), t.resolution()),
                    Slot::Named(n) => match self.targets.get(n) {
                        Some(t) => (t.tex.id, of(t.tex.width, t.tex.height)),
                        None => (input, of(base[0], base[1])),
                    },
                    Slot::Previous => (layers.current().unwrap().id, of(base[0], base[1])),
                    Slot::Input => (input, of(base[0], base[1])),
                    Slot::Composite(id) => match c.textures.composites.borrow().get(id) {
                        Some((t, s)) => (*t, of(s[0], s[1])),
                        None => (input, of(base[0], base[1])),
                    },
                    Slot::Backdrop => (c.copy.id, of(c.copy.width, c.copy.height)),
                };
                c.batch.bind(*i as u32, id);
                res[*i] = Some(r);
            }
            self.uniforms(c, shader, constants, &res, [out.tex.width, out.tex.height], onto.is_some());
            // Sem matriz, o shader usa a posição direto em coordenadas de tela.
            let area = if shader.uniforms.iter().any(|u| u.0.contains("ProjectionMatrix")) { c.size } else { [2.0, -2.0] };
            c.batch.whole(area, prog.attrib("a_Position"), prog.attrib("a_TexCoord"));
            unsafe { gl.active_texture(glow::TEXTURE0) };
            if named.is_none() && onto.is_none() {
                layers.cur = next;
                layers.cached = false;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn uniforms(&self, c: &Pass, s: &Shader, constants: &[(String, Dyn)], res: &[Option<[f32; 4]>; 8], out: [u32; 2], direct: bool) {
        let p = &s.program;
        let flat = if direct { *c.mvp } else { layer_projection(c.size) };
        for (full, ty, count) in &s.uniforms {
            let name = full.split('[').next().unwrap_or(full);
            let mat = |m: Mat4| p.set_mat4(name, &m.to_cols_array());
            let val: Vec<f32> = match name {
                "g_ModelViewProjectionMatrix" => { mat(flat); continue }
                "g_ModelViewProjectionMatrixInverse" => { mat(flat.inverse()); continue }
                "g_EffectModelViewProjectionMatrix" | "g_EffectTextureProjectionMatrix" => { mat(*c.mvp); continue }
                "g_EffectModelViewProjectionMatrixInverse" | "g_EffectTextureProjectionMatrixInverse" => { mat(c.mvp.inverse()); continue }
                "g_ModelMatrix" | "g_ViewProjectionMatrix" => { mat(Mat4::IDENTITY); continue }
                "g_Time" => vec![c.shader_time],
                "g_Frametime" | "g_FrameTime" => vec![c.dt],
                "g_Daytime" => vec![chrono::Timelike::num_seconds_from_midnight(&chrono::Local::now()) as f32 / 86400.0],
                "g_PointerPosition" | "g_PointerPositionLast" => vec![c.pointer[0], 1.0 - c.pointer[1]],
                "g_ParallaxPosition" => vec![c.parallax[0] + 0.5, 0.5 - c.parallax[1]],
                "g_TexelSize" => vec![1.0 / out[0] as f32, 1.0 / out[1] as f32],
                "g_TexelSizeHalf" => vec![0.5 / out[0] as f32, 0.5 / out[1] as f32],
                "g_Screen" => vec![c.screen[0] as f32, c.screen[1] as f32, c.screen[0] as f32 / c.screen[1] as f32],
                "g_Color" | "g_Color4" => vec![1.0; 4],
                "g_Alpha" | "g_UserAlpha" | "g_Brightness" | "g_TextureReductionScale" => vec![1.0],
                "g_AudioSpectrum16Left" | "g_AudioSpectrum16Right" => c.env.bands::<16>().to_vec(),
                "g_AudioSpectrum32Left" | "g_AudioSpectrum32Right" => c.env.bands::<32>().to_vec(),
                "g_AudioSpectrum64Left" | "g_AudioSpectrum64Right" => c.env.bands::<64>().to_vec(),
                n => {
                    if let Some(rest) = n.strip_prefix("g_Texture") {
                        if let Ok(i) = rest.parse::<i32>() {
                            p.set_int(n, i);
                            continue;
                        }
                        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                        let i: usize = digits.parse().unwrap_or(9);
                        let r = res.get(i).copied().flatten().unwrap_or([1.0; 4]);
                        match &rest[digits.len()..] {
                            "Resolution" => r.to_vec(),
                            "Texel" => vec![1.0 / r[0], 1.0 / r[1]],
                            "Rotation" => vec![1.0, 0.0, 0.0, 1.0],
                            _ => vec![0.0; 4],
                        }
                    } else {
                        let own = constants.iter().find(|(k, _)| k == n).map(|(_, d)| d.nums(c.env));
                        match own.filter(|v| !v.is_empty()).or_else(|| s.defaults.get(n).cloned()) {
                            Some(v) => v,
                            // O programa é compartilhado: não pode sobrar valor de outro efeito
                            None => vec![0.0],
                        }
                    }
                }
            };
            let size = match *ty {
                glow::FLOAT_VEC2 => 2,
                glow::FLOAT_VEC3 => 3,
                glow::FLOAT_VEC4 => 4,
                glow::FLOAT => 1,
                glow::INT | glow::BOOL => {
                    p.set_int(name, val[0] as i32);
                    continue;
                }
                _ => continue,
            };
            if *count > 1 && size == 1 {
                p.set_floats(name, &val[..val.len().min(*count as usize)]);
                continue;
            }
            // Um número sozinho vale para todas as componentes
            let fill = if val.len() == 1 { val[0] } else { 0.0 };
            let v: Vec<f32> = (0..size).map(|i| val.get(i).copied().unwrap_or(fill)).collect();
            p.set(name, &v);
        }
    }
}
