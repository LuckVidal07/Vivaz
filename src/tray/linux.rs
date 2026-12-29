//! Ícone na bandeja pelo protocolo StatusNotifierItem, com o menu em com.canonical.dbusmenu.
//! É o que usam Noctalia, Waybar, KDE e, com extensão, o GNOME.

use super::{menu, run, shown, spawn_window, Cmd, Entry};
use anyhow::Result;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use zbus::{
    blocking::{connection::Builder, fdo::DBusProxy, Connection, Proxy},
    interface,
    object_server::SignalEmitter,
    zvariant::{ObjectPath, OwnedValue, StructureBuilder, Value},
};

const ITEM: &str = "/StatusNotifierItem";
const MENU: &str = "/MenuBar";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";

type Pixmap = (i32, i32, Vec<u8>);
type Props = HashMap<String, OwnedValue>;

/// ARGB com o alfa primeiro, como pede o protocolo.
fn pixmaps() -> Vec<Pixmap> {
    let all: [&[u8]; 4] = [
        include_bytes!("../../icones/vivaz-16.png"),
        include_bytes!("../../icones/vivaz-24.png"),
        include_bytes!("../../icones/vivaz-32.png"),
        include_bytes!("../../icones/vivaz-48.png"),
    ];
    all.iter()
        .filter_map(|png| image::load_from_memory(png).ok())
        .map(|i| {
            let i = i.into_rgba8();
            let argb = i.pixels().flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
            (i.width() as i32, i.height() as i32, argb)
        })
        .collect()
}

const SYMBOLIC: &str = "vivaz-symbolic";

/// O KDE pinta o ícone simbólico com a cor do texto da barra, mas só o encontra se estiver instalado.
/// Sem ele, ou em outras barras, que podem não recolorir, fica o desenho colorido.
fn icon_name() -> &'static str {
    let dirs = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    let file = format!("icons/hicolor/symbolic/apps/{SYMBOLIC}.svg");
    let installed = || dirs.split(':').any(|d| std::path::Path::new(d).join(&file).is_file());
    if crate::desktop::in_kde() && installed() { SYMBOLIC } else { "" }
}

