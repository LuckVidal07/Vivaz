//! Traduz os shaders do Wallpaper Engine (GLSL com macros de HLSL) para OpenGL ES.

use super::assets::{nums, Assets};
use crate::gfx::{Gl, Program};
use anyhow::{Context, Result};
use glow::HasContext;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub type Combos = BTreeMap<String, i64>;

pub struct Shader {
    pub program: Program,
    /// Nome no material → uniform
    pub materials: HashMap<String, String>,
    pub defaults: HashMap<String, Vec<f32>>,
    /// Textura padrão por posição
    pub textures: BTreeMap<usize, String>,
    pub uniforms: Vec<(String, u32, i32)>,
    /// O resultado não depende de onde nem em que tamanho é desenhado
    pub movable: bool,
}

const PRELUDE: &str = "
precision highp float;
precision highp int;
precision highp sampler2D;
#define GLSL 1
#define mul(x, y) ((y) * (x))
#define lerp vvMix
#define frac fract
#define saturate(x) clamp(x, 0.0, 1.0)
#define atan2 atan
#define fmod(x, y) ((x) - (y) * trunc((x) / (y)))
#define ddx dFdx
#define ddy(x) dFdy(-(x))
#define log10(x) (log2(x) * 0.301029995663981)
#define CAST2(x) vec2(x)
#define CAST3(x) vec3(x)
#define CAST4(x) vec4(x)
#define CAST3X3(x) mat3(x)
#define texSample2D texture
#define texSample2DLod textureLod
#define texture2D texture
#define texture2DLod textureLod
#define float2 vec2
#define float3 vec3
#define float4 vec4
#define float3x3 mat3
#define float4x4 mat4
float vvMax(float a, float b) { return max(a, b); }
int vvMax(int a, int b) { return max(a, b); }
vec2 vvMax(vec2 a, vec2 b) { return max(a, b); }
vec2 vvMax(vec2 a, float b) { return max(a, vec2(b)); }
vec2 vvMax(float a, vec2 b) { return max(vec2(a), b); }
vec3 vvMax(vec3 a, vec3 b) { return max(a, b); }
vec3 vvMax(vec3 a, float b) { return max(a, vec3(b)); }
vec3 vvMax(float a, vec3 b) { return max(vec3(a), b); }
vec4 vvMax(vec4 a, vec4 b) { return max(a, b); }
vec4 vvMax(vec4 a, float b) { return max(a, vec4(b)); }
vec4 vvMax(float a, vec4 b) { return max(vec4(a), b); }
#define max vvMax
float vvMin(float a, float b) { return min(a, b); }
int vvMin(int a, int b) { return min(a, b); }
vec2 vvMin(vec2 a, vec2 b) { return min(a, b); }
vec2 vvMin(vec2 a, float b) { return min(a, vec2(b)); }
vec2 vvMin(float a, vec2 b) { return min(vec2(a), b); }
vec3 vvMin(vec3 a, vec3 b) { return min(a, b); }
vec3 vvMin(vec3 a, float b) { return min(a, vec3(b)); }
vec3 vvMin(float a, vec3 b) { return min(vec3(a), b); }
vec4 vvMin(vec4 a, vec4 b) { return min(a, b); }
vec4 vvMin(vec4 a, float b) { return min(a, vec4(b)); }
vec4 vvMin(float a, vec4 b) { return min(vec4(a), b); }
#define min vvMin
float vvPow(float a, float b) { return pow(a, b); }
vec2 vvPow(vec2 a, vec2 b) { return pow(a, b); }
vec2 vvPow(vec2 a, float b) { return pow(a, vec2(b)); }
vec2 vvPow(float a, vec2 b) { return pow(vec2(a), b); }
vec3 vvPow(vec3 a, vec3 b) { return pow(a, b); }
vec3 vvPow(vec3 a, float b) { return pow(a, vec3(b)); }
vec3 vvPow(float a, vec3 b) { return pow(vec3(a), b); }
vec4 vvPow(vec4 a, vec4 b) { return pow(a, b); }
vec4 vvPow(vec4 a, float b) { return pow(a, vec4(b)); }
vec4 vvPow(float a, vec4 b) { return pow(vec4(a), b); }
#define pow vvPow
float vvMix(float a, float b, float t) { return a + (b - a) * t; }
vec2 vvMix(vec2 a, vec2 b, float t) { return a + (b - a) * t; }
vec2 vvMix(vec2 a, vec2 b, vec2 t) { return a + (b - a) * t; }
vec2 vvMix(vec2 a, float b, float t) { return a + (vec2(b) - a) * t; }
vec2 vvMix(float a, vec2 b, float t) { return vec2(a) + (b - vec2(a)) * t; }
vec2 vvMix(float a, float b, vec2 t) { return vec2(a) + (b - a) * t; }
vec3 vvMix(vec3 a, vec3 b, float t) { return a + (b - a) * t; }
vec3 vvMix(vec3 a, vec3 b, vec3 t) { return a + (b - a) * t; }
vec3 vvMix(vec3 a, float b, float t) { return a + (vec3(b) - a) * t; }
vec3 vvMix(float a, vec3 b, float t) { return vec3(a) + (b - vec3(a)) * t; }
vec3 vvMix(float a, float b, vec3 t) { return vec3(a) + (b - a) * t; }
vec4 vvMix(vec4 a, vec4 b, float t) { return a + (b - a) * t; }
vec4 vvMix(vec4 a, vec4 b, vec4 t) { return a + (b - a) * t; }
vec4 vvMix(vec4 a, float b, float t) { return a + (vec4(b) - a) * t; }
vec4 vvMix(float a, vec4 b, float t) { return vec4(a) + (b - vec4(a)) * t; }
vec4 vvMix(float a, float b, vec4 t) { return vec4(a) + (b - a) * t; }
vec3 vvMix(vec4 a, vec3 b, float t) { return a.xyz + (b - a.xyz) * t; }
vec3 vvMix(vec3 a, vec4 b, float t) { return a + (b.xyz - a) * t; }
vec3 vvMix(vec3 a, vec3 b, vec4 t) { return a + (b - a) * t.xyz; }
#define mix vvMix
";

