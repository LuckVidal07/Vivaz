//! Shaders GLSL no estilo Shadertoy, com buffers, áudio e propriedades do usuário.

use crate::lang::{tr, trf};
use super::{Content, Frame, UPSCALE};
use crate::{
    audio::{Audio, BINS},
    config::Props,
    gfx::{Gl, Painter, Program, Target, Texture, FULLSCREEN_VERT},
    manifest::{parse_color, PropDef, PropKind, PropValue, Wallpaper},
};
use anyhow::{bail, Context, Result};
use chrono::{Datelike, Timelike};
use glow::HasContext;
use std::{collections::BTreeMap, path::Path};

const HEADER: &str = "#version 300 es
precision highp float;
precision highp int;
precision highp sampler2D;
uniform vec3 iResolution;
uniform float iTime;
uniform float iTimeDelta;
uniform float iFrameRate;
uniform int iFrame;
uniform vec4 iMouse;
uniform vec4 iDate;
uniform float iSampleRate;
uniform float iChannelTime[4];
uniform vec3 iChannelResolution[4];
uniform sampler2D iChannel0;
uniform sampler2D iChannel1;
uniform sampler2D iChannel2;
uniform sampler2D iChannel3;
uniform sampler2D iAudio;
uniform float iBass;
uniform float iMid;
uniform float iTreble;
uniform float iVolume;
";

enum Channel {
    None,
    Image(Texture),
    Buffer(usize),
    Audio,
}

pub struct Pass {
    program: Program,
    channels: [Channel; 4],
    uses_audio: bool,
}

/// Textura 512x2 no formato do Shadertoy: linha 0 = espectro, linha 1 = onda.
pub struct AudioTexture(Texture);

impl AudioTexture {
    pub fn new(gl: &Gl) -> Result<Self> {
        Ok(Self(Texture::new(gl, BINS as u32, 2, None)?))
    }

    pub fn update(&self, a: &Audio) {
        let px: Vec<u8> = a
            .spectrum
            .iter()
            .chain(&a.wave)
            .flat_map(|v| {
                let b = (v * 255.0) as u8;
                [b, b, b, 255]
            })
            .collect();
        self.0.upload(&px);
    }
}

impl Pass {
    pub fn load(
        gl: &Gl,
        w: &Wallpaper,
        file: &Path,
        channels: &[String],
        buffers: usize,
        keep_alpha: bool,
    ) -> Result<Self> {
        let path = w.resolve(file)?;
        let src = std::fs::read_to_string(&path).with_context(|| trf!("lendo {}", "reading {}", path.display()))?;
        let full = wrap_source(&src, &w.manifest.properties, keep_alpha)
            .with_context(|| trf!("em {}", "in {}", file.display()))?;
        let program =
            Program::new(gl, FULLSCREEN_VERT, &full).with_context(|| trf!("em {}", "in {}", file.display()))?;
        if channels.len() > 4 {
            bail!(tr!("no máximo 4 canais por shader", "at most 4 channels per shader"));
        }
        let mut list = [Channel::None, Channel::None, Channel::None, Channel::None];
        for (slot, c) in list.iter_mut().zip(channels) {
            *slot = match c.as_str() {
                "" => Channel::None,
                "audio" => Channel::Audio,
                s => match s.strip_prefix("buffer:") {
                    Some(n) => {
                        let n: usize = n.parse().with_context(|| trf!("canal inválido: {s}", "invalid channel: {s}"))?;
                        if n >= buffers {
                            bail!(trf!("canal \"{s}\": esse buffer não existe", "channel \"{s}\": that buffer does not exist"));
                        }
                        Channel::Buffer(n)
                    }
                    None => {
                        let t = Texture::from_file(gl, &w.resolve(Path::new(s))?)?;
                        t.set_repeat();
                        Channel::Image(t)
                    }
                },
            };
        }
        let uses_audio = ["iAudio", "iBass", "iMid", "iTreble", "iVolume"].iter().any(|u| src.contains(u))
            || list.iter().any(|c| matches!(c, Channel::Audio));
        Ok(Self { program, channels: list, uses_audio })
    }

