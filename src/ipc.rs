//! Comunicação com o daemon: uma linha JSON por pedido e por resposta, em socket Unix.

use crate::lang::{tr, trf};
use crate::{
    config::{Playlist, Settings},
    manifest::PropValue,
    wake::Waker,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    sync::mpsc::{channel, Sender},
    time::{Duration, Instant},
};

#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(windows)]
use uds_windows::{UnixListener, UnixStream};

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    Status,
    Set { path: PathBuf, output: Option<String> },
    Clear { output: Option<String> },
    Property { path: PathBuf, key: String, value: Option<PropValue> },
    Settings { settings: Settings },
    Playlist { playlist: Playlist },
    Pause { paused: Option<bool> },
    Next,
    Reload,
    Quit,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct OutputStatus {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub wallpaper: Option<PathBuf>,
    pub paused: bool,
    /// O compositor parou de pedir quadros: há janelas cobrindo tudo
    #[serde(default)]
    pub hidden: bool,
    /// Página web, que se desenha no próprio processo
    #[serde(default)]
    pub web: bool,
    pub fps: f32,
    pub error: Option<String>,
}

impl OutputStatus {
    pub fn state(&self) -> String {
        if self.paused {
            tr!("pausado", "paused").into()
        } else if self.web {
            tr!("página web", "web page").into()
        } else if self.hidden {
            tr!("coberto por janelas", "covered by windows").into()
        } else {
            format!("{:.0} fps", self.fps)
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Status {
    /// Versão do daemon; vazia nas que ainda não a informavam
    #[serde(default)]
    pub version: String,
    pub backend: String,
    pub renderer: String,
    pub paused: bool,
    pub outputs: Vec<OutputStatus>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Response {
    pub error: Option<String>,
    pub status: Option<Status>,
}

pub type Job = (Request, Sender<Response>);

fn socket_path() -> PathBuf {
    crate::paths::socket()
}

pub fn log_path() -> PathBuf {
    crate::paths::cache().join("daemon.log")
}

pub fn send(req: &Request) -> Result<Status> {
    let mut s = UnixStream::connect(socket_path()).context(tr!("o daemon não está rodando (inicie com `vivaz daemon`)", "the daemon is not running (start it with `vivaz daemon`)"))?;
    s.set_read_timeout(Some(Duration::from_secs(20)))?;
    writeln!(s, "{}", serde_json::to_string(req)?)?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).context(tr!("o daemon não respondeu", "the daemon did not answer"))?;
    let r: Response = serde_json::from_str(&line).context(tr!("resposta inválida do daemon", "invalid answer from the daemon"))?;
    match r.error {
        Some(e) => bail!(e),
        None => Ok(r.status.unwrap_or_default()),
    }
}

pub fn is_running() -> bool {
    UnixStream::connect(socket_path()).is_ok()
}

/// Desliga o daemon do terminal ou da janela que o iniciou.
pub fn detach(cmd: &mut std::process::Command) {
    #[cfg(unix)]
    // SAFETY: setsid é segura entre fork e exec.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(cmd, || {
            libc::setsid();
            Ok(())
        });
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(cmd, CREATE_NO_WINDOW);
    }
}

/// Inicia o daemon em segundo plano, se preciso, e espera ele aceitar conexões.
pub fn ensure_daemon() -> Result<()> {
    use std::process::{Command, Stdio};
    if is_running() {
        // Um daemon de outra versão continuaria atendendo com os defeitos dela
        match send(&Request::Status) {
            Ok(s) if s.version != env!("CARGO_PKG_VERSION") => {
                log::info!("substituindo o daemon da versão {}", if s.version.is_empty() { "anterior" } else { &s.version });
                let _ = send(&Request::Quit);
                let start = Instant::now();
                while is_running() {
                    if start.elapsed() > Duration::from_secs(5) {
                        bail!(tr!("uma versão antiga do Vivaz não encerrou; finalize-a no gerenciador de tarefas", "an old version of Vivaz did not quit; end it in the task manager"));
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            _ => return Ok(()),
        }
    }
    let mut cmd = Command::new(std::env::current_exe()?);
    let log_path = log_path();
    if let Some(d) = log_path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let log = std::fs::File::create(&log_path)?;
    cmd.arg("daemon").stdin(Stdio::null()).stdout(Stdio::null()).stderr(log);
    detach(&mut cmd);
    let mut child = cmd.spawn()?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(8) {
        if is_running() {
            // Recolhe o processo filho caso ele termine enquanto a interface está aberta.
            std::thread::spawn(move || child.wait());
            return Ok(());
        }
        if child.try_wait()?.is_some() {
            let msg = std::fs::read_to_string(&log_path).unwrap_or_default();
            bail!(trf!("o daemon encerrou ao iniciar:\n{}", "the daemon quit while starting:\n{}", msg.trim()));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    bail!(tr!("o daemon demorou demais para iniciar", "the daemon took too long to start"))
}

pub fn serve(tx: Sender<Job>, waker: Waker) -> Result<()> {
    if is_running() {
        bail!(tr!("já existe um daemon do Vivaz rodando", "a Vivaz daemon is already running"));
    }
    let path = socket_path();
    let _ = std::fs::remove_file(&path); // socket órfão de uma execução anterior
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let listener = UnixListener::bind(&path).with_context(|| trf!("criando {}", "creating {}", path.display()))?;
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let (tx, waker) = (tx.clone(), waker.clone());
            std::thread::spawn(move || {
                if let Err(e) = handle(conn, tx, waker) {
                    log::debug!("cliente: {e:#}");
                }
            });
        }
    });
    Ok(())
}

static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn handle(conn: UnixStream, tx: Sender<Job>, waker: Waker) -> Result<()> {
    let mut out = conn.try_clone()?;
    for line in BufReader::new(conn).lines() {
        let resp = match serde_json::from_str::<Request>(&line?) {
            Ok(req) => {
                // Prepara antes de entregar ao motor, que assim segue animando o atual. Um de cada vez,
                // para o último escolhido ser o que fica.
                let _turn = if let Request::Set { path, .. } = &req {
                    let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
                    let ready = crate::config::Config::load().and_then(|c| crate::render::warm_up(&c, path));
                    if let Err(e) = ready {
                        log::debug!("preparo: {e:#}");
                    }
                    Some(turn)
                } else {
                    None
                };
                let (rtx, rrx) = channel();
                tx.send((req, rtx))?;
                waker.wake();
                rrx.recv()?
            }
            Err(e) => Response { error: Some(trf!("pedido inválido: {e}", "invalid request: {e}")), status: None },
        };
        writeln!(out, "{}", serde_json::to_string(&resp)?)?;
    }
    Ok(())
}

pub fn cleanup() {
    let _ = std::fs::remove_file(socket_path());
}
