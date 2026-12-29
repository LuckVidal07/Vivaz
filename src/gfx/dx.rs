//! Entrega ao Windows, por DXGI, os quadros desenhados em OpenGL.
//!
//! Na área de trabalho do Windows 11 24H2 em diante, janelas que usam SwapBuffers não aparecem:
//! a janela-mãe não tem superfície de composição. Uma swapchain tem a sua própria.

use crate::lang::{tr, trf};
use super::egl::Egl;
use anyhow::{bail, Context, Result};
use glow::HasContext;
use std::{cell::Cell, ffi::c_void, rc::Rc};
use windows::{
    core::Interface,
    Win32::{
        Foundation::{CloseHandle, HANDLE, HMODULE, HWND},
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_HARDWARE,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        System::Threading::WaitForSingleObjectEx,
    },
};

type Handle = *mut c_void;

/// Funções de WGL_NV_DX_interop2, oferecida por AMD, NVIDIA e Intel.
struct Interop {
    open: unsafe extern "system" fn(*mut c_void) -> Handle,
    close: unsafe extern "system" fn(Handle) -> i32,
    register: unsafe extern "system" fn(Handle, *mut c_void, u32, u32, u32) -> Handle,
    unregister: unsafe extern "system" fn(Handle, Handle) -> i32,
    lock: unsafe extern "system" fn(Handle, i32, *mut Handle) -> i32,
    unlock: unsafe extern "system" fn(Handle, i32, *mut Handle) -> i32,
}

/// Dispositivo Direct3D ligado ao contexto OpenGL.
pub struct Device {
    gl: Rc<glow::Context>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    interop: Interop,
    handle: Handle,
}