    pub fn uses_audio(&self) -> bool {
        self.uses_audio
    }

    /// Executa o shader no alvo atual, que tem `size` pixels.
    pub fn run(&self, p: &Painter, f: &Frame, size: [u32; 2], props: &Props, audio: &AudioTexture, buffers: &[Buffer]) {
        let prog = &self.program;
        let (w, h) = (size[0] as f32, size[1] as f32);
        prog.bind();
        prog.set("iResolution", &[w, h, 1.0]);
        let time = f.shader_time;
        prog.set("iTime", &[time]);
        prog.set("iTimeDelta", &[f.dt]);
        prog.set("iFrameRate", &[1.0 / f.dt.max(1e-3)]);
        prog.set_int("iFrame", f.index as i32);
        prog.set("iSampleRate", &[44100.0]);
        let mouse = [f.pointer[0] * w, (1.0 - f.pointer[1]) * h];
        let click = if f.pressed { mouse } else { [0.0; 2] };
        prog.set("iMouse", &[mouse[0], mouse[1], click[0], click[1]]);
        let now = chrono::Local::now();
        prog.set(
            "iDate",
            &[now.year() as f32, now.month0() as f32, now.day() as f32, now.num_seconds_from_midnight() as f32],
        );
        for (name, v) in [
            ("iBass", f.audio.bass),
            ("iMid", f.audio.mid),
            ("iTreble", f.audio.treble),
            ("iVolume", f.audio.volume),
        ] {
            prog.set(name, &[v]);
        }
        for (name, v) in props {
            match v {
                PropValue::Number(n) => prog.set(name, &[*n as f32]),
                PropValue::Bool(b) => prog.set_int(name, *b as i32),
                PropValue::Text(t) => prog.set(name, &parse_color(t).unwrap_or_default()),
            }
        }
        let mut res = [0f32; 12];
        for (i, c) in self.channels.iter().enumerate() {
            let tex = match c {
                Channel::None => None,
                Channel::Image(t) => Some(t),
                Channel::Buffer(n) => buffers.get(*n).map(|b| &b.front().tex),
                Channel::Audio => Some(&audio.0),
            };
            if let Some(t) = tex {
                res[i * 3..i * 3 + 3].copy_from_slice(&[t.width as f32, t.height as f32, 1.0]);
            }
            bind_texture(&p.gl, i as u32, tex);
            prog.set_int(["iChannel0", "iChannel1", "iChannel2", "iChannel3"][i], i as i32);
        }
        bind_texture(&p.gl, 4, Some(&audio.0));
        prog.set_int("iAudio", 4);
        prog.set_vec3s("iChannelResolution", &res);
        prog.set_floats("iChannelTime", &[time; 4]);
        p.fullscreen();
        unsafe { p.gl.active_texture(glow::TEXTURE0) };
    }
}

fn bind_texture(gl: &Gl, unit: u32, t: Option<&Texture>) {
    unsafe {
        gl.active_texture(glow::TEXTURE0 + unit);
        gl.bind_texture(glow::TEXTURE_2D, t.map(|t| t.id));
    }
}

fn wrap_source(src: &str, props: &BTreeMap<String, PropDef>, keep_alpha: bool) -> Result<String> {
    if !src.contains("mainImage") {
        bail!(tr!("o shader precisa definir `void mainImage(out vec4 fragColor, in vec2 fragCoord)`", "the shader must define `void mainImage(out vec4 fragColor, in vec2 fragCoord)`"));
    }
    let mut s = String::from(HEADER);
    for (name, def) in props {
        let ty = match def.kind {
            PropKind::Float { .. } => "float",
            PropKind::Bool { .. } => "bool",
            PropKind::Color { .. } => "vec3",
            PropKind::Choice { .. } | PropKind::Text { .. } | PropKind::File { .. } => continue, // GLSL não tem texto
        };
        s += &format!("uniform {ty} {name};\n");
    }
    s += "#line 1\n";
    s += src;
    s += "\nout vec4 vivazColor;\nvoid main() {\n    vec4 c = vec4(0.0, 0.0, 0.0, 1.0);\n    mainImage(c, gl_FragCoord.xy);\n";
    s += if keep_alpha { "    vivazColor = c;\n}\n" } else { "    vivazColor = vec4(c.rgb, 1.0);\n}\n" };
    Ok(s)
}

