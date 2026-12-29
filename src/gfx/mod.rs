//! Camada fina sobre OpenGL ES: texturas, alvos de renderização e desenho de quads.

#[cfg(windows)]
pub mod dx;
#[cfg(unix)]
pub mod egl;
#[cfg(windows)]
#[path = "wgl.rs"]
pub mod egl;

use crate::lang::{tr, trf};
use anyhow::{bail, Context, Result};
use glow::HasContext;
use std::{cell::RefCell, collections::HashMap, path::Path, rc::Rc};

pub type Gl = Rc<glow::Context>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Rgba,
    Rg,
    R,
    Bc1,
    Bc2,
    Bc3,
}

pub struct Texture {
    gl: Gl,
    pub id: glow::Texture,
    pub width: u32,
    pub height: u32,
}

/// Bytes enviados à GPU por vez.
const UPLOAD: usize = 4 << 20;

thread_local! { static SENT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

/// Espera a GPU receber o que foi enviado, para a área temporária ser reaproveitada.
fn settle(gl: &Gl, bytes: usize) {
    let sent = SENT.get() + bytes;
    SENT.set(if sent >= UPLOAD { 0 } else { sent });
    if sent >= UPLOAD {
        unsafe { gl.finish() };
    }
}

/// Níveis reduzidos até chegar a um pixel.
fn mip_count(w: u32, h: u32) -> i32 {
    32 - w.max(h).max(1).leading_zeros() as i32
}

impl Texture {
    pub fn new(gl: &Gl, width: u32, height: u32, rgba: Option<&[u8]>) -> Result<Self> {
        if let Some(d) = rgba {
            assert_eq!(d.len(), width as usize * height as usize * 4);
        }
        let t = Self::raw(gl, width, height, glow::RGBA8, glow::UNSIGNED_BYTE, rgba)?;
        if rgba.is_some() {
            // Mipmaps evitam serrilhado ao reduzir imagens grandes.
            unsafe {
                gl.generate_mipmap(glow::TEXTURE_2D);
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MIN_FILTER,
                    glow::LINEAR_MIPMAP_LINEAR as i32,
                );
            }
        }
        Ok(t)
    }

    fn raw(gl: &Gl, w: u32, h: u32, internal: u32, ty: u32, data: Option<&[u8]>) -> Result<Self> {
        // SAFETY: contexto atual na thread principal; o tamanho dos dados é conferido por quem chama.
        unsafe {
            let id = gl.create_texture().map_err(anyhow::Error::msg)?;
            gl.bind_texture(glow::TEXTURE_2D, Some(id));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            // Com o tamanho fixado, o driver aloca uma vez só e pode guardar os alvos comprimidos
            let count = if data.is_some() { mip_count(w, h) } else { 1 };
            gl.tex_storage_2d(glow::TEXTURE_2D, count, internal, w as i32, h as i32);
            if data.is_some() {
                let data = glow::PixelUnpackData::Slice(data);
                gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, w as i32, h as i32, glow::RGBA, ty, data);
            }
            for (k, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            Ok(Self { gl: gl.clone(), id, width: w, height: h })
        }
    }

    /// Envia pixels no formato em que já estão. Formatos compactados trazem os próprios níveis menores.
    pub fn from_levels(gl: &Gl, format: PixelFormat, levels: &[(u32, u32, &[u8])]) -> Result<Self> {
        let Some(&(width, height, _)) = levels.first() else { bail!(tr!("textura vazia", "empty texture")) };
        // SAFETY: contexto atual; o tamanho de cada nível foi conferido na leitura do arquivo.
        unsafe {
            let id = gl.create_texture().map_err(anyhow::Error::msg)?;
            gl.bind_texture(glow::TEXTURE_2D, Some(id));
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            let (internal, pixels) = match format {
                PixelFormat::Rgba => (glow::RGBA8, Some(glow::RGBA)),
                PixelFormat::Rg => (glow::RG8, Some(glow::RG)),
                PixelFormat::R => (glow::R8, Some(glow::RED)),
                PixelFormat::Bc1 => (glow::COMPRESSED_RGBA_S3TC_DXT1_EXT, None),
                PixelFormat::Bc2 => (glow::COMPRESSED_RGBA_S3TC_DXT3_EXT, None),
                PixelFormat::Bc3 => (glow::COMPRESSED_RGBA_S3TC_DXT5_EXT, None),
            };
            let used = if pixels.is_some() { 1 } else { levels.len() };
            let count = if pixels.is_some() { mip_count(width, height) } else { used as i32 };
            gl.tex_storage_2d(glow::TEXTURE_2D, count, internal, width as i32, height as i32);
            for (i, (w, h, data)) in levels[..used].iter().enumerate() {
                let (w, h, i) = (*w as i32, *h as i32, i as i32);
                match pixels {
                    Some(p) => {
                        // Em faixas: o driver guarda para sempre uma área temporária do tamanho do maior envio
                        let row = data.len() / h.max(1) as usize;
                        let rows = (UPLOAD / row.max(1)).clamp(1, h.max(1) as usize);
                        for (n, part) in data.chunks(rows * row.max(1)).enumerate() {
                            let (y, lines) = ((n * rows) as i32, (part.len() / row.max(1)) as i32);
                            let part = glow::PixelUnpackData::Slice(Some(part));
                            gl.tex_sub_image_2d(glow::TEXTURE_2D, i, 0, y, w, lines, p, glow::UNSIGNED_BYTE, part);
                            settle(gl, lines as usize * row);
                        }
                    }
                    None => {
                        let data = glow::CompressedPixelUnpackData::Slice(data);
                        gl.compressed_tex_sub_image_2d(glow::TEXTURE_2D, i, 0, 0, w, h, internal, data);
                        settle(gl, levels[i as usize].2.len());
                    }
                }
            }
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
            if pixels.is_some() {
                gl.generate_mipmap(glow::TEXTURE_2D);
            } else {
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAX_LEVEL, used as i32 - 1);
            }
            for (k, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            Ok(Self { gl: gl.clone(), id, width, height })
        }
    }

    /// Se a GPU lê texturas S3TC (DXT) diretamente.
    pub fn compressed_support(gl: &Gl) -> bool {
        gl.supported_extensions().contains("GL_EXT_texture_compression_s3tc")
    }

    pub fn set_repeat(&self) {
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.id));
            self.gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::REPEAT as i32);
            self.gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::REPEAT as i32);
        }
    }

    pub fn set_nearest(&self) {
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.id));
            self.gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::NEAREST as i32);
            self.gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::NEAREST as i32);
        }
    }

    /// Carrega uma imagem com alfa pré-multiplicado; a primeira linha da textura é o topo.
    pub fn from_file(gl: &Gl, path: &Path) -> Result<Self> {
        let img = image::ImageReader::open(path)?
            .with_guessed_format()?
            .decode()
            .with_context(|| trf!("decodificando {}", "decoding {}", path.display()))?;
        let max = unsafe { gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) } as u32;
        let img = if img.width() > max || img.height() > max {
            img.resize(max, max, image::imageops::FilterType::Triangle)
        } else {
            img
        };
        let mut img = img.into_rgba8();
        for p in img.pixels_mut() {
            let a = p.0[3] as u32;
            if a < 255 {
                for c in &mut p.0[..3] {
                    *c = (*c as u32 * a / 255) as u8;
                }
            }
        }
        Self::new(gl, img.width(), img.height(), Some(&img))
    }

    /// Substitui todos os pixels (textura criada sem dados, logo sem mipmaps).
    pub fn upload(&self, rgba: &[u8]) {
        assert_eq!(rgba.len(), self.width as usize * self.height as usize * 4);
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.id));
            self.gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                0,
                0,
                self.width as i32,
                self.height as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(rgba)),
            );
        }
    }
}

