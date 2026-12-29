//! O papel de parede do próprio Windows: guarda o que a pessoa tinha, põe a imagem do Kage em cada
//! monitor e devolve tudo depois.
//!
//! O `IDesktopWallpaper` não tem DLL: quem responde é o Explorer, em outro processo. Com ele travado ou
//! reiniciando, a chamada demora ou falha, por isso nada daqui roda no laço do vídeo (veja `still`).
//!
//! O que a pessoa tinha fica em `anterior.json`, gravado antes de qualquer troca. A imagem dela é copiada
//! junto: o Windows guarda uma cópia só, a do papel de parede de agora, e quem já apagou a foto original
//! ficaria sem ela no momento em que o Kage pusesse a dele.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{COLORREF, E_FAIL, RECT, S_OK};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    DESKTOP_SLIDESHOW_OPTIONS, DESKTOP_WALLPAPER_POSITION, DSS_SLIDESHOW, DWPOS_FILL, DWPOS_SPAN, DWPOS_TILE,
    DesktopWallpaper, IDesktopWallpaper, ILFree, SHCreateShellItemArrayFromIDLists, SHParseDisplayName,
    SIGDN_DESKTOPABSOLUTEPARSING,
};
use windows_core::{Error, HSTRING, Interface, PWSTR, Result};

use crate::log;

/// O arquivo com o que a pessoa tinha.
const SAVED: &str = "anterior.json";
/// Começo do nome de cada tipo de arquivo da pasta: a imagem do Kage, a cópia da imagem da pessoa e a cor lisa.
const PICTURE: &str = "quadro-";
const COPY: &str = "antes-";
const COLOR: &str = "cor-";

/// Um monitor ligado, como o `IDesktopWallpaper` o conhece.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// Caminho do dispositivo (`\\?\DISPLAY#DELA222#...`).
    pub id: String,
    pub rect: RECT,
}

/// Apresentação de slides do Windows: as imagens, ou só a pasta delas.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Slideshow {
    pub items: Vec<String>,
    pub options: i32,
    /// Tempo de cada imagem, em milissegundos.
    pub tick: u32,
}

/// O papel de parede do Windows. Nos testes é um de mentira.
pub trait Desktop {
    /// Os monitores ligados.
    fn screens(&self) -> Result<Vec<Screen>>;
    /// O arquivo que o monitor mostra; vazio quando é cor lisa.
    fn picture(&self, monitor: &str) -> Result<String>;
    /// Sem monitor: a mesma imagem em todos.
    fn set_picture(&self, monitor: Option<&str>, file: &Path) -> Result<()>;
    fn position(&self) -> Result<i32>;
    fn set_position(&self, position: i32) -> Result<()>;
    fn color(&self) -> Result<u32>;
    fn set_color(&self, color: u32) -> Result<()>;
    fn slideshow(&self) -> Result<Option<Slideshow>>;
    fn set_slideshow(&self, show: &Slideshow) -> Result<()>;
    /// Só a cor de fundo, sem imagem nenhuma.
    fn hide_pictures(&self) -> Result<()>;
}

/// O que havia num monitor antes do Kage.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Before {
    /// Vazio quando era cor lisa.
    picture: String,
    copy: Option<PathBuf>,
}

/// Um monitor com a imagem do Kage.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Held {
    monitor: String,
    /// `None` quando não se sabe mais o que era (o registro se perdeu com a imagem do Kage no lugar).
    before: Option<Before>,
    file: PathBuf,
    /// O wallpaper, o encaixe e as cores da imagem: enquanto não mudam, ela não é refeita.
    key: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    screens: Vec<Held>,
    position: i32,
    color: u32,
    slideshow: Option<Slideshow>,
    /// O Kage trocou a posição (ela vale para todos os monitores).
    position_changed: bool,
}

/// Imagem nova de um monitor, já gravada.
pub struct New {
    pub monitor: String,
    pub key: String,
    pub file: PathBuf,
}

/// Como devolver o que havia num monitor.
#[derive(Clone, Debug, PartialEq)]
enum Back {
    Picture(PathBuf),
    Color,
}

impl Saved {
    /// Um arquivo estragado vale como nada guardado: a imagem que estiver na tela fica.
    pub fn load(dir: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(dir.join(SAVED)) else { return Self::default() };
        serde_json::from_str(&text).unwrap_or_else(|e| {
            log(&format!("Não leu o papel de parede guardado: {e}"));
            Self::default()
        })
    }

    /// Grava por inteiro ou não grava: um corte no meio perderia o papel de parede da pessoa.
    fn save(&self, dir: &Path) -> Result<()> {
        let path = dir.join(SAVED);
        let done = if self.screens.is_empty() {
            match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            let partial = dir.join("anterior.parcial");
            // Só troca de nome depois de estar no disco: uma queda de energia deixaria o arquivo vazio.
            let write = || {
                let mut file = std::fs::File::create(&partial)?;
                std::io::Write::write_all(&mut file, serde_json::to_string_pretty(self).unwrap_or_default().as_bytes())?;
                file.sync_all()
            };
            std::fs::create_dir_all(dir).and_then(|_| write()).and_then(|_| std::fs::rename(&partial, &path))
        };
        done.map_err(|e| Error::new(E_FAIL, format!("não gravou {}: {e}", path.display())))
    }

    pub fn is_empty(&self) -> bool {
        self.screens.is_empty()
    }

    fn held(&self, monitor: &str) -> Option<&Held> {
        self.screens.iter().find(|h| h.monitor == monitor)
    }

    /// Se o monitor já mostra esta mesma imagem.
    pub fn shows(&self, desktop: &dyn Desktop, monitor: &str, key: &str) -> bool {
        self.held(monitor).is_some_and(|h| {
            h.key == key
                && h.file.is_file()
                && desktop.picture(monitor).is_ok_and(|now| same_file(Path::new(&now), &h.file) || is_windows_cache(&now))
        })
    }

