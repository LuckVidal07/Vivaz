//! Idioma dos textos: português ou inglês.
//!
//! As duas versões ficam lado a lado, em `tr!` e `trf!`; assim nenhum texto entra sem tradução.

use crate::config::Language;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    OnceLock,
};

/// Texto nas duas línguas: português e inglês.
pub type Pair = [&'static str; 2];

static ENGLISH: AtomicBool = AtomicBool::new(false);

/// Escolhe entre o texto em português e o em inglês.
macro_rules! tr {
    ($pt:expr, $en:expr $(,)?) => {
        if $crate::lang::english() { $en } else { $pt }
    };
}

/// Como `format!`, com um modelo por língua.
macro_rules! trf {
    ($pt:literal, $en:literal $(, $($arg:tt)*)?) => {
        if $crate::lang::english() { format!($en $(, $($arg)*)?) } else { format!($pt $(, $($arg)*)?) }
    };
}

pub(crate) use {tr, trf};

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

pub fn pick(p: Pair) -> &'static str {
    p[usize::from(english())]
}

pub fn set(l: Language) {
    static SYSTEM: OnceLock<bool> = OnceLock::new();
    let on = match l {
        Language::Auto => *SYSTEM.get_or_init(|| !system_is_portuguese()),
        Language::Pt => false,
        Language::En => true,
    };
    ENGLISH.store(on, Ordering::Relaxed);
}

#[cfg(windows)]
fn system_is_portuguese() -> bool {
    const LANG_PORTUGUESE: u16 = 0x16;
    // SAFETY: sem parâmetros; a língua principal está nos dez bits de baixo.
    unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff == LANG_PORTUGUESE }
}

#[cfg(unix)]
fn system_is_portuguese() -> bool {
    portuguese(|k| std::env::var(k).ok())
}

/// Mesma ordem do gettext: `LANGUAGE` é uma lista, e só vale se houver uma localidade definida.
#[cfg(unix)]
fn portuguese(var: impl Fn(&str) -> Option<String>) -> bool {
    let get = |k| var(k).filter(|v| !v.is_empty());
    let Some(locale) = ["LC_ALL", "LC_MESSAGES", "LANG"].into_iter().find_map(get) else { return false };
    if locale == "C" || locale.starts_with("C.") || locale == "POSIX" {
        return false;
    }
    get("LANGUAGE").unwrap_or(locale).to_lowercase().starts_with("pt")
}

#[cfg(all(test, unix))]
mod tests {
    #[test]
    fn follows_the_system_locale() {
        let pt = |vars: &[(&str, &str)]| super::portuguese(|k| vars.iter().find(|v| v.0 == k).map(|v| v.1.into()));
        assert!(pt(&[("LANG", "pt_BR.UTF-8")]) && pt(&[("LANG", "pt_PT")]));
        assert!(!pt(&[]) && !pt(&[("LANG", "en_US.UTF-8")]) && !pt(&[("LANG", "de_DE.UTF-8")]));
        assert!(!pt(&[("LANG", "pt_BR.UTF-8"), ("LC_MESSAGES", "en_US.UTF-8")]));
        assert!(!pt(&[("LANG", "pt_BR.UTF-8"), ("LANGUAGE", "en_US:pt_BR")]));
        assert!(!pt(&[("LANG", "pt_BR.UTF-8"), ("LC_ALL", "C.UTF-8"), ("LANGUAGE", "pt_BR")]));
        assert!(pt(&[("LANG", "en_US.UTF-8"), ("LC_ALL", ""), ("LANGUAGE", "pt_BR:en")]));
    }
}
