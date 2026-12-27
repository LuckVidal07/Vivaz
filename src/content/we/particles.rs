//! Simulação dos sistemas de partículas do Wallpaper Engine.

use super::assets::{num, nums, vec3};
use glam::{Mat4, Vec3};
use serde_json::Value;
use std::{collections::HashMap, f32::consts::TAU};

#[derive(Clone)]
struct Particle {
    pos: Vec3,
    vel: Vec3,
    rot: f32,
    spin: f32,
    size: f32,
    alpha: f32,
    color: [f32; 3],
    age: f32,
    life: f32,
    seed: f32,
    seed2: f32,
    id: u32,
    /// Partícula-mãe à qual esta fica presa
    anchor: Option<u32>,
    /// Posições recentes e quando passou por elas, para rastros em fita
    trail: Vec<(Vec3, f32)>,
}

#[derive(Clone, Default, Debug)]
pub struct Override {
    pub alpha: f32,
    pub count: f32,
    pub lifetime: f32,
    pub rate: f32,
    pub size: f32,
    pub speed: f32,
    pub color: Option<[f32; 3]>,
}

impl Override {
    pub fn none() -> Self {
        Self { alpha: 1.0, count: 1.0, lifetime: 1.0, rate: 1.0, size: 1.0, speed: 1.0, color: None }
    }
}

struct Emitter {
    rect: bool,
    origin: Vec3,
    dir: Vec3,
    min: Vec3,
    max: Vec3,
    sign: Vec3,
    rate: f32,
    burst: u32,
    speed: [f32; 2],
    duration: f32,
    audio: f32,
    debt: f32,
}

enum Init {
    Life(f32, f32, f32),
    Size(f32, f32, f32),
    Alpha(f32, f32, f32),
    Velocity(Vec3, Vec3),
    Rotation(f32, f32),
    Spin(f32, f32),
    Color([f32; 3], [f32; 3]),
    Turbulent { min: f32, max: f32, scale: f32, offset: f32, time: f32 },
    Between(u32),
}

struct Fade {
    start: f32,
    end: f32,
    from: [f32; 3],
    to: [f32; 3],
}

impl Fade {
    fn new(o: &Value) -> Self {
        Self {
            start: num(&o["starttime"], 0.0),
            end: num(&o["endtime"], 1.0),
            from: vec3(&o["startvalue"], [1.0; 3]),
            to: vec3(&o["endvalue"], [0.0; 3]),
        }
    }
    fn at(&self, t: f32) -> [f32; 3] {
        let k = if self.end > self.start { ((t - self.start) / (self.end - self.start)).clamp(0.0, 1.0) } else { (t >= self.start) as u8 as f32 };
        std::array::from_fn(|i| self.from[i] + (self.to[i] - self.from[i]) * k)
    }
}

struct Wave {
    freq: [f32; 2],
    scale: [f32; 2],
    phase: [f32; 2],
    mask: Vec3,
}

impl Wave {
    fn new(o: &Value, scale: [f32; 2]) -> Self {
        Self {
            freq: [num(&o["frequencymin"], 0.0), num(&o["frequencymax"], 5.0)],
            scale: [num(&o["scalemin"], scale[0]), num(&o["scalemax"], scale[1])],
            phase: [num(&o["phasemin"], 0.0), num(&o["phasemax"], TAU)],
            mask: Vec3::from(vec3(&o["mask"], [1.0, 1.0, 0.0])),
        }
    }
    fn angle(&self, p: &Particle) -> (f32, f32) {
        let w = lerp(self.freq, p.seed);
        (w, w * p.age + lerp(self.phase, p.seed2))
    }
}

enum Op {
    Move { gravity: Vec3, drag: f32 },
    Fade(f32, f32),
    Spin { force: f32, drag: f32 },
    Size(Fade),
    Alpha(Fade),
    Color(Fade),
    WaveAlpha(Wave),
    WaveSize(Wave),
    WavePos(Wave),
    Turbulence { scale: f32, time: f32, speed: [f32; 2], mask: Vec3 },
    Attract { point: usize, origin: Vec3, scale: f32, threshold: f32 },
    Vortex { point: usize, inner: f32, outer: f32, speed: [f32; 2] },
}

#[derive(Clone, Copy, PartialEq)]
pub enum Style {
    Sprite,
    /// Rastro ao longo da velocidade: duração e comprimento máximo
    Trail(f32, f32),
    /// Rastro que segue o caminho percorrido, com a duração em segundos
    Ribbon(f32),
    /// Fita ligando as partículas
    Rope,
}

