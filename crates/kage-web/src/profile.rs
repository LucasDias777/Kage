//! A pasta de dados de cada navegador.
//!
//! Duas páginas ao mesmo tempo (uma em cada monitor) são dois processos. Se dividissem a pasta, o WebView2
//! usaria um navegador só para os dois, e o fim de um derrubaria a página do outro. Cada um pega a primeira
//! pasta livre: com uma página só, é sempre a mesma, e o cache dela vale na próxima vez.

use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct Profile {
    pub folder: PathBuf,
    /// Enquanto aberta, ninguém mais usa a pasta. O Windows a fecha até se o processo cair.
    _lock: File,
}

impl Profile {
    /// A dos wallpapers, que fica para a próxima vez.
    pub fn wallpaper(root: &Path) -> io::Result<Self> {
        Self::claim(root, "pagina")
    }

    /// A de uma foto: começa vazia, e quem a usou chama [`Self::discard`].
    pub fn photo(root: &Path) -> io::Result<Self> {
        let profile = Self::claim(root, "foto")?;
        profile.empty();
        Ok(profile)
    }

    fn claim(root: &Path, name: &str) -> io::Result<Self> {
        std::fs::create_dir_all(root)?;
        let mut refused = None;
        for n in 1..=32 {
            match OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(root.join(format!("{name}-{n}.em-uso"))) {
                Ok(lock) => return Ok(Self { folder: root.join(format!("{name}-{n}")), _lock: lock }),
                Err(e) => refused = Some(e),
            }
        }
        Err(refused.unwrap_or_else(|| io::ErrorKind::ResourceBusy.into()))
    }

    /// Apaga os dados, já com o navegador fechado. O antivírus e o próprio Windows às vezes seguram um
    /// arquivo por um instante; se não der, a próxima foto tenta de novo.
    pub fn discard(self) {
        for _ in 0..10 {
            if self.empty() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn empty(&self) -> bool {
        match std::fs::remove_dir_all(&self.folder) {
            Ok(()) => true,
            Err(e) => e.kind() == io::ErrorKind::NotFound,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_browser_has_its_own_folder_and_the_first_one_is_reused() {
        let root = std::env::temp_dir().join(format!("kage-perfil-{}", std::process::id()));
        let (one, two) = (Profile::wallpaper(&root).unwrap(), Profile::wallpaper(&root).unwrap());
        assert_ne!(one.folder, two.folder);
        let first = one.folder.clone();
        drop(one);
        assert_eq!(Profile::wallpaper(&root).unwrap().folder, first);
        assert!(!Profile::photo(&root).unwrap().folder.starts_with(&first));
        drop(two);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_photo_starts_empty_and_leaves_nothing() {
        let root = std::env::temp_dir().join(format!("kage-foto-{}", std::process::id()));
        let photo = Profile::photo(&root).unwrap();
        let (folder, inside) = (photo.folder.clone(), photo.folder.join("Default"));
        std::fs::create_dir_all(&inside).unwrap();
        drop(photo);
        // Sobrou de um processo que caiu.
        let photo = Profile::photo(&root).unwrap();
        assert!(photo.folder == folder && !folder.exists());
        std::fs::create_dir_all(&inside).unwrap();
        photo.discard();
        assert!(!folder.exists());
        let _ = std::fs::remove_dir_all(root);
    }
}
