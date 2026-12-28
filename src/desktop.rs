//! Diferenças entre ambientes gráficos.

use std::ffi::CStr;

/// Nome da superfície no layer-shell. O KWin decide por ele o tipo da janela: com outro nome, "mostrar a
/// área de trabalho" esconderia o papel de parede junto com as janelas. Nos demais, identifica o Vivaz.
pub fn namespace() -> &'static CStr {
    let kde = std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| is_kde(&d));
    if kde { c"desktop" } else { c"vivaz" }
}

fn is_kde(desktops: &str) -> bool {
    desktops.split(':').any(|d| d.eq_ignore_ascii_case("kde"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn recognizes_kde() {
        assert!(super::is_kde("KDE"));
        assert!(super::is_kde("CachyOS:KDE"));
        assert!(!super::is_kde("Hyprland"));
        assert!(!super::is_kde(""));
    }
}
