//! Decodificador do formato `.tex`.

use crate::lang::{tr, trf};
use crate::gfx::PixelFormat;
use anyhow::{bail, Context, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Rgba,
    /// Dois canais: luminância e alfa
    Rg,
    /// Um canal: usado como alfa em sprites e como máscara em efeitos
    R,
}

#[derive(Clone, Debug)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    /// Pixels no formato acima
    pub data: Vec<u8>,
    /// Níveis menores, só nos formatos compactados
    pub mips: Vec<(u32, u32, Vec<u8>)>,
}

impl Image {
    pub fn rgba(width: u32, height: u32, data: Vec<u8>) -> Self {
        Self { width, height, format: PixelFormat::Rgba, data, mips: vec![] }
    }
}

/// Quadro de animação, em pixels da imagem `image`.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub image: usize,
    pub time: f32,
    pub rect: [f32; 4],
}

#[derive(Debug)]
pub struct Tex {
    pub format: Format,
    pub nearest: bool,
    pub clamp: bool,
    /// Parte útil; o resto é preenchimento até potência de dois
    pub content: [u32; 2],
    pub images: Vec<Image>,
    pub frames: Vec<Frame>,
    /// Propriedade e valor que escolhem cada imagem, se houver mais de uma versão
    pub variants: Vec<(String, String)>,
    /// Texturas de vídeo trazem um MP4 inteiro
    pub video: Option<Vec<u8>>,
}

impl Tex {
    /// Memória ocupada pelos pixels e pelo vídeo.
    pub fn bytes(&self) -> usize {
        let images = self.images.iter().map(|i| i.data.len() + i.mips.iter().map(|m| m.2.len()).sum::<usize>());
        images.sum::<usize>() + self.video.as_ref().map_or(0, Vec::len)
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if n > self.0.len() {
            bail!(tr!("textura truncada", "truncated texture"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.i32()? as u32))
    }
    fn cstr(&mut self) -> Result<String> {
        let n = self.0.iter().position(|b| *b == 0).context(tr!("textura truncada", "truncated texture"))?;
        let s = String::from_utf8_lossy(self.take(n)?).into_owned();
        self.take(1)?;
        Ok(s)
    }
}

/// Recorte que uma variante aplica sobre a imagem padrão.
struct Patch<'a> {
    rect: [usize; 4],
    data: &'a [u8],
}

fn patches<'a>(r: &mut Reader<'a>) -> Result<Vec<Patch<'a>>> {
    r.i32()?;
    let n = r.i32()?;
    (0..n.clamp(0, 4096))
        .map(|_| {
            r.take(8)?;
            let mut rect = [0usize; 4];
            for v in &mut rect {
                *v = usize::try_from(r.i32()?)?;
            }
            r.i32()?;
            let len = usize::try_from(r.i32()?)?;
            Ok(Patch { rect, data: r.take(len)? })
        })
        .collect()
}

impl Patch<'_> {
    fn apply(&self, img: &mut Image, format: i32) -> Result<()> {
        let [x, y, w, h] = self.rect;
        let (iw, ih) = (img.width as usize, img.height as usize);
        if w == 0 || h == 0 || x.saturating_add(w) > iw || y.saturating_add(h) > ih {
            bail!(tr!("recorte fora da imagem", "crop outside the image"));
        }
        let blocks = w.div_ceil(4) * h.div_ceil(4);
        let plain = match format {
            7 => blocks * 8,
            4 | 6 => blocks * 16,
            8 => w * h * 2,
            9 => w * h,
            _ => w * h * 4,
        };
        let px = if self.data.len() == plain {
            unpack(format, self.data, w, h)?
        } else {
            let raw = lz4_flex::block::decompress(self.data, plain).context(tr!("recorte inválido", "invalid crop"))?;
            unpack(format, &raw, w, h)?
        };
        for row in 0..h {
            let to = ((y + row) * iw + x) * 4;
            img.data[to..to + w * 4].copy_from_slice(&px[row * w * 4..(row + 1) * w * 4]);
        }
        Ok(())
    }
}

fn blocks(w: i32, h: i32) -> usize {
    (w as usize).div_ceil(4) * (h as usize).div_ceil(4)
}

const MAX_SIDE: i32 = 16384;