#[derive(Clone, Copy, PartialEq)]
pub enum FrameMode {
    Sequence(f32),
    Random,
}

struct Point {
    offset: Vec3,
    follow: bool,
}

pub struct System {
    emitters: Vec<Emitter>,
    inits: Vec<Init>,
    ops: Vec<Op>,
    points: Vec<Point>,
    list: Vec<Particle>,
    max: usize,
    age: f32,
    pub style: Style,
    pub mode: FrameMode,
    sequence: u32,
    /// O que aconteceu no último passo, para os sistemas filhos
    pub born: Vec<(u32, Vec3)>,
    pub died: Vec<Vec3>,
    pub free: bool,
    pending: Vec<(usize, Option<u32>, Vec3)>,
    /// Posição atual das mães, por identidade
    pub parents: HashMap<u32, Vec3>,
}

/// Dados por instância: centro, tamanho, eixo do rastro, rotação, cor e quadro da textura.
#[derive(Clone, Copy)]
pub struct Sprite {
    pub center: Vec3,
    pub size: f32,
    pub axis: [f32; 2],
    pub rot: f32,
    pub color: [f32; 4],
    /// Progresso da animação, de 0 a 1
    pub phase: f32,
    /// Trecho da textura ao longo do rastro
    pub span: [f32; 2],
}

fn lerp(r: [f32; 2], t: f32) -> f32 {
    r[0] + (r[1] - r[0]) * t
}
fn rnd(a: f32, b: f32) -> f32 {
    a + (b - a) * fastrand::f32()
}
fn skew(a: f32, b: f32, e: f32) -> f32 {
    a + (b - a) * fastrand::f32().powf(e.max(0.01))
}
fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// Seno aproximado (erro menor que 0,0002), que o compilador consegue fazer em lote.
#[inline(always)]
fn sin(x: f32) -> f32 {
    // Traz para meia volta em torno de zero
    let t = x * std::f32::consts::FRAC_1_PI;
    let n = (t + 0.5).floor();
    let y = (t - n) * std::f32::consts::PI;
    let s = y * y;
    let v = y * (0.999_996_6 + s * (-0.166_648_24 + s * (0.008_306_29 - s * 0.000_183_63)));
    if n as i32 & 1 == 0 { v } else { -v }
}

#[inline(always)]
fn cos(x: f32) -> f32 {
    sin(x + std::f32::consts::FRAC_PI_2)
}

/// Campo de velocidade suave e sem divergência, para turbulência.
fn swirl(p: Vec3, t: f32) -> Vec3 {
    let a = sin(p.y * 1.7 + t) + sin(p.y * 3.1 - t * 0.7 + p.x * 0.9) * 0.5;
    let b = cos(p.x * 1.9 - t * 0.9) + cos(p.x * 2.7 + t * 0.6 - p.y * 1.1) * 0.5;
    let c = sin(p.x * 1.3 + p.y * 1.5 + t * 0.8);
    Vec3::new(a, b, c) / 1.5
}

