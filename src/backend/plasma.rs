//! Ícones da área de trabalho no KDE. O Plasma desenha o fundo e os ícones na mesma janela, opaca: na frente
//! do Vivaz ela o esconde, e atrás os ícones somem. Um plugin de papel de parede vazio a deixa transparente,
//! e o Vivaz pode ficar atrás dela. Ao encerrar, volta o fundo que o usuário tinha.

use anyhow::{bail, Context, Result};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc,
    },
    thread::JoinHandle,
    time::Duration,
};
use zbus::{
    blocking::{connection::Builder, fdo::DBusProxy, Connection, Proxy},
    names::BusName,
};

const ID: &str = "io.github.vivaz.wallpaper";
const FILES: [(&str, &str); 2] =
    [("metadata.json", include_str!("plasma/metadata.json")), ("contents/ui/main.qml", include_str!("plasma/main.qml"))];

/// O fundo anterior fica guardado na própria configuração do Plasma. O plugin é para o Plasma 6.
const APPLY: &str = r#"
if (parseInt(applicationVersion) >= 6) for (const d of desktops()) {
    if (d.wallpaperPlugin !== "@ID@") {
        d.currentConfigGroup = ["Wallpaper", "@ID@", "General"];
        d.writeConfig("Anterior", d.wallpaperPlugin);
        d.wallpaperPlugin = "@ID@";
    }
    print("ok ");
}"#;
const RESTORE: &str = r#"
for (const d of desktops()) if (d.wallpaperPlugin === "@ID@") {
    d.currentConfigGroup = ["Wallpaper", "@ID@", "General"];
    d.wallpaperPlugin = d.readConfig("Anterior", "org.kde.image") || "org.kde.image";
}"#;

const RETRY: Duration = Duration::from_secs(1);
/// Ao entrar na sessão, o Plasma pode demorar a abrir
const TRIES: u32 = 120;
/// Depois de ligar um monitor, o Plasma leva um tempo para criar a área de trabalho dele
const NEW_MONITOR: Duration = Duration::from_secs(3);

pub struct Desktop {
    ready: Arc<AtomicBool>,
    /// Pede para conferir de novo; fechado para encerrar a thread
    orders: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Desktop {
    pub fn new() -> Self {
        let ready = Arc::new(AtomicBool::new(false));
        let (orders, inbox) = mpsc::channel();
        let flag = ready.clone();
        let thread = std::thread::spawn(move || {
            if let Err(e) = serve(&flag, inbox) {
                log::warn!("ícones da área de trabalho: {e:#}");
            }
        });
        Self { ready, orders: Some(orders), thread: Some(thread) }
    }

    /// Se a área de trabalho já deixa ver o que está atrás dela.
    pub fn ready(&self) -> bool {
        self.ready.load(Ordering::Relaxed)
    }

    /// Prepara as áreas de trabalho novas e as que passaram a usar outro fundo.
    pub fn check(&self) {
        if let Some(o) = &self.orders {
            let _ = o.send(());
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.orders = None;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn serve(ready: &AtomicBool, inbox: mpsc::Receiver<()>) -> Result<()> {
    install()?;
    // Um Plasma travado não pode impedir o Vivaz de encerrar
    let c = Builder::session()?.method_timeout(Duration::from_secs(5)).build()?;
    let mut tries = 0;
    let mut wait = Duration::ZERO;
    loop {
        match inbox.recv_timeout(wait) {
            // Já, para o wallpaper recém-escolhido, e depois, para o monitor recém-ligado
            Ok(()) => {
                tries = 0;
                wait = NEW_MONITOR;
            }
            Err(RecvTimeoutError::Timeout) => wait = Duration::MAX,
            Err(RecvTimeoutError::Disconnected) => break,
        }
        match apply(&c) {
            Ok(()) => ready.store(true, Ordering::Relaxed),
            Err(e) if tries == TRIES => log::warn!("ícones da área de trabalho: {e:#}"),
            Err(_) => {
                tries += 1;
                wait = RETRY;
            }
        }
    }
    if ready.load(Ordering::Relaxed) { run(&c, RESTORE).map(drop) } else { Ok(()) }
}

fn install() -> Result<()> {
    let root = dirs::data_dir().context("sem pasta de dados")?.join("plasma/wallpapers").join(ID);
    for (name, text) in FILES {
        let file = root.join(name);
        if std::fs::read_to_string(&file).ok().as_deref() != Some(text) {
            std::fs::create_dir_all(file.parent().context("sem pasta")?)?;
            std::fs::write(&file, text)?;
        }
    }
    Ok(())
}

fn apply(c: &Connection) -> Result<()> {
    if !run(c, APPLY)?.contains("ok") {
        bail!("o Plasma não tem uma área de trabalho compatível");
    }
    Ok(())
}

/// Roda um script no Plasma, sem abri-lo se estiver fechado.
fn run(c: &Connection, script: &str) -> Result<String> {
    const NAME: &str = "org.kde.plasmashell";
    if !DBusProxy::new(c)?.name_has_owner(BusName::try_from(NAME)?)? {
        bail!("o Plasma não está aberto");
    }
    Ok(Proxy::new(c, NAME, "/PlasmaShell", "org.kde.PlasmaShell")?.call("evaluateScript", &(script.replace("@ID@", ID),))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_id_matches_metadata() {
        let m: serde_json::Value = serde_json::from_str(FILES[0].1).unwrap();
        assert_eq!(m["KPlugin"]["Id"], ID);
    }
}
