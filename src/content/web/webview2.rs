//! Mostra a página com o WebView2, que acompanha o Windows 11.

use crate::lang::tr;
use super::{encode, locate, mime, Place, Setup, PRELUDE};
use crate::backend::windows::{desktop_window, keep_above};
use anyhow::{Context, Result};
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle};
use serde_json::Value;
use std::{io::BufRead, num::NonZeroIsize, sync::mpsc::channel};
use windows_sys::Win32::{System::Threading::GetCurrentThreadId, UI::WindowsAndMessaging::*};
use wry::{http::Response, WebContext, WebViewBuilder};

pub fn check(_: &Place) -> Result<()> {
    wry::webview_version()
        .map(|_| ())
        .context(tr!("wallpapers web precisam do Microsoft Edge WebView2 Runtime, que não está instalado", "web wallpapers need the Microsoft Edge WebView2 Runtime, which is not installed"))
}

struct Parent(NonZeroIsize);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: a janela vive até o fim do processo.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(Win32WindowHandle::new(self.0))) })
    }
}

pub fn view(s: Setup) -> Result<()> {
    let window = desktop_window(s.place.rect)?;
    let parent = Parent(NonZeroIsize::new(window as isize).context(tr!("janela inválida", "invalid window"))?);
    let root = dunce::canonicalize(&s.root)?;
    let mut context = WebContext::new(Some(crate::paths::cache().join("webview")));
    let [_, _, w, h] = s.place.rect;
    let area = wry::Rect {
        position: wry::dpi::PhysicalPosition::new(0, 0).into(),
        size: wry::dpi::PhysicalSize::new(w as u32, h as u32).into(),
    };
    let view = WebViewBuilder::new_with_web_context(&mut context)
        .with_bounds(area)
        .with_autoplay(true)
        .with_focused(false)
        .with_initialization_script(PRELUDE.replace("FPS", &s.place.fps.to_string()).replace("PROPS", &s.props.to_string()))
        // Só arquivos da pasta do wallpaper, como no Linux
        .with_custom_protocol("wallpaper".into(), move |_, req| {
            let found = locate(&root, req.uri().path()).and_then(|p| Some((std::fs::read(&p).ok()?, mime(&p))));
            let (status, data, kind) = match found {
                Some((d, m)) => (200, d, m),
                None => (404, vec![], "text/plain"),
            };
            Response::builder()
                .status(status)
                .header("Content-Type", kind)
                .header("Access-Control-Allow-Origin", "*")
                .body(data.into())
                .unwrap_or_default()
        })
        .with_url(format!("wallpaper://local/{}", encode(&s.file)))
        .build_as_child(&parent)
        .context(tr!("abrindo o WebView2", "opening WebView2"))?;

    let (tx, rx) = channel::<String>();
    // SAFETY: só devolve o identificador desta thread.
    let main = unsafe { GetCurrentThreadId() };
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let _ = tx.send(line);
            // SAFETY: acorda o laço de mensagens da thread principal.
            unsafe { PostThreadMessageW(main, WM_APP, 0, 0) };
        }
        // SAFETY: o motor encerrou; termina junto.
        unsafe { PostThreadMessageW(main, WM_QUIT, 0, 0) };
    });
    // SAFETY: laço de mensagens padrão.
    unsafe {
        SetTimer(window, 1, 500, None);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            if m.message == WM_TIMER && m.hwnd == window {
                keep_above(window);
            }
            for line in rx.try_iter() {
                // Só repassa JSON válido; o texto vira argumento, nunca código.
                if let Ok(v) = serde_json::from_str::<Value>(&line) {
                    let _ = view.evaluate_script(&format!("window.__vivaz && __vivaz({v})"));
                }
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        drop(view);
        DestroyWindow(window);
    }
    Ok(())
}
