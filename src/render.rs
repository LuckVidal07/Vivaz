//! Renderização sem janela para arquivo PNG: miniaturas e testes.

use crate::{
    audio::{Audio, BINS},
    config::{Config, Props},
    content::{video::VideoPool, Frame, Loader},
    gfx::{
        egl::{Egl, Native},
        Painter, Target,
    },
    manifest::Wallpaper,
    wake::Waker,
};
use anyhow::{bail, Context, Result};
use std::{
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

pub fn to_png(cfg: &Config, path: &Path, out: &Path, size: [u32; 2], time: f64, extra: &Props) -> Result<()> {
    let w = Wallpaper::load(path)?;
    for k in extra.keys() {
        if !w.manifest.properties.contains_key(k) {
            bail!(crate::lang::trf!("\"{}\" não tem a propriedade \"{k}\"", "\"{}\" has no property \"{k}\"", w.manifest.title));
        }
    }
    // SAFETY: o modo headless não depende de display nativo.
    let egl = unsafe { Egl::new(Native::Headless)? };
    let _last = egl.clone(); // solto por último: o resto ainda chama o OpenGL ao sair
    let gl = Rc::new(egl.gl());
    let waker = Waker::new()?;
    let mut settings = cfg.settings.clone();
    settings.muted = true;
    let target = Target::new(&gl, size[0], size[1])?;
    let mut loader = Loader { painter: Painter::new(gl)?, egl, waker, videos: VideoPool::default(), place: None };
    let mut props = cfg.props_for(&w.path);
    props.extend(extra.clone());
    let mut content = loader.load(&w, &w.effective_props(&props), &settings)?;

    if let Some(p) = content.player().cloned() {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut first: Option<Instant> = None;
        while first.is_none_or(|t| t.elapsed().as_secs_f64() < time) {
            let mut p = p.borrow_mut();
            p.update()?;
            if let Some(e) = p.error() {
                bail!("{e}");
            }
            if p.has_frame() {
                first.get_or_insert_with(Instant::now);
            } else if Instant::now() > deadline {
                bail!(crate::lang::tr!("o vídeo não produziu nenhum quadro", "the video produced no frames"));
            }
            drop(p);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    // Simula os últimos quadros para partículas e buffers acumularem estado.
    let steps = ((time * 30.0) as u32).clamp(1, 90);
    let dt = 1.0 / 30.0;
    let audio = demo_audio();
    for i in 0..steps {
        let t = (time - (steps - 1 - i) as f64 * dt).max(0.0);
        content.draw(
            &loader.painter,
            &Frame {
                fbo: Some(target.fbo),
                top_first: false,
                size,
                time: t,
                shader_time: t as f32,
                dt: dt as f32,
                index: i,
                pointer: [0.5, 0.5],
                pressed: false,
                audio: &audio,
                settings: &settings,
            },
        )?;
    }
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    image::save_buffer(out, &target.read_rgba(), size[0], size[1], image::ColorType::Rgba8)
        .with_context(|| format!("gravando {}", out.display()))
}

/// Espectro fictício, para que visualizadores não apareçam vazios nas miniaturas.
fn demo_audio() -> Audio {
    let mut a = Audio { bass: 0.6, mid: 0.45, treble: 0.3, volume: 0.4, ..Default::default() };
    for i in 0..BINS {
        let x = i as f32 / BINS as f32;
        a.spectrum[i] = ((1.0 - x).powf(1.5) * (0.65 + 0.3 * (i as f32 * 0.35).sin() * (i as f32 * 0.11).cos())).clamp(0.0, 1.0);
        a.wave[i] = 0.5 + 0.25 * (x * 40.0).sin() * (x * 7.0).cos();
    }
    a
}

/// Mede carga e custo por quadro, sem abrir janela. Uma linha por wallpaper.
pub fn bench(cfg: &Config, paths: &[std::path::PathBuf], size: [u32; 2], frames: u32) -> Result<()> {
    use glow::HasContext;
    println!("item;carga_ms;cpu_ms;total_ms;erro");
    for path in paths {
        let id = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let run = || -> Result<(f64, f64, f64)> {
            let start = Instant::now();
            let w = Wallpaper::load(path)?;
            // SAFETY: o modo headless não depende de display nativo.
            let egl = unsafe { Egl::new(Native::Headless)? };
            let _last = egl.clone(); // solto por último: o resto ainda chama o OpenGL ao sair
            let gl = Rc::new(egl.gl());
            let target = Target::new(&gl, size[0], size[1])?;
            let mut loader = Loader {
                painter: Painter::new(gl.clone())?,
                egl,
                waker: Waker::new()?,
                videos: VideoPool::default(),
                place: None,
            };
            let mut settings = cfg.settings.clone();
            settings.muted = true;
            let mut content = loader.load(&w, &w.effective_props(&cfg.props_for(&w.path)), &settings)?;
            let audio = demo_audio();
            let (mut load, mut cpu, mut total) = (0.0, 0.0, 0.0);
            for i in 0..frames + 5 {
                let t = Instant::now();
                content.draw(
                    &loader.painter,
                    &Frame {
                        fbo: Some(target.fbo),
                top_first: false,
                        size,
                        time: i as f64 / 60.0,
                        shader_time: i as f32 / 60.0,
                        dt: 1.0 / 60.0,
                        index: i,
                        pointer: [0.5, 0.5],
                        pressed: false,
                        audio: &audio,
                        settings: &settings,
                    },
                )?;
                let c = t.elapsed();
                // SAFETY: contexto atual desta thread.
                unsafe { gl.finish() };
                if i == 0 {
                    load = start.elapsed().as_secs_f64() * 1e3;
                } else if i >= 5 {
                    cpu += c.as_secs_f64() * 1e3;
                    total += t.elapsed().as_secs_f64() * 1e3;
                }
            }
            Ok((load, cpu / frames as f64, total / frames as f64))
        };
        log::info!("== {id}");
        match run() {
            Ok((l, c, t)) => println!("{id};{l:.0};{c:.2};{t:.2};"),
            Err(e) => println!("{id};;;;{}", format!("{e:#}").replace('\n', " ")),
        }
    }
    Ok(())
}

/// Mede a regularidade dos quadros de um vídeo, para achar engasgos na emenda do loop.
pub fn bench_video(path: &Path, seconds: f64) -> Result<()> {
    let w = Wallpaper::load(path)?;
    // SAFETY: o modo headless não depende de display nativo.
    let egl = unsafe { Egl::new(Native::Headless)? };
    let _last = egl.clone(); // solto por último: o resto ainda chama o OpenGL ao sair
    let gl = Rc::new(egl.gl());
    let mut loader =
        Loader { painter: Painter::new(gl)?, egl, waker: Waker::new()?, videos: VideoPool::default(), place: None };
    let content = loader.load(&w, &Props::new(), &crate::config::Settings::default())?;
    let player = content.player().context("não é um vídeo")?.clone();
    let start = Instant::now();
    let (mut last, mut serial, mut gaps) = (None::<Instant>, 0, vec![]);
    while start.elapsed().as_secs_f64() < seconds {
        let mut p = player.borrow_mut();
        p.update()?;
        if p.serial() != serial {
            serial = p.serial();
            if let Some(l) = last {
                gaps.push((l.elapsed().as_secs_f64() * 1e3, p.position()));
            }
            last = Some(Instant::now());
        }
        drop(p);
        std::thread::sleep(Duration::from_micros(500));
    }
    let mut ms: Vec<f64> = gaps.iter().map(|g| g.0).collect();
    ms.sort_by(f64::total_cmp);
    let mid = ms.get(ms.len() / 2).copied().unwrap_or(0.0);
    // A emenda é onde a posição volta para trás
    let part = std::env::var("PART").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(1e9);
    let loops: Vec<String> =
        gaps.windows(2).filter(|g| g[1].1 % part + 0.2 < g[0].1 % part).map(|g| format!("{:.0} ms", g[1].0)).collect();
    println!(
        "{};quadro típico {mid:.1} ms;pior {:.0} ms;emendas: {}",
        w.manifest.title,
        ms.last().unwrap_or(&0.0),
        loops.join(", ")
    );
    Ok(())
}

/// Carrega o wallpaper à parte, num contexto próprio, para deixar prontos os programas de vídeo dele.
/// Quem chama fica esperando, mas o que está na tela continua animado. Não faz nada se já foi feito.
pub fn warm_up(cfg: &Config, path: &Path) -> Result<()> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let start = Instant::now();
    let w = Wallpaper::load(path)?;
    if w.manifest.kind != crate::manifest::Kind::WeScene {
        return Ok(());
    }
    let mut h = DefaultHasher::new();
    let stamp = ["scene.pkg", "gifscene.pkg", "scene.json", "project.json"]
        .map(|f| std::fs::metadata(w.root.join(f)).and_then(|m| Ok((m.len(), m.modified()?))).ok());
    (env!("CARGO_PKG_VERSION"), &w.path, stamp).hash(&mut h);
    let mark = crate::paths::cache().join("prontos").join(format!("{:016x}", h.finish()));
    if mark.exists() {
        return Ok(());
    }
    // SAFETY: tudo o que usa este contexto nasce e morre nesta thread.
    let egl = unsafe { Egl::new(Native::Headless)? };
    let _last = egl.clone(); // solto por último: o resto ainda chama o OpenGL ao sair
    let gl = Rc::new(egl.gl());
    let size = [640, 360];
    let target = Target::new(&gl, size[0], size[1])?;
    let mut loader = Loader {
        painter: Painter::new(gl.clone())?,
        egl,
        waker: Waker::new()?,
        videos: VideoPool::default(),
        place: None,
    };
    let settings = crate::config::Settings { muted: true, ..cfg.settings.clone() };
    let mut content = loader.load(&w, &w.effective_props(&cfg.props_for(&w.path)), &settings)?;
    let audio = crate::audio::Audio::default();
    // Parte do trabalho o driver só faz ao desenhar
    for index in 0..2 {
        content.draw(
            &loader.painter,
            &Frame {
                fbo: Some(target.fbo),
                top_first: false,
                size,
                time: 1.0 + index as f64 / 30.0,
                shader_time: 1.0,
                dt: 1.0 / 30.0,
                index,
                pointer: [0.5, 0.5],
                pressed: false,
                audio: &audio,
                settings: &settings,
            },
        )?;
    }
    // SAFETY: contexto atual desta thread.
    unsafe { glow::HasContext::finish(&*gl) };
    if let Some(d) = mark.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&mark, "")?;
    log::info!("{} preparado em {} ms", w.manifest.title, start.elapsed().as_millis());
    Ok(())
}
