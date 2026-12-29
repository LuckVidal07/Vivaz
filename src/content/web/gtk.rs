//! Mostra a página com WebKitGTK, em Wayland (layer-shell) ou X11.

use crate::lang::{tr, trf};
use super::{encode, locate, mime, Place, Setup, PRELUDE};
use anyhow::{bail, Context, Result};
use libloading::Library;
use serde_json::Value;
use std::{
    ffi::{c_char, c_int, c_uint, c_void, CStr, CString},
    io::BufRead,
    path::PathBuf,
};

type Ptr = *mut c_void;

macro_rules! lib_api {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Lib { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* layer: Option<Library>, _libs: [Library; 2] }
        impl Lib {
            fn open(x11: bool) -> Result<Self> {
                // SAFETY: assinaturas conforme os cabeçalhos do GTK 3 e do WebKitGTK 4.1;
                // as bibliotecas ficam abertas enquanto os ponteiros existirem.
                unsafe {
                    let web = Library::new("libwebkit2gtk-4.1.so.0").context(
                        tr!("WebKitGTK não encontrado: instale libwebkit2gtk-4.1-0 (Debian/Ubuntu), webkit2gtk4.1 (Fedora) ou webkit2gtk-4.1 (Arch)", "WebKitGTK not found: install libwebkit2gtk-4.1-0 (Debian/Ubuntu), webkit2gtk4.1 (Fedora) or webkit2gtk-4.1 (Arch)"))?;
                    let gtk = Library::new("libgtk-3.so.0").context(tr!("GTK 3 não encontrado", "GTK 3 not found"))?;
                    let layer = if x11 { None } else {
                        Some(Library::new("libgtk-layer-shell.so.0").context(
                            tr!("gtk-layer-shell não encontrado: instale libgtk-layer-shell0 (Debian/Ubuntu) ou gtk-layer-shell (Fedora/Arch)", "gtk-layer-shell not found: install libgtk-layer-shell0 (Debian/Ubuntu) or gtk-layer-shell (Fedora/Arch)"))?)
                    };
                    $(
                        // Símbolos do GLib e GDK são alcançados pelas dependências do GTK
                        let name = concat!(stringify!($name), "\0").as_bytes();
                        let $name = *web.get(name).or_else(|_| gtk.get(name))?;
                    )*
                    Ok(Self { $($name,)* layer, _libs: [web, gtk] })
                }
            }
        }
    };
}

lib_api! {
    gtk_init_check(*mut c_int, *mut *mut *mut c_char) -> c_int;
    gtk_main();
    gtk_main_quit();
    gtk_window_new(c_int) -> Ptr;
    gtk_window_set_type_hint(Ptr, c_int);
    gtk_window_set_decorated(Ptr, c_int);
    gtk_window_set_keep_below(Ptr, c_int);
    gtk_window_set_accept_focus(Ptr, c_int);
    gtk_window_set_default_size(Ptr, c_int, c_int);
    gtk_window_move(Ptr, c_int, c_int);
    gtk_window_stick(Ptr);
    gtk_container_add(Ptr, Ptr);
    gtk_widget_show_all(Ptr);
    gtk_widget_input_shape_combine_region(Ptr, Ptr);
    cairo_region_create() -> Ptr;
    cairo_region_destroy(Ptr);
    gdk_display_get_default() -> Ptr;
    gdk_display_get_monitor(Ptr, c_int) -> Ptr;
    gdk_set_allowed_backends(*const c_char);
    g_idle_add(unsafe extern "C" fn(Ptr) -> c_int, Ptr) -> c_uint;
    g_bytes_new(*const c_void, usize) -> Ptr;
    g_bytes_unref(Ptr);
    g_memory_input_stream_new_from_bytes(Ptr) -> Ptr;
    g_object_unref(Ptr);
    g_error_new_literal(c_uint, c_int, *const c_char) -> Ptr;
    g_error_free(Ptr);
    g_quark_from_static_string(*const c_char) -> c_uint;
    webkit_web_view_new() -> Ptr;
    webkit_web_view_get_context(Ptr) -> Ptr;
    webkit_web_view_get_settings(Ptr) -> Ptr;
    webkit_web_view_get_user_content_manager(Ptr) -> Ptr;
    webkit_web_view_load_uri(Ptr, *const c_char);
    webkit_web_view_evaluate_javascript(Ptr, *const c_char, isize, *const c_char, *const c_char, Ptr, Ptr, Ptr);
    webkit_user_script_new(*const c_char, c_int, c_int, *const *const c_char, *const *const c_char) -> Ptr;
    webkit_user_content_manager_add_script(Ptr, Ptr);
    webkit_settings_set_enable_webgl(Ptr, c_int);
    webkit_settings_set_media_playback_requires_user_gesture(Ptr, c_int);
    webkit_settings_set_enable_write_console_messages_to_stdout(Ptr, c_int);
    webkit_web_context_register_uri_scheme(Ptr, *const c_char, unsafe extern "C" fn(Ptr, Ptr), Ptr, Ptr);
    webkit_web_context_get_security_manager(Ptr) -> Ptr;
    webkit_security_manager_register_uri_scheme_as_secure(Ptr, *const c_char);
    webkit_security_manager_register_uri_scheme_as_cors_enabled(Ptr, *const c_char);
    webkit_uri_scheme_request_get_path(Ptr) -> *const c_char;
    webkit_uri_scheme_request_finish(Ptr, Ptr, i64, *const c_char);
    webkit_uri_scheme_request_finish_error(Ptr, Ptr);
}

