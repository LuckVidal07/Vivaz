//! Cenas em camadas: imagens com paralaxe, partículas, shaders e relógio.

use crate::lang::{tr, trf};
use super::{
    effects::{Chain, EffectUse, Library},
    shader::{AudioTexture, Pass},
    Content, Frame,
};
use crate::{
    config::{Fit, Props},
    gfx::{fit_size, Blend, Gl, Painter, Program, Quad, Texture},
    manifest::{parse_color, PropValue, Wallpaper},
};
use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use anyhow::{bail, Context, Result};
use glow::HasContext;
use serde::Deserialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
};

/// Deslocamento máximo da paralaxe, em fração da altura da tela, para `parallax = 1`.
const PARALLAX_REACH: f32 = 0.05;

#[derive(Clone, Debug, Deserialize)]
struct LayerDef {
    #[serde(flatten)]
    kind: LayerKind,
    /// 0 = parado, 1 = plano mais próximo; negativo inverte
    #[serde(default)]
    parallax: f32,
    #[serde(default = "one")]
    opacity: f32,
    #[serde(default)]
    blend: Blend,
    #[serde(default = "yes")]
    visible: bool,
    /// Quanto o grave da música amplia a camada
    #[serde(default)]
    bass_scale: f32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum LayerKind {
    Image(ImageDef),
    Particles(ParticlesDef),
    Shader { file: PathBuf, #[serde(default)] channels: Vec<String> },
    Clock(ClockDef),
    /// Aplica efeitos a tudo o que está abaixo
    Adjust {
        #[serde(default)]
        effects: Vec<EffectUse>,
    },
}

#[derive(Clone, Debug, Deserialize)]
struct ImageDef {
    file: PathBuf,
    /// Altura em fração da tela; sem ela, a imagem cobre a tela inteira
    height: Option<f32>,
    #[serde(default = "center")]
    position: [f32; 2],
    #[serde(default = "white")]
    color: String,
    /// Rolagem contínua, em larguras/alturas de imagem por segundo
    #[serde(default)]
    scroll: [f32; 2],
    /// Balanço: amplitude em graus e período em segundos
    #[serde(default)]
    sway: [f32; 2],
    /// Flutuação: amplitude em fração da tela e período em segundos
    #[serde(default)]
    bob: [f32; 2],
    /// Rotação em graus por segundo
    #[serde(default)]
    spin: f32,
    #[serde(default)]
    effects: Vec<EffectUse>,
}

#[derive(Clone, Debug, Deserialize)]
struct ParticlesDef {
    #[serde(deserialize_with = "count")]
    count: u32,
    sprite: Option<PathBuf>,
    #[serde(default = "white")]
    color: String,
    /// Região onde nascem: x0, y0, x1, y1 em fração da tela
    #[serde(default = "full")]
    area: [f32; 4],
    /// Velocidade em alturas de tela por segundo
    #[serde(default)]
    velocity: [f32; 2],
    /// Variação aleatória da velocidade
    #[serde(default)]
    spread: f32,
    #[serde(default)]
    turbulence: f32,
    /// Diâmetro mínimo e máximo, em fração da altura
    #[serde(default = "sizes")]
    size: [f32; 2],
    #[serde(default = "lives")]
    life: [f32; 2],
    #[serde(default)]
    twinkle: f32,
    /// Alongamento vertical (chuva)
    #[serde(default = "one")]
    stretch: f32,
}

#[derive(Clone, Debug, Deserialize)]
struct ClockDef {
    /// Formato strftime, ex.: "%H:%M"
    #[serde(default = "hm")]
    format: String,
    #[serde(default)]
    font: Option<String>,
    #[serde(default = "tenth")]
    height: f32,
    #[serde(default = "center")]
    position: [f32; 2],
    #[serde(default = "white")]
    color: String,
}

/// Aceita também número decimal, pois propriedades numéricas são sempre `float`.
fn count<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Ok(f64::deserialize(d)?.round().max(0.0) as u32)
}
fn one() -> f32 {
    1.0
}
fn yes() -> bool {
    true
}
fn tenth() -> f32 {
    0.1
}
fn center() -> [f32; 2] {
    [0.5, 0.5]
}
fn full() -> [f32; 4] {
    [0.0, 0.0, 1.0, 1.0]
}
fn sizes() -> [f32; 2] {
    [0.004, 0.01]
}
fn lives() -> [f32; 2] {
    [4.0, 8.0]
}
fn white() -> String {
    "#ffffff".into()
}
fn hm() -> String {
    "%H:%M".into()
}

/// Troca textos "$nome" pelo valor da propriedade correspondente.
fn substitute(v: &toml::Value, props: &Props) -> Result<toml::Value> {
    use toml::Value as V;
    Ok(match v {
        V::String(s) => match s.strip_prefix('$') {
            Some(name) => match props.get(name) {
                Some(PropValue::Number(n)) => V::Float(*n),
                Some(PropValue::Bool(b)) => V::Boolean(*b),
                Some(PropValue::Text(t)) => V::String(t.clone()),
                None => bail!(trf!("a cena usa a propriedade \"{name}\", que não existe", "the scene uses the property \"{name}\", which does not exist")),
            },
            None => v.clone(),
        },
        V::Array(a) => V::Array(a.iter().map(|x| substitute(x, props)).collect::<Result<_>>()?),
        V::Table(t) => V::Table(t.iter().map(|(k, x)| Ok((k.clone(), substitute(x, props)?))).collect::<Result<_>>()?),
        _ => v.clone(),
    })
}

#[derive(Clone, Copy)]
struct Particle {
    pos: [f32; 2],
    vel: [f32; 2],
    size: f32,
    age: f32,
    life: f32,
    phase: f32,
}

enum State {
    Image(Rc<Texture>, Chain),
    Adjust(Option<Texture>, Chain),
    Particles { list: Vec<Particle>, sprite: Option<Rc<Texture>> },
    Shader(Pass, PathBuf),
    Clock { font: Box<FontVec>, text: String, px: u32, tex: Option<Texture> },
}

struct SceneLayer {
    def: LayerDef,
    state: State,
}

pub struct Scene {
    gl: Gl,
    wallpaper: Wallpaper,
    props: Props,
    layers: Vec<SceneLayer>,
    textures: HashMap<PathBuf, Rc<Texture>>,
    library: Library,
    particles: ParticleRenderer,
    audio: AudioTexture,
    mouse: [f32; 2],
}

impl Scene {
    pub fn new(gl: &Gl, w: &Wallpaper, props: &Props) -> Result<Self> {
        let mut s = Self {
            gl: gl.clone(),
            wallpaper: w.clone(),
            props: props.clone(),
            layers: vec![],
            textures: HashMap::new(),
            library: Library::new(gl)?,
            particles: ParticleRenderer::new(gl)?,
            audio: AudioTexture::new(gl)?,
            mouse: [0.0; 2],
        };
        s.rebuild()?;
        Ok(s)
    }

