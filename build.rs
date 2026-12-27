fn main() {
    // include_dir! não avisa o cargo quando os arquivos embutidos mudam.
    println!("cargo:rerun-if-changed=wallpapers");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Declara suporte a DPI por monitor e às janelas em camadas usadas na área de trabalho.
        embed_manifest::embed_manifest(embed_manifest::new_manifest("Vivaz.App")).expect("manifesto do Windows");
        icon();
    }
}
/// Ícone do executável. Sem o `windres`, o programa compila igual, só sem ícone no Explorer.
fn icon() {
    println!("cargo:rerun-if-changed=icones/vivaz.ico");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ico = std::fs::canonicalize("icones/vivaz.ico").expect("icones/vivaz.ico");
    let (rc, obj) = (out.join("icone.rc"), out.join("icone.o"));
    std::fs::write(&rc, format!("1 ICON \"{}\"\n", ico.display().to_string().replace('\\', "/"))).unwrap();
    for tool in ["x86_64-w64-mingw32-windres", "windres"] {
        let run = std::process::Command::new(tool).arg(&rc).arg("-O").arg("coff").arg("-o").arg(&obj).status();
        if run.is_ok_and(|s| s.success()) {
            println!("cargo:rustc-link-arg-bins={}", obj.display());
            return;
        }
    }
    println!("cargo:warning=windres não encontrado: o executável ficará sem ícone");
}