fn expand(assets: &Assets, src: &str, depth: u32, seen: &mut BTreeSet<String>) -> Result<String> {
    let mut out = String::new();
    for line in src.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("#include") {
            let name = rest.trim().trim_matches(|c| c == '"' || c == '<' || c == '>');
            let name = name.split('"').next().unwrap_or(name).to_string();
            if depth < 8 && seen.insert(name.clone()) {
                let body = assets.text(&format!("shaders/{name}"))?;
                out += &expand(assets, &body, depth + 1, seen)?;
            }
        } else if !t.starts_with("#require") && !t.starts_with("#version") && !t.starts_with("#extension") {
            out += line;
        }
        out.push('\n');
    }
    Ok(out)
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Troca identificadores inteiros, sem tocar em partes de outros nomes.
fn replace_word(src: &str, from: &str, to: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let mut last = 0;
    for (i, _) in src.match_indices(from) {
        let before = src[..i].chars().next_back().is_some_and(is_word);
        let after = src[i + from.len()..].chars().next().is_some_and(is_word);
        if i >= last && !before && !after {
            out += &src[last..i];
            out += to;
            last = i + from.len();
        }
    }
    out + &src[last..]
}

#[derive(Default)]
struct Meta {
    materials: HashMap<String, String>,
    defaults: HashMap<String, Vec<f32>>,
    textures: BTreeMap<usize, String>,
    combos: Combos,
    texture_combos: Vec<(usize, String)>,
}

/// Lê as anotações em comentários JSON que o editor original usa.
fn annotations(src: &str, m: &mut Meta) {
    for line in src.lines() {
        if let Some((_, j)) = line.split_once("[COMBO]") {
            if let Ok(v) = serde_json::from_str::<Value>(j.trim()) {
                if let Some(c) = v["combo"].as_str() {
                    m.combos.insert(c.to_uppercase(), v["default"].as_i64().unwrap_or(0));
                }
            }
            continue;
        }
        let Some(decl) = line.trim_start().strip_prefix("uniform") else { continue };
        let Some((decl, comment)) = decl.split_once("//") else { continue };
        let Some(name) = decl.split(';').next().and_then(|d| d.split_whitespace().nth(1)) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(comment.trim()) else { continue };
        if let Some(slot) = name.strip_prefix("g_Texture").and_then(|n| n.parse::<usize>().ok()) {
            if let Some(d) = v["default"].as_str().filter(|d| !d.is_empty()) {
                m.textures.insert(slot, d.into());
            }
            if let Some(c) = v["combo"].as_str() {
                m.texture_combos.push((slot, c.to_uppercase()));
            }
            continue;
        }
        if let Some(mat) = v["material"].as_str() {
            m.materials.insert(mat.into(), name.into());
        }
        if !v["default"].is_null() {
            m.defaults.insert(name.into(), nums(&v["default"]));
        }
    }
}

