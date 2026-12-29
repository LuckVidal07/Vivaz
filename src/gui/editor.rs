//! Editor visual de cenas. Tudo é gravado em `wallpaper.toml` a cada alteração.

use crate::lang::{Pair, pick, tr, trf};
use super::{preview::Preview, theme::pal};
use crate::{
    content::effects::{self, EffectDef},
    library,
    manifest::{parse_color, Kind, Manifest, PropDef, PropKind, Wallpaper},
};
use anyhow::{bail, Context, Result};
use eframe::egui::{
    self, pos2, vec2, Align, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, TextureHandle,
};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver, Sender},
};
use toml::{Table, Value};

#[derive(Clone, Copy)]
enum Pick {
    NewLayer,
    /// Troca o arquivo (chave) da camada
    Replace(usize, &'static str),
}

struct Brush {
    layer: usize,
    effect: usize,
    image: image::GrayImage,
    overlay: Option<TextureHandle>,
    radius: f32,
    erase: bool,
    changed: bool,
}

pub enum Action {
    Apply(PathBuf),
    Saved(PathBuf),
}

struct Project {
    root: PathBuf,
    doc: Manifest,
    /// Texto da última versão gravada
    saved: String,
    undo: Vec<String>,
    redo: Vec<String>,
    selected: Option<usize>,
    brush: Option<Brush>,
    sizes: HashMap<String, [f32; 2]>,
}

pub struct Editor {
    project: Option<Project>,
    preview: Preview,
    canvas: Option<TextureHandle>,
    title: String,
    error: Option<String>,
    picked: (Sender<(Pick, PathBuf)>, Receiver<(Pick, PathBuf)>),
}

fn f(v: f64) -> Value {
    Value::Float((v * 10_000.0).round() / 10_000.0)
}

fn table(items: &[(&str, Value)]) -> Table {
    items.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
}

fn pair(a: f64, b: f64) -> Value {
    Value::Array(vec![f(a), f(b)])
}

fn area(v: [f64; 4]) -> Value {
    Value::Array(v.map(f).to_vec())
}

/// Partículas prontas: nome e campos.
fn presets() -> Vec<(&'static str, Table)> {
    let base = |name: &'static str, count: i64, color: &str, rest: &[(&str, Value)]| {
        let mut t = table(&[
            ("type", "particles".into()),
            ("name", name.into()),
            ("count", f(count as f64)),
            ("color", color.into()),
        ]);
        t.extend(table(rest));
        (name, t)
    };
    vec![
        base(tr!("Neve", "Snow"), 250, "#ffffff", &[("area", area([-0.1, -0.1, 1.1, 0.9])), ("velocity", pair(0.02, 0.09)), ("spread", f(0.02)), ("turbulence", f(0.03)), ("size", pair(0.005, 0.016)), ("life", pair(6.0, 12.0)), ("opacity", f(0.85))]),
        base(tr!("Chuva", "Rain"), 400, "#a9c4e6", &[("area", area([-0.1, -0.3, 1.1, 0.8])), ("velocity", pair(-0.12, 2.2)), ("spread", f(0.1)), ("size", pair(0.002, 0.004)), ("life", pair(0.3, 0.7)), ("stretch", f(16.0)), ("opacity", f(0.45))]),
        base(tr!("Vagalumes", "Fireflies"), 80, "#ffe27a", &[("area", area([0.0, 0.4, 1.0, 1.0])), ("spread", f(0.02)), ("turbulence", f(0.035)), ("twinkle", f(0.85)), ("size", pair(0.01, 0.026)), ("life", pair(5.0, 12.0)), ("blend", "add".into())]),
        base(tr!("Brasas", "Embers"), 120, "#ff8a3c", &[("area", area([0.0, 0.9, 1.0, 1.1])), ("velocity", pair(0.02, -0.16)), ("spread", f(0.05)), ("turbulence", f(0.06)), ("twinkle", f(0.5)), ("size", pair(0.004, 0.012)), ("life", pair(3.0, 7.0)), ("blend", "add".into())]),
        base(tr!("Poeira", "Dust"), 90, "#fff4dc", &[("spread", f(0.012)), ("turbulence", f(0.012)), ("twinkle", f(0.6)), ("size", pair(0.003, 0.009)), ("life", pair(6.0, 14.0)), ("opacity", f(0.5)), ("blend", "add".into())]),
        base(tr!("Névoa", "Mist"), 24, "#c3d0dc", &[("area", area([-0.2, 0.6, 1.2, 1.0])), ("velocity", pair(0.02, 0.0)), ("spread", f(0.01)), ("size", pair(0.4, 0.8)), ("life", pair(14.0, 26.0)), ("opacity", f(0.1))]),
        base(tr!("Estrelas", "Stars"), 200, "#dfe9ff", &[("area", area([0.0, 0.0, 1.0, 0.6])), ("twinkle", f(1.0)), ("size", pair(0.002, 0.007)), ("life", pair(8.0, 20.0)), ("blend", "add".into())]),
    ]
}

const KINDS: [(&str, Pair); 5] = [
    ("image", ["Imagem", "Image"]),
    ("particles", ["Partículas", "Particles"]),
    ("clock", ["Texto", "Text"]),
    ("shader", ["Shader", "Shader"]),
    ("adjust", ["Ajuste", "Adjustment"]),
];

fn kind(t: &Table) -> &'static str {
    let t = t.get("type").and_then(Value::as_str);
    KINDS.iter().find(|k| Some(k.0) == t).map_or("", |k| k.0)
}

fn kind_label(t: &Table) -> &'static str {
    let t = kind(t);
    KINDS.iter().find(|k| k.0 == t).map_or(tr!("Camada", "Layer"), |k| pick(k.1))
}

fn layer_name(t: &Table) -> String {
    let file = || Some(Path::new(t.get("file")?.as_str()?).file_stem()?.to_string_lossy().into_owned());
    let text = || (kind(t) == "clock").then(|| t.get("format")?.as_str().map(String::from)).flatten();
    t.get("name").and_then(Value::as_str).map(String::from).or_else(file).or_else(text).unwrap_or_else(|| kind_label(t).into())
}

fn number(t: &Table, key: &str, default: f64) -> f64 {
    t.get(key).and_then(|v| v.as_float().or(v.as_integer().map(|i| i as f64))).unwrap_or(default)
}

fn list<const N: usize>(t: &Table, key: &str, default: [f64; N]) -> [f64; N] {
    let a = t.get(key).and_then(Value::as_array);
    std::array::from_fn(|i| {
        a.and_then(|a| a.get(i)).and_then(|v| v.as_float().or(v.as_integer().map(|i| i as f64))).unwrap_or(default[i])
    })
}

fn bound<'a>(t: &'a Table, key: &str) -> Option<&'a str> {
    t.get(key)?.as_str()?.strip_prefix('$')
}

type Defs = BTreeMap<String, PropDef>;

