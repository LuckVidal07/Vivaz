//! Posição do mouse no KDE. O wallpaper deixa os cliques para a área de trabalho do Plasma e, sem recebê-los,
//! também não sabe onde o mouse está. Um pequeno script no KWin avisa quando ele se move.

use crate::paths;
use anyhow::{Context, Result};
use std::{
    collections::HashMap,
    sync::{mpsc, Arc, Mutex},
    thread::JoinHandle,
};
use zbus::{
    blocking::{connection::Builder, Connection, Proxy},
    interface,
};

const PATH: &str = "/Ponteiro";
const PLUGIN: &str = "vivaz-ponteiro";

/// Junta os movimentos, para não mandar centenas de mensagens por segundo; com o mouse parado, nada roda.
const SCRIPT: &str = r#"
const timer = new QTimer();
timer.singleShot = true;
timer.interval = 16;
function send() {
    const p = workspace.cursorPos, s = workspace.screenAt(p);
    if (!s) return;
    const g = s.geometry;
    callDBus("@DESTINO@", "/Ponteiro", "io.github.vivaz.Ponteiro", "Mover",
        ((p.x - g.x) / g.width) + " " + ((p.y - g.y) / g.height) + " " + s.name);
}
timer.timeout.connect(send);
workspace.cursorPosChanged.connect(() => { if (!timer.active) timer.start(); });
send();
"#;

type Positions = Arc<Mutex<HashMap<String, [f32; 2]>>>;

struct Receiver(Positions);

#[interface(name = "io.github.vivaz.Ponteiro")]
impl Receiver {
    fn mover(&self, text: &str) {
        if let Some((output, at)) = parse(text) {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(output, at);
        }
    }
}

/// "x y monitor", com x e y de 0 a 1
fn parse(text: &str) -> Option<(String, [f32; 2])> {
    let mut parts = text.splitn(3, ' ');
    let mut number = || parts.next()?.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0));
    let at = [number()?, number()?];
    Some((parts.next()?.to_owned(), at))
}

pub struct Pointer {
    positions: Positions,
    on: bool,
    /// Fechado para encerrar a thread
    orders: Option<mpsc::Sender<bool>>,
    thread: Option<JoinHandle<()>>,
}

impl Pointer {
    pub fn new() -> Self {
        let positions = Positions::default();
        let (orders, inbox) = mpsc::channel();
        let shared = positions.clone();
        let thread = std::thread::spawn(move || {
            if let Err(e) = serve(shared, inbox) {
                log::warn!("ponteiro: {e:#}");
            }
        });
        Self { positions, on: false, orders: Some(orders), thread: Some(thread) }
    }

    /// Liga só enquanto o wallpaper está à vista.
    pub fn follow(&mut self, on: bool) {
        if self.on != on {
            self.on = on;
            if let Some(o) = &self.orders {
                let _ = o.send(on);
            }
        }
    }

    pub fn at(&self, output: &str) -> Option<[f32; 2]> {
        self.positions.lock().unwrap_or_else(|e| e.into_inner()).get(output).copied()
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        self.orders = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn serve(positions: Positions, inbox: mpsc::Receiver<bool>) -> Result<()> {
    let c = Builder::session()?.serve_at(PATH, Receiver(positions))?.build()?;
    // Sobra de um encerramento forçado
    unload(&c)?;
    let mut loaded = false;
    while let Ok(mut on) = inbox.recv() {
        while let Ok(last) = inbox.try_recv() {
            on = last;
        }
        if on != loaded {
            if on { load(&c)? } else { unload(&c)? }
            loaded = on;
        }
    }
    if loaded { unload(&c) } else { Ok(()) }
}

fn scripting(c: &Connection) -> zbus::Result<Proxy<'_>> {
    Proxy::new(c, "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting")
}

fn load(c: &Connection) -> Result<()> {
    let name = c.unique_name().context("sem nome no barramento")?;
    let file = paths::cache().join("ponteiro.js");
    std::fs::create_dir_all(paths::cache())?;
    std::fs::write(&file, SCRIPT.replace("@DESTINO@", name))?;
    let id: i32 = scripting(c)?.call("loadScript", &(file.to_string_lossy().as_ref(), PLUGIN))?;
    anyhow::ensure!(id >= 0, "o KWin recusou o script");
    Proxy::new(c, "org.kde.KWin", format!("/Scripting/Script{id}"), "org.kde.kwin.Script")?.call::<_, _, ()>("run", &())?;
    Ok(())
}

fn unload(c: &Connection) -> Result<()> {
    scripting(c)?.call::<_, _, bool>("unloadScript", &(PLUGIN,))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn reads_position() {
        assert_eq!(parse("0.5 1 DP-2"), Some(("DP-2".into(), [0.5, 1.0])));
        assert_eq!(parse("1.2 -3e-7 Tela 1"), Some(("Tela 1".into(), [1.0, 0.0])));
        assert_eq!(parse("NaN 0 DP-2"), None);
        assert_eq!(parse("0.5"), None);
    }
}