impl System {
    pub fn new(d: &Value) -> Self {
        let exp = |o: &Value| num(&o["exponent"], 1.0);
        let emitters = list(&d["emitter"])
            .map(|e| {
                let rect = e["name"] == "boxrandom";
                Emitter {
                    rect,
                    origin: vec3(&e["origin"], [0.0; 3]).into(),
                    dir: vec3(&e["directions"], [1.0, 1.0, 0.0]).into(),
                    min: vec3(&e["distancemin"], [0.0; 3]).into(),
                    max: vec3(&e["distancemax"], [256.0; 3]).into(),
                    sign: vec3(&e["sign"], [0.0; 3]).into(),
                    rate: num(&e["rate"], 5.0),
                    burst: num(&e["instantaneous"], 0.0).clamp(0.0, 1e5) as u32,
                    speed: [num(&e["speedmin"], 0.0), num(&e["speedmax"], 0.0)],
                    duration: num(&e["duration"], 0.0),
                    audio: num(&e["audioprocessingmode"], 0.0),
                    debt: 0.0,
                }
            })
            .collect();
        let inits = list(&d["initializer"])
            .filter_map(|o| {
                let (lo, hi) = (&o["min"], &o["max"]);
                Some(match o["name"].as_str()? {
                    "lifetimerandom" => Init::Life(num(lo, 0.0), num(hi, 1.0), exp(o)),
                    "sizerandom" => Init::Size(num(lo, 0.0), num(hi, 20.0), exp(o)),
                    "alpharandom" => Init::Alpha(num(lo, 0.05), num(hi, 1.0), exp(o)),
                    "velocityrandom" => Init::Velocity(
                        vec3(lo, [-32.0, -32.0, 0.0]).into(),
                        vec3(hi, [32.0, 32.0, 0.0]).into(),
                    ),
                    "rotationrandom" => Init::Rotation(vec3(lo, [0.0; 3])[2], vec3(hi, [0.0, 0.0, TAU])[2]),
                    "angularvelocityrandom" => Init::Spin(vec3(lo, [0.0, 0.0, -5.0])[2], vec3(hi, [0.0, 0.0, 5.0])[2]),
                    "colorrandom" => Init::Color(vec3(lo, [0.0; 3]), vec3(hi, [255.0; 3])),
                    "turbulentvelocityrandom" => Init::Turbulent {
                        min: num(&o["speedmin"], 100.0),
                        max: num(&o["speedmax"], 250.0),
                        scale: num(&o["scale"], 1.0),
                        offset: num(&o["offset"], 0.0),
                        time: num(&o["timescale"], 1.0),
                    },
                    "mapsequencebetweencontrolpoints" => Init::Between(num(&o["count"], 32.0).max(2.0) as u32),
                    n => {
                        log::debug!("inicializador de partículas ignorado: {n}");
                        return None;
                    }
                })
            })
            .collect();
        let point = |o: &Value| num(&o["controlpoint"], 0.0).clamp(0.0, 7.0) as usize;
        let ops = list(&d["operator"])
            .filter_map(|o| {
                Some(match o["name"].as_str()? {
                    "movement" => Op::Move { gravity: vec3(&o["gravity"], [0.0; 3]).into(), drag: num(&o["drag"], 0.0) },
                    "alphafade" => Op::Fade(num(&o["fadeintime"], 0.5), num(&o["fadeouttime"], 0.5)),
                    "angularmovement" => Op::Spin { force: vec3(&o["force"], [0.0; 3])[2], drag: num(&o["drag"], 0.0) },
                    "sizechange" => Op::Size(Fade::new(o)),
                    "alphachange" => Op::Alpha(Fade::new(o)),
                    "colorchange" => Op::Color(Fade::new(o)),
                    "oscillatealpha" => Op::WaveAlpha(Wave::new(o, [0.0, 1.0])),
                    "oscillatesize" => Op::WaveSize(Wave::new(o, [0.8, 1.2])),
                    "oscillateposition" => Op::WavePos(Wave::new(o, [0.0, 10.0])),
                    "turbulence" => Op::Turbulence {
                        scale: num(&o["scale"], 0.01),
                        time: num(&o["timescale"], 1.0),
                        speed: [num(&o["speedmin"], 500.0), num(&o["speedmax"], 1000.0)],
                        mask: vec3(&o["mask"], [1.0, 1.0, 0.0]).into(),
                    },
                    "controlpointattract" => Op::Attract {
                        point: point(o),
                        origin: vec3(&o["origin"], [0.0; 3]).into(),
                        scale: num(&o["scale"], 0.0),
                        threshold: num(&o["threshold"], 32.0),
                    },
                    "vortex" => Op::Vortex {
                        point: point(o),
                        inner: num(&o["distanceinner"], 500.0),
                        outer: num(&o["distanceouter"], 650.0),
                        speed: [num(&o["speedinner"], 2500.0), num(&o["speedouter"], 0.0)],
                    },
                    n => {
                        log::debug!("operador de partículas ignorado: {n}");
                        return None;
                    }
                })
            })
            .collect();
        let mut points: Vec<Point> = (0..8).map(|_| Point { offset: Vec3::ZERO, follow: false }).collect();
        for (i, c) in list(&d["controlpoint"]).enumerate() {
            if let Some(p) = points.get_mut(num(&c["id"], i as f32) as usize) {
                p.offset = vec3(&c["offset"], [0.0; 3]).into();
                p.follow = num(&c["flags"], 0.0) as u32 & 1 != 0;
            }
        }
        let r = &d["renderer"][0];
        let style = match r["name"].as_str() {
            Some("ropetrail") => Style::Ribbon(num(&r["length"], 0.5).clamp(0.02, 10.0)),
            Some("spritetrail") => Style::Trail(num(&r["length"], 0.05), num(&r["maxlength"], 10.0)),
            Some("rope") => Style::Rope,
            _ => Style::Sprite,
        };
        let mode = match d["animationmode"].as_str() {
            Some("randomframe") => FrameMode::Random,
            _ => FrameMode::Sequence(num(&d["sequencemultiplier"], 1.0)),
        };
        Self {
            emitters,
            inits,
            ops,
            points,
            list: vec![],
            max: num(&d["maxcount"], 100.0).clamp(1.0, 20000.0) as usize,
            age: 0.0,
            style,
            mode,
            sequence: 0,
            born: vec![],
            died: vec![],
            pending: vec![],
            parents: HashMap::new(),
            free: num(&d["flags"], 0.0) as u32 & 1 != 0,
        }
    }

