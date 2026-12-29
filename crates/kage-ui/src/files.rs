//! Entrada e saída de arquivos e páginas da biblioteca. O trabalho roda em outra thread, porque um vídeo
//! grande vindo de outro disco e uma página abrindo demoram, e o resultado volta para a janela por um canal.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use kage_core::web::{Address, Failure};
use kage_core::{MediaKind, library, t, tf, wallpaper_id, web};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FOF_WANTNUKEWARNING, FOLDERID_Downloads,
    KF_FLAG_DEFAULT, SHFILEOPSTRUCTW, SHFileOperationW, SHGetKnownFolderPath,
};
use windows_core::PCWSTR;

use crate::skinpack::Pack;
use crate::{engine, webpage};

/// Tempo para o motor soltar o vídeo ou a página que estava na tela.
const RELEASE_WAIT: Duration = Duration::from_secs(15);

/// Como o wallpaper sai da biblioteca.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Leave {
    /// "Remover da biblioteca": volta para a pasta de origem.
    Back,
    /// "Mover para a Lixeira".
    Trash,
}

pub enum Done {
    /// Quanto do arquivo já foi copiado (0 a 1). `row` é a linha dele no modal "Adicionar".
    Copying { row: usize, share: f32 },
    /// Um arquivo entrou. `origin` é onde ele estava; sem ela, ficou no lugar (em uso, por exemplo).
    Added { row: usize, path: PathBuf, origin: Option<PathBuf> },
    AddFinished { added: usize, kept: usize },
    /// A vez desta página: ela está sendo aberta, sem aparecer.
    OpeningPage { row: usize },
    /// A página entrou. Sem `title`, ela não abriu agora: fica com o nome do endereço e sem foto.
    PageAdded { row: usize, path: PathBuf, title: Option<String> },
    PageRefused { row: usize, reason: String },
    /// Nova foto de uma página da biblioteca. `asked`: foi a pessoa que pediu.
    PageShot { id: String, asked: bool, shot: Result<String, Failure> },
    /// O que o navegador guardava saiu do disco (ou não: ele estava aberto).
    PagesCleared(bool),
    /// O arquivo saiu: já pode sumir da biblioteca.
    Left { id: String, message: String },
    /// Não deu: o wallpaper continua na biblioteca.
    Failed { id: String, message: String },
    /// Pacote de skins aberto para conferir.
    PackOpened(Result<Pack, String>),
    /// As skins escolhidas estão na pasta de skins (ou o motivo de não estarem).
    PackInstalled(Result<Vec<String>, String>),
}

pub struct Jobs {
    sender: Sender<Done>,
    pub receiver: Receiver<Done>,
}

impl Default for Jobs {
    fn default() -> Self {
        let (sender, receiver) = channel();
        Self { sender, receiver }
    }
}