/// Se a biblioteca está numa das pastas usuais. Um "não" não é definitivo.
fn installed(name: &CStr) -> bool {
    let dirs = ["/usr/lib", "/usr/lib64", "/usr/lib/x86_64-linux-gnu", "/usr/lib/aarch64-linux-gnu"];
    name.to_str().is_ok_and(|n| dirs.iter().any(|d| std::path::Path::new(d).join(n).is_file()))
}

impl Lib {
    fn check(x11: bool) -> Result<()> {
        // Abrir e fechar o GTK no daemon não é seguro; só confirma que os arquivos existem.
        // SAFETY: RTLD_LAZY sem resolver símbolos; a biblioteca fica aberta.
        unsafe {
            let mut names = vec![(c"libwebkit2gtk-4.1.so.0", tr!("WebKitGTK 4.1 (pacote libwebkit2gtk-4.1-0 no Debian/Ubuntu, webkit2gtk4.1 no Fedora, webkit2gtk-4.1 no Arch)", "WebKitGTK 4.1 (package libwebkit2gtk-4.1-0 on Debian/Ubuntu, webkit2gtk4.1 on Fedora, webkit2gtk-4.1 on Arch)"))];
            if !x11 {
                names.push((c"libgtk-layer-shell.so.0", tr!("gtk-layer-shell (pacote libgtk-layer-shell0 no Debian/Ubuntu)", "gtk-layer-shell (package libgtk-layer-shell0 on Debian/Ubuntu)")));
            }
            for (n, what) in names {
                if installed(n) {
                    continue; // carregar o WebKit no daemon ocuparia memória até ele encerrar
                }
                if libc::dlopen(n.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL | libc::RTLD_NODELETE).is_null() {
                    bail!(trf!("wallpapers web precisam de {what}", "web wallpapers need {what}"));
                }
            }
        }
        Ok(())
    }
}

pub fn check(place: &Place) -> Result<()> {
    Lib::check(place.x11)
}

struct Page {
    lib: Lib,
    view: Ptr,
    root: PathBuf,
}

static PAGE: std::sync::atomic::AtomicPtr<Page> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

fn page() -> &'static Page {
    // SAFETY: definido uma vez antes do laço do GTK e nunca liberado.
    unsafe { &*PAGE.load(std::sync::atomic::Ordering::Acquire) }
}

/// Ponto de entrada do processo auxiliar.
pub fn view(s: Setup) -> Result<()> {
    let lib = Lib::open(s.place.x11)?;
    // SAFETY: chamadas ao GTK só nesta thread, depois de gtk_init_check.
    unsafe {
        (lib.gdk_set_allowed_backends)(if s.place.x11 { c"x11" } else { c"wayland" }.as_ptr());
        if (lib.gtk_init_check)(std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
            bail!(tr!("o GTK não conseguiu abrir a sessão gráfica", "GTK could not open the graphical session"));
        }
        let win = (lib.gtk_window_new)(0);
        (lib.gtk_window_set_decorated)(win, 0);
        if s.place.x11 {
            const DESKTOP: c_int = 7;
            let [x, y, w, h] = s.place.rect;
            (lib.gtk_window_set_type_hint)(win, DESKTOP);
            (lib.gtk_window_set_keep_below)(win, 1);
            (lib.gtk_window_set_accept_focus)(win, 0);
            (lib.gtk_window_stick)(win);
            (lib.gtk_window_set_default_size)(win, w, h);
            (lib.gtk_window_move)(win, x, y);
        } else {
            layer_shell(&lib, win, &s.place)?;
        }
        let view = (lib.webkit_web_view_new)();
        let ctx = (lib.webkit_web_view_get_context)(view);
        let scheme = c"wallpaper".as_ptr();
        (lib.webkit_web_context_register_uri_scheme)(ctx, scheme, serve, std::ptr::null_mut(), std::ptr::null_mut());
        let sec = (lib.webkit_web_context_get_security_manager)(ctx);
        (lib.webkit_security_manager_register_uri_scheme_as_secure)(sec, scheme);
        (lib.webkit_security_manager_register_uri_scheme_as_cors_enabled)(sec, scheme);
        let set = (lib.webkit_web_view_get_settings)(view);
        (lib.webkit_settings_set_enable_webgl)(set, 1);
        (lib.webkit_settings_set_media_playback_requires_user_gesture)(set, 0);
        (lib.webkit_settings_set_enable_write_console_messages_to_stdout)(set, 1);

        let js = CString::new(PRELUDE.replace("FPS", &s.place.fps.to_string()).replace("PROPS", &s.props.to_string()))?;
        let script = (lib.webkit_user_script_new)(js.as_ptr(), 0, 0, std::ptr::null(), std::ptr::null());
        (lib.webkit_user_content_manager_add_script)((lib.webkit_web_view_get_user_content_manager)(view), script);

        (lib.gtk_container_add)(win, view);
        let url = CString::new(format!("wallpaper://local/{}", encode(&s.file)))?;
        let page = Box::into_raw(Box::new(Page { lib, view, root: s.root.canonicalize()? }));
        PAGE.store(page, std::sync::atomic::Ordering::Release);
        let lib = &(*page).lib;
        (lib.webkit_web_view_load_uri)(view, url.as_ptr());
        (lib.gtk_widget_show_all)(win);
        if s.place.click_through && !s.place.x11 {
            let empty = (lib.cairo_region_create)();
            (lib.gtk_widget_input_shape_combine_region)(win, empty);
            (lib.cairo_region_destroy)(empty);
        }
        std::thread::spawn(|| {
            // g_idle_add pode ser chamado de qualquer thread
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                let b = Box::into_raw(Box::new(line));
                (page_lib().g_idle_add)(on_message, b.cast());
            }
            (page_lib().g_idle_add)(on_close, std::ptr::null_mut()); // o daemon encerrou
        });
        (lib.gtk_main)();
    }
    Ok(())
}

