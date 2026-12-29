//! Superfícies de papel de parede em cada servidor gráfico.

#[cfg(unix)]
mod kwin;
#[cfg(unix)]
mod plasma;
#[cfg(unix)]
mod wayland;
#[cfg(windows)]
pub mod windows;
#[cfg(unix)]
mod x11;

#[cfg(unix)]
use crate::lang::tr;
use crate::{config::{Layer, Settings}, gfx::egl::Egl, wake::Waker};
use anyhow::Result;
use std::{rc::Rc, time::Duration};

#[derive(Clone, Debug)]
pub struct Output {
    pub id: u32,
    pub name: String,
    /// Tamanho em pixels físicos
    pub size: [u32; 2],
    /// Mouse de 0 a 1, com origem no canto superior esquerdo
    pub pointer: [f32; 2],
    pub pressed: bool,
    /// Se o servidor está pronto para receber um quadro
    pub can_draw: bool,
    /// Se um aplicativo em tela cheia cobre este monitor
    pub covered: bool,
    /// Posição e tamanho no X11; zeros no Wayland
    pub rect: [i32; 4],
    /// Ordem de anúncio pelo servidor
    pub order: usize,
}

pub trait Backend {
    fn name(&self) -> &'static str;
    fn egl(&self) -> &Rc<Egl>;
    fn outputs(&self) -> Vec<Output>;
    /// Processa eventos, esperando até `timeout` se não houver nenhum.
    fn wait(&mut self, waker: &Waker, timeout: Duration) -> Result<()>;
    fn make_current(&mut self, id: u32) -> Result<()>;
    /// Onde desenhar; `None` é a própria janela.
    fn framebuffer(&self, _: u32) -> Option<glow::Framebuffer> {
        None
    }
    /// Alvo que já é a imagem final, com o topo na primeira linha; evita uma cópia da tela inteira.
    fn direct(&self, _: u32) -> Option<glow::Framebuffer> {
        None
    }
    fn present(&mut self, id: u32) -> Result<()>;
    fn configure(&mut self, settings: &Settings) -> Result<()>;
    /// Se algum wallpaper à vista pode reagir ao mouse, para quem precisa pedir a posição dele.
    fn follow_pointer(&mut self, _: bool) {}
    /// Camada em uso agora
    fn layer(&self) -> Layer {
        Layer::Background
    }
    /// O usuário escolheu um wallpaper: garante que nada do ambiente o esconda.
    fn reveal(&mut self) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Choice {
    Auto,
    #[cfg(unix)]
    Wayland,
    #[cfg(unix)]
    X11,
}

#[cfg(windows)]
pub fn connect(_: Choice, s: &Settings) -> Result<Box<dyn Backend>> {
    Ok(Box::new(windows::Windows::new(s)?))
}

#[cfg(unix)]
pub fn connect(choice: Choice, s: &Settings) -> Result<Box<dyn Backend>> {
    let has = |v: &str| std::env::var_os(v).is_some_and(|x| !x.is_empty());
    let choice = match choice {
        Choice::Auto if has("WAYLAND_DISPLAY") || has("WAYLAND_SOCKET") => Choice::Wayland,
        Choice::Auto if has("DISPLAY") => Choice::X11,
        Choice::Auto => anyhow::bail!(tr!("nenhuma sessão gráfica encontrada (WAYLAND_DISPLAY e DISPLAY estão vazias)", "no graphical session found (WAYLAND_DISPLAY and DISPLAY are empty)")),
        c => c,
    };
    Ok(match choice {
        Choice::X11 => Box::new(x11::X11::new(s)?),
        _ => Box::new(wayland::Wayland::new(s)?),
    })
}
