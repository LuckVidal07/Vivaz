//! Reproduz wallpapers de cena do Wallpaper Engine.
//!
//! O formato não é documentado oficialmente. Um recurso desconhecido desliga só o objeto
//! ou efeito que o usa, com um aviso no log, em vez de impedir a cena inteira.

pub mod assets;
mod hlsl;
mod particles;
mod puppet;
mod render;
mod script;
mod shader;
mod tex;
mod value;

use crate::lang::tr;
use super::{Content, Frame};
use crate::{
    config::Props,
    content::video::Sound,
    gfx::{Multisampled, egl::Egl, fit_size, Gl, Painter, Target},
    library,
    manifest::{parse_color, PropKind, PropValue, Wallpaper},
    media::{Info, Watcher},
    wake::Waker,
};
use anyhow::{Context, Result};
use assets::{num, nums, vec3, Assets};
use glam::{EulerRot, Mat4, Quat, Vec3};
use glow::HasContext;
use render::{Batch, Effect, Layers, Material, TexRef, Textures};
use script::{Script, Scripts};
use serde_json::{json, Map, Value};
use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
};
use value::{Anim, Dyn, Env};

/// Converte as propriedades para o formato que scripts e páginas esperam.
pub fn export_props(p: &Props) -> Map<String, Value> {
    p.iter()
        .map(|(k, v)| {
            let v = match v {
                PropValue::Bool(b) => json!(b),
                PropValue::Number(n) => json!(n),
                PropValue::Text(t) => match parse_color(t) {
                    Some([r, g, b]) => json!(format!("{r:.5} {g:.5} {b:.5}")),
                    None => json!(t),
                },
            };
            (k.clone(), v)
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Texture,
    Solid,
    /// Nada: o próprio efeito desenha a forma
    Shape,
    /// Usa o que já foi desenhado atrás da camada
    Backdrop,
    Text,
}

struct ImageObj {
    source: Source,
    tex: Option<TexRef>,
    effects: Vec<Effect>,
    layers: Layers,
    puppet: Option<(puppet::Puppet, Vec<puppet::Play>)>,
    blend: i32,
    text: Option<TextObj>,
    fullscreen: bool,
    /// Material iluminado, com o mapa de relevo se houver
    lit: Option<Option<TexRef>>,
}

struct TextObj {
    text: Dyn,
    points: Dyn,
    font: Rc<ab_glyph::FontVec>,
    align: [f32; 2],
    max_width: f32,
    pad: f32,
    shown: (String, f32),
}

struct ParticleObj {
    system: particles::System,
    def: Value,
    material: Option<Material>,
    overrides: Value,
    offset: Mat4,
    warmed: bool,
    /// Sistemas disparados pelas partículas deste
    children: Vec<(particles::Trigger, f32, ParticleObj)>,
}

struct SoundObj {
    files: Vec<String>,
    volume: Dyn,
    looped: bool,
    /// Tocado por script ou desde o início
    playing: bool,
    /// No modo aleatório: pausa entre sons e quando tocar o próximo
    random: Option<([f32; 2], f64)>,
    player: Option<Rc<Sound>>,
}

enum Kind {
    Group,
    Image(Box<ImageObj>),
    Particles(Vec<ParticleObj>),
    Sound(SoundObj),
    Light { intensity: Dyn, radius: Dyn },
}

struct Object {
    id: i64,
    parent: i64,
    /// Ponto do esqueleto do pai onde o objeto fica preso
    attachment: Option<String>,
    name: String,
    origin: Dyn,
    scale: Dyn,
    angles: Dyn,
    visible: Dyn,
    alpha: Dyn,
    color: Dyn,
    brightness: Dyn,
    parallax: [f32; 2],
    size: [f32; 2],
    shift: [f32; 2],
    kind: Kind,
}

pub struct WeScene {
    assets: Assets,
    root: String,
    textures: Textures,
    batch: Batch,
    objects: Vec<Object>,
    /// Posição de cada objeto por identidade, para achar pais sem percorrer a lista
    index: HashMap<i64, usize>,
    env: Env,
    scripts: Option<Scripts>,
    size: [f32; 2],
    /// Fração visível da cena em cada eixo
    seen: [f32; 2],
    ambient: [f32; 3],
    clear: [f32; 3],
    parallax: Option<[f32; 3]>,
    bloom: Option<[f32; 2]>,
    mouse: [f32; 2],
    /// Ausente quando a cena vai direto para a tela, em `out`
    scene: Option<Target>,
    out: Option<glow::Framebuffer>,
    px: [u32; 2],
    copy: Option<Target>,
    /// Onde as camadas são desenhadas quando há bordas a suavizar
    multi: Option<Multisampled>,
    /// Alguma camada tem borda inclinada ou malha
    edges: bool,
    /// A GPU recusou o alvo com várias amostras
    jagged: bool,
    pool: render::Pool,
    glow: Option<[Target; 2]>,
    /// Camadas cujo resultado outra camada usa como textura
    referenced: HashSet<i64>,
    audio: bool,
    muted: bool,
    paused: bool,
    /// Algum script reage ao mouse sobre camadas
    listens: bool,
    wallpaper: Wallpaper,
    gl: Gl,
    egl: Rc<Egl>,
    waker: Waker,
    media: Option<Watcher>,
    /// Última informação de mídia entregue aos scripts
    told: Option<Info>,
}

/// Deslocamento, em tamanhos da camada, do ponto de origem ao centro.
fn alignment(name: &str) -> [f32; 2] {
    let has = |s: &str| name.contains(s) as u8 as f32;
    [(has("left") - has("right")) * 0.5, (has("bottom") - has("top")) * 0.5]
}

fn asset_dir(w: &Wallpaper) -> Option<std::path::PathBuf> {
    // …/steamapps/workshop/content/431960/<item>
    let near = w.root.ancestors().nth(4).map(|p| p.join("common/wallpaper_engine/assets"));
    near.into_iter().chain(library::engine_assets()).find(|p| p.join("shaders").is_dir())
}

impl WeScene {
    pub fn new(gl: &Gl, w: &Wallpaper, props: &Props, egl: &Rc<Egl>, waker: &Waker) -> Result<Self> {
        let assets = Assets::open(&w.root, asset_dir(w))?;
        let file = w.manifest.file.as_ref().map(|f| f.to_string_lossy().into_owned());
        let scene = file
            .and_then(|f| assets.json(&f).ok())
            .map_or_else(|| assets.json("scene.json").or_else(|_| assets.json("gifscene.json")), Ok)?;
        let g = &scene["general"];
        let ortho = &g["orthogonalprojection"];
        // Tela automática: do tamanho da maior imagem
        let mut size = [num(&ortho["width"], 0.0), num(&ortho["height"], 0.0)];
        if size.iter().any(|v| *v < 16.0) {
            let images = scene["objects"].as_array().into_iter().flatten().filter(|o| o["image"].is_string());
            let sizes = images.map(|o| nums(&o["size"])).filter(|s| s.len() >= 2 && s[0] >= 16.0 && s[1] >= 16.0);
            size = sizes.map(|s| [s[0], s[1]]).max_by(|a, b| (a[0] * a[1]).total_cmp(&(b[0] * b[1]))).unwrap_or([1920.0, 1080.0]);
        }
        let size = size.map(|v| v.clamp(16.0, 16384.0));
        let on = |k: &str| num(&g[k], 0.0) != 0.0;
        let mut s = Self {
            textures: Textures::new(gl, Some((egl.clone(), waker.clone(), w.path.to_string_lossy().into_owned())))?,
            batch: Batch::new(gl)?,
            root: w.path.to_string_lossy().into_owned(),
            env: Env { props: export_props(props), ..Default::default() },
            objects: vec![],
            index: HashMap::new(),
            scripts: None,
            size,
            seen: [1.0; 2],
            ambient: vec3(&g["ambientcolor"], [0.3; 3]),
            clear: vec3(&g["clearcolor"], [0.0; 3]),
            parallax: on("cameraparallax").then(|| {
                [
                    num(&g["cameraparallaxamount"], 0.5),
                    num(&g["cameraparallaxmouseinfluence"], 0.5),
                    num(&g["cameraparallaxdelay"], 0.1),
                ]
            }),
            bloom: on("bloom").then(|| [num(&g["bloomstrength"], 2.0), num(&g["bloomthreshold"], 0.65)]),
            mouse: [0.0; 2],
            scene: None,
            out: None,
            px: [0; 2],
            copy: None,
            multi: None,
            edges: false,
            jagged: false,
            pool: render::Pool::default(),
            glow: None,
            referenced: HashSet::new(),
            audio: false,
            muted: true,
            paused: false,
            listens: false,
            wallpaper: w.clone(),
            gl: gl.clone(),
            egl: egl.clone(),
            waker: waker.clone(),
            media: None,
            told: None,
            assets,
        };
        s.textures.prefetch(&s.assets);
        let mut code = vec![];
        for o in scene["objects"].as_array().context(tr!("a cena não tem objetos", "the scene has no objects"))? {
            match s.object(gl, o, &mut code) {
                Ok(obj) => s.objects.push(obj),
                Err(e) => log::warn!("objeto \"{}\" ignorado: {e:#}", o["name"].as_str().unwrap_or("?")),
            }
        }
        s.reindex();
        s.start_scripts(&code);
        s.textures.choose(&s.env.props);
        if s.textures.wants_media || code.iter().any(|c| c.1.script.as_ref().is_some_and(|c| c.source.contains("function media"))) {
            s.media = Some(Watcher::start());
        }
        s.textures.end_prefetch();
        let missing = s.assets.missing.lock().unwrap();
        if !missing.is_empty() {
            log::warn!(
                "{} arquivos ausentes; copie ou instale a pasta assets do Wallpaper Engine para completar a cena",
                missing.len()
            );
            log::debug!("ausentes: {missing:?}");
        }
        drop(missing);
        Ok(s)
    }

    fn object(&mut self, gl: &Gl, o: &Value, code: &mut Vec<(i64, Dyn)>) -> Result<Object> {
        let id = o["id"].as_i64().unwrap_or(-1);
        let mut field = |name: &str, default: Value| {
            let d = Dyn::new(format!("o{id}.{name}"), &o[name], default);
            if d.script.is_some() {
                code.push((id, d.clone()));
            }
            d
        };
        let (origin, scale) = (field("origin", json!("0 0 0")), field("scale", json!("1 1 1")));
        let (angles, visible) = (field("angles", json!("0 0 0")), field("visible", json!(true)));
        let (alpha, color) = (field("alpha", json!(1)), field("color", json!("1 1 1")));
        let brightness = field("brightness", json!(1));
        let mut size = nums(&o["size"]);
        let kind = if o["image"].is_string() {
            let mut img = self.image(gl, o, code)?;
            if size.len() < 2 {
                size = match &img.tex {
                    Some(t) => t.content().map(|v| v as f32).to_vec(),
                    None => self.size.to_vec(),
                };
            }
            if img.fullscreen {
                size = self.size.to_vec();
            }
            img.effects = self.effects(gl, o, code);
            Kind::Image(Box::new(img))
        } else if o["shape"] == "quad" {
            let mut img = ImageObj {
                source: Source::Shape,
                tex: None,
                effects: vec![],
                layers: Layers::default(),
                puppet: None,
                // Luz: soma ao que está atrás
                blend: 31,
                text: None,
                fullscreen: false,
                lit: None,
            };
            img.effects = self.effects(gl, o, code);
            // O arquivo não informa o tamanho; comparando com o original, é a altura da cena.
            size = vec![self.size[1]; 2];
            Kind::Image(Box::new(img))
        } else if !o["text"].is_null() {
            let text = field("text", json!(""));
            let points = field("pointsize", json!(32));
            let font = self.textures.font(&self.assets, o["font"].as_str().unwrap_or(""))?;
            let side = |k: &str, a: &str, b: &str| match o[k].as_str() {
                Some(s) if s == a => 0.5,
                Some(s) if s == b => -0.5,
                _ => 0.0,
            };
            let limit = num(&o["limitwidth"], 0.0) != 0.0;
            let mut img = ImageObj {
                source: Source::Text,
                tex: None,
                effects: vec![],
                layers: Layers::default(),
                puppet: None,
                blend: num(&o["colorBlendMode"], 0.0) as i32,
                text: Some(TextObj {
                    text,
                    points,
                    font,
                    align: [side("horizontalalign", "left", "right"), side("verticalalign", "bottom", "top")],
                    max_width: if limit { num(&o["maxwidth"], 0.0) } else { 0.0 },
                    pad: num(&o["padding"], 32.0),
                    shown: (String::new(), 0.0),
                }),
                fullscreen: false,
                lit: None,
            };
            img.effects = self.effects(gl, o, code);
            size = vec![1.0, 1.0];
            Kind::Image(Box::new(img))
        } else if let Some(p) = o["particle"].as_str() {
            let mut list = vec![];
            self.particle(gl, p, &o["instanceoverride"], Mat4::IDENTITY, 0, None, &mut list)?;
            Kind::Particles(list)
        } else if let Some(files) = o["sound"].as_array() {
            Kind::Sound(SoundObj {
                files: files.iter().filter_map(|f| f.as_str().map(String::from)).collect(),
                volume: field("volume", json!(1)),
                looped: o["playbackmode"].as_str() == Some("loop") || o["playbackmode"].is_null(),
                playing: o["startsilent"] != true,
                random: (o["playbackmode"] == "random").then(|| ([num(&o["mintime"], 1.0), num(&o["maxtime"], 5.0)], 0.0)),
                player: None,
            })
        } else if o["light"].is_string() {
            Kind::Light { intensity: field("intensity", json!(1)), radius: field("radius", json!(1000)) }
        } else {
            Kind::Group
        };
        let size = [size.first().copied().unwrap_or(1.0), size.get(1).copied().unwrap_or(1.0)];
        let shift = alignment(o["alignment"].as_str().unwrap_or("center"));
        let p = vec3(&o["parallaxDepth"], [1.0; 3]);
        Ok(Object {
            id,
            parent: o["parent"].as_i64().unwrap_or(0),
            attachment: o["attachment"].as_str().map(String::from),
            name: o["name"].as_str().unwrap_or("").into(),
            origin,
            scale,
            angles,
            visible,
            alpha,
            color,
            brightness,
            parallax: [p[0], p[1]],
            size,
            shift,
            kind,
        })
    }

    fn image(&mut self, gl: &Gl, o: &Value, _: &mut Vec<(i64, Dyn)>) -> Result<ImageObj> {
        let path = o["image"].as_str().unwrap_or("");
        let mut img = ImageObj {
            source: Source::Texture,
            tex: None,
            effects: vec![],
            layers: Layers::default(),
            puppet: None,
            blend: num(&o["colorBlendMode"], 0.0) as i32,
            text: None,
            fullscreen: false,
            lit: None,
        };
        match path.rsplit('/').next().unwrap_or("") {
            "solidlayer.json" => img.source = Source::Solid,
            "composelayer.json" | "projectlayer.json" => img.source = Source::Backdrop,
            "fullscreenlayer.json" => (img.source, img.fullscreen) = (Source::Backdrop, true),
            _ => {
                let model = self.assets.json(path)?;
                img.fullscreen = model["fullscreen"] == true;
                if model["solidlayer"] == true {
                    img.source = Source::Solid;
                } else if model["passthrough"] == true {
                    img.source = Source::Backdrop;
                } else {
                    let mat = self.assets.json(model["material"].as_str().context(tr!("modelo sem material", "model has no material"))?)?;
                    let user = [&o["instance"]["usertextures"][0], &mat["passes"][0]["usertextures"][0]];
                    let user = user.into_iter().find_map(render::user_texture);
                    let user = user.and_then(|(name, system)| {
                        if system {
                            return self.textures.system(name);
                        }
                        let f = self.wallpaper.user_file(self.env.props.get(name)?.as_str()?)?;
                        self.textures.load_file(gl, &f).map_err(|e| log::warn!("{}: {e:#}", f.display())).ok()
                    });
                    // A camada pode trocar a textura do modelo
                    let name = o["instance"]["textures"][0].as_str().or(mat["passes"][0]["textures"][0].as_str());
                    match name {
                        _ if user.is_some() => img.tex = user,
                        Some(n) if n.starts_with("_rt_") => img.source = Source::Backdrop,
                        Some(n) => img.tex = Some(self.textures.load(gl, &self.assets, n)?),
                        None => img.source = Source::Solid,
                    }
                    let pass = &mat["passes"][0];
                    if num(&pass["combos"]["LIGHTING"], 0.0) != 0.0 {
                        img.lit = Some(pass["textures"][1].as_str().and_then(|n| self.textures.load(gl, &self.assets, n).ok()));
                    }
                    if let Some(p) = model["puppet"].as_str() {
                        match self.assets.get(p).and_then(|d| puppet::Puppet::parse(&d)) {
                            Ok(m) => {
                                let plays = o["animationlayers"].as_array().into_iter().flatten();
                                let plays = plays
                                    .filter(|l| num(&l["visible"], 1.0) != 0.0)
                                    .map(|l| puppet::Play {
                                        animation: l["animation"].as_i64().unwrap_or(0),
                                        rate: num(&l["rate"], 1.0),
                                        blend: num(&l["blend"], 1.0),
                                        additive: l["additive"] == true,
                                    })
                                    .collect();
                                img.puppet = Some((m, plays));
                            }
                            Err(e) => log::warn!("malha {p}: {e:#}"),
                        }
                    }
                }
            }
        }
        Ok(img)
    }

    fn effects(&mut self, gl: &Gl, o: &Value, code: &mut Vec<(i64, Dyn)>) -> Vec<Effect> {
        let id = o["id"].as_i64().unwrap_or(-1);
        let mut out = vec![];
        let (props, w) = (self.env.props.clone(), self.wallpaper.clone());
        let files = |name: &str| w.user_file(props.get(name)?.as_str()?);
        for e in o["effects"].as_array().into_iter().flatten() {
            let file = e["file"].as_str().unwrap_or("");
            match Effect::load(gl, &self.assets, &mut self.textures, e, id, &files, &mut |d| code.push((id, d.clone()))) {
                Ok(e) => {
                    self.audio |= e.uses_audio();
                    self.referenced.extend(e.composites());
                    out.push(e);
                }
                Err(e) => log::warn!("efeito {file} ignorado: {e:#}"),
            }
        }
        out
    }

    fn particle(&mut self, gl: &Gl, file: &str, over: &Value, offset: Mat4, depth: u32, max: Option<f32>, out: &mut Vec<ParticleObj>) -> Result<()> {
        let def = self.assets.json(file)?;
        let mat = self.assets.json(def["material"].as_str().context(tr!("partículas sem material", "particles have no material"))?)?;
        let material = Material::sprite(gl, &self.assets, &mut self.textures, &mat["passes"][0]);
        let mut system = particles::System::new(&def);
        for i in 1..8 {
            let p = &over[format!("controlpoint{i}")];
            if !p.is_null() {
                system.set_point(i, vec3(p, [0.0; 3]).into());
            }
        }
        self.audio |= def["emitter"].as_array().into_iter().flatten().any(|e| num(&e["audioprocessingmode"], 0.0) > 0.0);
        if let Some(m) = max {
            system.limit(m);
        }
        let list = particles::children(&def);
        let (mut fixed, mut triggered) = (vec![], vec![]);
        for c in list.into_iter().filter(|_| depth < 3) {
            let m = Mat4::from_scale_rotation_translation(c.scale, Quat::IDENTITY, c.origin);
            let mut found = vec![];
            let always = c.trigger == particles::Trigger::Always;
            if let Err(e) = self.particle(gl, &c.file, over, if always { offset * m } else { m }, depth + 1, c.max, &mut found) {
                log::warn!("partículas {}: {e:#}", c.file);
            }
            if always {
                fixed.extend(found);
            } else {
                triggered.extend(found.into_iter().map(|p| (c.trigger, c.chance, p)));
            }
        }
        out.push(ParticleObj { system, def, material, overrides: over.clone(), offset, warmed: false, children: triggered });
        out.extend(fixed);
        Ok(())
    }

    fn start_scripts(&mut self, code: &[(i64, Dyn)]) {
        if code.is_empty() {
            return;
        }
        let env = &self.env;
        let layers: Vec<Value> = self
            .objects
            .iter()
            .map(|o| {
                let mut v = json!({
                    "id": o.id, "name": o.name, "parent": o.parent,
                    "origin": o.origin.raw(env), "scale": o.scale.raw(env), "angles": o.angles.raw(env),
                    "visible": o.visible.flag(env), "alpha": o.alpha.raw(env), "color": o.color.raw(env),
                    "size": format!("{} {}", o.size[0], o.size[1]), "volume": 1, "alignment": "center",
                    "parallaxDepth": format!("{} {} 0", o.parallax[0], o.parallax[1]), "brightness": o.brightness.raw(env),
                });
                if let Kind::Image(i) = &o.kind {
                    if let Some(t) = &i.text {
                        v["text"] = t.text.raw(env);
                        v["pointsize"] = t.points.raw(env);
                    }
                }
                v
            })
            .collect();
        let effects: Vec<Value> = self
            .objects
            .iter()
            .filter_map(|o| if let Kind::Image(i) = &o.kind { Some((o.id, i)) } else { None })
            .flat_map(|(id, i)| {
                i.effects.iter().map(move |e| json!({"id": e.id, "layer": id, "name": e.name, "visible": e.visible.flag(env)}))
            })
            .collect();
        let setup = json!({"props": env.props, "canvas": self.size, "layers": layers, "effects": effects, "anims": self.animations()});
        let mut s = match Scripts::new(&setup) {
            Ok(s) => s,
            Err(e) => return log::warn!("scripts desativados: {e:#}"),
        };
        for (layer, d) in code {
            let Some(script) = &d.script else { continue };
            self.audio |= script.source.contains("registerAudioBuffers");
            self.listens |= script.source.contains("function cursor");
            let r = s.add(Script {
                key: d.key.clone(),
                layer: *layer,
                source: &script.source,
                properties: script.properties(env),
                value: d.raw(env),
            });
            if let Err(e) = r {
                log::debug!("script de {} ignorado: {e:#}", d.key);
            }
        }
        if s.count > 0 {
            self.scripts = Some(s);
        }
    }

    /// Luzes visíveis, em coordenadas da cena.
    fn lights(&self) -> Vec<([f32; 4], [f32; 3])> {
        (0..self.objects.len())
            .filter_map(|i| {
                let o = &self.objects[i];
                let Kind::Light { intensity, radius } = &o.kind else { return None };
                let (m, visible) = self.world(i);
                let (at, k) = (m.w_axis, intensity.num(&self.env).max(0.0));
                let c = o.color.vec3(&self.env).map(|c| c * k);
                visible.then(|| ([at.x, at.y, at.z, radius.num(&self.env).max(1.0)], c))
            })
            .collect()
    }

    /// Animações que os scripts podem controlar.
    fn animations(&self) -> Vec<Value> {
        let mut v = vec![];
        for o in &self.objects {
            for d in [&o.origin, &o.scale, &o.angles, &o.visible, &o.alpha, &o.color, &o.brightness] {
                v.extend(d.describe());
            }
            if let Kind::Image(i) = &o.kind {
                if let Some((frames, fps)) = i.tex.as_ref().and_then(|t| t.animation()) {
                    v.push(json!({"key": format!("t{}", o.id), "frames": frames, "fps": fps}));
                }
            }
        }
        v
    }

    /// Instante da textura animada de um objeto, que um script pode ter parado ou adiantado.
    fn texture_time(env: &Env, id: i64, tex: Option<&TexRef>, time: f64) -> f64 {
        match (env.anims.get(&format!("t{id}")), tex.and_then(|t| t.animation())) {
            (Some(a), Some((_, fps))) => a.frame(time, fps as f64).max(0.0) / fps as f64,
            _ => time,
        }
    }

    fn reindex(&mut self) {
        self.index = self.objects.iter().enumerate().rev().map(|(i, o)| (o.id, i)).collect();
    }

    /// Executa o que os scripts pediram à cena.
    fn command(&mut self, c: &Value) {
        let find = |s: &Self, v: &Value| {
            // A lista muda a cada comando; o índice só é refeito no fim
            let id = v.as_i64()?;
            s.objects.iter().position(|o| o.id == id)
        };
        if let Some(key) = c["anim"].as_str().filter(|k| !k.is_empty()) {
            let time = self.env.time;
            let fps = match key.strip_prefix('t').and_then(|id| id.parse::<i64>().ok()) {
                Some(id) => self.objects.iter().find(|o| o.id == id).and_then(|o| match &o.kind {
                    Kind::Image(i) => Some(i.tex.as_ref()?.animation()?.1 as f64),
                    _ => None,
                }),
                None => self.animations().iter().find(|a| a["key"] == key).and_then(|a| a["fps"].as_f64()),
            }
            .unwrap_or(30.0);
            let a = self.env.anims.entry(key.into()).or_insert(Anim::new(true));
            let now = a.frame(time, fps);
            *a = Anim {
                at: time,
                frame: c["frame"].as_f64().unwrap_or(now),
                rate: c["rate"].as_f64().unwrap_or(1.0),
                playing: c["playing"] == true,
            };
        } else if c["create"].is_object() {
            let gl = self.gl.clone();
            match self.object(&gl, &c["create"], &mut vec![]) {
                Ok(o) => self.objects.push(o),
                Err(e) => log::debug!("camada criada por script: {e:#}"),
            }
        } else if let Some(i) = find(self, &c["destroy"]) {
            self.objects.remove(i);
        } else if let Some(i) = find(self, &c["sort"]) {
            let o = self.objects.remove(i);
            let to = (c["index"].as_u64().unwrap_or(0) as usize).min(self.objects.len());
            self.objects.insert(to, o);
        } else if let Some(i) = find(self, &c["sound"]) {
            if let Kind::Sound(s) = &mut self.objects[i].kind {
                s.playing = c["play"] == true;
                if let Some(p) = s.player.as_ref().filter(|_| s.playing && !s.looped) {
                    p.play(0);
                }
            }
        }
    }

    /// Novidades de mídia desde o último quadro, no formato dos scripts.
    fn media_news(&mut self) -> Option<Value> {
        let new = self.media.as_ref()?.get();
        let old = self.told.as_ref();
        let art = old.is_none_or(|o| o.art != new.art);
        let playback = old.is_none_or(|o| o.state != new.state);
        let properties = old.is_none_or(|o| (&o.title, &o.artist, &o.album) != (&new.title, &new.artist, &new.album));
        let timeline = old.is_none_or(|o| (o.position - new.position).abs() > 0.5 || o.duration != new.duration);
        if !(art || playback || properties || timeline) {
            return None;
        }
        if art && (old.is_some() || new.art.is_some()) {
            if let Err(e) = self.textures.set_art(&self.gl, new.art.as_deref()) {
                log::debug!("capa: {e:#}");
            }
        }
        let colors = new.art.as_ref().map_or([[0.5; 3], [0.35; 3], [0.65; 3], [1.0; 3], [1.0; 3]], |a| a.colors);
        let v = json!({
            "playback": playback, "properties": properties, "thumbnail": art, "timeline": timeline,
            "state": new.state as u8, "title": new.title, "artist": new.artist, "album": new.album,
            "albumArtist": new.album_artist, "position": new.position, "duration": new.duration,
            "art": new.art.is_some(), "colors": colors,
        });
        self.told = Some(new);
        Some(v)
    }

    /// Matriz e visibilidade no mundo, somando as dos pais.
    fn world(&self, i: usize) -> (Mat4, bool) {
        let env = &self.env;
        let (mut m, mut visible) = (Mat4::IDENTITY, true);
        let mut cur = Some(i);
        for _ in 0..32 {
            let Some(o) = cur.map(|i| &self.objects[i]) else { break };
            let a = o.angles.vec3(env);
            let local = Mat4::from_scale_rotation_translation(
                Vec3::from(o.scale.vec3(env)),
                Quat::from_euler(EulerRot::ZYX, a[2], a[1], a[0]),
                Vec3::from(o.origin.vec3(env)),
            );
            m = local * m;
            visible &= o.visible.flag(env);
            cur = (o.parent != 0).then(|| self.index.get(&o.parent).copied()).flatten();
            if let (Some(name), Some(Kind::Image(p))) = (&o.attachment, cur.map(|c| &self.objects[c].kind)) {
                if let Some((pup, plays)) = &p.puppet {
                    m = pup.attachment(name, plays, env.time).unwrap_or(Mat4::IDENTITY) * m;
                }
            }
        }
        (m, visible)
    }

    fn run_scripts(&mut self, f: &Frame, mouse: Vec3) {
        let news = self.media_news();
        if self.scripts.is_none() {
            return;
        }
        let over: Vec<i64> = (0..if self.listens { self.objects.len() } else { 0 })
            .filter(|i| matches!(self.objects[*i].kind, Kind::Image(_)))
            .filter(|i| {
                let (m, visible) = self.world(*i);
                let o = &self.objects[*i];
                let p = m.inverse().transform_point3(mouse);
                visible && p.x.abs() <= o.size[0] / 2.0 && p.y.abs() <= o.size[1] / 2.0
            })
            .map(|i| self.objects[i].id)
            .collect();
        let now = chrono::Local::now();
        let day = chrono::Timelike::num_seconds_from_midnight(&now) as f64 / 86400.0;
        let mut input = json!({"dt": f.dt, "time": f.time, "day": day, "mouse": [mouse.x, mouse.y], "down": f.pressed, "over": over});
        if self.audio {
            input["audio"] = json!(self.env.bands.to_vec());
        }
        if let Some(n) = news {
            input["media"] = n;
        }
        let (changes, commands) = self.scripts.as_mut().unwrap().frame(&input);
        for c in &commands {
            self.command(c);
        }
        if !commands.is_empty() {
            self.reindex();
        }
        for (k, v) in &changes {
            let Some((id, field)) = k.strip_prefix('o').and_then(|k| k.split_once('.')) else { continue };
            if !matches!(field, "alignment" | "parallaxDepth") {
                continue;
            }
            let id = id.parse::<i64>().ok();
            let Some(o) = id.and_then(|id| self.index.get(&id)).and_then(|i| self.objects.get_mut(*i)) else { continue };
            if field == "alignment" {
                o.shift = alignment(v.as_str().unwrap_or("center"));
            } else {
                let p = vec3(v, [1.0; 3]);
                o.parallax = [p[0], p[1]];
            }
        }
        self.env.overrides.extend(changes);
    }

    fn sounds(&mut self, volume: f32) {
        for o in &mut self.objects {
            let Kind::Sound(s) = &mut o.kind else { continue };
            if self.muted {
                s.player = None;
                continue;
            }
            if s.player.is_none() && !s.files.is_empty() {
                let key = format!("{}#{}", self.root, o.id);
                let files: Vec<(String, Vec<u8>)> =
                    s.files.iter().filter_map(|f| Some((f.clone(), self.assets.find(f)?))).collect();
                s.player = Some(Sound::shared(&key, files, s.looped, s.random.is_none()));
            }
            if let Some(p) = &s.player {
                if let Some((gap, next)) = &mut s.random {
                    // Sorteia um som quando o anterior termina e passa o intervalo
                    if !p.busy() && s.playing {
                        if *next == 0.0 {
                            *next = self.env.time + (gap[0] + (gap[1] - gap[0]).max(0.0) * fastrand::f32()) as f64;
                        } else if self.env.time >= *next {
                            p.play(fastrand::usize(..s.files.len()));
                            *next = 0.0;
                        }
                    }
                }
                p.set(volume * s.volume.num(&self.env).clamp(0.0, 1.0), self.paused || !s.playing || !o.visible.flag(&self.env));
            }
        }
    }

    fn resize(&mut self, gl: &Gl, f: &Frame, seen: [f32; 2]) -> Result<[u32; 2]> {
        // Renderiza no tamanho em que a cena aparece, sem passar muito do original.
        let k = (f.size[0] as f32 / self.size[0]).max(f.size[1] as f32 / self.size[1]).min(1.5) * f.settings.render_scale;
        let px = [0, 1].map(|i| ((self.size[i] * seen[i] * k).round() as u32).clamp(2, 8192));
        // Do tamanho exato da tela e sem brilho a aplicar depois, a cena dispensa um alvo próprio
        self.out = f.fbo.filter(|_| f.top_first && px == f.size && self.bloom.is_none());
        if self.out.is_some() {
            self.scene = None;
        } else if self.scene.is_none() || self.px != px {
            self.scene = Some(Target::new(gl, px[0], px[1])?);
        }
        if self.px != px {
            self.px = px;
            self.copy = Some(Target::new(gl, 1, 1)?);
            self.glow = None;
            for o in &mut self.objects {
                if let Kind::Image(i) = &mut o.kind {
                    i.layers = Layers::default();
                }
            }
        }
        Ok(px)
    }

    fn draw_image(&mut self, p: &Painter, i: usize, m: Mat4, visible: bool, view: &Mat4, px: [u32; 2], f: &Frame) -> Result<()> {
        let gl = p.gl.clone();
        let lights = match &self.objects[i].kind {
            Kind::Image(im) if im.lit.is_some() => self.lights(),
            _ => vec![],
        };
        let mut obj = std::mem::replace(&mut self.objects[i].kind, Kind::Group);
        let r = (|| {
            let Kind::Image(img) = &mut obj else { return Ok(()) };
            let o = &mut self.objects[i];
            let env = &self.env;
            if let Some(t) = &mut img.text {
                let want = (t.text.string(env), t.points.num(env));
                if t.shown != want || img.tex.is_none() {
                    let tex = self.textures.text(&gl, &t.font, &want.0, want.1, t.max_width, t.align[0], t.pad)?;
                    o.size = tex.content().map(|v| v as f32);
                    img.tex = Some(tex);
                    t.shown = want;
                    img.layers = Layers::default();
                }
                o.shift = t.align;
            }
            let tt = Self::texture_time(env, o.id, img.tex.as_ref(), f.time);
            let c = o.color.vec3(env);
            let b = o.brightness.num(env);
            let color = [c[0] * b, c[1] * b, c[2] * b, 1.0];
            let alpha = o.alpha.num(env).clamp(0.0, 1.0);
            // Camadas de tela cheia cobrem o monitor, não a cena
            let size = if img.fullscreen { [0, 1].map(|i| o.size[i] * self.seen[i]) } else { o.size };
            let center = Vec3::new(o.shift[0] * size[0], o.shift[1] * size[1], 0.0);
            let mvp = if img.fullscreen {
                *view * Mat4::from_translation(Vec3::new(self.size[0] / 2.0, self.size[1] / 2.0, 0.0))
            } else {
                *view * m * Mat4::from_translation(center)
            };
            // A luz incide sobre a textura original, antes dos efeitos
            if let Some(relief) = &img.lit {
                *self.batch.light.borrow_mut() =
                    Some(render::Lighting { ambient: self.ambient, lights, world: m, relief: relief.clone() });
            }
            let active = img.effects.iter().any(|e| e.visible.flag(env));
            // Uma camada de composição sem efeitos não altera a imagem.
            if matches!(img.source, Source::Backdrop | Source::Shape) && !active {
                return Ok(());
            }
            // O esqueleto pode levar a figura para fora do retângulo dela
            let area = if img.puppet.is_some() { Some([0, 0, px[0] as i32, px[1] as i32]) } else { render::covered(size, &mvp, px) };
            let useful = self.referenced.contains(&o.id) || (active && img.effects.iter().any(|e| e.remembers()));
            if !useful && (area.is_none() || (alpha == 0.0 && img.blend == 0)) {
                return Ok(());
            }
            // Soma simples: a própria GPU mistura, sem precisar de cópia da cena
            let adds = img.blend == 31 && (active || (img.lit.is_none() && color.iter().all(|c| *c <= 1.0)));
            let blend = if adds { 0 } else { img.blend };
            let on = render::Canvas { fbo: canvas(&self.multi, &self.scene, self.out), px };
            let simple = !active && img.puppet.is_none() && img.lit.is_none() && blend == 0;
            if !simple {
                self.batch.flush(on);
            }
            let whole = active && img.effects.iter().any(|e| e.reads_scene() && e.visible.flag(env));
            if whole || img.source == Source::Backdrop || blend != 0 {
                let area = area.filter(|_| !whole).unwrap_or([0, 0, px[0] as i32, px[1] as i32]);
                full_size(&gl, &mut self.copy, px)?;
                grab(&gl, canvas(&self.multi, &self.scene, self.out), self.copy.as_ref().unwrap().fbo, area);
            }
            let copy = &self.copy.as_ref().unwrap().tex;
            let quad = render::quad(size, img.tex.as_ref().map(|t| t.uv(tt)).unwrap_or([0.0, 0.0, 1.0, 1.0]));
            let mut result = None;
            if active {
                // Efeitos rodam na resolução em que a camada aparece, até a original.
                let shown = mvp.x_axis.truncate().length().max(mvp.y_axis.truncate().length() * px[1] as f32 / px[0] as f32);
                let shown_size = shown * px[0] as f32 / 2.0;
                let k = shown_size.clamp(0.05, 1.0);
                let lp = size.map(|v| ((v * k).ceil() as u32).clamp(1, 4096));
                let alone = self.referenced.contains(&o.id);
                img.layers.ensure(&gl, lp, (!alone).then_some(&self.pool))?;
                let flat = render::layer_projection(size);
                // Efeitos iniciais que não mudam com o tempo são calculados uma vez só.
                let steady = match img.source {
                    Source::Texture => img.lit.is_none() && img.tex.as_ref().is_some_and(|t| t.still()),
                    Source::Solid => true,
                    _ => false,
                };
                let shown: Vec<usize> = (0..img.effects.len()).filter(|i| img.effects[*i].visible.flag(env)).collect();
                let fixed = if steady { shown.iter().take_while(|i| img.effects[**i].fixed()).count() } else { 0 };
                let key = {
                    use std::hash::{DefaultHasher, Hash, Hasher};
                    let mut h = DefaultHasher::new();
                    let bits = |v: &[f32]| v.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
                    (bits(&color), bits(&size), img.layers.size(), &shown[..fixed], env.generation).hash(&mut h);
                    h.finish()
                };
                let resumed = fixed > 0 && img.layers.resume(key);
                if !resumed {
                    img.layers.begin(p);
                    match img.source {
                    Source::Backdrop => {
                        let q = render::projected_quad(size, &mvp);
                        self.batch.image(p, &q, &flat, copy.id, tex::Format::Rgba, [1.0; 4], 0, None);
                    }
                    Source::Shape => {}
                    Source::Solid => self.batch.image(p, &quad, &flat, self.textures.white(), tex::Format::Rgba, color, 0, None),
                    _ => {
                        let t = img.tex.as_ref().context(tr!("camada sem textura", "layer has no texture"))?;
                        self.batch.image(p, &quad, &flat, t.at(tt), t.format(), color, 0, None);
                    }
                    }
                }
                self.edges |= img.puppet.is_some() || mvp.x_axis.y.abs().max(mvp.y_axis.x.abs()) > 1e-5;
                // O último efeito vai direto para a cena quando nada mais precisa da camada pronta
                let direct = visible
                    && !alone
                    && img.puppet.is_none()
                    && alpha == 1.0
                    && blend == 0
                    && fixed < shown.len()
                    && shown_size <= 1.3
                    && shown.last().is_some_and(|i| img.effects[*i].direct());
                let onto = render::Onto { fbo: canvas(&self.multi, &self.scene, self.out), adds };
                for (n, i) in shown.iter().enumerate().skip(if resumed { fixed } else { 0 }) {
                    let ctx = render::Pass {
                        painter: p,
                        batch: &self.batch,
                        env,
                        textures: &self.textures,
                        size,
                        mvp: &mvp,
                        time: f.time,
                        shader_time: f.shader_time,
                        dt: f.dt,
                        pointer: f.pointer,
                        parallax: self.mouse,
                        screen: px,
                        copy,
                        pool: &self.pool,
                        onto: (direct && n + 1 == shown.len()).then_some(onto),
                    };
                    img.effects[*i].run(&ctx, &mut img.layers)?;
                    if n + 1 == fixed {
                        img.layers.save(&gl, key)?;
                    }
                }
                if direct {
                    return Ok(());
                }
                result = img.layers.current();
                if let Some(t) = result {
                    self.textures.composites.borrow_mut().insert(o.id, (t.id, [t.width, t.height]));
                }
            }
            if !visible {
                return Ok(());
            }
            self.edges |= img.puppet.is_some() || mvp.x_axis.y.abs().max(mvp.y_axis.x.abs()) > 1e-5;
            if !simple {
                p.begin(Some(on.fbo), px[0], px[1]);
            }
            if adds { render::additive(&gl) } else { render::translucent(&gl) }
            let (tex, format, tint) = match (&result, img.source) {
                (Some(t), _) => (t.id, tex::Format::Rgba, [1.0, 1.0, 1.0, alpha]),
                (None, Source::Solid) => (self.textures.white(), tex::Format::Rgba, [color[0], color[1], color[2], alpha]),
                (None, _) => {
                    let t = img.tex.as_ref().context(tr!("camada sem textura", "layer has no texture"))?;
                    (t.at(tt), t.format(), [color[0], color[1], color[2], alpha])
                }
            };
            let back = (blend != 0).then_some(copy);
            match &img.puppet {
                Some((pup, plays)) => {
                    // Com efeitos, a camada já foi recortada à parte útil da textura
                    let k = if result.is_some() { img.tex.as_ref().map_or([1.0; 2], |t| t.fill()) } else { [1.0; 2] };
                    let pos = if pup.animated() { pup.pose(plays, f.time) } else { pup.vertices.iter().map(|v| v.pos).collect() };
                    let verts: Vec<[f32; 5]> = pup
                        .indices
                        .iter()
                        .map(|i| {
                            let (q, uv) = (pos[*i as usize], pup.vertices[*i as usize].uv);
                            [q.x, q.y, 0.0, uv[0] / k[0], uv[1] / k[1]]
                        })
                        .collect();
                    self.batch.image(p, &verts, &mvp, tex, format, tint, blend, back);
                }
                None => {
                    if simple {
                        self.batch.add(on, &quad, &mvp, tex, format, tint, adds);
                        return Ok(());
                    }
                    let q = if result.is_some() { render::quad(size, [0.0, 0.0, 1.0, 1.0]) } else { quad };
                    self.batch.image(p, &q, &mvp, tex, format, tint, blend, back);
                }
            }
            Ok(())
        })();
        self.objects[i].kind = obj;
        r
    }

    fn draw_particles(&mut self, p: &Painter, i: usize, m: Mat4, view: &Mat4, px: [u32; 2], f: &Frame, mouse: Vec3) {
        fn refracts(s: &ParticleObj) -> bool {
            s.material.as_ref().is_some_and(|m| m.refracts()) || s.children.iter().any(|c| refracts(&c.2))
        }
        self.batch.flush(render::Canvas { fbo: canvas(&self.multi, &self.scene, self.out), px });
        let Kind::Particles(list) = &mut self.objects[i].kind else { return };
        let refracts = list.iter().any(refracts);
        if refracts {
            if let Err(e) = full_size(&p.gl, &mut self.copy, px) {
                log::warn!("refração: {e:#}");
                return;
            }
        }
        let (scene, copy) = (canvas(&self.multi, &self.scene, self.out), self.copy.as_ref().unwrap());
        if refracts {
            grab(&p.gl, scene, copy.fbo, [0, 0, px[0] as i32, px[1] as i32]);
        }
        p.begin(Some(scene), px[0], px[1]);
        let ctx = ParticleCtx { env: &self.env, batch: &self.batch, view, back: &copy.tex, dt: f.dt, mouse, on: render::Canvas { fbo: scene, px } };
        for s in list {
            ctx.run(s, m, None);
        }
    }
}

struct ParticleCtx<'a> {
    env: &'a Env,
    batch: &'a Batch,
    view: &'a Mat4,
    back: &'a crate::gfx::Texture,
    dt: f32,
    mouse: Vec3,
    on: render::Canvas,
}

impl ParticleCtx<'_> {
    /// Avança e desenha um sistema e os que ele dispara. `from` são as partículas-mãe.
    fn run(&self, s: &mut ParticleObj, m: Mat4, from: Option<(particles::Trigger, f32, &particles::System)>) {
        use particles::Trigger;
        let over = particles::overrides(&value::resolve(&s.overrides, self.env));
        if !s.warmed {
            if from.is_none() {
                s.system.warm_up(&s.def, &over);
            }
            s.warmed = true;
        }
        let m = m * s.offset;
        if let Some((trigger, chance, mother)) = from {
            // As mães vivem no espaço delas; aqui, no do filho
            let inv = s.offset.inverse();
            let here = |list: &[(u32, Vec3)]| -> Vec<(u32, Vec3)> {
                list.iter().map(|(id, p)| (*id, inv.transform_vector3(*p))).collect()
            };
            match trigger {
                Trigger::Follow => {
                    let alive = here(&mother.alive());
                    s.system.parents = alive.iter().copied().collect();
                    s.system.emit_from(&alive, true, chance, self.dt, &over);
                }
                Trigger::Birth => s.system.emit_from(&here(&mother.born), false, chance, self.dt, &over),
                _ => {
                    let died: Vec<(u32, Vec3)> = mother.died.iter().enumerate().map(|(i, p)| (i as u32, *p)).collect();
                    s.system.emit_from(&here(&died), false, chance, self.dt, &over);
                }
            }
        }
        let local = m.inverse().transform_point3(self.mouse);
        let local = if local.is_finite() { local } else { Vec3::ZERO };
        let bass = self.env.bands[2].max(self.env.bands[4]);
        s.system.step(self.dt, &over, local, bass, from.is_none());
        if let Some(mat) = &s.material {
            self.batch.particles(self.view, mat, &s.system.sprites(&over, &m), &s.system.style, self.back, self.on);
        }
        for (trigger, chance, child) in &mut s.children {
            self.run(child, m, Some((*trigger, *chance, &s.system)));
        }
    }
}

