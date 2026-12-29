//! Contexto OpenGL no Windows (WGL), com a mesma interface do módulo EGL.

use crate::lang::tr;
use anyhow::{bail, Context, Result};
use std::{
    ffi::{c_void, CString},
    rc::Rc,
};
use windows_sys::{
    core::{w, PCSTR},
    Win32::{
        Foundation::{HWND, PROC},
        Graphics::{Gdi::*, OpenGL::*},
        System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW},
        UI::WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy)]
pub enum Native {
    Desktop,
    Headless,
}

struct Surface {
    window: HWND,
    dc: HDC,
}

pub struct Egl {
    hidden: Surface,
    context: HGLRC,
}

fn format() -> PIXELFORMATDESCRIPTOR {
    PIXELFORMATDESCRIPTOR {
        nSize: size_of::<PIXELFORMATDESCRIPTOR>() as u16,
        nVersion: 1,
        dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
        iPixelType: PFD_TYPE_RGBA,
        cColorBits: 24,
        cAlphaBits: 8,
        iLayerType: PFD_MAIN_PLANE as u8,
        ..Default::default()
    }
}

/// A janela oculta só dá origem ao contexto; os quadros vão para framebuffers próprios.
unsafe fn attach(window: HWND) -> Result<Surface> {
    let dc = GetDC(window);
    let f = format();
    let i = ChoosePixelFormat(dc, &f);
    if dc.is_null() || i == 0 || SetPixelFormat(dc, i, &f) == 0 {
        bail!(tr!("formato de pixels não suportado pelo driver", "pixel format not supported by the driver"));
    }
    Ok(Surface { window, dc })
}

unsafe fn proc(name: &str) -> *mut c_void {
    let Ok(c) = CString::new(name) else { return std::ptr::null_mut() };
    let raw = |p: PROC| p.map_or(std::ptr::null_mut(), |f| f as *mut c_void);
    let p = raw(wglGetProcAddress(c.as_ptr() as PCSTR));
    // Alguns drivers devolvem 1, 2, 3 ou -1 em vez de nulo
    if !matches!(p as isize, -1..=3) {
        return p;
    }
    // As funções do OpenGL 1.1 ficam na própria DLL
    raw(std::mem::transmute::<_, PROC>(GetProcAddress(LoadLibraryW(w!("opengl32.dll")), c.as_ptr() as PCSTR)))
}

impl Egl {
    /// # Safety
    /// O valor deve ser usado só na thread que o criou.
    pub unsafe fn new(_: Native) -> Result<Rc<Self>> {
        let instance = GetModuleHandleW(std::ptr::null());
        let class = WNDCLASSW {
            style: CS_OWNDC,
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: instance,
            lpszClassName: w!("VivazGL"),
            ..Default::default()
        };
        RegisterClassW(&class); // falha se já existir, o que não é problema
        let window = CreateWindowExW(0, class.lpszClassName, w!("Vivaz"), WS_POPUP, 0, 0, 1, 1, std::ptr::null_mut(), std::ptr::null_mut(), instance, std::ptr::null());
        if window.is_null() {
            bail!(tr!("não foi possível criar a janela auxiliar", "could not create the helper window"));
        }
        let hidden = attach(window)?;
        // O contexto moderno só pode ser pedido com um contexto antigo ativo.
        let old = wglCreateContext(hidden.dc);
        if old.is_null() || wglMakeCurrent(hidden.dc, old) == 0 {
            bail!(tr!("OpenGL indisponível: atualize o driver de vídeo", "OpenGL not available: update your graphics driver"));
        }
        type Create = unsafe extern "system" fn(HDC, HGLRC, *const i32) -> HGLRC;
        let f = proc("wglCreateContextAttribsARB");
        let mut context = std::ptr::null_mut();
        if !f.is_null() {
            let create: Create = std::mem::transmute(f);
            const MAJOR: i32 = 0x2091;
            const MINOR: i32 = 0x2092;
            const PROFILE: i32 = 0x9126;
            context = create(hidden.dc, std::ptr::null_mut(), [MAJOR, 4, MINOR, 3, PROFILE, 1, 0].as_ptr());
        }
        wglMakeCurrent(std::ptr::null_mut(), std::ptr::null_mut());
        wglDeleteContext(old);
        if context.is_null() {
            bail!(tr!("é necessário OpenGL 4.3 ou mais novo: atualize o driver de vídeo", "OpenGL 4.3 or newer is required: update your graphics driver"));
        }
        let this = Rc::new(Self { hidden, context });
        this.make_current()?;
        Ok(this)
    }

    pub fn gl(&self) -> glow::Context {
        // SAFETY: há um contexto atual desde `new`.
        unsafe { glow::Context::from_loader_function(|s| self.proc_address(s) as *const _) }
    }

    pub fn proc_address(&self, name: &str) -> *mut c_void {
        // SAFETY: só consulta endereços.
        unsafe { proc(name) }
    }

    pub fn make_current(&self) -> Result<()> {
        // SAFETY: o contexto e a janela pertencem a esta thread.
        if unsafe { wglMakeCurrent(self.hidden.dc, self.context) } == 0 {
            return Err(std::io::Error::last_os_error()).context("wglMakeCurrent");
        }
        Ok(())
    }

}

impl Drop for Egl {
    fn drop(&mut self) {
        // SAFETY: libera o que `new` criou, na mesma thread.
        unsafe {
            wglMakeCurrent(std::ptr::null_mut(), std::ptr::null_mut());
            wglDeleteContext(self.context);
            ReleaseDC(self.hidden.window, self.hidden.dc);
            DestroyWindow(self.hidden.window);
        }
    }
}