/// Menu para ligar um campo a uma propriedade que o usuário final pode ajustar.
fn link_menu(ui: &mut egui::Ui, t: &mut Table, key: &str, defs: &Defs, fits: fn(&PropKind) -> bool) {
    let names: Vec<&String> = defs.iter().filter(|(_, d)| fits(&d.kind)).map(|(n, _)| n).collect();
    if names.is_empty() {
        return;
    }
    ui.menu_button(RichText::new(tr!("ligar", "link")).size(12.0).color(pal().muted), |ui| {
        ui.label(RichText::new(tr!("Controlar pela propriedade", "Control with property")).color(pal().muted));
        for n in names {
            if ui.button(n).clicked() {
                t.insert(key.into(), format!("${n}").into());
                ui.close_menu();
            }
        }
    });
}

/// Mostra que o campo está ligado a uma propriedade. Devolve falso se não estiver.
fn bound_row(ui: &mut egui::Ui, t: &mut Table, key: &str, label: &str, default: Value) -> bool {
    let Some(name) = bound(t, key).map(String::from) else { return false };
    ui.horizontal(|ui| {
        ui.label(label);
        ui.label(RichText::new(format!("= {name}")).color(pal().accent));
        if ui.small_button(tr!("soltar", "unlink")).clicked() {
            t.insert(key.into(), default);
        }
    });
    true
}

fn slider(ui: &mut egui::Ui, t: &mut Table, defs: &Defs, key: &str, label: &str, range: (f64, f64), default: f64) {
    if bound_row(ui, t, key, label, f(default)) {
        return;
    }
    let mut v = number(t, key, default);
    ui.horizontal(|ui| {
        ui.label(label);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| link_menu(ui, t, key, defs, |k| matches!(k, PropKind::Float { .. })));
    });
    ui.spacing_mut().slider_width = ui.available_width() - 70.0;
    if ui.add(egui::Slider::new(&mut v, range.0..=range.1).max_decimals(3)).changed() {
        t.insert(key.into(), f(v));
    }
}

fn color(ui: &mut egui::Ui, t: &mut Table, defs: &Defs, key: &str, label: &str, default: &str) {
    if bound_row(ui, t, key, label, default.into()) {
        return;
    }
    let cur = t.get(key).and_then(Value::as_str).unwrap_or(default);
    let mut c = parse_color(cur).unwrap_or([1.0; 3]).map(|v| (v * 255.0).round() as u8);
    ui.horizontal(|ui| {
        if ui.color_edit_button_srgb(&mut c).changed() {
            t.insert(key.into(), format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]).into());
        }
        ui.label(label);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| link_menu(ui, t, key, defs, |k| matches!(k, PropKind::Color { .. })));
    });
}

fn pair_row(ui: &mut egui::Ui, t: &mut Table, key: &str, label: &str, names: [&str; 2], range: (f64, f64), default: [f64; 2], speed: f64) {
    let mut v = list(t, key, default);
    ui.label(label);
    ui.horizontal(|ui| {
        let mut changed = false;
        for i in 0..2 {
            changed |= ui
                .add(egui::DragValue::new(&mut v[i]).speed(speed).range(range.0..=range.1).max_decimals(3).prefix(names[i]))
                .changed();
        }
        if changed {
            t.insert(key.into(), pair(v[0], v[1]));
        }
    });
}

fn slug(title: &str) -> String {
    let s: String = title
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' => 'a',
            'é' | 'ê' => 'e',
            'í' => 'i',
            'ó' | 'ô' | 'õ' => 'o',
            'ú' | 'ü' => 'u',
            'ç' => 'c',
            c if c.is_ascii_alphanumeric() => c,
            _ => '-',
        })
        .collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() { "wallpaper".into() } else { s }
}

fn free_path(dir: &Path, name: &str) -> PathBuf {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    (1..)
        .map(|i| dir.join(if i == 1 { format!("{stem}{ext}") } else { format!("{stem}-{i}{ext}") }))
        .find(|p| !p.exists())
        .unwrap()
}

impl Project {
    fn create(title: &str) -> Result<Self> {
        let dir = library::user_dir();
        std::fs::create_dir_all(&dir)?;
        let root = free_path(&dir, &slug(title));
        std::fs::create_dir(&root)?;
        let doc = Manifest {
            layers: vec![Value::Table(presets().remove(4).1)],
            ..Manifest::simple(title.trim().into(), Kind::Scene, None)
        };
        std::fs::write(root.join("wallpaper.toml"), toml::to_string_pretty(&doc)?)?;
        Self::open(&root)
    }

    fn open(root: &Path) -> Result<Self> {
        let mut w = Wallpaper::load(root)?;
        if w.manifest.kind != Kind::Scene {
            bail!(tr!("só cenas do Vivaz podem ser abertas no editor", "only Vivaz scenes can be opened in the editor"));
        }
        // Garante a lista de efeitos já ao abrir, para o inspetor não alterar o documento sozinho
        for l in w.manifest.layers.iter_mut().filter_map(Value::as_table_mut) {
            if matches!(kind(l), "image" | "adjust") {
                l.entry("effects").or_insert_with(|| Value::Array(vec![]));
            }
        }
        let saved = toml::to_string_pretty(&w.manifest)?;
        let p = Self {
            root: w.root,
            selected: w.manifest.layers.len().checked_sub(1),
            doc: w.manifest,
            saved,
            undo: vec![],
            redo: vec![],
            brush: None,
            sizes: HashMap::new(),
        };
        p.clean_masks();
        Ok(p)
    }

    /// Copia uma cena de fora da pasta do usuário, para não perder a edição numa atualização.
    fn open_copy(root: &Path) -> Result<Self> {
        let dir = library::user_dir();
        if root.starts_with(dunce::canonicalize(&dir).unwrap_or(dir.clone())) {
            return Self::open(root);
        }
        std::fs::create_dir_all(&dir)?;
        let name = root.file_name().context(tr!("pasta sem nome", "folder has no name"))?.to_string_lossy().into_owned();
        let to = free_path(&dir, &name);
        copy_dir(root, &to)?;
        Self::open(&to)
    }