    pub fn limit(&mut self, max: f32) {
        self.max = max.clamp(1.0, 20000.0) as usize;
    }

    pub fn set_point(&mut self, i: usize, at: Vec3) {
        if let Some(p) = self.points.get_mut(i) {
            p.offset = at;
        }
    }

    /// Avança a simulação antes de aparecer, para a cena já começar povoada.
    pub fn warm_up(&mut self, d: &Value, o: &Override) {
        let t = num(&d["starttime"], 0.0).clamp(0.0, 30.0);
        for _ in 0..(t * 15.0) as u32 {
            self.step(1.0 / 15.0, o, Vec3::ZERO, 0.0, true);
        }
    }

    fn spawn(&mut self, e: usize, o: &Override, from: Option<(Option<u32>, Vec3)>) {
        let e = &self.emitters[e];
        let dir = if e.rect {
            let axis = |a: f32, b: f32| rnd(a, b) * if fastrand::bool() { 1.0 } else { -1.0 };
            Vec3::new(axis(e.min.x, e.max.x), axis(e.min.y, e.max.y), axis(e.min.z, e.max.z))
        } else {
            let (a, z) = (rnd(0.0, TAU), rnd(-1.0, 1.0));
            let flat = e.dir.z == 0.0;
            let r = if flat { 1.0 } else { (1.0 - z * z).sqrt() };
            let v = Vec3::new(a.cos() * r, a.sin() * r, if flat { 0.0 } else { z });
            // Raiz mantém a densidade uniforme no disco
            v * lerp([e.min.x, e.max.x], fastrand::f32().sqrt())
        } * e.dir;
        let signed = |v: f32, s: f32| if s == 0.0 { v } else { v.abs() * s.signum() };
        let dir = Vec3::new(signed(dir.x, e.sign.x), signed(dir.y, e.sign.y), signed(dir.z, e.sign.z));
        let mut p = Particle {
            pos: e.origin + self.points[0].offset + dir,
            vel: dir.normalize_or_zero() * rnd(e.speed[0], e.speed[1]),
            rot: 0.0,
            spin: 0.0,
            size: 20.0,
            alpha: 1.0,
            color: [1.0; 3],
            age: 0.0,
            life: 1.0,
            seed: fastrand::f32(),
            seed2: fastrand::f32(),
            id: self.sequence,
            anchor: from.and_then(|f| f.0),
            trail: vec![],
        };
        if let Some((None, at)) = from {
            p.pos += at;
        }
        for i in &self.inits {
            match i {
                Init::Life(a, b, e) => p.life = skew(*a, *b, *e),
                Init::Size(a, b, e) => p.size = skew(*a, *b, *e),
                Init::Alpha(a, b, e) => p.alpha = skew(*a, *b, *e),
                Init::Velocity(a, b) => p.vel += Vec3::new(rnd(a.x, b.x), rnd(a.y, b.y), rnd(a.z, b.z)),
                Init::Rotation(a, b) => p.rot += rnd(*a, *b),
                Init::Spin(a, b) => p.spin += rnd(*a, *b),
                Init::Color(a, b) => {
                    let t = fastrand::f32();
                    p.color = std::array::from_fn(|i| (a[i] + (b[i] - a[i]) * t) / 255.0);
                }
                Init::Turbulent { min, max, scale, offset, time } => {
                    // Direção que muda devagar: partículas seguidas saem para lados parecidos
                    let t = self.age * time * 0.5 + p.seed * 0.6;
                    let a = ((t * 1.3).sin() + (t * 2.1 + 1.0).sin() * 0.6) * scale * 1.6 + offset;
                    p.vel += Vec3::new(a.sin(), a.cos(), 0.0) * rnd(*min, *max);
                }
                Init::Between(n) => {
                    let k = (self.sequence % n) as f32 / (n - 1) as f32;
                    p.pos = self.points[0].offset.lerp(self.points[1].offset, k);
                }
            }
        }
        p.life *= o.lifetime;
        p.vel *= o.speed;
        p.life = p.life.max(0.01);
        self.sequence = self.sequence.wrapping_add(1);
        self.born.push((p.id, p.pos));
        self.list.push(p);
    }

