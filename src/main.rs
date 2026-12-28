// Sem isto o Windows abriria um terminal junto com a interface.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod audio;
mod backend;
mod config;
mod content;
#[cfg(unix)]
mod desktop;
mod engine;
mod gfx;
#[cfg(feature = "gui")]
mod gui;
mod ipc;
mod library;
mod manifest;
mod media;
mod mem;
mod paths;
mod power;
mod render;
mod steam;
mod tray;
mod wake;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use config::{Config, Fit, Props};
use ipc::Request;
use manifest::PropValue;
use std::path::{Path, PathBuf};

/// Papéis de parede animados e interativos para Linux.
///
/// Sem argumentos, abre a interface gráfica.
#[derive(Parser)]
#[command(version, about, long_about)]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Abre a interface gráfica
    Gui,
    /// Roda o motor em primeiro plano
    Daemon {
        #[arg(long, value_enum, default_value = "auto")]
        backend: backend::Choice,
    },
    /// Define o wallpaper: caminho ou nome de um item da biblioteca
    Set {
        wallpaper: String,
        /// Só neste monitor (padrão: todos)
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Remove o wallpaper
    Clear {
        #[arg(short, long)]
        output: Option<String>,
    },
    /// Lista a biblioteca
    List,
    /// Mostra ou altera propriedades de um wallpaper: `prop aurora velocidade=0.5`
    Prop {
        wallpaper: String,
        /// CHAVE=VALOR; um valor vazio restaura o padrão
        changes: Vec<String>,
    },
    /// Mostra ou altera ajustes gerais
    Config {
        #[arg(long)]
        fps: Option<u32>,
        #[arg(long)]
        volume: Option<u8>,
        #[arg(long)]
        muted: Option<bool>,
        #[arg(long, value_enum)]
        fit: Option<Fit>,
        /// Resolução interna dos shaders, de 0.1 a 1.0
        #[arg(long)]
        render_scale: Option<f32>,
        /// Suavização de bordas das cenas: 0, 2, 4 ou 8
        #[arg(long)]
        msaa: Option<u8>,
        #[arg(long)]
        pause_on_fullscreen: Option<bool>,
        #[arg(long)]
        pause_on_battery: Option<bool>,
        #[arg(long)]
        audio_reactive: Option<bool>,
        /// Ícone na bandeja do sistema
        #[arg(long)]
        tray: Option<bool>,
    },
    /// Alterna a playlist: `playlist aurora vagalumes --interval 15`; sem itens, desliga
    Playlist {
        items: Vec<String>,
        /// Minutos entre trocas
        #[arg(long, default_value_t = 30)]
        interval: u32,
        #[arg(long)]
        shuffle: bool,
    },
    /// Vai para o próximo item da playlist
    Next,
    /// Pausa
    Pause,
    /// Retoma
    Resume,
    /// Alterna entre pausado e rodando
    Toggle,
    /// Mostra o estado do daemon
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Relê o arquivo de configuração e recarrega os wallpapers
    Reload,
    /// Encerra o daemon
    Quit,
    /// Inicia (on) ou não (off) o daemon com a sessão gráfica
    Autostart {
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// Mede o custo de wallpapers, sem abrir janela (uso no desenvolvimento)
    #[command(hide = true)]
    Bench {
        paths: Vec<PathBuf>,
        #[arg(long, default_value = "2560x1440", value_parser = parse_size)]
        size: [u32; 2],
        #[arg(long, default_value_t = 60)]
        frames: u32,
        /// Em vez disso, toca vídeos por este tempo e mede a emenda do loop
        #[arg(long)]
        video: Option<f64>,
    },
    /// Processo auxiliar que mostra uma página web (uso interno)
    #[command(hide = true)]
    WebView { config: String },
    /// Renderiza um quadro para PNG, sem abrir janela
    Render {
        wallpaper: String,
        #[arg(short, long, default_value = "wallpaper.png")]
        output: PathBuf,
        #[arg(long, default_value = "1920x1080", value_parser = parse_size)]
        size: [u32; 2],
        /// Instante da animação, em segundos
        #[arg(long, default_value_t = 5.0)]
        time: f64,
        /// CHAVE=VALOR
        #[arg(long = "prop")]
        props: Vec<String>,
    },
}

fn parse_size(s: &str) -> Result<[u32; 2], String> {
    let (w, h) = s.split_once('x').ok_or("use LARGURAxALTURA")?;
    match (w.parse(), h.parse()) {
        (Ok(w), Ok(h)) if (1..=16384).contains(&w) && (1..=16384).contains(&h) => Ok([w, h]),
        _ => Err("tamanho inválido".into()),
    }
}

fn split_prop(s: &str) -> Result<(&str, &str)> {
    s.split_once('=').with_context(|| format!("\"{s}\": use CHAVE=VALOR"))
}

fn show_props(p: &Props) {
    for (k, v) in p {
        match v {
            PropValue::Bool(b) => println!("  {k} = {b}"),
            PropValue::Number(n) => println!("  {k} = {n}"),
            PropValue::Text(t) => println!("  {k} = {t}"),
        }
    }
}

fn main() {
    mem::setup();
    #[cfg(windows)]
    // SAFETY: usa o terminal de quem chamou, se houver; ao abrir pelo Explorer, só falha.
    unsafe {
        use windows_sys::Win32::System::Console::*;
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("vivaz=info,warn")).init();
    if let Err(e) = run(Cli::parse().cmd.unwrap_or(Cmd::Gui)) {
        eprintln!("erro: {e:#}");
        std::process::exit(1);
    }
}

fn run(cmd: Cmd) -> Result<()> {
    library::install_builtin().unwrap_or_else(|e| log::warn!("instalando exemplos: {e:#}"));
    match cmd {
        #[cfg(feature = "gui")]
        Cmd::Gui => return gui::run(),
        #[cfg(not(feature = "gui"))]
        Cmd::Gui => bail!("compilado sem interface gráfica; veja `vivaz --help`"),
        Cmd::Daemon { backend } => return daemon(backend),
        Cmd::Set { wallpaper, output } => {
            let path = library::find(&Config::load()?, &wallpaper)?;
            ipc::ensure_daemon()?;
            ipc::send(&Request::Set { path, output })?;
        }
        Cmd::Clear { output } => {
            ipc::send(&Request::Clear { output })?;
        }
        Cmd::Bench { paths, video: Some(s), .. } => {
            for p in paths {
                render::bench_video(&p, s)?;
            }
            return Ok(());
        }
        Cmd::Bench { paths, size, frames, .. } => return render::bench(&Config::load()?, &paths, size, frames),
        Cmd::WebView { config } => return content::web::view(&config),
        Cmd::List => {
            for w in library::scan(&Config::load()?) {
                println!("{:<14} {:<32} {}", w.manifest.kind.label(), w.manifest.title, w.path.display());
            }
        }
        Cmd::Prop { wallpaper, changes } => {
            let path = library::find(&Config::load()?, &wallpaper)?;
            if !changes.is_empty() {
                ipc::ensure_daemon()?;
            }
            for c in &changes {
                let (k, v) = split_prop(c)?;
                let value = (!v.is_empty()).then(|| PropValue::parse(v));
                ipc::send(&Request::Property { path: path.clone(), key: k.into(), value })?;
            }
            let w = manifest::Wallpaper::load(&path)?;
            println!("{}", w.manifest.title);
            show_props(&w.effective_props(&Config::load()?.props_for(&path)));
        }
        Cmd::Config {
            fps,
            volume,
            muted,
            fit,
            render_scale,
            msaa,
            pause_on_fullscreen,
            pause_on_battery,
            audio_reactive,
            tray,
        } => {
            let mut cfg = Config::load()?;
            let before = cfg.settings.clone();
            let s = &mut cfg.settings;
            macro_rules! apply { ($($f:ident),*) => { $(if let Some(v) = $f { s.$f = v; })* } }
            apply!(fps, volume, muted, fit, render_scale, msaa, pause_on_fullscreen, pause_on_battery, audio_reactive, tray);
            s.sanitize();
            if *s != before {
                if ipc::is_running() {
                    ipc::send(&Request::Settings { settings: s.clone() })?;
                } else {
                    cfg.save()?;
                }
            }
            print!("{}", toml::to_string_pretty(&cfg.settings)?);
        }
        Cmd::Playlist { items, interval, shuffle } => {
            let cfg = Config::load()?;
            let items = items.iter().map(|i| library::find(&cfg, i)).collect::<Result<Vec<_>>>()?;
            let enabled = !items.is_empty();
            let playlist = config::Playlist { enabled, interval_minutes: interval.max(1), shuffle, items };
            ipc::ensure_daemon()?;
            ipc::send(&Request::Playlist { playlist })?;
            if enabled {
                ipc::send(&Request::Next)?;
            }
        }
        Cmd::Next => drop(ipc::send(&Request::Next)?),
        Cmd::Pause => drop(ipc::send(&Request::Pause { paused: Some(true) })?),
        Cmd::Resume => drop(ipc::send(&Request::Pause { paused: Some(false) })?),
        Cmd::Toggle => drop(ipc::send(&Request::Pause { paused: None })?),
        Cmd::Reload => drop(ipc::send(&Request::Reload)?),
        Cmd::Quit => drop(ipc::send(&Request::Quit)?),
        Cmd::Status { json } => {
            let s = ipc::send(&Request::Status)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&s)?);
                return Ok(());
            }
            println!("{} · {}{}", s.backend, s.renderer, if s.paused { " · pausado" } else { "" });
            for o in s.outputs {
                let w = o.wallpaper.as_deref().unwrap_or(Path::new("(nenhum)"));
                let state = o.state();
                println!("  {} {}x{} · {state} · {}", o.name, o.width, o.height, w.display());
                if let Some(e) = o.error {
                    println!("    erro: {e}");
                }
            }
        }
        Cmd::Autostart { state } => {
            set_autostart(state == "on")?;
        }
        Cmd::Render { wallpaper, output, size, time, props } => {
            let cfg = Config::load()?;
            let path = library::find(&cfg, &wallpaper)?;
            let mut extra = Props::new();
            for p in &props {
                let (k, v) = split_prop(p)?;
                extra.insert(k.into(), PropValue::parse(v));
            }
            if !time.is_finite() || time < 0.0 {
                bail!("--time precisa ser um número positivo");
            }
            render::to_png(&cfg, &path, &output, size, time, &extra)?;
        }
    }
    Ok(())
}

