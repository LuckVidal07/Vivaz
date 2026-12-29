//! Acesso aos arquivos de um wallpaper: `scene.pkg`, pasta do item, instalação do
//! Wallpaper Engine (se houver) e substitutos próprios para o que faltar.

use crate::lang::{tr, trf};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::{
    collections::{BTreeSet, HashMap},
    fs::File,
    path::{Component, Path, PathBuf},
    sync::Mutex,
};

/// Posição e tamanho de cada arquivo no pacote
type Index = HashMap<String, (u64, usize)>;

pub struct Assets {
    pkg: Option<(File, Index)>,
    dirs: Vec<PathBuf>,
    pub missing: Mutex<BTreeSet<String>>,
}

fn read_at(f: &File, buf: &mut [u8], at: u64) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::FileExt::read_exact_at(f, buf, at);
    #[cfg(windows)]
    {
        let mut done = 0;
        while done < buf.len() {
            match std::os::windows::fs::FileExt::seek_read(f, &mut buf[done..], at + done as u64)? {
                0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                n => done += n,
            }
        }
        Ok(())
    }
}

/// Lê a tabela de arquivos de um `scene.pkg`.
fn read_index(f: &File) -> Result<Index> {
    let len = f.metadata()?.len();
    let mut pos = 0u64;
    let mut take = |n: usize| -> Result<Vec<u8>> {
        if n as u64 > len.saturating_sub(pos) || n > 1 << 16 {
            bail!(tr!("pacote corrompido", "corrupted package"));
        }
        let mut b = vec![0; n];
        read_at(f, &mut b, pos)?;
        pos += n as u64;
        Ok(b)
    };
    let int = |take: &mut dyn FnMut(usize) -> Result<Vec<u8>>| -> Result<u32> {
        Ok(u32::from_le_bytes(take(4)?.try_into().unwrap()))
    };
    let n = int(&mut take)? as usize;
    if !take(n)?.starts_with(b"PKGV") {
        bail!(tr!("não é um pacote do Wallpaper Engine", "not a Wallpaper Engine package"));
    }
    let count = int(&mut take)?;
    let mut list = Vec::new();
    for _ in 0..count {
        let n = int(&mut take)? as usize;
        let name = String::from_utf8_lossy(&take(n)?).into_owned();
        list.push((name, int(&mut take)? as u64, int(&mut take)? as usize));
    }
    list.into_iter()
        .map(|(name, off, size)| {
            if pos + off + size as u64 > len {
                bail!(trf!("pacote truncado em {name}", "package truncated at {name}"));
            }
            Ok((name, (pos + off, size)))
        })
        .collect()
}

impl Assets {
    pub fn open(root: &Path, engine: Option<PathBuf>) -> Result<Self> {
        let pkg = ["scene.pkg", "gifscene.pkg"].iter().map(|n| root.join(n)).find(|p| p.is_file());
        let pkg = match pkg {
            Some(p) => {
                let f = File::open(&p)?;
                let idx = read_index(&f).with_context(|| trf!("lendo {}", "reading {}", p.display()))?;
                Some((f, idx))
            }
            None => None,
        };
        let dirs = std::iter::once(root.to_path_buf()).chain(engine).collect();
        Ok(Self { pkg, dirs, missing: Mutex::default() })
    }

    /// Nomes no pacote com este começo e fim, já sem eles.
    pub fn packed(&self, prefix: &str, suffix: &str) -> Vec<String> {
        let Some((_, idx)) = &self.pkg else { return vec![] };
        let mut v: Vec<_> = idx.iter().filter_map(|(k, e)| Some((e.1, k.strip_prefix(prefix)?.strip_suffix(suffix)?))).collect();
        // As maiores primeiro, para as threads terminarem juntas
        v.sort_by(|a, b| b.cmp(a));
        v.into_iter().map(|(_, n)| n.to_string()).collect()
    }

    pub fn read_packed(&self, name: &str) -> Option<Vec<u8>> {
        let (f, idx) = self.pkg.as_ref()?;
        let (off, len) = idx.get(name)?;
        let mut b = vec![0; *len];
        read_at(f, &mut b, *off).ok().map(|_| b)
    }

