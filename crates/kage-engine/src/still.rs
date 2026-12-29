//! "Imagem da Área de Trabalho": um quadro do wallpaper animado como papel de parede do Windows. É o que
//! aparece com o Kage fechado, ao ligar o computador e enquanto o Explorer reinicia.
//!
//! O laço do vídeo só pede à GPU a cópia de um quadro por monitor, uma vez por cena. Ler essa cópia, gravar o
//! JPEG e falar com o Explorer ficam em outra thread: juntos levam décimos de segundo, e o vídeo pararia.
//!
//! Trocar o papel de parede mexe no Explorer. No Windows 11 24H2 ele pode desfazer a camada atrás dos ícones,
//! e as telas do Kage morrem com ela: por alguns segundos depois de cada troca, [`shaken`] avisa o laço, que
//! prende as telas na camada nova sem refazer a cena.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, UNIX_EPOCH};

use windows::Win32::Foundation::{E_FAIL, HWND, RECT};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::Win32::Graphics::Gdi::{DISPLAY_DEVICEW, EnumDisplayDevicesW};
use windows::Win32::Graphics::Imaging::CLSID_WICImagingFactory;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
use windows::Win32::UI::WindowsAndMessaging::{MsgWaitForMultipleObjects, QS_ALLINPUT};
use windows_core::{Error, HSTRING, Result};

use crate::gpu::Gpu;
use crate::layout::Placement;
use crate::media::Source;
use crate::monitors::Monitor;
use crate::static_wallpaper::{self as wallpaper, Explorer, New, Saved, Screen};
use crate::surface::Surface;
use crate::{desktop, log, scene, thumb};

/// Quanto a cena precisa ter andado antes da foto: o começo de muitos vídeos é preto.
const SETTLE: Duration = Duration::from_millis(1500);
/// Quanto um monitor pronto espera pelos outros, para o papel de parede trocar uma vez só.
const TOGETHER: Duration = Duration::from_secs(1);
/// Entre dois quadros, o que conta como tempo tocando. Mais que isso, o vídeo estava pausado.
const LONGEST_FRAME: Duration = Duration::from_millis(300);
/// Por quanto tempo depois de uma troca a camada atrás dos ícones ainda pode sumir por causa dela.
const SHAKE: Duration = Duration::from_secs(5);
/// Nesse tempo o laço confere a camada mais vezes, mesmo com uma imagem parada na tela.
const SHAKE_PROBE: Duration = Duration::from_millis(50);
/// Quanto o motor espera o papel de parede ao desmontar a cena e ao fechar.
const REPAINT_WAIT: Duration = Duration::from_secs(2);
const FINISH_WAIT: Duration = Duration::from_secs(1);
/// Quanto esperar a GPU terminar a cópia, e o Explorer responder.
const COPY_WAIT: Duration = Duration::from_secs(2);
const EXPLORER_WAIT: Duration = Duration::from_secs(10);
/// O Windows comprime de novo o que recebe: a perda daqui não pode aparecer.
const QUALITY: f32 = 0.95;

/// Um monitor, para achá-lo entre os que o Explorer conhece.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    device_name: String,
    rect: RECT,
}

impl From<&Monitor> for Place {
    fn from(m: &Monitor) -> Self {
        Self { device_name: m.device_name.clone(), rect: m.rect }
    }
}

/// Uma tela da cena de agora.
pub struct Target {
    place: Place,
    monitor: String,
    /// O wallpaper, o encaixe e as cores: o que faz a imagem ser outra.
    key: String,
    /// Vídeo: a foto espera ele tocar.
    video: bool,
    last_drawn: Option<Instant>,
    played: Duration,
    /// Quando a foto pode ser tirada.
    ripe_at: Option<Instant>,
    /// Já tirada nesta cena, ou desnecessária.
    taken: bool,
}

impl Target {
    pub fn new(monitor: &Monitor, file: &Path, look: &kage_core::Look, placement: Option<&Placement>, video: bool) -> Self {
        Self {
            place: monitor.into(),
            monitor: monitor.id.clone(),
            key: key(monitor, file, look, placement),
            video,
            last_drawn: None,
            played: Duration::ZERO,
            ripe_at: None,
            taken: false,
        }
    }

    /// Um quadro foi para a tela.
    fn drawn(&mut self, now: Instant) {
        if self.ripe_at.is_some() {
            return;
        }
        if !self.video {
            self.ripe_at = Some(now + SETTLE);
            return;
        }
        // Pausado, o relógio da foto para junto: ao voltar, o vídeo ainda está no começo.
        if let Some(last) = self.last_drawn.replace(now) {
            self.played += now.saturating_duration_since(last).min(LONGEST_FRAME);
        }
        if self.played >= SETTLE {
            self.ripe_at = Some(now);
        }
    }
}

