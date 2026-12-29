//! Acesso à Oficina do Wallpaper Engine pelo próprio cliente da Steam.
//!
//! O Vivaz só abre páginas: quem assina é o usuário, e quem baixa é a Steam.

use crate::lang::tr;
use anyhow::{Context, Result};
use std::path::Path;

/// ID do Wallpaper Engine na Steam
pub const APP: &str = "431960";

/// Página inicial da Oficina ou, com texto, os resultados da busca.
pub fn browse(search: &str) -> String {
    let q = search.trim();
    if q.is_empty() {
        return format!("https://steamcommunity.com/app/{APP}/workshop/");
    }
    format!("https://steamcommunity.com/workshop/browse/?appid={APP}&browsesort=textsearch&section=readytouseitems&searchtext={}", encode(q))
}

pub fn item(id: &str) -> String {
    format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}")
}

/// Número do item na Oficina, se o wallpaper veio de lá.
pub fn item_id(path: &Path) -> Option<&str> {
    let id = path.file_name()?.to_str()?;
    let from_steam = path.parent()?.file_name()? == APP;
    (from_steam && !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// Abre a página no cliente da Steam, onde o usuário já está conectado; sem ele, no navegador.
pub fn open(page: &str) -> Result<()> {
    if crate::library::has_steam() {
        launch(&format!("steam://openurl/{page}"))
    } else {
        launch(page)
    }
}

#[cfg(windows)]
fn launch(url: &str) -> Result<()> {
    use windows_sys::{core::w, Win32::UI::Shell::ShellExecuteW, Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL};
    let wide: Vec<u16> = url.encode_utf16().chain([0]).collect();
    let null = std::ptr::null_mut();
    // SAFETY: textos terminados em zero, vivos durante a chamada.
    let r = unsafe { ShellExecuteW(null, w!("open"), wide.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
    // Valores até 32 são erros
    if r as isize > 32 {
        return Ok(());
    }
    Err(std::io::Error::last_os_error()).context(tr!("abrindo a Oficina", "opening the Workshop"))
}

#[cfg(unix)]
fn launch(url: &str) -> Result<()> {
    use std::process::{Command, Stdio};
    let run = |program: &str| Command::new(program).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let mut child = run("xdg-open").or_else(|_| run("steam")).context(tr!("abrindo a Oficina: instale o xdg-utils", "opening the Workshop: install xdg-utils"))?;
    // Recolhe o processo quando ele terminar
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages() {
        assert!(browse("  ").ends_with("/app/431960/workshop/"));
        assert!(browse("céu & mar").ends_with("searchtext=c%C3%A9u%20%26%20mar"));
        assert_eq!(item_id(Path::new("/s/content/431960/123")), Some("123"));
        assert_eq!(item_id(Path::new("/s/content/431960/12a")), None);
        assert_eq!(item_id(Path::new("/meus/123")), None);
    }
}
