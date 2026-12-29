//! Temas da janela: cores, contornos e sombras.

use crate::{config::Theme, lang::Pair};
use eframe::egui::{
    self, epaint::Shadow, pos2, vec2, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Frame, Margin,
    Painter, Rect, Stroke, StrokeKind,
};
use std::sync::{
    atomic::{AtomicU8, Ordering},
    Arc,
};

pub struct Palette {
    pub name: Pair,
    pub about: Pair,
    pub dark: bool,
    pub bg: Color32,
    pub panel: Color32,
    pub header: Color32,
    pub card: Color32,
    /// Fundo dos botões
    pub button: Color32,
    pub hover: Color32,
    /// Fundo dos campos de texto e trilhos
    pub input: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    /// Texto sobre `accent`
    pub on_accent: Color32,
    /// Item escolhido e o texto sobre ele
    pub selected: Color32,
    pub on_selected: Color32,
    pub danger: Color32,
    pub notice_bg: Color32,
    pub error_bg: Color32,
    /// Contorno de cartões, botões e painéis; espessura zero não desenha
    pub line: Color32,
    pub width: f32,
    pub radius: u8,
    /// Janelas de computador antigo: barra de título, sombra dura, quadriculado e letra de máquina
    pub retro: bool,
}

const fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const VIVAZ: Palette = Palette {
    name: ["Vivaz", "Vivaz"],
    about: ["O visual original, escuro com verde", "The original look, dark with green"],
    dark: true,
    bg: rgb(0x121419),
    panel: rgb(0x1a1d24),
    header: rgb(0x1a1d24),
    card: rgb(0x22262f),
    button: rgb(0x3c3c3c),
    hover: rgb(0x464646),
    input: rgb(0x22262f),
    text: rgb(0xe6e8ec),
    muted: rgb(0x9aa1af),
    accent: rgb(0x4fc3a1),
    on_accent: rgb(0x121419),
    selected: rgb(0x2b5e51),
    on_selected: rgb(0xe6e8ec),
    danger: rgb(0xf0837a),
    notice_bg: rgb(0x1c332c),
    error_bg: rgb(0x3a2022),
    line: Color32::TRANSPARENT,
    width: 0.0,
    radius: 8,
    retro: false,
};

const RETRO: Palette = Palette {
    name: ["Retrô", "Retro"],
    about: ["Janelas coloridas de computador antigo", "Colorful windows from old computers"],
    dark: false,
    bg: rgb(0x12a5aa),
    panel: rgb(0xe6d0ff),
    header: rgb(0xff4fdc),
    card: rgb(0xe6d0ff),
    button: rgb(0xf3e8ff),
    hover: rgb(0xffd27a),
    input: rgb(0xffffff),
    text: rgb(0x1a1022),
    muted: rgb(0x443058),
    accent: rgb(0x5b12d6),
    on_accent: rgb(0xffffff),
    selected: rgb(0xffa800),
    on_selected: rgb(0x1a1022),
    danger: rgb(0xa3002c),
    notice_bg: rgb(0xe6d0ff),
    error_bg: rgb(0xffd9d2),
    line: rgb(0x1a1022),
    width: 2.0,
    radius: 5,
    retro: true,
};

const GRAFITE: Palette = Palette {
    name: ["Grafite", "Graphite"],
    about: ["Cinza neutro com azul, discreto", "Neutral gray with blue, understated"],
    bg: rgb(0x1f1f21),
    panel: rgb(0x29292c),
    header: rgb(0x29292c),
    card: rgb(0x343437),
    button: rgb(0x46464a),
    hover: rgb(0x545459),
    input: rgb(0x39393d),
    text: rgb(0xf2f2f4),
    muted: rgb(0xa9a9b0),
    accent: rgb(0x6ba5ff),
    on_accent: rgb(0x0b1424),
    selected: rgb(0x2b5fb8),
    on_selected: rgb(0xffffff),
    line: rgb(0x47474c),
    width: 1.0,
    radius: 10,
    ..VIVAZ
};

