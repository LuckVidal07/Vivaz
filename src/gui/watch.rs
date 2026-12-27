//! Percebe quando a Steam (ou o usuário) põe ou tira wallpapers das pastas da Biblioteca.

use crate::{config::Config, library, manifest::Wallpaper};
use eframe::egui;
use std::{
    sync::mpsc::{channel, Receiver},
    time::Duration,
};

const PERIOD: Duration = Duration::from_secs(2);

pub struct Watch(Receiver<Vec<Wallpaper>>);

impl Watch {
    pub fn start(ctx: egui::Context, cfg: &Config) -> Self {
        let (tx, rx) = channel();
        let mut shown = library::fingerprint(cfg);
        std::thread::spawn(move || {
            let mut last = shown;
            loop {
                std::thread::sleep(PERIOD);
                // As pastas podem ter mudado nos Ajustes
                let Ok(cfg) = Config::load() else { continue };
                let now = library::fingerprint(&cfg);
                // Espera duas leituras iguais: a Steam pode estar no meio da cópia
                if now == last && now != shown {
                    shown = now;
                    if tx.send(library::scan(&cfg)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
                last = now;
            }
        });
        Self(rx)
    }

    /// A Biblioteca nova, se algo mudou.
    pub fn poll(&self) -> Option<Vec<Wallpaper>> {
        self.0.try_iter().last()
    }
}