    /// Recria as camadas com as propriedades atuais, reaproveitando texturas e partículas.
    fn rebuild(&mut self) -> Result<()> {
        let mut old: Vec<Option<State>> = std::mem::take(&mut self.layers).into_iter().map(|l| Some(l.state)).collect();
        let sources = self.wallpaper.manifest.layers.clone();
        if sources.is_empty() {
            bail!(tr!("a cena não tem camadas ([[layers]])", "the scene has no layers ([[layers]])"));
        }
        for (i, src) in sources.iter().enumerate() {
            let ctx = || trf!("na camada {}", "in layer {}", i + 1);
            let def: LayerDef = substitute(src, &self.props)?.try_into().with_context(ctx)?;
            let prev = old.get_mut(i).and_then(Option::take);
            let state = self.build(&def, prev).with_context(ctx)?;
            self.layers.push(SceneLayer { def, state });
        }
        Ok(())
    }

    fn build(&mut self, def: &LayerDef, prev: Option<State>) -> Result<State> {
        Ok(match (&def.kind, prev) {
            (LayerKind::Image(d), _) => {
                check_color(&d.color)?;
                let t = self.texture(&d.file)?;
                if d.scroll != [0.0; 2] {
                    t.set_repeat();
                }
                self.prepare(&d.effects)?;
                State::Image(t, Chain::default())
            }
            (LayerKind::Particles(d), prev) => {
                check_color(&d.color)?;
                if d.count > 20_000 {
                    bail!(tr!("no máximo 20000 partículas por camada", "at most 20000 particles per layer"));
                }
                let mut list = match prev {
                    Some(State::Particles { list, .. }) => list,
                    _ => vec![],
                };
                list.truncate(d.count as usize);
                while list.len() < d.count as usize {
                    let mut p = spawn(d);
                    p.age = fastrand::f32() * p.life; // começa com a cena já povoada
                    list.push(p);
                }
                let sprite = d.sprite.as_ref().map(|s| self.texture(s)).transpose()?;
                State::Particles { list, sprite }
            }
            (LayerKind::Shader { file, .. }, Some(State::Shader(p, f))) if f == *file => State::Shader(p, f),
            (LayerKind::Shader { file, channels }, _) => {
                State::Shader(Pass::load(&self.gl, &self.wallpaper, file, channels, 0, true)?, file.clone())
            }
            (LayerKind::Adjust { effects }, _) => {
                self.prepare(effects)?;
                State::Adjust(None, Chain::default())
            }
            (LayerKind::Clock(d), prev) => {
                check_color(&d.color)?;
                if chrono::format::StrftimeItems::new(&d.format).any(|i| i == chrono::format::Item::Error) {
                    bail!(trf!("formato de relógio inválido: {}", "invalid clock format: {}", d.format));
                }
                match prev {
                    Some(State::Clock { font, .. }) => State::Clock { font, text: String::new(), px: 0, tex: None },
                    _ => {
                        let font = Box::new(self.load_font(d.font.as_deref())?);
                        State::Clock { font, text: String::new(), px: 0, tex: None }
                    }
                }
            }
        })
    }

