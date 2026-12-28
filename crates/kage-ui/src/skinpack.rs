//! Pacotes de skin do Rainmeter: `.rmskin`, `.zip` ou a pasta já extraída. Abre, mostra o que tem
//! dentro e copia para a pasta de skins só o que foi escolhido.
//!
//! O pacote vem da internet: nada sai da pasta temporária, há limite de tamanho e programas
//! (`.exe`, `.dll`, scripts) ficam de fora. O Kage não carrega plugin nenhum.

use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use kage_core::{t, tf};
use kage_skins::{ini, rainmeter};

/// Extraído, um pacote de skins comum tem alguns MB; passou disto, há algo errado com ele.
const MAX_BYTES: u64 = 1 << 30;
const MAX_FILES: usize = 20_000;
const PROGRAMS: [&str; 12] = ["exe", "dll", "bat", "cmd", "com", "ps1", "vbs", "js", "scr", "msi", "lnk", "hta"];

/// Quanto da skin funciona no Kage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    Full,
    /// Uma medida não aparece (o IP de uma skin de rede, por exemplo); o resto sim.
    Partial,
    /// Nada do que ela mede funciona, ou ela nem abre.
    Doubtful,
}

impl Support {
    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "",
            Self::Partial => t("Parte não funciona"),
            Self::Doubtful => t("Pode não funcionar"),
        }
    }
}

pub struct PackSkin {
    /// `Painel\Clock`.
    pub config: String,
    pub ini: PathBuf,
    /// Se usa algo que o Kage não sabe rodar.
    pub support: Support,
    pub picked: bool,
    pub preview: PathBuf,
}

impl PackSkin {
    pub fn name(&self) -> &str {
        self.config.rsplit('\\').next().unwrap_or(&self.config)
    }
}

pub struct Pack {
    pub name: String,
    pub author: String,
    pub skins: Vec<PackSkin>,
    /// Pasta que contém os pacotes (o papel da `Skins`), onde o `@Resources` é achado.
    pub root: PathBuf,
    /// Pastas de primeiro nível que entram.
    suites: Vec<PathBuf>,
    /// Apagada quando o pacote é fechado.
    temp: PathBuf,
}

impl Drop for Pack {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.temp);
    }
}

/// Abre o pacote. Demora com arquivos grandes: chamar fora da thread da janela.
pub fn open(path: &Path, skins_path: &Path) -> Result<Pack, String> {
    open_in(path, skins_path, &std::env::temp_dir().join("Kage").join("pacotes"))
}

fn open_in(path: &Path, skins_path: &Path, work: &Path) -> Result<Pack, String> {
    // Sobras de um pacote que ficou aberto quando o Kage fechou.
    let _ = std::fs::remove_dir_all(work);
    let temp = work.join(format!("{:x}", kage_core::unix_now()));
    let stem = path.file_stem().map(|s| s.to_string_lossy().trim().to_string()).filter(|s| !s.is_empty()).ok_or(t("nome inválido"))?;
    let mut pack = Pack { name: stem.clone(), author: String::new(), skins: Vec::new(), root: PathBuf::new(), suites: Vec::new(), temp };
    let content = if path.is_dir() {
        if path.starts_with(skins_path) {
            return Err(t("Essa pasta já está entre as skins do Kage").into());
        }
        path.to_path_buf()
    } else {
        let content = pack.temp.join(safe_name(&stem));
        extract(path, &content)?;
        content
    };
    let (root, suites) = locate(&content, 0).ok_or(t("Não há nenhuma skin aí dentro"))?;
    if let Some(about) = child(&content, "RMSKIN.ini") {
        let get = |key: &str| read_ini(&about).iter().find(|s| s.name.eq_ignore_ascii_case("rmskin")).and_then(|s| s.get(key).map(str::to_string));
        pack.name = get("Name").filter(|n| !n.trim().is_empty()).unwrap_or(pack.name.clone());
        pack.author = get("Author").unwrap_or_default().trim().to_string();
    }
    for suite in &suites {
        let title = file_name(suite);
        let mut found = rainmeter::installed(suite);
        // Skin com o .ini direto na pasta do pacote.
        if let Some(ini) = first_ini(suite) {
            found.insert(0, (String::new(), ini));
        }
        for (config, ini) in found {
            let config = if config.is_empty() { title.clone() } else { format!("{title}\\{config}") };
            let support = match kage_skins::Skin::load(&ini, &root) {
                Err(_) => Support::Doubtful,
                Ok(skin) => match skin.unsupported_measures() {
                    (0, _) if skin.warnings.is_empty() => Support::Full,
                    (missing, total) if missing > 0 && missing == total => Support::Doubtful,
                    _ => Support::Partial,
                },
            };
            let preview = pack.temp.join("previas").join(format!("{}.png", pack.skins.len()));
            if pack.author.is_empty() {
                pack.author = author_of(&ini);
            }
            pack.skins.push(PackSkin { config, ini, support, picked: support != Support::Doubtful, preview });
        }
    }
    if pack.skins.is_empty() {
        return Err(t("Não há nenhuma skin aí dentro").into());
    }
    // Um pacote inteiro duvidoso: melhor deixar a pessoa escolher do que não marcar nada.
    if pack.skins.iter().all(|s| !s.picked) {
        pack.skins.iter_mut().for_each(|s| s.picked = true);
    }
    if suites.len() == 1 && child(&content, "RMSKIN.ini").is_none() {
        pack.name = file_name(&suites[0]);
    }
    (pack.root, pack.suites) = (root, suites);
    Ok(pack)
}