    /// Apaga máscaras que nenhuma camada usa mais.
    fn clean_masks(&self) {
        for e in std::fs::read_dir(self.root.join("mascaras")).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let ours = name.starts_with("mascara-") && name.ends_with(".png");
            if ours && !self.saved.contains(&name) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    fn wallpaper(&self) -> Wallpaper {
        Wallpaper { path: self.root.clone(), root: self.root.clone(), manifest: self.doc.clone(), note: None, overlay: None }
    }

    fn import(&self, file: &Path) -> Result<String> {
        let name = file.file_name().context(tr!("arquivo sem nome", "file has no name"))?.to_string_lossy().into_owned();
        if file.starts_with(&self.root) {
            return Ok(file.strip_prefix(&self.root)?.to_string_lossy().into_owned());
        }
        let to = free_path(&self.root, &name);
        std::fs::copy(file, &to).with_context(|| trf!("copiando {}", "copying {}", file.display()))?;
        Ok(to.file_name().unwrap().to_string_lossy().into_owned())
    }

    fn add(&mut self, t: Table) {
        self.doc.layers.push(Value::Table(t));
        self.selected = Some(self.doc.layers.len() - 1);
        self.brush = None;
    }

    fn image_size(&mut self, file: &str) -> [f32; 2] {
        let root = &self.root;
        *self.sizes.entry(file.into()).or_insert_with(|| {
            image::image_dimensions(root.join(file)).map_or([16.0, 9.0], |(w, h)| [w as f32, h as f32])
        })
    }

    /// Onde a camada aparece no canvas.
    fn layer_rect(&mut self, i: usize, canvas: Rect) -> Option<Rect> {
        let t = self.doc.layers.get(i)?.as_table()?.clone();
        let at = |p: [f64; 2]| canvas.min + vec2(p[0] as f32 * canvas.width(), p[1] as f32 * canvas.height());
        match kind(&t) {
            "image" => {
                let [w, h] = self.image_size(t.get("file")?.as_str()?);
                if t.contains_key("height") {
                    let k = number(&t, "height", 0.5) as f32 * canvas.height();
                    return Some(Rect::from_center_size(at(list(&t, "position", [0.5; 2])), vec2(k * w / h, k)));
                }
                // A mesma folga que a cena reserva para a paralaxe
                let m = (number(&t, "parallax", 0.0).abs() * 0.05 + list(&t, "bob", [0.0; 2])[0].abs()) as f32 * canvas.height();
                let area = canvas.expand(m);
                let s = (area.width() / w).max(area.height() / h);
                Some(Rect::from_center_size(canvas.center(), vec2(w * s, h * s)))
            }
            "particles" => {
                let a = list(&t, "area", [0.0, 0.0, 1.0, 1.0]);
                Some(Rect::from_min_max(at([a[0], a[1]]), at([a[2], a[3]])))
            }
            "clock" => {
                let h = number(&t, "height", 0.1) as f32 * canvas.height();
                let chars = t.get("format").and_then(Value::as_str).unwrap_or("%H:%M").len() as f32;
                Some(Rect::from_center_size(at(list(&t, "position", [0.5; 2])), vec2((h * 0.5 * chars).max(h), h)))
            }
            _ => Some(canvas),
        }
    }

    fn restore(&mut self, text: &str) -> Result<()> {
        self.doc = toml::from_str(text)?;
        self.selected = self.selected.filter(|i| *i < self.doc.layers.len());
        self.brush = None;
        Ok(())
    }
}

fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let dest = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &dest)?;
        } else {
            std::fs::copy(e.path(), dest)?;
        }
    }
    Ok(())
}

impl Editor {
    pub fn new(ctx: &egui::Context) -> Self {
        Self {
            project: None,
            preview: Preview::start(ctx.clone()),
            canvas: None,
            title: String::new(),
            error: None,
            picked: channel(),
        }
    }

    pub fn open(&mut self, root: &Path) {
        match Project::open_copy(root) {
            Ok(p) => self.start(p),
            Err(e) => self.error = Some(format!("{e:#}")),
        }
    }

    fn start(&mut self, p: Project) {
        self.preview.set_scene(p.wallpaper(), p.wallpaper().effective_props(&Default::default()));
        self.canvas = None;
        self.error = None;
        self.project = Some(p);
    }