    fn prepare(&mut self, effects: &[EffectUse]) -> Result<()> {
        for e in effects {
            self.library.prepare(&e.kind)?;
            if let Some(m) = &e.mask {
                self.texture(m)?;
            }
        }
        Ok(())
    }

    /// Troca a cena inteira, reaproveitando o que já está na GPU. Usado pelo editor.
    pub fn replace(&mut self, w: &Wallpaper, props: &Props) -> Result<()> {
        self.wallpaper = w.clone();
        self.props = props.clone();
        self.rebuild()
    }

    fn texture(&mut self, file: &Path) -> Result<Rc<Texture>> {
        if let Some(t) = self.textures.get(file) {
            return Ok(t.clone());
        }
        let t = Rc::new(Texture::from_file(&self.gl, &self.wallpaper.resolve(file)?)?);
        self.textures.insert(file.into(), t.clone());
        Ok(t)
    }

    /// Fonte dentro da pasta do wallpaper ou família instalada no sistema.
    fn load_font(&self, name: Option<&str>) -> Result<FontVec> {
        if let Some(n) = name.filter(|n| n.ends_with(".ttf") || n.ends_with(".otf")) {
            let data = std::fs::read(self.wallpaper.resolve(Path::new(n))?)?;
            return FontVec::try_from_vec(data).context(tr!("fonte inválida", "invalid font"));
        }
        system_font(name)
    }
}

pub fn system_font(name: Option<&str>) -> Result<FontVec> {
    let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let mut families: Vec<fontdb::Family> = name.map(fontdb::Family::Name).into_iter().collect();
        families.extend(["Inter", "Noto Sans", "Cantarell", "Ubuntu", "DejaVu Sans"].map(fontdb::Family::Name));
        families.push(fontdb::Family::SansSerif);
        let id = db
            .query(&fontdb::Query { families: &families, ..Default::default() })
            .or_else(|| db.faces().next().map(|f| f.id))
            .context(tr!("nenhuma fonte instalada para o relógio", "no font installed for the clock"))?;
        db.with_face_data(id, |data, index| FontVec::try_from_vec_and_index(data.to_vec(), index))
            .context(tr!("não foi possível ler a fonte", "could not read the font"))?
            .context(tr!("fonte inválida", "invalid font"))
}

fn effects_of(k: &LayerKind) -> &[EffectUse] {
    match k {
        LayerKind::Image(ImageDef { effects, .. }) | LayerKind::Adjust { effects } => effects,
        _ => &[],
    }
}

fn check_color(c: &str) -> Result<()> {
    parse_color(c).map(|_| ()).with_context(|| trf!("cor inválida: {c}", "invalid color: {c}"))
}

fn tint(color: &str, a: f32) -> [f32; 4] {
    let [r, g, b] = parse_color(color).unwrap_or([1.0; 3]);
    [r * a, g * a, b * a, a]
}

fn wave(p: [f32; 2], t: f64) -> f32 {
    if p[1] <= 0.0 {
        return 0.0;
    }
    p[0] * (t / p[1] as f64 * std::f64::consts::TAU).sin() as f32
}

impl Content for Scene {
    fn pending(&self) -> bool {
        true
    }