impl Pack {
    /// Copia as skins escolhidas e o que elas usam para a pasta de skins. Um arquivo que já existe
    /// lá e é diferente vai antes para `@Backup`. Devolve as configurações que entraram.
    pub fn install(&self, skins_path: &Path) -> Result<Vec<String>, String> {
        let backup = skins_path.join("@Backup").join(kage_core::unix_now().to_string());
        let mut folders: Vec<(PathBuf, bool)> =
            self.skins.iter().filter_map(|s| Some((s.ini.parent()?.to_path_buf(), s.picked))).collect();
        // A pasta mais funda primeiro: é ela que decide o que entra.
        folders.sort_by_key(|(f, _)| std::cmp::Reverse(f.components().count()));
        for suite in &self.suites {
            let mut files = Vec::new();
            walk(suite, &mut files).map_err(|e| e.to_string())?;
            for file in files {
                if folders.iter().find(|(f, _)| file.starts_with(f)).is_some_and(|(_, picked)| !picked) || is_program(&file) {
                    continue;
                }
                let relative = Path::new(suite.file_name().ok_or(t("pacote sem nome"))?)
                    .join(file.strip_prefix(suite).map_err(|e| e.to_string())?);
                put(&file, &skins_path.join(&relative), &backup.join(&relative))
                    .map_err(|e| tf("Não copiou {}: {}", &[&relative.display(), &e]))?;
            }
        }
        Ok(self.skins.iter().filter(|s| s.picked).map(|s| s.config.clone()).collect())
    }
}

fn put(from: &Path, to: &Path, backup: &Path) -> io::Result<()> {
    let new = std::fs::read(from)?;
    if to.is_file() {
        if std::fs::read(to)? == new {
            return Ok(());
        }
        std::fs::create_dir_all(backup.parent().unwrap_or(backup))?;
        std::fs::copy(to, backup)?;
    }
    std::fs::create_dir_all(to.parent().unwrap_or(to))?;
    std::fs::write(to, new)
}

/// Onde estão os pacotes: a pasta `Skins` do `.rmskin`, a própria pasta ou uma dentro dela.
fn locate(dir: &Path, depth: usize) -> Option<(PathBuf, Vec<PathBuf>)> {
    if let Some(skins) = child(dir, "Skins").filter(|p| p.is_dir()) {
        let suites: Vec<PathBuf> = folders(&skins);
        return (!suites.is_empty()).then_some((skins, suites));
    }
    let inside = folders(dir);
    let whole = || Some((dir.parent()?.to_path_buf(), vec![dir.to_path_buf()]));
    if first_ini(dir).is_some() || child(dir, "@Resources").is_some() || inside.iter().any(|f| first_ini(f).is_some()) {
        return whole();
    }
    // `Mond\Clock\Clock.ini`: cada pasta é um pacote. Um repositório baixado tem uma pasta por fora.
    let suites: Vec<PathBuf> = inside.iter().filter(|f| !rainmeter::installed(f).is_empty()).cloned().collect();
    let wrapped = inside.len() == 1 && (child(&inside[0], "Skins").is_some() || suites.is_empty());
    if wrapped && depth < 3 {
        return locate(&inside[0], depth + 1);
    }
    (!suites.is_empty()).then(|| (dir.to_path_buf(), suites))
}