    fn pick(&self, ctx: &egui::Context, what: Pick) {
        let (tx, ctx) = (self.picked.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let images = ["png", "jpg", "jpeg", "webp", "bmp"];
            let mut d = rfd::FileDialog::new().set_title(tr!("Escolher arquivo", "Choose file"));
            d = match what {
                Pick::NewLayer => d.add_filter(tr!("Imagens e shaders", "Images and shaders"), &["png", "jpg", "jpeg", "webp", "bmp", "glsl", "frag"]),
                Pick::Replace(..) => d.add_filter(tr!("Imagens", "Images"), &images),
            };
            if let Some(p) = d.pick_file() {
                let _ = tx.send((what, p));
                ctx.request_repaint();
            }
        });
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let mut files: Vec<(Pick, PathBuf)> = self.picked.1.try_iter().collect();
        // Também aceita arquivos arrastados para a janela
        files.extend(ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| Some((Pick::NewLayer, f.path.clone()?))).collect::<Vec<_>>()));
        let Some(p) = &mut self.project else { return };
        for (what, file) in files {
            let r = p.import(&file).and_then(|name| {
                let shader = name.ends_with(".glsl") || name.ends_with(".frag");
                match what {
                    Pick::NewLayer if shader => p.add(table(&[("type", "shader".into()), ("file", name.into())])),
                    Pick::NewLayer => {
                        image::image_dimensions(p.root.join(&name)).context(tr!("a imagem não pôde ser lida", "the image could not be read"))?;
                        let mut t = table(&[("type", "image".into()), ("file", name.into())]);
                        // A primeira imagem vira o fundo; as outras entram como objetos
                        if p.doc.layers.iter().any(|l| l.get("type").and_then(Value::as_str) == Some("image")) {
                            t.insert("height".into(), f(0.5));
                            p.add(t);
                        } else {
                            p.doc.layers.insert(0, Value::Table(t));
                            p.selected = Some(0);
                        }
                    }
                    Pick::Replace(i, key) => {
                        if let Some(t) = p.doc.layers.get_mut(i).and_then(Value::as_table_mut) {
                            t.insert(key.into(), name.into());
                        }
                    }
                }
                Ok(())
            });
            if let Err(e) = r {
                self.error = Some(format!("{e:#}"));
            }
        }
    }

    pub fn ui(&mut self, ctx: &egui::Context) -> Option<Action> {
        self.receive(ctx);
        if self.project.is_none() {
            self.welcome(ctx);
            return None;
        }
        let mut action = self.toolbar(ctx);
        if self.project.is_none() {
            return action;
        }
        self.layers(ctx);
        egui::SidePanel::right("inspetor")
            .frame(Frame::new().fill(pal().panel).inner_margin(14))
            .resizable(false)
            .exact_width(310.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.set_max_width(ui.available_width() - 10.0);
                    self.inspector(ui)
                });
            });
        egui::CentralPanel::default().frame(Frame::new().fill(pal().bg).inner_margin(14)).show(ctx, |ui| self.canvas(ui));
        if let Some(p) = self.commit(ctx) {
            action.get_or_insert(Action::Saved(p));
        }
        action
    }

    /// Grava e atualiza a prévia quando algo mudou. O desfazer guarda um passo por gesto.
    fn commit(&mut self, ctx: &egui::Context) -> Option<PathBuf> {
        let p = self.project.as_mut()?;
        let text = match toml::to_string_pretty(&p.doc) {
            Ok(t) => t,
            Err(e) => {
                self.error = Some(e.to_string());
                return None;
            }
        };
        if text == p.saved {
            return None;
        }
        let w = p.wallpaper();
        let props = w.effective_props(&Default::default());
        self.preview.set_scene(w, props);
        if ctx.input(|i| i.pointer.any_down()) {
            return None; // ainda arrastando
        }
        let file = p.root.join("wallpaper.toml");
        let tmp = p.root.join(".wallpaper.toml.tmp");
        if let Err(e) = std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, &file)) {
            self.error = Some(trf!("não foi possível gravar {}: {e}", "could not save {}: {e}", file.display()));
            return None;
        }
        p.undo.push(std::mem::replace(&mut p.saved, text));
        if p.undo.len() > 200 {
            p.undo.remove(0);
        }
        p.redo.clear();
        Some(p.root.clone())
    }

    fn step(&mut self, back: bool) {
        let Some(p) = &mut self.project else { return };
        let (from, to) = if back { (&mut p.undo, &mut p.redo) } else { (&mut p.redo, &mut p.undo) };
        let Some(text) = from.pop() else { return };
        to.push(std::mem::replace(&mut p.saved, text.clone()));
        let r = p.restore(&text).and_then(|_| Ok(std::fs::write(p.root.join("wallpaper.toml"), &text)?));
        if let Err(e) = r {
            self.error = Some(format!("{e:#}"));
        }
        let w = p.wallpaper();
        let props = w.effective_props(&Default::default());
        self.preview.set_scene(w, props);
    }

    fn welcome(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().frame(Frame::new().fill(pal().bg).inner_margin(40)).show(ctx, |ui| {
            super::theme::backdrop(ui.painter(), ui.max_rect().expand(40.0), pal(), 64.0);
            ui.set_max_width(520.0);
            super::theme::window(ui, tr!("Criar", "Create"), 2, |ui| {
            ui.label(RichText::new(tr!("Criar um wallpaper", "Create a wallpaper")).size(24.0).strong());
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    tr!(
                    "Junte imagens, partículas, textos e shaders em camadas, aplique efeitos e escolha o que \
                     poderá ser ajustado depois. Tudo é salvo automaticamente.",
                    "Combine images, particles, text and shaders in layers, apply effects and choose what can be \
                     adjusted later. Everything is saved automatically."
                ),
                )
                .color(pal().muted),
            );
            ui.add_space(16.0);
            ui.label(tr!("Nome", "Name"));
            let edit = ui.add(egui::TextEdit::singleline(&mut self.title).hint_text(tr!("Meu wallpaper", "My wallpaper")).desired_width(320.0));
            ui.add_space(8.0);
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let button = egui::Button::new(RichText::new(tr!("Criar", "Create")).strong().color(pal().on_accent)).fill(pal().accent);
            if ui.add_sized([140.0, 34.0], button).clicked() || enter {
                let title = if self.title.trim().is_empty() { tr!("Meu wallpaper", "My wallpaper") } else { &self.title };
                match Project::create(title) {
                    Ok(p) => {
                        self.title.clear();
                        self.start(p);
                    }
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
            }
            ui.add_space(20.0);
            ui.label(RichText::new(tr!("Para continuar um trabalho, selecione a cena na Biblioteca e use Editar.", "To pick up where you left off, select the scene in the Library and use Edit.")).color(pal().muted));
            if let Some(e) = &self.error {
                ui.add_space(12.0);
                ui.label(RichText::new(e).color(pal().danger));
            }
            });
        });
    }

    fn toolbar(&mut self, ctx: &egui::Context) -> Option<Action> {
        let mut action = None;
        let (mut close, mut undo, mut redo) = (false, false, false);
        if !ctx.wants_keyboard_input() {
            ctx.input_mut(|i| {
                use egui::{Key, Modifiers};
                redo |= i.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || i.consume_key(Modifiers::COMMAND, Key::Y);
                undo |= i.consume_key(Modifiers::COMMAND, Key::Z);
            });
        }
        let frame = Frame::new().fill(pal().panel).inner_margin(Margin::symmetric(14, 8));
        egui::TopBottomPanel::top("ferramentas").frame(frame).show(ctx, |ui| {
            let p = self.project.as_mut().unwrap();
            ui.horizontal(|ui| {
                close = ui.button(tr!("Fechar", "Close")).clicked();
                ui.add(egui::TextEdit::singleline(&mut p.doc.title).desired_width(200.0));
                undo |= ui.add_enabled(!p.undo.is_empty(), egui::Button::new(tr!("Desfazer", "Undo"))).clicked();
                redo |= ui.add_enabled(!p.redo.is_empty(), egui::Button::new(tr!("Refazer", "Redo"))).clicked();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let b = egui::Button::new(RichText::new(tr!("Aplicar ao desktop", "Apply to desktop")).strong().color(pal().on_accent)).fill(pal().accent);
                    if ui.add(b).clicked() {
                        action = Some(Action::Apply(p.root.clone()));
                    }
                    ui.label(RichText::new(tr!("Salvo automaticamente", "Saved automatically")).size(12.0).color(pal().muted));
                });
            });
            if let Some(e) = self.error.clone().or_else(|| self.preview.error()) {
                ui.horizontal_top(|ui| {
                    if self.error.is_some() && ui.small_button(tr!("Fechar aviso", "Dismiss")).clicked() {
                        self.error = None;
                    }
                    ui.add(egui::Label::new(RichText::new(e).color(pal().danger)).wrap());
                });
            }
        });
        if undo {
            self.step(true);
        } else if redo {
            self.step(false);
        }
        if close {
            self.project = None;
            self.canvas = None;
        }
        action
    }

    fn layers(&mut self, ctx: &egui::Context) {
        let mut pick = None;
        egui::SidePanel::left("camadas")
            .frame(Frame::new().fill(pal().panel).inner_margin(14))
            .resizable(false)
            .exact_width(230.0)
            .show(ctx, |ui| {
                let p = self.project.as_mut().unwrap();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr!("Camadas", "Layers")).size(16.0).strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.menu_button(tr!("Adicionar", "Add"), |ui| {
                            if ui.button(tr!("Imagem ou shader…", "Image or shader…")).clicked() {
                                pick = Some(Pick::NewLayer);
                                ui.close_menu();
                            }
                            if ui.button(tr!("Texto ou relógio", "Text or clock")).clicked() {
                                p.add(table(&[("type", "clock".into()), ("format", "%H:%M".into()), ("height", f(0.15)), ("position", pair(0.5, 0.3))]));
                                ui.close_menu();
                            }
                            if ui.button(tr!("Camada de ajuste", "Adjustment layer")).on_hover_text(tr!("Aplica efeitos a tudo o que está abaixo dela", "Applies effects to everything below it")).clicked() {
                                p.add(table(&[("type", "adjust".into()), ("effects", Value::Array(vec![]))]));
                                ui.close_menu();
                            }
                            ui.separator();
                            ui.label(RichText::new(tr!("Partículas", "Particles")).color(pal().muted));
                            for (name, t) in presets() {
                                if ui.button(name).clicked() {
                                    p.add(t);
                                    ui.close_menu();
                                }
                            }
                        });
                    });
                });
                ui.add_space(6.0);
                if ui.selectable_label(p.selected.is_none(), tr!("Projeto e propriedades", "Project and properties")).clicked() {
                    p.selected = None;
                    p.brush = None;
                }
                ui.separator();
                let mut op: Option<(usize, char)> = None;
                let n = p.doc.layers.len();
                egui::ScrollArea::vertical().max_height(ui.available_height() - 44.0).auto_shrink([false, true]).show(ui, |ui| {
                    // A última camada é desenhada por cima, então aparece primeiro
                    for i in (0..n).rev() {
                        let Some(t) = p.doc.layers[i].as_table_mut() else { continue };
                        ui.horizontal(|ui| {
                            ui.set_min_height(26.0);
                            ui.spacing_mut().interact_size.y = 26.0;
                            match bound(t, "visible") {
                                Some(_) => {
                                    ui.add_enabled(false, egui::Checkbox::without_text(&mut true)).on_disabled_hover_text(tr!("Controlada por uma propriedade", "Controlled by a property"));
                                }
                                None => {
                                    let mut v = t.get("visible").and_then(Value::as_bool).unwrap_or(true);
                                    if ui.checkbox(&mut v, "").on_hover_text(tr!("Visível", "Visible")).changed() {
                                        t.insert("visible".into(), v.into());
                                    }
                                }
                            }
                            let name = RichText::new(layer_name(t)).color(pal().text);
                            let b = egui::Button::new(name).selected(p.selected == Some(i)).truncate();
                            if ui.add_sized([ui.available_width(), 26.0], b).on_hover_text(kind_label(t)).clicked() {
                                op = Some((i, 's'));
                            }
                        });
                    }
                    if n == 0 {
                        ui.label(RichText::new(tr!("Nenhuma camada. Use Adicionar ou arraste arquivos para a janela.", "No layers. Use Add or drag files into the window.")).color(pal().muted));
                    }
                });
                ui.separator();
                ui.horizontal(|ui| {
                    let sel = p.selected;
                    let mut b = |ui: &mut egui::Ui, on: bool, text: &str, c: char| {
                        if ui.add_enabled(on, egui::Button::new(RichText::new(text).size(12.5))).clicked() {
                            op = sel.map(|i| (i, c));
                        }
                    };
                    ui.spacing_mut().button_padding = vec2(6.0, 4.0);
                    ui.spacing_mut().item_spacing.x = 4.0;
                    b(ui, sel.is_some_and(|i| i + 1 < n), tr!("Subir", "Up"), 'u');
                    b(ui, sel.is_some_and(|i| i > 0), tr!("Descer", "Down"), 'd');
                    b(ui, sel.is_some(), tr!("Duplicar", "Duplicate"), 'c');
                    b(ui, sel.is_some(), tr!("Excluir", "Delete"), 'x');
                });
                if let Some((i, c)) = op {
                    p.brush = None;
                    let l = &mut p.doc.layers;
                    p.selected = match c {
                        'u' => {
                            l.swap(i, i + 1);
                            Some(i + 1)
                        }
                        'd' => {
                            l.swap(i, i - 1);
                            Some(i - 1)
                        }
                        'c' => {
                            l.insert(i + 1, l[i].clone());
                            Some(i + 1)
                        }
                        'x' => {
                            l.remove(i);
                            l.len().checked_sub(1).map(|m| m.min(i))
                        }
                        _ => Some(i),
                    };
                }
            });
        if let Some(w) = pick {
            self.pick(ctx, w);
        }
    }

    fn canvas(&mut self, ui: &mut egui::Ui) {
        let p = self.project.as_mut().unwrap();
        let avail = ui.available_rect_before_wrap();
        let brush_bar = if p.brush.is_some() { 40.0 } else { 0.0 };
        let room = Rect::from_min_max(avail.min + vec2(0.0, brush_bar), avail.max);
        let w = room.width().min(room.height() * 16.0 / 9.0);
        let rect = Rect::from_center_size(room.center(), vec2(w, w * 9.0 / 16.0));
        let resp = ui.allocate_rect(rect, Sense::click_and_drag());
        let pointer = ui.ctx().pointer_hover_pos().filter(|m| rect.contains(*m));
        let uv = pointer.map(|m| [(m.x - rect.left()) / rect.width(), (m.y - rect.top()) / rect.height()]);
        // Pintando máscara, a cena fica parada na paralaxe para o traço cair no lugar certo
        let look = if p.brush.is_some() { Some([0.5, 0.5]) } else { uv };
        let k = ui.ctx().pixels_per_point();
        let size = [(rect.width() * k).min(1600.0) as u32, (rect.height() * k).min(900.0) as u32];
        if let Some(img) = self.preview.frame(size, look) {
            match &mut self.canvas {
                Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                None => self.canvas = Some(ui.ctx().load_texture("canvas", img, egui::TextureOptions::LINEAR)),
            }
        }
        let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let painter = ui.painter().with_clip_rect(rect);
        match &self.canvas {
            Some(t) => {
                painter.image(t.id(), rect, full, Color32::WHITE);
            }
            None => {
                painter.rect_filled(rect, 0.0, Color32::BLACK);
            }
        }
        let Some(i) = p.selected else { return };
        let Some(area) = p.layer_rect(i, rect) else { return };
        if p.brush.is_some() {
            let r = Self::paint(p, ui, &resp, area, pointer, &painter);
            if let Err(e) = r {
                self.error = Some(format!("{e:#}"));
            }
            let mut done = false;
            let b = p.brush.as_mut().unwrap();
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(Rect::from_min_size(avail.min, vec2(avail.width(), 32.0))), |ui| {
                ui.horizontal(|ui| {
                    ui.label(tr!("Máscara", "Mask"));
                    ui.selectable_value(&mut b.erase, false, tr!("Pintar", "Paint"));
                    ui.selectable_value(&mut b.erase, true, tr!("Apagar", "Erase"));
                    ui.add(egui::Slider::new(&mut b.radius, 0.005..=0.3).show_value(false).text(tr!("Pincel", "Brush")));
                    let mut fill = |ui: &mut egui::Ui, t: &str, v: u8| {
                        if ui.button(t).clicked() {
                            b.image.pixels_mut().for_each(|p| p.0[0] = v);
                            b.overlay = None;
                            b.changed = true;
                        }
                    };
                    fill(ui, tr!("Preencher", "Fill"), 255);
                    fill(ui, tr!("Limpar", "Clear"), 0);
                    done = ui.button(tr!("Concluir", "Done")).clicked();
                });
            });
            if done {
                p.brush = None;
            }
            return;
        }
        painter.rect_stroke(area, CornerRadius::ZERO, Stroke::new(1.5_f32, pal().accent), StrokeKind::Inside);
        // Arrastar move a camada, se ela tiver posição
        if resp.dragged() {
            let d = resp.drag_delta();
            let (dx, dy) = ((d.x / rect.width()) as f64, (d.y / rect.height()) as f64);
            let Some(t) = p.doc.layers[i].as_table_mut() else { return };
            match kind(t) {
                "particles" => {
                    let a = list(t, "area", [0.0, 0.0, 1.0, 1.0]);
                    t.insert("area".into(), self::area([a[0] + dx, a[1] + dy, a[2] + dx, a[3] + dy]));
                }
                "clock" => move_by(t, dx, dy),
                "image" if t.contains_key("height") => move_by(t, dx, dy),
                _ => {}
            }
        }
    }

    fn paint(p: &mut Project, ui: &egui::Ui, resp: &egui::Response, area: Rect, pointer: Option<Pos2>, painter: &egui::Painter) -> Result<()> {
        let b = p.brush.as_mut().unwrap();
        let (w, h) = b.image.dimensions();
        let radius = b.radius * painter.clip_rect().height();
        if resp.is_pointer_button_down_on() {
            if let Some(m) = resp.interact_pointer_pos() {
                let to = |q: Pos2| ((q.x - area.left()) / area.width() * w as f32, (q.y - area.top()) / area.height() * h as f32);
                let from = m - resp.drag_delta();
                let steps = (resp.drag_delta().length() / (radius * 0.25).max(1.0)).ceil().max(1.0) as i32;
                let (rx, ry) = (radius / area.width() * w as f32, radius / area.height() * h as f32);
                for s in 1..=steps {
                    let (cx, cy) = to(from.lerp(m, s as f32 / steps as f32));
                    for y in (cy - ry).max(0.0) as u32..((cy + ry + 1.0).clamp(0.0, h as f32) as u32) {
                        for x in (cx - rx).max(0.0) as u32..((cx + rx + 1.0).clamp(0.0, w as f32) as u32) {
                            let d = ((x as f32 - cx) / rx).hypot((y as f32 - cy) / ry);
                            let a = ((1.0 - d) * 2.0).clamp(0.0, 1.0);
                            let v = &mut b.image.get_pixel_mut(x, y).0[0];
                            *v = if b.erase { (*v).min(255 - (a * 255.0) as u8) } else { (*v).max((a * 255.0) as u8) };
                        }
                    }
                }
                b.overlay = None;
                b.changed = true;
            }
        } else if b.changed {
            b.changed = false;
            // Nome novo a cada traço: a prévia percebe a troca e o desfazer volta ao arquivo antigo
            let dir = p.root.join("mascaras");
            std::fs::create_dir_all(&dir)?;
            let stamp = chrono::Local::now().format("%Y%m%d%H%M%S%3f");
            let name = format!("mascara-{stamp}.png");
            b.image.save(dir.join(&name))?;
            if let Some(e) = p.doc.layers[b.layer].get_mut("effects").and_then(|e| e.get_mut(b.effect)).and_then(Value::as_table_mut) {
                e.insert("mask".into(), format!("mascaras/{name}").into());
            }
        }
        let tex = b.overlay.get_or_insert_with(|| {
            let px = b.image.pixels().map(|p| Color32::from_rgba_unmultiplied(255, 40, 80, (p.0[0] as f32 * 0.45) as u8)).collect();
            let img = egui::ColorImage { size: [w as usize, h as usize], pixels: px };
            ui.ctx().load_texture("mascara", img, egui::TextureOptions::LINEAR)
        });
        painter.image(tex.id(), area, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        if let Some(m) = pointer {
            painter.circle_stroke(m, radius, Stroke::new(1.5_f32, Color32::WHITE));
        }
        Ok(())
    }

    fn inspector(&mut self, ui: &mut egui::Ui) {
        let mut pick = None;
        let p = self.project.as_mut().unwrap();
        let Some(i) = p.selected else {
            project_panel(ui, &mut p.doc);
            return;
        };
        let defs = p.doc.properties.clone();
        let Some(t) = p.doc.layers.get_mut(i).and_then(Value::as_table_mut) else { return };
        let kind = kind(t);
        ui.label(RichText::new(kind_label(t)).size(16.0).strong());
        let mut name = layer_name(t);
        if ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY)).changed() {
            t.insert("name".into(), name.into());
        }
        ui.add_space(8.0);
        let s = |ui: &mut egui::Ui, t: &mut Table, k: &str, l: &str, r: (f64, f64), d: f64| slider(ui, t, &defs, k, l, r, d);
        s(ui, t, "opacity", tr!("Opacidade", "Opacity"), (0.0, 1.0), 1.0);
        s(ui, t, "parallax", tr!("Paralaxe com o mouse", "Mouse parallax"), (-2.0, 2.0), 0.0);
        let bools = |k: &PropKind| matches!(k, PropKind::Bool { .. });
        if !bound_row(ui, t, "visible", tr!("Visível", "Visible"), true.into()) && defs.values().any(|d| bools(&d.kind)) {
            ui.horizontal(|ui| {
                ui.label(tr!("Visibilidade", "Visibility"));
                link_menu(ui, t, "visible", &defs, bools);
            });
        }
        let mut add = t.get("blend").and_then(Value::as_str) == Some("add");
        if ui.checkbox(&mut add, tr!("Somar luz ao fundo", "Add light to what is below")).changed() {
            t.insert("blend".into(), if add { "add" } else { "normal" }.into());
        }
        ui.add_space(6.0);
        ui.separator();
        match kind {
            "image" => {
                if ui.button(tr!("Trocar imagem…", "Replace image…")).clicked() {
                    pick = Some(Pick::Replace(i, "file"));
                }
                let mut cover = !t.contains_key("height");
                if ui.checkbox(&mut cover, tr!("Cobrir a tela inteira", "Cover the whole screen")).changed() {
                    if cover {
                        t.remove("height");
                        t.remove("position");
                    } else {
                        t.insert("height".into(), f(0.5));
                    }
                }
                if !cover {
                    s(ui, t, "height", tr!("Tamanho", "Size"), (0.02, 2.0), 0.5);
                    pair_row(ui, t, "position", tr!("Posição", "Position"), ["x ", "y "], (-1.0, 2.0), [0.5, 0.5], 0.005);
                }
                color(ui, t, &defs, "color", tr!("Tonalidade", "Tint"), "#ffffff");
                egui::CollapsingHeader::new(tr!("Movimento", "Motion")).default_open(true).show(ui, |ui| {
                    pair_row(ui, t, "sway", tr!("Balanço", "Sway"), [tr!("graus ", "degrees "), tr!("período ", "period ")], (0.0, 60.0), [0.0, 0.0], 0.05);
                    pair_row(ui, t, "bob", tr!("Flutuação", "Bobbing"), [tr!("altura ", "height "), tr!("período ", "period ")], (0.0, 60.0), [0.0, 0.0], 0.005);
                    pair_row(ui, t, "scroll", tr!("Rolagem", "Scrolling"), ["x ", "y "], (-2.0, 2.0), [0.0, 0.0], 0.002);
                    s(ui, t, "spin", tr!("Rotação (graus/s)", "Rotation (degrees/s)"), (-180.0, 180.0), 0.0);
                    s(ui, t, "bass_scale", tr!("Pulsar com o grave", "Pulse with the bass"), (0.0, 1.0), 0.0);
                });
            }
            "particles" => {
                s(ui, t, "count", tr!("Quantidade", "Amount"), (0.0, 2000.0), 100.0);
                color(ui, t, &defs, "color", tr!("Cor", "Color"), "#ffffff");
                ui.horizontal(|ui| {
                    if ui.button(tr!("Imagem da partícula…", "Particle image…")).clicked() {
                        pick = Some(Pick::Replace(i, "sprite"));
                    }
                    if t.contains_key("sprite") && ui.button(tr!("Remover", "Remove")).clicked() {
                        t.remove("sprite");
                    }
                });
                pair_row(ui, t, "size", tr!("Tamanho", "Size"), [tr!("mín ", "min "), tr!("máx ", "max ")], (0.0005, 1.0), [0.004, 0.01], 0.0005);
                pair_row(ui, t, "life", tr!("Duração (s)", "Lifetime (s)"), [tr!("mín ", "min "), tr!("máx ", "max ")], (0.1, 120.0), [4.0, 8.0], 0.05);
                pair_row(ui, t, "velocity", tr!("Velocidade", "Speed"), ["x ", "y "], (-5.0, 5.0), [0.0, 0.0], 0.005);
                s(ui, t, "spread", tr!("Dispersão", "Spread"), (0.0, 1.0), 0.0);
                s(ui, t, "turbulence", tr!("Turbulência", "Turbulence"), (0.0, 0.5), 0.0);
                s(ui, t, "twinkle", tr!("Cintilação", "Twinkle"), (0.0, 1.0), 0.0);
                s(ui, t, "stretch", tr!("Alongamento", "Stretch"), (0.1, 40.0), 1.0);
                let mut a = list(t, "area", [0.0, 0.0, 1.0, 1.0]);
                ui.label(tr!("Área onde nascem", "Spawn area"));
                egui::Grid::new("area").show(ui, |ui| {
                    let mut changed = false;
                    for (n, (k, l)) in [(0, tr!("esquerda ", "left ")), (2, tr!("direita ", "right ")), (1, tr!("topo ", "top ")), (3, tr!("base ", "bottom "))].into_iter().enumerate() {
                        changed |= ui.add(egui::DragValue::new(&mut a[k]).speed(0.005).range(-1.0..=2.0).max_decimals(3).prefix(l)).changed();
                        if n == 1 {
                            ui.end_row();
                        }
                    }
                    if changed {
                        t.insert("area".into(), area(a));
                    }
                });
            }
            "clock" => {
                let mut text = t.get("format").and_then(Value::as_str).unwrap_or("%H:%M").to_string();
                ui.label(tr!("Texto", "Text"));
                if ui.add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY)).changed() {
                    t.insert("format".into(), text.into());
                }
                ui.label(RichText::new(tr!("%H:%M hora · %S segundos · %d/%m data · %A dia da semana", "%H:%M time · %S seconds · %m/%d date · %A weekday")).size(12.0).color(pal().muted));
                let mut font = t.get("font").and_then(Value::as_str).unwrap_or("").to_string();
                ui.label(tr!("Fonte", "Font"));
                if ui.add(egui::TextEdit::singleline(&mut font).hint_text(tr!("Padrão do sistema", "System default")).desired_width(f32::INFINITY)).changed() {
                    if font.is_empty() {
                        t.remove("font");
                    } else {
                        t.insert("font".into(), font.into());
                    }
                }
                s(ui, t, "height", tr!("Tamanho", "Size"), (0.01, 1.0), 0.1);
                color(ui, t, &defs, "color", tr!("Cor", "Color"), "#ffffff");
                pair_row(ui, t, "position", tr!("Posição", "Position"), ["x ", "y "], (-1.0, 2.0), [0.5, 0.5], 0.005);
            }
            _ => {}
        }
        if matches!(kind, "image" | "adjust") {
            ui.add_space(6.0);
            ui.separator();
            let paint = effects_panel(ui, t, &defs, p.brush.as_ref().filter(|b| b.layer == i).map(|b| b.effect));
            if let Some(e) = paint {
                self.start_brush(i, e);
            }
        }
        if let Some(w) = pick {
            self.pick(ui.ctx(), w);
        }
    }

    fn start_brush(&mut self, layer: usize, effect: usize) {
        let p = self.project.as_mut().unwrap();
        let t = p.doc.layers[layer].as_table().cloned().unwrap_or_default();
        let [w, h] = match t.get("file").and_then(Value::as_str) {
            Some(file) => p.image_size(file),
            None => [16.0, 9.0],
        };
        let k = 960.0 / w.max(h);
        let (w, h) = (((w * k) as u32).max(1), ((h * k) as u32).max(1));
        let old = t.get("effects").and_then(|e| e.get(effect)?.get("mask")?.as_str().map(|m| p.root.join(m)));
        let image = match old.and_then(|f| image::open(f).ok()) {
            Some(i) => image::imageops::resize(&i.into_luma8(), w, h, image::imageops::FilterType::Triangle),
            None => image::GrayImage::new(w, h),
        };
        p.brush = Some(Brush { layer, effect, image, overlay: None, radius: 0.05, erase: false, changed: false });
    }
}

