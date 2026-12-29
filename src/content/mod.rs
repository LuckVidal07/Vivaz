//! Tipos de conteúdo que um monitor pode exibir.

pub mod effects;
pub mod scene;
pub mod shader;
pub mod video;
pub mod we;
pub mod web;

use crate::lang::tr;
use crate::{
    audio::Audio,
    config::{Fit, Props, Settings},
    gfx::{egl::Egl, Painter, Texture},
    manifest::{Kind, Wallpaper},
    wake::Waker,
};
use anyhow::{bail, Result};
use std::rc::Rc;
use video::{SharedPlayer, VideoPool};

/// Dados de um quadro a desenhar.
pub struct Frame<'a> {
    pub fbo: Option<glow::Framebuffer>,
    /// O alvo guarda o topo da imagem na primeira linha; só para quem responde a `Content::top_first`
    pub top_first: bool,
    pub size: [u32; 2],
    pub time: f64,
    /// Tempo para shaders: recomeça só quando ninguém está vendo
    pub shader_time: f32,
    pub dt: f32,
    pub index: u32,
    /// Posição do mouse de 0 a 1, com origem no canto superior esquerdo
    pub pointer: [f32; 2],
    pub pressed: bool,
    pub audio: &'a Audio,
    pub settings: &'a Settings,
}

impl Frame<'_> {
    pub fn screen(&self) -> [f32; 2] {
        [self.size[0] as f32, self.size[1] as f32]
    }
}

pub trait Content {
    /// Se há algo novo para mostrar desde o último `draw`.
    fn pending(&self) -> bool;
    fn draw(&mut self, painter: &Painter, frame: &Frame) -> Result<()>;
    fn set_props(&mut self, props: &Props) -> Result<()>;
    fn wants_audio(&self) -> bool {
        false
    }
    /// Conteúdo que se desenha sozinho, noutra janela, e recebe dados neste intervalo
    fn own_window(&self) -> Option<std::time::Duration> {
        None
    }
    fn tick(&mut self, _: &Audio, _pointer: [f32; 2], _pressed: bool) {}
    /// Se sabe desenhar num alvo com o topo na primeira linha
    fn top_first(&self) -> bool {
        false
    }
    fn set_paused(&mut self, _: bool) {}
    /// Limite de quadros para quem se desenha sozinho
    fn set_fps(&mut self, _: u32) {}
    /// Se o conteúdo deixou de funcionar depois de carregado
    fn failure(&mut self) -> Option<String> {
        None
    }
    fn player(&self) -> Option<&SharedPlayer> {
        None
    }
}

pub struct Loader {
    pub egl: Rc<Egl>,
    pub painter: Rc<Painter>,
    pub waker: Waker,
    pub videos: VideoPool,
    /// Monitor de destino do próximo wallpaper; ausente ao renderizar para arquivo
    pub place: Option<web::Place>,
}

impl Loader {
    pub fn load(&mut self, w: &Wallpaper, props: &Props, settings: &Settings) -> Result<Box<dyn Content>> {
        let gl = &self.painter.gl;
        Ok(match w.manifest.kind {
            Kind::Video => {
                Box::new(video::Video::new(self.videos.get(&self.egl, gl, &self.waker, &w.main_file()?, settings)?))
            }
            Kind::Image => Box::new(Still { tex: Texture::from_file(gl, &w.main_file()?)?, shown: false }),
            Kind::Shader => Box::new(shader::ShaderWallpaper::new(gl, w, props)?),
            Kind::Scene => Box::new(scene::Scene::new(gl, w, props)?),
            Kind::WeScene => Box::new(we::WeScene::new(gl, w, props, &self.egl, &self.waker)?),
            Kind::Web => Box::new(web::Web::new(w, props, self.place.as_ref())?),
            Kind::Unsupported => bail!(w.note.clone().unwrap_or_else(|| tr!("formato não suportado", "unsupported format").into())),
        })
    }
}

/// Imagem estática: desenhada uma única vez.
struct Still {
    tex: Texture,
    shown: bool,
}

impl Content for Still {
    fn top_first(&self) -> bool {
        true
    }

    fn pending(&self) -> bool {
        !self.shown
    }

    fn draw(&mut self, painter: &Painter, f: &Frame) -> Result<()> {
        painter.begin(f.fbo, f.size[0], f.size[1]);
        painter.clear();
        painter.blit(&self.tex, f.screen(), f.settings.fit, f.top_first);
        self.shown = true;
        Ok(())
    }

    fn set_props(&mut self, _: &Props) -> Result<()> {
        Ok(())
    }
}

/// Encaixe usado ao ampliar shaders renderizados em resolução menor.
const UPSCALE: Fit = Fit::Stretch;