impl Drop for Texture {
    fn drop(&mut self) {
        unsafe { self.gl.delete_texture(self.id) }
    }
}

/// Alvo com várias amostras por pixel, para suavizar bordas. Precisa ser copiado para uma textura.
pub struct Multisampled {
    gl: Gl,
    buffer: glow::Renderbuffer,
    pub fbo: glow::Framebuffer,
    pub size: [u32; 2],
    /// Amostras pedidas; a GPU pode oferecer menos
    pub wanted: u8,
}

impl Multisampled {
    pub fn new(gl: &Gl, size: [u32; 2], wanted: u8) -> Result<Self> {
        // SAFETY: contexto atual na thread principal.
        unsafe {
            let samples = (wanted as i32).min(gl.get_parameter_i32(glow::MAX_SAMPLES));
            let buffer = gl.create_renderbuffer().map_err(anyhow::Error::msg)?;
            let fbo = gl.create_framebuffer().map_err(anyhow::Error::msg)?;
            let this = Self { gl: gl.clone(), buffer, fbo, size, wanted };
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(buffer));
            gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, glow::RGBA8, size[0] as i32, size[1] as i32);
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::RENDERBUFFER, Some(buffer));
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            if status != glow::FRAMEBUFFER_COMPLETE {
                bail!(trf!("framebuffer incompleto (0x{status:x})", "incomplete framebuffer (0x{status:x})"));
            }
            Ok(this)
        }
    }
}

