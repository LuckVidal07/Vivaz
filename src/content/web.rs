//! Wallpapers em HTML.
//!
//! A página roda em outro processo, numa janela própria do WebKitGTK ou do WebView2 sobre a nossa superfície:
//! uma página pesada ou com falha não derruba os outros monitores. Ela só enxerga a pasta do
//! wallpaper, por um esquema de URL próprio, e nunca os demais arquivos do usuário.

use crate::lang::{tr, trf};
use super::{we::export_props, Content, Frame};
use crate::{
    audio::Audio,
    config::Props,
    gfx::Painter,
    manifest::{PropKind, Wallpaper},
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{sync_channel, SyncSender, TrySendError},
    time::{Duration, Instant},
};

#[cfg(unix)]
mod gtk;
#[cfg(unix)]
use gtk as host;
#[cfg(windows)]
mod webview2;
#[cfg(windows)]
use webview2 as host;

/// As páginas esperam cerca de 30 amostras de áudio por segundo.
const AUDIO_PERIOD: Duration = Duration::from_millis(33);

/// Onde a janela deve aparecer.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Place {
    pub order: usize,
    pub rect: [i32; 4],
    pub x11: bool,
    pub bottom: bool,
    /// O mouse passa direto para o que está atrás
    pub click_through: bool,
    pub fps: u32,
}

#[derive(Serialize, Deserialize)]
struct Setup {
    root: PathBuf,
    file: String,
    place: Place,
    props: Value,
}

pub struct Web {
    child: Child,
    /// Mensagens para a página; uma thread as escreve, para o motor nunca esperar por ela
    out: Option<SyncSender<String>>,
    wallpaper: Wallpaper,
    shown: bool,
    paused: bool,
    failed: bool,
    /// A janela da página não recebe o mouse, então a posição vai por mensagem
    send_mouse: bool,
    last_audio: Instant,
}

/// Formato de `applyUserProperties`: cada propriedade é um objeto com `value`.
fn page_props(w: &Wallpaper, p: &Props) -> Value {
    let mut out = Map::new();
    for (k, v) in export_props(p) {
        let kind = match w.manifest.properties.get(&k).map(|d| &d.kind) {
            Some(PropKind::Float { .. }) => "slider",
            Some(PropKind::Bool { .. }) => "bool",
            Some(PropKind::Color { .. }) => "color",
            Some(PropKind::Choice { .. }) => "combo",
            _ => "textinput",
        };
        out.insert(k, json!({"value": v, "type": kind}));
    }
    Value::Object(out)
}

impl Web {
    pub fn new(w: &Wallpaper, props: &Props, place: Option<&Place>) -> Result<Self> {
        let place = place.context(tr!("wallpapers web não podem ser renderizados para arquivo", "web wallpapers cannot be rendered to a file"))?.clone();
        let file = w.main_file()?;
        let rel = file.strip_prefix(&w.root)?.to_string_lossy().into_owned();
        host::check(&place)?;
        // No Windows os ícones ficam por cima; no KDE, o mouse atravessa a página
        let send_mouse = cfg!(windows) || (place.click_through && !place.x11 && crate::desktop::in_kde());
        let setup = Setup { root: w.root.clone(), file: rel, place, props: page_props(w, props) };
        let mut child = Command::new(std::env::current_exe()?)
            .arg("web-view")
            .arg(serde_json::to_string(&setup)?)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let mut stdin = child.stdin.take().context(tr!("processo da página sem entrada", "page process has no input"))?;
        let (out, rx) = sync_channel::<String>(16);
        std::thread::spawn(move || {
            for line in rx {
                if stdin.write_all(line.as_bytes()).is_err() {
                    return;
                }
            }
        });
        Ok(Self { child, out: Some(out), wallpaper: w.clone(), shown: false, paused: false, failed: false, send_mouse, last_audio: Instant::now() })
    }

    fn send(&mut self, v: Value) {
        // Com a fila cheia, descarta; o próximo dado de áudio substitui este.
        if let Some(Err(TrySendError::Disconnected(_))) = self.out.as_ref().map(|o| o.try_send(format!("{v}\n"))) {
            self.out = None;
        }
    }
}

impl Content for Web {
    fn pending(&self) -> bool {
        !self.shown
    }

    fn wants_audio(&self) -> bool {
        self.out.is_some() && !self.paused
    }

    fn draw(&mut self, p: &Painter, f: &Frame) -> Result<()> {
        p.begin(f.fbo, f.size[0], f.size[1]);
        p.clear();
        self.shown = true;
        Ok(())
    }

    fn own_window(&self) -> Option<Duration> {
        self.out.as_ref().map(|_| AUDIO_PERIOD)
    }

    fn tick(&mut self, audio: &Audio, pointer: [f32; 2], pressed: bool) {
        if self.last_audio.elapsed() < AUDIO_PERIOD * 9 / 10 {
            return;
        }
        self.last_audio = Instant::now();
        let mut env = [0f32; 64];
            for (i, b) in env.iter_mut().enumerate() {
                let edge = |i: usize| (1.0 + 500.0 * (i as f32 / 64.0).powf(2.2)) as usize;
                let (a, z) = (edge(i), edge(i + 1).max(edge(i) + 1));
                *b = audio.spectrum[a..z].iter().copied().fold(0.0, f32::max);
            }
            let v: Vec<f32> = env.iter().chain(&env).map(|v| (v * 1000.0).round() / 1000.0).collect();
            let mut m = json!({ "audio": v });
        if self.send_mouse {
            m["mouse"] = json!([pointer[0], pointer[1], pressed]);
        }
        self.send(m);
    }

    fn set_props(&mut self, props: &Props) -> Result<()> {
        let v = page_props(&self.wallpaper, props);
        self.send(json!({ "props": v }));
        Ok(())
    }

