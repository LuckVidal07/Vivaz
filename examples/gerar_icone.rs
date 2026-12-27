//! Desenha o ícone do Vivaz: um quadro com paisagem e uma engrenagem na frente.
//! Uso: cargo run --release --example gerar_icone   (grava em `icones/`)

use image::{ImageFormat, Rgba, RgbaImage};
use std::{f32::consts::TAU, fs, io::Cursor};

type Color = [f32; 3];

fn hex(v: u32) -> Color {
    [16, 8, 0].map(|s| ((v >> s) & 0xff) as f32 / 255.0)
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0))
}

/// Distância até um retângulo arredondado; negativa por dentro.
fn rounded(x: f32, y: f32, [x0, y0, x1, y1]: [f32; 4], r: f32) -> f32 {
    let (dx, dy) = ((x - (x0 + x1) / 2.0).abs() - (x1 - x0) / 2.0 + r, (y - (y0 + y1) / 2.0).abs() - (y1 - y0) / 2.0 + r);
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - r
}

const TEETH: f32 = 8.0;

/// Raio externo da engrenagem num ângulo: dentes de lados inclinados.
fn gear(angle: f32, body: f32, tip: f32) -> f32 {
    let t = (angle / TAU * TEETH).rem_euclid(1.0);
    let k = ((0.31 - (t - 0.5).abs()) / 0.09).clamp(0.0, 1.0);
    body + (tip - body) * k
}

/// Altura das montanhas em cada ponto: triângulos simples.
fn ridge(x: f32, peaks: &[(f32, f32, f32)]) -> f32 {
    peaks.iter().map(|(px, py, slope)| py + (x - px).abs() * slope).fold(f32::MAX, f32::min)
}

fn scene(x: f32, y: f32) -> Color {
    let sky = if y < 0.42 { mix(hex(0x2b3a7a), hex(0xc7598b), (y - 0.1) / 0.32) } else { mix(hex(0xc7598b), hex(0xffb36b), (y - 0.42) / 0.2) };
    let sun = (x - 0.33).hypot(y - 0.36);
    let mut c = mix(sky, hex(0xffe9b0), ((0.17 - sun) / 0.1).clamp(0.0, 0.45));
    if sun < 0.085 {
        c = hex(0xfff0c4);
    }
    if y > ridge(x, &[(0.62, 0.3, 0.95), (0.18, 0.5, 0.75)]) {
        c = mix(hex(0x5a4b9a), hex(0x3f3b7d), (y - 0.3) / 0.4);
        // Neve no pico
        if y < 0.375 && (x - 0.62).abs() < 0.09 {
            c = hex(0xf1ecff);
        }
    }
    if y > ridge(x, &[(0.36, 0.52, 0.55), (0.86, 0.54, 0.6), (0.05, 0.6, 0.5)]) {
        c = mix(hex(0x1f7f78), hex(0x135a5e), (y - 0.5) / 0.25);
    }
    c
}

fn sample(x: f32, y: f32, small: bool) -> Option<Color> {
    // Engrenagem, maior nos tamanhos pequenos para continuar legível
    let (cx, cy, tip) = if small { (0.655, 0.655, 0.335) } else { (0.67, 0.67, 0.3) };
    let (dx, dy) = (x - cx, y - cy);
    let (d, a) = (dx.hypot(dy), dy.atan2(dx) + TAU / 32.0);
    let edge = gear(a, tip * 0.77, tip);
    let hole = tip * if small { 0.36 } else { 0.38 };
    let line = if small { 0.05 } else { 0.026 };
    let dark = hex(0x161a22);
    let inside = |x: f32, y: f32| x.hypot(y) < gear(y.atan2(x) + TAU / 32.0, tip * 0.77, tip);
    // Contorno: perto da engrenagem em qualquer direção
    let near = (0..16).map(|i| i as f32 * TAU / 16.0).any(|t| inside(dx + t.cos() * line, dy + t.sin() * line));
    if near {
        if d > edge || (d < hole && d > hole - line) {
            return Some(dark);
        }
        if d >= hole {
            let light = mix(hex(0x8ff0d0), hex(0x2fa587), (dy + dx * 0.4 + tip) / (tip * 2.2));
            // Anel rebaixado em volta do furo
            let ring = !small && (tip * 0.56..tip * 0.62).contains(&d);
            return Some(if ring { mix(light, dark, 0.35) } else { light });
        }
        return Some(hex(0x222834));
    }
    let area = if small { [0.02, 0.06, 0.9, 0.8] } else { [0.05, 0.08, 0.88, 0.78] };
    let out = rounded(x, y, area, 0.1);
    let frame = if small { 0.06 } else { 0.045 };
    if out > 0.0 {
        return None;
    }
    if out > -frame {
        return Some(mix(hex(0xffffff), hex(0xcfd6e2), (y - 0.1) / 0.7));
    }
    Some(scene(x, y))
}

fn draw(size: u32) -> RgbaImage {
    const N: u32 = 8;
    let small = size <= 32;
    RgbaImage::from_fn(size, size, |px, py| {
        let (mut sum, mut hits) = ([0.0; 3], 0.0);
        for i in 0..N * N {
            let at = |p: u32, s: u32| (p as f32 + (s as f32 + 0.5) / N as f32) / size as f32;
            if let Some(c) = sample(at(px, i % N), at(py, i / N), small) {
                (0..3).for_each(|k| sum[k] += c[k]);
                hits += 1.0;
            }
        }
        let c = sum.map(|v| (v / f32::max(hits, 1.0) * 255.0).round() as u8);
        Rgba([c[0], c[1], c[2], (hits / (N * N) as f32 * 255.0f32).round() as u8])
    })
}

fn main() {
    fs::create_dir_all("icones").unwrap();
    let mut pngs = vec![];
    for size in [16, 24, 32, 48, 64, 128, 256] {
        let mut png = Cursor::new(vec![]);
        draw(size).write_to(&mut png, ImageFormat::Png).unwrap();
        fs::write(format!("icones/vivaz-{size}.png"), png.get_ref()).unwrap();
        pngs.push((size, png.into_inner()));
    }
    // ICO: cabeçalho, uma entrada por tamanho e os PNGs em seguida
    let mut ico = vec![0, 0, 1, 0, pngs.len() as u8, 0];
    let mut at = 6 + 16 * pngs.len() as u32;
    for (size, png) in &pngs {
        let side = if *size == 256 { 0 } else { *size as u8 };
        ico.extend([side, side, 0, 0, 1, 0, 32, 0]);
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend(at.to_le_bytes());
        at += png.len() as u32;
    }
    pngs.iter().for_each(|(_, p)| ico.extend(p));
    fs::write("icones/vivaz.ico", ico).unwrap();
}