const CLARO: Palette = Palette {
    name: ["Claro", "Light"],
    about: ["Fundo claro, para ambientes iluminados", "Light background, for bright rooms"],
    dark: false,
    bg: rgb(0xf1f3f7),
    panel: rgb(0xffffff),
    header: rgb(0xffffff),
    card: rgb(0xffffff),
    button: rgb(0xe4e8ef),
    hover: rgb(0xd5dbe6),
    input: rgb(0xe4e8ef),
    text: rgb(0x1b1f27),
    muted: rgb(0x5a6270),
    accent: rgb(0x0b7a5e),
    on_accent: rgb(0xffffff),
    selected: rgb(0xb9e6d8),
    on_selected: rgb(0x0a3a2d),
    danger: rgb(0xb3261e),
    notice_bg: rgb(0xd9f2e9),
    error_bg: rgb(0xfde3e0),
    line: rgb(0xd5dae3),
    width: 1.0,
    radius: 10,
    retro: false,
};

const NOITE: Palette = Palette {
    name: ["Meia-noite", "Midnight"],
    about: ["Azul profundo com lilás", "Deep blue with lilac"],
    bg: rgb(0x0d0b1e),
    panel: rgb(0x161231),
    header: rgb(0x1c1640),
    card: rgb(0x221c47),
    button: rgb(0x33296a),
    hover: rgb(0x42368a),
    input: rgb(0x241e4d),
    text: rgb(0xece9ff),
    muted: rgb(0xa59fd0),
    accent: rgb(0xb79cff),
    on_accent: rgb(0x120d26),
    selected: rgb(0x5a41b8),
    on_selected: rgb(0xffffff),
    notice_bg: rgb(0x231a52),
    line: rgb(0x382e6e),
    width: 1.0,
    radius: 12,
    ..VIVAZ
};

const NEON: Palette = Palette {
    name: ["Neon", "Neon"],
    about: ["Preto com ciano e rosa brilhantes", "Black with bright cyan and pink"],
    bg: rgb(0x05060a),
    panel: rgb(0x0a0d16),
    header: rgb(0x0a0d16),
    card: rgb(0x0f1421),
    button: rgb(0x131c2e),
    hover: rgb(0x1b2b45),
    input: rgb(0x131c2e),
    text: rgb(0xe8fbff),
    muted: rgb(0x8aa9ba),
    accent: rgb(0x00f0ff),
    on_accent: rgb(0x05060a),
    selected: rgb(0xa3127f),
    on_selected: rgb(0xffffff),
    danger: rgb(0xff6f91),
    notice_bg: rgb(0x07262b),
    error_bg: rgb(0x33101d),
    line: rgb(0x1d5a6b),
    width: 1.0,
    radius: 3,
    ..VIVAZ
};

pub const ALL: [Theme; 6] = [Theme::Vivaz, Theme::Retro, Theme::Grafite, Theme::Claro, Theme::Noite, Theme::Neon];

pub fn of(t: Theme) -> &'static Palette {
    match t {
        Theme::Vivaz => &VIVAZ,
        Theme::Retro => &RETRO,
        Theme::Grafite => &GRAFITE,
        Theme::Claro => &CLARO,
        Theme::Noite => &NOITE,
        Theme::Neon => &NEON,
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

/// Tema em uso na janela.
pub fn pal() -> &'static Palette {
    of(ALL[CURRENT.load(Ordering::Relaxed) as usize])
}

impl Palette {
    pub fn outline(&self) -> Stroke {
        Stroke::new(self.width, self.line)
    }
    pub fn corners(&self) -> CornerRadius {
        CornerRadius::same(self.radius)
    }
}

