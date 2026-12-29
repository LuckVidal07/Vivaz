//! Descrição de um wallpaper: `wallpaper.toml`, `project.json` (Steam Workshop)
//! ou um arquivo avulso de vídeo, imagem ou shader.

use crate::lang::{english, tr, trf};
use crate::config::Props;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Video,
    Image,
    Shader,
    Scene,
    /// Cena do Wallpaper Engine
    WeScene,
    /// Página HTML
    Web,
    /// Formato reconhecido, mas que não sabemos reproduzir
    Unsupported,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Video => tr!("Vídeo", "Video"),
            Kind::Image => tr!("Imagem", "Image"),
            Kind::Shader => "Shader",
            Kind::Scene => tr!("Cena", "Scene"),
            Kind::WeScene => tr!("Cena (Workshop)", "Scene (Workshop)"),
            Kind::Web => "Web",
            Kind::Unsupported => tr!("Não suportado", "Unsupported"),
        }
    }
}

/// Valor de propriedade. Cores são texto no formato `#rrggbb`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PropValue {
    Bool(bool),
    Number(f64),
    Text(String),
}

impl PropValue {
    pub fn parse(s: &str) -> Self {
        match s {
            "true" => Self::Bool(true),
            "false" => Self::Bool(false),
            _ => s.parse().map(Self::Number).unwrap_or_else(|_| Self::Text(s.into())),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PropKind {
    Float {
        default: f64,
        #[serde(default)]
        min: f64,
        #[serde(default = "one")]
        max: f64,
    },
    Bool {
        default: bool,
    },
    Color {
        default: String,
    },
    Choice {
        default: String,
        options: Vec<Choice>,
    },
    Text {
        default: String,
    },
    /// Imagem, GIF ou vídeo escolhido pelo usuário
    File {
        default: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Choice {
    pub label: String,
    pub value: String,
}

fn one() -> f64 {
    1.0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PropDef {
    pub label: Option<String>,
    /// Posição na interface
    #[serde(default)]
    pub order: i64,
    #[serde(flatten)]
    pub kind: PropKind,
}

impl PropDef {
    pub fn default_value(&self) -> PropValue {
        match &self.kind {
            PropKind::Float { default, .. } => PropValue::Number(*default),
            PropKind::Bool { default } => PropValue::Bool(*default),
            PropKind::Color { default } | PropKind::Choice { default, .. } | PropKind::Text { default } | PropKind::File { default } => {
                PropValue::Text(default.clone())
            }
        }
    }

    /// Valida o tipo e ajusta números à faixa permitida.
    pub fn check(&self, v: &PropValue) -> Result<PropValue> {
        match (&self.kind, v) {
            (PropKind::Float { min, max, .. }, PropValue::Number(n)) if n.is_finite() => {
                Ok(PropValue::Number(n.max(*min).min(*max)))
            }
            (PropKind::Bool { .. }, PropValue::Bool(_)) => Ok(v.clone()),
            (PropKind::Color { .. }, PropValue::Text(t)) if parse_color(t).is_some() => Ok(v.clone()),
            (PropKind::Choice { options, .. }, v) => {
                let t = match v {
                    PropValue::Text(t) => t.clone(),
                    PropValue::Number(n) => n.to_string(),
                    PropValue::Bool(b) => b.to_string(),
                };
                if !options.iter().any(|o| o.value == t) {
                    let all: Vec<&str> = options.iter().map(|o| o.value.as_str()).collect();
                    bail!(trf!("opções válidas: {}", "valid options: {}", all.join(", ")));
                }
                Ok(PropValue::Text(t))
            }
            (PropKind::File { .. }, PropValue::Text(t)) if t.len() <= 4096 => Ok(v.clone()),
            (PropKind::File { .. }, _) => bail!(tr!("esperado o caminho de um arquivo", "expected a file path")),
            (PropKind::Text { .. }, PropValue::Text(t)) if t.len() <= 10_000 => Ok(v.clone()),
            (PropKind::Text { .. }, PropValue::Number(n)) => Ok(PropValue::Text(n.to_string())),
            (PropKind::Text { .. }, PropValue::Bool(b)) => Ok(PropValue::Text(b.to_string())),
            (PropKind::Text { .. }, _) => bail!(tr!("texto longo demais", "text too long")),
            (PropKind::Float { .. }, _) => bail!(tr!("esperado um número", "expected a number")),
            (PropKind::Bool { .. }, _) => bail!(tr!("esperado true ou false", "expected true or false")),
            (PropKind::Color { .. }, _) => bail!(tr!("esperada uma cor no formato #rrggbb", "expected a color as #rrggbb")),
        }
    }
}

pub fn parse_color(s: &str) -> Option<[f32; 3]> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok().map(|v| v as f32 / 255.0);
    Some([c(0)?, c(2)?, c(4)?])
}

/// Passo intermediário de um shader (equivalente aos "Buffers" do Shadertoy).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BufferDef {
    pub file: PathBuf,
    #[serde(default)]
    pub channels: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Manifest {
    pub title: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "type")]
    pub kind: Kind,
    pub file: Option<PathBuf>,
    pub preview: Option<PathBuf>,
    /// Entradas iChannel0..3: caminho de imagem, "audio" ou "buffer:N"
    #[serde(default)]
    pub channels: Vec<String>,
    #[serde(default)]
    pub buffers: Vec<BufferDef>,
    #[serde(default)]
    pub layers: Vec<toml::Value>,
    #[serde(default)]
    pub properties: BTreeMap<String, PropDef>,
    /// Textos noutras línguas, pelo código dela
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub translations: BTreeMap<String, Translation>,
}

/// Textos de um wallpaper noutra língua; o que faltar fica como no original.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Translation {
    pub title: Option<String>,
    pub description: Option<String>,
    /// Rótulos das propriedades, pelo nome delas
    pub labels: BTreeMap<String, String>,
}

#[derive(Clone, Debug)]
pub struct Wallpaper {
    /// Identidade: a pasta do wallpaper ou o arquivo avulso
    pub path: PathBuf,
    /// Pasta que serve de base para caminhos relativos
    pub root: PathBuf,
    pub manifest: Manifest,
    /// Tipo original, quando não suportado
    pub note: Option<String>,
    /// Pasta de um preset, consultada antes da do wallpaper que ele usa
    pub overlay: Option<PathBuf>,
}

const VIDEO: &[&str] = &["mp4", "webm", "mkv", "mov", "avi", "m4v", "gif", "apng"];
const IMAGE: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp"];
const SHADER: &[&str] = &["glsl", "frag", "fs"];
const WEB: &[&str] = &["html", "htm"];

pub fn kind_of_file(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let has = |l: &[&str]| l.contains(&ext.as_str());
    if has(VIDEO) {
        Some(Kind::Video)
    } else if has(IMAGE) {
        Some(Kind::Image)
    } else if has(SHADER) {
        Some(Kind::Shader)
    } else if has(WEB) {
        Some(Kind::Web)
    } else {
        None
    }
}

impl Wallpaper {
    pub fn load(path: &Path) -> Result<Self> {
        let mut path =
            dunce::canonicalize(path).with_context(|| trf!("wallpaper não encontrado: {}", "wallpaper not found: {}", path.display()))?;
        let is_manifest =
            path.file_name().is_some_and(|n| n == "wallpaper.toml" || n == "project.json");
        if is_manifest {
            path.pop();
        }
        if path.is_dir() {
            if path.join("wallpaper.toml").is_file() {
                return Self::from_toml(path);
            }
            if path.join("project.json").is_file() {
                return Self::from_workshop(path);
            }
            bail!(trf!("{} não contém wallpaper.toml nem project.json", "{} has neither wallpaper.toml nor project.json", path.display()));
        }
        let kind = kind_of_file(&path)
            .with_context(|| trf!("formato de arquivo não reconhecido: {}", "unknown file format: {}", path.display()))?;
        let title = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let root = path.parent().unwrap_or(Path::new("/")).to_path_buf();
        let manifest = Manifest::simple(title, kind, Some(path.clone()));
        Ok(Self { path, root, manifest, note: None, overlay: None })
    }

    fn from_toml(root: PathBuf) -> Result<Self> {
        let file = root.join("wallpaper.toml");
        let mut manifest: Manifest = toml::from_str(&fs::read_to_string(&file)?)
            .with_context(|| trf!("manifesto inválido: {}", "invalid manifest: {}", file.display()))?;
        for (name, def) in &manifest.properties {
            if !is_identifier(name) {
                bail!(trf!("nome de propriedade inválido: \"{name}\" (use letras, números e _)", "invalid property name: \"{name}\" (use letters, digits and _)"));
            }
            def.check(&def.default_value()).with_context(|| trf!("propriedade \"{name}\"", "property \"{name}\""))?;
        }
        manifest.translate(if english() { "en" } else { "pt" });
        let w = Self { path: root.clone(), root, manifest, note: None, overlay: None };
        for f in w.manifest.file.iter().chain(w.manifest.buffers.iter().map(|b| &b.file)) {
            w.resolve(f)?;
        }
        Ok(w)
    }

    fn from_workshop(root: PathBuf) -> Result<Self> {
        let file = root.join("project.json");
        let text = fs::read_to_string(&file)?;
        let p: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .with_context(|| trf!("project.json inválido: {}", "invalid project.json: {}", file.display()))?;
        if p["type"].is_null() && !p["dependency"].is_null() {
            return Self::from_preset(root, &p);
        }
        let original = p["type"].as_str().unwrap_or("").to_ascii_lowercase();
        let main = p["file"].as_str().map(PathBuf::from);
        let kind = match original.as_str() {
            "video" if main.is_some() => Kind::Video,
            "web" if main.is_some() => Kind::Web,
            "scene" => Kind::WeScene,
            _ => Kind::Unsupported,
        };
        let title = match p["title"].as_str() {
            Some(t) if !t.is_empty() => t.to_string(),
            _ => root.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        };
        let mut manifest = Manifest::simple(title, kind, main);
        manifest.preview = p["preview"].as_str().map(PathBuf::from);
        manifest.author = "Steam Workshop".into();
        manifest.properties = p["general"]["properties"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), workshop_prop(k, v)?)))
            .collect();
        let note = (kind == Kind::Unsupported).then(|| {
            let t = if original.is_empty() { tr!("desconhecido", "unknown") } else { &original };
            trf!("wallpapers do Workshop do tipo \"{t}\" não são suportados", "Workshop wallpapers of type \"{t}\" are not supported")
        });
        let w = Self { path: root.clone(), root, manifest, note, overlay: None };
        match kind {
            Kind::Video | Kind::Web => drop(w.main_file()?),
            Kind::WeScene if !["scene.pkg", "gifscene.pkg", "scene.json"].iter().any(|f| w.root.join(f).is_file()) => {
                bail!(tr!("a cena não tem scene.pkg", "the scene has no scene.pkg"))
            }
            _ => {}
        }
        Ok(w)
    }

    /// Preset: outro item do Workshop com valores próprios.
    fn from_preset(root: PathBuf, p: &Value) -> Result<Self> {
        let id = p["dependency"].as_str().map_or_else(|| p["dependency"].to_string(), String::from);
        let title = p["title"].as_str().unwrap_or("Preset").to_string();
        let base = root.parent().filter(|_| id.bytes().all(|b| b.is_ascii_digit())).map(|d| d.join(&id)).filter(|d| d.is_dir());
        let Some(base) = base else {
            let mut manifest = Manifest::simple(title, Kind::Unsupported, None);
            manifest.preview = p["preview"].as_str().map(PathBuf::from);
            let note = Some(trf!("este preset precisa do item {id} do Workshop, que não está baixado", "this preset needs Workshop item {id}, which is not downloaded"));
            return Ok(Self { path: root.clone(), root, manifest, note, overlay: None });
        };
        let mut w = Self::load(&base)?;
        if w.overlay.is_some() {
            bail!(tr!("preset de outro preset", "preset of another preset"));
        }
        for (k, v) in p["preset"].as_object().into_iter().flatten().filter(|(_, v)| !v.is_null()) {
            let Some(d) = w.manifest.properties.get_mut(k) else { continue };
            let mut raw = serde_json::json!({"type": prop_type(&d.kind), "value": v});
            match &d.kind {
                PropKind::Float { min, max, .. } => (raw["min"], raw["max"]) = ((*min).into(), (*max).into()),
                PropKind::Choice { options, .. } => raw["options"] = serde_json::to_value(options)?,
                _ => {}
            }
            if let Some(new) = workshop_prop(k, &raw) {
                d.kind = new.kind;
            }
        }
        w.manifest.title = title;
        w.manifest.preview = p["preview"].as_str().map(PathBuf::from);
        w.path = root.clone();
        w.overlay = Some(root);
        Ok(w)
    }

    /// Arquivo de uma propriedade: relativo ao preset ou ao wallpaper, ou escolhido pelo usuário.
    pub fn user_file(&self, value: &str) -> Option<PathBuf> {
        let p = Path::new(value);
        if value.is_empty() {
            None
        } else if value.starts_with("\\\\") || value.starts_with("//") {
            None // caminho de rede
        } else if p.is_absolute() {
            p.is_file().then(|| p.to_path_buf())
        } else {
            self.resolve(p).ok()
        }
    }

    /// Resolve um caminho do manifesto sem permitir que ele saia da pasta do wallpaper.
    pub fn resolve(&self, rel: &Path) -> Result<PathBuf> {
        // Um caminho de rede faria o sistema se conectar a ele só por ser consultado
        if !rel.starts_with(&self.root) && !inside(rel) {
            bail!(trf!("caminho inválido no wallpaper: {}", "invalid path in the wallpaper: {}", rel.display()));
        }
        if let Some(o) = &self.overlay {
            if let Some(f) = dunce::canonicalize(o.join(rel)).ok().filter(|f| f.starts_with(o)) {
                return Ok(f);
            }
        }
        let full = dunce::canonicalize(self.root.join(rel))
            .with_context(|| trf!("arquivo do wallpaper não encontrado: {}", "wallpaper file not found: {}", rel.display()))?;
        if !full.starts_with(&self.root) {
            bail!(trf!("caminho fora da pasta do wallpaper: {}", "path outside the wallpaper folder: {}", rel.display()));
        }
        Ok(full)
    }

    pub fn main_file(&self) -> Result<PathBuf> {
        let f = self.manifest.file.as_deref().context(tr!("o manifesto não define \"file\"", "the manifest does not set \"file\""))?;
        self.resolve(f)
    }

    /// Padrões do manifesto sobrepostos pelas escolhas válidas do usuário.
    pub fn effective_props(&self, user: &Props) -> Props {
        self.manifest
            .properties
            .iter()
            .map(|(k, def)| {
                let v = user.get(k).and_then(|v| def.check(v).ok()).unwrap_or_else(|| def.default_value());
                (k.clone(), v)
            })
            .collect()
    }
}