    /// Anota o que a pessoa tem agora nos monitores que vão receber a imagem do Kage. Se ela trocou o papel de
    /// parede pelo Windows depois da última vez, a escolha nova vale no lugar da antiga.
    fn remember(&mut self, desktop: &dyn Desktop, dir: &Path, monitors: &[&str]) -> Result<()> {
        let mut everywhere = Vec::new();
        let connected = desktop.screens()?;
        for screen in &connected {
            everywhere.push(desktop.picture(&screen.id)?);
        }
        let shared = everywhere.windows(2).all(|w| w[0] == w[1]);
        let mut anew = self.screens.is_empty();
        for monitor in monitors {
            let now = desktop.picture(monitor)?;
            if let Some(held) = self.held(monitor) {
                let same = held.before.as_ref().is_some_and(|b| b.picture == now);
                if same || is_ours(dir, &now) || is_windows_cache(&now) {
                    continue;
                }
                anew = true;
            }
            let before = if is_ours(dir, &now) {
                // O mesmo monitor noutra porta tem outra identificação, e o Windows leva a imagem junto.
                let gone = |h: &Held| !connected.iter().any(|s| s.id == h.monitor);
                let moved = self.screens.iter().position(|h| gone(h) && same_file(&h.file, Path::new(&now)));
                moved.and_then(|at| self.screens.swap_remove(at).before).or_else(|| lost_copy(dir))
            } else {
                // Sem o arquivo dela, vale a cópia já feita para outro monitor com a mesma imagem.
                let known = || self.screens.iter().filter_map(|h| h.before.as_ref()).find(|b| b.picture == now)?.copy.clone();
                Some(Before { copy: keep_copy(dir, &now, shared).or_else(known), picture: now })
            };
            self.screens.retain(|h| h.monitor != *monitor);
            self.screens.push(Held { monitor: monitor.to_string(), before, ..Default::default() });
        }
        if anew {
            self.color = desktop.color()?;
            self.slideshow = desktop.slideshow()?;
            self.position_changed = false;
        }
        Ok(())
    }
}

/// Põe as imagens novas, guardando antes o que a pessoa tinha. Devolve os monitores que trocaram.
pub fn put(desktop: &dyn Desktop, saved: &mut Saved, dir: &Path, new: &[New]) -> Result<Vec<String>> {
    if new.is_empty() {
        return Ok(Vec::new());
    }
    saved.remember(desktop, dir, &new.iter().map(|n| n.monitor.as_str()).collect::<Vec<_>>())?;
    // Sem caminho de volta (ela apagou a foto, e o Windows não tem cópia), o monitor fica como está.
    let stuck = |h: &Held| h.before.as_ref().is_some_and(|b| way_back(b).is_none());
    let (keep, new): (Vec<&New>, Vec<&New>) =
        new.iter().partition(|n| saved.held(&n.monitor).is_some_and(stuck));
    if !keep.is_empty() {
        saved.screens.retain(|h| !stuck(h));
        static TOLD: std::sync::Once = std::sync::Once::new();
        TOLD.call_once(|| log("O arquivo do papel de parede de um monitor não existe mais: ele fica como está, porque não haveria como devolver."));
    }
    for n in &new {
        if let Some(held) = saved.screens.iter_mut().find(|h| h.monitor == n.monitor) {
            (held.file, held.key) = (n.file.clone(), n.key.clone());
        }
    }
    if new.is_empty() {
        return Ok(Vec::new());
    }
    // A imagem tem o tamanho exato do monitor: só estes dois jeitos a mostrariam fora do lugar.
    let position = desktop.position()?;
    let moves = [DWPOS_SPAN.0, DWPOS_TILE.0].contains(&position);
    // Fora a que o próprio Kage pôs, a posição de agora é a escolha da pessoa.
    if !saved.position_changed || position != DWPOS_FILL.0 {
        saved.position = position;
    }
    saved.position_changed |= moves;
    // Sem isto gravado, não troca nada: não daria para devolver.
    saved.save(dir)?;
    if moves && let Err(e) = desktop.set_position(DWPOS_FILL.0) {
        log(&format!("Papel de parede do Windows: não mudou a posição: {e}"));
    }
    let mut done = Vec::new();
    for n in new {
        match desktop.set_picture(Some(&n.monitor), &n.file) {
            Ok(()) => done.push(n.monitor.clone()),
            Err(e) => log(&format!("Papel de parede do Windows: não trocou a imagem de {}: {e}", n.monitor)),
        }
    }
    Ok(done)
}

/// Devolve o que a pessoa tinha: em todos os monitores, ou só nos de `only`. O que ela mesma trocou pelo
/// Windows fica como está, e um monitor desligado fica guardado para a próxima vez.
pub fn give_back(desktop: &dyn Desktop, saved: &mut Saved, dir: &Path, only: Option<&[String]>) -> Result<()> {
    let leaves = |h: &Held| only.is_none_or(|list| list.contains(&h.monitor));
    if !saved.screens.iter().any(leaves) {
        return Ok(());
    }
    let mut waiting = Vec::new();
    let mut ours = Vec::new();
    let mut chosen = false;
    for held in std::mem::take(&mut saved.screens) {
        if !leaves(&held) {
            waiting.push(held);
            continue;
        }
        match desktop.picture(&held.monitor) {
            Ok(now) if is_ours(dir, &now) || is_windows_cache(&now) => ours.push(held),
            Ok(_) => chosen = true,
            Err(_) => waiting.push(held),
        }
    }
    // A posição, a cor e os slides valem para todos os monitores: só voltam quando a imagem do Kage sai de
    // todos e a pessoa não escolheu outra coisa no meio.
    let whole = waiting.is_empty() && !chosen && !ours.is_empty();
    let mut slides = false;
    if whole {
        if saved.position_changed && desktop.position()? == DWPOS_FILL.0 {
            told("a posição", desktop.set_position(saved.position));
        }
        if desktop.color()? != saved.color {
            told("a cor de fundo", desktop.set_color(saved.color));
        }
        slides = saved.slideshow.as_ref().is_some_and(|show| told("a apresentação de slides", desktop.set_slideshow(show)));
    }
    if !slides {
        let back: Vec<Option<Back>> = ours.iter().map(|h| h.before.as_ref().and_then(way_back)).collect();
        let first = back.first().cloned().flatten();
        let alike = whole && back.iter().all(|b| *b == first) && ours.len() == desktop.screens()?.len();
        let all_at_once = match &first {
            Some(Back::Color) if alike => told("a cor lisa", desktop.hide_pictures()),
            Some(Back::Picture(file)) if alike && ours.len() > 1 => told("a imagem", desktop.set_picture(None, file)),
            _ => false,
        };
        if !all_at_once {
            for (held, back) in ours.into_iter().zip(back) {
                let file = match back {
                    Some(Back::Picture(file)) => file,
                    Some(Back::Color) => match color_file(dir, saved.color) {
                        Ok(file) => file,
                        Err(e) => {
                            log(&format!("Papel de parede do Windows: não gravou a cor lisa: {e}"));
                            continue;
                        }
                    },
                    None => {
                        log(&format!("O papel de parede que havia em {} não existe mais; fica o de agora.", held.monitor));
                        continue;
                    }
                };
                if !told("a imagem", desktop.set_picture(Some(&held.monitor), &file)) {
                    waiting.push(held);
                }
            }
        }
    }
    saved.screens = waiting;
    saved.save(dir)
}