impl Device {
    pub fn new(egl: &Egl) -> Result<Rc<Self>> {
        let f = |name: &str| -> Result<*mut c_void> {
            let p = egl.proc_address(name);
            if p.is_null() {
                bail!(trf!("o driver de vídeo não oferece {name}: atualize-o", "the graphics driver does not provide {name}: update it"));
            }
            Ok(p)
        };
        // SAFETY: assinaturas conforme WGL_NV_DX_interop; objetos COM contados por referência.
        unsafe {
            let interop = Interop {
                open: std::mem::transmute::<Handle, _>(f("wglDXOpenDeviceNV")?),
                close: std::mem::transmute::<Handle, _>(f("wglDXCloseDeviceNV")?),
                register: std::mem::transmute::<Handle, _>(f("wglDXRegisterObjectNV")?),
                unregister: std::mem::transmute::<Handle, _>(f("wglDXUnregisterObjectNV")?),
                lock: std::mem::transmute::<Handle, _>(f("wglDXLockObjectsNV")?),
                unlock: std::mem::transmute::<Handle, _>(f("wglDXUnlockObjectsNV")?),
            };
            let (mut device, mut context) = (None, None);
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .context(tr!("criando o dispositivo Direct3D", "creating the Direct3D device"))?;
            let device = device.context(tr!("dispositivo Direct3D ausente", "no Direct3D device"))?;
            let handle = (interop.open)(device.as_raw());
            if handle.is_null() {
                bail!(tr!("o driver de vídeo recusou a ligação entre OpenGL e Direct3D", "the graphics driver refused to link OpenGL and Direct3D"));
            }
            let context = context.context(tr!("contexto Direct3D ausente", "no Direct3D context"))?;
            Ok(Rc::new(Self { gl: Rc::new(egl.gl()), device, context, interop, handle }))
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: todas as telas, que guardam um Rc, já foram soltas.
        unsafe { (self.interop.close)(self.handle) };
    }
}

/// Superfície de uma janela: o motor desenha em `fbo` e `present` leva o quadro à tela.
pub struct Screen {
    dev: Rc<Device>,
    chain: IDXGISwapChain1,
    /// Sinalizado quando a tela aceita outro quadro
    ready: HANDLE,
    /// Travada para o OpenGL desenhar direto nela
    held: Cell<bool>,
    shared: ID3D11Texture2D,
    object: Handle,
    size: [i32; 2],
    fbo: glow::Framebuffer,
    /// A textura intermediária já foi alocada
    ready_color: Cell<bool>,
    color: glow::Texture,
    shared_fbo: glow::Framebuffer,
    shared_gl: glow::Texture,
}

impl Screen {
    pub fn new(dev: &Rc<Device>, window: *mut c_void, size: [u32; 2]) -> Result<Self> {
        let gl = &dev.gl;
        let sample = DXGI_SAMPLE_DESC { Count: 1, Quality: 0 };
        // SAFETY: a janela é nossa e o contexto OpenGL é o atual desta thread.
        unsafe {
            let adapter = dev.device.cast::<IDXGIDevice>()?.GetAdapter()?;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: size[0],
                Height: size[1],
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: sample,
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
                ..Default::default()
            };
            let chain = factory
                .CreateSwapChainForHwnd(&dev.device, HWND(window), &desc, None, None)
                .context(tr!("criando a swapchain", "creating the swapchain"))?;
            let chain2 = chain.cast::<IDXGISwapChain2>()?;
            chain2.SetMaximumFrameLatency(1)?;
            let ready = chain2.GetFrameLatencyWaitableObject();
            let _ = factory.MakeWindowAssociation(HWND(window), DXGI_MWA_NO_ALT_ENTER);
            let desc = D3D11_TEXTURE2D_DESC {
                Width: size[0],
                Height: size[1],
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: sample,
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                ..Default::default()
            };
            let mut shared = None;
            dev.device.CreateTexture2D(&desc, None, Some(&mut shared))?;
            let shared = shared.context(tr!("textura compartilhada ausente", "no shared texture"))?;

            let texture = || gl.create_texture().map_err(anyhow::Error::msg);
            let (shared_gl, color) = (texture()?, texture()?);
            const WRITE_DISCARD: u32 = 2;
            let object =
                (dev.interop.register)(dev.handle, shared.as_raw(), shared_gl.0.get(), glow::TEXTURE_2D, WRITE_DISCARD);
            if object.is_null() {
                bail!(tr!("o driver não compartilhou a textura com o Direct3D", "the driver did not share the texture with Direct3D"));
            }
            let (w, h) = (size[0] as i32, size[1] as i32);
            let framebuffer = || gl.create_framebuffer().map_err(anyhow::Error::msg);
            let (fbo, shared_fbo) = (framebuffer()?, framebuffer()?);
            let this = Self {
                dev: dev.clone(),
                chain,
                ready,
                held: Cell::new(false),
                shared,
                object,
                size: [w, h],
                fbo,
                ready_color: Cell::new(false),
                color,
                shared_fbo,
                shared_gl,
            };
            this.locked(|| {
                for (f, t) in [(shared_fbo, shared_gl)] {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, Some(f));
                    gl.framebuffer_texture_2d(
                        glow::FRAMEBUFFER,
                        glow::COLOR_ATTACHMENT0,
                        glow::TEXTURE_2D,
                        Some(t),
                        0,
                    );
                    let s = gl.check_framebuffer_status(glow::FRAMEBUFFER);
                    if s != glow::FRAMEBUFFER_COMPLETE {
                        bail!(trf!("framebuffer incompleto (0x{s:x})", "incomplete framebuffer (0x{s:x})"));
                    }
                }
                Ok(())
            })?;
            Ok(this)
        }
    }

    /// O OpenGL só pode tocar a textura compartilhada entre lock e unlock.
    unsafe fn locked(&self, f: impl FnOnce() -> Result<()>) -> Result<()> {
        let mut o = self.object;
        if (self.dev.interop.lock)(self.dev.handle, 1, &mut o) == 0 {
            bail!(tr!("a textura compartilhada está ocupada", "the shared texture is busy"));
        }
        let r = f();
        (self.dev.interop.unlock)(self.dev.handle, 1, &mut o);
        r
    }

    /// Dorme até a tela aceitar outro quadro. Deixar isso para o `Present` ocuparia um núcleo inteiro.
    pub fn wait(&self) {
        // SAFETY: o identificador vive em `self`; o prazo cobre telas desligadas.
        unsafe { WaitForSingleObjectEx(self.ready, 100, false) };
    }

    /// Alvo comum do OpenGL, para quem não sabe desenhar com o topo primeiro. Só então ocupa memória.
    pub fn target(&self) -> glow::Framebuffer {
        if !self.ready_color.replace(true) {
            let gl = &self.dev.gl;
            // SAFETY: contexto atual nesta thread.
            unsafe {
                gl.bind_texture(glow::TEXTURE_2D, Some(self.color));
                gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, self.size[0], self.size[1]);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.fbo));
                gl.framebuffer_texture_2d(glow::FRAMEBUFFER, glow::COLOR_ATTACHMENT0, glow::TEXTURE_2D, Some(self.color), 0);
            }
        }
        self.fbo
    }

    /// Entrega a própria textura compartilhada para o quadro ser desenhado nela, sem cópia.
    pub fn direct(&self) -> Option<glow::Framebuffer> {
        if !self.held.get() {
            let mut o = self.object;
            // SAFETY: destravada em `present` ou `drop`.
            self.held.set(unsafe { (self.dev.interop.lock)(self.dev.handle, 1, &mut o) } != 0);
        }
        self.held.get().then_some(self.shared_fbo)
    }

    unsafe fn release(&self) {
        let mut o = self.object;
        (self.dev.interop.unlock)(self.dev.handle, 1, &mut o);
        self.held.set(false);
    }

    pub fn present(&self, interval: u32) -> Result<()> {
        let gl = &self.dev.gl;
        let [w, h] = self.size;
        // SAFETY: contexto atual nesta thread; os objetos vivem em `self`.
        unsafe {
            if self.held.get() {
                self.release();
            } else {
                self.locked(|| {
                gl.disable(glow::SCISSOR_TEST);
                gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.fbo));
                gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.shared_fbo));
                // O Direct3D guarda o topo na primeira linha; o OpenGL, a base
                gl.blit_framebuffer(0, 0, w, h, 0, h, w, 0, glow::COLOR_BUFFER_BIT, glow::NEAREST);
                Ok(())
                })?;
            }
            let back: ID3D11Texture2D = self.chain.GetBuffer(0)?;
            self.dev.context.CopyResource(&back, &self.shared);
            self.chain.Present(interval, DXGI_PRESENT(0)).ok().context("Present")
        }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let gl = &self.dev.gl;
        // SAFETY: desfaz `new`, na mesma thread.
        unsafe {
            if self.held.get() {
                self.release();
            }
            let _ = CloseHandle(self.ready);
            (self.dev.interop.unregister)(self.dev.handle, self.object);
            gl.delete_framebuffer(self.fbo);
            gl.delete_framebuffer(self.shared_fbo);
            gl.delete_texture(self.color);
            gl.delete_texture(self.shared_gl);
        }
    }
}
