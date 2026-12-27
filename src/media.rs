//! O que está tocando no computador: título, artista, capa e progresso.
//! Lido do sistema (MPRIS no Linux, controles de mídia no Windows) e usado só na tela.

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Stopped = 0,
    Playing = 1,
    Paused = 2,
}

#[derive(Debug, PartialEq)]
pub struct Art {
    pub size: u32,
    pub rgba: Vec<u8>,
    /// Principal, secundária, terciária, texto e alto contraste
    pub colors: [[f32; 3]; 5],
}

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub state: State,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub position: f64,
    pub duration: f64,
    pub art: Option<Arc<Art>>,
}

/// Lado das capas, sempre quadradas.
pub const ART: u32 = 512;

impl Art {
    fn decode(data: &[u8]) -> Option<Arc<Self>> {
        let img = image::load_from_memory(data).ok()?;
        let img = img.resize_to_fill(ART, ART, image::imageops::FilterType::Triangle).into_rgba8();
        let colors = palette(&img);
        Some(Arc::new(Self { size: ART, rgba: img.into_raw(), colors }))
    }
}

/// Cores marcantes da capa: as mais frequentes, com preferência pelas vivas e distintas entre si.
fn palette(img: &image::RgbaImage) -> [[f32; 3]; 5] {
    let mut bins = std::collections::HashMap::<[u8; 3], ([f32; 3], f32)>::new();
    for p in img.pixels().step_by(37) {
        let c = [p.0[0], p.0[1], p.0[2]];
        let e = bins.entry(c.map(|v| v >> 5)).or_default();
        for (s, v) in e.0.iter_mut().zip(c) {
            *s += v as f32 / 255.0;
        }
        e.1 += 1.0;
    }
    let sat = |c: &[f32; 3]| c.iter().copied().fold(0.0, f32::max) - c.iter().copied().fold(1.0, f32::min);
    let mut list: Vec<([f32; 3], f32)> = bins
        .into_values()
        .map(|(s, n)| {
            let c = s.map(|v| v / n);
            (c, n * (0.3 + sat(&c)))
        })
        .collect();
    list.sort_by(|a, b| b.1.total_cmp(&a.1));
    let far = |a: &[f32; 3], b: &[f32; 3]| a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f32>() > 0.35;
    let mut out: Vec<[f32; 3]> = vec![];
    for (c, _) in &list {
        if out.len() < 3 && out.iter().all(|o| far(o, c)) {
            out.push(*c);
        }
    }
    let first = out.first().copied().unwrap_or([0.5; 3]);
    while out.len() < 3 {
        out.push(first.map(|v| if v > 0.5 { v * 0.6 } else { v * 0.6 + 0.35 }));
    }
    let light = first[0] * 0.3 + first[1] * 0.59 + first[2] * 0.11 > 0.5;
    let text = if light { [0.05; 3] } else { [0.95; 3] };
    [out[0], out[1], out[2], text, if light { [0.0; 3] } else { [1.0; 3] }]
}

/// Consulta o sistema uma vez por segundo enquanto o valor existir.
pub struct Watcher {
    info: Arc<Mutex<Info>>,
    stop: Arc<AtomicBool>,
}