/// `native` indica que a GPU lê DXT; senão, descompacta aqui.
pub fn decode(data: &[u8], native: bool) -> Result<Tex> {
    let mut r = Reader(data);
    if !r.cstr()?.starts_with("TEXV") || !r.cstr()?.starts_with("TEXI") {
        bail!(tr!("não é uma textura do Wallpaper Engine", "not a Wallpaper Engine texture"));
    }
    let (format, flags) = (r.i32()?, r.i32()?);
    let dims = [r.i32()?, r.i32()?, r.i32()?, r.i32()?];
    if dims.iter().any(|d| !(1..=MAX_SIDE).contains(d)) {
        bail!(trf!("dimensões inválidas: {dims:?}", "invalid dimensions: {dims:?}"));
    }
    r.i32()?;
    let container = r.cstr()?;
    let version: u32 = container.trim_start_matches("TEXB").parse().context(tr!("contêiner desconhecido", "unknown container"))?;
    let count = r.i32()?;
    let encoded = version >= 3 && r.i32()? != -1;
    let versions = if version >= 4 { r.i32()?.clamp(0, 4096) } else { 0 };
    let mut variants = vec![];
    for _ in 0..versions {
        r.take(12)?;
        let v: serde_json::Value = serde_json::from_str(&r.cstr()?).unwrap_or_default();
        let c = &v["condition"];
        let text = |v: &serde_json::Value| v.as_str().map_or_else(|| v.to_string(), String::from);
        variants.push((text(&c["name"]), text(&c["condition"])));
    }
    let mut t = Tex {
        format: match format {
            8 => Format::Rg,
            9 => Format::R,
            _ => Format::Rgba,
        },
        nearest: flags & 1 != 0,
        clamp: flags & 2 != 0,
        content: [dims[2] as u32, dims[3] as u32],
        images: vec![],
        frames: vec![],
        variants,
        video: None,
    };
    for _ in 0..count.clamp(0, 4096) {
        let mips = r.i32()?;
        for m in 0..mips {
            let (w, h) = (r.i32()?, r.i32()?);
            let (lz4, plain) = if version >= 2 { (r.i32()? == 1, r.i32()?) } else { (false, 0) };
            let len = r.i32()?;
            let raw = r.take(usize::try_from(len)?)?;
            let patches = if versions > 0 { patches(&mut r)? } else { vec![] };
            let direct = !encoded && versions == 0 && (native || matches!(format, 0 | 8 | 9));
            let block = matches!(format, 4 | 6 | 7);
            if m > 0 && !(direct && block && t.video.is_none()) {
                continue; // os níveis menores são refeitos na GPU
            }
            if !(1..=MAX_SIDE).contains(&w) || !(1..=MAX_SIDE).contains(&h) {
                bail!(tr!("dimensões inválidas", "invalid dimensions"));
            }
            let unpacked;
            let raw = if lz4 {
                if !(0..=1 << 30).contains(&plain) {
                    bail!(tr!("tamanho inválido", "invalid size"));
                }
                unpacked = lz4_flex::block::decompress(raw, plain as usize).context(tr!("LZ4 inválido", "invalid LZ4"))?;
                &unpacked[..]
            } else {
                raw
            };
            if raw.get(4..8) == Some(b"ftyp") {
                t.video = Some(raw.to_vec());
                continue;
            }
            if m > 0 {
                let need = blocks(w, h) * if format == 7 { 8 } else { 16 };
                // Um nível incompleto encerra a sequência
                match t.images.last_mut() {
                    Some(i) if raw.len() >= need && i.mips.len() + 1 == m as usize => {
                        i.mips.push((w as u32, h as u32, raw[..need].to_vec()))
                    }
                    _ => {}
                }
                continue;
            }
            t.images.push(if encoded {
                let img = image::load_from_memory(raw)?.into_rgba8();
                Image::rgba(img.width(), img.height(), img.into_raw())
            } else if direct {
                let (pixel, need) = match format {
                    0 => (PixelFormat::Rgba, w as usize * h as usize * 4),
                    8 => (PixelFormat::Rg, w as usize * h as usize * 2),
                    9 => (PixelFormat::R, w as usize * h as usize),
                    7 => (PixelFormat::Bc1, blocks(w, h) * 8),
                    6 => (PixelFormat::Bc2, blocks(w, h) * 16),
                    4 => (PixelFormat::Bc3, blocks(w, h) * 16),
                    f => bail!(trf!("formato de textura {f} não suportado", "texture format {f} not supported")),
                };
                if raw.len() < need {
                    bail!(tr!("dados insuficientes", "not enough data"));
                }
                Image { width: w as u32, height: h as u32, format: pixel, data: raw[..need].to_vec(), mips: vec![] }
            } else {
                Image::rgba(w as u32, h as u32, unpack(format, raw, w as usize, h as usize)?)
            });
            for p in patches {
                let mut img = t.images[0].clone();
                p.apply(&mut img, format)?;
                t.images.push(img);
            }
        }
    }
    if flags & 4 != 0 {
        frames(&mut r, &mut t)?;
    }
    if t.images.is_empty() && t.video.is_none() {
        bail!(tr!("textura sem imagens", "texture has no images"));
    }
    Ok(t)
}