/// Onde as camadas são desenhadas.
fn canvas(multi: &Option<Multisampled>, scene: &Option<Target>, out: Option<glow::Framebuffer>) -> glow::Framebuffer {
    multi.as_ref().map(|m| m.fbo).or(out).unwrap_or_else(|| scene.as_ref().unwrap().fbo)
}

/// A cópia da cena só ocupa memória quando alguma camada a usa.
fn full_size(gl: &Gl, copy: &mut Option<Target>, px: [u32; 2]) -> Result<()> {
    if copy.as_ref().map(|t| [t.tex.width, t.tex.height]) != Some(px) {
        *copy = Some(Target::new(gl, px[0], px[1])?);
    }
    Ok(())
}

/// Copia a cena desenhada até aqui, para camadas que dependem do fundo.
fn grab(gl: &Gl, from: glow::Framebuffer, to: glow::Framebuffer, [x, y, w, h]: [i32; 4]) {
    unsafe {
        gl.disable(glow::BLEND);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(from));
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(to));
        gl.blit_framebuffer(x, y, x + w, y + h, x, y, x + w, y + h, glow::COLOR_BUFFER_BIT, glow::NEAREST);
    }
}

impl Content for WeScene {
    fn top_first(&self) -> bool {
        true
    }

    fn pending(&self) -> bool {
        true
    }