fn extract(file: &Path, into: &Path) -> Result<(), String> {
    let mut source = std::fs::File::open(file).map_err(|e| tf("Não abriu o pacote: {}", &[&e]))?;
    let length = zip_length(&mut source).map_err(|e| e.to_string())?;
    let damaged = |_| t("O pacote está estragado ou não é um .zip nem um .rmskin").to_string();
    let mut archive = zip::ZipArchive::new(Window { source, length, at: 0 }).map_err(damaged)?;
    if archive.len() > MAX_FILES {
        return Err(t("O pacote tem arquivos demais").into());
    }
    let mut left = MAX_BYTES;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| tf("Não leu o pacote: {}", &[&e]))?;
        // `enclosed_name` recusa caminho absoluto e `..`: nada é gravado fora da pasta temporária.
        let Some(name) = entry.enclosed_name() else { continue };
        if !entry.is_file() || is_program(&name) {
            continue;
        }
        let target = into.join(name);
        std::fs::create_dir_all(target.parent().unwrap_or(into)).map_err(|e| e.to_string())?;
        let mut out = std::fs::File::create(&target).map_err(|e| e.to_string())?;
        // O tamanho escrito no pacote pode mentir: conta o que sai de fato.
        let written = io::copy(&mut entry.take(left + 1), &mut out).map_err(|e| tf("Não leu o pacote: {}", &[&e]))?;
        left = left.checked_sub(written).ok_or(t("O pacote é grande demais"))?;
    }
    Ok(())
}

/// O `.rmskin` é um zip com 16 bytes no fim: o tamanho do zip, um byte de opções e `RMSKIN\0`.
fn zip_length(file: &mut std::fs::File) -> io::Result<u64> {
    let total = file.seek(SeekFrom::End(0))?;
    if total < 16 {
        return Ok(total);
    }
    let mut end = [0u8; 16];
    file.seek(SeekFrom::Start(total - 16))?;
    file.read_exact(&mut end)?;
    Ok(if end.ends_with(b"RMSKIN\0") { total - 16 } else { total })
}

/// Só a parte do arquivo que é o zip.
struct Window {
    source: std::fs::File,
    length: u64,
    at: u64,
}

impl Read for Window {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let room = self.length.saturating_sub(self.at).min(buffer.len() as u64) as usize;
        self.source.seek(SeekFrom::Start(self.at))?;
        let n = self.source.read(&mut buffer[..room])?;
        self.at += n as u64;
        Ok(n)
    }
}

impl Seek for Window {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.length.checked_add_signed(n),
            SeekFrom::Current(n) => self.at.checked_add_signed(n),
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            walk(&entry.path(), files)?;
        } else if kind.is_file() {
            files.push(entry.path());
        }
        if files.len() > MAX_FILES {
            return Err(io::Error::other(t("arquivos demais")));
        }
    }
    Ok(())
}

/// Subpastas, sem as especiais (`@Resources`, `@Vault`, `.git`).
fn folders(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut found: Vec<PathBuf> =
        entries.flatten().map(|e| e.path()).filter(|p| p.is_dir() && !file_name(p).starts_with(['@', '.'])).collect();
    found.sort();
    found
}

fn first_ini(dir: &Path) -> Option<PathBuf> {
    let mut inis: Vec<PathBuf> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && has_extension(p, "ini") && !file_name(p).eq_ignore_ascii_case("RMSKIN.ini") && !file_name(p).eq_ignore_ascii_case("desktop.ini"))
        .collect();
    inis.sort_by_key(|p| file_name(p).to_uppercase());
    inis.into_iter().next()
}

fn child(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| file_name(p).eq_ignore_ascii_case(name))
}

fn read_ini(path: &Path) -> Vec<ini::Section> {
    std::fs::read(path).map(|bytes| ini::parse(&ini::decode(&bytes))).unwrap_or_default()
}

