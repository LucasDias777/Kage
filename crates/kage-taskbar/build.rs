//! Compila a peça do Windows 11 (`kage-taskbar-xaml`, uma DLL) para ela ir dentro do motor: o Kage continua
//! com dois arquivos, e quem atualiza pelo aplicativo recebe a peça junto.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let piece = here.join("../kage-taskbar-xaml");
    println!("cargo::rerun-if-changed={}", piece.join("src").display());
    println!("cargo::rerun-if-changed={}", piece.join("Cargo.toml").display());
    println!("cargo::rerun-if-changed={}", piece.join("build.rs").display());
    // Pasta própria: a do projeto está presa por esta compilação.
    let target = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("xaml");
    let mut cargo = Command::new(std::env::var("CARGO").expect("CARGO"));
    cargo.args(["build", "--release", "--manifest-path"]).arg(piece.join("Cargo.toml")).arg("--target-dir").arg(&target);
    // Lá dentro um erro nosso é segurado e o Explorer segue; com "abort", o do projeto, ele cairia junto.
    cargo.args(["--config", "profile.release.panic=\"unwind\""]);
    // O que o cargo de fora passou para este script não vale para o de dentro.
    for (name, _) in std::env::vars().filter(|(n, _)| n.starts_with("CARGO_") && n != "CARGO_HOME" || n == "RUSTFLAGS") {
        cargo.env_remove(name);
    }
    let status = cargo.status().expect("cargo da peça do Windows 11");
    assert!(status.success(), "a peça do Windows 11 não compilou");
    let dll = target.join("release/kage_taskbar_xaml.dll");
    // Na versão que se publica, a peça vai assinada: depois de embutida não dá mais.
    println!("cargo::rerun-if-env-changed=KAGE_ASSINAR");
    if std::env::var("KAGE_ASSINAR").is_ok_and(|v| v == "1") {
        let script = here.join("../../tools/assinar.ps1");
        println!("cargo::rerun-if-changed={}", script.display());
        let mut sign = Command::new("powershell");
        sign.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(script).arg(&dll);
        // Não vai para a saída do cargo, que leria as linhas como instruções.
        let output = sign.output().expect("powershell para assinar");
        assert!(output.status.success(), "a peça não foi assinada: {}", String::from_utf8_lossy(&output.stderr));
    }
    println!("cargo::rustc-env=KAGE_XAML_DLL={}", dll.display());
}