    fn wants_audio(&self) -> bool {
        self.layers.iter().any(|l| {
            l.def.visible && (l.def.bass_scale != 0.0 || matches!(&l.state, State::Shader(p, _) if p.uses_audio()) || effects_of(&l.def.kind).iter().any(EffectUse::wants_audio))
        })
    }

    fn set_props(&mut self, props: &Props) -> Result<()> {
        self.props = props.clone();
        self.rebuild()
    }

    fn draw(&mut self, p: &Painter, f: &Frame) -> Result<()> {
        let screen = f.screen();
        let [w, h] = screen;
        // Suaviza o mouse para a paralaxe deslizar em vez de saltar.
        let k = 1.0 - (-f.dt * 4.0).exp();
        for i in 0..2 {
            self.mouse[i] += ((f.pointer[i] - 0.5) * 2.0 - self.mouse[i]) * k;
        }
        if self.wants_audio() {
            self.audio.update(f.audio);
        }
        p.begin(f.fbo, f.size[0], f.size[1]);
        p.clear();
        for layer in &mut self.layers {
            let d = &layer.def;
            if !d.visible {
                continue;
            }
            let shift = [
                -self.mouse[0] * d.parallax * PARALLAX_REACH * h,
                -self.mouse[1] * d.parallax * PARALLAX_REACH * h,
            ];
            let grow = 1.0 + d.bass_scale * f.audio.bass;
            match (&d.kind, &mut layer.state) {
                (LayerKind::Image(i), State::Image(tex, chain)) => {
                    let ts = [tex.width as f32, tex.height as f32];
                    let (size, base) = match i.height {
                        Some(k) => ([k * h * ts[0] / ts[1], k * h], [i.position[0] * w, i.position[1] * h]),
                        None => {
                            // Folga nas bordas para a paralaxe e a flutuação não revelarem o fundo.
                            let margin = (d.parallax.abs() * PARALLAX_REACH + i.bob[0].abs()) * h;
                            (fit_size(ts, [w + margin * 2.0, h + margin * 2.0], Fit::Cover), [w / 2.0, h / 2.0])
                        }
                    };
                    let wrap = |s: f32| (s as f64 * f.time).rem_euclid(1.0) as f32;
                    let active: Vec<&EffectUse> = i.effects.iter().filter(|e| e.visible).collect();
                    let mut out: &Texture = tex;
                    if !active.is_empty() {
                        // Não processa mais pixels do que os que aparecem
                        let k = (size[1] / ts[1]).min(1.0);
                        chain.begin(p, tex, [(ts[0] * k) as u32, (ts[1] * k) as u32], false)?;
                        for e in active {
                            let mask = e.mask.as_ref().and_then(|m| self.textures.get(m));
                            chain.run(p, &self.library, e, mask.map(|t| &**t), f.shader_time, f.audio.bass);
                        }
                        out = chain.result();
                        if i.scroll != [0.0; 2] {
                            out.set_repeat();
                        }
                        p.begin(f.fbo, f.size[0], f.size[1]);
                    }
                    let degrees = wave(i.sway, f.time) + (i.spin as f64 * f.time % 360.0) as f32;
                    p.draw(
                        out,
                        screen,
                        &Quad {
                            center: [base[0] + shift[0], base[1] + shift[1] + wave(i.bob, f.time) * h],
                            size: size.map(|s| s * grow),
                            angle: degrees.to_radians(),
                            uv: [wrap(i.scroll[0]), wrap(i.scroll[1]), 1.0, 1.0],
                            tint: tint(&i.color, d.opacity),
                            blend: d.blend,
                        },
                    );
                }
                (LayerKind::Particles(def), State::Particles { list, sprite }) => {
                    let aspect = w / h;
                    for q in list.iter_mut() {
                        step(q, def, f.dt, f.time as f32, aspect);
                    }
                    p.blend(d.blend);
                    self.particles.draw(list, def, sprite.as_deref(), screen, shift, d.opacity, grow);
                }
                (LayerKind::Shader { .. }, State::Shader(pass, _)) => {
                    p.blend(d.blend);
                    pass.run(p, f, f.size, &self.props, &self.audio, &[]);
                }
                (LayerKind::Adjust { effects }, State::Adjust(copy, chain)) => {
                    if !effects.iter().any(|e| e.visible) {
                        continue;
                    }
                    if copy.as_ref().map(|t| [t.width, t.height]) != Some(f.size) {
                        *copy = Some(Texture::new(&self.gl, f.size[0], f.size[1], None)?);
                    }
                    let copy = copy.as_ref().unwrap();
                    unsafe {
                        self.gl.active_texture(glow::TEXTURE0);
                        self.gl.bind_texture(glow::TEXTURE_2D, Some(copy.id));
                        self.gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, 0, 0, f.size[0] as i32, f.size[1] as i32);
                    }
                    chain.begin(p, copy, f.size, true)?;
                    for e in effects.iter().filter(|e| e.visible) {
                        let mask = e.mask.as_ref().and_then(|m| self.textures.get(m));
                        chain.run(p, &self.library, e, mask.map(|t| &**t), f.shader_time, f.audio.bass);
                    }
                    p.begin(f.fbo, f.size[0], f.size[1]);
                    p.draw(
                        chain.result(),
                        screen,
                        &Quad {
                            center: [w / 2.0, h / 2.0],
                            size: screen,
                            angle: 0.0,
                            uv: [0.0, 0.0, 1.0, 1.0],
                            tint: [d.opacity; 4],
                            blend: d.blend,
                        },
                    );
                }
                (LayerKind::Clock(c), State::Clock { font, text, px, tex }) => {
                    let now = chrono::Local::now().format(&c.format).to_string();
                    let want = (c.height * h).round().clamp(4.0, 2000.0) as u32;
                    if *text != now || *px != want || tex.is_none() {
                        *tex = Some(render_text(&self.gl, font, &now, want as f32)?);
                        (*text, *px) = (now, want);
                    }
                    let t = tex.as_ref().unwrap();
                    p.draw(
                        t,
                        screen,
                        &Quad {
                            center: [c.position[0] * w + shift[0], c.position[1] * h + shift[1]],
                            size: [t.width as f32 * grow, t.height as f32 * grow],
                            angle: 0.0,
                            uv: [0.0, 0.0, 1.0, 1.0],
                            tint: tint(&c.color, d.opacity),
                            blend: d.blend,
                        },
                    );
                }
                _ => unreachable!("o estado é criado a partir da própria definição"),
            }
        }
        Ok(())
    }
}

