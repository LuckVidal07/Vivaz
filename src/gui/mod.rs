//! Interface gráfica: biblioteca, propriedades e ajustes. Conversa com o daemon via IPC.

mod editor;
mod icon;
mod preview;
mod theme;
mod thumbs;
mod watch;
mod worker;

use crate::lang::{pick, tr, trf};
use crate::{
    config::{AppIcon, Config, Fit, Language, Layer, Props, Theme, X11Mode},
    ipc::{Request, Status},
    library, steam,
    manifest::{parse_color, Kind, PropKind, PropValue, Wallpaper},
};
use anyhow::{Context, Result};
use eframe::egui::{
    self, vec2, Align, Color32, CornerRadius, FontId, Frame, Layout, Margin, RichText, Sense, Stroke, StrokeKind,
};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver, Sender},
    time::{Duration, Instant},
};
use editor::{Action, Editor};
use theme::pal;
use thumbs::Thumbs;
use watch::Watch;
use worker::Worker;

/// No Wayland, esperar a tela ao desenhar congela a janela enquanto ela está minimizada: o compositor não pede
/// novos quadros, e o sistema a dá como travada. Lá o ritmo é limitado em `App::update`.
fn on_wayland() -> bool {
    cfg!(target_os = "linux") && ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()))
}

pub fn run() -> Result<()> {
    let cfg = Config::load().unwrap_or_default();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Vivaz")
            .with_icon(icon::window(cfg.settings.icon))
            .with_app_id("vivaz")
            .with_inner_size([1120.0, 720.0])
            .with_min_inner_size([960.0, 480.0]),
        vsync: !on_wayland(),
        ..Default::default()
    };
    eframe::run_native("vivaz", options, Box::new(|cc| Ok(Box::new(App::new(&cc.egui_ctx)))))
        .map_err(|e| anyhow::anyhow!(trf!("não foi possível abrir a janela: {e}", "could not open the window: {e}")))
}

#[derive(PartialEq)]
enum Tab {
    Library,
    Editor,
    Look,
    Settings,
}

enum Picked {
    File(PathBuf),
    Folder(PathBuf),
}

struct App {
    /// Tema e ícone já aplicados à janela
    look: (Theme, AppIcon),
    icons: Vec<egui::TextureHandle>,
    /// Último quadro desenhado, quando é preciso limitar o ritmo aqui
    paced: Option<Instant>,
    cfg: Config,
    items: Vec<Wallpaper>,
    selected: Option<PathBuf>,
    /// Monitor de destino; `None` = todos
    target: Option<String>,
    /// Wallpaper pedido e ainda não aplicado
    applying: Option<PathBuf>,
    tab: Tab,
    search: String,
    status: Option<Status>,
    error: Option<String>,
    /// Aviso de que algo deu certo
    notice: Option<String>,
    watch: Watch,
    worker: Worker,
    thumbs: Thumbs,
    editor: Editor,
    picked: (Sender<Picked>, Receiver<Picked>),
}

