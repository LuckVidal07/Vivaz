//! Pastas do programa. `VIVAZ_HOME` reúne todas num só lugar (modo portátil e testes).

use std::path::PathBuf;

fn portable(sub: &str) -> Option<PathBuf> {
    std::env::var_os("VIVAZ_HOME").filter(|v| !v.is_empty()).map(|v| PathBuf::from(v).join(sub))
}

pub fn config() -> PathBuf {
    portable("config").or_else(|| Some(dirs::config_dir()?.join("vivaz"))).unwrap_or_else(|| "vivaz-config".into())
}

pub fn data() -> PathBuf {
    portable("dados").or_else(|| Some(dirs::data_dir()?.join("vivaz"))).unwrap_or_else(|| "vivaz-dados".into())
}

pub fn cache() -> PathBuf {
    portable("cache").or_else(|| Some(dirs::cache_dir()?.join("vivaz"))).unwrap_or_else(|| "vivaz-cache".into())
}

/// Sem pasta de sessão, usa a de cache, que pertence ao usuário (ao contrário de /tmp).
pub fn socket() -> PathBuf {
    match dirs::runtime_dir().filter(|_| portable("").is_none()) {
        Some(d) => d.join("vivaz.sock"),
        None => cache().join("vivaz.sock"),
    }
}
