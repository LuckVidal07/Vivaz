//! Descoberta de wallpapers instalados.

use crate::lang::trf;
use crate::{
    config::Config,
    manifest::{kind_of_file, Kind, Wallpaper},
};
use anyhow::Result;
use include_dir::{include_dir, Dir};
use std::{
    collections::BTreeSet,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

static BUILTIN: Dir = include_dir!("$CARGO_MANIFEST_DIR/wallpapers");
/// ID do Wallpaper Engine na Steam
const WORKSHOP: &str = "steamapps/workshop/content/431960";

fn data_dir() -> PathBuf {
    crate::paths::data()
}

/// Pasta onde o usuário coloca os próprios wallpapers.
pub fn user_dir() -> PathBuf {
    data_dir().join("wallpapers")
}

/// Extrai os exemplos embutidos no executável quando eles mudam.
/// Vários processos podem iniciar juntos: uma trava garante que só um extraia.
pub fn install_builtin() -> Result<()> {
    fn digest(d: &Dir, h: &mut DefaultHasher) {
        for f in d.files() {
            (f.path(), f.contents()).hash(h);
        }
        d.dirs().for_each(|d| digest(d, h));
    }
    let mut h = DefaultHasher::new();
    digest(&BUILTIN, &mut h);
    let version = format!("{:016x}", h.finish());

    let dir = data_dir().join("exemplos");
    let current = || fs::read_to_string(dir.join(".versao")).is_ok_and(|v| v == version);
    if current() {
        return Ok(());
    }
    fs::create_dir_all(user_dir())?;
    let lock = fs::File::create(data_dir().join(".trava"))?;
    lock.lock()?; // solta ao sair da função
    if current() {
        return Ok(()); // outro processo instalou enquanto esperávamos
    }
    let tmp = data_dir().join(".exemplos.novo");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp)?;
    BUILTIN.extract(&tmp)?;
    fs::write(tmp.join(".versao"), &version)?;
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    fs::rename(&tmp, &dir)?;
    Ok(())
}

fn roots(cfg: &Config) -> Vec<PathBuf> {
    let mut v = vec![data_dir().join("exemplos"), user_dir(), "/usr/share/vivaz/wallpapers".into()];
    v.extend(cfg.settings.library.iter().cloned());
    v.extend(steam_libraries().into_iter().map(|d| d.join(WORKSHOP)));
    v
}

#[cfg(unix)]
fn steam_roots() -> Vec<PathBuf> {
    let Some(home) = dirs::home_dir() else { return vec![] };
    [
        ".local/share/Steam",
        ".steam/steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
        "snap/steam/common/.local/share/Steam",
    ]
    .map(|d| home.join(d))
    .to_vec()
}

#[cfg(windows)]
fn steam_roots() -> Vec<PathBuf> {
    use windows_sys::{core::w, Win32::System::Registry::*};
    let mut buf = [0u16; 512];
    let mut size = size_of_val(&buf) as u32;
    // SAFETY: o tamanho informado é o do buffer local.
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Valve\\Steam"), w!("SteamPath"), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size)
    };
    let mut v = vec![PathBuf::from(r"C:\Program Files (x86)\Steam")];
    if r == 0 {
        let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
        v.push(String::from_utf16_lossy(&buf[..n]).into());
    }
    v
}

/// Instalações da Steam e as bibliotecas em outros discos.
fn steam_libraries() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for root in steam_roots() {
        let list = fs::read_to_string(root.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
        let extra = list.lines().filter_map(|l| {
            let mut q = l.split('"').skip(1).step_by(2);
            (q.next()? == "path").then(|| q.next().map(|p| PathBuf::from(p.replace("\\\\", "\\"))))?
        });
        for d in std::iter::once(root).chain(extra) {
            if let Some(d) = dunce::canonicalize(&d).ok().filter(|d| !found.contains(d)) {
                found.push(d);
            }
        }
    }
    found
}

/// Um ajuste escolhido no Wallpaper Engine, se ele estiver instalado.
fn engine_setting(key: &str) -> Option<serde_json::Value> {
    let file = steam_libraries().into_iter().map(|d| d.join("steamapps/common/wallpaper_engine/config.json")).find(|f| f.is_file())?;
    setting_in(&fs::read_to_string(file).ok()?, key)
}