impl Manifest {
    /// Troca os textos pelos da língua pedida e esquece os demais: ao editar, só ficam os que a pessoa vê.
    fn translate(&mut self, language: &str) {
        let Some(t) = std::mem::take(&mut self.translations).remove(language) else { return };
        self.title = t.title.unwrap_or(std::mem::take(&mut self.title));
        self.description = t.description.unwrap_or(std::mem::take(&mut self.description));
        for (k, label) in t.labels {
            if let Some(p) = self.properties.get_mut(&k) {
                p.label = Some(label);
            }
        }
    }

    pub fn simple(title: String, kind: Kind, file: Option<PathBuf>) -> Self {
        Self {
            title,
            author: String::new(),
            description: String::new(),
            kind,
            file,
            preview: None,
            channels: vec![],
            buffers: vec![],
            layers: vec![],
            properties: BTreeMap::new(),
            translations: BTreeMap::new(),
        }
    }
}

/// Rótulos do Workshop podem trazer HTML e chaves de tradução.
fn clean_label(name: &str, raw: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    for c in raw.chars() {
        match c {
            '<' => tag = true,
            '>' => tag = false,
            c if !tag => out.push(c),
            _ => {}
        }
    }
    let t = out.replace("&nbsp;", " ").trim().to_string();
    match t.as_str() {
        "ui_browse_properties_scheme_color" => tr!("Cor do tema", "Theme color").into(),
        "" => name.into(),
        t if t.starts_with("ui_") => t.rsplit("properties_").next().unwrap_or(t).replace('_', " "),
        t => t.into(),
    }
}