fn author_of(path: &Path) -> String {
    let sections = read_ini(path);
    let author = sections.iter().find(|s| s.name.eq_ignore_ascii_case("Metadata")).and_then(|s| s.get("Author"));
    author.unwrap_or_default().trim().to_string()
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

fn has_extension(path: &Path, wanted: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(wanted))
}

fn is_program(path: &Path) -> bool {
    PROGRAMS.iter().any(|p| has_extension(path, p))
}

/// O nome do arquivo vira o nome do pacote: `Mond_v2.1 (1)` serve, mas não um que comece com `@`.
fn safe_name(stem: &str) -> String {
    let clean = stem.trim_start_matches(['@', '.']).trim_end_matches(['.', ' ']);
    if clean.is_empty() { "Skins".into() } else { clean.into() }
}

/// Se o arquivo solto na janela é um pacote de skins.
pub fn is_pack(path: &Path) -> bool {
    has_extension(path, "rmskin") || has_extension(path, "zip")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const CLOCK: &str = "[Rainmeter]\nUpdate=1000\n[Metadata]\nAuthor=Fulano\n[MeasureTime]\nMeasure=Time\n[MeterTime]\nMeter=String\nMeasureName=MeasureTime\n";
    const SEARCH: &str = "[MeasureInput]\nMeasure=Plugin\nPlugin=AudioLevel\n[MeterA]\nMeter=String\nText=Buscar\n";

    const NETWORK: &str = "[MeasureIP]\nMeasure=WebParser\n[MeasureNetIn]\nMeasure=NetIn\n[MeterA]\nMeter=String\nMeasureName=MeasureNetIn\n";

    struct Sandbox(PathBuf);

    impl Sandbox {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("kage-pacote-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("Skins")).unwrap();
            Self(dir)
        }

        fn zip(&self, name: &str, files: &[(&str, &str)], rmskin: bool) -> PathBuf {
            let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            for (path, text) in files {
                zip.start_file(*path, options).unwrap();
                zip.write_all(text.as_bytes()).unwrap();
            }
            let mut bytes = zip.finish().unwrap().into_inner();
            if rmskin {
                let length = bytes.len() as u64;
                bytes.extend(length.to_le_bytes());
                bytes.push(0);
                bytes.extend(b"RMSKIN\0");
            }
            let path = self.0.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        }

        fn open(&self, path: &Path) -> Result<Pack, String> {
            open_in(path, &self.0.join("Skins"), &self.0.join("trabalho"))
        }

        fn installed(&self) -> Vec<String> {
            rainmeter::installed(&self.0.join("Skins")).into_iter().map(|(c, _)| c).collect()
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn rmskin_is_checked_and_only_the_chosen_go_in() {
        let s = Sandbox::new("rmskin");
        let file = s.zip(
            "Painel.rmskin",
            &[
                ("RMSKIN.ini", "[rmskin]\nName=Painel\nAuthor=Fulano\n"),
                ("Skins/Painel/Clock/Clock.ini", CLOCK),
                ("Skins/Painel/Google/Google.ini", SEARCH),
                ("Skins/Painel/Google/images/logo.png", "png"),
                ("Skins/Painel/Network/Network.ini", NETWORK),
                ("Skins/Painel/@Resources/fundo.png", "png"),
                ("Skins/Painel/Clock/ajuda.exe", "programa"),
                ("Plugins/64bit/AudioLevel.dll", "plugin"),
            ],
            true,
        );
        let pack = s.open(&file).unwrap();
        assert_eq!((pack.name.as_str(), pack.author.as_str()), ("Painel", "Fulano"));
        let seen: Vec<_> = pack.skins.iter().map(|k| (k.config.as_str(), k.name(), k.support, k.picked)).collect();
        assert_eq!(
            seen,
            [
                ("Painel\\Clock", "Clock", Support::Full, true),
                ("Painel\\Google", "Google", Support::Doubtful, false),
                ("Painel\\Network", "Network", Support::Partial, true)
            ]
        );
        let skins = s.0.join("Skins");
        assert_eq!(pack.install(&skins).unwrap(), ["Painel\\Clock", "Painel\\Network"]);
        assert_eq!(s.installed(), ["Painel\\Clock", "Painel\\Network"]);
        assert!(skins.join("Painel/@Resources/fundo.png").is_file(), "o que as skins usam vai junto");
        assert!(!skins.join("Painel/Google").exists(), "a que ficou de fora não vai");
        assert!(!skins.join("Painel/Clock/ajuda.exe").exists(), "programa nunca entra");
        let temp = pack.temp.clone();
        drop(pack);
        assert!(!temp.exists(), "a pasta temporária é apagada");
    }

    #[test]
    fn finds_the_skins_in_other_layouts() {
        let s = Sandbox::new("formatos");
        for (name, files, expected) in [
            ("Mond.zip", vec![("Mond/Clock/Clock.ini", CLOCK), ("Mond/@Resources/a.png", "x")], "Mond\\Clock"),
            ("Mond_v2.zip", vec![("Clock/Clock.ini", CLOCK), ("@Resources/a.png", "x")], "Mond_v2\\Clock"),
            ("repo.zip", vec![("repo-main/LEIA.md", "x"), ("repo-main/Skins/Sol/Hora/Hora.ini", CLOCK)], "Sol\\Hora"),
            ("solta.zip", vec![("Relogio.ini", CLOCK)], "solta"),
        ] {
            let pack = s.open(&s.zip(name, &files, false)).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(pack.skins.iter().map(|k| k.config.as_str()).collect::<Vec<_>>(), [expected], "{name}");
        }
        // Pasta já extraída: só ela é lida, não as vizinhas, e nada nela muda.
        let folder = s.0.join("Downloads/Sol");
        std::fs::create_dir_all(folder.join("Hora")).unwrap();
        std::fs::write(folder.join("Hora/Hora.ini"), CLOCK).unwrap();
        std::fs::create_dir_all(s.0.join("Downloads/Outra/X")).unwrap();
        std::fs::write(s.0.join("Downloads/Outra/X/x.ini"), CLOCK).unwrap();
        let pack = s.open(&folder).unwrap();
        assert_eq!(pack.install(&s.0.join("Skins")).unwrap(), ["Sol\\Hora"]);
        drop(pack);
        assert!(folder.join("Hora/Hora.ini").is_file());
        assert!(s.open(&s.0.join("Skins/Sol")).is_err(), "já está entre as skins");
    }

    #[test]
    fn a_bad_package_writes_nothing_outside() {
        let s = Sandbox::new("ruim");
        let evil = s.zip("ruim.zip", &[("../../fora.ini", CLOCK), ("A/B/b.ini", CLOCK)], false);
        let pack = s.open(&evil).unwrap();
        assert_eq!(pack.skins.len(), 1);
        assert!(!s.0.join("fora.ini").exists() && !s.0.join("trabalho/fora.ini").exists());
        drop(pack);
        let text = s.0.join("texto.zip");
        std::fs::write(&text, "isto não é um zip").unwrap();
        assert!(s.open(&text).err().unwrap().contains("estragado"));
        let empty = s.zip("fotos.zip", &[("foto.png", "x")], false);
        assert!(s.open(&empty).err().unwrap().contains("nenhuma skin"));
    }

    #[test]
    fn a_file_the_user_changed_goes_to_the_backup() {
        let s = Sandbox::new("backup");
        let skins = s.0.join("Skins");
        let file = s.zip("Mond.zip", &[("Mond/Clock/Clock.ini", CLOCK), ("Mond/Clock/a.txt", "novo")], false);
        s.open(&file).unwrap().install(&skins).unwrap();
        assert!(!skins.join("@Backup").exists(), "nada havia antes");
        std::fs::write(skins.join("Mond/Clock/a.txt"), "meu").unwrap();
        s.open(&file).unwrap().install(&skins).unwrap();
        assert_eq!(std::fs::read_to_string(skins.join("Mond/Clock/a.txt")).unwrap(), "novo");
        let kept: Vec<_> = std::fs::read_dir(skins.join("@Backup")).unwrap().flatten().collect();
        assert_eq!(std::fs::read_to_string(kept[0].path().join("Mond/Clock/a.txt")).unwrap(), "meu");
        assert!(!kept[0].path().join("Mond/Clock/Clock.ini").exists(), "o que é igual não vai");
        assert_eq!(s.installed(), ["Mond\\Clock"], "a cópia guardada não vira skin");
    }
}