fn page_lib() -> &'static Lib {
    &page().lib
}

unsafe fn layer_shell(lib: &Lib, win: Ptr, place: &Place) -> Result<()> {
    let l = lib.layer.as_ref().context(tr!("gtk-layer-shell ausente", "gtk-layer-shell missing"))?;
    let init: libloading::Symbol<unsafe extern "C" fn(Ptr)> = l.get(b"gtk_layer_init_for_window\0")?;
    let int2: libloading::Symbol<unsafe extern "C" fn(Ptr, c_int)> = l.get(b"gtk_layer_set_layer\0")?;
    let zone: libloading::Symbol<unsafe extern "C" fn(Ptr, c_int)> = l.get(b"gtk_layer_set_exclusive_zone\0")?;
    let anchor: libloading::Symbol<unsafe extern "C" fn(Ptr, c_int, c_int)> = l.get(b"gtk_layer_set_anchor\0")?;
    let monitor: libloading::Symbol<unsafe extern "C" fn(Ptr, Ptr)> = l.get(b"gtk_layer_set_monitor\0")?;
    let name: libloading::Symbol<unsafe extern "C" fn(Ptr, *const c_char)> = l.get(b"gtk_layer_set_namespace\0")?;
    init(win);
    name(win, crate::desktop::namespace().as_ptr());
    int2(win, place.bottom as c_int);
    zone(win, -1);
    for edge in 0..4 {
        anchor(win, edge, 1);
    }
    let m = (lib.gdk_display_get_monitor)((lib.gdk_display_get_default)(), place.order as c_int);
    if !m.is_null() {
        monitor(win, m);
    }
    Ok(())
}

unsafe extern "C" fn on_message(data: Ptr) -> c_int {
    let line = *Box::from_raw(data as *mut String);
    // Só repassa JSON válido; o texto vira argumento, nunca código.
    if let Some(js) = serde_json::from_str::<Value>(&line).ok().and_then(|v| CString::new(format!("window.__vivaz && __vivaz({v})")).ok()) {
        let n = std::ptr::null();
        let z = std::ptr::null_mut();
        (page().lib.webkit_web_view_evaluate_javascript)(page().view, js.as_ptr(), -1, n, n, z, z, z);
    }
    0
}

unsafe extern "C" fn on_close(_: Ptr) -> c_int {
    (page().lib.gtk_main_quit)();
    0
}

unsafe extern "C" fn serve(req: Ptr, _: Ptr) {
    let (page, lib) = (page(), &page().lib);
    let path = (lib.webkit_uri_scheme_request_get_path)(req);
    let path = if path.is_null() { String::new() } else { CStr::from_ptr(path).to_string_lossy().into_owned() };
    match locate(&page.root, &path).and_then(|p| Some((std::fs::read(&p).ok()?, CString::new(mime(&p)).ok()?))) {
        Some((data, mime)) => {
            let bytes = (lib.g_bytes_new)(data.as_ptr().cast(), data.len());
            let stream = (lib.g_memory_input_stream_new_from_bytes)(bytes);
            (lib.webkit_uri_scheme_request_finish)(req, stream, data.len() as i64, mime.as_ptr());
            (lib.g_object_unref)(stream);
            (lib.g_bytes_unref)(bytes);
        }
        None => {
            let q = (lib.g_quark_from_static_string)(c"vivaz".as_ptr());
            let e = (lib.g_error_new_literal)(q, 404, c"arquivo ausente".as_ptr());
            (lib.webkit_uri_scheme_request_finish_error)(req, e);
            (lib.g_error_free)(e);
        }
    }
}