fn daemon(choice: backend::Choice) -> Result<()> {
    let cfg = Config::load()?;
    let waker = wake::Waker::new()?;
    if ipc::is_running() {
        bail!("já existe um daemon do Vivaz rodando");
    }
    let backend = backend::connect(choice, &cfg.settings)?;
    let show = cfg.settings.tray;
    let mut engine = engine::Engine::new(backend, cfg, waker.clone())?;
    let (tx, rx) = std::sync::mpsc::channel();
    ipc::serve(tx, waker)?;
    tray::start(show);
    std::thread::spawn(refresh_autostart);
    let result = engine.run(&rx);
    tray::stop();
    ipc::cleanup();
    result
}

/// O início com a sessão guarda o caminho do executável. Depois de uma troca de versão, ele abriria a
/// antiga; por isso acompanha a que está rodando.
fn refresh_autostart() {
    // Instalações de teste ou portáteis não mexem na sessão do usuário
    if std::env::var_os("VIVAZ_HOME").is_some_and(|v| !v.is_empty()) || !autostart_enabled() || autostart_is_current() {
        return;
    }
    match set_autostart(true) {
        Ok(()) => log::info!("início com a sessão atualizado para esta versão"),
        Err(e) => log::warn!("início com a sessão: {e:#}"),
    }
}

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