/// Redesenha o papel de parede que cada monitor já tem. Falso quando é o mesmo em todos, sem imagem do Kage no
/// meio, ou são slides: aí quem redesenha é o jeito de sempre ([`crate::desktop::refresh_wallpaper`]).
pub fn repaint(desktop: &dyn Desktop, dir: &Path) -> Result<bool> {
    let mut now = Vec::new();
    for screen in desktop.screens()? {
        now.push((desktop.picture(&screen.id)?, screen.id));
    }
    let same = now.windows(2).all(|w| w[0].0 == w[1].0);
    if (same && !now.iter().any(|(picture, _)| is_ours(dir, picture))) || desktop.slideshow()?.is_some() {
        return Ok(false);
    }
    for (picture, id) in now.iter().filter(|(picture, _)| !picture.is_empty()) {
        // Um arquivo que já foi apagado não abre, e o Windows segue com a cópia dele.
        let _ = desktop.set_picture(Some(id), Path::new(picture));
    }
    Ok(true)
}

/// Apaga da pasta o que não está guardado nem na tela.
pub fn sweep(desktop: &dyn Desktop, saved: &Saved, dir: &Path) -> Result<()> {
    let mut used: Vec<PathBuf> = Vec::new();
    for held in &saved.screens {
        used.push(held.file.clone());
        used.extend(held.before.as_ref().and_then(|b| b.copy.clone()));
    }
    for screen in desktop.screens()? {
        used.push(desktop.picture(&screen.id)?.into());
    }
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let (path, name) = (entry.path(), entry.file_name().to_string_lossy().to_lowercase());
        // Com o registro perdido, uma cópia solta pode ser o papel de parede da pessoa.
        let orphan = name.starts_with(COPY) && saved.screens.iter().any(|h| h.before.is_none());
        let known = [PICTURE, COPY, COLOR].iter().any(|start| name.starts_with(start));
        if known && !orphan && !used.iter().any(|u| same_file(u, &path)) {
            let _ = std::fs::remove_file(path);
        }
    }
    Ok(())
}

/// O nome do arquivo da imagem de um monitor. Cada imagem tem o seu: regravar por cima do que está na tela
/// deixaria o Windows com a cópia antiga.
pub fn picture_file(dir: &Path, monitor: &str, key: &str) -> PathBuf {
    dir.join(format!("{PICTURE}{:016x}.jpg", hash(&(monitor, key))))
}

/// Se há papel de parede da pessoa para devolver.
pub fn has_saved(dir: &Path) -> bool {
    dir.join(SAVED).is_file()
}

/// Registra a parte que não voltou. Verdadeiro quando voltou.
fn told(what: &str, result: Result<()>) -> bool {
    if let Err(e) = &result {
        log(&format!("Papel de parede do Windows: não devolveu {what}: {e}"));
    }
    result.is_ok()
}

fn way_back(before: &Before) -> Option<Back> {
    if before.picture.is_empty() {
        return Some(Back::Color);
    }
    let original = PathBuf::from(&before.picture);
    if original.is_file() && !is_windows_cache(&before.picture) {
        return Some(Back::Picture(original));
    }
    before.copy.clone().filter(|c| c.is_file()).map(Back::Picture)
}

fn hash(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn same_file(a: &Path, b: &Path) -> bool {
    let plain = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    plain(a) == plain(b)
}

fn is_ours(dir: &Path, picture: &str) -> bool {
    let path = Path::new(picture);
    path.parent().is_some_and(|p| same_file(p, dir))
        && path.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().starts_with(PICTURE))
}

/// A cópia que o Windows faz do papel de parede de agora. O conteúdo muda a cada troca: como caminho de volta
/// não serve.
fn is_windows_cache(picture: &str) -> bool {
    picture.to_lowercase().contains(r"\microsoft\windows\themes\transcoded")
}

fn windows_cache() -> Option<PathBuf> {
    let file = PathBuf::from(std::env::var_os("APPDATA")?).join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
    file.is_file().then_some(file)
}

/// Copia a imagem da pessoa para a pasta. Se ela já apagou o arquivo, a do Windows serve, quando é a mesma em
/// todos os monitores (`shared`).
fn keep_copy(dir: &Path, picture: &str, shared: bool) -> Option<PathBuf> {
    if picture.is_empty() {
        return None;
    }
    let original = PathBuf::from(picture);
    let source = if original.is_file() { original } else { windows_cache().filter(|_| shared)? };
    // O que voltou de uma cópia continua sendo ela.
    if source.parent().is_some_and(|p| same_file(p, dir)) {
        return Some(source);
    }
    let info = std::fs::metadata(&source).ok()?;
    let name = format!("{COPY}{:016x}.{}", hash(&(picture, info.len(), info.modified().ok())), extension(&source));
    let copy = dir.join(name);
    if copy.is_file() {
        return Some(copy);
    }
    let done = std::fs::create_dir_all(dir).and_then(|_| std::fs::copy(&source, &copy));
    if let Err(e) = done {
        log(&format!("Não copiou o papel de parede de antes ({picture}): {e}"));
        let _ = std::fs::remove_file(&copy);
        return None;
    }
    Some(copy)
}

