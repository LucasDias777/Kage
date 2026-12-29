//! Atualização pelo GitHub: compara a versão instalada com a última release pública do
//! repositório, baixa o `kage.exe` e o `kage-engine.exe` novos, confere tamanho e SHA-256 e troca
//! os da pasta do Kage. Não precisa de login: o repositório é público.
//!
//! A troca usa o fato de o Windows deixar renomear um .exe aberto: o atual vira `.old`, o novo
//! entra no lugar e é aberto uma vez para conferir que funciona neste PC. Se não abrir, o antigo
//! volta. Depois o motor e a janela reabrem na versão nova, que apaga os `.old`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub use kage_core::release::{Asset, REPO, Release, current_version, is_newer, latest};
use kage_core::{t, tf};
use kage_core::release::http_client;
use windows::Foundation::Uri;
use windows::Security::Cryptography::Core::{HashAlgorithmNames, HashAlgorithmProvider};
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Storage::Streams::IBuffer;
use windows::Web::Http::{HttpClient, HttpCompletionOption};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Shell::{
    IShellItem, IThumbnailCache, LocalThumbnailCache, SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify, SHCreateItemFromParsingName,
    WTS_FORCEEXTRACTION,
};
use windows_core::{Array, HSTRING};
use windows_future::{AsyncOperationProgressHandler, IAsyncOperationWithProgress};

/// Os dois arquivos que toda release precisa ter.
pub const FILES: [&str; 2] = ["kage.exe", "kage-engine.exe"];
/// Pasta temporária do download, dentro da pasta do Kage (mesmo disco, então a troca é um rename).
const STAGING: &str = ".atualizacao";
/// O `kage.exe` aberto com isto sai na hora, sem janela: é a conferência da versão recém-instalada.
pub const CHECK_ARG: &str = "--conferir";
/// Tempo para a versão nova responder; o antivírus pode ler o arquivo inteiro na primeira vez.
const CHECK_LIMIT: Duration = Duration::from_secs(30);

/// Pasta onde o Kage está instalado: a deste .exe.
pub fn install_dir() -> Option<PathBuf> {
    std::env::current_exe().ok()?.parent().map(Path::to_path_buf)
}

/// Cópia compilada pelo `cargo` (pasta `target`): ela se atualiza pelo código, não pelo GitHub.
pub fn is_dev_build(dir: &Path) -> bool {
    dir.components().any(|c| c.as_os_str().eq_ignore_ascii_case("target"))
}

/// Baixa os dois arquivos da release para a pasta temporária, conferindo cada um.
/// `progress` recebe os bytes já baixados e o total.
pub fn download(release: &Release, dir: &Path, progress: impl Fn(u64, u64) + Clone + Send + 'static) -> Result<Vec<PathBuf>, String> {
    let wanted: Vec<&Asset> = FILES
        .iter()
        .map(|name| release.assets.iter().find(|a| a.name.eq_ignore_ascii_case(name)))
        .collect::<Option<_>>()
        .ok_or_else(|| tf("a versão {} não tem os arquivos do Kage", &[&release.version]))?;
    let total: u64 = wanted.iter().map(|a| a.size).sum();
    let staging = dir.join(STAGING);
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|e| tf("a pasta do Kage não aceita gravação ({})", &[&e]))?;
    let client = http_client().map_err(|e| e.message())?;
    let mut done = 0u64;
    let mut out = Vec::new();
    for asset in wanted {
        let bytes = fetch(&client, asset, done, total, progress.clone())?;
        if bytes.len() as u64 != asset.size {
            return Err(tf("{} chegou incompleto ({} de {} bytes)", &[&asset.name, &bytes.len(), &asset.size]));
        }
        if let Some(expected) = &asset.sha256
            && sha256(&bytes)? != *expected
        {
            return Err(tf("{} não confere com o SHA-256 publicado", &[&asset.name]));
        }
        let path = staging.join(&asset.name);
        std::fs::write(&path, &bytes).map_err(|e| tf("não gravou {} ({})", &[&asset.name, &e]))?;
        done += asset.size;
        progress(done, total);
        out.push(path);
    }
    Ok(out)
}

fn fetch(client: &HttpClient, asset: &Asset, before: u64, total: u64, progress: impl Fn(u64, u64) + Send + 'static) -> Result<Vec<u8>, String> {
    let failed = |e: windows_core::Error| tf("o download de {} parou ({})", &[&asset.name, &e.message()]);
    let uri = Uri::CreateUri(&HSTRING::from(asset.url.as_str())).map_err(failed)?;
    let response = client.GetWithOptionAsync(&uri, HttpCompletionOption::ResponseHeadersRead).and_then(|op| op.join()).map_err(failed)?;
    let status = response.StatusCode().map(|s| s.0).unwrap_or(0);
    if !(200..300).contains(&status) {
        return Err(tf("o GitHub respondeu {} ao baixar {}", &[&status, &asset.name]));
    }
    let reading: IAsyncOperationWithProgress<IBuffer, u64> = response.Content().and_then(|c| c.ReadAsBufferAsync()).map_err(failed)?;
    let _ = reading.SetProgress(&AsyncOperationProgressHandler::new(move |_, read| {
        progress(before + *read, total);
        Ok(())
    }));
    let buffer = reading.join().map_err(failed)?;
    let mut bytes = Array::<u8>::new();
    CryptographicBuffer::CopyToByteArray(&buffer, &mut bytes).map_err(failed)?;
    Ok(bytes.to_vec())
}