pub fn apply(ctx: &egui::Context, t: Theme) {
    CURRENT.store(ALL.iter().position(|a| *a == t).unwrap_or(0) as u8, Ordering::Relaxed);
    let c = pal();
    let mut fonts = FontDefinitions::default();
    if c.retro {
        // A letra de máquina vem primeiro; as demais seguem para os símbolos que ela não tem
        let list = fonts.families.entry(FontFamily::Proportional).or_default();
        list.insert(0, "Hack".into());
        debug_assert!(fonts.font_data.contains_key("Hack"));
        // Mais estreita, para os textos caberem onde a letra comum cabe
        if let Some(f) = fonts.font_data.get_mut("Hack") {
            let f: &mut FontData = Arc::make_mut(f);
            f.tweak.scale = 0.88;
        }
    }
    ctx.set_fonts(fonts);
    // O Vivaz decide as cores; o tema do sistema não interfere
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        let base = egui::Style::default();
        s.text_styles = base.text_styles;
        for f in s.text_styles.values_mut() {
            f.size = f.size.max(11.0) + 1.5;
        }
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.visuals = if c.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        let v = &mut s.visuals;
        v.panel_fill = c.bg;
        v.window_fill = c.panel;
        v.extreme_bg_color = c.input;
        v.faint_bg_color = c.card;
        v.hyperlink_color = c.accent;
        v.selection.bg_fill = c.selected;
        v.selection.stroke = Stroke::new(1.0_f32, c.on_selected);
        v.slider_trailing_fill = true;
        if c.width > 0.0 {
            v.window_stroke = c.outline();
            v.window_corner_radius = c.corners();
            v.menu_corner_radius = c.corners();
            v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, c.line);
        }
        if c.retro {
            v.window_shadow = hard_shadow(4);
            v.popup_shadow = hard_shadow(4);
        }
        v.widgets.noninteractive.fg_stroke.color = c.text;
        let small = CornerRadius::same(if c.width > 0.0 { c.radius.min(6) } else { 4 });
        for (w, fill) in [(&mut v.widgets.inactive, c.button), (&mut v.widgets.hovered, c.hover), (&mut v.widgets.active, c.hover), (&mut v.widgets.open, c.hover)] {
            w.corner_radius = small;
            w.fg_stroke.color = c.text;
            w.weak_bg_fill = fill;
            w.bg_fill = fill;
            if c.width > 0.0 {
                w.bg_stroke = Stroke::new(c.width.min(1.5), c.line);
            }
        }
        if c.width > 0.0 && !c.retro {
            v.widgets.hovered.bg_stroke.color = c.accent;
        }
    });
}

fn hard_shadow(d: i8) -> Shadow {
    Shadow { offset: [d, d], blur: 0, spread: 0, color: RETRO.line }
}

/// Fundo da área principal.
pub fn backdrop(p: &Painter, rect: Rect, c: &Palette, step: f32) {
    p.rect_filled(rect, 0.0, c.bg);
    if c.retro {
        let line = Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 110));
        let count = |len: f32| (len / step) as usize;
        for i in 0..=count(rect.width()) {
            p.vline(rect.left() + (i as f32 + 0.5) * step, rect.y_range(), line);
        }
        for i in 0..=count(rect.height()) {
            p.hline(rect.x_range(), rect.top() + (i as f32 + 0.5) * step, line);
        }
    }
}

pub const TITLE: f32 = 24.0;