fn frames(r: &mut Reader, t: &mut Tex) -> Result<()> {
    let magic = r.cstr()?;
    let count = r.i32()?;
    if magic.as_str() >= "TEXS0003" {
        t.content = [r.i32()?.max(1) as u32, r.i32()?.max(1) as u32];
    }
    for _ in 0..count.clamp(0, 65536) {
        let image = r.i32()?.max(0) as usize;
        let time = r.f32()?;
        let mut v = [0f32; 6];
        for x in &mut v {
            *x = if magic == "TEXS0001" { r.i32()? as f32 } else { r.f32()? };
        }
        let [x, y, wx, wy, hx, hy] = v;
        // Quadros girados no atlas guardam a largura no outro eixo
        let (w, h) = (if wx != 0.0 { wx } else { hx }, if hy != 0.0 { hy } else { wy });
        if image < t.images.len() {
            t.frames.push(Frame { image, time: time.max(0.001), rect: [x, y, w, h] });
        }
    }
    if magic.as_str() < "TEXS0003" {
        if let Some(f) = t.frames.first() {
            t.content = [f.rect[2].abs().max(1.0) as u32, f.rect[3].abs().max(1.0) as u32];
        }
    }
    Ok(())
}

fn unpack(format: i32, raw: &[u8], w: usize, h: usize) -> Result<Vec<u8>> {
    let need = |n: usize| if raw.len() < n { bail!(tr!("dados insuficientes", "not enough data")) } else { Ok(&raw[..n]) };
    let blocks = w.div_ceil(4) * h.div_ceil(4);
    Ok(match format {
        0 => need(w * h * 4)?.to_vec(),
        8 => need(w * h * 2)?.chunks(2).flat_map(|p| [p[0], p[1], 0, 255]).collect(),
        9 => need(w * h)?.iter().flat_map(|p| [*p, 0, 0, 255]).collect(),
        7 => dxt(need(blocks * 8)?, w, h, 1),
        6 => dxt(need(blocks * 16)?, w, h, 3),
        4 => dxt(need(blocks * 16)?, w, h, 5),
        f => bail!(trf!("formato de textura {f} não suportado", "texture format {f} not supported")),
    })
}

/// DXT1, DXT3 e DXT5 em software, para não depender de extensões da GPU.
fn dxt(raw: &[u8], w: usize, h: usize, kind: u8) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 4];
    let step = if kind == 1 { 8 } else { 16 };
    for (i, b) in raw.chunks_exact(step).enumerate() {
        let (bx, by) = (i % w.div_ceil(4) * 4, i / w.div_ceil(4) * 4);
        let c = &b[step - 8..];
        let (c0, c1) = (u16::from_le_bytes([c[0], c[1]]), u16::from_le_bytes([c[2], c[3]]));
        let rgb = |c: u16| {
            let (r, g, b) = ((c >> 11) as u32, (c >> 5 & 63) as u32, (c & 31) as u32);
            [(r * 527 + 23) >> 6, (g * 259 + 33) >> 6, (b * 527 + 23) >> 6]
        };
        let (p0, p1) = (rgb(c0), rgb(c1));
        let mix = |a: u32, b: u32, d: u32| -> [u32; 3] { std::array::from_fn(|k| (p0[k] * a + p1[k] * b) / d) };
        let three = kind == 1 && c0 <= c1;
        let pal = if three { [p0, p1, mix(1, 1, 2), [0; 3]] } else { [p0, p1, mix(2, 1, 3), mix(1, 2, 3)] };
        let bits = u32::from_le_bytes(c[4..8].try_into().unwrap());
        let alpha = u64::from_le_bytes(b[..8].try_into().unwrap());
        let (a0, a1) = (b[0] as u32, b[1] as u32);
        for k in 0..16 {
            let (x, y) = (bx + k % 4, by + k / 4);
            if x >= w || y >= h {
                continue;
            }
            let idx = (bits >> (2 * k) & 3) as usize;
            let a = match kind {
                1 if three && idx == 3 => 0,
                1 => 255,
                3 => (alpha >> (4 * k) & 15) as u32 * 17,
                _ => match (alpha >> (16 + 3 * k) & 7) as u32 {
                    0 => a0,
                    1 => a1,
                    n if a0 > a1 => ((8 - n) * a0 + (n - 1) * a1) / 7,
                    6 => 0,
                    7 => 255,
                    n => ((6 - n) * a0 + (n - 1) * a1) / 5,
                },
            };
            let o = (y * w + x) * 4;
            let p = pal[idx];
            out[o..o + 4].copy_from_slice(&[p[0] as u8, p[1] as u8, p[2] as u8, a as u8]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dxt1_solid_block() {
        // c0 = vermelho puro, índices zero
        let b = [0x00, 0xf8, 0, 0, 0, 0, 0, 0];
        let o = dxt(&b, 4, 4, 1);
        assert_eq!(&o[..4], &[255, 0, 0, 255]);
        assert_eq!(o.len(), 64);
    }

    #[test]
    fn patch_replaces_only_its_rectangle() {
        let mut img = Image::rgba(4, 2, vec![0; 32]);
        Patch { rect: [2, 1, 2, 1], data: &[9; 8] }.apply(&mut img, 0).unwrap();
        assert_eq!(img.data.iter().filter(|b| **b == 9).count(), 8);
        assert_eq!(img.data[24], 9);
        assert!(Patch { rect: [3, 0, 2, 1], data: &[9; 8] }.apply(&mut img, 0).is_err());
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(decode(b"", true).is_err());
        assert!(decode(b"TEXV0005\0TEXI0001\0\0\0", true).is_err());
    }
}