fn move_by(t: &mut Table, dx: f64, dy: f64) {
    let q = list(t, "position", [0.5, 0.5]);
    t.insert("position".into(), pair(q[0] + dx, q[1] + dy));
}

/// Devolve o efeito cuja máscara o usuário quer pintar.
fn effects_panel(ui: &mut egui::Ui, layer: &mut Table, defs: &Defs, painting: Option<usize>) -> Option<usize> {
    let mut paint = None;
    let list = layer.entry("effects").or_insert_with(|| Value::Array(vec![]));
    let Some(list) = list.as_array_mut() else { return None };
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr!("Efeitos", "Effects")).size(16.0).strong());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.menu_button(tr!("Adicionar", "Add"), |ui| {
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for e in effects::EFFECTS {
                        if ui.button(pick(e.label)).clicked() {
                            list.push(Value::Table(table(&[("type", e.id.into())])));
                            ui.close_menu();
                        }
                    }
                });
            });
        });
    });
    let mut op = None;
    let n = list.len();
    for (i, v) in list.iter_mut().enumerate() {
        let Some(t) = v.as_table_mut() else { continue };
        let def: Option<&EffectDef> = t.get("type").and_then(Value::as_str).and_then(effects::find);
        let label = def.map_or(tr!("Efeito desconhecido", "Unknown effect"), |d| pick(d.label));
        ui.push_id(i, |ui| {
            egui::CollapsingHeader::new(label).id_salt("efeito").default_open(true).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let mut on = t.get("visible").and_then(Value::as_bool).unwrap_or(true);
                    if ui.checkbox(&mut on, tr!("Ativo", "On")).changed() {
                        t.insert("visible".into(), on.into());
                    }
                    if ui.add_enabled(i > 0, egui::Button::new(tr!("Antes", "Earlier")).small()).clicked() {
                        op = Some((i, 'u'));
                    }
                    if ui.add_enabled(i + 1 < n, egui::Button::new(tr!("Depois", "Later")).small()).clicked() {
                        op = Some((i, 'd'));
                    }
                    if ui.small_button(tr!("Excluir", "Delete")).clicked() {
                        op = Some((i, 'x'));
                    }
                });
                if let Some(d) = def {
                    for x in d.params {
                        slider(ui, t, defs, x.name, pick(x.label), (x.min as f64, x.max as f64), x.default as f64);
                    }
                    if let Some(c) = d.color {
                        color(ui, t, defs, "color", tr!("Cor", "Color"), c);
                    }
                }
                ui.horizontal(|ui| {
                    let has = t.contains_key("mask");
                    let text = if painting == Some(i) { tr!("Pintando…", "Painting…") } else if has { tr!("Editar máscara", "Edit mask") } else { tr!("Pintar máscara", "Paint mask") };
                    if ui.button(text).on_hover_text(tr!("Escolha com o pincel onde o efeito aparece", "Use the brush to choose where the effect shows")).clicked() {
                        paint = Some(i);
                    }
                    if has && ui.button(tr!("Remover máscara", "Remove mask")).clicked() {
                        t.remove("mask");
                    }
                });
            });
        });
    }
    match op {
        Some((i, 'u')) => list.swap(i, i - 1),
        Some((i, 'd')) => list.swap(i, i + 1),
        Some((i, _)) => {
            list.remove(i);
        }
        None => {}
    }
    paint
}