/// Velocidade não entra: ela não muda a imagem. A data do arquivo entra, porque o nome pode ser o mesmo.
fn key(monitor: &Monitor, file: &Path, look: &kage_core::Look, placement: Option<&Placement>) -> String {
    let info = std::fs::metadata(file).ok();
    let date = info.as_ref().and_then(|i| i.modified().ok()).and_then(|d| d.duration_since(UNIX_EPOCH).ok());
    format!(
        "{}|{}|{}|{}x{}|{placement:?}|{} {} {}",
        file.display(),
        info.map_or(0, |i| i.len()),
        date.map_or(0, |d| d.as_millis()),
        monitor.width(),
        monitor.height(),
        look.brightness,
        look.contrast,
        look.saturation
    )
}

/// As telas para fotografar agora: todas de uma vez, ou as que já esperaram demais pelas outras (um monitor
/// coberto por um jogo pode ficar horas sem tocar). `ready`: se a tela tem imagem para copiar.
fn due(targets: &[Target], now: Instant, ready: impl Fn(usize) -> bool) -> Vec<usize> {
    let missing: Vec<usize> = (0..targets.len()).filter(|&i| !targets[i].taken).collect();
    let ripe: Vec<usize> =
        missing.iter().copied().filter(|&i| targets[i].ripe_at.is_some_and(|at| now >= at) && ready(i)).collect();
    let waited = ripe.iter().filter_map(|&i| targets[i].ripe_at).any(|at| now >= at + TOGETHER);
    if ripe.len() == missing.len() || waited { ripe } else { Vec::new() }
}

struct Shot {
    place: Place,
    monitor: String,
    key: String,
    /// Cópia do quadro que a CPU pode ler.
    texture: ID3D11Texture2D,
    size: (u32, u32),
}

enum Job {
    Put { shots: Vec<Shot>, round: u32 },
    /// Devolve o que a pessoa tinha: em todos os monitores, ou só nestes.
    GiveBack(Option<Vec<Place>>),
    /// Redesenha o que cada monitor já tem. Sem ninguém esperando a resposta, cuida também do caso comum.
    Repaint(Option<Sender<bool>>),
    Finish(Sender<bool>),
}

/// O que a thread terminou de pôr na tela.
struct Done {
    round: u32,
    /// (monitor, imagem)
    shown: Vec<(String, String)>,
    /// A camada atrás dos ícones depois da troca.
    layer: Option<isize>,
}

struct Worker {
    jobs: Sender<Job>,
    done: Receiver<Done>,
}

#[derive(Default)]
struct State {
    /// `None` até a configuração ser lida.
    on: Option<bool>,
    targets: Vec<Target>,
    /// Fotos já tiradas, à espera das outras telas.
    shots: Vec<Shot>,
    /// A imagem que o Kage já pôs em cada monitor.
    shown: HashMap<String, String>,
    /// Muda quando o Kage devolve alguma coisa: o que ainda estava a caminho não vale mais.
    round: u32,
    layer: Option<isize>,
    worker: Option<Worker>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn folder() -> PathBuf {
    kage_core::data_dir().join("area-de-trabalho")
}

impl State {
    fn is_on(&self) -> bool {
        self.on == Some(true)
    }

    fn send(&mut self, job: Job) {
        if self.worker.is_none() {
            let (jobs, to_do) = channel();
            let (finished, done) = channel();
            let thread = std::thread::Builder::new().name("papel-de-parede".into()).spawn(move || work(to_do, finished));
            match thread {
                Ok(_) => self.worker = Some(Worker { jobs, done }),
                Err(e) => return log(&format!("Papel de parede do Windows: não abriu a thread: {e}")),
            }
        }
        if let Some(worker) = &self.worker {
            let _ = worker.jobs.send(job);
        }
    }

    fn read_done(&mut self) {
        let Some(worker) = &self.worker else { return };
        while let Ok(done) = worker.done.try_recv() {
            self.layer = done.layer.or(self.layer);
            if done.round == self.round {
                self.shown.extend(done.shown);
            }
        }
    }

    fn configure(&mut self, on: bool) {
        let before = self.on.replace(on);
        if before == Some(on) {
            return;
        }
        self.targets.iter_mut().for_each(|t| t.taken = false);
        self.shots.clear();
        self.shown.clear();
        self.round = self.round.wrapping_add(1);
        // Ao abrir com a opção desligada também: ela pode ter mudado com o motor fechado.
        if !on && (before.is_some() || wallpaper::has_saved(&folder())) {
            self.send(Job::GiveBack(None));
        }
    }