fn range(r: [f32; 2]) -> f32 {
    r[0] + (r[1] - r[0]) * fastrand::f32()
}

fn spawn(d: &ParticlesDef) -> Particle {
    let a = fastrand::f32() * std::f32::consts::TAU;
    let s = fastrand::f32() * d.spread;
    Particle {
        pos: [range([d.area[0], d.area[2]]), range([d.area[1], d.area[3]])],
        vel: [d.velocity[0] + a.cos() * s, d.velocity[1] + a.sin() * s],
        size: range(d.size),
        age: 0.0,
        life: range(d.life).max(0.05),
        phase: fastrand::f32() * std::f32::consts::TAU,
    }
}

fn step(p: &mut Particle, d: &ParticlesDef, dt: f32, t: f32, aspect: f32) {
    p.age += dt;
    if p.age >= p.life {
        *p = spawn(d);
        return;
    }
    let turb = d.turbulence;
    let vx = p.vel[0] + (t * 0.7 + p.phase + p.pos[1] * 6.0).sin() * turb;
    let vy = p.vel[1] + (t * 0.5 + p.phase * 1.7 + p.pos[0] * 6.0).cos() * turb;
    p.pos[0] += vx * dt / aspect;
    p.pos[1] += vy * dt;
}

const PARTICLE_VERT: &str = "#version 300 es
precision highp float;
layout(location = 0) in vec4 aPos; // x, y, diâmetro, alfa
uniform vec2 uScreen;
uniform vec2 uShift;
uniform float uStretch;
out vec2 vUv;
out float vAlpha;
void main() {
    vec2 c = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    vec2 p = aPos.xy + uShift + (c - 0.5) * vec2(1.0, uStretch) * aPos.z;
    gl_Position = vec4(p.x / uScreen.x * 2.0 - 1.0, 1.0 - p.y / uScreen.y * 2.0, 0.0, 1.0);
    vUv = c;
    vAlpha = aPos.w;
}";

const PARTICLE_FRAG: &str = "#version 300 es
precision highp float;
uniform sampler2D uTex;
uniform bool uSprite;
uniform vec3 uColor;
in vec2 vUv;
in float vAlpha;
out vec4 color;
void main() {
    if (uSprite) {
        color = texture(uTex, vUv) * vec4(uColor, 1.0) * vAlpha;
    } else {
        float r = length(vUv - 0.5) * 2.0;
        float a = pow(max(1.0 - r, 0.0), 1.8) * vAlpha;
        color = vec4(uColor * a, a);
    }
}";

