//! Captura do som do sistema (PulseAudio ou PipeWire no Linux, WASAPI no Windows) e cálculo do espectro.

#[cfg(windows)]
use crate::lang::tr;
#[cfg(unix)]
use crate::lang::trf;
use anyhow::Result;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

const N: usize = 2048;
const HOP: usize = 512;
pub const BINS: usize = 512;
const RATE: u32 = 44100;

#[derive(Clone)]
pub struct Audio {
    /// Espectro de 0 a ~11 kHz, valores de 0 a 1
    pub spectrum: [f32; BINS],
    /// Forma de onda, centrada em 0.5
    pub wave: [f32; BINS],
    pub bass: f32,
    pub mid: f32,
    pub treble: f32,
    pub volume: f32,
}

impl Default for Audio {
    fn default() -> Self {
        Self { spectrum: [0.0; BINS], wave: [0.5; BINS], bass: 0.0, mid: 0.0, treble: 0.0, volume: 0.0 }
    }
}

struct Shared {
    audio: Audio,
    updated: Instant,
}

/// Captura ativa enquanto o valor existir.
pub struct Capture {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
}

impl Capture {
    pub fn start() -> Self {
        let shared = Arc::new(Mutex::new(Shared { audio: Audio::default(), updated: Instant::now() }));
        let stop = Arc::new(AtomicBool::new(false));
        let (s, st) = (shared.clone(), stop.clone());
        std::thread::spawn(move || {
            while !st.load(Ordering::Relaxed) {
                if let Err(e) = record(&s, &st) {
                    log::warn!("captura de áudio: {e:#}; nova tentativa em 10 s");
                    std::thread::sleep(Duration::from_secs(10));
                }
            }
        });
        Self { shared, stop }
    }

    pub fn get(&self) -> Audio {
        let s = self.shared.lock().unwrap();
        // Sem nada tocando, o servidor pode parar de enviar dados: volta ao silêncio.
        if s.updated.elapsed() > Duration::from_millis(300) {
            return Audio::default();
        }
        s.audio.clone()
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(unix)]
use pulse::record;
#[cfg(windows)]
use wasapi::record;

#[cfg(unix)]
mod pulse {
    use super::*;
    use libloading::{Library, Symbol};
    use std::ffi::{c_char, c_int, c_void, CStr};

    #[repr(C)]
    struct SampleSpec {
        format: c_int,
        rate: u32,
        channels: u8,
    }

    #[repr(C)]
    struct BufferAttr {
        maxlength: u32,
        tlength: u32,
        prebuf: u32,
        minreq: u32,
        fragsize: u32,
    }

    type SimpleNew = unsafe extern "C" fn(
        *const c_char,
        *const c_char,
        c_int,
        *const c_char,
        *const c_char,
        *const SampleSpec,
        *const c_void,
        *const BufferAttr,
        *mut c_int,
    ) -> *mut c_void;
    type SimpleRead = unsafe extern "C" fn(*mut c_void, *mut c_void, usize, *mut c_int) -> c_int;
    type SimpleFree = unsafe extern "C" fn(*mut c_void);

    pub fn record(shared: &Mutex<Shared>, stop: &AtomicBool) -> Result<()> {
        const STREAM_RECORD: c_int = 2;
        const FLOAT32LE: c_int = 5;
        // SAFETY: assinaturas conforme pulse/simple.h; `lib` vive mais que os símbolos e a conexão.
        unsafe {
            let lib = Library::new("libpulse-simple.so.0")?;
            let new: Symbol<SimpleNew> = lib.get(b"pa_simple_new\0")?;
            let read: Symbol<SimpleRead> = lib.get(b"pa_simple_read\0")?;
            let free: Symbol<SimpleFree> = lib.get(b"pa_simple_free\0")?;
            let spec = SampleSpec { format: FLOAT32LE, rate: RATE, channels: 1 };
            let bytes = (HOP * 4) as u32;
            let attr = BufferAttr { maxlength: bytes * 8, tlength: !0, prebuf: !0, minreq: !0, fragsize: bytes };
            let mut err = 0;
            let pa = new(
                std::ptr::null(),
                c"Vivaz".as_ptr(),
                STREAM_RECORD,
                c"@DEFAULT_MONITOR@".as_ptr(),
                c"Visualizador".as_ptr(),
                &spec,
                std::ptr::null(),
                &attr,
                &mut err,
            );
            if pa.is_null() {
                anyhow::bail!(trf!("não foi possível conectar: {}", "could not connect: {}", pa_error(err)));
            }
            let mut analyzer = Analyzer::new();
            let mut chunk = [0f32; HOP];
            let mut result = Ok(());
            while !stop.load(Ordering::Relaxed) {
                if read(pa, chunk.as_mut_ptr().cast(), HOP * 4, &mut err) < 0 {
                    result = Err(anyhow::anyhow!(trf!("leitura interrompida: {}", "reading stopped: {}", pa_error(err))));
                    break;
                }
                let audio = analyzer.push(&chunk);
                *shared.lock().unwrap() = Shared { audio, updated: Instant::now() };
            }
            free(pa);
            result
        }
    }

    fn pa_error(code: c_int) -> String {
        // SAFETY: pa_strerror devolve uma string estática.
        unsafe {
            let Ok(lib) = Library::new("libpulse.so.0") else { return code.to_string() };
            let Ok(f) = lib.get::<unsafe extern "C" fn(c_int) -> *const c_char>(b"pa_strerror\0") else {
                return code.to_string();
            };
            let p = f(code);
            if p.is_null() { code.to_string() } else { CStr::from_ptr(p).to_string_lossy().into_owned() }
        }
    }

}

#[cfg(windows)]
mod wasapi {
    use super::*;
    use anyhow::{bail, Context};
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::sync::mpsc::{channel, RecvTimeoutError};