    fn scene(&mut self, mut targets: Vec<Target>, without: &[&Monitor]) {
        self.read_done();
        for t in &mut targets {
            t.taken = self.shown.get(&t.monitor) == Some(&t.key);
        }
        self.targets = targets;
        self.shots.clear();
        // Monitor que ficou sem wallpaper: a imagem do que saiu dele pareceria um vídeo travado.
        if self.is_on() && !without.is_empty() {
            without.iter().for_each(|m| drop(self.shown.remove(&m.id)));
            // Uma imagem dele que ainda esteja a caminho é devolvida logo em seguida: não conta como posta.
            self.round = self.round.wrapping_add(1);
            self.send(Job::GiveBack(Some(without.iter().map(|m| Place::from(*m)).collect())));
        }
    }

    fn next_wake(&self, now: Instant) -> Option<Instant> {
        if !self.is_on() {
            return None;
        }
        if !self.shots.is_empty() {
            return Some(now);
        }
        self.targets
            .iter()
            .filter(|t| !t.taken)
            .filter_map(|t| t.ripe_at)
            .flat_map(|at| [at, at + TOGETHER])
            .filter(|at| *at > now)
            .min()
    }
}

/// Segue a opção "Imagem da Área de Trabalho". Desligar devolve o papel de parede que a pessoa tinha.
pub fn configure(on: bool) {
    STATE.with_borrow_mut(|s| s.configure(on));
}

/// Começou uma cena. `without`: os monitores que ficaram sem wallpaper do Kage.
pub fn scene(targets: Vec<Target>, without: &[&Monitor]) {
    STATE.with_borrow_mut(|s| s.scene(targets, without));
}

/// Um quadro da cena foi para a tela `index`.
pub fn drawn(index: usize, now: Instant) {
    STATE.with_borrow_mut(|s| {
        if let Some(target) = s.targets.get_mut(index) {
            target.drawn(now);
        }
    });
}

/// Tira a foto das telas que já podem, se a opção está ligada. Verdadeiro quando usou a memória da GPU.
pub fn poll(gpu: &Gpu, surfaces: &mut [Surface], sources: &[Source], now: Instant) -> bool {
    STATE.with_borrow_mut(|s| {
        s.read_done();
        if !s.is_on() || s.targets.len() != surfaces.len() {
            return false;
        }
        let due = due(&s.targets, now, |i| match &sources[surfaces[i].source] {
            Source::Video(video) => video.current().is_some(),
            Source::Web(web) => web.picture().is_some(),
            Source::Still(_) | Source::Gif(_) => true,
        });
        // Uma tela por volta do laço: cada uma toma alguns milissegundos dele.
        let mut used = false;
        if let Some(&i) = due.first() {
            // Uma vez só por cena, mesmo que não dê certo.
            s.targets[i].taken = true;
            let (target, surface) = (&s.targets[i], &mut surfaces[i]);
            match shoot(gpu, surface, &sources[surface.source]) {
                Ok(Some(texture)) => {
                    s.shots.push(Shot {
                        place: target.place.clone(),
                        monitor: target.monitor.clone(),
                        key: target.key.clone(),
                        texture,
                        size: (surface.monitor.width(), surface.monitor.height()),
                    });
                    used = true;
                }
                Ok(None) => {}
                Err(e) => log(&format!("Papel de parede do Windows: não copiou o quadro do monitor {}: {e}", surface.monitor.number)),
            }
        }
        if due.len() <= 1 && !s.shots.is_empty() {
            let job = Job::Put { shots: std::mem::take(&mut s.shots), round: s.round };
            s.send(job);
        }
        used
    })
}

/// Quando acordar para a próxima foto, ou para conferir a camada depois de uma troca.
pub fn next_wake(now: Instant) -> Option<Instant> {
    if shaken() {
        return Some(now + SHAKE_PROBE);
    }
    STATE.with_borrow(|s| s.next_wake(now))
}

/// Se o Kage acabou de trocar o papel de parede do Windows: a camada atrás dos ícones pode sumir por isso.
pub fn shaken() -> bool {
    wallpaper::touched_within(SHAKE)
}

/// A camada atrás dos ícones depois da última troca, uma vez só.
pub fn take_layer() -> Option<HWND> {
    STATE.with_borrow_mut(|s| {
        s.read_done();
        s.layer.take()
    })
    .map(|layer| HWND(layer as *mut _))
}

/// Redesenha o papel de parede que cada monitor já tem. Falso quando não há um por monitor (veja
/// [`wallpaper::repaint`]).
pub fn repaint() -> bool {
    let (answer, answered) = channel();
    let on = STATE.with_borrow_mut(|s| {
        s.send(Job::Repaint(Some(answer)));
        s.is_on()
    });
    // O Explorer não respondeu. Com imagens do Kage na tela, o jeito antigo poria a mesma em todas.
    wait(&answered, REPAINT_WAIT).unwrap_or_else(|| on || wallpaper::has_saved(&folder()))
}

/// A mesma coisa sem esperar, com a cena ainda tocando. Falso com a opção desligada.
pub fn repaint_soon() -> bool {
    STATE.with_borrow_mut(|s| {
        if s.is_on() {
            s.send(Job::Repaint(None));
        }
        s.is_on()
    })
}

/// O motor está fechando: espera o que ainda está a caminho.
pub fn finish() {
    let (answer, answered) = channel();
    let working = STATE.with_borrow_mut(|s| {
        if s.worker.is_some() {
            s.send(Job::Finish(answer));
        }
        s.worker.is_some()
    });
    if working {
        wait(&answered, FINISH_WAIT);
    }
}

/// Espera a thread atendendo as mensagens: ao trocar o papel de parede o Explorer avisa todas as janelas, e
/// ficaria esperando pelas do motor enquanto o motor espera por ele.
fn wait(answered: &Receiver<bool>, limit: Duration) -> Option<bool> {
    let until = Instant::now() + limit;
    loop {
        match answered.try_recv() {
            Ok(answer) => return Some(answer),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => return None,
            Err(_) if Instant::now() >= until => return None,
            Err(_) => {}
        }
        crate::pump_messages();
        unsafe {
            MsgWaitForMultipleObjects(None, false, 5, QS_ALLINPUT);
        }
    }
}

/// Pede à GPU uma cópia do que a tela mostra, sem esperar por ela.
fn shoot(gpu: &Gpu, surface: &mut Surface, source: &Source) -> Result<Option<ID3D11Texture2D>> {
    let Some(picture) = scene::picture(gpu, surface, source)? else { return Ok(None) };
    unsafe {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        picture.texture.GetDesc(&mut desc);
        desc.Usage = D3D11_USAGE_STAGING;
        desc.BindFlags = 0;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
        let mut copy = None;
        gpu.device.CreateTexture2D(&desc, None, Some(&mut copy))?;
        if let Some(copy) = &copy {
            let context = gpu.device.GetImmediateContext()?;
            context.CopyResource(copy, &picture.texture);
            // Com uma imagem parada na tela, nada mais mandaria isto para a GPU.
            context.Flush();
        }
        Ok(copy)
    }
}

fn work(jobs: Receiver<Job>, done: Sender<Done>) {
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        if let Err(e) = CoInitializeEx(None, COINIT_MULTITHREADED).ok() {
            return log(&format!("Papel de parede do Windows: {e}"));
        }
    }
    let dir = folder();
    // O carrossel tentaria de novo a cada troca: o mesmo erro vai uma vez só para o registro.
    let mut last_error = String::new();
    for job in jobs {
        let result = match job {
            Job::Put { shots, round } => put(&dir, shots).map(|shown| {
                // Também recria a camada se ela sumiu, fora do laço do vídeo.
                let layer = desktop::find_workerw().ok().map(|h| h.0 as isize);
                let _ = done.send(Done { round, shown, layer });
            }),
            Job::GiveBack(places) => give_back(&dir, places),
            Job::Repaint(answer) => {
                match (Explorer::connect().and_then(|e| wallpaper::repaint(&e, &dir)), answer) {
                    (Ok(each), Some(answer)) => drop(answer.send(each)),
                    (Ok(false), None) => {
                        wallpaper::touch();
                        desktop::refresh_single_wallpaper();
                        wallpaper::touch();
                    }
                    // Sem resposta, quem espera decide.
                    _ => {}
                }
                continue;
            }
            Job::Finish(answer) => {
                let _ = answer.send(true);
                continue;
            }
        };
        let error = result.err().map(|e| format!("Papel de parede do Windows: {e}")).unwrap_or_default();
        if !error.is_empty() && error != last_error {
            log(&error);
        }
        last_error = error;
    }
    unsafe { CoUninitialize() };
}

