//! "Iniciar com o Windows": a entrada `Kage` em HKCU\...\Run aponta para o motor.
//! Só muda quando o usuário liga ou desliga a opção na janela.

use std::path::Path;

use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows_core::{HSTRING, w};

const RUN_KEY: windows_core::PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE: windows_core::PCWSTR = w!("Kage");

/// Desligado na lista de inicialização do Windows (Gerenciador de Tarefas ou Configurações). A entrada
/// continua lá, e o Windows a ignora. O primeiro byte ímpar quer dizer desligado.
pub fn is_blocked() -> bool {
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
    let mut mark = [0u8; 12];
    let mut size = mark.len() as u32;
    let read = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key, VALUE, RRF_RT_REG_BINARY, None, Some(mark.as_mut_ptr().cast()), Some(&mut size))
    };
    read.is_ok() && mark[0] & 1 == 1
}

/// O Kage abre com o Windows: a entrada aponta para este motor e o Windows não a está segurando.
pub fn is_enabled(engine: &Path) -> bool {
    registered().is_some_and(|command| points_to(&command, engine)) && !is_blocked()
}

/// O que está na entrada.
fn registered() -> Option<String> {
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    let into = Some(text.as_mut_ptr().cast());
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, RRF_RT_REG_SZ, None, into, Some(&mut size)) }.ok().ok()?;
    let len = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    Some(String::from_utf16_lossy(&text[..len]))
}

/// Mudando a pasta do Kage de lugar, a entrada fica apontando para onde ele não está mais.
fn points_to(command: &str, engine: &Path) -> bool {
    let same = |a: &str| a.replace('/', "\\").to_lowercase();
    same(command.trim().trim_matches('"')) == same(&engine.display().to_string())
}

pub fn set(enabled: bool, engine: &Path) -> Result<(), String> {
    let result = unsafe {
        if enabled {
            let command = HSTRING::from(format!("\"{}\"", engine.display()));
            let bytes = (command.len() + 1) * 2;
            RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE, REG_SZ.0, Some(command.as_ptr().cast()), bytes as u32)
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, VALUE)
        }
    };
    if result.is_ok() || !enabled { Ok(()) } else { Err(format!("o Windows recusou: {result:?}")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_left_behind_by_a_moved_folder_does_not_count() {
        let engine = Path::new(r"C:\Programas\Kage\kage-engine.exe");
        assert!(points_to(r#""C:\Programas\Kage\kage-engine.exe""#, engine));
        assert!(points_to(r"c:/programas/kage/KAGE-ENGINE.EXE", engine));
        assert!(!points_to(r#""C:\Antiga\Kage\kage-engine.exe""#, engine));
        assert!(!points_to("", engine));
    }
}