/// Em GLSL ES, `#if NOME` com NOME indefinido é erro; no original vale zero.
fn undefined_macros(src: &str, combos: &Combos) -> String {
    let mut names = BTreeSet::new();
    for l in src.lines().map(str::trim_start) {
        let Some(e) = l.strip_prefix("#if ").or_else(|| l.strip_prefix("#elif ")).or_else(|| l.strip_prefix("#if(")) else {
            continue;
        };
        let e = e.split("//").next().unwrap_or("");
        for w in e.split(|c| !is_word(c)) {
            if w.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') && w != "defined" {
                names.insert(w);
            }
        }
    }
    let defined: BTreeSet<&str> = src
        .lines()
        .filter_map(|l| l.trim_start().strip_prefix("#define")?.split_whitespace().next())
        .map(|n| n.split('(').next().unwrap_or(n))
        .collect();
    names
        .into_iter()
        .filter(|n| !combos.contains_key(*n) && !defined.contains(n) && !matches!(*n, "GLSL" | "HLSL"))
        .map(|n| format!("#define {n} 0\n"))
        .collect()
}

/// O pré-processador não avalia uniforms: `#if g_Res.x < g_Res.y` é sempre falso.
fn drop_float_conditions(src: &str) -> String {
    let bad = |l: &str| l.trim_start().starts_with("#if ") && l.split("//").next().unwrap_or("").contains(".x");
    src.lines().map(|l| if bad(l) { "#if 0\n".into() } else { format!("{l}\n") }).collect()
}

fn varyings(src: &str) -> HashMap<String, String> {
    src.lines()
        .filter_map(|l| {
            let mut w = l.trim_start().strip_prefix("varying ")?.split(|c: char| c.is_whitespace() || c == ';');
            Some((w.next()?.to_string(), w.find(|x| !x.is_empty())?.to_string()))
        })
        .map(|(t, n)| (n, t))
        .collect()
}

fn width(ty: &str) -> usize {
    match ty {
        "float" => 1,
        "vec2" | "float2" => 2,
        "vec3" | "float3" => 3,
        "vec4" | "float4" => 4,
        _ => 0,
    }
}

/// O original aceita que os dois shaders declarem o mesmo varying com tamanhos diferentes.
fn match_varyings(vert: &str, frag: &str) -> String {
    let v = varyings(vert);
    let mut out = String::new();
    for l in frag.lines() {
        out += l;
        if let Some((name, ty)) = varyings(l).into_iter().next() {
            if let Some(full) = v.get(&name) {
                let (a, b) = (width(&ty), width(full));
                if a > 0 && a < b {
                    let keep = out.len() - l.len();
                    out.truncate(keep);
                    out += &format!("varying {full} {name};\n#define {name} {name}.{}", &"xyzw"[..a]);
                }
            }
        }
        out.push('\n');
    }
    out
}

fn drop_declaration(src: &str, name: &str) -> String {
    src.lines()
        .map(|l| {
            let mut w = l.split(|c: char| c.is_whitespace() || c == ';');
            let found = l.trim_start().starts_with("uniform") && w.any(|x| x == name);
            if found { "\n".into() } else { format!("{l}\n") }
        })
        .collect()
}