    fn set_fps(&mut self, fps: u32) {
        self.send(json!({ "fps": fps }));
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        self.send(json!({ "paused": paused }));
    }

    fn failure(&mut self) -> Option<String> {
        if self.failed {
            return None;
        }
        let status = self.child.try_wait().ok()??;
        self.failed = true;
        self.out = None;
        Some(trf!("a página web encerrou ({status}); veja {}", "the web page quit ({status}); see {}", crate::ipc::log_path().display()))
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        self.out = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Ponto de entrada do processo auxiliar.
pub fn view(config: &str) -> Result<()> {
    host::view(serde_json::from_str(config)?)
}

const PRELUDE: &str = r#"(() => {
  let audio = null, paused = false, props = PROPS, fps = FPS;
  // Animações seguem o limite de quadros, não a frequência do monitor
  const raf = window.requestAnimationFrame.bind(window);
  let queue = new Map(), running = queue, count = 0, last = 0, armed = false;
  const pump = t => {
    armed = false;
    if (paused) return;
    const gap = 1000 / fps;
    if (t - last < gap - 3) return arm();
    last = t - last > gap * 2 ? t : last + gap;
    running = queue; queue = new Map();
    for (const [id, f] of running) if (running.delete(id)) try { f(t); } catch (e) { reportError(e); }
  };
  const arm = () => {
    if (armed || paused || !queue.size) return;
    armed = true;
    const rest = last + 1000 / fps - performance.now() - 5;
    if (rest > 4) setTimeout(() => raf(pump), rest); else raf(pump);
  };
  window.requestAnimationFrame = f => { queue.set(++count, f); arm(); return count; };
  window.cancelAnimationFrame = id => { queue.delete(id); running.delete(id); };
  const general = () => { const l = window.wallpaperPropertyListener; try { l && l.applyGeneralProperties && l.applyGeneralProperties({ fps }); } catch (e) { console.error(e); } };
  window.wallpaperRegisterAudioListener = f => { audio = f; };
  for (const n of ['Status', 'Properties', 'Thumbnail', 'Playback', 'Timeline']) window[`wallpaperRegisterMedia${n}Listener`] = () => {};
  window.wallpaperRequestRandomFileForProperty = () => {};
  const apply = p => { const l = window.wallpaperPropertyListener; try { l && l.applyUserProperties && l.applyUserProperties(p); } catch (e) { console.error(e); } };
  window.addEventListener('load', () => {
    general();
    apply(props);
  });
  let px = -1, py = -1, down = false;
  const move = (x, y, d) => {
    const t = document.elementFromPoint(x, y) || document.body; if (!t) return;
    const fire = (C, n, b) => t.dispatchEvent(new C(n, { bubbles: true, cancelable: true, view: window, clientX: x, clientY: y, screenX: x, screenY: y, button: 0, buttons: b, pointerId: 1, isPrimary: true, pointerType: 'mouse' }));
    if (x !== px || y !== py) { fire(PointerEvent, 'pointermove', +d); fire(MouseEvent, 'mousemove', +d); }
    if (d && !down) { fire(PointerEvent, 'pointerdown', 1); fire(MouseEvent, 'mousedown', 1); }
    if (!d && down) { fire(PointerEvent, 'pointerup', 0); fire(MouseEvent, 'mouseup', 0); fire(MouseEvent, 'click', 0); }
    px = x; py = y; down = d;
  };
  Object.defineProperty(window, '__vivaz', { value: m => {
    if (m.mouse) move(m.mouse[0] * innerWidth, m.mouse[1] * innerHeight, m.mouse[2]);
    if (m.audio) { if (audio && !paused) audio(m.audio); }
    if (m.props) { props = m.props; apply(props); }
    if (m.fps && m.fps !== fps) { fps = m.fps; general(); }
    if ('paused' in m && m.paused !== paused) {
      paused = m.paused;
      const l = window.wallpaperPropertyListener;
      if (l && l.setPaused) l.setPaused(paused);
      for (const v of document.querySelectorAll('video,audio')) {
        if (paused) { v.__tocava = !v.paused; v.pause(); } else if (v.__tocava) v.play();
      }
      if (!paused) arm();
    }
  } });
})();"#;

fn encode(path: &str) -> String {
    path.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'.' | b'-' | b'_' | b'~' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten();
        match hex.and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()) {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Arquivo pedido pela página, se estiver dentro da pasta do wallpaper.
fn locate(root: &Path, url_path: &str) -> Option<PathBuf> {
    let rel = decode(url_path);
    let rel = Path::new(rel.trim_start_matches(['/', '\\']));
    if !crate::manifest::inside(rel) {
        return None;
    }
    let p = dunce::canonicalize(root.join(rel)).ok()?;
    (p.starts_with(root) && p.is_file()).then_some(p)
}

fn mime(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html",
        "js" | "mjs" => "text/javascript",
        "css" => "text/css",
        "json" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "txt" | "frag" | "vert" | "glsl" => "text/plain",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_cannot_leave_its_folder() {
        let d = std::env::temp_dir().join(format!("vivaz-web-{}", std::process::id()));
        std::fs::create_dir_all(d.join("a b")).unwrap();
        std::fs::write(d.join("a b/é.js"), "x").unwrap();
        let root = dunce::canonicalize(&d).unwrap();
        assert!(locate(&root, &format!("/{}", encode("a b/é.js"))).is_some());
        assert!(locate(&root, "/../../etc/passwd").is_none());
        assert!(locate(&root, "/%2e%2e/%2e%2e/etc/passwd").is_none());
        assert!(locate(&root, "//etc/passwd").is_none());
        std::fs::remove_dir_all(d).unwrap();
    }
}