    fn wants_audio(&self) -> bool {
        self.audio
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.textures.pause_clips(paused);
        for o in &self.objects {
            if let Kind::Sound(SoundObj { player: Some(p), .. }) = &o.kind {
                p.set(-1.0, paused);
            }
        }
    }

    fn set_props(&mut self, props: &Props) -> Result<()> {
        let new = export_props(props);
        let file = |k: &String| matches!(self.wallpaper.manifest.properties.get(k).map(|d| &d.kind), Some(PropKind::File { .. }));
        if new.iter().any(|(k, v)| file(k) && self.env.props.get(k) != Some(v)) {
            // Trocar um arquivo muda texturas em vários lugares: recarrega a cena
            let (gl, w, egl, waker) = (self.gl.clone(), self.wallpaper.clone(), self.egl.clone(), self.waker.clone());
            *self = Self::new(&gl, &w, props, &egl, &waker)?;
            return Ok(());
        }
        let changed: Map<String, Value> =
            new.iter().filter(|(k, v)| self.env.props.get(*k) != Some(v)).map(|(k, v)| (k.clone(), v.clone())).collect();
        if let Some(s) = &self.scripts {
            s.set_props(&Value::Object(changed));
        }
        self.env.props = new;
        self.env.generation += 1;
        self.textures.choose(&self.env.props);
        Ok(())
    }

