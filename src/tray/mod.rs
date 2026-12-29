//! Ícone na bandeja do sistema, para trocar o papel de parede sem abrir a janela.
//!
//! Vive no daemon. O menu é o mesmo em todo lugar; cada sistema só o mostra do seu jeito.

#[cfg(unix)]
mod linux;
#[cfg(windows)]
mod windows;

use crate::lang::tr;
use crate::{
    config::Config,
    ipc::{self, Request},
    library,
    manifest::{Kind, Wallpaper},
    steam,
};
use anyhow::Result;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};

#[cfg(unix)]
use linux as system;
#[cfg(windows)]
use windows as system;

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Set(PathBuf),
    Next,
    Random,
    Pause(bool),
    Mute(bool),
    Open,
    Shop,
    Quit,
}

/// Uma linha do menu; sem texto, é um separador.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub label: String,
    pub cmd: Option<Cmd>,
    pub checked: bool,
    pub children: Vec<Entry>,
}

impl Entry {
    fn new(label: &str, cmd: Cmd) -> Self {
        Self { label: label.into(), cmd: Some(cmd), ..Default::default() }
    }
    fn check(self, checked: bool) -> Self {
        Self { checked, ..self }
    }
    pub fn separator(&self) -> bool {
        self.label.is_empty()
    }
    /// Só informa: não tem ação nem submenu.
    pub fn enabled(&self) -> bool {
        self.cmd.is_some() || !self.children.is_empty()
    }
}

static SHOWN: AtomicBool = AtomicBool::new(false);

pub fn start(show: bool) {
    SHOWN.store(show, Ordering::Relaxed);
    system::start();
}

pub fn show(on: bool) {
    SHOWN.store(on, Ordering::Relaxed);
}

fn shown() -> bool {
    SHOWN.load(Ordering::Relaxed)
}

/// Tira o ícone antes de o programa sair.
pub fn stop() {
    show(false);
    system::stop();
}

type Item = (String, PathBuf);

/// Itens que dá para aplicar, relidos só quando as pastas mudam.
fn items(cfg: &Config) -> Vec<Item> {
    static CACHE: Mutex<Option<((u64, bool), Vec<Item>)>> = Mutex::new(None);
    let mark = (library::fingerprint(cfg), crate::lang::english());
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, list)) = cache.as_ref().filter(|c| c.0 == mark) {
        return list.clone();
    }
    let list: Vec<Item> = library::scan(cfg)
        .into_iter()
        .filter(|w| w.manifest.kind != Kind::Unsupported)
        .map(|w| (w.manifest.title, w.path))
        .collect();
    *cache = Some((mark, list.clone()));
    list
}

fn short(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.into();
    }
    format!("{}…", s.chars().take(max - 1).collect::<String>().trim_end())
}

pub fn title(cfg: &Config) -> Option<String> {
    let path = cfg.wallpaper.as_ref().or(cfg.outputs.values().next())?;
    let known = items(cfg).into_iter().find(|i| i.1 == *path).map(|i| i.0);
    // Pode estar fora da biblioteca, se foi escolhido pelo caminho
    known.or_else(|| Wallpaper::load(path).ok().map(|w| w.manifest.title))
}

pub fn menu() -> Vec<Entry> {
    let cfg = Config::load().unwrap_or_default();
    let paused = ipc::send(&Request::Status).is_ok_and(|s| s.paused);
    let current = title(&cfg).map_or_else(|| tr!("Nenhum papel de parede", "No wallpaper").into(), |t| short(&t, 48));
    vec![
        Entry { label: current, ..Default::default() },
        Entry::default(),
        Entry::new(tr!("Próximo", "Next"), Cmd::Next),
        Entry::new(tr!("Aleatório", "Random"), Cmd::Random),
        Entry { label: tr!("Escolher", "Choose").into(), children: choices(&items(&cfg), cfg.wallpaper.as_ref()), ..Default::default() },
        Entry::default(),
        Entry::new(tr!("Pausar", "Pause"), Cmd::Pause(!paused)).check(paused),
        Entry::new(tr!("Som", "Sound"), Cmd::Mute(!cfg.settings.muted)).check(!cfg.settings.muted),
        Entry::default(),
        Entry::new(tr!("Abrir o Vivaz", "Open Vivaz"), Cmd::Open),
        Entry::new(tr!("Oficina da Steam", "Steam Workshop"), Cmd::Shop),
        Entry::default(),
        Entry::new(tr!("Encerrar", "Quit"), Cmd::Quit),
    ]
}

