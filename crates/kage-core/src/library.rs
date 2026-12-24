//! Os arquivos da biblioteca. Ao entrar, o arquivo sai da pasta onde estava e vai para a pasta do
//! Kage; ao sair da biblioteca, volta para a pasta de origem.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// `%APPDATA%\Kage\Biblioteca`.
pub fn dir() -> PathBuf {
    crate::data_dir().join("Biblioteca")
}

/// Se o arquivo está na pasta do Kage. Os wallpapers adicionados antes de o Kage guardar os
/// arquivos continuam onde sempre estiveram, e removê-los só tira da lista.
pub fn owns(path: &Path, library: &Path) -> bool {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    lower(path).starts_with(lower(library))
}

/// Traz o arquivo para a pasta do Kage. Devolve onde ele ficou.
pub fn bring_in(file: &Path, library: &Path) -> Result<PathBuf, String> {
    bring_in_showing(file, library, &mut |_, _| {})
}

/// O mesmo, contando quanto já foi copiado (bytes prontos, total) quando ele vem de outro disco.
pub fn bring_in_showing(file: &Path, library: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<PathBuf, String> {
    if owns(file, library) {
        return Ok(file.to_path_buf());
    }
    std::fs::create_dir_all(library).map_err(|e| e.to_string())?;
    let target = free_name(library, file);
    move_file(file, &target, progress).map_err(|e| e.to_string())?;
    Ok(target)
}

/// Para onde o arquivo foi ao sair da biblioteca.
#[derive(Clone, Debug, PartialEq)]
pub struct Returned {
    pub path: PathBuf,
    /// A pasta de origem não existe mais (ou não é conhecida) e o arquivo foi para outra.
    pub elsewhere: bool,
}

/// Devolve o arquivo à pasta de origem. Sem ela, vai para `fallback`. Se lá já existe o mesmo
/// arquivo (mesmo conteúdo), a cópia do Kage só é apagada; se é outro com o mesmo nome, o que
/// volta ganha um número.
pub fn send_back(file: &Path, origin: Option<&Path>, fallback: &Path) -> Result<Returned, String> {
    let home = origin.filter(|o| o.parent().is_some_and(Path::is_dir));
    let wanted = match home {
        Some(origin) => origin.to_path_buf(),
        None => fallback.join(origin.unwrap_or(file).file_name().ok_or("arquivo sem nome")?),
    };
    let elsewhere = home.is_none();
    if same_content(file, &wanted).unwrap_or(false) {
        std::fs::remove_file(file).map_err(|e| e.to_string())?;
        return Ok(Returned { path: wanted, elsewhere });
    }
    let folder = wanted.parent().ok_or("pasta de destino inválida")?;
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let target = free_name(folder, &wanted);
    move_file(file, &target, &mut |_, _| {}).map_err(|e| e.to_string())?;
    Ok(Returned { path: target, elsewhere })
}

/// Espera o arquivo ficar livre: o motor pode levar um instante para soltar o vídeo que estava na
/// tela. Falso quando o tempo acaba com ele ainda em uso.
pub fn wait_until_free(file: &Path, limit: Duration) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    let started = Instant::now();
    loop {
        // Abrir sem dividir com ninguém só dá certo quando nenhum programa está com o arquivo.
        let free = std::fs::OpenOptions::new().read(true).share_mode(0).open(file);
        match free {
            Ok(_) => return true,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return true,
            Err(_) if started.elapsed() >= limit => return false,
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Apaga o que sobrou de uma cópia interrompida (o Kage fechado no meio). O original dela continua
/// na pasta de onde vinha: só sai de lá com a cópia completa.
pub fn clean_leftovers(library: &Path) {
    let Ok(entries) = std::fs::read_dir(library) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().is_some_and(|e| e == PARTIAL) {
            let _ = std::fs::remove_file(path);
        }
    }
}

const PARTIAL: &str = "parcial";

/// Nome livre na pasta: "chuva.mp4", "chuva (2).mp4", "chuva (3).mp4"...
fn free_name(folder: &Path, file: &Path) -> PathBuf {
    let name = file.file_name().unwrap_or_default();
    let first = folder.join(name);
    if !first.exists() {
        return first;
    }
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let ext = file.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|n| folder.join(format!("{stem} ({n}){ext}"))).find(|p| !p.exists()).expect("sempre há um número livre")
}

/// Move o arquivo. No mesmo disco é instantâneo; entre discos copia, confere o tamanho e só então
/// apaga o de antes.
fn move_file(from: &Path, to: &Path, progress: &mut dyn FnMut(u64, u64)) -> io::Result<()> {
    const NOT_SAME_DEVICE: i32 = 17;
    match std::fs::rename(from, to) {
        Err(e) if e.raw_os_error() == Some(NOT_SAME_DEVICE) => copy_and_remove(from, to, progress),
        other => other,
    }
}

/// Copia aos pedaços, para dizer quanto falta, e guarda a data do original.
fn copy(from: &Path, to: &Path, progress: &mut dyn FnMut(u64, u64)) -> io::Result<u64> {
    let mut source = std::fs::File::open(from)?;
    let about = source.metadata()?;
    let mut target = std::fs::File::create(to)?;
    let mut piece = vec![0u8; 4 << 20];
    let mut done = 0;
    loop {
        let n = source.read(&mut piece)?;
        if n == 0 {
            break;
        }
        target.write_all(&piece[..n])?;
        done += n as u64;
        progress(done, about.len());
    }
    if let Ok(modified) = about.modified() {
        let _ = target.set_modified(modified);
    }
    target.sync_all()?;
    Ok(done)
}

fn copy_and_remove(from: &Path, to: &Path, progress: &mut dyn FnMut(u64, u64)) -> io::Result<()> {
    let mut partial = to.as_os_str().to_owned();
    partial.push(format!(".{PARTIAL}"));
    let partial = PathBuf::from(partial);
    let copied = copy(from, &partial, progress).and_then(|size| {
        if size != std::fs::metadata(from)?.len() {
            return Err(io::Error::other("a cópia ficou incompleta"));
        }
        std::fs::rename(&partial, to)
    });
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    // O de antes não saiu (em uso, só leitura): fica tudo como estava, sem duas cópias.
    std::fs::remove_file(from).inspect_err(|_| {
        let _ = std::fs::remove_file(to);
    })
}

fn same_content(a: &Path, b: &Path) -> io::Result<bool> {
    if std::fs::metadata(a)?.len() != std::fs::metadata(b)?.len() {
        return Ok(false);
    }
    let mut a = std::fs::File::open(a)?;
    let mut b = std::fs::File::open(b)?;
    let (mut x, mut y) = (vec![0u8; 1 << 20], vec![0u8; 1 << 20]);
    loop {
        let n = a.read(&mut x)?;
        if n == 0 {
            return Ok(true);
        }
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pasta só deste teste, apagada no fim.
    struct Sandbox(PathBuf);

    impl Sandbox {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("kage-biblioteca-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            for folder in ["Downloads", "Wallpaper", "Biblioteca"] {
                std::fs::create_dir_all(root.join(folder)).unwrap();
            }
            Self(root)
        }

        fn file(&self, path: &str, content: &str) -> PathBuf {
            let path = self.0.join(path);
            std::fs::write(&path, content).unwrap();
            path
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_file_moves_in_and_goes_back_to_the_folder_it_came_from() {
        let s = Sandbox::new("ida-e-volta");
        let (library, downloads) = (s.0.join("Biblioteca"), s.0.join("Downloads"));
        for folder in ["Downloads", "Wallpaper"] {
            let origin = s.file(&format!("{folder}/Chuva à noite.mp4"), folder);
            let inside = bring_in(&origin, &library).unwrap();
            assert!(!origin.exists(), "saiu da pasta de origem");
            assert!(owns(&inside, &library) && inside.is_file());
            let back = send_back(&inside, Some(&origin), &downloads).unwrap();
            assert_eq!(back, Returned { path: origin.clone(), elsewhere: false });
            assert!(!inside.exists(), "saiu da pasta do Kage");
            assert_eq!(std::fs::read_to_string(&origin).unwrap(), folder, "é o mesmo arquivo");
        }
    }

    #[test]
    fn same_name_never_overwrites() {
        let s = Sandbox::new("mesmo-nome");
        let library = s.0.join("Biblioteca");
        let a = bring_in(&s.file("Downloads/v.mp4", "um"), &library).unwrap();
        let b = bring_in(&s.file("Wallpaper/v.mp4", "dois"), &library).unwrap();
        assert_eq!(b.file_name().unwrap(), "v (2).mp4");
        // Enquanto o vídeo estava no Kage, outro com o mesmo nome apareceu em Downloads.
        s.file("Downloads/v.mp4", "outro");
        let back = send_back(&a, Some(&s.0.join("Downloads/v.mp4")), &library).unwrap();
        assert_eq!(back.path, s.0.join("Downloads/v (2).mp4"));
        assert_eq!(std::fs::read_to_string(s.0.join("Downloads/v.mp4")).unwrap(), "outro");
        // O que ganhou número ao entrar volta com o nome de antes.
        let back = send_back(&b, Some(&s.0.join("Wallpaper/v.mp4")), &library).unwrap();
        assert_eq!(back.path, s.0.join("Wallpaper/v.mp4"));
    }

    #[test]
    fn an_identical_file_already_in_place_is_not_duplicated() {
        let s = Sandbox::new("identico");
        let origin = s.file("Wallpaper/v.mp4", "igual");
        let inside = s.file("Biblioteca/v.mp4", "igual");
        let back = send_back(&inside, Some(&origin), &s.0.join("Downloads")).unwrap();
        assert_eq!(back, Returned { path: origin.clone(), elsewhere: false });
        assert!(origin.is_file() && !inside.exists());
        assert_eq!(std::fs::read_dir(s.0.join("Wallpaper")).unwrap().count(), 1);
    }

    #[test]
    fn without_the_origin_folder_it_goes_to_the_fallback() {
        let s = Sandbox::new("sem-origem");
        let downloads = s.0.join("Downloads");
        let gone = s.0.join("Pendrive/v.mp4");
        let back = send_back(&s.file("Biblioteca/v (2).mp4", "x"), Some(&gone), &downloads).unwrap();
        assert_eq!(back, Returned { path: downloads.join("v.mp4"), elsewhere: true });
        let back = send_back(&s.file("Biblioteca/w.mp4", "y"), None, &downloads).unwrap();
        assert_eq!(back, Returned { path: downloads.join("w.mp4"), elsewhere: true });
    }

    #[test]
    fn a_file_in_use_stays_where_it_is() {
        use std::os::windows::fs::OpenOptionsExt;
        let s = Sandbox::new("em-uso");
        let file = s.file("Downloads/v.mp4", "tocando");
        // Como o Media Foundation abre o vídeo: os outros só podem ler.
        let open = std::fs::OpenOptions::new().read(true).share_mode(1).open(&file).unwrap();
        assert!(!wait_until_free(&file, Duration::from_millis(150)));
        assert!(bring_in(&file, &s.0.join("Biblioteca")).is_err());
        assert!(file.is_file());
        assert_eq!(std::fs::read_dir(s.0.join("Biblioteca")).unwrap().count(), 0);
        drop(open);
        assert!(wait_until_free(&file, Duration::from_millis(150)));
        assert!(wait_until_free(&s.0.join("nao-existe.mp4"), Duration::ZERO));
    }

    #[test]
    fn moving_between_disks_copies_checks_and_removes() {
        let s = Sandbox::new("discos");
        let from = s.file("Downloads/v.mp4", "conteúdo");
        let to = s.0.join("Biblioteca/v.mp4");
        let modified = std::fs::metadata(&from).unwrap().modified().unwrap();
        let mut seen = Vec::new();
        copy_and_remove(&from, &to, &mut |done, total| seen.push((done, total))).unwrap();
        assert!(seen.last().is_some_and(|(done, total)| done == total && *total > 0), "conta até o fim: {seen:?}");
        assert_eq!(std::fs::metadata(&to).unwrap().modified().unwrap(), modified, "a data do original fica");
        assert!(!from.exists());
        assert_eq!(std::fs::read_to_string(&to).unwrap(), "conteúdo");
        let rest = s.file("Biblioteca/w.mp4.parcial", "metade");
        clean_leftovers(&s.0.join("Biblioteca"));
        assert!(!rest.exists() && to.exists());
    }

    #[test]
    fn ownership_ignores_case() {
        let library = Path::new(r"C:\Users\A\AppData\Roaming\Kage\Biblioteca");
        assert!(owns(Path::new(r"c:\users\a\appdata\roaming\kage\biblioteca\v.mp4"), library));
        assert!(!owns(Path::new(r"C:\Users\A\Downloads\v.mp4"), library));
        assert!(!owns(Path::new(r"C:\Users\A\AppData\Roaming\Kage\Biblioteca2\v.mp4"), library));
    }
}