fn sha256(bytes: &[u8]) -> Result<String, String> {
    let hash = (|| {
        let provider = HashAlgorithmProvider::OpenAlgorithm(&HashAlgorithmNames::Sha256()?)?;
        let digest = provider.HashData(&CryptographicBuffer::CreateFromByteArray(bytes)?)?;
        CryptographicBuffer::EncodeToHexString(&digest)
    })();
    hash.map(|h| h.to_string().to_ascii_lowercase()).map_err(|e| tf("não calculou o SHA-256 ({})", &[&e.message()]))
}

/// O `kage.exe` da pasta abre e responde?
pub fn check(dir: &Path) -> Result<(), String> {
    let mut process = Command::new(dir.join(FILES[0]))
        .arg(CHECK_ARG)
        .spawn()
        .map_err(|e| tf("a versão nova não abriu neste PC (erro {})", &[&e.raw_os_error().unwrap_or_default()]))?;
    let start = Instant::now();
    loop {
        match process.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(None) if start.elapsed() < CHECK_LIMIT => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = process.kill();
                let _ = process.wait();
                return Err(t("a versão nova não abriu neste PC").into());
            }
        }
    }
}

/// Troca os .exe da pasta pelos baixados e confere com `check`. Se algo falhar, os antigos voltam.
pub fn install(dir: &Path, downloaded: &[PathBuf], check: impl Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    let mut swapped: Vec<(PathBuf, PathBuf)> = Vec::new();
    let undo = |swapped: &[(PathBuf, PathBuf)]| {
        for (target, old) in swapped.iter().rev() {
            let _ = std::fs::remove_file(target);
            let _ = std::fs::rename(old, target);
        }
    };
    for new in downloaded {
        let Some(name) = new.file_name() else { continue };
        let target = dir.join(name);
        let old = free_old_name(&target);
        if target.exists()
            && let Err(e) = std::fs::rename(&target, &old)
        {
            undo(&swapped);
            return Err(tf("não conseguiu trocar {} ({})", &[&name.to_string_lossy(), &e]));
        }
        if let Err(e) = std::fs::rename(new, &target) {
            let _ = std::fs::rename(&old, &target);
            undo(&swapped);
            return Err(tf("não conseguiu trocar {} ({})", &[&name.to_string_lossy(), &e]));
        }
        swapped.push((target, old));
    }
    let _ = std::fs::remove_dir_all(dir.join(STAGING));
    check(dir).inspect_err(|_| undo(&swapped))
}

/// `kage.exe.old`, ou `kage.exe.1.old` se o anterior ainda estiver aberto e não sair.
fn free_old_name(target: &Path) -> PathBuf {
    let name = target.file_name().unwrap_or_default().to_string_lossy().to_string();
    let mut candidate = target.with_file_name(format!("{name}.old"));
    let mut n = 1;
    while candidate.exists() && std::fs::remove_file(&candidate).is_err() {
        candidate = target.with_file_name(format!("{name}.{n}.old"));
        n += 1;
    }
    candidate
}

