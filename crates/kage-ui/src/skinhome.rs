//! A casa das skins. Até a 0.9.0 elas ficavam na pasta do Rainmeter (`Documentos\Rainmeter\Skins`);
//! agora moram com o resto do Kage, em `%APPDATA%\Kage\Skins`. A mudança é feita uma vez, ao abrir.

use std::path::{Path, PathBuf};

use kage_core::Config;
use kage_skins::{bundled, rainmeter};

/// A pasta padrão do Rainmeter.
pub fn rainmeter_default() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Documents").join("Rainmeter").join("Skins")
}

/// Traz as skins de `old` para `new` e acerta o caminho das que estão no config. O pacote do Kage
/// vem sempre; os outros, só com `everything` (sem o Rainmeter no PC, foi o Kage que os pôs lá).
/// Devolve se o config mudou.
pub fn move_in(config: &mut Config, old: &Path, new: &Path, everything: bool) -> bool {
    if old == new {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(old) else { return false };
    for folder in entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let Some(name) = folder.file_name() else { continue };
        let target = new.join(name);
        // Já há um pacote com este nome na casa nova: o antigo fica onde está, por segurança.
        if (everything || bundled::is_suite(&folder)) && !target.exists() {
            relocate(&folder, &target);
        }
    }
    let mut changed = false;
    for item in &mut config.skins.items {
        let Ok(relative) = item.ini.strip_prefix(old) else { continue };
        let moved = new.join(relative);
        if moved.is_file() {
            item.ini = moved;
            changed = true;
        }
    }
    // Só saem se ficaram vazias.
    if std::fs::remove_dir(old).is_ok()
        && let Some(parent) = old.parent().filter(|p| p.ends_with("Rainmeter"))
    {
        let _ = std::fs::remove_dir(parent);
    }
    changed
}

/// As skins instaladas: as da casa do Kage e as do Rainmeter, quando ele existe. Nome repetido vale o da casa.
pub fn installed(home: &Path, rainmeter: Option<&Path>) -> Vec<(String, PathBuf)> {
    let mut found = rainmeter::installed(home);
    if let Some(folder) = rainmeter {
        let others = rainmeter::installed(folder);
        let own: Vec<String> = found.iter().map(|(config, _)| config.to_lowercase()).collect();
        found.extend(others.into_iter().filter(|(config, _)| !own.contains(&config.to_lowercase())));
        found.sort_by_key(|(config, _)| config.to_uppercase());
    }
    found
}

/// Move a pasta. Com um arquivo dela em uso (o motor desenhando a skin) ou em outro disco, copia e
/// apaga o que der; se a cópia falhar, nada muda.
fn relocate(from: &Path, to: &Path) {
    if let Some(parent) = to.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if std::fs::rename(from, to).is_ok() {
        return;
    }
    if copy_tree(from, to).is_ok() {
        let _ = std::fs::remove_dir_all(from);
    } else {
        let _ = std::fs::remove_dir_all(to);
    }
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kage_core::SkinEntry;

    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("kage-casa-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("Rainmeter\\Skins")).unwrap();
            Self(root)
        }
        fn old(&self) -> PathBuf {
            self.0.join("Rainmeter\\Skins")
        }
        fn new_home(&self) -> PathBuf {
            self.0.join("Kage\\Skins")
        }
        fn skin(&self, relative: &str, text: &str) -> PathBuf {
            let path = self.old().join(relative);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn with(inis: &[&Path]) -> Config {
        let mut config = Config::default();
        config.skins.items = inis.iter().map(|ini| SkinEntry { ini: ini.to_path_buf(), active: true, ..Default::default() }).collect();
        config
    }

    #[test]
    fn kage_suite_moves_with_user_edits_and_rainmeter_skins_stay() {
        let t = Temp::new("com-rainmeter");
        bundled::install(&t.old(), false).unwrap();
        let clock = bundled::clock_ini(&t.old());
        std::fs::write(&clock, "mexido pelo usuário").unwrap();
        let mond = t.skin("Mond\\Clock\\Clock.ini", "[Rainmeter]");
        let mut config = with(&[&clock, &mond]);
        assert!(move_in(&mut config, &t.old(), &t.new_home(), false));
        let moved = bundled::clock_ini(&t.new_home());
        assert_eq!(config.skins.items[0].ini, moved);
        assert_eq!(std::fs::read_to_string(&moved).unwrap(), "mexido pelo usuário");
        assert_eq!(config.skins.items[1].ini, mond, "a skin do Rainmeter fica com ele");
        assert!(mond.is_file() && !t.old().join("Kage").exists());
        assert!(!move_in(&mut config, &t.old(), &t.new_home(), false), "a mudança é uma vez só");
        let all = installed(&t.new_home(), Some(&t.old()));
        assert!(all.iter().any(|(c, _)| c == "Mond\\Clock") && all.iter().any(|(c, _)| c == bundled::CLOCK_CONFIG));
    }

    #[test]
    fn without_rainmeter_everything_moves_and_the_old_folder_goes_away() {
        let t = Temp::new("sem-rainmeter");
        bundled::install(&t.old(), false).unwrap();
        let painel = t.skin("Painel\\Rede\\Rede.ini", "[Rainmeter]");
        let mut config = with(&[&painel]);
        assert!(move_in(&mut config, &t.old(), &t.new_home(), true));
        assert_eq!(config.skins.items[0].ini, t.new_home().join("Painel\\Rede\\Rede.ini"));
        assert!(!t.0.join("Rainmeter").exists(), "a pasta vazia do Rainmeter sai");
    }

    #[test]
    fn a_file_in_use_does_not_lose_the_skin() {
        let t = Temp::new("em-uso");
        bundled::install(&t.old(), false).unwrap();
        let clock = bundled::clock_ini(&t.old());
        // Aberto sem deixar apagar nem renomear, como um programa que está lendo.
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&clock).unwrap();
        let mut config = with(&[&clock]);
        assert!(move_in(&mut config, &t.old(), &t.new_home(), false));
        assert!(config.skins.items[0].ini.is_file() && config.skins.items[0].ini.starts_with(t.new_home()));
        drop(held);
    }

    #[test]
    fn same_name_in_both_places_counts_once() {
        let t = Temp::new("repetida");
        bundled::install(&t.old(), false).unwrap();
        bundled::install(&t.new_home(), false).unwrap();
        let all = installed(&t.new_home(), Some(&t.old()));
        assert_eq!(all.len(), bundled::SKINS.len());
        assert!(all.iter().all(|(_, ini)| ini.starts_with(t.new_home())));
    }
}