/// Logo depois de o Windows entrar, ou de o Explorer reiniciar, ele ainda não responde.
fn connect() -> Result<(Explorer, Vec<Screen>)> {
    let until = Instant::now() + EXPLORER_WAIT;
    loop {
        match Explorer::connect().and_then(|e| wallpaper::Desktop::screens(&e).map(|list| (e, list))) {
            Err(_) if Instant::now() < until => std::thread::sleep(Duration::from_millis(500)),
            result => return result,
        }
    }
}

fn put(dir: &Path, shots: Vec<Shot>) -> Result<Vec<(String, String)>> {
    let (explorer, screens) = connect()?;
    let mut saved = Saved::load(dir);
    let mut shown = Vec::new();
    let (mut new, mut names) = (Vec::new(), Vec::new());
    // Todas gravadas antes da primeira troca: elas saem juntas, e o Explorer mexe na tela uma vez só.
    for shot in shots {
        let Some(id) = find(&screens, device_path(&shot.place.device_name).as_deref(), shot.place.rect) else {
            log(&format!("Papel de parede do Windows: o Explorer não conhece o monitor {}.", shot.monitor));
            continue;
        };
        if saved.shows(&explorer, id, &shot.key) {
            shown.push((shot.monitor, shot.key));
            continue;
        }
        let file = wallpaper::picture_file(dir, id, &shot.key);
        write(&shot.texture, shot.size, &file)?;
        new.push(New { monitor: id.into(), key: shot.key, file });
        names.push(shot.monitor);
    }
    if new.is_empty() {
        return Ok(shown);
    }
    let done = wallpaper::put(&explorer, &mut saved, dir, &new)?;
    shown.extend(names.into_iter().zip(new).filter(|(_, n)| done.contains(&n.monitor)).map(|(name, n)| (name, n.key)));
    wallpaper::sweep(&explorer, &saved, dir)?;
    log(&format!("Papel de parede do Windows: imagem nova em {} monitor(es).", done.len()));
    Ok(shown)
}