/// Apaga o que sobrou da última atualização (os .exe antigos e downloads pela metade). O antigo
/// ainda pode estar fechando: insiste por alguns segundos, em segundo plano.
pub fn clean_leftovers() {
    let Some(dir) = install_dir() else { return };
    let _ = std::fs::remove_dir_all(dir.join(STAGING));
    std::thread::spawn(move || {
        for _ in 0..20 {
            if !remove_old(&dir, "") {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

/// O Windows guarda o ícone de cada programa. Avisado, ele lê de novo: sem isto, o Menu Iniciar e a barra
/// de tarefas continuariam com a logo da versão anterior.
pub fn refresh_icons() {
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    std::thread::spawn(|| {
        // O Windows ainda está relendo os ícones; antes disso, a miniatura sairia com o velho.
        std::thread::sleep(Duration::from_secs(2));
        let _ = redraw_in_start_menu();
    });
}

/// A lista de aplicativos do Menu Iniciar tem uma miniatura à parte, guardada no disco, que o aviso não
/// alcança. Sem atalho no Iniciar, o Kage não está nela e não há o que refazer.
fn redraw_in_start_menu() -> windows_core::Result<()> {
    let exe = std::env::current_exe()?;
    let name = HSTRING::from(format!(r"shell:AppsFolder\{}", exe.display()));
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let app: IShellItem = SHCreateItemFromParsingName(&name, None)?;
        let cache: IThumbnailCache = CoCreateInstance(&LocalThumbnailCache, None, CLSCTX_INPROC_SERVER)?;
        for size in [16, 32, 48, 96, 256] {
            cache.GetThumbnail(&app, size, WTS_FORCEEXTRACTION, None, None, None)?;
        }
    }
    Ok(())
}

/// Um `kage.exe` antigo ainda está aberto: o arquivo dele não sai da pasta.
pub fn old_window_running() -> bool {
    install_dir().is_some_and(|dir| remove_old(&dir, FILES[0]))
}

/// Apaga os `.old` cujo nome começa com `name`. Devolve verdadeiro se sobrou algum.
fn remove_old(dir: &Path, name: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    let mut left = false;
    for entry in entries.flatten() {
        let file = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if file.starts_with(name) && file.ends_with(".old") {
            left |= std::fs::remove_file(entry.path()).is_err();
        }
    }
    left
}

/// Quantas mudanças cabem no cartão, e a partir de que tamanho um "Assunto:" já diz tudo sozinho.
const HIGHLIGHTS: usize = 3;
const CLEAR_ALONE: usize = 20;

/// O começo das primeiras mudanças, para o cartão. `items` são as linhas da lista de novidades.
pub fn highlights<'a>(items: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let first_part = |item: &str| {
        let sentence = item.split(". ").next().unwrap_or(item);
        let subject = sentence.split(": ").next().unwrap_or(sentence);
        let short = if subject.chars().count() >= CLEAR_ALONE { subject } else { sentence };
        short.trim().trim_end_matches('.').to_string()
    };
    items.into_iter().map(first_part).filter(|t| !t.is_empty()).take(HIGHLIGHTS).collect()
}

/// As linhas de lista das notas já limpas por [`plain_notes`].
pub fn note_items(notes: &str) -> impl Iterator<Item = &str> {
    notes.lines().filter_map(|l| l.strip_prefix("•  "))
}

/// Markdown da release em texto simples para a janela: sem `#`, `**` e com "•" nas listas.
/// O que vem depois de um comentário `<!--` fica só na página da release (como instalar).
pub fn plain_notes(markdown: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for raw in markdown.lines().take_while(|l| !l.trim_start().starts_with("<!--")) {
        let line = raw.trim_end().replace("**", "").replace('`', "");
        let trimmed = line.trim_start();
        let text = if let Some(rest) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            format!("•  {rest}")
        } else {
            trimmed.trim_start_matches('#').trim_start().to_string()
        };
        if text.is_empty() && lines.last().is_none_or(|l: &String| l.is_empty()) {
            continue;
        }
        lines.push(text);
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_lose_markdown_marks() {
        let md = "## Novidades\n\n- **Player** sem atraso\n* `kage.exe` menor\n\n\nFim\n\n<!-- só na página -->\n## Como instalar\nBaixe o zip";
        assert_eq!(plain_notes(md), "Novidades\n\n•  Player sem atraso\n•  kage.exe menor\n\nFim");
    }

    #[test]
    fn dev_builds_are_detected_by_the_target_folder() {
        assert!(is_dev_build(Path::new(r"C:\code\Kage\target\release")));
        assert!(!is_dev_build(Path::new(r"C:\Users\x\AppData\Local\Programs\Kage")));
    }

    #[test]
    fn install_swaps_files_and_keeps_the_old_ones_aside() {
        let dir = std::env::temp_dir().join(format!("kage-update-test-{}", std::process::id()));
        let staging = dir.join(STAGING);
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(dir.join("kage.exe"), b"velho").unwrap();
        std::fs::write(staging.join("kage.exe"), b"novo").unwrap();
        install(&dir, &[staging.join("kage.exe")], |_| Ok(())).unwrap();
        assert_eq!(std::fs::read(dir.join("kage.exe")).unwrap(), b"novo");
        assert_eq!(std::fs::read(dir.join("kage.exe.old")).unwrap(), b"velho");
        assert!(!staging.exists());
        assert!(!remove_old(&dir, "kage.exe"));
        assert!(!dir.join("kage.exe.old").exists() && dir.join("kage.exe").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_new_version_that_does_not_open_gives_the_old_one_back() {
        let dir = std::env::temp_dir().join(format!("kage-update-undo-{}", std::process::id()));
        let staging = dir.join(STAGING);
        std::fs::create_dir_all(&staging).unwrap();
        for name in FILES {
            std::fs::write(dir.join(name), b"velho").unwrap();
            std::fs::write(staging.join(name), b"novo").unwrap();
        }
        let failed = install(&dir, &FILES.map(|n| staging.join(n)), check);
        assert!(failed.is_err_and(|e| e.contains("não abriu")), "um texto não é um programa");
        for name in FILES {
            assert_eq!(std::fs::read(dir.join(name)).unwrap(), b"velho", "{name}");
        }
        assert!(!remove_old(&dir, ""), "não sobra .old");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_card_gets_the_start_of_the_first_changes() {
        let notes = plain_notes("## Título\n\n- Carrossel: os wallpapers trocam sozinhos. Passa por tudo.\n- Trocar de wallpaper não pisca mais: um some enquanto o outro aparece.\n- Terceira.\n- Quarta.");
        assert_eq!(
            highlights(note_items(&notes)),
            ["Carrossel: os wallpapers trocam sozinhos", "Trocar de wallpaper não pisca mais", "Terceira"]
        );
        assert!(highlights(note_items("sem lista")).is_empty());
    }
}
