//! Ajustes do alocador, para o programa devolver ao sistema a memória que não usa mais.

/// Chamar antes de criar threads.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn setup() {
    // SAFETY: só altera parâmetros do alocador da glibc.
    unsafe {
        // O padrão é até 8 áreas por núcleo, e cada uma retém o que as threads liberaram
        libc::mallopt(libc::M_ARENA_MAX, 4);
        // Valor fixo: sem isto o limite sobe sozinho e as texturas lidas passam a ficar retidas
        libc::mallopt(libc::M_MMAP_THRESHOLD, 256 << 10);
    }
}

/// Devolve ao sistema as páginas livres. Leva alguns milissegundos: não chamar a cada quadro.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn trim() {
    // SAFETY: a glibc permite chamar de qualquer thread.
    unsafe { libc::malloc_trim(0) };
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn setup() {}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub fn trim() {}