fn give_back(dir: &Path, places: Option<Vec<Place>>) -> Result<()> {
    let mut saved = Saved::load(dir);
    if saved.is_empty() {
        return Ok(());
    }
    let (explorer, screens) = connect()?;
    let only: Option<Vec<String>> = places.map(|list| {
        list.iter()
            .filter_map(|p| find(&screens, device_path(&p.device_name).as_deref(), p.rect).map(str::to_string))
            .collect()
    });
    let before = saved.clone();
    wallpaper::give_back(&explorer, &mut saved, dir, only.as_deref())?;
    if saved == before {
        return Ok(());
    }
    log("Papel de parede do Windows: devolvido o que havia antes do Kage.");
    wallpaper::sweep(&explorer, &saved, dir)
}

/// O monitor pelo caminho do dispositivo, ou pelo lugar dele na tela.
fn find<'a>(screens: &'a [Screen], path: Option<&str>, rect: RECT) -> Option<&'a str> {
    let by_path = path.and_then(|p| screens.iter().find(|s| s.id.eq_ignore_ascii_case(p)));
    by_path.or_else(|| screens.iter().find(|s| s.rect == rect)).map(|s| s.id.as_str())
}

/// Caminho da interface do monitor ligado a `\\.\DISPLAYn`, o mesmo que o `IDesktopWallpaper` usa.
fn device_path(device_name: &str) -> Option<String> {
    const EDD_GET_DEVICE_INTERFACE_NAME: u32 = 0x1;
    let mut device = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
    let found =
        unsafe { EnumDisplayDevicesW(&HSTRING::from(device_name), 0, &mut device, EDD_GET_DEVICE_INTERFACE_NAME) };
    let len = device.DeviceID.iter().position(|&c| c == 0).unwrap_or(device.DeviceID.len());
    (found.as_bool() && len > 0).then(|| String::from_utf16_lossy(&device.DeviceID[..len]))
}