impl Drop for Multisampled {
    fn drop(&mut self) {
        unsafe {
            self.gl.delete_framebuffer(self.fbo);
            self.gl.delete_renderbuffer(self.buffer);
        }
    }
}

/// Textura na qual se pode desenhar.
pub struct Target {
    pub tex: Texture,
    pub fbo: glow::Framebuffer,
}

impl Target {
    pub fn new(gl: &Gl, w: u32, h: u32) -> Result<Self> {
        Self::build(gl, w, h, glow::RGBA8, glow::UNSIGNED_BYTE)
    }

    /// Prefere meia precisão em ponto flutuante; usa 8 bits se a GPU não permitir.
    pub fn new_float(gl: &Gl, w: u32, h: u32) -> Result<Self> {
        Self::only_float(gl, w, h).or_else(|_| Self::new(gl, w, h))
    }

    /// Falha se a GPU não desenha em ponto flutuante.
    pub fn only_float(gl: &Gl, w: u32, h: u32) -> Result<Self> {
        Self::build(gl, w, h, glow::RGBA16F, glow::HALF_FLOAT)
    }

    fn build(gl: &Gl, w: u32, h: u32, internal: u32, ty: u32) -> Result<Self> {
        let tex = Texture::raw(gl, w, h, internal, ty, None)?;
        unsafe {
            let fbo = gl.create_framebuffer().map_err(anyhow::Error::msg)?;
            let this = Self { tex, fbo };
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(this.tex.id),
                0,
            );
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            if status != glow::FRAMEBUFFER_COMPLETE {
                bail!(trf!("framebuffer incompleto (0x{status:x})", "incomplete framebuffer (0x{status:x})"));
            }
            gl.disable(glow::SCISSOR_TEST);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            Ok(this)
        }
    }

    pub fn read_rgba(&self) -> Vec<u8> {
        let gl = &self.tex.gl;
        let (w, h) = (self.tex.width, self.tex.height);
        let mut px = vec![0; w as usize * h as usize * 4];
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
            gl.read_pixels(
                0,
                0,
                w as i32,
                h as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut px)),
            );
        }
        // OpenGL começa pela linha de baixo; imagens, pela de cima.
        px.chunks(w as usize * 4).rev().flatten().copied().collect()
    }
}

impl Drop for Target {
    fn drop(&mut self) {
        unsafe { self.tex.gl.delete_framebuffer(self.fbo) }
    }
}

pub struct Program {
    gl: Gl,
    pub id: glow::Program,
    uniforms: RefCell<HashMap<String, Uniform>>,
    attribs: RefCell<HashMap<&'static str, Option<u32>>>,
}

/// Posição de um uniform e o último valor enviado, para não repetir chamadas ao driver.
struct Uniform {
    loc: Option<glow::UniformLocation>,
    last: Vec<u32>,
}

impl Program {
    pub fn new(gl: &Gl, vert: &str, frag: &str) -> Result<Self> {
        unsafe {
            let id = gl.create_program().map_err(anyhow::Error::msg)?;
            let this = Self { gl: gl.clone(), id, uniforms: RefCell::default(), attribs: RefCell::default() };
            for (ty, src) in [(glow::VERTEX_SHADER, vert), (glow::FRAGMENT_SHADER, frag)] {
                let s = gl.create_shader(ty).map_err(anyhow::Error::msg)?;
                gl.shader_source(s, src);
                gl.compile_shader(s);
                let ok = gl.get_shader_compile_status(s);
                let log = gl.get_shader_info_log(s);
                gl.attach_shader(id, s);
                gl.delete_shader(s); // liberado junto com o programa
                if !ok {
                    bail!(trf!("erro ao compilar o shader:\n{}", "shader failed to compile:\n{}", log.trim()));
                }
            }
            gl.link_program(id);
            if !gl.get_program_link_status(id) {
                bail!(trf!("erro ao ligar o shader:\n{}", "shader failed to link:\n{}", gl.get_program_info_log(id).trim()));
            }
            Ok(this)
        }
    }