/// Bibliotecas grandes são divididas em grupos, para o menu caber na tela.
fn choices(items: &[Item], current: Option<&PathBuf>) -> Vec<Entry> {
    const GROUP: usize = 20;
    let entry = |i: &Item| Entry::new(&short(&i.0, 48), Cmd::Set(i.1.clone())).check(Some(&i.1) == current);
    if items.len() <= GROUP + 5 {
        return items.iter().map(entry).collect();
    }
    items
        .chunks(GROUP)
        .map(|c| Entry {
            label: format!("{}  –  {}", short(&c[0].0, 16), short(&c[c.len() - 1].0, 16)),
            checked: c.iter().any(|i| Some(&i.1) == current),
            children: c.iter().map(entry).collect(),
            cmd: None,
        })
        .collect()
}

/// Executa fora da thread do menu: preparar um wallpaper pode levar segundos.
pub fn run(cmd: Cmd) {
    std::thread::spawn(move || {
        if let Err(e) = act(&cmd) {
            log::warn!("bandeja: {e:#}");
        }
    });
}

fn act(cmd: &Cmd) -> Result<()> {
    let set = |path: PathBuf| ipc::send(&Request::Set { path, output: None }).map(drop);
    let cfg = Config::load()?;
    match cmd {
        Cmd::Set(p) => set(p.clone()),
        Cmd::Next if cfg.playlist.enabled && cfg.playlist.items.len() > 1 => ipc::send(&Request::Next).map(drop),
        Cmd::Next | Cmd::Random => {
            let all = items(&cfg);
            let at = all.iter().position(|i| Some(&i.1) == cfg.wallpaper.as_ref());
            match pick(all.len(), at, *cmd == Cmd::Random) {
                Some(i) => set(all[i].1.clone()),
                None => Ok(()),
            }
        }
        Cmd::Pause(p) => ipc::send(&Request::Pause { paused: Some(*p) }).map(drop),
        Cmd::Mute(m) => {
            let settings = crate::config::Settings { muted: *m, ..cfg.settings };
            ipc::send(&Request::Settings { settings }).map(drop)
        }
        Cmd::Open => system::open_window(),
        Cmd::Shop => steam::open(&steam::browse("")),
        Cmd::Quit => ipc::send(&Request::Quit).map(drop),
    }
}

/// Outro item que não o atual.
fn pick(len: usize, at: Option<usize>, random: bool) -> Option<usize> {
    match (len, at) {
        (0, _) => None,
        (_, None) => Some(if random { fastrand::usize(..len) } else { 0 }),
        (1, Some(_)) => None,
        (_, Some(a)) => Some((a + if random { fastrand::usize(1..len) } else { 1 }) % len),
    }
}

/// Abre a janela do programa num processo próprio.
fn spawn_window() -> Result<()> {
    use std::process::{Command, Stdio};
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    ipc::detach(&mut cmd);
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_another() {
        assert_eq!(pick(0, None, true), None);
        assert_eq!(pick(1, Some(0), true), None);
        assert_eq!(pick(3, Some(2), false), Some(0));
        assert!((0..200).all(|_| pick(5, Some(3), true).is_some_and(|i| i != 3 && i < 5)));
    }

    #[test]
    fn large_libraries_are_grouped() {
        let items: Vec<Item> = (0..61).map(|i| (format!("w{i:02}"), format!("/w/{i}").into())).collect();
        let m = choices(&items, Some(&items[25].1));
        assert_eq!(m.len(), 4);
        assert!(m[1].checked && m[1].children[5].checked && !m[0].checked);
        assert_eq!(m.iter().map(|g| g.children.len()).sum::<usize>(), 61);
        assert_eq!(choices(&items[..10], None).len(), 10);
        assert_eq!(short("abcdef", 4), "abc…");
    }
}
