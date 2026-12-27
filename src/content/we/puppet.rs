//! Malhas com esqueleto (`.mdl`), usadas para deformar imagens.

use anyhow::{bail, Context, Result};
use glam::{EulerRot, Mat4, Quat, Vec3};
use std::{cell::RefCell, rc::Rc};

pub struct Vertex {
    pub pos: Vec3,
    pub uv: [f32; 2],
    bones: [u32; 4],
    weights: [f32; 4],
}

struct Bone {
    parent: Option<usize>,
    local: Mat4,
    inverse_bind: Mat4,
}

struct Animation {
    id: i64,
    fps: f32,
    length: f32,
    mirror: bool,
    single: bool,
    /// Por osso: posição, ângulos e escala em cada quadro
    tracks: Vec<Vec<[f32; 9]>>,
}

pub struct Puppet {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u16>,
    bones: Vec<Bone>,
    animations: Vec<Animation>,
    /// Pontos de fixação: nome, osso e matriz relativa a ele
    attachments: Vec<(String, usize, Mat4)>,
    /// Pose do quadro atual: várias camadas presas ao mesmo esqueleto a consultam
    pose: RefCell<(f64, Rc<Vec<Mat4>>)>,
}

pub struct Play {
    pub animation: i64,
    pub rate: f32,
    pub blend: f32,
    /// Soma a diferença em relação ao repouso, em vez de substituir a pose
    pub additive: bool,
}

struct Cur<'a>(&'a [u8], usize);

impl Cur<'_> {
    fn bytes(&mut self, n: usize) -> Result<&[u8]> {
        let b = self.0.get(self.1..self.1.saturating_add(n)).context("malha truncada")?;
        self.1 += n;
        Ok(b)
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    fn cstr(&mut self) -> Result<String> {
        let n = self.0.get(self.1..).and_then(|b| b.iter().position(|c| *c == 0)).context("malha truncada")?;
        let s = String::from_utf8_lossy(self.bytes(n)?).into_owned();
        self.1 += 1;
        Ok(s)
    }
}

fn f(b: &[u8], o: usize) -> f32 {
    f32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}