/// Par de texturas: lê o quadro anterior enquanto escreve o novo.
pub struct Buffer {
    targets: [Target; 2],
    front: usize,
}

impl Buffer {
    fn new(gl: &Gl, w: u32, h: u32) -> Result<Self> {
        Ok(Self { targets: [Target::new_float(gl, w, h)?, Target::new_float(gl, w, h)?], front: 0 })
    }

    fn front(&self) -> &Target {
        &self.targets[self.front]
    }
}

pub struct ShaderWallpaper {
    gl: Gl,
    main: Pass,
    buffer_passes: Vec<Pass>,
    buffers: Vec<Buffer>,
    /// Alvo intermediário quando a escala de renderização é menor que 1
    scaled: Option<Target>,
    size: [u32; 2],
    index: u32,
    props: Props,
    audio: AudioTexture,
}

impl ShaderWallpaper {
    pub fn new(gl: &Gl, w: &Wallpaper, props: &Props) -> Result<Self> {
        let m = &w.manifest;
        let file = m.file.as_deref().context(tr!("o manifesto não define \"file\"", "the manifest does not set \"file\""))?;
        let n = m.buffers.len();
        let buffer_passes = m
            .buffers
            .iter()
            .map(|b| Pass::load(gl, w, &b.file, &b.channels, n, true))
            .collect::<Result<_>>()?;
        Ok(Self {
            gl: gl.clone(),
            main: Pass::load(gl, w, file, &m.channels, n, false)?,
            buffer_passes,
            buffers: vec![],
            scaled: None,
            size: [0; 2],
            index: 0,
            props: props.clone(),
            audio: AudioTexture::new(gl)?,
        })
    }

    fn resize(&mut self, size: [u32; 2], output: [u32; 2]) -> Result<()> {
        if self.size == size && (size == output) == self.scaled.is_none() {
            return Ok(());
        }
        let [w, h] = size;
        self.scaled = if size == output { None } else { Some(Target::new(&self.gl, w, h)?) };
        self.buffers = (0..self.buffer_passes.len()).map(|_| Buffer::new(&self.gl, w, h)).collect::<Result<_>>()?;
        self.size = size;
        self.index = 0;
        Ok(())
    }
}

impl Content for ShaderWallpaper {
    fn pending(&self) -> bool {
        true
    }

    fn draw(&mut self, p: &Painter, f: &Frame) -> Result<()> {
        let s = f.settings.render_scale;
        let size = f.size.map(|v| ((v as f32 * s).round() as u32).max(1));
        self.resize(size, f.size)?;
        if self.wants_audio() {
            self.audio.update(f.audio);
        }
        let f = &Frame { index: self.index, ..*f };
        self.index = self.index.wrapping_add(1);

        for i in 0..self.buffer_passes.len() {
            let back = 1 - self.buffers[i].front;
            p.begin(Some(self.buffers[i].targets[back].fbo), size[0], size[1]);
            self.buffer_passes[i].run(p, f, size, &self.props, &self.audio, &self.buffers);
            self.buffers[i].front = back;
        }
        let fbo = self.scaled.as_ref().map_or(f.fbo, |t| Some(t.fbo));
        p.begin(fbo, size[0], size[1]);
        self.main.run(p, f, size, &self.props, &self.audio, &self.buffers);
        if let Some(t) = &self.scaled {
            p.begin(f.fbo, f.size[0], f.size[1]);
            p.blit(&t.tex, f.screen(), UPSCALE, true);
        }
        Ok(())
    }

    fn set_props(&mut self, props: &Props) -> Result<()> {
        self.props = props.clone();
        Ok(())
    }

    fn wants_audio(&self) -> bool {
        self.main.uses_audio || self.buffer_passes.iter().any(|b| b.uses_audio)
    }
}