struct Item {
    name: &'static str,
    icon: Vec<Pixmap>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl Item {
    #[zbus(property)]
    fn category(&self) -> &str {
        "ApplicationStatus"
    }
    #[zbus(property)]
    fn id(&self) -> &str {
        "vivaz"
    }
    #[zbus(property)]
    fn title(&self) -> &str {
        "Vivaz"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }
    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }
    #[zbus(property)]
    fn attention_icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn attention_icon_pixmap(&self) -> Vec<Pixmap> {
        vec![]
    }
    #[zbus(property)]
    fn overlay_icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn overlay_icon_pixmap(&self) -> Vec<Pixmap> {
        vec![]
    }
    /// Vazio: vale o desenho que vai junto, sem depender do tema instalado
    #[zbus(property)]
    fn icon_name(&self) -> &str {
        self.name
    }
    #[zbus(property)]
    fn icon_theme_path(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<Pixmap> {
        self.icon.clone()
    }
    #[zbus(property)]
    fn tool_tip(&self) -> (String, Vec<Pixmap>, String, String) {
        let name = crate::config::Config::load().ok().and_then(|c| super::title(&c)).unwrap_or_default();
        (String::new(), vec![], "Vivaz".into(), name)
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn menu(&self) -> ObjectPath<'_> {
        ObjectPath::from_static_str_unchecked(MENU)
    }
    fn activate(&self, _x: i32, _y: i32) {
        run(Cmd::Open);
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {
        run(Cmd::Next);
    }
    fn context_menu(&self, _x: i32, _y: i32) {}
    fn scroll(&self, _delta: i32, _orientation: &str) {}
    #[zbus(signal)]
    async fn new_tool_tip(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// Linha do menu já numerada. A raiz é a de número zero.
#[derive(Clone, Default, PartialEq)]
struct Node {
    entry: Entry,
    children: Vec<i32>,
}

#[derive(Default)]
struct State {
    revision: u32,
    nodes: Vec<Node>,
}

fn number(list: Vec<Entry>) -> Vec<Node> {
    fn add(nodes: &mut Vec<Node>, mut entry: Entry) -> i32 {
        let kids = std::mem::take(&mut entry.children);
        let id = nodes.len();
        nodes.push(Node { entry, children: vec![] });
        let ids = kids.into_iter().map(|k| add(nodes, k)).collect();
        nodes[id].children = ids;
        id as i32
    }
    let mut nodes = vec![];
    add(&mut nodes, Entry { label: "raiz".into(), children: list, ..Default::default() });
    nodes
}

impl State {
    /// Remonta o menu; devolve se algo mudou.
    fn refresh(&mut self) -> bool {
        let new = number(menu());
        let changed = new != self.nodes;
        if changed {
            self.nodes = new;
            self.revision += 1;
        }
        changed
    }

    fn props(&self, id: i32) -> Props {
        let mut p = Props::new();
        let Some(n) = self.nodes.get(id as usize) else { return p };
        let mut put = |k: &str, v: Value| {
            if let Ok(v) = v.try_to_owned() {
                p.insert(k.into(), v);
            }
        };
        if n.entry.separator() {
            put("type", "separator".into());
            return p;
        }
        if !n.children.is_empty() {
            put("children-display", "submenu".into());
        }
        if id == 0 {
            return p;
        }
        // "_" marcaria a letra seguinte como atalho
        put("label", n.entry.label.replace('_', "__").into());
        put("enabled", (n.entry.enabled() || !n.children.is_empty()).into());
        if n.entry.checked {
            put("toggle-type", "checkmark".into());
            put("toggle-state", 1i32.into());
        }
        p
    }

    fn layout(&self, id: i32, depth: i32) -> (i32, Props, Vec<OwnedValue>) {
        let kids = self.nodes.get(id as usize).filter(|_| depth != 0).map(|n| n.children.clone()).unwrap_or_default();
        let kids = kids
            .into_iter()
            .filter_map(|k| {
                let (id, props, kids) = self.layout(k, depth - 1);
                let s = StructureBuilder::new().add_field(id).add_field(props).add_field(kids).build().ok()?;
                Value::from(s).try_to_owned().ok()
            })
            .collect();
        (id, self.props(id), kids)
    }

    fn cmd(&self, id: i32) -> Option<Cmd> {
        self.nodes.get(id as usize)?.entry.cmd.clone()
    }
}

struct Menu(Arc<Mutex<State>>);

impl Menu {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[interface(name = "com.canonical.dbusmenu")]
impl Menu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }
    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }
    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        vec![]
    }
    fn get_layout(&self, parent_id: i32, recursion_depth: i32, _names: Vec<String>) -> (u32, (i32, Props, Vec<OwnedValue>)) {
        let mut s = self.state();
        if s.nodes.is_empty() {
            s.refresh();
        }
        (s.revision, s.layout(parent_id, recursion_depth))
    }
    fn get_group_properties(&self, ids: Vec<i32>, _names: Vec<String>) -> Vec<(i32, Props)> {
        let s = self.state();
        let ids = if ids.is_empty() { (0..s.nodes.len() as i32).collect() } else { ids };
        ids.into_iter().map(|i| (i, s.props(i))).collect()
    }
    fn get_property(&self, id: i32, name: String) -> zbus::fdo::Result<OwnedValue> {
        self.state().props(id).remove(&name).ok_or_else(|| zbus::fdo::Error::InvalidArgs(name))
    }
    fn event(&self, id: i32, kind: &str, _data: Value<'_>, _time: u32) {
        if kind == "clicked" {
            if let Some(c) = self.state().cmd(id) {
                run(c);
            }
        }
    }
    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        for (id, kind, _, _) in events {
            if kind == "clicked" {
                if let Some(c) = self.state().cmd(id) {
                    run(c);
                }
            }
        }
        vec![]
    }
    fn about_to_show(&self, id: i32) -> bool {
        // Só ao abrir o menu: renumerar com um submenu aberto trocaria os itens sob o cursor
        id == 0 && self.state().refresh()
    }
    fn about_to_show_group(&self, ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        let changed = ids.contains(&0) && self.state().refresh();
        (if changed { vec![0] } else { vec![] }, vec![])
    }
    #[zbus(signal)]
    async fn layout_updated(emitter: &SignalEmitter<'_>, revision: u32, parent: i32) -> zbus::Result<()>;
}

fn connect(state: &Arc<Mutex<State>>) -> Result<(Connection, String)> {
    let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    let c = Builder::session()?
        .serve_at(ITEM, Item { name: icon_name(), icon: pixmaps() })?
        .serve_at(MENU, Menu(state.clone()))?
        .name(name.as_str())?
        .build()?;
    Ok((c, name))
}

/// Mantém o ícone registrado: a barra pode abrir depois do Vivaz ou reiniciar.
fn keep() -> Result<()> {
    let state = Arc::new(Mutex::new(State::default()));
    let mut link: Option<(Connection, String)> = None;
    let mut host = String::new();
    let mut seen = None;
    loop {
        if !shown() {
            link = None; // sair do barramento tira o ícone
            host.clear();
        } else {
            if link.is_none() {
                link = Some(connect(&state)?);
            }
            let (c, name) = link.as_ref().unwrap();
            let owner = DBusProxy::new(c)?.get_name_owner(WATCHER.try_into()?).map(|o| o.to_string()).unwrap_or_default();
            if !owner.is_empty() && owner != host {
                let p = Proxy::new(c, WATCHER, "/StatusNotifierWatcher", WATCHER)?;
                p.call_method("RegisterStatusNotifierItem", &(name.as_str(),))?;
                log::debug!("bandeja: registrado em {owner}");
            }
            host = owner;
            // Nem toda barra avisa antes de abrir o menu
            let now = std::fs::metadata(crate::config::Config::path()).and_then(|m| m.modified()).ok();
            if now != seen {
                seen = now;
                // A barra guarda a dica e só a relê quando avisada
                zbus::block_on(Item::new_tool_tip(&SignalEmitter::new(c.inner(), ITEM)?))?;
                let changed = {
                    let mut s = state.lock().unwrap_or_else(|e| e.into_inner());
                    s.refresh().then_some(s.revision)
                };
                if let Some(revision) = changed {
                    let e = SignalEmitter::new(c.inner(), MENU)?;
                    zbus::block_on(Menu::layout_updated(&e, revision, 0))?;
                }
            }
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

pub fn start() {
    std::thread::spawn(|| loop {
        // Sem barramento de sessão, ou se ele cair, tenta de novo mais tarde
        if let Err(e) = keep() {
            log::debug!("bandeja: {e:#}");
        }
        std::thread::sleep(Duration::from_secs(10));
    });
}

/// Ao encerrar, a conexão cai e a barra remove o ícone sozinha.
pub fn stop() {}

pub fn open_window() -> Result<()> {
    spawn_window()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_is_numbered_from_the_root() {
        let leaf = |l: &str| Entry { label: l.into(), cmd: Some(Cmd::Next), ..Default::default() };
        let list = vec![leaf("a"), Entry::default(), Entry { label: "b".into(), children: vec![leaf("c_d")], ..Default::default() }];
        let s = State { revision: 1, nodes: number(list) };
        assert_eq!(s.nodes[0].children, [1, 2, 3]);
        assert_eq!(s.nodes[3].children, [4]);
        assert_eq!(s.cmd(4), Some(Cmd::Next));
        assert_eq!(s.props(4)["label"], OwnedValue::try_from(Value::from("c__d")).unwrap());
        assert!(s.props(2).contains_key("type") && s.props(3).contains_key("children-display"));
        assert_eq!(s.layout(0, 1).2.len(), 3);
    }
}