    fn draw(&mut self, p: &Painter, f: &Frame) -> Result<()> {
        let gl = p.gl.clone();
        // Só a parte que cabe no monitor é desenhada
        let shown = fit_size(self.size, f.screen(), f.settings.fit);
        let seen = [0, 1].map(|i| (f.size[i] as f32 / shown[i]).clamp(0.05, 1.0));
        self.seen = seen;
        let px = self.resize(&gl, f, seen)?;
        self.textures.update_clips();
        self.env.time = f.time;
        self.env.set_audio(&f.audio.spectrum);
        if self.muted != f.settings.muted || !self.muted {
            self.muted = f.settings.muted;
            self.sounds(f.settings.volume as f32 / 100.0);
        }

        // Do mouse na tela para as coordenadas da cena, desfazendo o encaixe.
        let at = |k: usize| ((f.pointer[k] - 0.5) * f.size[k] as f32 / shown[k] + 0.5).clamp(0.0, 1.0);
        let pointer = [at(0), at(1)];
        let mouse = Vec3::new(pointer[0] * self.size[0], (1.0 - pointer[1]) * self.size[1], 0.0);
        let delay = self.parallax.map_or(0.1, |p| p[2]).max(0.01);
        let k = 1.0 - (-f.dt / delay).exp();
        for i in 0..2 {
            self.mouse[i] += (pointer[i] - 0.5 - self.mouse[i]) * k;
        }
        self.run_scripts(f, mouse);

        let view = render::scene_projection(self.size, seen);
        let samples = if self.edges && !self.jagged { f.settings.msaa } else { 0 };
        if self.multi.as_ref().map_or(0, |m| m.wanted) != samples || self.multi.as_ref().is_some_and(|m| m.size != px) {
            self.multi = None;
            if samples > 0 {
                match Multisampled::new(&gl, px, samples) {
                    Ok(m) => self.multi = Some(m),
                    Err(e) => {
                        log::warn!("sem suavização de bordas: {e:#}");
                        self.jagged = true;
                    }
                }
            }
        }
        p.begin(Some(canvas(&self.multi, &self.scene, self.out)), px[0], px[1]);
        unsafe {
            gl.clear_color(self.clear[0], self.clear[1], self.clear[2], 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
        }
        // Os efeitos veem o mouse em relação à área desenhada
        let pointer = [0, 1].map(|i| (pointer[i] - 0.5) / seen[i] + 0.5);
        let f = &Frame { pointer, ..*f };
        for i in 0..self.objects.len() {
            let (mut m, visible) = self.world(i);
            let o = &self.objects[i];
            if !visible && !self.referenced.contains(&o.id) {
                continue;
            }
            if let Some([amount, influence, _]) = self.parallax {
                let at = m.w_axis.truncate();
                let d = |k: usize, sign: f32| {
                    let from = at[k] - self.size[k] / 2.0;
                    (from - self.mouse[k] * sign * self.size[k] * influence) * o.parallax[k] * amount
                };
                // O deslocamento fixo por profundidade só faz sentido em relação ao centro
                let still = |k: usize| (at[k] - self.size[k] / 2.0) * o.parallax[k] * amount;
                m = Mat4::from_translation(Vec3::new(d(0, 1.0) - still(0), d(1, -1.0) - still(1), 0.0)) * m;
            }
            match o.kind {
                Kind::Image(_) => {
                    if let Err(e) = self.draw_image(p, i, m, visible, &view, px, f) {
                        log::warn!("objeto \"{}\" desativado: {e:#}", self.objects[i].name);
                        self.objects[i].kind = Kind::Group;
                    }
                }
                Kind::Particles(_) if visible => self.draw_particles(p, i, m, &view, px, f, mouse),
                _ => {}
            }
        }
        self.batch.flush(render::Canvas { fbo: canvas(&self.multi, &self.scene, self.out), px });
        if let (Some(m), Some(to)) = (&self.multi, self.out.or(self.scene.as_ref().map(|s| s.fbo))) {
            grab(&gl, m.fbo, to, [0, 0, px[0] as i32, px[1] as i32]);
        }
        if let Some([strength, threshold]) = self.bloom {
            let (w, h) = ((px[0] / 4).max(1), (px[1] / 4).max(1));
            if self.glow.is_none() {
                self.glow = Some([Target::new(&gl, w, h)?, Target::new(&gl, w, h)?]);
            }
            self.batch.bloom(p, self.scene.as_ref().unwrap(), self.glow.as_ref().unwrap(), strength, threshold);
        }
        if self.out.is_some() {
            return Ok(());
        }
        p.begin(f.fbo, f.size[0], f.size[1]);
        p.clear();
        let tex = &self.scene.as_ref().unwrap().tex;
        // Sem mistura: o alfa acumulado na cena não tem significado
        self.batch.present(p, tex, [shown[0] * seen[0], shown[1] * seen[1]], f.screen(), f.top_first);
        Ok(())
    }
}