fn project_panel(ui: &mut egui::Ui, doc: &mut Manifest) {
    ui.label(RichText::new(tr!("Projeto", "Project")).size(16.0).strong());
    ui.label(tr!("Autor", "Author"));
    ui.add(egui::TextEdit::singleline(&mut doc.author).desired_width(f32::INFINITY));
    ui.label(tr!("Descrição", "Description"));
    ui.add(egui::TextEdit::multiline(&mut doc.description).desired_rows(3).desired_width(f32::INFINITY));
    ui.add_space(10.0);
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr!("Propriedades", "Properties")).size(16.0).strong());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.menu_button(tr!("Adicionar", "Add"), |ui| {
                let kinds = [
                    (tr!("Número", "Number"), tr!("numero", "number"), PropKind::Float { default: 1.0, min: 0.0, max: 1.0 }),
                    (tr!("Cor", "Color"), tr!("cor", "color"), PropKind::Color { default: "#ffffff".into() }),
                    (tr!("Ligado/desligado", "On/off"), tr!("opcao", "toggle"), PropKind::Bool { default: true }),
                ];
                for (label, name, kind) in kinds {
                    if ui.button(label).clicked() {
                        let key = (1..).map(|i| format!("{name}{i}")).find(|k| !doc.properties.contains_key(k)).unwrap();
                        let order = doc.properties.values().map(|p| p.order).max().unwrap_or(0) + 1;
                        doc.properties.insert(key, PropDef { label: Some(label.into()), order, kind });
                        ui.close_menu();
                    }
                }
            });
        });
    });
    ui.label(
        RichText::new(tr!("Aparecem na Biblioteca para quem usa o wallpaper. Ligue uma propriedade a um campo pelo botão \"ligar\" no inspetor da camada.", "Shown in the Library to whoever uses the wallpaper. Attach a property to a field with the \"link\" button in the layer inspector."))
            .size(12.0)
            .color(pal().muted),
    );
    let mut remove = None;
    for (key, d) in &mut doc.properties {
        ui.add_space(8.0);
        ui.push_id(key, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(key).color(pal().accent));
                if ui.small_button(tr!("Excluir", "Delete")).clicked() {
                    remove = Some(key.clone());
                }
            });
            let mut label = d.label.clone().unwrap_or_default();
            if ui.add(egui::TextEdit::singleline(&mut label).hint_text(tr!("Rótulo", "Label")).desired_width(f32::INFINITY)).changed() {
                d.label = Some(label);
            }
            match &mut d.kind {
                PropKind::Float { default, min, max } => {
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(min).speed(0.05).prefix(tr!("mín ", "min ")));
                        ui.add(egui::DragValue::new(max).speed(0.05).prefix(tr!("máx ", "max ")));
                        *max = max.max(*min);
                        ui.add(egui::DragValue::new(default).speed(0.01).range(*min..=*max).prefix(tr!("padrão ", "default ")));
                        *default = default.max(*min).min(*max);
                    });
                }
                PropKind::Bool { default } => {
                    ui.checkbox(default, tr!("Ligado por padrão", "On by default"));
                }
                PropKind::Color { default } => {
                    let mut c = parse_color(default).unwrap_or_default().map(|v| (v * 255.0).round() as u8);
                    if ui.color_edit_button_srgb(&mut c).changed() {
                        *default = format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
                    }
                }
                PropKind::Choice { .. } | PropKind::Text { .. } | PropKind::File { .. } => {}
            }
        });
    }
    if let Some(k) = remove {
        let d = doc.properties.remove(&k).unwrap();
        // Quem usava a propriedade fica com o valor padrão dela
        let value = Value::try_from(d.default_value()).unwrap_or(Value::Boolean(true));
        doc.layers.iter_mut().for_each(|l| unbind(l, &format!("${k}"), &value));
    }
}