/// Lê a cópia da GPU e grava o JPEG. Com outro nome até ficar pronto: um disco cheio não deixa uma imagem
/// cortada para o Windows mostrar.
fn write(texture: &ID3D11Texture2D, (width, height): (u32, u32), file: &Path) -> Result<()> {
    let pixels = read_pixels(texture, width as usize * 4, height as usize)?;
    let partial = file.with_extension("parcial");
    let result = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
        .and_then(|wic| thumb::save_pixels(&wic, &pixels, width, height, QUALITY, &partial))
        .and_then(|_| {
            std::fs::rename(&partial, file).map_err(|e| Error::new(E_FAIL, format!("não gravou {}: {e}", file.display())))
        });
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

/// `row`: bytes de cada linha. Pergunta de tempos em tempos se a GPU já terminou: esperar dentro do Map
/// seguraria o dispositivo, e o vídeo com ele.
fn read_pixels(texture: &ID3D11Texture2D, row: usize, height: usize) -> Result<Vec<u8>> {
    unsafe {
        let context = texture.GetDevice()?.GetImmediateContext()?;
        let until = Instant::now() + COPY_WAIT;
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        loop {
            match context.Map(texture, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut map)) {
                Ok(()) => break,
                Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING && Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(4));
                }
                Err(e) => return Err(e),
            }
        }
        let mut pixels = Vec::with_capacity(row * height);
        for y in 0..height {
            let line = (map.pData as *const u8).add(y * map.RowPitch as usize);
            pixels.extend_from_slice(std::slice::from_raw_parts(line, row));
        }
        context.Unmap(texture, 0);
        Ok(pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::NormRect;

    const FRAME: Duration = Duration::from_millis(33);

    fn monitor(number: usize) -> Monitor {
        let left = (number as i32 - 1) * 1920;
        Monitor {
            number,
            device_name: format!(r"\\.\DISPLAY{number}"),
            id: format!("TELA{number}"),
            rect: RECT { left, top: 0, right: left + 1920, bottom: 1080 },
            primary: number == 1,
        }
    }

    fn placement(right: i32) -> Placement {
        Placement { source: NormRect::FULL, target: RECT { left: 0, top: 0, right, bottom: 1080 } }
    }

    fn target(number: usize, video: bool) -> Target {
        Target::new(&monitor(number), Path::new("a.mp4"), &kage_core::Look::default(), Some(&placement(1920)), video)
    }

    /// Toca por `time` a partir de `from`, um quadro a cada 33 ms.
    fn play(target: &mut Target, from: Instant, time: Duration) -> Instant {
        let mut now = from;
        while now < from + time + FRAME {
            target.drawn(now);
            now += FRAME;
        }
        now
    }

    #[test]
    fn a_new_picture_only_when_what_is_seen_changes() {
        let (m, file) = (monitor(1), Path::new("a.mp4"));
        let look = kage_core::Look::default();
        let same = key(&m, file, &look, Some(&placement(1920)));
        assert_eq!(same, key(&m, file, &kage_core::Look { speed: 150.0, ..look }, Some(&placement(1920))), "velocidade não muda a imagem");
        assert_ne!(same, key(&m, Path::new("b.mp4"), &look, Some(&placement(1920))), "outro wallpaper");
        assert_ne!(same, key(&m, file, &look, Some(&placement(1000))), "outro encaixe");
        assert_ne!(same, key(&m, file, &look, None));
        for other in [
            kage_core::Look { brightness: 80.0, ..look },
            kage_core::Look { contrast: 80.0, ..look },
            kage_core::Look { saturation: 0.0, ..look },
        ] {
            assert_ne!(same, key(&m, file, &other, Some(&placement(1920))), "outra cor");
        }
        let bigger = Monitor { rect: RECT { left: 0, top: 0, right: 2560, bottom: 1440 }, ..m };
        assert_ne!(same, key(&bigger, file, &look, Some(&placement(1920))), "outra resolução");
    }

    #[test]
    fn the_same_name_with_another_content_is_another_picture() {
        let file = std::env::temp_dir().join(format!("kage-still-{}.mp4", std::process::id()));
        let look = kage_core::Look::default();
        std::fs::write(&file, "um").unwrap();
        let before = key(&monitor(1), &file, &look, None);
        std::fs::write(&file, "outro").unwrap();
        assert_ne!(before, key(&monitor(1), &file, &look, None));
        let _ = std::fs::remove_file(&file);
    }

    #[test]
    fn a_video_waits_until_it_has_really_played() {
        let start = Instant::now();
        let mut t = target(1, true);
        let paused = play(&mut t, start, Duration::from_millis(500));
        assert_eq!(t.ripe_at, None, "ainda no começo, que pode ser preto");
        // Coberto por uma hora: ao voltar, o vídeo está no meio segundo dele.
        let back = paused + Duration::from_secs(3600);
        play(&mut t, back, Duration::from_millis(300));
        assert_eq!(t.ripe_at, None);
        play(&mut t, back + Duration::from_millis(330), Duration::from_millis(1000));
        assert!(t.ripe_at.is_some());
    }

    #[test]
    fn a_picture_only_waits_for_the_fade() {
        let start = Instant::now();
        let mut t = target(1, false);
        assert!(due(std::slice::from_ref(&t), start, |_| true).is_empty(), "nada na tela ainda");
        t.drawn(start);
        let list = [t];
        assert!(due(&list, start + Duration::from_secs(1), |_| true).is_empty());
        assert_eq!(due(&list, start + SETTLE, |_| true), [0]);
        assert!(due(&list, start + SETTLE, |_| false).is_empty(), "o vídeo soltou o decodificador");
    }

    #[test]
    fn monitors_go_together_but_a_covered_one_does_not_hold_the_others() {
        let start = Instant::now();
        let mut list = [target(1, true), target(2, true)];
        play(&mut list[0], start, SETTLE);
        play(&mut list[1], start, Duration::from_millis(100));
        let ripe = list[0].ripe_at.unwrap();
        assert!(due(&list, ripe, |_| true).is_empty(), "espera um pouco pelo outro");
        assert_eq!(due(&list, ripe + TOGETHER, |_| true), [0], "mas não para sempre");
        play(&mut list[1], start + Duration::from_millis(130), SETTLE);
        let ripe = ripe.max(list[1].ripe_at.unwrap());
        assert_eq!(due(&list, ripe, |_| true), [0, 1]);
        list[0].taken = true;
        assert_eq!(due(&list, ripe, |_| true), [1], "uma vez só por cena");
    }

    #[test]
    fn turning_the_option_on_uses_the_scene_that_is_already_playing() {
        let start = Instant::now();
        let mut state = State { on: Some(false), ..Default::default() };
        let mut t = target(1, false);
        t.drawn(start);
        state.scene(vec![t], &[]);
        assert_eq!(state.next_wake(start), None, "desligada, não acorda ninguém");
        state.configure(true);
        assert_eq!(state.next_wake(start), Some(start + SETTLE));
        assert_eq!(due(&state.targets, start + SETTLE, |_| true), [0]);
        assert!(state.worker.is_none(), "sem nada a fazer, nem abre a thread");
        // Passou da hora sem dar para fotografar: não fica acordando sem parar.
        assert_eq!(state.next_wake(start + SETTLE + TOGETHER), None);
    }

    #[test]
    fn the_carousel_coming_back_to_the_same_wallpaper_does_not_shoot_again() {
        let mut state = State { on: Some(true), ..Default::default() };
        state.scene(vec![target(1, true), target(2, true)], &[]);
        assert!(state.targets.iter().all(|t| !t.taken));
        let key = state.targets[0].key.clone();
        state.shown.insert("TELA1".into(), key);
        state.scene(vec![target(1, true), target(2, true)], &[]);
        assert_eq!([state.targets[0].taken, state.targets[1].taken], [true, false]);
        // Desligou e ligou: a pessoa recebeu o dela de volta, então precisa de foto nova.
        state.shown.insert("TELA2".into(), state.targets[1].key.clone());
        (state.on, state.round) = (None, 7);
        state.configure(true);
        assert!(state.shown.is_empty() && state.targets.iter().all(|t| !t.taken));
        assert_eq!(state.round, 8, "o que ainda estava a caminho não conta");
    }

    #[test]
    fn finds_the_monitor_by_the_device_or_by_the_place() {
        let rect = |left| RECT { left, top: 0, right: left + 1920, bottom: 1080 };
        let screens = [
            Screen { id: r"\\?\DISPLAY#DELA222#5&1#{e6f07b5f}".into(), rect: rect(0) },
            Screen { id: r"\\?\DISPLAY#AOC2402#5&2#{e6f07b5f}".into(), rect: rect(-1920) },
        ];
        assert_eq!(find(&screens, Some(r"\\?\display#aoc2402#5&2#{e6f07b5f}"), rect(0)), Some(screens[1].id.as_str()));
        assert_eq!(find(&screens, Some("outro"), rect(0)), Some(screens[0].id.as_str()));
        assert_eq!(find(&screens, None, rect(5000)), None);
    }

    /// A camada some com o vídeo tocando, como no Windows 11 24H2. No lugar dela, janelas escondidas deste teste:
    /// `KAGE_STILL_FILE=<vídeo> cargo test -p kage-engine the_video_survives -- --ignored --nocapture`.
    #[test]
    #[ignore = "conferência: precisa de placa de vídeo e de um vídeo em KAGE_STILL_FILE"]
    fn the_video_survives_the_layer_going_away() {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_EX_TOOLWINDOW, WS_POPUP};
        use windows_core::w;
        let file = PathBuf::from(std::env::var_os("KAGE_STILL_FILE").expect("defina KAGE_STILL_FILE"));
        let layer = || unsafe { CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_POPUP, 0, 0, 8, 8, None, None, None, None) };
        crate::with_media_foundation(|| {
            let gpu = Gpu::new()?;
            let mut source = Source::open(&gpu, &file)?;
            crate::wait_until_ready(&[&source], &mut || {})?;
            let monitor = monitor(1);
            let size = source.size().unwrap_or_default();
            let first = layer()?;
            let mut surface = Surface::new(&gpu, first, &monitor, 0)?;
            surface.set_placement(Some(crate::layout::place(size, monitor.rect, crate::FitMode::Fill)), size);
            let Source::Video(video) = &mut source else { panic!("KAGE_STILL_FILE precisa ser um vídeo") };
            let mut play = |surface: &mut Surface, time: Duration| -> Result<f64> {
                let start = Instant::now();
                while start.elapsed() < time {
                    video.set_playing(&gpu, true)?;
                    if video.tick()? && let Some(player) = video.player() {
                        surface.draw_video(&gpu, player)?;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(video.resume_position())
            };
            let before = play(&mut surface, Duration::from_millis(1000))?;
            unsafe { DestroyWindow(first)? };
            assert!(!surface.is_alive(), "a tela morre com a camada");
            assert!(surface.keep_in_place(first).is_err());
            // Alguns quadros ainda vão para a janela morta, sem derrubar a cena.
            let lost = play(&mut surface, Duration::from_millis(100))?;
            let started = Instant::now();
            surface.hang_again(&gpu, layer()?)?;
            println!("tela nova em {:?}", started.elapsed());
            assert!(surface.is_alive());
            let after = play(&mut surface, Duration::from_millis(500))?;
            println!("posição do vídeo: {before:.2} s, {lost:.2} s sem camada, {after:.2} s na nova");
            assert!(before < lost && lost < after, "o vídeo não recomeça");
            // Prender numa camada que já não existe dá o erro que o motor reconhece.
            let gone = surface.hang_again(&gpu, first).unwrap_err();
            assert_eq!(gone.code(), windows::Win32::Foundation::ERROR_INVALID_WINDOW_HANDLE.to_hresult());
            Ok(())
        })
        .unwrap();
    }

    /// Da GPU ao JPEG, sem janela nenhuma e sem chegar perto do papel de parede:
    /// `KAGE_STILL_FILE=<vídeo, imagem ou GIF> KAGE_STILL_OUT=<saida.jpg> cargo test -p kage-engine a_frame -- --ignored --nocapture`.
    #[test]
    #[ignore = "conferência: precisa de placa de vídeo e de um arquivo em KAGE_STILL_FILE"]
    fn a_frame_becomes_a_jpeg_without_holding_the_video() {
        let var = |name: &str| PathBuf::from(std::env::var_os(name).expect("defina KAGE_STILL_FILE e KAGE_STILL_OUT"));
        let (file, out) = (var("KAGE_STILL_FILE"), var("KAGE_STILL_OUT"));
        crate::with_media_foundation(|| {
            let gpu = Gpu::new()?;
            let mut source = Source::open(&gpu, &file)?;
            crate::wait_until_ready(&[&source], &mut || {})?;
            let monitor = Monitor { rect: RECT { left: 0, top: 0, right: 3840, bottom: 2160 }, ..monitor(1) };
            let size = source.size().unwrap_or_default();
            let mut surface = Surface::waiting(&monitor, 0);
            surface.set_colors(&gpu, &kage_core::Look { saturation: 40.0, ..Default::default() })?;
            let place = crate::layout::place(size, monitor.rect, crate::FitMode::Fit);
            surface.set_placement(crate::layout::clip(&place, monitor.rect), size);
            if let Source::Video(video) = &mut source {
                video.set_playing(&gpu, true)?;
                let start = Instant::now();
                while start.elapsed() < SETTLE {
                    video.tick()?;
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            let started = Instant::now();
            let texture = shoot(&gpu, &mut surface, &source)?.expect("sem imagem");
            println!("no laço do vídeo: {:?}", started.elapsed());
            let (row, height) = (monitor.width() as usize * 4, monitor.height() as usize);
            let started = Instant::now();
            // Em outra thread, como no motor.
            let read = std::thread::scope(|s| s.spawn(|| read_pixels(&texture, row, height).map(|p| p.len())).join());
            println!("leitura: {:?} em {:?}", read.unwrap()?, started.elapsed());
            let started = Instant::now();
            write(&texture, (monitor.width(), monitor.height()), &out)?;
            println!("leitura e JPEG: {:?}, {} bytes", started.elapsed(), std::fs::metadata(&out).unwrap().len());
            Ok(())
        })
        .unwrap();
    }
}