/// Barra de título das janelas do tema retrô.
pub fn title_bar(p: &Painter, window: Rect, text: &str, index: usize) {
    let c = &RETRO;
    let bar = Rect::from_min_size(window.min, vec2(window.width(), TITLE));
    let (fill, ink) = [(rgb(0xff4fdc), c.line), (rgb(0x5b2ff5), Color32::WHITE), (rgb(0xffa800), c.line)][index % 3];
    p.rect_filled(bar, CornerRadius { nw: c.radius, ne: c.radius, sw: 0, se: 0 }, fill);
    p.hline(bar.x_range(), bar.bottom(), c.outline());
    let mut x = bar.right() - 8.0;
    // Pontos em vez dos botões de minimizar e fechar, que pareceriam funcionar
    for fill in [c.input, c.card, c.input] {
        p.circle(pos2(x - 5.0, bar.center().y), 4.5, fill, Stroke::new(1.5_f32, c.line));
        x -= 14.0;
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.into(), FontId::proportional(14.0), ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width((x - bar.left() - 14.0).max(10.0));
    let galley = p.layout_job(job);
    p.galley(pos2(bar.left() + 9.0, bar.center().y - galley.size().y / 2.0), galley, ink);
}

/// Sombra e fundo de um cartão.
pub fn card(p: &Painter, rect: Rect) {
    let c = pal();
    if c.retro {
        p.rect_filled(rect.translate(vec2(4.0, 4.0)), c.corners(), c.line);
    }
    p.rect_filled(rect, c.corners(), c.card);
}

/// No tema retrô, envolve o conteúdo numa janela; nos demais, só o desenha.
pub fn window<R>(ui: &mut egui::Ui, title: &str, index: usize, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let c = pal();
    if !c.retro {
        return add(ui);
    }
    let frame = Frame::new()
        .fill(c.card)
        .stroke(c.outline())
        .corner_radius(c.corners())
        .shadow(hard_shadow(5))
        .outer_margin(Margin { left: 0, right: 8, top: 0, bottom: 8 })
        .inner_margin(Margin { left: 16, right: 16, top: TITLE as i8 + 10, bottom: 12 });
    let r = frame.show(ui, add);
    let rect = r.response.rect;
    let rect = Rect::from_min_max(rect.min, rect.max - vec2(8.0, 8.0));
    title_bar(ui.painter(), rect, title, index);
    ui.painter().rect_stroke(rect, c.corners(), c.outline(), StrokeKind::Inside);
    r.inner
}

/// Miniatura de um tema, para escolher.
pub fn sample(p: &Painter, rect: Rect, t: Theme) {
    let c = of(t);
    let p = &p.with_clip_rect(rect.intersect(p.clip_rect()));
    backdrop(p, rect, c, 18.0);
    let head = Rect::from_min_size(rect.min, vec2(rect.width(), 18.0));
    p.rect_filled(head, 0.0, c.header);
    p.hline(head.x_range(), head.bottom(), c.outline());
    p.text(head.left_center() + vec2(7.0, 0.0), Align2::LEFT_CENTER, "Vivaz", FontId::proportional(10.0), if c.retro { c.text } else { c.accent });
    let side = Rect::from_min_max(pos2(rect.right() - 46.0, head.bottom() + 1.0), rect.max);
    p.rect_filled(side, 0.0, c.panel);
    p.vline(side.left(), side.y_range(), c.outline());
    p.rect(Rect::from_min_size(side.min + vec2(7.0, 8.0), vec2(32.0, 10.0)), 2.0, c.accent, c.outline(), StrokeKind::Inside);
    for (i, w) in [30.0, 24.0, 28.0].into_iter().enumerate() {
        p.rect_filled(Rect::from_min_size(side.min + vec2(7.0, 26.0 + i as f32 * 8.0), vec2(w, 3.0)), 1.0, c.muted);
    }
    let round = CornerRadius::same(c.radius.min(5));
    for i in 0..4 {
        let at = head.left_bottom() + vec2(8.0 + (i % 2) as f32 * 52.0, 9.0 + (i / 2) as f32 * 38.0);
        let r = Rect::from_min_size(at, vec2(44.0, 30.0));
        if c.retro {
            p.rect_filled(r.translate(vec2(2.0, 2.0)), round, c.line);
        }
        p.rect_filled(r, round, c.card);
        if c.retro {
            let top = CornerRadius { sw: 0, se: 0, ..round };
            p.rect_filled(Rect::from_min_size(r.min, vec2(44.0, 8.0)), top, [c.header, c.selected, c.accent, c.header][i]);
        } else {
            p.rect_filled(Rect::from_min_size(r.min + vec2(6.0, 21.0), vec2(24.0, 3.0)), 1.0, if i == 0 { c.accent } else { c.muted });
        }
        p.rect_stroke(r, round, if i == 0 && !c.retro { Stroke::new(1.5_f32, c.accent) } else { c.outline() }, StrokeKind::Inside);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let f = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        };
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_is_readable_in_every_theme() {
        for t in ALL {
            let c = of(t);
            let mut pairs = vec![("aviso", c.accent, c.notice_bg), ("erro", c.danger, c.error_bg)];
            pairs.extend([("acento", c.on_accent, c.accent), ("escolhido", c.on_selected, c.selected)]);
            pairs.extend([c.bg, c.panel, c.header, c.card, c.button, c.hover, c.input].map(|b| ("texto", c.text, b)));
            pairs.extend([c.bg, c.panel, c.card].map(|b| ("apagado", c.muted, b)));
            pairs.extend([c.panel, c.card].map(|b| ("destaque", c.accent, b)));
            pairs.extend([c.panel, c.card].map(|b| ("perigo", c.danger, b)));
            for (what, a, b) in pairs {
                // 4,5 é o mínimo recomendado para textos; 3,5 basta nos secundários sobre fundos coloridos
                let min = if what == "apagado" { 3.5 } else { 4.5 };
                assert!(contrast(a, b) >= min, "{}: {what} {a:?} em {b:?}: {:.2}", c.name[0], contrast(a, b));
            }
        }
    }
}