    /// Emite a partir de partículas de outro sistema: nascimentos, mortes ou, em `follow`, as vivas.
    pub fn emit_from(&mut self, at: &[(u32, Vec3)], follow: bool, chance: f32, dt: f32, o: &Override) {
        let max = ((self.max as f32 * o.count) as usize).clamp(1, 20000);
        for i in 0..self.emitters.len() {
            let e = &self.emitters[i];
            for (id, pos) in at {
                // Presas à mãe: no máximo a quantidade do sistema para cada uma
                let mine = || self.list.iter().filter(|p| p.anchor == Some(*id)).count();
                let amount = if follow {
                    if !self.free && mine() >= max { 0.0 } else { e.rate * o.rate * dt }
                } else {
                    e.burst.max((e.rate * e.duration.max(dt)) as u32).max(1) as f32
                };
                // Decide pela identidade, para a mesma mãe não sortear a cada quadro
                if chance < 1.0 && (*id as f32 * 0.618_034).fract() >= chance {
                    continue;
                }
                let mut n = amount as u32 + (fastrand::f32() < amount.fract()) as u32;
                if follow && !self.free {
                    n = n.min((max - mine().min(max)) as u32);
                }
                for _ in 0..n {
                    if self.list.len() < 20000 && (follow || self.list.len() < max) {
                        self.pending.push((i, if follow && !self.free { Some(*id) } else { None }, *pos));
                    }
                }
            }
        }
        for (i, id, pos) in std::mem::take(&mut self.pending) {
            self.spawn(i, o, Some((id, pos)));
        }
    }

    pub fn alive(&self) -> Vec<(u32, Vec3)> {
        self.list.iter().map(|p| (p.id, p.pos)).collect()
    }

    /// `mouse` está no espaço local do sistema. Sistemas filhos não emitem sozinhos.
    pub fn step(&mut self, dt: f32, o: &Override, mouse: Vec3, bass: f32, emits: bool) {
        self.age += dt;
        if emits {
            self.born.clear();
        }
        self.died.clear();
        for p in &mut self.points {
            if p.follow {
                p.offset = mouse;
            }
        }
        let max = ((self.max as f32 * o.count) as usize).clamp(1, 20000);
        for i in 0..if emits { self.emitters.len() } else { 0 } {
            let e = &mut self.emitters[i];
            let mut n = std::mem::take(&mut e.burst);
            if e.duration <= 0.0 || self.age < e.duration {
                let level = if e.audio > 0.0 { bass } else { 1.0 };
                e.debt = (e.debt + e.rate * o.rate * o.count.max(0.0) * level * dt).min(max as f32);
                n += e.debt as u32;
                e.debt = e.debt.fract();
            }
            for _ in 0..n {
                if self.list.len() >= max {
                    break;
                }
                self.spawn(i, o, None);
            }
        }
        let age = self.age;
        let points = &self.points;
        let list = &mut self.list;
        list.iter_mut().for_each(|p| p.age += dt);
        // Uma operação por vez sobre todas: o que é igual para todas é calculado uma vez só
        for op in &self.ops {
            match op {
                Op::Move { gravity, drag } => {
                    let (g, k) = (*gravity * dt * o.speed, (-drag * dt).exp());
                    for p in list.iter_mut() {
                        p.vel = (p.vel + g) * k;
                        p.pos += p.vel * dt;
                    }
                }
                Op::Spin { force, drag } => {
                    let (f, k) = (force * dt, (-drag * dt).exp());
                    for p in list.iter_mut() {
                        p.spin = (p.spin + f) * k;
                        p.rot += p.spin * dt;
                    }
                }
                Op::Turbulence { scale, time, speed, mask } => {
                    let (k, t, by) = (*scale * 2.0, age * time * 0.1, *mask * dt * o.speed);
                    for p in list.iter_mut() {
                        p.vel += swirl(p.pos * k + Vec3::splat(p.seed), t) * by * lerp(*speed, p.seed);
                    }
                }
                Op::Attract { point, origin, scale, threshold } => {
                    let to = points[*point].offset + *origin;
                    for p in list.iter_mut() {
                        let d = to - p.pos;
                        let l = d.length();
                        if l < *threshold && l > 0.01 {
                            p.vel += d / l * *scale * dt;
                        }
                    }
                }
                Op::Vortex { point, inner, outer, speed } => {
                    let center = points[*point].offset;
                    for p in list.iter_mut() {
                        let d = p.pos - center;
                        let l = d.length().max(0.01);
                        let k = ((l - inner) / (outer - inner).max(0.01)).clamp(0.0, 1.0);
                        p.vel += Vec3::new(-d.y, d.x, 0.0) / l * lerp(*speed, k) * dt;
                    }
                }
                Op::WavePos(w) => {
                    for p in list.iter_mut() {
                        let (f, a) = w.angle(p);
                        p.pos += w.mask * -sin(a) * f * lerp(w.scale, p.seed) * dt;
                    }
                }
                _ => {}
            }
        }
        if let Style::Ribbon(len) = self.style {
            let every = len / 12.0;
            for p in &mut self.list {
                p.trail.retain(|t| p.age - t.1 <= len);
                if p.trail.last().is_none_or(|t| p.age - t.1 >= every) {
                    p.trail.push((p.pos, p.age));
                }
            }
        }
        let (died, parents) = (&mut self.died, &self.parents);
        self.list.retain(|p| {
            let keep = p.age < p.life && p.pos.is_finite() && p.anchor.is_none_or(|a| parents.contains_key(&a));
            if !keep && p.pos.is_finite() {
                died.push(p.pos);
            }
            keep
        });
    }