impl Jobs {
    /// Traz os arquivos para a pasta do Kage; o primeiro é a linha `first` do modal. `notify` roda a
    /// cada resultado posto no canal.
    pub fn add(&self, files: Vec<PathBuf>, first: usize, notify: impl Fn() + Send + 'static) {
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let (mut added, mut kept) = (0, 0);
            for (row, file) in files.into_iter().enumerate().map(|(i, f)| (first + i, f)) {
                let _ = sender.send(Done::Copying { row, share: 0.0 });
                notify();
                let mut told = 0;
                let mut progress = |done: u64, total: u64| {
                    // Uma porcentagem por aviso basta para a barra andar.
                    let percent = done * 100 / total.max(1);
                    if percent != told {
                        told = percent;
                        let _ = sender.send(Done::Copying { row, share: percent as f32 / 100.0 });
                        notify();
                    }
                };
                let done = match library::bring_in_showing(&file, &library::dir(), &mut progress) {
                    Ok(path) => Done::Added { row, origin: (path != file).then_some(file), path },
                    // Em uso ou sem permissão: entra na biblioteca sem sair de onde está.
                    Err(_) => {
                        kept += 1;
                        Done::Added { row, path: file, origin: None }
                    }
                };
                added += 1;
                let _ = sender.send(done);
                notify();
            }
            let _ = sender.send(Done::AddFinished { added, kept });
            notify();
        });
    }

    /// Guarda o endereço de cada página e a abre uma vez, sem mostrar, para a foto e o título. Uma por vez:
    /// cada uma é um navegador inteiro.
    pub fn add_pages(&self, pages: Vec<Address>, first: usize, notify: impl Fn() + Send + 'static) {
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let mut added = 0;
            for (row, address) in pages.into_iter().enumerate().map(|(i, a)| (first + i, a)) {
                let _ = sender.send(Done::OpeningPage { row });
                notify();
                let done = match add_page(&address) {
                    Ok((path, title)) => {
                        added += 1;
                        Done::PageAdded { row, path, title }
                    }
                    Err(reason) => Done::PageRefused { row, reason },
                };
                let _ = sender.send(done);
                notify();
            }
            let _ = sender.send(Done::AddFinished { added, kept: 0 });
            notify();
        });
    }

    /// Abre de novo páginas que já estão na biblioteca (id e atalho) para refazer a foto. Sem `asked`, só as
    /// que ainda não têm uma.
    pub fn shoot_pages(&self, pages: Vec<(String, PathBuf)>, asked: bool, notify: impl Fn() + Send + 'static) {
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            for (id, path) in pages {
                let picture = crate::thumbnail_file(&id);
                if asked || !picture.is_file() {
                    let shot = engine::shoot_page(&path, &picture);
                    let _ = sender.send(Done::PageShot { id, asked, shot });
                    notify();
                }
            }
        });
    }

    /// Apaga cookies e cache das páginas.
    pub fn clear_pages(&self, notify: impl Fn() + Send + 'static) {
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let _ = sender.send(Done::PagesCleared(clear_folder(&web::data_folder(), RELEASE_WAIT)));
            notify();
        });
    }

    pub fn open_pack(&self, path: PathBuf, skins_path: PathBuf, notify: impl Fn() + Send + 'static) {
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let _ = sender.send(Done::PackOpened(crate::skinpack::open(&path, &skins_path)));
            notify();
        });
    }

    pub fn install_pack(&self, pack: Pack, skins_path: PathBuf, notify: impl Fn() + Send + 'static) {
        let sender = self.sender.clone();
        std::thread::spawn(move || {
            let _ = sender.send(Done::PackInstalled(pack.install(&skins_path)));
            notify();
        });
    }

    /// Tira o arquivo da biblioteca, esperando o motor soltá-lo se ele estava na tela.
    pub fn leave(&self, w: &kage_core::Wallpaper, how: Leave, notify: impl Fn() + Send + 'static) {
        let sender = self.sender.clone();
        let w = w.clone();
        std::thread::spawn(move || {
            let done = match leave(&w, how) {
                Ok(message) => Done::Left { id: w.id, message },
                Err(message) => Done::Failed { id: w.id, message },
            };
            let _ = sender.send(done);
            notify();
        });
    }
}

/// O atalho na pasta do Kage, a foto dele e o título.
fn add_page(address: &Address) -> Result<(PathBuf, Option<String>), String> {
    let path = web::write_shortcut(&library::dir(), address).map_err(|e| tf("Não guardou o endereço: {}", &[&e]))?;
    match engine::shoot_page(&path, &crate::thumbnail_file(&wallpaper_id(&path))) {
        Ok(title) => Ok((path, Some(title))),
        // Pode ser só a internet, que volta: entra assim mesmo.
        Err(Failure::Network | Failure::Crashed) => Ok((path, None)),
        Err(why @ (Failure::Refused | Failure::NoRuntime)) => {
            let _ = std::fs::remove_file(&path);
            Err(webpage::problem(why).into())
        }
    }
}

