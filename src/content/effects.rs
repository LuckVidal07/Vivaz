//! Efeitos que se aplicam em sequência às camadas de uma cena nativa.

use crate::{
    config::Fit,
    gfx::{Gl, Painter, Program, Target, Texture, FULLSCREEN_VERT},
    lang::{trf, Pair},
    manifest::parse_color,
};
use anyhow::{Context, Result};
use glow::HasContext;
use serde::Deserialize;
use std::{collections::HashMap, path::PathBuf, rc::Rc};

pub struct Param {
    pub name: &'static str,
    pub label: Pair,
    pub min: f32,
    pub max: f32,
    pub default: f32,
}

pub struct EffectDef {
    pub id: &'static str,
    pub label: Pair,
    pub params: &'static [Param],
    /// Cor padrão, se o efeito usa uma
    pub color: Option<&'static str>,
    source: &'static str,
}

const fn p(name: &'static str, label: Pair, min: f32, max: f32, default: f32) -> Param {
    Param { name, label, min, max, default }
}

/// `src(uv)` lê a camada (alfa pré-multiplicado, v = 0 no topo); `m` é a máscara no ponto.
pub const EFFECTS: &[EffectDef] = &[
    EffectDef {
        id: "ondas",
        label: ["Ondas", "Waves"],
        color: None,
        params: &[p("forca", ["Força", "Strength"], 0.0, 1.0, 0.25), p("velocidade", ["Velocidade", "Speed"], 0.0, 10.0, 2.0), p("escala", ["Escala", "Scale"], 1.0, 100.0, 20.0), p("angulo", ["Direção", "Direction"], 0.0, 360.0, 0.0)],
        source: "vec2 d = vec2(cos(radians(angulo)), sin(radians(angulo)));
            float w = sin(uTime * velocidade + dot(uv * aspect, d) * escala);
            return src(uv + vec2(-d.y, d.x) * w * forca * forca * 0.08 * m);",
    },
    EffectDef {
        id: "folhagem",
        label: ["Balanço de folhagem", "Foliage sway"],
        color: None,
        params: &[p("forca", ["Força", "Strength"], 0.0, 1.0, 0.35), p("velocidade", ["Velocidade", "Speed"], 0.0, 5.0, 1.0), p("escala", ["Variação", "Variation"], 1.0, 20.0, 5.0)],
        source: "float n = noise(uv * aspect * escala) * 6.28;
            float t = uTime * velocidade;
            vec2 o = vec2(sin(t + n) + 0.5 * sin(t * 2.3 + n * 1.7), 0.35 * cos(t * 1.3 + n));
            return src(uv + o * forca * 0.012 * m);",
    },
    EffectDef {
        id: "agua",
        label: ["Ondulação de água", "Water ripples"],
        color: None,
        params: &[p("forca", ["Força", "Strength"], 0.0, 1.0, 0.3), p("velocidade", ["Velocidade", "Speed"], 0.0, 5.0, 1.0), p("escala", ["Escala", "Scale"], 1.0, 60.0, 18.0)],
        source: "vec2 q = uv * aspect * escala * vec2(1.0, 2.2);
            float t = uTime * velocidade * 0.6;
            float a = noise(q + vec2(t, t * 0.7)) + noise(q * 1.7 - vec2(t * 0.8, t));
            float b = noise(q + 17.0 - vec2(t * 0.6, t)) + noise(q * 1.9 + 9.0 + vec2(t, t * 0.5));
            return src(uv + (vec2(a, b) - 1.0) * forca * 0.03 * m);",
    },
    EffectDef {
        id: "fluxo",
        label: ["Fluxo", "Flow"],
        color: None,
        params: &[p("angulo", ["Direção", "Direction"], 0.0, 360.0, 0.0), p("velocidade", ["Velocidade", "Speed"], 0.0, 3.0, 0.4), p("distancia", ["Distância", "Distance"], 0.0, 0.3, 0.06)],
        source: "vec2 d = vec2(cos(radians(angulo)), sin(radians(angulo))) * distancia / aspect * m;
            float a = fract(uTime * velocidade), b = fract(a + 0.5);
            return mix(src(uv - d * (a - 0.5)), src(uv - d * (b - 0.5)), abs(a * 2.0 - 1.0));",
    },
    EffectDef {
        id: "tremor",
        label: ["Tremor", "Shake"],
        color: None,
        params: &[p("forca", ["Força", "Strength"], 0.0, 1.0, 0.2), p("velocidade", ["Velocidade", "Speed"], 0.0, 20.0, 6.0)],
        source: "float t = uTime * velocidade;
            vec2 o = vec2(noise(vec2(t, 1.0)), noise(vec2(3.0, t))) - 0.5;
            return src(uv + o * forca * 0.05 * m);",
    },
    EffectDef {
        id: "rolagem",
        label: ["Rolagem", "Scrolling"],
        color: None,
        params: &[p("x", ["Horizontal", "Horizontal"], -1.0, 1.0, 0.05), p("y", ["Vertical", "Vertical"], -1.0, 1.0, 0.0)],
        source: "return mix(src(uv), src(fract(uv - vec2(x, y) * uTime)), m);",
    },
    EffectDef {
        id: "pulso",
        label: ["Pulso de luz", "Light pulse"],
        color: Some("#ffffff"),
        params: &[p("minimo", ["Brilho mínimo", "Minimum brightness"], 0.0, 2.0, 0.7), p("maximo", ["Brilho máximo", "Maximum brightness"], 0.0, 3.0, 1.3), p("velocidade", ["Velocidade", "Speed"], 0.0, 10.0, 1.5), p("musica", ["Reagir à música", "React to music"], 0.0, 1.0, 0.0)],
        source: "float k = mix(0.5 + 0.5 * sin(uTime * velocidade), uBass, musica);
            vec4 c = src(uv);
            return vec4(c.rgb * mix(vec3(1.0), color * mix(minimo, maximo, k), m), c.a);",
    },
    EffectDef {
        id: "raios",
        label: ["Raios de luz", "Light rays"],
        color: Some("#fff0d0"),
        params: &[p("centro_x", ["Centro X", "Center X"], -0.5, 1.5, 0.5), p("centro_y", ["Centro Y", "Center Y"], -0.5, 1.5, 0.0), p("intensidade", ["Intensidade", "Intensity"], 0.0, 3.0, 1.0), p("alcance", ["Alcance", "Reach"], 0.05, 1.0, 0.6), p("limiar", ["Limiar", "Threshold"], 0.0, 1.0, 0.55)],
        source: "vec2 c = vec2(centro_x, centro_y), d = (c - uv) * alcance / 40.0, q = uv + d * hash(uv * uRes);
            vec3 sum = vec3(0.0);
            for (int i = 0; i < 40; i++) {
                vec3 s = src(q).rgb;
                float n = noise((q - c) * 9.0 + uTime * 0.15) * 0.8 + 0.4;
                sum += s * smoothstep(limiar, limiar + 0.2, max(s.r, max(s.g, s.b))) * n * (1.0 - float(i) / 40.0) * mask(q);
                q += d;
            }
            vec4 b = src(uv);
            return vec4(b.rgb + sum / 14.0 * color * intensidade * b.a, b.a);",
    },
    EffectDef {
        id: "brilho",
        label: ["Brilho difuso", "Bloom"],
        color: None,
        params: &[p("intensidade", ["Intensidade", "Intensity"], 0.0, 3.0, 0.8), p("raio", ["Raio", "Radius"], 1.0, 80.0, 24.0), p("limiar", ["Limiar", "Threshold"], 0.0, 1.0, 0.6)],
        source: "vec3 sum = vec3(0.0);
            float t = 0.0;
            for (int i = 0; i < 48; i++) {
                float r = sqrt(float(i) + 0.5) / 6.93, a = float(i) * 2.39996;
                vec3 s = src(uv + vec2(cos(a), sin(a)) * r * raio / 1080.0 / aspect).rgb;
                float w = 1.0 - r * 0.8;
                sum += s * smoothstep(limiar, 1.0, max(s.r, max(s.g, s.b))) * w;
                t += w;
            }
            vec4 b = src(uv);
            return vec4(b.rgb + sum / t * intensidade * m * b.a, b.a);",
    },
    EffectDef {
        id: "desfoque",
        label: ["Desfoque", "Blur"],
        color: None,
        params: &[p("raio", ["Raio", "Radius"], 0.0, 60.0, 10.0)],
        source: "vec4 sum = vec4(0.0);
            float t = 0.0;
            for (int i = 0; i < 48; i++) {
                float r = sqrt(float(i) + 0.5) / 6.93, a = float(i) * 2.39996, w = exp(-2.0 * r * r);
                sum += src(uv + vec2(cos(a), sin(a)) * r * raio * m / 1080.0 / aspect) * w;
                t += w;
            }
            return sum / t;",
    },
    EffectDef {
        id: "cor",
        label: ["Ajuste de cor", "Color adjustment"],
        color: None,
        params: &[p("matiz", ["Matiz", "Hue"], -180.0, 180.0, 0.0), p("saturacao", ["Saturação", "Saturation"], 0.0, 3.0, 1.0), p("brilho", ["Brilho", "Brightness"], 0.0, 3.0, 1.0), p("contraste", ["Contraste", "Contrast"], 0.0, 3.0, 1.0)],
        source: "vec4 b = src(uv);
            vec3 c = b.rgb / max(b.a, 1e-4), k = vec3(0.57735);
            float h = radians(matiz);
            c = c * cos(h) + cross(k, c) * sin(h) + k * dot(k, c) * (1.0 - cos(h));
            c = mix(vec3(dot(c, vec3(0.2126, 0.7152, 0.0722))), c, saturacao);
            c = clamp((c * brilho - 0.5) * contraste + 0.5, 0.0, 1.0);
            return vec4(mix(b.rgb, c * b.a, m), b.a);",
    },
    EffectDef {
        id: "colorir",
        label: ["Colorir", "Colorize"],
        color: Some("#5c8cff"),
        params: &[p("quantidade", ["Quantidade", "Amount"], 0.0, 1.0, 0.5)],
        source: "vec4 b = src(uv);
            vec3 c = dot(b.rgb, vec3(0.2126, 0.7152, 0.0722)) * color * 1.6;
            return vec4(mix(b.rgb, min(c, vec3(b.a)), quantidade * m), b.a);",
    },
    EffectDef {
        id: "cromatica",
        label: ["Aberração cromática", "Chromatic aberration"],
        color: None,
        params: &[p("forca", ["Força", "Strength"], 0.0, 1.0, 0.3), p("musica", ["Reagir à música", "React to music"], 0.0, 1.0, 0.0)],
        source: "vec2 d = (uv - 0.5) * forca * 0.03 * m * mix(1.0, uBass * 2.0, musica);
            vec4 g = src(uv);
            return vec4(src(uv + d).r, g.g, src(uv - d).b, g.a);",
    },
    EffectDef {
        id: "granulado",
        label: ["Granulado de filme", "Film grain"],
        color: None,
        params: &[p("quantidade", ["Quantidade", "Amount"], 0.0, 1.0, 0.25)],
        source: "vec4 b = src(uv);
            float n = hash(floor(uv * uRes) + fract(uTime) * 91.7) - 0.5;
            return vec4(clamp(b.rgb + n * quantidade * 0.4 * m * b.a, 0.0, 1.0), b.a);",
    },
    EffectDef {
        id: "vinheta",
        label: ["Vinheta", "Vignette"],
        color: None,
        params: &[p("quantidade", ["Quantidade", "Amount"], 0.0, 1.0, 0.6), p("raio", ["Raio", "Radius"], 0.1, 1.5, 0.75)],
        source: "vec4 b = src(uv);
            float v = smoothstep(raio, raio * 0.35, length(uv - 0.5));
            return vec4(b.rgb * mix(1.0, v, quantidade * m), b.a);",
    },
    EffectDef {
        id: "crt",
        label: ["Tela antiga", "Old screen"],
        color: None,
        params: &[p("linhas", ["Linhas", "Lines"], 100.0, 1000.0, 400.0), p("quantidade", ["Quantidade", "Amount"], 0.0, 1.0, 0.4), p("curvatura", ["Curvatura", "Curvature"], 0.0, 1.0, 0.0)],
        source: "vec2 q = uv - 0.5;
            q *= 1.0 + dot(q, q) * curvatura * 0.5 * m;
            q += 0.5;
            vec4 b = src(q) * step(abs(q.x - 0.5), 0.5) * step(abs(q.y - 0.5), 0.5);
            float s = 0.5 + 0.5 * sin(q.y * linhas * 6.2832);
            float r = 0.96 + 0.04 * sin(q.y * 6.0 - uTime * 3.0);
            return vec4(b.rgb * mix(1.0, (0.55 + 0.45 * s) * r, quantidade * m), b.a);",
    },
    EffectDef {
        id: "falha",
        label: ["Falha digital", "Digital glitch"],
        color: None,
        params: &[p("forca", ["Força", "Strength"], 0.0, 1.0, 0.4), p("velocidade", ["Velocidade", "Speed"], 0.0, 10.0, 3.0), p("musica", ["Reagir à música", "React to music"], 0.0, 1.0, 0.0)],
        source: "float t = floor(uTime * velocidade * 4.0);
            float on = step(1.0 - forca * 0.6, hash(vec2(t, 7.0))) * mix(1.0, uBass * 1.5, musica);
            float row = floor(uv.y * (8.0 + 24.0 * hash(vec2(t, 1.0))));
            float o = (hash(vec2(row, t)) - 0.5) * step(0.6, hash(vec2(row, t + 5.0))) * 0.12 * on * m;
            vec4 g = src(uv + vec2(o, 0.0));
            return vec4(src(uv + vec2(o + 0.006 * on * m, 0.0)).r, g.g, src(uv + vec2(o - 0.006 * on * m, 0.0)).b, g.a);",
    },
    EffectDef {
        id: "opacidade",
        label: ["Recorte por máscara", "Mask cutout"],
        color: None,
        params: &[p("quantidade", ["Opacidade", "Opacity"], 0.0, 1.0, 1.0)],
        source: "return src(uv) * m * quantidade;",
    },
];