    pub fn sprites(&self, o: &Override, m: &Mat4) -> Vec<Sprite> {
        let scale = (m.x_axis.truncate().length() + m.y_axis.truncate().length()) * 0.5;
        let turn = m.x_axis.y.atan2(m.x_axis.x);
        let mut all = Vec::with_capacity(self.list.len());
        for p in &self.list {
                let t = p.age / p.life;
                let (mut size, mut alpha, mut color) = (p.size * o.size, p.alpha * o.alpha, p.color);
                if let Some(c) = o.color {
                    color = c;
                }
                for op in &self.ops {
                    match op {
                        Op::Fade(i, out) => {
                            if *i > 0.0 {
                                alpha *= (t / i).min(1.0);
                            }
                            if t > *out && *out < 1.0 {
                                alpha *= 1.0 - (t - out) / (1.0 - out);
                            }
                        }
                        Op::Size(f) => size *= f.at(t)[0],
                        Op::Alpha(f) => alpha *= f.at(t)[0],
                        Op::Color(f) => {
                            let c = f.at(t);
                            color = std::array::from_fn(|i| color[i] * c[i]);
                        }
                        Op::WaveAlpha(w) => alpha *= lerp(w.scale, cos(w.angle(p).1) * 0.5 + 0.5),
                        Op::WaveSize(w) => size *= lerp(w.scale, cos(w.angle(p).1) * 0.5 + 0.5),
                        _ => {}
                    }
                }
                let v = m.transform_vector3(p.vel);
                let axis = match self.style {
                    Style::Trail(len, max) => {
                        let speed = v.length();
                        let k = (speed * len).min(max * size * scale) / speed.max(0.001);
                        [v.x * k, v.y * k]
                    }
                    _ => [0.0; 2],
                };
                let base = p.anchor.and_then(|a| self.parents.get(&a)).copied().unwrap_or(Vec3::ZERO);
                let head = Sprite {
                    center: m.transform_point3(p.pos + base),
                    size: size * scale,
                    axis,
                    rot: p.rot + turn,
                    color: [color[0], color[1], color[2], alpha.clamp(0.0, 1.0)],
                    phase: match self.mode {
                        FrameMode::Random => p.seed,
                        FrameMode::Sequence(k) => (t * k.max(0.0)).fract(),
                    },
                    span: [0.0, 1.0],
                };
                let Style::Ribbon(len) = self.style else {
                    all.push(head);
                    continue;
                };
                // Da cabeça para a cauda, um trecho por posição guardada
                let (mut from, mut s0) = (head.center, 0.0);
                for (at, when) in p.trail.iter().rev() {
                    let (to, s1) = (m.transform_point3(*at + base), ((p.age - when) / len).min(1.0));
                    let d = from - to;
                    if d.truncate().length_squared() > 0.01 {
                        all.push(Sprite { center: from, axis: [d.x, d.y], span: [s0, s1], ..head });
                    }
                    (from, s0) = (to, s1);
                }
        }
        all
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trigger {
    Always,
    Follow,
    Birth,
    Death,
}

pub struct Child {
    pub file: String,
    pub trigger: Trigger,
    pub chance: f32,
    pub origin: Vec3,
    pub scale: Vec3,
    pub max: Option<f32>,
}

pub fn children(d: &Value) -> Vec<Child> {
    list(&d["children"])
        .filter_map(|c| {
            Some(Child {
                file: c["name"].as_str()?.to_string(),
                trigger: match c["type"].as_str() {
                    Some("eventfollow") => Trigger::Follow,
                    Some("eventspawn") => Trigger::Birth,
                    Some("eventdeath") => Trigger::Death,
                    _ => Trigger::Always,
                },
                chance: num(&c["probability"], 1.0),
                origin: vec3(&c["origin"], [0.0; 3]).into(),
                scale: vec3(&c["scale"], [1.0; 3]).into(),
                max: nums(&c["maxcount"]).first().copied(),
            })
        })
        .collect()
}

pub fn overrides(v: &Value) -> Override {
    let mut o = Override::none();
    let get = |k: &str| num(&v[k], 1.0).max(0.0);
    (o.alpha, o.count, o.lifetime) = (get("alpha"), get("count"), get("lifetime"));
    (o.rate, o.size, o.speed) = (get("rate"), get("size"), get("speed"));
    if nums(&v["colorn"]).len() == 3 {
        o.color = Some(vec3(&v["colorn"], [1.0; 3]));
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fast_sine_is_close() {
        for i in -4000..4000 {
            let x = i as f32 * 0.037;
            assert!((sin(x) - x.sin()).abs() < 2e-4, "{x}");
            assert!((cos(x) - x.cos()).abs() < 2e-4, "{x}");
        }
    }

    #[test]
    fn children_follow_and_die_with_the_parent() {
        let parent = json!({"maxcount": 2, "emitter": [{"name": "boxrandom", "rate": 100, "distancemax": "9 9 0"}],
            "initializer": [{"name": "lifetimerandom", "min": 1, "max": 1}]});
        let child = json!({"maxcount": 1, "emitter": [{"name": "boxrandom", "rate": 1000, "distancemax": "0 0 0"}],
            "initializer": [{"name": "lifetimerandom", "min": 50, "max": 50}]});
        let (mut a, mut b, o) = (System::new(&parent), System::new(&child), Override::none());
        a.step(0.1, &o, Vec3::ZERO, 0.0, true);
        for _ in 0..3 {
            b.parents = a.alive().into_iter().collect();
            b.emit_from(&a.alive(), true, 1.0, 0.1, &o);
            b.step(0.1, &o, Vec3::ZERO, 0.0, false);
        }
        assert_eq!(b.sprites(&o, &Mat4::IDENTITY).len(), 2);
        b.parents.clear();
        b.step(0.1, &o, Vec3::ZERO, 0.0, false);
        assert!(b.sprites(&o, &Mat4::IDENTITY).is_empty());
    }

    #[test]
    fn respects_limits_and_lifetime() {
        let d = json!({"maxcount": 10, "emitter": [{"name": "boxrandom", "rate": 1000, "distancemax": "10 10 0"}],
            "initializer": [{"name": "lifetimerandom", "min": 1, "max": 1}],
            "operator": [{"name": "movement", "gravity": "0 -10 0"}, {"name": "alphafade", "fadeintime": 0.1, "fadeouttime": 0.9}]});
        let (mut s, o) = (System::new(&d), Override::none());
        s.step(0.1, &o, Vec3::ZERO, 0.0, true);
        assert_eq!(s.sprites(&o, &Mat4::IDENTITY).len(), 10);
        s.emitters.clear();
        for _ in 0..11 {
            s.step(0.1, &o, Vec3::ZERO, 0.0, true);
        }
        assert!(s.sprites(&o, &Mat4::IDENTITY).is_empty());
    }
}