    pub fn bind(&self) {
        unsafe { self.gl.use_program(Some(self.id)) }
    }

    /// Envia o valor se for diferente do que o programa já tem.
    fn send(&self, name: &str, bits: impl Iterator<Item = u32> + Clone, f: impl FnOnce(&glow::UniformLocation)) {
        let mut all = self.uniforms.borrow_mut();
        if !all.contains_key(name) {
            let loc = unsafe { self.gl.get_uniform_location(self.id, name) };
            all.insert(name.into(), Uniform { loc, last: vec![] });
        }
        let Some(u) = all.get_mut(name) else { return };
        let Some(loc) = &u.loc else { return };
        if u.last.iter().copied().eq(bits.clone()) {
            return;
        }
        u.last.clear();
        u.last.extend(bits);
        f(loc);
    }

    fn floats(&self, name: &str, v: &[f32], f: impl FnOnce(&glow::UniformLocation)) {
        self.send(name, v.iter().map(|v| v.to_bits()), f);
    }

    /// Posição de um atributo; perguntar ao driver a cada desenho o obrigaria a esvaziar a fila.
    pub fn attrib(&self, name: &'static str) -> Option<u32> {
        *self.attribs.borrow_mut().entry(name).or_insert_with(|| unsafe { self.gl.get_attrib_location(self.id, name) })
    }

    /// Define um uniform float, vec2, vec3 ou vec4 conforme o tamanho da fatia.
    pub fn set(&self, name: &str, v: &[f32]) {
        self.floats(name, v, |l| unsafe {
            match v.len() {
                1 => self.gl.uniform_1_f32_slice(Some(l), v),
                2 => self.gl.uniform_2_f32_slice(Some(l), v),
                3 => self.gl.uniform_3_f32_slice(Some(l), v),
                4 => self.gl.uniform_4_f32_slice(Some(l), v),
                n => unreachable!("uniform com {n} componentes"),
            }
        });
    }

    pub fn set_vec3s(&self, name: &str, v: &[f32]) {
        self.floats(name, v, |l| unsafe { self.gl.uniform_3_f32_slice(Some(l), v) });
    }

    pub fn set_floats(&self, name: &str, v: &[f32]) {
        self.floats(name, v, |l| unsafe { self.gl.uniform_1_f32_slice(Some(l), v) });
    }

    pub fn set_mat4(&self, name: &str, m: &[f32; 16]) {
        self.floats(name, m, |l| unsafe { self.gl.uniform_matrix_4_f32_slice(Some(l), false, m) });
    }

    pub fn set_int(&self, name: &str, v: i32) {
        self.send(name, std::iter::once(v as u32), |l| unsafe { self.gl.uniform_1_i32(Some(l), v) });
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        unsafe { self.gl.delete_program(self.id) }
    }
}

/// Triângulo único que cobre a tela toda.
pub const FULLSCREEN_VERT: &str = "#version 300 es
void main() {
    vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}";

const QUAD_VERT: &str = "#version 300 es
precision highp float;
uniform vec2 uScreen;
uniform vec2 uCenter;
uniform vec2 uSize;
uniform float uAngle;
uniform vec4 uUv;
out vec2 vUv;
void main() {
    vec2 c = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    vec2 p = (c - 0.5) * uSize;
    float s = sin(uAngle), k = cos(uAngle);
    p = vec2(p.x * k - p.y * s, p.x * s + p.y * k) + uCenter;
    gl_Position = vec4(p.x / uScreen.x * 2.0 - 1.0, 1.0 - p.y / uScreen.y * 2.0, 0.0, 1.0);
    vUv = uUv.xy + c * uUv.zw;
}";

const QUAD_FRAG: &str = "#version 300 es
precision highp float;
uniform sampler2D uTex;
uniform vec4 uTint;
in vec2 vUv;
out vec4 color;
void main() { color = texture(uTex, vUv) * uTint; }";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Blend {
    #[default]
    Normal,
    Add,
}

/// Retângulo texturizado. Coordenadas em pixels, com a origem no canto superior esquerdo.
pub struct Quad {
    pub center: [f32; 2],
    pub size: [f32; 2],
    pub angle: f32,
    /// x, y, largura e altura na textura
    pub uv: [f32; 4],
    /// Cor multiplicada, com alfa pré-multiplicado
    pub tint: [f32; 4],
    pub blend: Blend,
}