#[cfg(windows)]
fn reg(args: &[&str]) -> Result<bool> {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new("reg.exe");
    Ok(c.args(args).creation_flags(0x0800_0000).output()?.status.success())
}

#[cfg(windows)]
fn autostart_enabled() -> bool {
    reg(&["query", RUN_KEY, "/v", "Vivaz"]).unwrap_or(false)
}

#[cfg(windows)]
fn autostart_command() -> Result<String> {
    Ok(format!("\"{}\" daemon", std::env::current_exe()?.display()))
}

/// Se a entrada abre este mesmo executável.
#[cfg(windows)]
fn autostart_is_current() -> bool {
    use windows_sys::{core::w, Win32::System::Registry::*};
    let mut buf = [0u16; 2048];
    let mut size = size_of_val(&buf) as u32;
    // SAFETY: o tamanho informado é o do buffer local.
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"), w!("Vivaz"), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size)
    };
    let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    r == 0 && autostart_command().is_ok_and(|c| c.eq_ignore_ascii_case(&String::from_utf16_lossy(&buf[..n])))
}

/// Cria ou remove a entrada de inicialização do usuário no registro.
#[cfg(windows)]
fn set_autostart(on: bool) -> Result<()> {
    let ok = if on {
        let cmd = autostart_command()?;
        reg(&["add", RUN_KEY, "/v", "Vivaz", "/t", "REG_SZ", "/d", &cmd, "/f"])?
    } else {
        !autostart_enabled() || reg(&["delete", RUN_KEY, "/v", "Vivaz", "/f"])?
    };
    if !ok {
        bail!("não foi possível alterar a inicialização com o Windows");
    }
    Ok(())
}

#[cfg(unix)]
fn autostart_enabled() -> bool {
    autostart_file().exists()
}

#[cfg(unix)]
fn autostart_file() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("autostart/vivaz.desktop")
}

#[cfg(unix)]
fn autostart_entry() -> Result<String> {
    let exe = std::env::current_exe()?;
    // Aspas conforme a especificação de .desktop
    let exe = exe.to_string_lossy().replace('\\', "\\\\\\\\").replace('"', "\\\\\"").replace('%', "%%");
    Ok(format!("[Desktop Entry]\nType=Application\nName=Vivaz\nExec=\"{exe}\" daemon\nNoDisplay=true\n"))
}

#[cfg(unix)]
fn autostart_is_current() -> bool {
    let line = |s: &str| s.lines().find(|l| l.starts_with("Exec=")).map(String::from);
    let have = std::fs::read_to_string(autostart_file()).unwrap_or_default();
    autostart_entry().is_ok_and(|e| line(&e) == line(&have))
}

/// Cria ou remove a entrada XDG lida por KDE, GNOME, XFCE, Cinnamon etc.
#[cfg(unix)]
fn set_autostart(on: bool) -> Result<()> {
    let file = autostart_file();
    if on {
        std::fs::create_dir_all(file.parent().unwrap())?;
        std::fs::write(&file, autostart_entry()?)?;
    } else if file.exists() {
        std::fs::remove_file(&file)?;
    }
    Ok(())
}