pub fn find(id: &str) -> Option<&'static EffectDef> {
    EFFECTS.iter().find(|e| e.id == id)
}

const HEADER: &str = "#version 300 es
precision highp float;
precision highp int;
uniform sampler2D uTex;
uniform sampler2D uMask;
uniform vec2 uRes;
uniform float uTime;
uniform float uBass;
uniform vec3 color;
out vec4 outColor;
#define aspect vec2(uRes.x / uRes.y, 1.0)
float hash(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}
float noise(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x), mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), f.x), f.y);
}
vec4 src(vec2 uv) { return texture(uTex, uv); }
float mask(vec2 uv) { return texture(uMask, uv).r; }
";

/// Uso de um efeito, como escrito na cena.
#[derive(Clone, Debug, Deserialize)]
pub struct EffectUse {
    #[serde(rename = "type")]
    pub kind: String,
    /// Imagem em tons de cinza: branco = efeito total
    pub mask: Option<PathBuf>,
    #[serde(default = "yes")]
    pub visible: bool,
    #[serde(flatten)]
    pub params: HashMap<String, toml::Value>,
}

fn yes() -> bool {
    true
}

impl EffectUse {
    pub fn wants_audio(&self) -> bool {
        self.visible && self.number("musica") > 0.0
    }

    fn number(&self, name: &str) -> f32 {
        match self.params.get(name) {
            Some(toml::Value::Float(f)) => *f as f32,
            Some(toml::Value::Integer(i)) => *i as f32,
            _ => find(&self.kind).and_then(|d| d.params.iter().find(|p| p.name == name)).map_or(0.0, |p| p.default),
        }
    }
}