impl App {
    fn new(ctx: &egui::Context) -> Self {
        let (cfg, error) = match Config::load() {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(format!("{e:#}"))),
        };
        theme::apply(ctx, cfg.settings.theme);
        // Uma atualização do programa pode ter mudado o atalho de que o do ícone foi copiado
        if cfg.settings.icon != AppIcon::Vivaz {
            if let Err(e) = icon::install(cfg.settings.icon) {
                log::warn!("ícone: {e:#}");
            }
        }
        Self {
            look: (cfg.settings.theme, cfg.settings.icon),
            icons: vec![],
            paced: on_wayland().then(Instant::now),
            watch: Watch::start(ctx.clone(), &cfg),
            notice: None,
            items: library::scan(&cfg),
            selected: cfg.wallpaper.clone(),
            cfg,
            target: None,
            applying: None,
            tab: Tab::Library,
            search: String::new(),
            status: None,
            error,
            worker: Worker::start(ctx.clone()),
            thumbs: Thumbs::start(ctx.clone()),
            editor: Editor::new(ctx),
            picked: channel(),
        }
    }

    fn is_active(&self, path: &Path) -> bool {
        match &self.status {
            Some(s) => s.outputs.iter().any(|o| o.wallpaper.as_deref() == Some(path) && o.error.is_none()),
            None => false,
        }
    }

    fn receive(&mut self) {
        while let Some(r) = self.worker.poll() {
            self.applying = None;
            match r {
                Ok(s) => self.status = Some(s),
                Err(e) => {
                    self.error = Some(format!("{e:#}"));
                    // O daemon recusou algo: volta ao que está de fato gravado.
                    if let Ok(c) = Config::load() {
                        self.cfg = c;
                    }
                }
            }
        }
        if let Some(items) = self.watch.poll() {
            let new: Vec<&Wallpaper> = items.iter().filter(|w| !self.items.iter().any(|o| o.path == w.path)).collect();
            if let Some(first) = new.first() {
                self.notice = Some(match new.len() {
                    1 => trf!("Adicionado à Biblioteca: {}", "Added to the Library: {}", first.manifest.title),
                    n => trf!("{n} wallpapers adicionados à Biblioteca", "{n} wallpapers added to the Library"),
                });
                self.selected = Some(first.path.clone());
            }
            self.items = items;
        }
        while let Ok(p) = self.picked.1.try_recv() {
            let r = match p {
                Picked::File(f) => add_file(&f).map(|p| self.selected = Some(p)),
                Picked::Folder(d) => {
                    if !self.cfg.settings.library.contains(&d) {
                        self.cfg.settings.library.push(d);
                        self.push_settings();
                    }
                    Ok(())
                }
            };
            if let Err(e) = r {
                self.error = Some(format!("{e:#}"));
            }
            self.items = library::scan(&self.cfg);
        }
    }

    fn open_steam(&mut self, page: &str) {
        if let Err(e) = steam::open(page) {
            self.error = Some(format!("{e:#}"));
        }
    }

    fn push_settings(&self) {
        self.worker.send(Request::Settings { settings: self.cfg.settings.clone() });
    }

    fn push_playlist(&self) {
        self.worker.send(Request::Playlist { playlist: self.cfg.playlist.clone() });
    }

    fn pick(&self, ctx: &egui::Context, folder: bool) {
        let (tx, ctx) = (self.picked.0.clone(), ctx.clone());
        // O portal bloqueia até o usuário escolher.
        std::thread::spawn(move || {
            let d = rfd::FileDialog::new();
            let p = if folder {
                d.set_title(tr!("Pasta com wallpapers", "Folder with wallpapers")).pick_folder().map(Picked::Folder)
            } else {
                d.set_title(tr!("Adicionar wallpaper", "Add wallpaper"))
                    .add_filter(
                        tr!("Vídeos, imagens e shaders", "Videos, images and shaders"),
                        &["mp4", "webm", "mkv", "mov", "avi", "gif", "png", "jpg", "jpeg", "webp", "bmp", "glsl", "frag"],
                    )
                    .pick_file()
                    .map(Picked::File)
            };
            if let Some(p) = p {
                let _ = tx.send(p);
                ctx.request_repaint();
            }
        });
    }

    fn header(&mut self, ctx: &egui::Context) {
        let frame = Frame::new().fill(pal().header).inner_margin(Margin::symmetric(16, 10));
        egui::TopBottomPanel::top("topo").frame(frame).show_separator_line(pal().width > 0.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Vivaz").size(20.0).strong().color(if pal().retro { pal().text } else { pal().accent }));
                ui.add_space(12.0);
                ui.selectable_value(&mut self.tab, Tab::Library, tr!("Biblioteca", "Library"));
                ui.selectable_value(&mut self.tab, Tab::Editor, tr!("Criar", "Create"));
                ui.selectable_value(&mut self.tab, Tab::Look, tr!("Aparência", "Appearance"));
                ui.selectable_value(&mut self.tab, Tab::Settings, tr!("Ajustes", "Settings"));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let paused = self.status.as_ref().is_some_and(|s| s.paused);
                    let connected = self.status.is_some();
                    let label = if paused { tr!("Retomar", "Resume") } else { tr!("Pausar", "Pause") };
                    if ui.add_enabled(connected, egui::Button::new(label)).clicked() {
                        self.worker.send(Request::Pause { paused: Some(!paused) });
                    }
                    if self.tab == Tab::Library {
                        if ui.button(tr!("Adicionar pasta…", "Add folder…")).clicked() {
                            self.pick(ctx, true);
                        }
                        if ui.button(tr!("Adicionar arquivo…", "Add file…")).clicked() {
                            self.pick(ctx, false);
                        }
                        let tip = tr!("Abre a Oficina do Wallpaper Engine na Steam, já com o texto da busca. O que você assinar aparece aqui sozinho.", "Opens the Wallpaper Engine Workshop on Steam with your search text. Whatever you subscribe to shows up here by itself.");
                        if ui.button(tr!("Oficina da Steam", "Steam Workshop")).on_hover_text(tip).clicked() {
                            self.open_steam(&steam::browse(&self.search));
                        }
                        ui.add(egui::TextEdit::singleline(&mut self.search).hint_text(tr!("Buscar", "Search")).desired_width(180.0));
                    }
                });
            });
        });
        if let Some(n) = self.notice.clone() {
            let frame = Frame::new().fill(pal().notice_bg).inner_margin(Margin::symmetric(16, 8));
            egui::TopBottomPanel::top("aviso").frame(frame).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button(tr!("Fechar", "Close")).clicked() {
                        self.notice = None;
                    }
                    ui.label(RichText::new(n).color(pal().accent));
                });
            });
        }
        if let Some(e) = self.error.clone() {
            let frame = Frame::new().fill(pal().error_bg).inner_margin(Margin::symmetric(16, 8));
            egui::TopBottomPanel::top("erro").frame(frame).show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    if ui.button(tr!("Fechar", "Close")).clicked() {
                        self.error = None;
                    }
                    ui.add(egui::Label::new(RichText::new(e).color(pal().danger)).wrap());
                });
            });
        }
    }

    fn library(&mut self, ui: &mut egui::Ui) {
        let q = self.search.to_lowercase();
        let visible: Vec<usize> = (0..self.items.len())
            .filter(|i| {
                let m = &self.items[*i].manifest;
                q.is_empty() || m.title.to_lowercase().contains(&q) || m.author.to_lowercase().contains(&q)
            })
            .collect();
        if visible.is_empty() {
            ui.vertical_centered(|ui| {
                ui.add_space(ui.available_height() * 0.4);
                ui.label(RichText::new(tr!("Nenhum wallpaper encontrado", "No wallpapers found")).color(pal().muted));
                ui.add_space(10.0);
                if ui.button(tr!("Procurar na Oficina da Steam", "Search the Steam Workshop")).clicked() {
                    self.open_steam(&steam::browse(&self.search));
                }
            });
            return;
        }
        let gap = 14.0;
        let width = ui.available_width() - 8.0;
        let cols = ((width + gap) / (230.0 + gap)).floor().max(1.0) as usize;
        let w = (width - gap * (cols - 1) as f32) / cols as f32;
        let size = vec2(w, w * 9.0 / 16.0 + 50.0);
        ui.spacing_mut().item_spacing = vec2(gap, gap);
        egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, size.y, visible.len().div_ceil(cols), |ui, rows| {
            for r in rows {
                ui.horizontal(|ui| {
                    for i in visible.iter().skip(r * cols).take(cols) {
                        self.card(ui, *i, size);
                    }
                });
            }
        });
    }

    fn card(&mut self, ui: &mut egui::Ui, i: usize, size: egui::Vec2) {
        let w = &self.items[i];
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, format!("Wallpaper {}", w.manifest.title))
        });
        let selected = self.selected.as_deref() == Some(&w.path);
        let active = self.is_active(&w.path);
        let c = pal();
        let radius = c.corners();
        let p = ui.painter();
        theme::card(p, rect);
        let bar = if c.retro { theme::TITLE } else { 0.0 };
        let img = egui::Rect::from_min_size(rect.min + vec2(0.0, bar), vec2(size.x, size.x * 9.0 / 16.0));
        let top = if c.retro { CornerRadius::ZERO } else { CornerRadius { sw: 0, se: 0, ..radius } };
        let supported = w.manifest.kind != Kind::Unsupported;
        match self.thumbs.get(w) {
            Some(t) => {
                // Recorta ao centro para preencher 16:9
                let ts = t.size_vec2();
                let k = (img.width() / ts.x).max(img.height() / ts.y);
                let uv = egui::Rect::from_center_size(
                    egui::pos2(0.5, 0.5),
                    vec2(img.width() / (ts.x * k), img.height() / (ts.y * k)),
                );
                let tint = if supported { Color32::WHITE } else { Color32::from_gray(90) };
                egui::Image::new(&t).uv(uv).tint(tint).corner_radius(top).paint_at(ui, img);
            }
            None => {
                p.rect_filled(img, top, pal().bg);
                let label = if self.thumbs.failed(w) { tr!("Sem prévia", "No preview") } else { tr!("Gerando prévia…", "Creating preview…") };
                p.text(img.center(), egui::Align2::CENTER_CENTER, label, FontId::proportional(13.0), pal().muted);
            }
        }
        let text = |y: f32, s: String, size: f32, color: Color32| {
            let mut job = egui::text::LayoutJob::simple_singleline(s, FontId::proportional(size), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 20.0);
            let galley = ui.fonts(|f| f.layout_job(job));
            p.galley(egui::pos2(rect.left() + 10.0, img.bottom() + y), galley, color);
        };
        if c.retro {
            theme::title_bar(p, rect, &w.manifest.title, i);
        } else {
            text(7.0, w.manifest.title.clone(), 14.5, c.text);
        }
        let (sub, color) =
            if active { (trf!("{} · em uso", "{} · in use", w.manifest.kind.label()), pal().accent) } else { (w.manifest.kind.label().into(), pal().muted) };
        text(if c.retro { 4.0 } else { 27.0 }, sub, 12.5, color);
        let stroke = if selected {
            Stroke::new(if c.retro { 4.0_f32 } else { 2.0 }, c.accent)
        } else if resp.hovered() || resp.has_focus() {
            Stroke::new(c.width.max(1.0) + if c.retro { 1.0 } else { 0.0 }, if c.retro { c.selected } else { c.muted })
        } else {
            c.outline()
        };
        p.rect_stroke(rect, radius, stroke, StrokeKind::Inside);

        let path = w.path.clone();
        if resp.double_clicked() && supported {
            self.apply(path.clone());
        }
        if resp.clicked() {
            self.selected = Some(path);
        }
    }

    fn apply(&mut self, path: PathBuf) {
        self.error = None;
        self.applying = Some(path.clone());
        self.worker.send(Request::Set { path: path.clone(), output: self.target.clone() });
        match &self.target {
            Some(o) => {
                self.cfg.outputs.insert(o.clone(), path);
            }
            None => {
                self.cfg.outputs.clear();
                self.cfg.wallpaper = Some(path);
            }
        }
    }

    fn details(&mut self, ui: &mut egui::Ui) {
        let Some(w) = self.items.iter().find(|w| Some(&w.path) == self.selected.as_ref()).cloned() else {
            ui.add_space(8.0);
            ui.label(RichText::new(tr!("Selecione um wallpaper para ver suas opções.", "Select a wallpaper to see its options.")).color(pal().muted));
            return;
        };
        ui.add(egui::Label::new(RichText::new(&w.manifest.title).size(18.0).strong()).wrap());
        let author = if w.manifest.author.is_empty() { String::new() } else { format!(" · {}", w.manifest.author) };
        ui.label(RichText::new(format!("{}{author}", w.manifest.kind.label())).color(pal().muted));
        if !w.manifest.description.is_empty() {
            ui.add_space(4.0);
            ui.label(&w.manifest.description);
        }
        ui.add_space(12.0);
        if let Some(n) = &w.note {
            ui.label(RichText::new(n).color(pal().danger));
            return;
        }

        let outputs = self.status.as_ref().map(|s| s.outputs.clone()).unwrap_or_default();
        if outputs.len() > 1 {
            let label = self.target.clone().unwrap_or_else(|| tr!("Todos os monitores", "All monitors").into());
            egui::ComboBox::from_id_salt("monitor").selected_text(label).width(ui.available_width()).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.target, None, tr!("Todos os monitores", "All monitors"));
                for o in &outputs {
                    let text = format!("{} ({}x{})", o.name, o.width, o.height);
                    ui.selectable_value(&mut self.target, Some(o.name.clone()), text);
                }
            });
            ui.add_space(6.0);
        }
        let button = egui::Button::new(RichText::new(if self.applying.as_ref() == Some(&w.path) { tr!("Preparando…", "Preparing…") } else { tr!("Aplicar", "Apply") }).strong().color(pal().on_accent)).fill(pal().accent);
        if ui.add_sized([ui.available_width(), 34.0], button).clicked() {
            self.apply(w.path.clone());
        }
        if w.manifest.kind == Kind::Scene && ui.add_sized([ui.available_width(), 30.0], egui::Button::new(tr!("Editar", "Edit"))).clicked() {
            self.editor.open(&w.path);
            self.tab = Tab::Editor;
        }
        if let Some(id) = steam::item_id(&w.path) {
            if ui.add_sized([ui.available_width(), 30.0], egui::Button::new(tr!("Ver na Oficina", "View in Workshop"))).on_hover_text(tr!("Página do autor na Steam: avaliar, comentar ou cancelar a assinatura", "The item's Steam page: rate, comment or unsubscribe")).clicked() {
                self.open_steam(&steam::item(id));
            }
        }
        ui.add_space(4.0);
        let mut listed = self.cfg.playlist.items.contains(&w.path);
        if ui.checkbox(&mut listed, tr!("Incluir na playlist", "Include in playlist")).changed() {
            if listed {
                self.cfg.playlist.items.push(w.path.clone());
            } else {
                self.cfg.playlist.items.retain(|p| *p != w.path);
            }
            self.push_playlist();
        }
        for o in outputs.iter().filter(|o| o.wallpaper.as_ref() == Some(&w.path)) {
            if let Some(e) = &o.error {
                ui.add_space(6.0);
                ui.label(RichText::new(format!("{}: {e}", o.name)).color(pal().danger));
            }
        }
        if !w.manifest.properties.is_empty() {
            ui.add_space(14.0);
            ui.separator();
            ui.add_space(6.0);
            self.properties(ui, &w);
        }
    }

    fn properties(&mut self, ui: &mut egui::Ui, w: &Wallpaper) {
        let id = w.path.to_string_lossy().into_owned();
        let user: Props = self.cfg.props_for(&w.path);
        let values = w.effective_props(&user);
        let mut defs: Vec<_> = w.manifest.properties.iter().collect();
        defs.sort_by_key(|(_, d)| d.order);
        for (key, def) in defs {
            let label = def.label.as_deref().unwrap_or(key);
            let mut new = None;
            match (&def.kind, &values[key]) {
                (PropKind::Float { min, max, .. }, PropValue::Number(n)) => {
                    let mut n = *n;
                    ui.label(label);
                    ui.spacing_mut().slider_width = ui.available_width() - 64.0;
                    if ui.add(egui::Slider::new(&mut n, *min..=*max).max_decimals(2)).changed() {
                        new = Some(PropValue::Number(n));
                    }
                }
                (PropKind::Bool { .. }, PropValue::Bool(b)) => {
                    let mut b = *b;
                    if ui.checkbox(&mut b, label).changed() {
                        new = Some(PropValue::Bool(b));
                    }
                }
                (PropKind::Color { .. }, PropValue::Text(t)) => {
                    let mut c = parse_color(t).unwrap_or_default().map(|v| (v * 255.0).round() as u8);
                    ui.horizontal(|ui| {
                        if ui.color_edit_button_srgb(&mut c).changed() {
                            new = Some(PropValue::Text(format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])));
                        }
                        ui.label(label);
                    });
                }
                (PropKind::Choice { options, .. }, PropValue::Text(t)) => {
                    ui.label(label);
                    let current = options.iter().find(|o| o.value == *t).map_or(t.as_str(), |o| o.label.as_str());
                    egui::ComboBox::from_id_salt(key).selected_text(current).width(ui.available_width()).show_ui(ui, |ui| {
                        for o in options {
                            if ui.selectable_label(o.value == *t, &o.label).clicked() {
                                new = Some(PropValue::Text(o.value.clone()));
                            }
                        }
                    });
                }
                (PropKind::Text { .. }, PropValue::Text(t)) => {
                    let mut t = t.clone();
                    ui.label(label);
                    if ui.add(egui::TextEdit::singleline(&mut t).desired_width(f32::INFINITY)).changed() {
                        new = Some(PropValue::Text(t));
                    }
                }
                (PropKind::File { .. }, PropValue::Text(t)) => {
                    ui.label(label);
                    let name = Path::new(t).file_name().map_or("Original".into(), |n| n.to_string_lossy().into_owned());
                    ui.horizontal(|ui| {
                        if ui.button(tr!("Escolher…", "Choose…")).clicked() {
                            let d = rfd::FileDialog::new().add_filter(
                                tr!("Imagens e vídeos", "Images and videos"),
                                &["png", "jpg", "jpeg", "webp", "bmp", "gif", "mp4", "webm", "mkv", "mov"],
                            );
                            new = d.pick_file().map(|p| PropValue::Text(p.to_string_lossy().into_owned()));
                        }
                        ui.add(egui::Label::new(RichText::new(name).color(pal().muted)).truncate());
                    });
                }
                _ => {}
            }
            ui.add_space(6.0);
            if let Some(v) = new {
                self.cfg.properties.entry(id.clone()).or_default().insert(key.clone(), v.clone());
                self.worker.send(Request::Property { path: w.path.clone(), key: key.clone(), value: Some(v) });
            }
        }
        if ui.add_enabled(!user.is_empty(), egui::Button::new(tr!("Restaurar padrões", "Restore defaults"))).clicked() {
            self.cfg.properties.remove(&id);
            for key in user.into_keys().filter(|k| w.manifest.properties.contains_key(k)) {
                self.worker.send(Request::Property { path: w.path.clone(), key, value: None });
            }
        }
    }

    fn look(&mut self, ui: &mut egui::Ui) {
        let title = |ui: &mut egui::Ui, t: &str, hint: &str| {
            ui.label(RichText::new(t).size(16.0).strong());
            ui.label(RichText::new(hint).color(pal().muted));
            ui.add_space(8.0);
        };
        let before = self.cfg.settings.clone();
        let s = &mut self.cfg.settings;
        ui.set_max_width(600.0);
        theme::window(ui, tr!("Tema", "Theme"), 0, |ui| {
            title(ui, tr!("Tema da janela", "Window theme"), tr!("Muda na hora, sem afetar o papel de parede.", "Changes instantly, without affecting the wallpaper."));
            egui::Grid::new("temas").spacing(vec2(14.0, 14.0)).show(ui, |ui| {
                for (i, t) in theme::ALL.into_iter().enumerate() {
                    let c = theme::of(t);
                    if choice(ui, vec2(170.0, 132.0), pick(c.name), s.theme == t, |p, r| {
                        theme::sample(p, egui::Rect::from_min_size(r.min, vec2(r.width(), 100.0)), t);
                    })
                    .on_hover_text(pick(c.about))
                    .clicked()
                    {
                        s.theme = t;
                    }
                    if i % 3 == 2 {
                        ui.end_row();
                    }
                }
            });
        });
        ui.add_space(20.0);
        if self.icons.is_empty() {
            self.icons = icon::ALL
                .iter()
                .map(|(i, _)| {
                    let img = icon::draw(*i, 128).unwrap_or_default();
                    let img = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], &img);
                    ui.ctx().load_texture(format!("icone {i:?}"), img, egui::TextureOptions::LINEAR)
                })
                .collect();
        }
        theme::window(ui, tr!("Ícone", "Icon"), 1, |ui| {
            title(ui, tr!("Ícone do aplicativo", "App icon"), tr!("Aparece no menu de aplicativos e na barra de tarefas.", "Shown in the application menu and the taskbar."));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for ((i, name), t) in icon::ALL.into_iter().zip(&self.icons) {
                    if choice(ui, vec2(83.0, 100.0), pick(name), s.icon == i, |p, r| {
                        let at = egui::Rect::from_center_size(egui::pos2(r.center().x, r.top() + 38.0), vec2(56.0, 56.0));
                        p.image(t.id(), at, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                    })
                    .clicked()
                    {
                        s.icon = i;
                    }
                }
            });
        });
        if *s != before {
            self.push_settings();
        }
        ui.add_space(20.0);
    }

    /// Leva à janela o tema e o ícone escolhidos, também quando mudam por fora.
    fn dress(&mut self, ctx: &egui::Context) {
        let want = (self.cfg.settings.theme, self.cfg.settings.icon);
        if self.look.0 != want.0 {
            theme::apply(ctx, want.0);
        }
        if self.look.1 != want.1 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(std::sync::Arc::new(icon::window(want.1)))));
            if let Err(e) = icon::install(want.1) {
                self.error = Some(trf!("Não foi possível trocar o ícone: {e:#}", "Could not change the icon: {e:#}"));
            }
        }
        self.look = want;
    }

    fn settings(&mut self, ui: &mut egui::Ui) {
        ui.set_max_width(560.0);
        let before = self.cfg.settings.clone();
        let s = &mut self.cfg.settings;
        let section = |ui: &mut egui::Ui, t: &str| {
            ui.add_space(14.0);
            ui.label(RichText::new(t).size(16.0).strong());
            ui.add_space(4.0);
        };
        section(ui, tr!("Desempenho", "Performance"));
        ui.add(egui::Slider::new(&mut s.fps, 10..=240).text(tr!("Quadros por segundo das cenas", "Frames per second for scenes")))
            .on_hover_text(tr!("Quanto menor, menos GPU e CPU. Vídeos usam sempre a taxa do próprio arquivo.", "Lower values use less GPU and CPU. Videos always play at their own frame rate."));
        let mut pct = (s.render_scale * 100.0).round() as u32;
        if ui.add(egui::Slider::new(&mut pct, 25..=100).suffix("%").text(tr!("Resolução dos shaders", "Shader resolution"))).changed() {
            s.render_scale = pct as f32 / 100.0;
        }
        ui.horizontal(|ui| {
            ui.label(tr!("Suavização de bordas (MSAA)", "Anti-aliasing (MSAA)")).on_hover_text(tr!("Só é usada nas cenas que têm bordas inclinadas ou malhas animadas.", "Only used in scenes with slanted edges or animated meshes."));
            for (v, t) in [(0, tr!("Desligada", "Off")), (2, "x2"), (4, "x4"), (8, "x8")] {
                ui.selectable_value(&mut s.msaa, v, t);
            }
        });
        ui.checkbox(&mut s.pause_on_fullscreen, tr!("Pausar quando houver um aplicativo em tela cheia", "Pause while an app is fullscreen"));
        ui.checkbox(&mut s.pause_on_battery, tr!("Pausar quando estiver na bateria", "Pause while on battery"));

        section(ui, tr!("Imagem", "Image"));
        ui.horizontal(|ui| {
            ui.label(tr!("Encaixe de vídeos e imagens", "Video and image fit"));
            ui.selectable_value(&mut s.fit, Fit::Cover, tr!("Preencher", "Fill"));
            ui.selectable_value(&mut s.fit, Fit::Contain, tr!("Conter", "Fit"));
            ui.selectable_value(&mut s.fit, Fit::Stretch, tr!("Esticar", "Stretch"));
        });
        if self.status.as_ref().is_some_and(|s| s.backend == "X11") {
            let mut desktop = s.x11_mode == X11Mode::Desktop;
            let hint = tr!("Tente esta opção se o wallpaper não aparecer no seu ambiente X11", "Try this if the wallpaper does not show up on your X11 desktop");
            if ui.checkbox(&mut desktop, tr!("Janela gerenciada do tipo desktop", "Managed desktop-type window")).on_hover_text(hint).changed() {
                s.x11_mode = if desktop { X11Mode::Desktop } else { X11Mode::Override };
            }
        } else {
            // No KDE essa camada é obrigatória
            if !crate::desktop::in_kde() {
                let mut bottom = s.layer == Layer::Bottom;
                let hint = tr!("Tente esta opção se outro programa de wallpaper aparecer na frente", "Try this if another wallpaper program shows up in front");
                if ui.checkbox(&mut bottom, tr!("Desenhar uma camada acima do fundo", "Draw one layer above the background")).on_hover_text(hint).changed() {
                    s.layer = if bottom { Layer::Bottom } else { Layer::Background };
                }
            }
            #[cfg(unix)]
            ui.checkbox(&mut s.click_through, tr!("Deixar o mouse passar para a área de trabalho", "Let the mouse through to the desktop")).on_hover_text(
                tr!("Mantém os ícones e o botão direito da área de trabalho funcionando (KDE). Desligue para o wallpaper também reagir aos cliques; no KDE, isso esconde os ícones.", "Keeps the desktop icons and right-click working (KDE). Turn it off to let the wallpaper react to clicks too; on KDE, this hides the icons."),
            );
        }

        section(ui, tr!("Som", "Sound"));
        let mut on = !s.muted;
        if ui.checkbox(&mut on, tr!("Tocar o som dos vídeos", "Play sound from videos")).changed() {
            s.muted = !on;
        }
        ui.add_enabled(on, egui::Slider::new(&mut s.volume, 0..=100).suffix("%").text("Volume"));
        ui.checkbox(&mut s.audio_reactive, tr!("Reagir ao som do sistema (visualizadores)", "React to system sound (visualizers)"));

        section(ui, tr!("Bandeja", "Tray"));
        ui.checkbox(&mut s.tray, tr!("Mostrar o ícone na bandeja do sistema", "Show the system tray icon")).on_hover_text(tr!("Clique direito para trocar o papel de parede, pausar ou silenciar sem abrir esta janela.", "Right-click it to change the wallpaper, pause or mute without opening this window."));

        section(ui, tr!("Pastas da biblioteca", "Library folders"));
        ui.label(RichText::new(library::user_dir().display().to_string()).color(pal().muted));
        let mut remove = None;
        for (i, d) in s.library.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui.button(tr!("Remover", "Remove")).clicked() {
                    remove = Some(i);
                }
                ui.label(d.display().to_string());
            });
        }
        if let Some(i) = remove {
            s.library.remove(i);
        }
        if *s != before {
            if s.library != before.library {
                self.items = library::scan(&self.cfg);
            }
            self.push_settings();
        }

        section(ui, "Playlist");
        let before = self.cfg.playlist.clone();
        let p = &mut self.cfg.playlist;
        ui.checkbox(&mut p.enabled, tr!("Trocar de wallpaper automaticamente", "Change wallpaper automatically"));
        ui.add(egui::Slider::new(&mut p.interval_minutes, 1..=240).logarithmic(true).suffix(" min").text(tr!("Intervalo", "Interval")));
        ui.checkbox(&mut p.shuffle, tr!("Ordem aleatória", "Shuffle"));
        let n = p.items.len();
        ui.horizontal(|ui| {
            if ui.add_enabled(n > 0, egui::Button::new(tr!("Próximo agora", "Next now"))).clicked() {
                self.worker.send(Request::Next);
            }
            let text = match n {
                0 => tr!("Inclua wallpapers pela Biblioteca", "Add wallpapers from the Library").into(),
                1 => tr!("1 wallpaper na playlist", "1 wallpaper in the playlist").into(),
                n => trf!("{n} wallpapers na playlist", "{n} wallpapers in the playlist"),
            };
            ui.label(RichText::new(text).color(pal().muted));
        });
        if self.cfg.playlist != before {
            self.push_playlist();
        }

        section(ui, tr!("Idioma", "Language"));
        let before = self.cfg.settings.language;
        ui.horizontal(|ui| {
            let l = &mut self.cfg.settings.language;
            ui.selectable_value(l, Language::Auto, tr!("Do sistema", "System"));
            ui.selectable_value(l, Language::Pt, "Português");
            ui.selectable_value(l, Language::En, "English");
        });
        if self.cfg.settings.language != before {
            crate::lang::set(self.cfg.settings.language);
            self.items = library::scan(&self.cfg);
            self.push_settings();
        }

        section(ui, tr!("Inicialização", "Startup"));
        let mut auto = crate::autostart_enabled();
        if ui.checkbox(&mut auto, tr!("Iniciar com a sessão", "Start when I log in")).changed() {
            if let Err(e) = crate::set_autostart(auto) {
                self.error = Some(format!("{e:#}"));
            }
        }
        if ui.button(tr!("Encerrar o Vivaz", "Quit Vivaz")).on_hover_text(tr!("Para o papel de parede e fecha esta janela", "Stops the wallpaper and closes this window")).clicked() {
            let _ = crate::ipc::send(&Request::Quit);
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ui.button(tr!("Remover wallpaper", "Remove wallpaper")).clicked() {
            self.cfg.wallpaper = None;
            self.cfg.outputs.clear();
            self.cfg.playlist.enabled = false;
            self.worker.send(Request::Clear { output: None });
        }
        if let Some(s) = &self.status {
            section(ui, tr!("Estado", "Status"));
            ui.label(RichText::new(format!("{} · {}", s.backend, s.renderer)).color(pal().muted));
            for o in &s.outputs {
                let state = o.state();
                ui.label(RichText::new(format!("{} · {}x{} · {state}", o.name, o.width, o.height)).color(pal().muted));
            }
        }
        ui.add_space(20.0);
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if let Some(last) = &mut self.paced {
            std::thread::sleep(Duration::from_millis(7).saturating_sub(last.elapsed()));
            *last = Instant::now();
        }
        self.receive();
        self.dress(ctx);
        self.header(ctx);
        if self.tab == Tab::Library {
            egui::SidePanel::right("detalhes")
                .frame(Frame::new().fill(pal().panel).inner_margin(16))
                .resizable(false)
                .exact_width(290.0)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.details(ui));
                });
        }
        if self.tab == Tab::Editor {
            match self.editor.ui(ctx) {
                Some(Action::Apply(p)) => {
                    self.selected = Some(p.clone());
                    self.apply(p);
                }
                Some(Action::Saved(p)) => {
                    self.thumbs.forget(&p);
                    self.items = library::scan(&self.cfg);
                }
                None => {}
            }
            return;
        }
        egui::CentralPanel::default().frame(Frame::new().fill(pal().bg).inner_margin(16)).show(ctx, |ui| {
            theme::backdrop(ui.painter(), ui.max_rect().expand(16.0), pal(), 64.0);
            match self.tab {
                Tab::Library => self.library(ui),
                Tab::Look => {
                    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.look(ui));
                }
                _ => {
                    egui::ScrollArea::vertical()
                        .auto_shrink(false)
                        .show(ui, |ui| {
                            ui.set_max_width(600.0);
                            theme::window(ui, tr!("Ajustes", "Settings"), 1, |ui| self.settings(ui));
                        });
                }
            }
        });
        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