impl Watcher {
    pub fn start() -> Self {
        let info: Arc<Mutex<Info>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (i, s) = (info.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut source = system::Source::default();
            let mut warned = false;
            while !s.load(Ordering::Relaxed) {
                let old = i.lock().unwrap().clone();
                match source.read(&old) {
                    Ok(new) => *i.lock().unwrap() = new,
                    Err(e) => {
                        if !std::mem::replace(&mut warned, true) {
                            log::debug!("dados de mídia: {e:#}");
                        }
                        *i.lock().unwrap() = Info::default();
                    }
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
        Self { info, stop }
    }

    pub fn get(&self) -> Info {
        self.info.lock().unwrap().clone()
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(windows)]
mod system {
    use super::*;
    use anyhow::Result;
    use windows::{
        Media::Control::{
            GlobalSystemMediaTransportControlsSessionManager as Manager,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
        },
        Storage::Streams::DataReader,
    };

    #[derive(Default)]
    pub struct Source(Option<Manager>);

    impl Source {
        pub fn read(&mut self, old: &Info) -> Result<Info> {
            if self.0.is_none() {
                self.0 = Some(Manager::RequestAsync()?.get()?);
            }
            let Ok(s) = self.0.as_ref().unwrap().GetCurrentSession() else { return Ok(Info::default()) };
            let p = s.TryGetMediaPropertiesAsync()?.get()?;
            let t = s.GetTimelineProperties()?;
            let secs = |t: windows::Foundation::TimeSpan| t.Duration as f64 / 1e7;
            let mut new = Info {
                state: match s.GetPlaybackInfo()?.PlaybackStatus()? {
                    Status::Playing => State::Playing,
                    Status::Paused => State::Paused,
                    _ => State::Stopped,
                },
                title: p.Title()?.to_string(),
                artist: p.Artist()?.to_string(),
                album: p.AlbumTitle()?.to_string(),
                album_artist: p.AlbumArtist()?.to_string(),
                position: secs(t.Position()?),
                duration: secs(t.EndTime()?),
                art: None,
            };
            let same = new.title == old.title && new.artist == old.artist && new.album == old.album;
            new.art = if same && old.art.is_some() { old.art.clone() } else { thumbnail(&p).ok().flatten() };
            Ok(new)
        }
    }

    fn thumbnail(
        p: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties,
    ) -> Result<Option<Arc<Art>>> {
        let s = p.Thumbnail()?.OpenReadAsync()?.get()?;
        let n = s.Size()?.min(32 << 20) as u32;
        let r = DataReader::CreateDataReader(&s)?;
        r.LoadAsync(n)?.get()?;
        let mut b = vec![0u8; n as usize];
        r.ReadBytes(&mut b)?;
        Ok(Art::decode(&b))
    }
}

#[cfg(unix)]
mod system {
    use super::*;
    use anyhow::Result;
    use std::collections::HashMap;
    use zbus::{
        blocking::{fdo::DBusProxy, Connection, Proxy},
        zvariant::{Array, OwnedValue, Value},
    };

    #[derive(Default)]
    pub struct Source(Option<Connection>);

    impl Source {
        pub fn read(&mut self, old: &Info) -> Result<Info> {
            if self.0.is_none() {
                self.0 = Some(Connection::session()?);
            }
            let c = self.0.as_ref().unwrap();
            let mut best = Info::default();
            for name in DBusProxy::new(c)?.list_names()? {
                if !name.starts_with("org.mpris.MediaPlayer2.") {
                    continue;
                }
                // Um tocador com defeito não pode esconder os outros
                match player(c, name.as_str(), old) {
                    Ok(i) if i.state == State::Playing => return Ok(i),
                    Ok(i) if best.state == State::Stopped => best = i,
                    _ => {}
                }
            }
            Ok(best)
        }
    }

    fn player(c: &Connection, name: &str, old: &Info) -> Result<Info> {
        let p = Proxy::new(c, name.to_string(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player")?;
        let meta: HashMap<String, OwnedValue> = p.get_property("Metadata")?;
        let text = |k: &str| -> String {
            match meta.get(k).map(|v| &**v) {
                Some(Value::Str(s)) => s.to_string(),
                Some(Value::Array(a)) => join(a),
                _ => String::new(),
            }
        };
        let length = match meta.get("mpris:length").map(|v| &**v) {
            Some(Value::I64(n)) => *n as f64,
            Some(Value::U64(n)) => *n as f64,
            _ => 0.0,
        };
        let status: String = p.get_property("PlaybackStatus")?;
        let mut new = Info {
            state: match status.as_str() {
                "Playing" => State::Playing,
                "Paused" => State::Paused,
                _ => State::Stopped,
            },
            title: text("xesam:title"),
            artist: text("xesam:artist"),
            album: text("xesam:album"),
            album_artist: text("xesam:albumArtist"),
            position: p.get_property::<i64>("Position").unwrap_or(0) as f64 / 1e6,
            duration: length / 1e6,
            art: None,
        };
        let same = new.title == old.title && new.artist == old.artist && new.album == old.album;
        new.art = if same && old.art.is_some() { old.art.clone() } else { art(&text("mpris:artUrl")) };
        Ok(new)
    }

    fn join(a: &Array) -> String {
        a.iter().filter_map(|v| if let Value::Str(s) = v { Some(s.to_string()) } else { None }).collect::<Vec<_>>().join(", ")
    }

    /// Só arquivos locais: o papel de parede não deve acessar a rede por conta própria.
    fn art(url: &str) -> Option<Arc<Art>> {
        let path = url.strip_prefix("file://")?;
        let mut bytes = vec![];
        let mut it = path.bytes();
        while let Some(b) = it.next() {
            if b == b'%' {
                let h = [it.next()?, it.next()?];
                bytes.push(u8::from_str_radix(std::str::from_utf8(&h).ok()?, 16).ok()?);
            } else {
                bytes.push(b);
            }
        }
        let path = std::path::PathBuf::from(String::from_utf8(bytes).ok()?);
        if std::fs::metadata(&path).ok()?.len() > 32 << 20 {
            return None;
        }
        Art::decode(&std::fs::read(path).ok()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_finds_distinct_colors() {
        let img = image::RgbaImage::from_fn(64, 64, |x, _| image::Rgba(if x < 40 { [200, 20, 20, 255] } else { [20, 40, 220, 255] }));
        let p = palette(&img);
        assert!(p[0][0] > 0.7 && p[1][2] > 0.7);
        assert_eq!(p[3], [0.95; 3]);
    }
}