fn u(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

/// O cabeçalho cresceu entre versões: procura o bloco de vértices pela consistência dos dados.
fn mesh(d: &[u8], from: usize) -> Option<(Vec<Vertex>, Vec<u16>)> {
    for at in from..(from + 96).min(d.len().saturating_sub(4)) {
        let size = u(d, at) as usize;
        for stride in [52usize, 80, 84] {
            if size < stride * 3 || !size.is_multiple_of(stride) {
                continue;
            }
            let end = at + 4 + size;
            if end + 4 > d.len() {
                continue;
            }
            let n = size / stride;
            let isize = u(d, end) as usize;
            if isize < 6 || !isize.is_multiple_of(6) || end + 4 + isize > d.len() {
                continue;
            }
            let idx: Vec<u16> =
                d[end + 4..end + 4 + isize].chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
            if idx.iter().any(|i| *i as usize >= n) {
                continue;
            }
            let v = d[at + 4..end]
                .chunks_exact(stride)
                .map(|b| {
                    // posição no início; ossos, pesos e UV sempre no fim
                    let o = stride - 40;
                    Vertex {
                        pos: Vec3::new(f(b, 0), f(b, 4), f(b, 8)),
                        bones: std::array::from_fn(|k| u(b, o + k * 4)),
                        weights: std::array::from_fn(|k| f(b, o + 16 + k * 4)),
                        uv: [f(b, o + 32), f(b, o + 36)],
                    }
                })
                .collect::<Vec<_>>();
            if v.iter().all(|v| v.uv.iter().all(|c| (-4.0..4.0).contains(c)) && v.weights.iter().all(|w| (-0.01..1.01).contains(w))) {
                return Some((v, idx));
            }
        }
    }
    None
}

fn section(d: &[u8], tag: &[u8]) -> Option<usize> {
    d.windows(tag.len()).position(|w| w == tag)
}

impl Puppet {
    pub fn parse(d: &[u8]) -> Result<Self> {
        if !d.starts_with(b"MDLV") {
            bail!("não é uma malha");
        }
        let mut c = Cur(d, 9 + 12);
        c.cstr()?; // material
        let (vertices, indices) = mesh(d, c.1).context("formato de malha desconhecido")?;
        let mut p = Self { vertices, indices, bones: vec![], animations: vec![], attachments: vec![], pose: RefCell::new((f64::NAN, Rc::default())) };
        if let Err(e) = p.read_attachments(d) {
            log::debug!("pontos de fixação: {e:#}");
        }
        // Sem esqueleto legível, a malha ainda serve em repouso.
        if let Err(e) = p.skeleton(d).and_then(|_| p.read_animations(d)) {
            log::debug!("esqueleto: {e:#}");
            p.animations.clear();
        }
        Ok(p)
    }

    fn skeleton(&mut self, d: &[u8]) -> Result<()> {
        let Some(at) = section(d, b"MDLS") else { return Ok(()) };
        let mut c = Cur(d, at + 9);
        c.u32()?;
        let n = c.u16()?;
        c.u16()?;
        let mut world: Vec<Mat4> = vec![];
        for i in 0..n as usize {
            c.cstr()?;
            c.u32()?;
            let parent = c.u32()? as usize;
            if c.u32()? != 64 {
                bail!("matriz de osso inesperada");
            }
            let mut m = [0f32; 16];
            for x in &mut m {
                *x = c.f32()?;
            }
            c.cstr()?;
            let local = Mat4::from_cols_array(&m);
            let parent = (parent < i).then_some(parent);
            let w = parent.map_or(local, |p| world[p] * local);
            world.push(w);
            self.bones.push(Bone { parent, local, inverse_bind: w.inverse() });
        }
        Ok(())
    }

    fn read_attachments(&mut self, d: &[u8]) -> Result<()> {
        let Some(at) = section(d, b"MDAT") else { return Ok(()) };
        let mut c = Cur(d, at + 9);
        c.u32()?;
        for _ in 0..c.u16()? {
            let bone = c.u16()? as usize;
            let name = c.cstr()?;
            let mut m = [0f32; 16];
            for x in &mut m {
                *x = c.f32()?;
            }
            self.attachments.push((name, bone, Mat4::from_cols_array(&m)));
        }
        Ok(())
    }

    fn read_animations(&mut self, d: &[u8]) -> Result<()> {
        let Some(at) = section(d, b"MDLA") else { return Ok(()) };
        let mut c = Cur(d, at + 9);
        c.u32()?;
        let n = c.u32()?;
        for _ in 0..n.min(1024) {
            let mut id = 0;
            while id == 0 {
                id = c.u32()?;
            }
            c.u32()?;
            let mut name = c.cstr()?;
            if name.is_empty() {
                name = c.cstr()?;
            }
            let mode = c.cstr()?;
            let (fps, length) = (c.f32()?, c.u32()? as f32);
            c.u32()?;
            let bones = c.u32()?;
            if bones as usize != self.bones.len() || !(0.1..=1000.0).contains(&fps) {
                bail!("animação \"{name}\" incompatível");
            }
            let mut tracks = vec![];
            for _ in 0..bones {
                c.u32()?;
                let size = c.u32()? as usize;
                tracks.push(c.bytes(size)?.chunks_exact(36).map(|b| std::array::from_fn(|k| f(b, k * 4))).collect());
            }
            self.animations.push(Animation {
                id: id as i64,
                fps,
                length: length.max(1.0),
                mirror: mode == "mirror",
                single: mode == "single",
                tracks,
            });
            // Eventos e dados extras variam entre versões: procura a próxima animação plausível.
            if self.animations.len() < n as usize && !self.resync(&mut c) {
                bail!("animações extras ignoradas");
            }
        }
        Ok(())
    }

    fn resync(&self, c: &mut Cur) -> bool {
        let start = c.1;
        for skip in 0..256 {
            let mut t = Cur(c.0, start + skip);
            let ok = (|| -> Result<bool> {
                let id = t.u32()?;
                if id == 0 || id > 1 << 24 || t.u32()? > 1 << 16 {
                    return Ok(false);
                }
                let mut s = t.cstr()?;
                if s.is_empty() {
                    s = t.cstr()?;
                }
                let mode = t.cstr()?;
                let _ = s;
                Ok(matches!(mode.as_str(), "loop" | "mirror" | "single") && (0.1..=1000.0).contains(&t.f32()?))
            })();
            if matches!(ok, Ok(true)) {
                c.1 = start + skip;
                return true;
            }
        }
        false
    }

    pub fn animated(&self) -> bool {
        !self.animations.is_empty()
    }

    /// Matriz do ponto de fixação no instante `t`, no espaço da malha.
    pub fn attachment(&self, name: &str, plays: &[Play], t: f64) -> Option<Mat4> {
        let (_, bone, m) = self.attachments.iter().find(|a| a.0 == name)?;
        Some(*self.world(plays, t).get(*bone)? * *m)
    }

    /// Matriz de cada osso no instante `t`.
    fn world(&self, plays: &[Play], t: f64) -> Rc<Vec<Mat4>> {
        if self.pose.borrow().0 != t {
            let new = Rc::new(self.compute(plays, t));
            self.pose.replace((t, new));
        }
        self.pose.borrow().1.clone()
    }

    fn compute(&self, plays: &[Play], t: f64) -> Vec<Mat4> {
        let mut locals: Vec<(Vec3, Quat, Vec3)> = self
            .bones
            .iter()
            .map(|b| {
                let (s, r, p) = b.local.to_scale_rotation_translation();
                (p, r, s)
            })
            .collect();
        for play in plays {
            let Some(a) = self.animations.iter().find(|a| a.id == play.animation) else { continue };
            let frame = (t * play.rate as f64 * a.fps as f64) as f32;
            let len = a.length;
            let pos = if a.single {
                frame.min(len)
            } else if a.mirror {
                let x = frame.rem_euclid(len * 2.0);
                if x > len { len * 2.0 - x } else { x }
            } else {
                frame.rem_euclid(len)
            };
            for ((l, rest), track) in locals.iter_mut().zip(&self.bones).zip(&a.tracks) {
                let Some(last) = track.len().checked_sub(1) else { continue };
                let i = (pos as usize).min(last);
                let (k0, k1, k) = (&track[i], &track[(i + 1).min(last)], pos.fract());
                let key = |k: &[f32; 9]| {
                    (
                        Vec3::new(k[0], k[1], k[2]),
                        Quat::from_euler(EulerRot::ZYX, k[5], k[4], k[3]),
                        Vec3::new(k[6], k[7], k[8]),
                    )
                };
                let (a, b) = (key(k0), key(k1));
                let w = play.blend.clamp(0.0, 1.0);
                let (pos, rot, scale) = (a.0.lerp(b.0, k), a.1.slerp(b.1, k), a.2.lerp(b.2, k));
                if play.additive {
                    let (rs, rr, rp) = rest.local.to_scale_rotation_translation();
                    l.0 += (pos - rp) * w;
                    l.1 = (l.1 * Quat::IDENTITY.slerp(rr.inverse() * rot, w)).normalize();
                    l.2 += (scale - rs) * w;
                    continue;
                }
                l.0 = l.0.lerp(pos, w);
                l.1 = l.1.slerp(rot, w);
                l.2 = l.2.lerp(scale, w);
            }
        }
        let mut world: Vec<Mat4> = Vec::with_capacity(self.bones.len());
        for (b, (p, r, s)) in self.bones.iter().zip(&locals) {
            let m = Mat4::from_scale_rotation_translation(*s, *r, *p);
            world.push(b.parent.map_or(m, |q| world[q] * m));
        }
        world
    }

    /// Posições dos vértices no instante `t`.
    pub fn pose(&self, plays: &[Play], t: f64) -> Vec<Vec3> {
        let world = self.world(plays, t);
        let skin: Vec<Mat4> = world.iter().zip(&self.bones).map(|(w, b)| *w * b.inverse_bind).collect();
        self.vertices
            .iter()
            .map(|v| {
                let mut out = Vec3::ZERO;
                let mut total = 0.0;
                for (b, w) in v.bones.iter().zip(v.weights) {
                    if let Some(m) = skin.get(*b as usize).filter(|_| w > 0.0) {
                        out += m.transform_point3(v.pos) * w;
                        total += w;
                    }
                }
                if total > 0.001 { out / total } else { v.pos }
            })
            .collect()
    }
}