/// Opção com desenho e nome, para escolher uma entre várias.
fn choice(ui: &mut egui::Ui, size: egui::Vec2, name: &str, on: bool, draw: impl FnOnce(&egui::Painter, egui::Rect)) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, name));
    let (c, p) = (pal(), ui.painter());
    p.rect_filled(rect, c.corners(), if on { c.selected } else { c.button });
    draw(p, rect.shrink(4.0));
    let ink = if on { c.on_selected } else { c.text };
    p.text(egui::pos2(rect.center().x, rect.bottom() - 14.0), egui::Align2::CENTER_CENTER, name, FontId::proportional(13.5), ink);
    let line = if on || resp.hovered() || resp.has_focus() { Stroke::new(2.0_f32, c.accent) } else { c.outline() };
    p.rect_stroke(rect, c.corners(), line, StrokeKind::Inside);
    resp
}

/// Cria um atalho na pasta do usuário, sem copiar o arquivo.
fn add_file(file: &Path) -> Result<PathBuf> {
    let w = Wallpaper::load(file)?;
    let dir = library::user_dir();
    std::fs::create_dir_all(&dir)?;
    let link = dir.join(file.file_name().context(tr!("arquivo sem nome", "file has no name"))?);
    if !link.exists() {
        #[cfg(unix)]
        let r = std::os::unix::fs::symlink(&w.path, &link);
        // Atalhos no Windows exigem privilégio: tenta outro nome para o mesmo arquivo e, por fim, copia
        #[cfg(windows)]
        let r = std::fs::hard_link(&w.path, &link).or_else(|_| std::fs::copy(&w.path, &link).map(|_| ()));
        r.with_context(|| trf!("criando {}", "creating {}", link.display()))?;
    }
    Ok(w.path)
}
