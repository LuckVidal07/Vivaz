//! Ícone do aplicativo, à escolha.

use crate::{config::AppIcon, lang::Pair};
use anyhow::Result;
use eframe::egui;
use image::{imageops::FilterType, RgbaImage};

pub const ALL: [(AppIcon, Pair); 6] = [
    (AppIcon::Vivaz, ["Original", "Original"]),
    (AppIcon::Retro, ["Retrô", "Retro"]),
    (AppIcon::Grafite, ["Grafite", "Graphite"]),
    (AppIcon::Claro, ["Claro", "Light"]),
    (AppIcon::Noite, ["Meia-noite", "Midnight"]),
    (AppIcon::Neon, ["Neon", "Neon"]),
];

fn png(i: AppIcon) -> &'static [u8] {
    match i {
        AppIcon::Vivaz => include_bytes!("../../icones/vivaz-256.png"),
        AppIcon::Retro => include_bytes!("../../icones/temas/retro.png"),
        AppIcon::Grafite => include_bytes!("../../icones/temas/grafite.png"),
        AppIcon::Claro => include_bytes!("../../icones/temas/claro.png"),
        AppIcon::Noite => include_bytes!("../../icones/temas/noite.png"),
        AppIcon::Neon => include_bytes!("../../icones/temas/neon.png"),
    }
}

pub fn draw(i: AppIcon, size: u32) -> Result<RgbaImage> {
    Ok(image::imageops::resize(&image::load_from_memory(png(i))?.into_rgba8(), size, size, FilterType::Lanczos3))
}

/// Para a barra de título e, no X11 e no Windows, a barra de tarefas.
pub fn window(i: AppIcon) -> egui::IconData {
    draw(i, 128).map(|i| egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() }).unwrap_or_default()
}

/// Marca o atalho criado aqui, que pode ser apagado ao voltar ao ícone original.
#[cfg(unix)]
const MARK: &str = "X-Vivaz-Icone=true";

/// No Linux, o menu e a barra de tarefas usam o ícone do atalho do programa. O escolhido vai num atalho do
/// usuário, que vale no lugar do instalado; com outro nome, o KDE o troca na hora em vez de usar o da memória.
#[cfg(unix)]
pub fn install(i: AppIcon) -> Result<()> {
    use anyhow::Context;
    let data = dirs::data_dir().context(crate::lang::tr!("pasta de dados do usuário", "user data folder"))?;
    let dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let packaged = dirs.split(':').find_map(|d| std::fs::read_to_string(std::path::Path::new(d).join(SHORTCUT)).ok());
    if write(&data, packaged.as_deref(), i)? {
        // Só existe no KDE; os demais percebem a mudança sozinhos
        std::thread::spawn(|| std::process::Command::new("kbuildsycoca6").stderr(std::process::Stdio::null()).status());
    }
    Ok(())
}

#[cfg(unix)]
const SHORTCUT: &str = "applications/vivaz.desktop";

/// Grava os ícones e o atalho em `data`; devolve se o atalho mudou.
#[cfg(unix)]
fn write(data: &std::path::Path, packaged: Option<&str>, i: AppIcon) -> Result<bool> {
    use std::fs;
    let file = data.join(SHORTCUT);
    let old = fs::read_to_string(&file).ok();
    // Um atalho que o usuário instalou por conta própria só tem o ícone trocado
    let own = old.as_deref().filter(|t| !t.contains(MARK));
    let icon = |size: u32, name: &str| data.join(format!("icons/hicolor/{size}x{size}/apps/{name}.png"));
    let name = match i {
        AppIcon::Vivaz => "vivaz".to_owned(),
        i => format!("vivaz-{}", format!("{i:?}").to_lowercase()),
    };
    if i != AppIcon::Vivaz {
        for size in SIZES {
            let file = icon(size, &name);
            if !file.is_file() {
                fs::create_dir_all(file.parent().unwrap())?;
                draw(i, size)?.save(&file)?;
            }
        }
    }
    if i == AppIcon::Vivaz && own.is_none() {
        if old.is_some() {
            fs::remove_file(&file)?;
        }
        return Ok(old.is_some());
    }
    let mut new = String::new();
    for l in own.or(packaged).unwrap_or(include_str!("../../vivaz.desktop")).lines() {
        match l.strip_prefix("Icon=") {
            Some(_) => new += &format!("Icon={name}\n"),
            None => new += &format!("{l}\n"),
        }
        if own.is_none() && l == "[Desktop Entry]" {
            new += &format!("{MARK}\n");
        }
    }
    if old.as_ref() == Some(&new) {
        return Ok(false);
    }
    fs::create_dir_all(file.parent().unwrap())?;
    let tmp = file.with_extension("tmp");
    fs::write(&tmp, new)?;
    fs::rename(&tmp, &file)?;
    Ok(true)
}

#[cfg(unix)]
const SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

#[cfg(windows)]
pub fn install(_: AppIcon) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_drawn() {
        for (i, _) in ALL {
            assert!(draw(i, 48).unwrap().pixels().any(|p| p[3] == 255));
        }
    }

    #[cfg(unix)]
    #[test]
    fn shortcut_follows_the_icon() {
        let dir = std::env::temp_dir().join(format!("vivaz-icone-{}", std::process::id()));
        let file = dir.join(SHORTCUT);
        let text = || std::fs::read_to_string(&file).unwrap();
        // Sem atalho do usuário: cria um a partir do instalado e o apaga na volta
        let packaged = "[Desktop Entry]\nExec=/opt/vivaz\nIcon=vivaz\n";
        assert!(write(&dir, Some(packaged), AppIcon::Retro).unwrap());
        assert!(text().contains("Icon=vivaz-retro\n") && text().contains("Exec=/opt/vivaz\n"));
        assert_eq!(image::open(dir.join("icons/hicolor/48x48/apps/vivaz-retro.png")).unwrap().width(), 48);
        assert!(!write(&dir, Some(packaged), AppIcon::Retro).unwrap());
        assert!(write(&dir, Some(packaged), AppIcon::Vivaz).unwrap() && !file.exists());
        // O do próprio usuário é mantido
        std::fs::write(&file, "[Desktop Entry]\nExec=meu\nIcon=vivaz\n").unwrap();
        write(&dir, Some(packaged), AppIcon::Neon).unwrap();
        assert_eq!(text(), "[Desktop Entry]\nExec=meu\nIcon=vivaz-neon\n");
        write(&dir, Some(packaged), AppIcon::Vivaz).unwrap();
        assert_eq!(text(), "[Desktop Entry]\nExec=meu\nIcon=vivaz\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