/// O registro se perdeu, mas há uma cópia só na pasta: é o que a pessoa tinha.
fn lost_copy(dir: &Path) -> Option<Before> {
    let copies = std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(COPY));
    let mut copies = copies.map(|e| e.path());
    let only = copies.next().filter(|_| copies.next().is_none())?;
    Some(Before { picture: only.to_string_lossy().into(), copy: Some(only) })
}

/// A extensão do arquivo; a cópia do Windows não tem, e aí vale o que está escrito no começo dela.
fn extension(file: &Path) -> String {
    use std::io::Read;
    if let Some(ext) = file.extension().and_then(|e| e.to_str()) {
        return ext.to_lowercase();
    }
    let mut start = [0u8; 4];
    let _ = std::fs::File::open(file).and_then(|mut f| f.read(&mut start));
    match start {
        [0x89, b'P', b'N', b'G'] => "png",
        [b'B', b'M', ..] => "bmp",
        _ => "jpg",
    }
    .into()
}

/// Uma imagem de 2x2 da cor (0x00BBGGRR). O Windows só sabe pôr cor lisa em todos os monitores de uma vez;
/// quando é num só, vai uma imagem dela.
fn color_file(dir: &Path, color: u32) -> std::io::Result<PathBuf> {
    let file = dir.join(format!("{COLOR}{color:06x}.bmp"));
    let mut bytes = b"BM".to_vec();
    for value in [70u32, 0, 54, 40, 2, 2, 1 | 24 << 16, 0, 16, 0, 0, 0, 0] {
        bytes.extend(value.to_le_bytes());
    }
    let [red, green, blue, _] = color.to_le_bytes();
    for _ in 0..2 {
        bytes.extend([blue, green, red, blue, green, red, 0, 0]);
    }
    std::fs::create_dir_all(dir)?;
    std::fs::write(&file, bytes)?;
    Ok(file)
}

static TOUCHED: Mutex<Option<Instant>> = Mutex::new(None);

/// Marca antes e depois de cada troca: no Windows 11 24H2 ela pode levar embora a camada atrás dos ícones.
pub fn touch() {
    if let Ok(mut at) = TOUCHED.lock() {
        *at = Some(Instant::now());
    }
}

/// Se o Kage trocou o papel de parede do Windows há menos de `limit`.
pub fn touched_within(limit: Duration) -> bool {
    TOUCHED.lock().is_ok_and(|at| at.is_some_and(|t| t.elapsed() < limit))
}

/// O papel de parede de verdade.
pub struct Explorer(IDesktopWallpaper);

impl Explorer {
    /// A thread precisa ter o COM aberto.
    pub fn connect() -> Result<Self> {
        unsafe { CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL) }.map(Self)
    }

    fn change(&self, work: impl FnOnce(&IDesktopWallpaper) -> Result<()>) -> Result<()> {
        touch();
        let result = work(&self.0);
        touch();
        result
    }
}

/// Texto que o COM entregou, já devolvendo a memória dele.
fn take_text(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    unsafe {
        let out = String::from_utf16_lossy(text.as_wide());
        CoTaskMemFree(Some(text.0.cast()));
        out
    }
}

impl Desktop for Explorer {
    fn screens(&self) -> Result<Vec<Screen>> {
        let mut list = Vec::new();
        unsafe {
            for i in 0..self.0.GetMonitorDevicePathCount()? {
                let Ok(id) = self.0.GetMonitorDevicePathAt(i).map(take_text) else { continue };
                let mut rect = RECT::default();
                let name = HSTRING::from(&id);
                // Monitor desligado, mas com imagem guardada, responde S_FALSE, que o windows-rs trata como
                // sucesso: a chamada vai direto pela vtable.
                let hr = (Interface::vtable(&self.0).GetMonitorRECT)(
                    Interface::as_raw(&self.0),
                    windows_core::PCWSTR(name.as_ptr()),
                    &mut rect,
                );
                if hr == S_OK {
                    list.push(Screen { id, rect });
                }
            }
        }
        if list.is_empty() {
            return Err(Error::new(E_FAIL, "o Explorer não informou nenhum monitor"));
        }
        Ok(list)
    }

    fn picture(&self, monitor: &str) -> Result<String> {
        unsafe { self.0.GetWallpaper(&HSTRING::from(monitor)) }.map(take_text)
    }

    fn set_picture(&self, monitor: Option<&str>, file: &Path) -> Result<()> {
        let file = HSTRING::from(file.as_os_str());
        self.change(|d| match monitor {
            Some(id) => unsafe { d.SetWallpaper(&HSTRING::from(id), &file) },
            None => unsafe { d.SetWallpaper(None, &file) },
        })
    }

    fn position(&self) -> Result<i32> {
        unsafe { self.0.GetPosition() }.map(|p| p.0)
    }

    fn set_position(&self, position: i32) -> Result<()> {
        self.change(|d| unsafe { d.SetPosition(DESKTOP_WALLPAPER_POSITION(position)) })
    }

    fn color(&self) -> Result<u32> {
        unsafe { self.0.GetBackgroundColor() }.map(|c| c.0)
    }

    fn set_color(&self, color: u32) -> Result<()> {
        self.change(|d| unsafe { d.SetBackgroundColor(COLORREF(color)) })
    }

    fn slideshow(&self) -> Result<Option<Slideshow>> {
        unsafe {
            if self.0.GetStatus()?.0 & DSS_SLIDESHOW.0 == 0 {
                return Ok(None);
            }
            let list = self.0.GetSlideshow()?;
            let mut items = Vec::new();
            for i in 0..list.GetCount()? {
                items.push(take_text(list.GetItemAt(i)?.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?));
            }
            let (mut options, mut tick) = (DESKTOP_SLIDESHOW_OPTIONS::default(), 0);
            self.0.GetSlideshowOptions(&mut options, &mut tick)?;
            Ok(Some(Slideshow { items, options: options.0, tick }))
        }
    }