fn unbind(v: &mut Value, name: &str, with: &Value) {
    match v {
        Value::String(s) if s == name => *v = with.clone(),
        Value::Array(a) => a.iter_mut().for_each(|x| unbind(x, name, with)),
        Value::Table(t) => t.iter_mut().for_each(|(_, x)| unbind(x, name, with)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_roundtrip_with_effects_and_properties() {
        let mut doc = Manifest::simple("Teste".into(), Kind::Scene, None);
        for (_, t) in presets() {
            doc.layers.push(Value::Table(t));
        }
        doc.layers.push(Value::Table(table(&[
            ("type", "adjust".into()),
            ("opacity", "$n".into()),
            ("effects", Value::Array(vec![Value::Table(table(&[("type", "ondas".into()), ("forca", "$n".into())]))])),
        ])));
        doc.properties.insert("n".into(), PropDef { label: None, order: 1, kind: PropKind::Float { default: 0.5, min: 0.0, max: 1.0 } });
        let text = toml::to_string_pretty(&doc).unwrap();
        let back: Manifest = toml::from_str(&text).unwrap();
        assert_eq!(toml::to_string_pretty(&back).unwrap(), text);
        assert_eq!(back.layers.len(), 8);
        let mut l = back.layers[7].clone();
        unbind(&mut l, "$n", &f(0.5));
        assert!(!l.to_string().contains('$'));
    }

    #[test]
    fn slugs() {
        assert_eq!(slug("Manhã de Verão!"), "manha-de-verao");
        assert_eq!(slug("../.."), "wallpaper");
    }
}
