//! Configuração persistente em `~/.config/vivaz/config.toml`.

use crate::lang::trf;
use crate::manifest::PropValue;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    // Preenche a tela, cortando o excesso
    #[default]
    Cover,
    // Mostra tudo, com bordas pretas
    Contain,
    // Estica até preencher
    Stretch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layer {
    #[default]
    Background,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum X11Mode {
    /// Janela fora do controle do gerenciador, no fundo da pilha
    #[default]
    Override,
    /// Janela do tipo "desktop", gerenciada
    Desktop,
}

/// Visual da janela
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Vivaz,
    Retro,
    Grafite,
    Claro,
    Noite,
    Neon,
}

/// Idioma da janela, do menu da bandeja e da linha de comando
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    // O do sistema: português, se for o dele; senão, inglês
    #[default]
    Auto,
    Pt,
    En,
}

/// Ícone do aplicativo no menu e na barra de tarefas
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppIcon {
    #[default]
    Vivaz,
    Retro,
    Grafite,
    Claro,
    Noite,
    Neon,
}

/// Ajustes gerais, editáveis pela interface e pela CLI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Taxa das cenas; vídeos seguem a do próprio arquivo
    pub fps: u32,
    pub volume: u8,
    pub muted: bool,
    pub fit: Fit,
    /// Resolução interna dos shaders (1.0 = nativa)
    pub render_scale: f32,
    /// Amostras por pixel nas bordas das cenas (MSAA): 0, 2, 4 ou 8
    pub msaa: u8,
    pub pause_on_fullscreen: bool,
    pub pause_on_battery: bool,
    /// Captura o som do sistema para wallpapers que reagem a áudio
    pub audio_reactive: bool,
    /// Ícone na bandeja do sistema
    pub tray: bool,
    pub hwdec: String,
    pub layer: Layer,
    /// No Wayland, deixa o mouse passar para a área de trabalho que fica atrás (menus e ícones do KDE).
    /// O wallpaper deixa de receber os cliques; a posição, só no KDE continua chegando
    pub click_through: bool,
    pub x11_mode: X11Mode,
    pub theme: Theme,
    pub icon: AppIcon,
    pub language: Language,
    pub library: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fps: 30,
            volume: 50,
            muted: true,
            fit: Fit::Cover,
            render_scale: 1.0,
            msaa: 2,
            pause_on_fullscreen: true,
            pause_on_battery: false,
            audio_reactive: true,
            tray: true,
            hwdec: "auto-safe".into(),
            layer: Layer::Background,
            click_through: crate::desktop::in_kde(),
            x11_mode: X11Mode::Override,
            theme: Theme::Vivaz,
            icon: AppIcon::Vivaz,
            language: Language::Auto,
            library: Vec::new(),
        }
    }
}

impl Settings {
    /// Camada pedida. No KDE, a área de trabalho do Plasma ocupa a de fundo e cobre o wallpaper: ele fica logo
    /// acima dela até o Plasma ficar transparente (`backend/plasma.rs`).
    #[cfg(unix)]
    pub fn effective_layer(&self) -> Layer {
        if crate::desktop::in_kde() { Layer::Bottom } else { self.layer }
    }

    /// Traz valores editados à mão para faixas seguras.
    pub fn sanitize(&mut self) {
        self.fps = self.fps.clamp(1, 360);
        self.volume = self.volume.min(100);
        self.msaa = match self.msaa {
            0 | 1 => 0,
            2 | 3 => 2,
            4..=7 => 4,
            _ => 8,
        };
        self.render_scale = if self.render_scale.is_finite() {
            self.render_scale.clamp(0.1, 1.0)
        } else {
            1.0
        };
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Playlist {
    pub enabled: bool,
    pub interval_minutes: u32,
    pub shuffle: bool,
    pub items: Vec<PathBuf>,
}

impl Default for Playlist {
    fn default() -> Self {
        Self { enabled: false, interval_minutes: 30, shuffle: false, items: Vec::new() }
    }
}

pub type Props = BTreeMap<String, PropValue>;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// 0 = antes de seguir a taxa de quadros do Wallpaper Engine; 1 = antes do antisserrilhado
    #[serde(default)]
    pub version: u32,
    /// Wallpaper dos monitores sem escolha própria
    pub wallpaper: Option<PathBuf>,
    pub settings: Settings,
    pub playlist: Playlist,
    /// Escolha por nome de monitor (ex.: "DP-1")
    pub outputs: BTreeMap<String, PathBuf>,
    /// Propriedades alteradas pelo usuário, por wallpaper
    pub properties: BTreeMap<String, Props>,
}

impl Config {
    pub fn path() -> PathBuf {
        crate::paths::config().join("config.toml")
    }

    pub fn load() -> Result<Self> {
        let cfg = Self::load_from(&Self::path())?;
        crate::lang::set(cfg.settings.language);
        Ok(cfg)
    }

    fn load_from(path: &Path) -> Result<Self> {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut c = Self { version: 2, ..Self::default() };
                c.settings.fps = crate::library::engine_fps().unwrap_or(c.settings.fps);
                c.settings.msaa = crate::library::engine_msaa().unwrap_or(c.settings.msaa);
                c.settings.sanitize();
                return Ok(c);
            }
            Err(e) => return Err(e).with_context(|| trf!("lendo {}", "reading {}", path.display())),
        };
        let mut cfg: Self =
            toml::from_str(&text).with_context(|| trf!("configuração inválida em {}", "invalid configuration in {}", path.display()))?;
        if cfg.version < 2 {
            cfg.settings.msaa = crate::library::engine_msaa().unwrap_or(cfg.settings.msaa);
        }
        if cfg.version == 0 {
            // 60 era o padrão de fábrica, não uma escolha
            if cfg.settings.fps == 60 {
                cfg.settings.fps = crate::library::engine_fps().unwrap_or(30);
            }
        }
        cfg.version = 2;
        cfg.settings.sanitize();
        Ok(cfg)
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&Self::path())
    }

    /// Grava num temporário e renomeia, para nunca deixar um arquivo pela metade.
    fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, toml::to_string_pretty(self)?)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn props_for(&self, wallpaper: &Path) -> Props {
        self.properties.get(&*wallpaper.to_string_lossy()).cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut c = Config { wallpaper: Some("/tmp/a b".into()), ..Default::default() };
        c.outputs.insert("DP-1".into(), "/x/y.mp4".into());
        c.properties
            .entry("/tmp/a b".into())
            .or_default()
            .insert("cor".into(), PropValue::Text("#ff0000".into()));
        let path = std::env::temp_dir().join(format!("vivaz-test-{}.toml", std::process::id()));
        c.save_to(&path).unwrap();
        let d = Config::load_from(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(d.wallpaper, c.wallpaper);
        assert_eq!(d.outputs, c.outputs);
        assert_eq!(d.properties, c.properties);
        assert_eq!(d.settings, c.settings);
    }

    #[test]
    fn partial_file_uses_defaults_and_clamps() {
        let mut c: Config = toml::from_str("[settings]\nfps = 0\nrender_scale = 9.0").unwrap();
        c.settings.sanitize();
        assert_eq!(c.settings.fps, 1);
        assert_eq!(c.settings.render_scale, 1.0);
        assert!(c.settings.pause_on_fullscreen);
    }
}
