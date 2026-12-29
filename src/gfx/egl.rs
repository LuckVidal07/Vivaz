//! Contexto OpenGL ES 3 via EGL, com ou sem janela.

use crate::lang::{tr, trf};
use anyhow::{anyhow, bail, Context, Result};
use khronos_egl as egl;
use std::{ffi::c_void, rc::Rc};

type Api = egl::DynamicInstance<egl::EGL1_5>;

const PLATFORM_X11: egl::Enum = 0x31D5;
const PLATFORM_WAYLAND: egl::Enum = 0x31D8;
const PLATFORM_SURFACELESS: egl::Enum = 0x31DD;

#[derive(Clone, Copy)]
pub enum Native {
    Wayland(*mut c_void),
    /// Display do Xlib e o visual que as janelas usarão
    X11(*mut c_void, u32),
    Headless,
}

pub struct Egl {
    api: Api,
    display: egl::Display,
    config: egl::Config,
    context: egl::Context,
    pub native: Native,
}

impl Egl {
    /// # Safety
    /// O display nativo deve ser válido e viver mais que o valor devolvido.
    pub unsafe fn new(native: Native) -> Result<Rc<Self>> {
        let api = Api::load_required().map_err(|e| anyhow!(trf!("EGL 1.5 indisponível: {e}", "EGL 1.5 not available: {e}")))?;
        let (platform, ptr) = match native {
            Native::Wayland(p) => (PLATFORM_WAYLAND, p),
            Native::X11(p, _) => (PLATFORM_X11, p),
            Native::Headless => (PLATFORM_SURFACELESS, std::ptr::null_mut()),
        };
        let display = api.get_platform_display(platform, ptr, &[egl::ATTRIB_NONE]).context("eglGetPlatformDisplay")?;
        api.initialize(display).context("eglInitialize")?;
        api.bind_api(egl::OPENGL_ES_API)?;

        let surface = if matches!(native, Native::Headless) { egl::PBUFFER_BIT } else { egl::WINDOW_BIT };
        #[rustfmt::skip]
        let attrs = [
            egl::SURFACE_TYPE, surface,
            egl::RENDERABLE_TYPE, egl::OPENGL_ES3_BIT,
            egl::RED_SIZE, 8, egl::GREEN_SIZE, 8, egl::BLUE_SIZE, 8,
            egl::NONE,
        ];
        let mut configs = Vec::with_capacity(256);
        api.choose_config(display, &attrs, &mut configs)?;
        let config = match native {
            Native::X11(_, visual) => configs
                .iter()
                .find(|c| api.get_config_attrib(display, **c, egl::NATIVE_VISUAL_ID).ok() == Some(visual as i32)),
            // EGL ordena primeiro os formatos com mais bits de cor; 8 bits bastam aqui.
            _ => configs
                .iter()
                .find(|c| api.get_config_attrib(display, **c, egl::RED_SIZE).ok() == Some(8)),
        };
        let config = *config.or(configs.first()).context(tr!("nenhuma configuração EGL compatível", "no compatible EGL configuration"))?;
        let context = api
            .create_context(
                display,
                config,
                None,
                &[egl::CONTEXT_MAJOR_VERSION, 3, egl::CONTEXT_MINOR_VERSION, 0, egl::NONE],
            )
            .context(tr!("OpenGL ES 3.0 não disponível", "OpenGL ES 3.0 not available"))?;
        let this = Rc::new(Self { api, display, config, context, native });
        this.make_current(None)?;
        Ok(this)
    }

    pub fn gl(&self) -> glow::Context {
        // SAFETY: há um contexto atual desde `new`, e os ponteiros vêm do próprio EGL.
        unsafe { glow::Context::from_loader_function(|s| self.proc_address(s) as *const _) }
    }

    pub fn proc_address(&self, name: &str) -> *mut c_void {
        self.api.get_proc_address(name).map_or(std::ptr::null_mut(), |f| f as *mut c_void)
    }

    pub fn make_current(&self, surface: Option<egl::Surface>) -> Result<()> {
        self.api.make_current(self.display, surface, surface, Some(self.context)).context("eglMakeCurrent")
    }

    /// # Safety
    /// `window` deve ser uma janela nativa válida da plataforma deste display.
    pub unsafe fn create_surface(&self, window: *mut c_void) -> Result<egl::Surface> {
        if matches!(self.native, Native::Headless) {
            bail!(tr!("sem janelas no modo headless", "no windows in headless mode"));
        }
        self.api.create_window_surface(self.display, self.config, window, None).context("eglCreateWindowSurface")
    }

    pub fn destroy_surface(&self, s: egl::Surface) {
        // Uma superfície atual só seria liberada depois; solta antes.
        let _ = self.make_current(None);
        let _ = self.api.destroy_surface(self.display, s);
    }

    pub fn swap(&self, s: egl::Surface) -> Result<()> {
        self.api.swap_buffers(self.display, s).context("eglSwapBuffers")
    }

    pub fn swap_interval(&self, n: i32) {
        let _ = self.api.swap_interval(self.display, n);
    }
}

impl Drop for Egl {
    fn drop(&mut self) {
        // Um contexto não destruído segura para sempre as threads do driver e a memória de vídeo dele.
        // O display fica: o EGL o compartilha entre todos os contextos da mesma plataforma.
        if self.api.get_current_context() == Some(self.context) {
            let _ = self.api.make_current(self.display, None, None, None);
        }
        if let Err(e) = self.api.destroy_context(self.display, self.context) {
            log::debug!("eglDestroyContext: {e}");
        }
    }
}