fn prop_type(k: &PropKind) -> &'static str {
    match k {
        PropKind::Float { .. } => "slider",
        PropKind::Bool { .. } => "bool",
        PropKind::Color { .. } => "color",
        PropKind::Choice { .. } => "combo",
        PropKind::Text { .. } => "textinput",
        PropKind::File { .. } => "scenetexture",
    }
}

fn workshop_prop(name: &str, v: &Value) -> Option<PropDef> {
    let text = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    };
    let num = |v: &Value| v.as_f64().or_else(|| v.as_str()?.parse().ok());
    let value = &v["value"];
    let kind = match v["type"].as_str()?.to_ascii_lowercase().as_str() {
        "bool" => PropKind::Bool { default: value.as_bool().unwrap_or_else(|| num(value).is_some_and(|n| n != 0.0)) },
        "slider" => {
            let (min, max) = (num(&v["min"]).unwrap_or(0.0), num(&v["max"]).unwrap_or(1.0));
            PropKind::Float { default: num(value).unwrap_or(min).max(min).min(max), min, max }
        }
        "color" => {
            let c: Vec<f64> = text(value).split_whitespace().filter_map(|x| x.parse().ok()).collect();
            let b = |i: usize| (c.get(i).copied().unwrap_or(0.0).clamp(0.0, 1.0) * 255.0).round() as u8;
            PropKind::Color { default: format!("#{:02x}{:02x}{:02x}", b(0), b(1), b(2)) }
        }
        "combo" => {
            let options: Vec<Choice> = v["options"]
                .as_array()?
                .iter()
                .map(|o| Choice { label: clean_label("", o["label"].as_str().unwrap_or("")), value: text(&o["value"]) })
                .collect();
            let default = text(value);
            let default = if options.iter().any(|o| o.value == default) { default } else { options.first()?.value.clone() };
            PropKind::Choice { default, options }
        }
        "textinput" => PropKind::Text { default: text(value) },
        "scenetexture" | "file" => PropKind::File { default: text(value) },
        _ => return None,
    };
    let label = clean_label(name, v["text"].as_str().unwrap_or(""));
    Some(PropDef { label: Some(label), order: v["order"].as_i64().unwrap_or(0), kind })
}