fn setting_in(text: &str, key: &str) -> Option<serde_json::Value> {
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    // Uma seção por usuário do computador
    v.as_object()?.values().find_map(|u| u["general"]["user"].get(key).cloned())
}

pub fn engine_fps() -> Option<u32> {
    Some(engine_setting("fps")?.as_u64()?.clamp(10, 240) as u32)
}

/// Antisserrilhado: "none", "x2", "x4" ou "x8".
pub fn engine_msaa() -> Option<u8> {
    Some(engine_setting("msaa")?.as_str()?.trim_start_matches('x').parse().unwrap_or(0))
}

/// Pasta de recursos do Wallpaper Engine, se ele estiver instalado pela Steam.
pub fn engine_assets() -> Option<PathBuf> {
    steam_libraries().into_iter().map(|d| d.join("steamapps/common/wallpaper_engine/assets")).find(|d| d.is_dir())
}


/// Se a Steam está instalada neste computador.
pub fn has_steam() -> bool {
    steam_roots().iter().any(|d| d.join("steamapps").is_dir())
}

/// Resumo do que há nas pastas; muda quando um wallpaper entra, sai ou é atualizado.
pub fn fingerprint(cfg: &Config) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut all = vec![];
    for root in roots(cfg) {
        let Ok(entries) = fs::read_dir(&root) else { continue };
        for p in entries.flatten().map(|e| e.path()) {
            let state = |f: &Path| fs::metadata(f).ok().map(|m| (m.len(), m.modified().ok()));
            let files = ["project.json", "wallpaper.toml", "scene.pkg"].map(|f| state(&p.join(f)));
            all.push((files, p));
        }
    }
    all.sort_by(|a, b| a.1.cmp(&b.1));
    let mut h = DefaultHasher::new();
    all.hash(&mut h);
    h.finish()
}

/// Lista os wallpapers das pastas conhecidas, em ordem alfabética e sem repetição.
pub fn scan(cfg: &Config) -> Vec<Wallpaper> {
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for root in roots(cfg) {
        let Ok(entries) = fs::read_dir(&root) else { continue };
        for path in entries.flatten().map(|e| e.path()) {
            let candidate = if path.is_dir() {
                path.join("wallpaper.toml").is_file() || path.join("project.json").is_file()
            } else {
                kind_of_file(&path).is_some()
            };
            if !candidate {
                continue;
            }
            match Wallpaper::load(&path) {
                Ok(w) if seen.insert(w.path.clone()) => found.push(w),
                Ok(_) => {}
                Err(e) => log::warn!("ignorando {}: {e:#}", path.display()),
            }
        }
    }
    found.sort_by_key(|w| (w.manifest.kind == Kind::Unsupported, w.manifest.title.to_lowercase()));
    found
}

/// Aceita um caminho ou o nome/título de um item da biblioteca.
pub fn find(cfg: &Config, query: &str) -> Result<PathBuf> {
    let p = Path::new(query);
    if p.exists() {
        return Ok(Wallpaper::load(p)?.path);
    }
    let q = query.to_lowercase();
    scan(cfg)
        .into_iter()
        .find(|w| {
            w.manifest.title.to_lowercase() == q
                || w.path.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == q)
        })
        .map(|w| w.path)
        .ok_or_else(|| anyhow::anyhow!(trf!("\"{query}\" não é um arquivo nem está na biblioteca (veja `vivaz list`)", "\"{query}\" is neither a file nor in the library (see `vivaz list`)")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_are_translated() {
        for d in BUILTIN.dirs() {
            let text = d.get_file(d.path().join("wallpaper.toml")).unwrap().contents_utf8().unwrap();
            let m: crate::manifest::Manifest = toml::from_str(text).unwrap();
            let en = &m.translations["en"];
            assert!(en.title.is_some() && en.description.is_some(), "{}", m.title);
            assert!(en.labels.keys().eq(m.properties.keys()), "{}", m.title);
        }
    }

    #[test]
    fn reads_engine_settings() {
        let text = "\u{feff}{\"?installdirectory\":\"x\",\"ana\":{\"general\":{\"user\":{\"fps\":25,\"msaa\":\"x2\"}}}}";
        assert_eq!(setting_in(text, "fps"), Some(25.into()));
        assert_eq!(setting_in(text, "msaa"), Some("x2".into()));
        assert_eq!(setting_in("{}", "fps"), None);
    }
}