struct ParticleRenderer {
    gl: Gl,
    program: Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
}

impl ParticleRenderer {
    fn new(gl: &Gl) -> Result<Self> {
        let program = Program::new(gl, PARTICLE_VERT, PARTICLE_FRAG)?;
        unsafe {
            let vao = gl.create_vertex_array().map_err(anyhow::Error::msg)?;
            let vbo = gl.create_buffer().map_err(anyhow::Error::msg)?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 4, glow::FLOAT, false, 16, 0);
            gl.vertex_attrib_divisor(0, 1);
            gl.bind_vertex_array(None);
            Ok(Self { gl: gl.clone(), program, vao, vbo })
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        list: &[Particle],
        d: &ParticlesDef,
        sprite: Option<&Texture>,
        screen: [f32; 2],
        shift: [f32; 2],
        opacity: f32,
        grow: f32,
    ) {
        if list.is_empty() {
            return;
        }
        let data: Vec<u8> = list
            .iter()
            .flat_map(|p| {
                let t = p.age / p.life;
                // Surge e desaparece suavemente
                let fade = (t * 6.0).min((1.0 - t) * 4.0).clamp(0.0, 1.0);
                let tw = 1.0 - d.twinkle * (0.5 + 0.5 * (p.age * 3.0 + p.phase).sin());
                [p.pos[0] * screen[0], p.pos[1] * screen[1], p.size * screen[1] * grow, fade * tw * opacity]
            })
            .flat_map(f32::to_ne_bytes)
            .collect();
        let gl = &self.gl;
        self.program.bind();
        self.program.set("uScreen", &screen);
        self.program.set("uShift", &shift);
        self.program.set("uStretch", &[d.stretch]);
        self.program.set("uColor", &parse_color(&d.color).unwrap_or([1.0; 3]));
        self.program.set_int("uSprite", sprite.is_some() as i32);
        self.program.set_int("uTex", 0);
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, sprite.map(|t| t.id));
            gl.bind_vertex_array(Some(self.vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &data, glow::STREAM_DRAW);
            gl.draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, list.len() as i32);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
        }
    }
}

impl Drop for ParticleRenderer {
    fn drop(&mut self) {
        unsafe {
            self.gl.delete_vertex_array(self.vao);
            self.gl.delete_buffer(self.vbo);
        }
    }
}

fn render_text(gl: &Gl, font: &FontVec, text: &str, px: f32) -> Result<Texture> {
    let f = font.as_scaled(PxScale::from(px));
    let (mut x, mut prev) = (0.0, None);
    let mut glyphs = Vec::new();
    for ch in text.chars() {
        let id = f.glyph_id(ch);
        if let Some(p) = prev {
            x += f.kern(p, id);
        }
        glyphs.push(id.with_scale_and_position(px, ab_glyph::point(x + 1.0, f.ascent() + 1.0)));
        x += f.h_advance(id);
        prev = Some(id);
    }
    let (w, h) = ((x.ceil() as u32 + 2).max(1), (f.height().ceil() as u32 + 2).max(1));
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    for g in glyphs {
        let Some(o) = font.outline_glyph(g) else { continue };
        let b = o.px_bounds();
        o.draw(|gx, gy, c| {
            let (px, py) = (gx as i32 + b.min.x as i32, gy as i32 + b.min.y as i32);
            if px >= 0 && py >= 0 && (px as u32) < w && (py as u32) < h {
                let i = (py as usize * w as usize + px as usize) * 4;
                let v = (c * 255.0) as u8;
                for p in &mut buf[i..i + 4] {
                    *p = (*p).max(v); // branco pré-multiplicado
                }
            }
        });
    }
    Texture::new(gl, w, h, Some(&buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitutes_props_and_parses() {
        let v: toml::Value =
            toml::from_str("type='particles'\ncount=3\ncolor='$cor'\nopacity='$op'").unwrap();
        let props = Props::from([
            ("cor".to_string(), PropValue::Text("#00ff00".into())),
            ("op".to_string(), PropValue::Number(0.5)),
        ]);
        let d: LayerDef = substitute(&v, &props).unwrap().try_into().unwrap();
        assert_eq!(d.opacity, 0.5);
        assert!(matches!(d.kind, LayerKind::Particles(p) if p.color == "#00ff00"));
        assert!(substitute(&v, &Props::new()).is_err());
    }
}