impl Shader {
    /// `bound` diz quais posições de textura têm imagem, o que liga recursos do shader.
    pub fn load(gl: &Gl, assets: &Assets, name: &str, combos: &Combos, bound: &[usize]) -> Result<Self> {
        let read = |ext: &str| -> Result<String> {
            let s = assets.text(&format!("shaders/{name}.{ext}"))?;
            expand(assets, &s, 0, &mut BTreeSet::new())
        };
        let (vert, frag) = (read("vert")?, read("frag")?);
        let placed = vert.matches("gl_Position").count() > 1
            || ["gl_FragCoord", "dFdx", "dFdy", "ddx", "ddy", "fwidth"].iter().any(|w| frag.contains(w));
        let mut m = Meta::default();
        annotations(&vert, &mut m);
        annotations(&frag, &mut m);
        let mut all = m.combos.clone();
        for (slot, c) in &m.texture_combos {
            all.insert(c.clone(), bound.contains(slot) as i64);
        }
        all.extend(combos.iter().map(|(k, v)| (k.to_uppercase(), *v)));
        // Cada lado declara o maior dos dois tipos e usa só a parte que conhece.
        let raw_vert = vert.clone();
        let raw_frag = format!("uniform sampler2D g_Texture0;\n{}", drop_declaration(&frag, "g_Texture0"));
        let (vert, frag) = (match_varyings(&frag, &vert), match_varyings(&vert, &frag));
        // Os arquivos incluídos usam a textura principal antes de ela ser declarada.
        let frag = format!("uniform sampler2D g_Texture0;\n{}", drop_declaration(&frag, "g_Texture0"));

        let es31 = {
            let e = gl.supported_extensions();
            e.contains("GL_EXT_shader_implicit_conversions") || e.contains("EXT_shader_implicit_conversions")
        };
        let version = if !gl.version().is_embedded {
            // O OpenGL de mesa já converte inteiros em decimais
            "#version 430 core\n"
        } else if es31 {
            "#version 310 es\n#extension GL_EXT_shader_implicit_conversions : enable\n"
        } else {
            "#version 300 es\n"
        };
        let build = |src: &str, vertex: bool| {
            let mut s = String::from(version);
            s += PRELUDE;
            s += if vertex {
                "#define attribute in\n#define varying out\n"
            } else {
                "#define varying in\nlayout(location = 0) out vec4 vvFragColor;\n#define gl_FragColor vvFragColor\n"
            };
            for (k, v) in &all {
                s += &format!("#define {k} {v}\n");
            }
            s += &undefined_macros(src, &all);
            s += "#line 1\n";
            let mut body = drop_float_conditions(src).replace("#if HLSL", "#if 0").replace("#elif HLSL", "#elif 0");
            for (from, to) in [("sample", "vvSample"), ("input", "vvInput"), ("output", "vvOutput"), ("buffer", "vvBuffer"), ("common", "vvCommon"), ("half", "vvHalf"), ("filter", "vvFilter"), ("active", "vvActive")] {
                body = replace_word(&body, from, to);
            }
            s + &body
        };
        // O tradutor completo resolve o que o driver recusa na forma original.
        let strict = || -> Result<Program> {
            let defines: Vec<(String, i64)> = all.iter().map(|(k, v)| (k.clone(), *v)).collect();
            let (v, f) = super::hlsl::translate(&raw_vert, &raw_frag, &defines)?;
            let head = format!("{version}precision highp float;\nprecision highp int;\nprecision highp sampler2D;\n");
            let out = "layout(location = 0) out vec4 vvFragColor;\n";
            Program::new(gl, &format!("{head}{v}"), &format!("{head}{out}{f}"))
        };
        let program = Program::new(gl, &build(&vert, true), &build(&frag, false))
            .or_else(|_| strict())
            .with_context(|| format!("shader {name}"))?;
        let uniforms: Vec<(String, u32, i32)> = unsafe {
            (0..gl.get_active_uniforms(program.id))
                .filter_map(|i| gl.get_active_uniform(program.id, i))
                .map(|u| (u.name, u.utype, u.size))
                .collect()
        };
        let has = |n: &str| uniforms.iter().any(|u| u.0.starts_with(n));
        let movable = !placed && has("g_ModelViewProjectionMatrix") && !has("g_ModelViewProjectionMatrixInverse") && !has("g_TexelSize");
        Ok(Self { movable, program, materials: m.materials, defaults: m.defaults, textures: m.textures, uniforms })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites() {
        assert_eq!(replace_word("sample + mysample sample_", "sample", "s"), "s + mysample sample_");
        let f = match_varyings("varying vec4 v_T;", "varying vec2 v_T;\nx");
        assert!(f.contains("varying vec4 v_T;\n#define v_T v_T.xy"));
        let u = undefined_macros("#if MASK && defined(A) || B == 2 // C\n#define A 1\n", &Combos::from([("B".into(), 1)]));
        assert_eq!(u, "#define MASK 0\n");
    }

    #[test]
    fn reads_annotations() {
        let mut m = Meta::default();
        annotations(
            "// [COMBO] {\"combo\":\"blendmode\",\"default\":9}\nuniform float g_S; // {\"material\":\"speed\",\"default\":5}\nuniform sampler2D g_Texture1; // {\"combo\":\"MASK\",\"default\":\"util/white\"}",
            &mut m,
        );
        assert_eq!(m.combos["BLENDMODE"], 9);
        assert_eq!(m.materials["speed"], "g_S");
        assert_eq!(m.defaults["g_S"], [5.0]);
        assert_eq!(m.texture_combos, [(1, "MASK".to_string())]);
    }
}