pub struct Library {
    gl: Gl,
    programs: HashMap<&'static str, Rc<Program>>,
    white: Texture,
}

impl Library {
    pub fn new(gl: &Gl) -> Result<Self> {
        Ok(Self { gl: gl.clone(), programs: HashMap::new(), white: Texture::new(gl, 1, 1, Some(&[255; 4]))? })
    }

    /// Compila o efeito na primeira vez em que é usado.
    pub fn prepare(&mut self, id: &str) -> Result<()> {
        let def = find(id).with_context(|| {
            let all: Vec<_> = EFFECTS.iter().map(|e| e.id).collect();
            trf!("efeito \"{id}\" não existe (disponíveis: {})", "effect \"{id}\" does not exist (available: {})", all.join(", "))
        })?;
        if !self.programs.contains_key(def.id) {
            let mut s = String::from(HEADER);
            for p in def.params {
                s += &format!("uniform float {};\n", p.name);
            }
            s += &format!("vec4 fx(vec2 uv, float m) {{\n{}\n}}\n", def.source);
            s += "void main() { vec2 uv = gl_FragCoord.xy / uRes; outColor = fx(uv, mask(uv)); }\n";
            let program = Program::new(&self.gl, FULLSCREEN_VERT, &s).with_context(|| trf!("efeito {id}", "effect {id}"))?;
            self.programs.insert(def.id, Rc::new(program));
        }
        Ok(())
    }
}

