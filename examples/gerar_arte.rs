//! Gera as imagens do wallpaper "Vagalumes".
//! Uso: cargo run --release --example gerar_arte

use image::{Rgba, RgbaImage};

const W: u32 = 2560;
const H: u32 = 1440;

fn hash(n: i64, seed: i64) -> f32 {
    let mut x = (n.wrapping_mul(374_761_393) ^ seed.wrapping_mul(668_265_263)) as u64;
    x = (x ^ (x >> 13)).wrapping_mul(1_274_126_177);
    ((x ^ (x >> 16)) & 0xffff) as f32 / 65535.0
}

fn noise(x: f32, seed: i64) -> f32 {
    let i = x.floor();
    let f = x - i;
    let f = f * f * (3.0 - 2.0 * f);
    hash(i as i64, seed) * (1.0 - f) + hash(i as i64 + 1, seed) * f
}

fn fbm(x: f32, seed: i64, octaves: i32) -> f32 {
    (0..octaves).map(|o| noise(x * 2f32.powi(o), seed + o as i64) * 0.5f32.powi(o + 1)).sum()
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0))
}

fn px(c: [f32; 3], a: f32) -> Rgba<u8> {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgba([b(c[0]), b(c[1]), b(c[2]), b(a)])
}

fn sky() -> RgbaImage {
    let stops = [
        (0.0, [0.055, 0.07, 0.17]),
        (0.35, [0.17, 0.15, 0.31]),
        (0.55, [0.47, 0.27, 0.40]),
        (0.70, [0.86, 0.47, 0.38]),
        (0.80, [0.97, 0.70, 0.47]),
        (1.0, [0.97, 0.78, 0.55]),
    ];
    let mut img = RgbaImage::from_fn(W, H, |x, y| {
        let v = y as f32 / H as f32;
        let i = stops.iter().rposition(|s| s.0 <= v).unwrap().min(stops.len() - 2);
        let t = (v - stops[i].0) / (stops[i + 1].0 - stops[i].0);
        let c = mix(stops[i].1, stops[i + 1].1, t);
        // Ruído de menos de um nível, contra faixas no degradê
        let d = (hash((y * W + x) as i64, 7) - 0.5) / 200.0;
        px(c.map(|v| v + d), 1.0)
    });
    for i in 0..420 {
        let (x, y) = (hash(i, 1) * W as f32, hash(i, 2).powf(1.4) * H as f32 * 0.5);
        let b = hash(i, 3).powi(3) * 0.8 + 0.15;
        let r = 0.8 + hash(i, 4) * 1.1;
        dot(&mut img, x, y, r, b * (1.0 - y / (H as f32 * 0.55)));
    }
    img
}

fn dot(img: &mut RgbaImage, cx: f32, cy: f32, r: f32, a: f32) {
    for y in (cy - r - 1.0).max(0.0) as u32..=((cy + r + 1.0) as u32).min(H - 1) {
        for x in (cx - r - 1.0).max(0.0) as u32..=((cx + r + 1.0) as u32).min(W - 1) {
            let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
            let k = (r + 0.5 - d).clamp(0.0, 1.0) * a;
            for c in &mut img.get_pixel_mut(x, y).0[..3] {
                *c = (*c as f32 + (255.0 - *c as f32) * k) as u8;
            }
        }
    }
}

fn mountains() -> RgbaImage {
    let ridge = |x: f32, k: usize| {
        let (base, amp, freq, seed) = [(0.60, 0.26, 2.2, 11), (0.69, 0.20, 3.1, 31), (0.76, 0.14, 4.3, 53)][k];
        (base - amp * (fbm(x * freq + 1.3, seed, 6) - 0.35)) * H as f32
    };
    let cols = [[0.46, 0.31, 0.43], [0.31, 0.24, 0.38], [0.19, 0.18, 0.31]];
    RgbaImage::from_fn(W, H, |x, y| {
        let u = x as f32 / W as f32;
        let (mut c, mut a) = ([0.0; 3], 0.0f32);
        for (k, col) in cols.iter().enumerate() {
            let d = y as f32 - ridge(u, k);
            let cover = (d + 0.5).clamp(0.0, 1.0);
            if cover > 0.0 {
                // Clareia perto da base, como neblina entre os planos
                let layer = mix(*col, [0.70, 0.46, 0.46], d / (H as f32 * 0.55));
                c = if a == 0.0 { layer } else { mix(c, layer, cover) };
                a = a.max(cover);
            }
        }
        px(c, a)
    })
}

/// Linha de pinheiros. Cada árvore são galhos triangulares com borda irregular.
fn forest(seed: i64, ground: f32, height: f32, count: i64, color: [f32; 3], clearing: f32) -> RgbaImage {
    let (w, h) = (W as f32, H as f32);
    let top = |x: f32| (ground + 0.05 * (fbm(x * 5.0, seed, 4) - 0.5)) * h;
    let mut cover = vec![0f32; (W * H) as usize];
    for i in 0..count {
        let u = (i as f32 + hash(i, seed)) / count as f32 * 1.04 - 0.02;
        // Árvores menores no centro abrem a vista
        let open = 1.0 - clearing * (1.0 - ((u - 0.5).abs() * 2.0)).clamp(0.0, 1.0).powf(0.7);
        let th = height * h * (0.55 + 0.6 * hash(i, seed + 1)) * open;
        let tw = th * (0.17 + 0.05 * hash(i, seed + 2));
        let (cx, foot) = (u * w, top(u) + 14.0);
        let tiers = 9.0 + (hash(i, seed + 3) * 4.0).floor();
        for y in ((foot - th).max(0.0) as u32)..(foot.min(h) as u32) {
            let v = (y as f32 - (foot - th)) / th;
            let tier = v * tiers;
            let row = tier.floor();
            for x in ((cx - tw * 1.2).max(0.0) as u32)..((cx + tw * 1.2).clamp(0.0, w) as u32) {
                let dx = x as f32 - cx;
                let side = if dx < 0.0 { 1 } else { 2 };
                let jag = 0.75 + 0.45 * hash(row as i64 * 7 + side + i * 101, seed + 5);
                let needles = 0.84 + 0.16 * noise(dx.abs() * 0.25 + y as f32 * 0.12, seed + i);
                let half = tw * v.powf(0.85) * (0.42 + 0.58 * (tier - row).powf(0.8)) * jag * needles;
                let trunk = tw * 0.045 * (0.3 + v);
                let k = (half.max(trunk) - dx.abs() + 0.5).clamp(0.0, 1.0);
                let c = &mut cover[(y * W + x) as usize];
                *c = c.max(k);
            }
        }
    }
    RgbaImage::from_fn(W, H, |x, y| {
        let g = (y as f32 - top(x as f32 / w)).clamp(0.0, 1.0);
        let a = cover[(y * W + x) as usize].max(g);
        let depth = (y as f32 / h - ground + height) / (1.0 - ground + height);
        px(mix(color, color.map(|c| c * 0.45), depth), a)
    })
}

fn main() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("wallpapers/vagalumes");
    let save = |img: RgbaImage, name: &str| {
        img.save(dir.join(name)).unwrap();
        println!("{name}");
    };
    save(sky(), "ceu.png");
    save(mountains(), "montanhas.png");
    save(forest(100, 0.84, 0.20, 90, [0.13, 0.15, 0.25], 0.25), "floresta-longe.png");
    save(forest(200, 0.95, 0.62, 34, [0.045, 0.06, 0.10], 0.72), "floresta-perto.png");
}