    fn set_slideshow(&self, show: &Slideshow) -> Result<()> {
        let mut ids: Vec<*const ITEMIDLIST> = Vec::new();
        for item in &show.items {
            let mut id = std::ptr::null_mut();
            // Imagem que não existe mais fica de fora das outras.
            if unsafe { SHParseDisplayName(&HSTRING::from(item), None, &mut id, 0, None) }.is_ok() {
                ids.push(id);
            }
        }
        let list = if ids.is_empty() {
            Err(Error::new(E_FAIL, "as imagens não existem mais"))
        } else {
            unsafe { SHCreateShellItemArrayFromIDLists(&ids) }
        };
        for id in ids {
            unsafe { ILFree(Some(id)) };
        }
        let list = list?;
        self.change(|d| unsafe {
            d.SetSlideshow(&list)?;
            d.SetSlideshowOptions(DESKTOP_SLIDESHOW_OPTIONS(show.options), show.tick)
        })
    }

    fn hide_pictures(&self) -> Result<()> {
        self.change(|d| unsafe { d.Enable(false) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    const A: &str = r"\\?\DISPLAY#DELA222#5&1&0&UID1#{e6f07b5f}";
    const B: &str = r"\\?\DISPLAY#AOC2402#5&1&0&UID2#{e6f07b5f}";

    /// Papel de parede de mentira: nenhum teste mexe no do computador.
    struct Fake {
        pictures: RefCell<Vec<(String, String)>>,
        detached: RefCell<Vec<String>>,
        position: Cell<i32>,
        color: Cell<u32>,
        slideshow: RefCell<Option<Slideshow>>,
        hidden: Cell<bool>,
        refuses: Cell<bool>,
        calls: RefCell<Vec<String>>,
    }

    impl Fake {
        fn new(pictures: &[(&str, &str)]) -> Self {
            Self {
                pictures: RefCell::new(pictures.iter().map(|(m, p)| (m.to_string(), p.to_string())).collect()),
                detached: RefCell::default(),
                position: Cell::new(DWPOS_FILL.0),
                color: Cell::new(0),
                slideshow: RefCell::default(),
                hidden: Cell::new(false),
                refuses: Cell::new(false),
                calls: RefCell::default(),
            }
        }

        fn at(&self, monitor: &str) -> String {
            self.pictures.borrow().iter().find(|(m, _)| m == monitor).unwrap().1.clone()
        }

        /// A pessoa escolhe outra imagem pelo Windows.
        fn choose(&self, monitor: &str, picture: &str) {
            self.pictures.borrow_mut().iter_mut().filter(|(m, _)| m == monitor).for_each(|(_, p)| *p = picture.into());
        }

        fn calls(&self) -> Vec<String> {
            std::mem::take(&mut self.calls.borrow_mut())
        }
    }

    impl Desktop for Fake {
        fn screens(&self) -> Result<Vec<Screen>> {
            let gone = self.detached.borrow();
            Ok(self.pictures.borrow().iter().filter(|(m, _)| !gone.contains(m)).map(|(m, _)| Screen { id: m.clone(), rect: RECT::default() }).collect())
        }
        fn picture(&self, monitor: &str) -> Result<String> {
            if self.detached.borrow().iter().any(|m| m == monitor) {
                return Err(Error::new(E_FAIL, "desligado"));
            }
            Ok(self.at(monitor))
        }
        fn set_picture(&self, monitor: Option<&str>, file: &Path) -> Result<()> {
            if self.refuses.get() {
                return Err(Error::new(E_FAIL, "recusado"));
            }
            assert!(file.is_file(), "o Windows não abre um arquivo que não existe: {}", file.display());
            *self.slideshow.borrow_mut() = None;
            self.hidden.set(false);
            let mut pictures = self.pictures.borrow_mut();
            for (_, p) in pictures.iter_mut().filter(|(m, _)| monitor.is_none_or(|id| id == m)) {
                *p = file.to_string_lossy().into();
            }
            self.calls.borrow_mut().push(if monitor.is_some() { "uma".into() } else { "todas".into() });
            Ok(())
        }
        fn position(&self) -> Result<i32> {
            Ok(self.position.get())
        }
        fn set_position(&self, position: i32) -> Result<()> {
            self.calls.borrow_mut().push("posição".into());
            self.position.set(position);
            Ok(())
        }
        fn color(&self) -> Result<u32> {
            Ok(self.color.get())
        }
        fn set_color(&self, color: u32) -> Result<()> {
            self.calls.borrow_mut().push("cor".into());
            self.color.set(color);
            Ok(())
        }
        fn slideshow(&self) -> Result<Option<Slideshow>> {
            Ok(self.slideshow.borrow().clone())
        }
        fn set_slideshow(&self, show: &Slideshow) -> Result<()> {
            self.calls.borrow_mut().push("slides".into());
            *self.slideshow.borrow_mut() = Some(show.clone());
            Ok(())
        }
        fn hide_pictures(&self) -> Result<()> {
            self.calls.borrow_mut().push("sem imagem".into());
            self.hidden.set(true);
            Ok(())
        }
    }

    /// Uma pasta vazia por teste: `area-de-trabalho` do Kage e `fotos` da pessoa.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("kage-papel-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("fotos")).unwrap();
            Self(root)
        }
        fn dir(&self) -> PathBuf {
            self.0.join("area-de-trabalho")
        }
        fn photo(&self, name: &str) -> String {
            let path = self.0.join("fotos").join(name);
            std::fs::write(&path, name).unwrap();
            path.to_string_lossy().into()
        }
        fn new_picture(&self, monitor: &str, key: &str) -> New {
            let file = picture_file(&self.dir(), monitor, key);
            std::fs::create_dir_all(self.dir()).unwrap();
            std::fs::write(&file, key).unwrap();
            New { monitor: monitor.into(), key: key.into(), file }
        }
        fn files(&self, start: &str) -> usize {
            std::fs::read_dir(self.dir()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(start)).count()
        }
        fn put(&self, desktop: &Fake, list: &[(&str, &str)]) -> Vec<String> {
            let mut saved = Saved::load(&self.dir());
            let new: Vec<New> = list.iter().map(|(m, k)| self.new_picture(m, k)).collect();
            let done = put(desktop, &mut saved, &self.dir(), &new).unwrap();
            sweep(desktop, &saved, &self.dir()).unwrap();
            done
        }
        fn give_back(&self, desktop: &Fake, only: Option<&[&str]>) {
            let mut saved = Saved::load(&self.dir());
            let only: Option<Vec<String>> = only.map(|l| l.iter().map(|m| m.to_string()).collect());
            give_back(desktop, &mut saved, &self.dir(), only.as_deref()).unwrap();
            sweep(desktop, &saved, &self.dir()).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn each_monitor_gets_back_its_own_picture_and_the_position() {
        let f = Folder::new("volta");
        let (a, b) = (f.photo("a.jpg"), f.photo("b.jpg"));
        let desktop = Fake::new(&[(A, &a), (B, &b)]);
        desktop.position.set(DWPOS_SPAN.0);
        assert_eq!(f.put(&desktop, &[(A, "um"), (B, "um")]), [A, B]);
        assert!(is_ours(&f.dir(), &desktop.at(A)) && is_ours(&f.dir(), &desktop.at(B)));
        assert_ne!(desktop.at(A), desktop.at(B));
        assert_eq!(desktop.position.get(), DWPOS_FILL.0, "esticada por todos, a imagem de um monitor sairia do lugar");
        assert!(has_saved(&f.dir()));

        // O carrossel troca várias vezes: o que está guardado continua sendo da pessoa, e sobra uma imagem só.
        for key in ["dois", "três", "quatro"] {
            f.put(&desktop, &[(A, key), (B, key)]);
        }
        assert_eq!(f.files(PICTURE), 2, "as imagens antigas são apagadas");

        f.give_back(&desktop, None);
        assert_eq!((desktop.at(A), desktop.at(B)), (a, b));
        assert_eq!(desktop.position.get(), DWPOS_SPAN.0);
        assert!(!has_saved(&f.dir()));
        assert_eq!(f.files(PICTURE) + f.files(COPY), 0, "nada sobra na pasta");
    }

    #[test]
    fn the_same_picture_everywhere_comes_back_in_one_go() {
        let f = Folder::new("juntas");
        let a = f.photo("a.jpg");
        let desktop = Fake::new(&[(A, &a), (B, &a)]);
        f.put(&desktop, &[(A, "um"), (B, "um")]);
        desktop.calls();
        f.give_back(&desktop, None);
        assert_eq!(desktop.calls(), ["todas"], "volta a ser um papel de parede só, sem mexer no resto");
        assert_eq!((desktop.at(A), desktop.at(B)), (a.clone(), a));
    }

    #[test]
    fn the_same_picture_is_not_made_twice() {
        let f = Folder::new("repetida");
        let a = f.photo("a.jpg");
        let desktop = Fake::new(&[(A, &a)]);
        f.put(&desktop, &[(A, "um")]);
        let saved = Saved::load(&f.dir());
        assert!(saved.shows(&desktop, A, "um"));
        assert!(!saved.shows(&desktop, A, "dois"), "outro wallpaper ou outro ajuste");
        assert!(!saved.shows(&desktop, B, "um"));
        desktop.choose(A, &a);
        assert!(!saved.shows(&desktop, A, "um"), "a pessoa trocou pelo Windows");
    }

    #[test]
    fn a_choice_made_in_windows_stays_when_the_option_goes_off() {
        let f = Folder::new("escolha-fica");
        let (a, b, c) = (f.photo("a.jpg"), f.photo("b.jpg"), f.photo("c.jpg"));
        let desktop = Fake::new(&[(A, &a), (B, &b)]);
        desktop.position.set(DWPOS_SPAN.0);
        f.put(&desktop, &[(A, "um"), (B, "um")]);
        desktop.choose(B, &c);
        f.give_back(&desktop, None);
        assert_eq!((desktop.at(A), desktop.at(B)), (a, c), "o outro monitor volta ao que era");
        assert_eq!(desktop.position.get(), DWPOS_FILL.0, "a posição é a de quando ela escolheu");
        assert!(!has_saved(&f.dir()));
    }

    #[test]
    fn a_choice_made_in_windows_is_the_one_kept() {
        let f = Folder::new("escolha");
        let (a, b, c) = (f.photo("a.jpg"), f.photo("b.jpg"), f.photo("c.jpg"));
        let desktop = Fake::new(&[(A, &a), (B, &b)]);
        desktop.position.set(DWPOS_SPAN.0);
        f.put(&desktop, &[(A, "um"), (B, "um")]);
        desktop.choose(B, &c);
        f.put(&desktop, &[(A, "dois"), (B, "dois")]);
        assert!(is_ours(&f.dir(), &desktop.at(B)));
        f.give_back(&desktop, None);
        assert_eq!((desktop.at(A), desktop.at(B)), (a, c));
        assert_eq!(desktop.position.get(), DWPOS_FILL.0);
    }

    #[test]
    fn a_position_chosen_over_the_picture_of_kage_is_kept_too() {
        let f = Folder::new("posicao");
        let a = f.photo("a.jpg");
        let desktop = Fake::new(&[(A, &a)]);
        f.put(&desktop, &[(A, "um")]);
        desktop.position.set(DWPOS_TILE.0);
        f.put(&desktop, &[(A, "dois")]);
        assert_eq!(desktop.position.get(), DWPOS_FILL.0);
        f.put(&desktop, &[(A, "três")]);
        f.give_back(&desktop, None);
        assert_eq!((desktop.at(A), desktop.position.get()), (a, DWPOS_TILE.0));
    }

    #[test]
    fn a_picture_deleted_meanwhile_comes_back_from_the_copy() {
        let f = Folder::new("apagada");
        let a = f.photo("a.jpg");
        let desktop = Fake::new(&[(A, &a)]);
        f.put(&desktop, &[(A, "um")]);
        std::fs::remove_file(&a).unwrap();
        f.give_back(&desktop, None);
        let back = desktop.at(A);
        assert_eq!(std::fs::read_to_string(&back).unwrap(), "a.jpg");
        assert_eq!(f.files(COPY), 1, "a cópia está em uso");
        // Ligando de novo, a cópia é o original.
        f.put(&desktop, &[(A, "dois")]);
        f.give_back(&desktop, None);
        assert_eq!(desktop.at(A), back);
    }

    #[test]
    fn without_the_original_or_a_copy_the_wallpaper_stays() {
        let f = Folder::new("perdida");
        let a = f.photo("a.jpg");
        let desktop = Fake::new(&[(A, &a), (B, &f.photo("b.jpg"))]);
        f.put(&desktop, &[(A, "um")]);
        std::fs::remove_file(&a).unwrap();
        let mut saved = Saved::load(&f.dir());
        std::fs::remove_file(saved.screens[0].before.as_ref().unwrap().copy.as_ref().unwrap()).unwrap();
        let ours = desktop.at(A);
        give_back(&desktop, &mut saved, &f.dir(), None).unwrap();
        sweep(&desktop, &saved, &f.dir()).unwrap();
        assert_eq!(desktop.at(A), ours, "não apaga o papel de parede");
        assert!(Path::new(&ours).is_file(), "e a imagem dele não some da pasta");
        assert!(!has_saved(&f.dir()));

        // Ligando de novo com a do Kage no lugar, ela não vira a escolha da pessoa.
        f.put(&desktop, &[(A, "dois")]);
        assert_eq!(Saved::load(&f.dir()).screens[0].before, None);
    }

    #[test]
    fn a_monitor_with_no_way_back_is_left_alone() {
        let f = Folder::new("sem-volta");
        let (a, b) = (f.photo("a.jpg"), f.photo("b.jpg"));
        let desktop = Fake::new(&[(A, &a), (B, &b)]);
        std::fs::remove_file(&a).unwrap();
        assert_eq!(f.put(&desktop, &[(A, "um"), (B, "um")]), [B], "o outro monitor recebe a dele");
        assert_eq!(desktop.at(A), a);
        f.give_back(&desktop, None);
        assert_eq!((desktop.at(A), desktop.at(B)), (a, b));
    }

    #[test]
    fn the_copy_made_for_one_monitor_serves_the_other() {
        let f = Folder::new("emprestada");
        let a = f.photo("a.jpg");
        let desktop = Fake::new(&[(A, &a), (B, &a)]);
        f.put(&desktop, &[(A, "um")]);
        std::fs::remove_file(&a).unwrap();
        // O segundo estava coberto por uma janela, e chegou depois.
        assert_eq!(f.put(&desktop, &[(B, "um")]), [B]);
        f.give_back(&desktop, None);
        assert_eq!([A, B].map(|m| std::fs::read_to_string(desktop.at(m)).unwrap()), ["a.jpg", "a.jpg"]);
    }

    #[test]
    fn a_lost_record_or_another_port_does_not_lose_the_picture() {
        let f = Folder::new("registro");
        let a = f.photo("a.jpg");
        let desktop = Fake::new(&[(A, &a)]);
        f.put(&desktop, &[(A, "um")]);
        std::fs::write(f.dir().join(SAVED), "").unwrap();
        f.put(&desktop, &[(A, "dois")]);
        f.give_back(&desktop, None);
        assert_eq!(std::fs::read_to_string(desktop.at(A)).unwrap(), "a.jpg", "a cópia que ficou na pasta");

        let desktop = Fake::new(&[(A, &a)]);
        f.put(&desktop, &[(A, "um")]);
        let moved = Fake::new(&[(A, &a), (B, &desktop.at(A))]);
        moved.detached.borrow_mut().push(A.into());
        f.put(&moved, &[(B, "dois")]);
        f.give_back(&moved, None);
        assert_eq!(moved.at(B), a);
        assert!(!has_saved(&f.dir()), "a porta antiga não fica esperando para sempre");
    }

    #[test]
    fn the_copy_windows_keeps_is_not_a_way_back() {
        let f = Folder::new("cache");
        let cache = f.0.join(r"Microsoft\Windows\Themes");
        std::fs::create_dir_all(&cache).unwrap();
        let file = cache.join("TranscodedWallpaper");
        std::fs::write(&file, [0x89, b'P', b'N', b'G', 1]).unwrap();
        let desktop = Fake::new(&[(A, &file.to_string_lossy())]);
        f.put(&desktop, &[(A, "um")]);
        // O Windows troca o conteúdo dela pela imagem do Kage.
        std::fs::write(&file, "do kage").unwrap();
        f.give_back(&desktop, None);
        let back = desktop.at(A);
        assert!(back.ends_with(".png"), "{back}");
        assert_eq!(std::fs::read(&back).unwrap(), [0x89, b'P', b'N', b'G', 1]);
    }

    #[test]
    fn a_plain_color_comes_back_with_the_color() {
        let f = Folder::new("cor");
        let desktop = Fake::new(&[(A, ""), (B, "")]);
        desktop.color.set(0x00_80_40_20);
        f.put(&desktop, &[(A, "um"), (B, "um")]);
        // Só num monitor (o Windows não sabe fazer): vai uma imagem da cor.
        f.give_back(&desktop, Some(&[B]));
        let bmp = std::fs::read(desktop.at(B)).unwrap();
        assert_eq!((bmp.len(), &bmp[54..57]), (70, &[0x80, 0x40, 0x20][..]), "azul, verde, vermelho");
        assert!(is_ours(&f.dir(), &desktop.at(A)));
        assert!(!desktop.hidden.get());

        f.put(&desktop, &[(B, "um")]);
        desktop.choose(B, "");
        f.put(&desktop, &[(B, "dois")]);
        f.give_back(&desktop, None);
        assert!(desktop.hidden.get());
        assert_eq!(desktop.color.get(), 0x00_80_40_20);
    }

    #[test]
    fn a_slideshow_comes_back_running() {
        let f = Folder::new("slides");
        let (a, b) = (f.photo("a.jpg"), f.photo("b.jpg"));
        let show = Slideshow { items: vec![f.0.join("fotos").to_string_lossy().into()], options: 1, tick: 60_000 };
        let desktop = Fake::new(&[(A, &a), (B, &b)]);
        *desktop.slideshow.borrow_mut() = Some(show.clone());
        f.put(&desktop, &[(A, "um"), (B, "um")]);
        assert_eq!(*desktop.slideshow.borrow(), None);
        f.put(&desktop, &[(A, "dois"), (B, "dois")]);
        desktop.calls();
        f.give_back(&desktop, None);
        assert_eq!(desktop.calls(), ["slides"]);
        assert_eq!(*desktop.slideshow.borrow(), Some(show));
    }

    #[test]
    fn a_monitor_without_wallpaper_goes_back_alone() {
        let f = Folder::new("um-so");
        let (a, b) = (f.photo("a.jpg"), f.photo("b.jpg"));
        let desktop = Fake::new(&[(A, &a), (B, &b)]);
        desktop.position.set(DWPOS_TILE.0);
        f.put(&desktop, &[(A, "um"), (B, "um")]);
        f.give_back(&desktop, Some(&[B]));
        assert_eq!(desktop.at(B), b);
        assert!(is_ours(&f.dir(), &desktop.at(A)));
        assert_eq!(desktop.position.get(), DWPOS_FILL.0, "a do Kage continua no outro monitor");
        f.give_back(&desktop, None);
        assert_eq!((desktop.at(A), desktop.position.get()), (a, DWPOS_TILE.0));
    }

    #[test]
    fn a_monitor_that_is_off_waits_for_its_turn() {
        let f = Folder::new("desligado");
        let (a, b) = (f.photo("a.jpg"), f.photo("b.jpg"));
        let desktop = Fake::new(&[(A, &a), (B, &b)]);
        f.put(&desktop, &[(A, "um"), (B, "um")]);
        desktop.detached.borrow_mut().push(B.into());
        f.give_back(&desktop, None);
        assert_eq!(desktop.at(A), a);
        assert!(has_saved(&f.dir()), "o que é do monitor desligado continua guardado");
        desktop.detached.borrow_mut().clear();
        f.give_back(&desktop, None);
        assert_eq!(desktop.at(B), b);
        assert!(!has_saved(&f.dir()));
    }

    #[test]
    fn a_refusal_keeps_what_was_there_and_can_be_tried_again() {
        let f = Folder::new("recusa");
        let a = f.photo("a.jpg");
        let desktop = Fake::new(&[(A, &a)]);
        desktop.refuses.set(true);
        assert!(f.put(&desktop, &[(A, "um")]).is_empty());
        assert_eq!(desktop.at(A), a);
        assert!(!Saved::load(&f.dir()).shows(&desktop, A, "um"));
        desktop.refuses.set(false);
        assert_eq!(f.put(&desktop, &[(A, "um")]), [A]);
        desktop.refuses.set(true);
        f.give_back(&desktop, None);
        assert!(has_saved(&f.dir()), "não voltou: fica para a próxima");
        desktop.refuses.set(false);
        f.give_back(&desktop, None);
        assert_eq!(desktop.at(A), a);
    }

    #[test]
    fn nothing_changes_when_the_old_one_cannot_be_kept() {
        let f = Folder::new("disco");
        let a = f.photo("a.jpg");
        let desktop = Fake::new(&[(A, &a)]);
        let new = f.new_picture(A, "um");
        // Uma pasta no lugar do arquivo: a gravação falha, como num disco cheio.
        std::fs::create_dir_all(f.dir().join(SAVED).join("x")).unwrap();
        assert!(put(&desktop, &mut Saved::default(), &f.dir(), &[new]).is_err());
        assert_eq!(desktop.at(A), a);
        assert!(desktop.calls().is_empty());
    }

    #[test]
    fn a_broken_file_means_nothing_saved() {
        let f = Folder::new("estragado");
        std::fs::create_dir_all(f.dir()).unwrap();
        std::fs::write(f.dir().join(SAVED), "{\"screens\": [").unwrap();
        assert!(Saved::load(&f.dir()).is_empty());
        std::fs::write(f.dir().join(SAVED), r#"{"screens":[{"monitor":"M","file":"x.jpg"}],"de_outra_versao":1}"#).unwrap();
        let saved = Saved::load(&f.dir());
        assert_eq!((saved.screens.len(), saved.screens[0].before.is_none()), (1, true));
    }

    #[test]
    fn repaints_monitor_by_monitor_only_when_it_has_to() {
        let f = Folder::new("redesenho");
        let (a, b) = (f.photo("a.jpg"), f.photo("b.jpg"));
        let repainted = |desktop: &Fake| (repaint(desktop, &f.dir()).unwrap(), desktop.calls().len());
        assert_eq!(repainted(&Fake::new(&[(A, &a), (B, &a)])), (false, 0), "a mesma em todos: como sempre foi");
        assert_eq!(repainted(&Fake::new(&[(A, &a)])), (false, 0));
        assert_eq!(repainted(&Fake::new(&[(A, ""), (B, "")])), (false, 0));
        let desktop = Fake::new(&[(A, &a), (B, &b)]);
        assert_eq!(repainted(&desktop), (true, 2));
        assert_eq!((desktop.at(A), desktop.at(B)), (a.clone(), b.clone()), "cada um com a sua");
        *desktop.slideshow.borrow_mut() = Some(Slideshow::default());
        assert_eq!(repainted(&desktop), (false, 0), "pôr uma imagem pararia os slides");
        let desktop = Fake::new(&[(A, &a)]);
        f.put(&desktop, &[(A, "um")]);
        desktop.calls();
        assert_eq!(repainted(&desktop), (true, 1), "a do Kage nunca passa pelo caminho antigo");
    }

    #[test]
    #[ignore = "conferência: só lê e mostra o papel de parede deste computador"]
    fn shows_what_this_computer_has() {
        crate::with_media_foundation(|| {
            let started = Instant::now();
            let desktop = Explorer::connect()?;
            println!("conectou em {:?}", started.elapsed());
            for screen in desktop.screens()? {
                println!("{} {:?} {:?}", screen.id, screen.rect, desktop.picture(&screen.id)?);
            }
            println!("posição {} cor {:06x} slides {:?}", desktop.position()?, desktop.color()?, desktop.slideshow()?);
            println!("estado {:?} em {:?}", unsafe { desktop.0.GetStatus()? }, started.elapsed());
            Ok(())
        })
        .unwrap();
    }
}