/// Alvos onde os efeitos de uma camada se alternam.
#[derive(Default)]
pub struct Chain {
    targets: Option<[Target; 2]>,
    cur: usize,
}

impl Chain {
    /// Copia a imagem para a cadeia, em `size` pixels. `flipped` indica textura com a base na primeira linha.
    pub fn begin(&mut self, p: &Painter, source: &Texture, size: [u32; 2], flipped: bool) -> Result<()> {
        let size = size.map(|v| v.clamp(1, 8192));
        if self.targets.as_ref().map(|t| [t[0].tex.width, t[0].tex.height]) != Some(size) {
            let new = || Target::new(&p.gl, size[0], size[1]);
            self.targets = Some([new()?, new()?]);
        }
        self.cur = 0;
        p.begin(Some(self.targets.as_ref().unwrap()[0].fbo), size[0], size[1]);
        unsafe {
            p.gl.clear_color(0.0, 0.0, 0.0, 0.0);
            p.gl.clear(glow::COLOR_BUFFER_BIT);
        }
        // Desenhar em FBO inverte as linhas; a segunda inversão deixa o topo na primeira.
        p.blit(source, size.map(|v| v as f32), Fit::Stretch, !flipped);
        Ok(())
    }

    pub fn run(&mut self, p: &Painter, lib: &Library, e: &EffectUse, mask: Option<&Texture>, time: f32, bass: f32) {
        let (Some(def), Some(prog)) = (find(&e.kind), lib.programs.get(e.kind.as_str())) else { return };
        let t = self.targets.as_ref().unwrap();
        let (from, to) = (&t[self.cur].tex, &t[1 - self.cur]);
        p.begin(Some(to.fbo), to.tex.width, to.tex.height);
        prog.bind();
        prog.set("uRes", &[to.tex.width as f32, to.tex.height as f32]);
        prog.set("uTime", &[time]);
        prog.set("uBass", &[bass]);
        prog.set_int("uTex", 0);
        prog.set_int("uMask", 1);
        for x in def.params {
            prog.set(x.name, &[e.number(x.name)]);
        }
        if let Some(d) = def.color {
            let c = e.params.get("color").and_then(|c| parse_color(c.as_str()?));
            prog.set("color", &c.or(parse_color(d)).unwrap_or([1.0; 3]));
        }
        unsafe {
            p.gl.active_texture(glow::TEXTURE1);
            p.gl.bind_texture(glow::TEXTURE_2D, Some(mask.unwrap_or(&lib.white).id));
            p.gl.active_texture(glow::TEXTURE0);
            p.gl.bind_texture(glow::TEXTURE_2D, Some(from.id));
        }
        p.fullscreen();
        self.cur = 1 - self.cur;
    }

    /// Resultado, com o topo na primeira linha.
    pub fn result(&self) -> &Texture {
        &self.targets.as_ref().unwrap()[self.cur].tex
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_names_are_unique_and_defaults_in_range() {
        for (i, e) in EFFECTS.iter().enumerate() {
            assert!(EFFECTS[..i].iter().all(|o| o.id != e.id));
            for p in e.params {
                assert!((p.min..=p.max).contains(&p.default), "{}.{}", e.id, p.name);
                assert!(e.source.contains(p.name), "{}.{} não é usado", e.id, p.name);
            }
        }
    }
}