pub struct Painter {
    pub gl: Gl,
    quad: Program,
    vao: glow::VertexArray,
}

impl Painter {
    pub fn new(gl: Gl) -> Result<Rc<Self>> {
        let quad = Program::new(&gl, QUAD_VERT, QUAD_FRAG)?;
        let vao = unsafe { gl.create_vertex_array() }.map_err(anyhow::Error::msg)?;
        Ok(Rc::new(Self { gl, quad, vao }))
    }

    /// Prepara um alvo e devolve o OpenGL a um estado conhecido (o mpv altera parte dele).
    pub fn begin(&self, fbo: Option<glow::Framebuffer>, w: u32, h: u32) {
        let gl = &self.gl;
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, fbo);
            gl.viewport(0, 0, w as i32, h as i32);
            for cap in [glow::SCISSOR_TEST, glow::DEPTH_TEST, glow::STENCIL_TEST, glow::CULL_FACE, glow::BLEND] {
                gl.disable(cap);
            }
            gl.color_mask(true, true, true, true);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_vertex_array(Some(self.vao));
        }
    }

    /// Como `begin`, para passes seguidos em que só o alvo e a mistura mudam.
    pub fn next(&self, fbo: glow::Framebuffer, w: u32, h: u32) {
        unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            self.gl.viewport(0, 0, w as i32, h as i32);
            self.gl.disable(glow::BLEND);
        }
    }

    pub fn clear(&self) {
        unsafe {
            self.gl.clear_color(0.0, 0.0, 0.0, 1.0);
            self.gl.clear(glow::COLOR_BUFFER_BIT);
        }
    }

    pub fn blend(&self, b: Blend) {
        unsafe {
            self.gl.enable(glow::BLEND);
            match b {
                Blend::Normal => self.gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA),
                Blend::Add => self.gl.blend_func(glow::ONE, glow::ONE),
            }
        }
    }

    pub fn fullscreen(&self) {
        unsafe {
            self.gl.bind_vertex_array(Some(self.vao));
            self.gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
    }

    pub fn draw(&self, tex: &Texture, screen: [f32; 2], q: &Quad) {
        self.blend(q.blend);
        self.quad.bind();
        self.quad.set("uScreen", &screen);
        self.quad.set("uCenter", &q.center);
        self.quad.set("uSize", &q.size);
        self.quad.set("uAngle", &[q.angle]);
        self.quad.set("uUv", &q.uv);
        self.quad.set("uTint", &q.tint);
        self.quad.set_int("uTex", 0);
        unsafe {
            self.gl.active_texture(glow::TEXTURE0);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(tex.id));
            self.gl.bind_vertex_array(Some(self.vao));
            self.gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    }

    /// Cobre a tela com a textura. `flip` é para texturas desenhadas pelo OpenGL.
    pub fn blit(&self, tex: &Texture, screen: [f32; 2], fit: crate::config::Fit, flip: bool) {
        self.draw(
            tex,
            screen,
            &Quad {
                center: [screen[0] / 2.0, screen[1] / 2.0],
                size: fit_size([tex.width as f32, tex.height as f32], screen, fit),
                angle: 0.0,
                uv: if flip { [0.0, 1.0, 1.0, -1.0] } else { [0.0, 0.0, 1.0, 1.0] },
                tint: [1.0; 4],
                blend: Blend::Normal,
            },
        );
    }
}

/// Tamanho em pixels de um conteúdo encaixado na tela.
pub fn fit_size(content: [f32; 2], screen: [f32; 2], fit: crate::config::Fit) -> [f32; 2] {
    use crate::config::Fit;
    let (sx, sy) = (screen[0] / content[0].max(1.0), screen[1] / content[1].max(1.0));
    let s = match fit {
        Fit::Stretch => return screen,
        Fit::Cover => sx.max(sy),
        Fit::Contain => sx.min(sy),
    };
    [content[0] * s, content[1] * s]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Fit;

    #[test]
    fn fits() {
        let c = [1000.0, 1000.0];
        let s = [2000.0, 1000.0];
        assert_eq!(fit_size(c, s, Fit::Cover), [2000.0, 2000.0]);
        assert_eq!(fit_size(c, s, Fit::Contain), [1000.0, 1000.0]);
        assert_eq!(fit_size(c, s, Fit::Stretch), s);
    }
}