/// Caminho relativo comum, sem raiz, unidade ou servidor.
pub fn inside(p: &Path) -> bool {
    use std::path::Component::*;
    p.components().all(|c| matches!(c, Normal(_) | CurDir | ParentDir))
}

fn is_identifier(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !s.contains("__")
        && !s.starts_with("gl_")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vivaz-{}-{name}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        dunce::canonicalize(d).unwrap()
    }

    #[test]
    fn translation_replaces_only_what_it_has() {
        let text = "title = 'Chuva'\ndescription = 'd'\ntype = 'shader'\n[properties.a]\ntype = 'bool'\ndefault = true\nlabel = 'A'\n[properties.b]\ntype = 'bool'\ndefault = true\nlabel = 'B'\n[translations.en]\ntitle = 'Rain'\nlabels = { a = 'X', outro = 'Y' }";
        let mut m: Manifest = toml::from_str(text).unwrap();
        let mut pt = m.clone();
        m.translate("en");
        assert_eq!((m.title.as_str(), m.description.as_str()), ("Rain", "d"));
        assert_eq!([&m.properties["a"].label, &m.properties["b"].label], [&Some("X".to_string()), &Some("B".into())]);
        pt.translate("pt");
        assert_eq!(pt.title, "Chuva");
        assert!(!toml::to_string(&pt).unwrap().contains("Rain"));
    }

    #[test]
    fn workshop_video_and_scene() {
        let d = tmp("ws");
        fs::write(d.join("a.mp4"), b"x").unwrap();
        fs::write(d.join("project.json"), "\u{feff}{\"title\":\"T\",\"type\":\"Video\",\"file\":\"a.mp4\"}").unwrap();
        assert_eq!(Wallpaper::load(&d).unwrap().manifest.kind, Kind::Video);
        fs::write(d.join("project.json"), r#"{"title":"T","type":"application","file":"x.exe"}"#).unwrap();
        let w = Wallpaper::load(&d).unwrap();
        assert_eq!(w.manifest.kind, Kind::Unsupported);
        assert!(w.note.unwrap().contains("application"));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn rejects_escape_from_folder() {
        let d = tmp("esc");
        fs::write(
            d.join("wallpaper.toml"),
            "title='x'\ntype='shader'\nfile='../../../../../../etc/passwd'",
        )
        .unwrap();
        assert!(Wallpaper::load(&d).is_err());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn presets_override_and_network_paths_are_refused() {
        let d = tmp("preset");
        for i in ["111", "222"] {
            fs::create_dir_all(d.join(i)).unwrap();
        }
        fs::write(d.join("111/scene.pkg"), b"x").unwrap();
        let base = r#"{"title":"Base","type":"scene","general":{"properties":{"n":{"type":"slider","min":0,"max":5,"value":1}}}}"#;
        fs::write(d.join("111/project.json"), base).unwrap();
        fs::write(d.join("222/project.json"), r#"{"title":"Meu","dependency":"111","preset":{"n":4,"x":null}}"#).unwrap();
        let w = Wallpaper::load(&d.join("222")).unwrap();
        assert_eq!((w.manifest.title.as_str(), w.manifest.kind), ("Meu", Kind::WeScene));
        assert_eq!(w.manifest.properties["n"].default_value(), PropValue::Number(4.0));
        assert!(w.path.ends_with("222") && w.root.ends_with("111"));
        assert!(w.user_file("//servidor/x.png").is_none() && w.user_file(r"\\servidor\x.png").is_none());
        assert!(w.resolve(Path::new("/etc/passwd")).is_err());
        fs::write(d.join("222/project.json"), r#"{"dependency":"999","preset":{}}"#).unwrap();
        assert_eq!(Wallpaper::load(&d.join("222")).unwrap().manifest.kind, Kind::Unsupported);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn props_are_validated() {
        let def = PropDef { label: None, order: 0, kind: PropKind::Float { default: 1.0, min: 0.0, max: 2.0 } };
        assert_eq!(def.check(&PropValue::Number(9.0)).unwrap(), PropValue::Number(2.0));
        assert!(def.check(&PropValue::Text("a".into())).is_err());
        assert_eq!(parse_color("#ff0000"), Some([1.0, 0.0, 0.0]));
        assert_eq!(parse_color("#çççç"), None);
        assert!(!is_identifier("a;b"));
    }
}