/// Apaga uma pasta inteira ou nada. Ela muda de nome antes: com um arquivo aberto lá dentro o Windows não
/// deixa, e o navegador não perde metade do que guardou. `limit`: quanto esperar ele fechar.
fn clear_folder(folder: &Path, limit: Duration) -> bool {
    let leaving = folder.with_extension("apagar");
    // De uma limpeza interrompida.
    let _ = std::fs::remove_dir_all(&leaving);
    let started = Instant::now();
    while folder.exists() && std::fs::rename(folder, &leaving).is_err() {
        if started.elapsed() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = std::fs::remove_dir_all(&leaving);
    !leaving.exists()
}

fn leave(w: &kage_core::Wallpaper, how: Leave) -> Result<String, String> {
    let title = &w.title;
    if !w.path.exists() {
        return Ok(tf("{} saiu da biblioteca (o arquivo já não estava no disco)", &[&title]));
    }
    // O atalho de uma página não tem para onde voltar. Vai para a Lixeira porque pode ter sido posto na pasta
    // pela própria pessoa.
    if how == Leave::Back && w.kind == MediaKind::Web && library::owns(&w.path, &library::dir()) {
        return to_trash(&w.path).map(|_| tf("{} saiu da biblioteca", &[&title]));
    }
    // Adicionado antes de o Kage guardar os arquivos: ele nunca saiu da pasta de origem.
    if how == Leave::Back && !library::owns(&w.path, &library::dir()) {
        return Ok(tf("{} saiu da biblioteca. O arquivo continua em {}", &[&title, &folder_name(&w.path)]));
    }
    if !library::wait_until_free(&w.path, RELEASE_WAIT) {
        return Err(tf("{} está aberto em outro programa. Feche e tente de novo.", &[&title]));
    }
    match how {
        Leave::Back => library::send_back(&w.path, w.origin.as_deref(), &downloads())
            .map(|r| match r.elsewhere && w.origin.is_some() {
                true => tf("A pasta de origem não existe mais: {} foi para {}", &[&title, &folder_name(&r.path)]),
                false => tf("{} voltou para {}", &[&title, &folder_name(&r.path)]),
            })
            .map_err(|e| tf("Não devolveu {}: {}", &[&title, &e])),
        Leave::Trash => to_trash(&w.path).map(|_| tf("{} foi para a Lixeira", &[&title])),
    }
}

/// Nome da pasta onde o arquivo está ("Downloads").
fn folder_name(file: &Path) -> String {
    let folder = file.parent().unwrap_or(file);
    folder.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| folder.display().to_string())
}

fn downloads() -> PathBuf {
    unsafe {
        if let Ok(path) = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None) {
            let text = path.to_string();
            CoTaskMemFree(Some(path.0 as *const _));
            if let Ok(text) = text {
                return PathBuf::from(text);
            }
        }
    }
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_default().join("Downloads")
}

/// Manda para a Lixeira do Windows. Onde não há Lixeira (pendrive, rede), o Windows pergunta antes
/// de apagar de vez.
fn to_trash(file: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    // Lista de caminhos terminada por dois zeros.
    let from: Vec<u16> = file.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut operation = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT | FOF_WANTNUKEWARNING).0 as u16,
        ..Default::default()
    };
    let code = unsafe { SHFileOperationW(&mut operation) };
    match file.exists() {
        false => Ok(()),
        true if operation.fAnyOperationsAborted.as_bool() => Err(t("Nada foi apagado").into()),
        true => Err(tf("O Windows não moveu para a Lixeira (código {})", &[&code])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearing_the_pages_is_all_or_nothing() {
        use std::os::windows::fs::OpenOptionsExt;
        let folder = std::env::temp_dir().join(format!("kage-navegador-{}", std::process::id()));
        assert!(clear_folder(&folder, Duration::ZERO), "nunca abriu uma página");
        std::fs::create_dir_all(folder.join("EBWebView/Default")).unwrap();
        for name in ["a", "EBWebView/Default/Cookies"] {
            std::fs::write(folder.join(name), "x").unwrap();
        }
        // Aberto como o navegador abre: os outros podem ler, escrever e apagar.
        let open = std::fs::OpenOptions::new().read(true).share_mode(7).open(folder.join("EBWebView/Default/Cookies")).unwrap();
        assert!(!clear_folder(&folder, Duration::from_millis(50)));
        assert!(folder.join("a").is_file() && folder.join("EBWebView/Default/Cookies").is_file(), "nada saiu");
        drop(open);
        assert!(clear_folder(&folder, Duration::from_secs(5)));
        assert!(!folder.exists() && !folder.with_extension("apagar").exists());
    }
}