    pub fn find(&self, name: &str) -> Option<Vec<u8>> {
        if let Some(b) = self.read_packed(name) {
            return Some(b);
        }
        let rel = Path::new(name);
        if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            return None;
        }
        self.dirs
            .iter()
            .find_map(|d| std::fs::read(d.join(rel)).ok())
            .or_else(|| builtin(name).map(|s| s.as_bytes().to_vec()))
    }

    pub fn get(&self, name: &str) -> Result<Vec<u8>> {
        self.find(name).ok_or_else(|| {
            self.missing.lock().unwrap().insert(name.into());
            anyhow::anyhow!(trf!("arquivo ausente: {name}", "missing file: {name}"))
        })
    }

    pub fn text(&self, name: &str) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.get(name)?).replace('\r', "").trim_start_matches('\u{feff}').to_string())
    }

    pub fn json(&self, name: &str) -> Result<Value> {
        serde_json::from_str(&self.text(name)?).with_context(|| trf!("JSON inválido em {name}", "invalid JSON in {name}"))
    }
}

/// Funções auxiliares que os shaders incluem, para quando não há instalação do Wallpaper Engine.
fn builtin(name: &str) -> Option<&'static str> {
    Some(match name {
        "shaders/common.h" => include_str!("glsl/common.h"),
        "shaders/common_blending.h" => include_str!("glsl/common_blending.h"),
        "shaders/common_blur.h" => include_str!("glsl/common_blur.h"),
        "shaders/common_composite.h" => include_str!("glsl/common_composite.h"),
        "shaders/common_perspective.h" => include_str!("glsl/common_perspective.h"),
        "shaders/common_fragment.h" | "shaders/common_vertex.h" => "",
        _ => return None,
    })
}

/// Números de um campo: 1, "1 2 3" ou true.
pub fn nums(v: &Value) -> Vec<f32> {
    match v {
        Value::Number(n) => vec![n.as_f64().unwrap_or(0.0) as f32],
        Value::Bool(b) => vec![*b as u8 as f32],
        Value::String(s) => s.split_whitespace().map_while(|x| x.parse().ok()).collect(),
        Value::Array(a) => a.iter().flat_map(nums).collect(),
        Value::Object(o) => o.get("value").map(nums).unwrap_or_default(),
        Value::Null => vec![],
    }
}

pub fn num(v: &Value, default: f32) -> f32 {
    nums(v).first().copied().unwrap_or(default)
}

/// Vetor de três componentes; um número sozinho vale para todas.
pub fn vec3(v: &Value, default: [f32; 3]) -> [f32; 3] {
    match nums(v)[..] {
        [] => default,
        [a] => [a; 3],
        [a, b] => [a, b, default[2]],
        [a, b, c, ..] => [a, b, c],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reads_package_and_rejects_garbage() {
        let d = std::env::temp_dir().join(format!("vivaz-pkg-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut b = Vec::new();
        let s = |b: &mut Vec<u8>, t: &str| {
            b.extend((t.len() as u32).to_le_bytes());
            b.extend(t.as_bytes());
        };
        s(&mut b, "PKGV0001");
        b.extend(1u32.to_le_bytes());
        s(&mut b, "a.txt");
        b.extend(0u32.to_le_bytes());
        b.extend(3u32.to_le_bytes());
        b.extend(b"abc");
        std::fs::File::create(d.join("scene.pkg")).unwrap().write_all(&b).unwrap();
        let a = Assets::open(&d, None).unwrap();
        assert_eq!(a.get("a.txt").unwrap(), b"abc");
        assert!(a.get("../a").is_err());
        b.truncate(b.len() - 1);
        std::fs::write(d.join("scene.pkg"), &b).unwrap();
        assert!(Assets::open(&d, None).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn parses_numbers() {
        assert_eq!(vec3(&"1 2 3".into(), [0.0; 3]), [1.0, 2.0, 3.0]);
        assert_eq!(vec3(&serde_json::json!({"value": 2}), [0.0; 3]), [2.0; 3]);
    }
}