    /// No WASAPI, abrir a saída padrão como entrada captura o que está tocando.
    pub fn record(shared: &Mutex<Shared>, stop: &AtomicBool) -> Result<()> {
        let device = cpal::default_host().default_output_device().context(tr!("nenhuma saída de som", "no sound output"))?;
        let config = device.default_output_config()?;
        if config.sample_format() != cpal::SampleFormat::F32 {
            bail!(tr!("formato de áudio não suportado", "unsupported audio format"));
        }
        let channels = config.channels().max(1) as usize;
        let (tx, rx) = channel::<Vec<f32>>();
        let errors = tx.clone();
        let stream = device.build_input_stream(
            &config.into(),
            move |d: &[f32], _: &_| {
                let mono = d.chunks(channels).map(|c| c.iter().sum::<f32>() / channels as f32).collect();
                let _ = tx.send(mono);
            },
            move |_| drop(errors.send(vec![])), // vazio avisa que a saída mudou
            None,
        )?;
        stream.play()?;
        let mut analyzer = Analyzer::new();
        let mut pending: Vec<f32> = vec![];
        while !stop.load(Ordering::Relaxed) {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(d) if d.is_empty() => bail!(tr!("a saída de som mudou", "the sound output changed")),
                Ok(d) => pending.extend(d),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(e) => return Err(e.into()),
            }
            while pending.len() >= HOP {
                let audio = analyzer.push(&pending[..HOP]);
                pending.drain(..HOP);
                *shared.lock().unwrap() = Shared { audio, updated: Instant::now() };
            }
        }
        Ok(())
    }
}

struct Analyzer {
    /// Janela de Hann, calculada uma vez
    window: Vec<f32>,
    history: Vec<f32>,
    out: Audio,
}

impl Analyzer {
    fn new() -> Self {
        let window = (0..N).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()).collect();
        Self { window, history: vec![0.0; N], out: Audio::default() }
    }

    fn push(&mut self, chunk: &[f32]) -> Audio {
        self.history.drain(..chunk.len());
        self.history.extend_from_slice(chunk);
        // Silêncio prolongado: nada a calcular
        if self.out.volume < 1e-4 && self.history.iter().all(|x| *x == 0.0) && self.out.spectrum.iter().all(|v| *v < 1e-3) {
            self.out = Audio::default();
            return self.out.clone();
        }
        let mut re: Vec<f32> = self.history.iter().zip(&self.window).map(|(x, w)| x * w).collect();
        let mut im = vec![0.0; N];
        fft(&mut re, &mut im);
        for i in 0..BINS {
            // Janela de Hann tem ganho 0.5: uma senoide de amplitude 1 resulta em 1.
            let mag = re[i].hypot(im[i]) * 4.0 / N as f32;
            let db = 20.0 * mag.max(1e-9).log10();
            let v = ((db + 80.0) / 70.0).clamp(0.0, 1.0);
            // Sobe rápido e desce devagar
            let o = &mut self.out.spectrum[i];
            *o += (v - *o) * if v > *o { 0.6 } else { 0.12 };
        }
        for (o, x) in self.out.wave.iter_mut().zip(&self.history[N - BINS..]) {
            *o = (x * 0.5 + 0.5).clamp(0.0, 1.0);
        }
        let band = |lo: f32, hi: f32| {
            let bin = |hz: f32| ((hz * N as f32 / RATE as f32) as usize).min(BINS);
            let s = &self.out.spectrum[bin(lo).max(1)..bin(hi)];
            s.iter().sum::<f32>() / s.len() as f32
        };
        (self.out.bass, self.out.mid, self.out.treble) = (band(20.0, 200.0), band(200.0, 2000.0), band(2000.0, 10000.0));
        let rms = (chunk.iter().map(|x| x * x).sum::<f32>() / chunk.len() as f32).sqrt();
        self.out.volume += ((rms * 2.0).min(1.0) - self.out.volume) * 0.3;
        self.out.clone()
    }
}

/// FFT radix-2 no lugar; o tamanho deve ser potência de dois.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let shift = usize::BITS - n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> shift;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -std::f32::consts::TAU / len as f32;
        for k in 0..len / 2 {
            let (s, c) = (ang * k as f32).sin_cos();
            for a in (k..n).step_by(len) {
                let b = a + len / 2;
                let (tr, ti) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - tr, im[a] - ti);
                re[a] += tr;
                im[a] += ti;
            }
        }
        len *= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_peaks_at_its_frequency() {
        let mut a = Analyzer::new();
        let mut out = Audio::default();
        for c in 0..40 {
            let chunk: Vec<f32> = (0..HOP)
                .map(|i| (std::f32::consts::TAU * 1000.0 * (c * HOP + i) as f32 / RATE as f32).sin() * 0.1)
                .collect();
            out = a.push(&chunk);
        }
        let peak = (0..BINS).max_by(|a, b| out.spectrum[*a].total_cmp(&out.spectrum[*b])).unwrap();
        let expected = (1000.0 * N as f32 / RATE as f32).round() as usize;
        assert!(peak.abs_diff(expected) <= 1, "pico em {peak}, esperado {expected}");
        assert!(out.mid > out.treble && out.mid > out.bass);
    }
}
