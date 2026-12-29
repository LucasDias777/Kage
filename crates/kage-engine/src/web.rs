//! A página da web como fonte de imagens. Quem a desenha é outro processo deste mesmo programa (`--web`), e a
//! conversa com ele está em [`kage_core::web`]. Aqui fica o lado do motor: abrir, pausar e fechar esse
//! navegador, e copiar da textura dividida a imagem mais nova.
//!
//! Nada aqui faz o laço principal esperar: uma página leva segundos para abrir, ou não abre nunca. Enquanto
//! isso a tela fica com o que já tinha (veja [`crate::surface::Surface::hold`]).

use std::io::{self, BufRead, BufReader, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use kage_core::web::{Address, Failure, Order, Report, read_shortcut};
use windows::Win32::Foundation::{E_INVALIDARG, HANDLE, RECT, S_OK};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap1;
use windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Device1, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::IDXGIKeyedMutex;
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows::Win32::System::Memory::{FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, UnmapViewOfFile};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows_core::{Error, Interface, PCWSTR, Result};

use crate::gpu::Gpu;
use crate::saver::nudge;
use crate::surface::Surface;
use crate::{layout, log, thumb};

/// O primeiro argumento do processo do navegador.
pub const ARG: &str = "--web";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Por menos que isto a página nem para: foi só uma janela passando na frente.
const GRACE: Duration = Duration::from_secs(1);
/// Quanto esperar a primeira imagem. Um vídeo numa internet lenta demora.
const OPEN_LIMIT: Duration = Duration::from_secs(60);
/// Quanto esperar para abrir de novo depois de cada falha seguida. Daí em diante, sempre a última.
const RETRY: [Duration; 4] =
    [Duration::from_secs(5), Duration::from_secs(15), Duration::from_secs(60), Duration::from_secs(5 * 60)];
/// Com a página no ar há mais que isto, uma falha conta como a primeira.
const STEADY: Duration = Duration::from_secs(60);
/// Ao fechar, quanto esperar o navegador dizer em que ponto o vídeo parou.
const POSITION_WAIT: Duration = Duration::from_millis(500);
/// Quanto esperar pela textura quando o navegador está desenhando nela, e quando tentar de novo.
const LOCK_WAIT_MS: u32 = 4;
const TRY_AGAIN: Duration = Duration::from_millis(2);
/// Quanto o navegador tem para sair sozinho antes de ser encerrado, e quanto o motor espera por ele ao fechar.
const LEAVING: Duration = Duration::from_secs(3);
const CLOSING: Duration = Duration::from_millis(1500);
/// Mais que isto gasta memória de vídeo sem melhorar o que se vê.
const LARGEST_SIDE: u32 = 4096;
/// A foto da miniatura: o tamanho da página, e quanto esperar ela se desenhar.
const SHOT_SIZE: (u32, u32) = (1920, 1080);
const SHOT_LIMIT: Duration = Duration::from_secs(30);

// ---------- as decisões ----------

/// O tamanho em que a página é desenhada: o do maior monitor que a mostra ou, em Estender, o da área de todos.
pub fn page_size(screens: impl Iterator<Item = RECT>, span: bool) -> (u32, u32) {
    let size = |r: RECT| ((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32);
    let (w, h) = if span {
        size(layout::bounding(screens))
    } else {
        // No empate entre um monitor deitado e um em pé, o deitado: é como a maioria das páginas é feita.
        screens.map(size).max_by_key(|(w, h)| (u64::from(*w) * u64::from(*h), *w)).unwrap_or(SHOT_SIZE)
    };
    let scale = f64::from(LARGEST_SIDE) / f64::from(w.max(h).max(LARGEST_SIDE));
    let shrink = |side: u32| ((f64::from(side) * scale).round() as u32).max(1);
    (shrink(w), shrink(h))
}

/// Como o navegador deve estar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    On,
    Paused,
    Closed,
}

/// `idle`: há quanto tempo ninguém vê a página. `close_after`: quanto tempo parada até fechar; `None`, nunca.
fn stage(idle: Option<Duration>, close_after: Option<Duration>) -> Stage {
    match idle {
        Some(idle) if close_after.is_some_and(|after| idle >= after) => Stage::Closed,
        Some(idle) if idle >= GRACE => Stage::Paused,
        _ => Stage::On,
    }
}

/// Quanto esperar para abrir de novo depois da falha de número `count`, a partir de 1. `None`: não adianta.
fn retry_after(why: Failure, count: usize) -> Option<Duration> {
    match why {
        Failure::NoRuntime | Failure::Refused => None,
        Failure::Network | Failure::Crashed => Some(RETRY[count.clamp(1, RETRY.len()) - 1]),
    }
}

fn explain(why: Failure) -> &'static str {
    match why {
        Failure::NoRuntime => "falta neste Windows o WebView2 da Microsoft, que desenha as páginas",
        Failure::Network => "sem internet, ou o site não respondeu",
        Failure::Refused => "o dono do vídeo não deixa tocar fora do YouTube, ou o vídeo não existe mais",
        Failure::Crashed => "o navegador fechou sozinho",
    }
}

// ---------- a fonte ----------

/// O que chega do navegador.
enum News {
    Frames(Shared),
    Told(Report),
}

/// A textura e o contador de quadros. Os identificadores já são deste processo, e fecham com este valor.
struct Shared {
    texture: OwnedHandle,
    counter: OwnedHandle,
}

/// Abre um navegador e devolve por onde falar com ele e por onde ouvi-lo.
type Launch = Box<dyn Fn() -> (Sender<Order>, Receiver<News>)>;

/// Um navegador aberto e o que ele já sabe.
struct Browser {
    orders: Sender<Order>,
    news: Receiver<News>,
    size: (u32, u32),
    volume: f64,
    rate: f64,
    on: bool,
    /// Desde quando a primeira imagem é esperada, e quando ela veio.
    waiting_since: Instant,
    shown_at: Option<Instant>,
    paused_at: Instant,
    /// Já disse onde o vídeo parou nesta pausa.
    position_told: bool,
}

impl Browser {
    /// Se ele já saiu, quem conta é a outra ponta.
    fn tell(&self, order: Order) {
        let _ = self.orders.send(order);
    }
}

pub struct WebSource {
    /// O nome do atalho. O endereço inteiro não vai para o registro: ele pode trazer algo da pessoa.
    name: String,
    address: Address,
    launch: Launch,
    /// O tamanho pedido ao navegador.
    size: (u32, u32),
    browser: Option<Browser>,
    link: Option<Link>,
    /// A última imagem, que continua valendo com o navegador fechado.
    picture: Option<Picture>,
    frame: u64,
    /// Há quadro novo, mas a textura estava ocupada.
    behind: bool,
    idle_since: Option<Instant>,
    /// Onde o vídeo do YouTube parou.
    position: Option<f64>,
    failures: usize,
    retry_at: Option<Instant>,
    given_up: bool,
    /// Não abriu, e o carrossel ainda não sabe.
    failed: bool,
    /// A última falha que foi para o registro, para não repetir a mesma a cada tentativa.
    noted: Option<(Failure, Option<Duration>)>,
    /// Velocidade escolhida no "Customizar" (1 = normal).
    pub rate: f64,
    /// Som, de 0 (mudo) a 1. Vale a partir do próximo `tick`.
    pub volume: f64,
    /// A placa de vídeo do motor, para o navegador usar a mesma.
    pub adapter: Option<i64>,
    /// Parar já, sem a folga de uma janela passando: o protetor de tela está perguntando algo ao Windows.
    pub hush: bool,
}

impl WebSource {
    /// Só lê o atalho. O navegador abre quando alguém for ver a página.
    pub fn open(shortcut: &Path) -> Result<Self> {
        let address = read_shortcut(shortcut)
            .ok_or_else(|| Error::new(E_INVALIDARG, format!("não é um atalho de página: {}", shortcut.display())))?;
        let name = shortcut.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        Ok(Self::new(name, address, Box::new(launch)))
    }

    fn new(name: String, address: Address, launch: Launch) -> Self {
        Self {
            name,
            address,
            launch,
            size: SHOT_SIZE,
            browser: None,
            link: None,
            picture: None,
            frame: 0,
            behind: false,
            idle_since: None,
            position: None,
            failures: 0,
            retry_at: None,
            given_up: false,
            failed: false,
            noted: None,
            rate: 1.0,
            volume: 0.0,
            adapter: None,
            hush: false,
        }
    }

    pub fn is_playing(&self) -> bool {
        self.browser.as_ref().is_some_and(|b| b.on && b.shown_at.is_some())
    }

    pub fn is_youtube(&self) -> bool {
        matches!(self.address, Address::Youtube { .. })
    }

    /// Uma cena nova: alguém mexeu em alguma coisa, e o que parecia sem jeito ganha outra chance.
    pub fn start_over(&mut self) {
        self.given_up = false;
    }

    /// O tamanho em que a página deve ser desenhada. Mudar não a recarrega.
    pub fn set_size(&mut self, size: (u32, u32)) {
        self.size = size;
    }

    /// O tamanho da imagem de agora ou, antes da primeira, o pedido.
    pub fn size(&self) -> (u32, u32) {
        self.picture.as_ref().map_or(self.size, |p| p.size)
    }

    pub fn picture(&self) -> Option<(&ID2D1Bitmap1, (u32, u32))> {
        self.picture.as_ref().map(|p| (&p.bitmap, p.size))
    }

    /// Muda a cada imagem nova. Uma página parada não manda outra: por aqui a tela sabe se já mostrou esta.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// Se a página não abriu desde a última consulta.
    pub fn take_failure(&mut self) -> bool {
        std::mem::take(&mut self.failed)
    }

    /// Cala na hora, sem esperar o próximo `tick`.
    pub fn silence(&mut self) {
        self.volume = 0.0;
        self.sync();
    }

    /// O vídeo volta ao começo. Uma página comum continua como está.
    pub fn restart(&mut self) {
        if !self.is_youtube() {
            return;
        }
        self.position = None;
        if let Some(browser) = &self.browser {
            browser.tell(Order::Restart);
        }
    }

    /// Abre, pausa ou fecha o navegador. `wanted`: a página está à vista, ou deve a primeira imagem a uma tela.
    /// `close_after`: quanto tempo parada até fechar. Verdadeiro quando fechou.
    pub fn drive(&mut self, wanted: bool, close_after: Option<Duration>, now: Instant) -> bool {
        self.idle_since = if wanted { None } else { self.idle_since.or(Some(now)) };
        let stage = match stage(self.idle_since.map(|at| now.saturating_duration_since(at)), close_after) {
            Stage::On if self.hush => Stage::Paused,
            stage => stage,
        };
        let is_video = self.is_youtube();
        let Some(browser) = &mut self.browser else {
            if wanted && !self.given_up && self.retry_at.is_none_or(|at| now >= at) {
                self.launch(now);
            }
            return false;
        };
        if stage == Stage::On {
            if wanted && !browser.on {
                (browser.on, browser.waiting_since) = (true, now);
                browser.tell(Order::Play { on: true });
            }
            return false;
        }
        if browser.on {
            (browser.on, browser.paused_at, browser.position_told) = (false, now, false);
            browser.tell(Order::Play { on: false });
        }
        // Só um vídeo que já apareceu tem ponto para guardar.
        let owes_position = is_video && browser.shown_at.is_some() && !browser.position_told;
        if stage != Stage::Closed || owes_position && now < browser.paused_at + POSITION_WAIT {
            return false;
        }
        self.close(now);
        log(&format!("Página {}: navegador fechado; a última imagem fica na tela.", self.name));
        true
    }

    fn launch(&mut self, now: Instant) {
        if self.noted.is_none() {
            log(&format!("Página {}: abrindo.", self.name));
        }
        let (orders, news) = (self.launch)();
        let browser = Browser {
            orders,
            news,
            size: self.size,
            volume: 0.0,
            rate: 1.0,
            on: true,
            waiting_since: now,
            shown_at: None,
            paused_at: now,
            position_told: false,
        };
        browser.tell(Order::Open {
            url: self.address.url(),
            width: self.size.0,
            height: self.size.1,
            engine: std::process::id(),
            thread: unsafe { GetCurrentThreadId() },
            adapter: self.adapter,
            start: self.position,
        });
        self.browser = Some(browser);
        self.retry_at = None;
    }

    /// Larga o navegador, que sai sozinho. Verdadeiro se ele chegou a mostrar a página.
    fn close(&mut self, now: Instant) -> bool {
        self.link = None;
        self.behind = false;
        let shown_at = self.browser.take().and_then(|b| b.shown_at);
        if shown_at.is_some_and(|at| now.saturating_duration_since(at) >= STEADY) {
            self.failures = 0;
        }
        shown_at.is_some()
    }

    /// Conta ao navegador o que mudou desde a última vez.
    fn sync(&mut self) {
        let Some(browser) = &mut self.browser else { return };
        // Até a primeira imagem o som também espera: seria o de algo que não se vê.
        let volume = if browser.shown_at.is_some() { self.volume } else { 0.0 };
        if browser.volume != volume {
            browser.volume = volume;
            browser.tell(Order::Volume { level: volume });
        }
        if browser.rate != self.rate {
            browser.rate = self.rate;
            browser.tell(Order::Speed { rate: self.rate });
        }
        if browser.size != self.size {
            browser.size = self.size;
            browser.tell(Order::Resize { width: self.size.0, height: self.size.1 });
        }
    }

    /// Ouve o navegador e copia a imagem mais nova. Verdadeiro quando ela mudou. Só dá erro com a placa de vídeo
    /// perdida: o resto é problema da página, que tenta de novo sozinha.
    pub fn tick(&mut self, gpu: &Gpu, now: Instant) -> Result<bool> {
        if let Some(shared) = self.hear(now) {
            match Link::open(gpu, shared) {
                Ok(link) => self.link = Some(link),
                Err(e) if gpu.is_lost() => return Err(e),
                Err(e) => self.fail(Failure::Crashed, &format!("a imagem dela não abriu: {e}"), now),
            }
        }
        let copied = self.link.as_mut().map_or(Ok(Copied::Same), |link| link.copy(gpu, &mut self.picture));
        self.behind = matches!(copied, Ok(Copied::Busy));
        let changed = matches!(copied, Ok(Copied::New));
        match copied {
            Ok(Copied::New) => self.arrived(now),
            Ok(_) => {}
            Err(e) if gpu.is_lost() => return Err(e),
            Err(e) => self.fail(Failure::Crashed, &format!("a imagem dela não veio: {e}"), now),
        }
        self.sync();
        Ok(changed)
    }

    /// Lê o que o navegador contou. Devolve a textura nova, se veio uma.
    fn hear(&mut self, now: Instant) -> Option<Shared> {
        let mut shared = None;
        loop {
            let browser = self.browser.as_mut()?;
            match browser.news.try_recv() {
                Ok(News::Frames(frames)) => shared = Some(frames),
                Ok(News::Told(Report::Position { at })) if browser.shown_at.is_some() => {
                    browser.position_told = true;
                    self.position = Some(at);
                }
                Ok(News::Told(Report::Failed { why, detail })) => {
                    self.fail(why, &detail, now);
                    return None;
                }
                Ok(News::Told(_)) => {}
                Err(TryRecvError::Disconnected) => {
                    self.fail(Failure::Crashed, "saiu sem avisar", now);
                    return None;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        let browser = self.browser.as_ref()?;
        if browser.on && browser.shown_at.is_none() && now >= browser.waiting_since + OPEN_LIMIT {
            self.fail(Failure::Network, &format!("nenhuma imagem em {} s", OPEN_LIMIT.as_secs()), now);
            return None;
        }
        shared
    }

    /// Chegou uma imagem.
    fn arrived(&mut self, now: Instant) {
        self.frame += 1;
        let Some(browser) = self.browser.as_mut().filter(|b| b.shown_at.is_none()) else { return };
        browser.shown_at = Some(now);
        self.noted = None;
        let took = now.saturating_duration_since(browser.waiting_since).as_secs_f64();
        log(&format!("Página {}: primeira imagem em {took:.1} s.", self.name));
    }

    /// A página não abriu ou caiu. A tela continua com o que tem, e a próxima tentativa fica marcada.
    fn fail(&mut self, why: Failure, detail: &str, now: Instant) {
        self.failed |= !self.close(now);
        self.failures += 1;
        let wait = retry_after(why, self.failures);
        self.retry_at = wait.map(|w| now + w);
        self.given_up = wait.is_none();
        if self.noted.replace((why, wait)) != Some((why, wait)) {
            let next = wait.map_or("fica assim até você trocar o wallpaper".into(), |w| format!("tenta de novo em {} s", w.as_secs()));
            log(&format!("Página {}: {}; {next}. [{detail}]", self.name, explain(why)));
        }
    }

    /// Quando acordar por causa desta página. Um quadro novo acorda o laço sozinho.
    pub fn next_wake(&self, now: Instant, close_after: Option<Duration>) -> Option<Instant> {
        let Some(browser) = &self.browser else {
            return self.retry_at.filter(|_| self.idle_since.is_none());
        };
        if self.behind {
            return Some(now + TRY_AGAIN);
        }
        let late = (browser.on && browser.shown_at.is_none()).then(|| browser.waiting_since + OPEN_LIMIT);
        let rest = self.idle_since.and_then(|at| {
            let close = close_after.map(|after| at + after);
            if browser.on {
                Some(close.map_or(at + GRACE, |close| close.min(at + GRACE)))
            } else {
                close.map(|close| close.max(browser.paused_at + POSITION_WAIT))
            }
        });
        late.into_iter().chain(rest).min()
    }
}

// ---------- a imagem ----------

/// A cópia do motor. O navegador escreve na dele a qualquer momento; esta só muda aqui.
struct Picture {
    texture: ID3D11Texture2D,
    bitmap: ID2D1Bitmap1,
    size: (u32, u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Copied {
    Same,
    /// O navegador está desenhando nela agora.
    Busy,
    New,
}

/// A textura dividida com o navegador.
struct Link {
    texture: ID3D11Texture2D,
    mutex: IDXGIKeyedMutex,
    counter: Counter,
    size: (u32, u32),
    /// O número do último quadro copiado.
    seen: Option<u32>,
}

/// O número do último quadro, na memória dividida.
struct Counter(MEMORY_MAPPED_VIEW_ADDRESS);

impl Counter {
    fn read(&self) -> u32 {
        unsafe { AtomicU32::from_ptr(self.0.Value.cast()) }.load(Ordering::Acquire)
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        let _ = unsafe { UnmapViewOfFile(self.0) };
    }
}

impl Link {
    /// Os identificadores fecham no fim daqui: a textura e a memória abertas não dependem mais deles.
    fn open(gpu: &Gpu, shared: Shared) -> Result<Self> {
        let device: ID3D11Device1 = gpu.device.cast()?;
        unsafe {
            let texture: ID3D11Texture2D = device.OpenSharedResource1(HANDLE(shared.texture.as_raw_handle()))?;
            let view = MapViewOfFile(HANDLE(shared.counter.as_raw_handle()), FILE_MAP_READ, 0, 0, size_of::<u32>());
            if view.Value.is_null() {
                return Err(Error::from_thread());
            }
            let counter = Counter(view);
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            Ok(Self { mutex: texture.cast()?, texture, counter, size: (desc.Width, desc.Height), seen: None })
        }
    }

    fn copy(&mut self, gpu: &Gpu, picture: &mut Option<Picture>) -> Result<Copied> {
        // Lido antes da textura: um quadro que chegue no meio é copiado de novo, e nenhum se perde.
        let count = self.counter.read();
        // Zero: ainda não há quadro nenhum nela.
        if count == 0 || self.seen == Some(count) {
            return Ok(Copied::Same);
        }
        let fits = picture.as_ref().is_some_and(|p| p.size == self.size);
        let fresh = if fits { None } else { Some(self.blank(gpu)?) };
        let Some(target) = fresh.as_ref().or(picture.as_ref()) else { return Ok(Copied::Same) };
        if !lock(&self.mutex)? {
            return Ok(Copied::Busy);
        }
        unsafe {
            let context = gpu.device.GetImmediateContext();
            if let Ok(context) = &context {
                context.CopyResource(&target.texture, &self.texture);
            }
            self.mutex.ReleaseSync(0)?;
            context?;
        }
        if fresh.is_some() {
            *picture = fresh;
        }
        self.seen = Some(count);
        Ok(Copied::New)
    }

    fn blank(&self, gpu: &Gpu) -> Result<Picture> {
        let (texture, bitmap) = Surface::create_base(gpu, self.size)?;
        Ok(Picture { texture, bitmap, size: self.size })
    }
}

/// Pega a vez de usar a textura. Falso se o navegador ainda está com ela: isso vem como um código de sucesso, que
/// o `AcquireSync` do `windows` não deixa ver. Daí a chamada direta.
fn lock(mutex: &IDXGIKeyedMutex) -> Result<bool> {
    let code = unsafe { (Interface::vtable(mutex).AcquireSync)(Interface::as_raw(mutex), 0, LOCK_WAIT_MS) };
    code.ok()?;
    Ok(code == S_OK)
}

// ---------- o processo ----------

/// Navegadores que ainda não saíram.
static OPEN: AtomicUsize = AtomicUsize::new(0);

fn launch() -> (Sender<Order>, Receiver<News>) {
    let (orders, to_do) = channel();
    let (tell, news) = channel();
    let engine = unsafe { GetCurrentThreadId() };
    OPEN.fetch_add(1, Ordering::SeqCst);
    let thread = std::thread::Builder::new().name("navegador".into()).spawn(move || {
        keep(to_do, tell, engine);
        OPEN.fetch_sub(1, Ordering::SeqCst);
    });
    // Sem a thread, as pontas dela já se fecharam, e a página conta isso como uma queda.
    if thread.is_err() {
        OPEN.fetch_sub(1, Ordering::SeqCst);
    }
    (orders, news)
}

/// A vida de um navegador, numa thread dele: criar e encerrar um processo demora, e o wallpaper não espera.
/// Acaba quando a fonte larga a ponta dela.
fn keep(orders: Receiver<Order>, news: Sender<News>, engine: u32) {
    let child = std::env::current_exe().and_then(|program| {
        Command::new(program)
            .arg(ARG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
    });
    let mut child = match child {
        Ok(child) => child,
        Err(e) => {
            let _ = news.send(News::Told(Report::Failed { why: Failure::Crashed, detail: format!("não abriu: {e}") }));
            return nudge(engine);
        }
    };
    tie(&child);
    if let Some(output) = child.stdout.take() {
        let _ = std::thread::Builder::new().name("navegador-ouvir".into()).spawn(move || listen(output, news, engine));
    }
    if let Some(mut input) = child.stdin.take() {
        let mut say = |order: Order| -> io::Result<()> {
            let line = serde_json::to_string(&order)? + "\n";
            input.write_all(line.as_bytes())
        };
        if orders.iter().all(|order| say(order).is_ok()) {
            let _ = say(Order::Quit);
        }
    }
    let until = Instant::now() + LEAVING;
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() >= until {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Passa adiante o que o navegador conta, até ele sair.
fn listen(output: ChildStdout, news: Sender<News>, engine: u32) {
    for line in BufReader::new(output).lines().map_while(io::Result::ok) {
        let Ok(report) = serde_json::from_str::<Report>(&line) else { continue };
        let what = match report {
            // Já com dono: se ninguém for ler, os identificadores fecham aqui mesmo.
            Report::Ready { texture, counter, .. } => News::Frames(unsafe {
                Shared {
                    texture: OwnedHandle::from_raw_handle(texture as usize as RawHandle),
                    counter: OwnedHandle::from_raw_handle(counter as usize as RawHandle),
                }
            }),
            other => News::Told(other),
        };
        // Ninguém mais ouve quando a página foi trocada. Ainda assim lê até o fim: uma textura que chegue agora
        // já é deste processo, e só fecha passando por aqui.
        if news.send(what).is_ok() {
            nudge(engine);
        }
    }
    drop(news);
    nudge(engine);
}

/// Se o motor cair, o Windows encerra o navegador junto, com todos os processos que ele abriu.
fn tie(child: &Child) {
    // Fica aberto até o motor acabar: é o fechamento dele que encerra o que sobrou.
    static JOB: OnceLock<Option<isize>> = OnceLock::new();
    let job = JOB.get_or_init(|| {
        let job = unsafe {
            CreateJobObjectW(None, PCWSTR::null()).and_then(|job| {
                let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let size = size_of_val(&limits) as u32;
                SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size).map(|_| job)
            })
        };
        job.inspect_err(|e| log(&format!("O navegador das páginas não ficou preso ao motor: {e}"))).ok().map(|job| job.0 as isize)
    });
    if let Some(job) = job {
        // Sem isto ele ainda sai sozinho quando a entrada fecha.
        let _ = unsafe { AssignProcessToJobObject(HANDLE(*job as *mut _), HANDLE(child.as_raw_handle())) };
    }
}

/// O motor está fechando: dá um instante para os navegadores saírem por conta própria e gravarem o que falta.
pub fn finish() {
    let until = Instant::now() + CLOSING;
    while OPEN.load(Ordering::SeqCst) > 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(10));
    }
}

// ---------- a miniatura ----------

/// Abre a página sem mostrar nada e grava a foto dela. Devolve o título.
pub fn shoot(shortcut: &Path, output: &Path) -> std::result::Result<String, (Failure, String)> {
    let address = read_shortcut(shortcut).ok_or((Failure::Refused, "não é um atalho de página".to_string()))?;
    let broken = |what: String| (Failure::Crashed, what);
    // Noutra thread: o navegador prepara o COM do jeito dele, e quem grava a foto usa outro.
    let shot = std::thread::spawn(move || kage_web::shoot(&address, SHOT_SIZE, SHOT_LIMIT))
        .join()
        .unwrap_or_else(|_| Err(broken("a foto não terminou".into())))?;
    crate::with_media_foundation(|| thumb::make_from_pixels(&crate::imaging()?, &shot.pixels, shot.width, shot.height, output))
        .map_err(|e| broken(format!("a foto não foi gravada: {e}")))?;
    Ok(shot.title)
}

/// A linha que `--web-shot` escreve para a janela do Kage.
pub fn answer(shot: &std::result::Result<String, (Failure, String)>) -> String {
    match shot {
        Ok(title) => serde_json::json!({ "title": title }),
        Err((why, _)) => serde_json::json!({ "failure": why }),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    const VIDEO: &str = "https://youtu.be/dQw4w9WgXcQ";
    const PAGE: &str = "https://exemplo.com/";
    const LONG: Option<Duration> = Some(Duration::from_secs(120));

    /// As pontas do navegador, uma por abertura.
    type Ends = Rc<RefCell<Vec<(Receiver<Order>, Option<Sender<News>>)>>>;

    fn source(address: &str) -> (WebSource, Ends) {
        let ends = Ends::default();
        let theirs = ends.clone();
        let launch = move || {
            let (orders, to_do) = channel();
            let (tell, news) = channel();
            theirs.borrow_mut().push((to_do, Some(tell)));
            (orders, news)
        };
        (WebSource::new("teste".into(), Address::parse(address).unwrap(), Box::new(launch)), ends)
    }

    /// As ordens que o último navegador recebeu desde a última consulta.
    fn orders(ends: &Ends) -> Vec<Order> {
        ends.borrow().last().map(|(orders, _)| orders.try_iter().collect()).unwrap_or_default()
    }

    fn report(ends: &Ends, report: Report) {
        ends.borrow().last().unwrap().1.as_ref().unwrap().send(News::Told(report)).unwrap();
    }

    fn failed(why: Failure) -> Report {
        Report::Failed { why, detail: "teste".into() }
    }

    /// Abre e mostra a primeira imagem.
    fn on_screen(web: &mut WebSource, ends: &Ends, now: Instant) {
        web.drive(true, LONG, now);
        assert!(web.hear(now).is_none());
        web.arrived(now);
        web.sync();
        orders(ends);
    }

    fn at(now: Instant, ms: u64) -> Instant {
        now + Duration::from_millis(ms)
    }

    #[test]
    fn the_page_has_the_size_of_the_biggest_screen_that_shows_it() {
        let rect = |left, top, right, bottom| RECT { left, top, right, bottom };
        let (small, big, tall) = (rect(-1920, 0, 0, 1080), rect(0, 0, 2560, 1440), rect(2560, 0, 3640, 1920));
        assert_eq!(page_size([small, big, tall].into_iter(), false), (2560, 1440));
        assert_eq!(page_size([tall].into_iter(), false), (1080, 1920));
        assert_eq!(page_size([small, tall].into_iter(), false), (1920, 1080), "mesma área: a do deitado");
        assert_eq!(page_size([tall, small].into_iter(), false), (1920, 1080));
        assert_eq!(page_size([small, rect(0, 0, 1920, 1080)].into_iter(), true), (3840, 1080), "Estender cobre todos");
        // Três monitores 4K lado a lado: na proporção certa, sem passar do limite.
        let wide = [rect(0, 0, 3840, 2160), rect(3840, 0, 7680, 2160), rect(7680, 0, 11520, 2160)];
        assert_eq!(page_size(wide.into_iter(), true), (4096, 768));
        assert_eq!(page_size(wide.into_iter(), false), (3840, 2160));
    }

    #[test]
    fn a_window_passing_by_does_not_touch_the_browser() {
        let ms = |n| Some(Duration::from_millis(n));
        assert_eq!(stage(None, LONG), Stage::On);
        assert_eq!(stage(ms(999), LONG), Stage::On, "folga");
        assert_eq!(stage(ms(1000), LONG), Stage::Paused);
        assert_eq!(stage(ms(119_999), LONG), Stage::Paused);
        assert_eq!(stage(ms(120_000), LONG), Stage::Closed);
        assert_eq!(stage(ms(9_999_999), None), Stage::Paused, "\"nunca\" só pausa");
        assert_eq!(stage(ms(0), Some(Duration::ZERO)), Stage::Closed, "regra de app que libera a memória na hora");
    }

    #[test]
    fn the_screen_saver_stops_it_at_once_and_only_for_a_moment() {
        let now = Instant::now();
        let (mut web, ends) = source(PAGE);
        on_screen(&mut web, &ends, now);
        assert!(web.is_playing());
        web.hush = true;
        web.drive(true, LONG, now);
        web.drive(true, LONG, at(now, 100));
        assert_eq!(orders(&ends), [Order::Play { on: false }], "sem a folga de uma janela passando");
        assert!(!web.is_playing());
        web.hush = false;
        web.drive(true, LONG, at(now, 200));
        assert_eq!(orders(&ends), [Order::Play { on: true }]);
        assert_eq!(ends.borrow().len(), 1, "o navegador é o mesmo");
    }

    #[test]
    fn waits_longer_after_each_failure_and_some_are_final() {
        let secs: Vec<u64> = (1..=6).map(|n| retry_after(Failure::Network, n).unwrap().as_secs()).collect();
        assert_eq!(secs, [5, 15, 60, 300, 300, 300]);
        assert_eq!(retry_after(Failure::Crashed, 1), Some(RETRY[0]));
        for why in [Failure::NoRuntime, Failure::Refused] {
            assert_eq!(retry_after(why, 1), None);
        }
    }

    #[test]
    fn opens_only_when_someone_is_looking() {
        let now = Instant::now();
        let (mut web, ends) = source(VIDEO);
        web.set_size((2560, 1440));
        web.drive(false, LONG, now);
        assert!(ends.borrow().is_empty(), "ninguém vê: nem abre");
        assert_eq!(web.next_wake(now, LONG), None);
        web.drive(true, LONG, now);
        web.drive(true, LONG, now);
        assert_eq!(ends.borrow().len(), 1);
        let sent = orders(&ends);
        let [Order::Open { url, width: 2560, height: 1440, engine, start: None, .. }] = sent.as_slice() else { panic!("{sent:?}") };
        assert_eq!((url.as_str(), *engine), ("https://www.youtube.com/watch?v=dQw4w9WgXcQ", std::process::id()));
        assert_eq!(web.size(), (2560, 1440), "até a primeira imagem vale o tamanho pedido");
    }

    #[test]
    fn sound_speed_and_size_go_once_each_and_the_sound_waits_for_the_picture() {
        let now = Instant::now();
        let (mut web, ends) = source(VIDEO);
        (web.volume, web.rate) = (0.25, 1.5);
        web.drive(true, LONG, now);
        web.sync();
        assert_eq!(orders(&ends)[1..], [Order::Speed { rate: 1.5 }], "mudo até ter o que mostrar");
        web.arrived(now);
        web.sync();
        web.sync();
        assert_eq!(orders(&ends), [Order::Volume { level: 0.25 }]);
        web.set_size((1920, 1200));
        web.sync();
        assert_eq!(orders(&ends), [Order::Resize { width: 1920, height: 1200 }]);
        web.silence();
        assert_eq!(orders(&ends), [Order::Volume { level: 0.0 }]);
        assert_eq!(ends.borrow().len(), 1, "nada disso recarrega a página");
    }

    #[test]
    fn a_short_pause_keeps_the_browser_and_a_long_one_closes_it_and_comes_back_to_the_same_point() {
        let now = Instant::now();
        let (mut web, ends) = source(VIDEO);
        on_screen(&mut web, &ends, now);
        // Uma janela que só passou.
        assert!(!web.drive(false, LONG, now));
        assert_eq!(web.next_wake(now, LONG), Some(at(now, 1000)));
        web.drive(false, LONG, at(now, 900));
        web.drive(true, LONG, at(now, 950));
        assert!(orders(&ends).is_empty());

        web.drive(false, LONG, at(now, 2000));
        web.drive(false, LONG, at(now, 3000));
        assert_eq!(orders(&ends), [Order::Play { on: false }]);
        report(&ends, Report::Position { at: 42.5 });
        assert!(web.hear(at(now, 3100)).is_none());
        web.drive(true, LONG, at(now, 4000));
        assert_eq!(orders(&ends), [Order::Play { on: true }], "voltou logo: o mesmo navegador");

        web.drive(false, LONG, at(now, 5000));
        web.drive(false, LONG, at(now, 6000));
        assert_eq!(web.next_wake(at(now, 6000), LONG), Some(at(now, 125_000)));
        report(&ends, Report::Position { at: 44.0 });
        web.hear(at(now, 6100));
        assert!(!web.drive(false, LONG, at(now, 124_000)));
        assert!(web.drive(false, LONG, at(now, 125_000)), "pausa longa");
        assert!(web.browser.is_none() && web.next_wake(at(now, 125_000), LONG).is_none());
        assert!(!web.drive(false, LONG, at(now, 126_000)), "fecha uma vez só");
        orders(&ends);

        web.drive(true, LONG, at(now, 200_000));
        assert_eq!(ends.borrow().len(), 2);
        assert!(matches!(orders(&ends).as_slice(), [Order::Open { start: Some(at), .. }] if *at == 44.0));
    }

    #[test]
    fn closing_at_once_still_waits_a_moment_for_the_position() {
        let now = Instant::now();
        let free = Some(Duration::ZERO);
        let (mut web, ends) = source(VIDEO);
        on_screen(&mut web, &ends, now);
        assert!(!web.drive(false, free, now));
        assert_eq!(web.next_wake(now, free), Some(now + POSITION_WAIT));
        report(&ends, Report::Position { at: 7.0 });
        web.hear(at(now, 20));
        assert!(web.drive(false, free, at(now, 20)));
        assert_eq!(web.position, Some(7.0));
        // Sem resposta, fecha assim mesmo; e uma página comum não tem o que esperar.
        let (mut web, ends) = source(VIDEO);
        on_screen(&mut web, &ends, now);
        web.drive(false, free, now);
        assert!(web.drive(false, free, now + POSITION_WAIT));
        let (mut web, ends) = source(PAGE);
        on_screen(&mut web, &ends, now);
        assert!(web.drive(false, free, now));
    }

    #[test]
    fn without_internet_it_tries_again_by_itself_and_only_while_it_is_seen() {
        let start = Instant::now();
        let (mut web, ends) = source(PAGE);
        let mut now = start;
        for (n, wait) in [5u64, 15, 60, 300, 300].into_iter().enumerate() {
            web.drive(true, LONG, now);
            assert_eq!(ends.borrow().len(), n + 1);
            report(&ends, failed(Failure::Network));
            web.hear(now);
            assert!(web.take_failure() && !web.take_failure(), "o carrossel fica sabendo uma vez");
            assert_eq!(web.next_wake(now, LONG), Some(now + Duration::from_secs(wait)));
            web.drive(true, LONG, now + Duration::from_secs(wait - 1));
            assert_eq!(ends.borrow().len(), n + 1, "ainda não");
            now += Duration::from_secs(wait);
        }
        // Coberta por um jogo: não fica abrindo navegador atrás dele.
        web.drive(false, LONG, now);
        assert_eq!((ends.borrow().len(), web.next_wake(now, LONG)), (5, None));
        now += Duration::from_secs(3600);
        web.drive(true, LONG, now);
        assert_eq!(ends.borrow().len(), 6, "à vista de novo, com o tempo vencido: tenta na hora");
    }

    #[test]
    fn a_refused_video_and_a_missing_browser_are_not_repeated() {
        for why in [Failure::Refused, Failure::NoRuntime] {
            let now = Instant::now();
            let (mut web, ends) = source(VIDEO);
            web.drive(true, LONG, now);
            report(&ends, failed(why));
            web.hear(now);
            assert!(web.take_failure());
            web.drive(true, LONG, now + Duration::from_secs(9999));
            assert_eq!((ends.borrow().len(), web.next_wake(now, LONG)), (1, None));
            web.start_over();
            web.drive(true, LONG, now);
            assert_eq!(ends.borrow().len(), 2, "a cena foi refeita: mais uma tentativa");
        }
    }

    #[test]
    fn a_browser_that_falls_comes_back_and_a_steady_one_starts_the_count_again() {
        let now = Instant::now();
        let (mut web, ends) = source(PAGE);
        on_screen(&mut web, &ends, now);
        ends.borrow_mut().last_mut().unwrap().1 = None;
        web.hear(at(now, 2000));
        assert!(!web.take_failure(), "ela abriu: o carrossel não pula");
        assert_eq!(web.next_wake(now, LONG), Some(at(now, 7000)));
        on_screen(&mut web, &ends, at(now, 7000));
        ends.borrow_mut().last_mut().unwrap().1 = None;
        web.hear(at(now, 8000));
        assert_eq!(web.next_wake(now, LONG), Some(at(now, 23_000)), "caiu logo: espera mais");
        on_screen(&mut web, &ends, at(now, 23_000));
        ends.borrow_mut().last_mut().unwrap().1 = None;
        web.hear(at(now, 90_000));
        assert_eq!(web.next_wake(now, LONG), Some(at(now, 95_000)), "ficou no ar um bom tempo: volta ao começo");
        on_screen(&mut web, &ends, at(now, 95_000));
        assert_eq!(web.failures, 1);
        web.drive(false, Some(Duration::ZERO), at(now, 200_000));
        assert_eq!(web.failures, 0, "fechar por pausa também conta o tempo no ar");
    }

    #[test]
    fn a_page_that_never_shows_anything_is_a_failure() {
        let now = Instant::now();
        let (mut web, ends) = source(PAGE);
        web.drive(true, LONG, now);
        assert_eq!(web.next_wake(now, LONG), Some(now + OPEN_LIMIT));
        // Pausada no meio, o relógio dela recomeça ao voltar.
        web.drive(false, LONG, at(now, 30_000));
        web.drive(false, LONG, at(now, 31_000));
        web.hear(at(now, 70_000));
        web.drive(true, LONG, at(now, 71_000));
        web.hear(at(now, 130_000));
        assert!(web.browser.is_some());
        web.hear(at(now, 131_000));
        assert!(web.browser.is_none() && web.take_failure() && ends.borrow().len() == 1);
    }

    #[test]
    fn unlocking_restarts_a_video_and_leaves_a_page_alone() {
        let now = Instant::now();
        let (mut web, ends) = source(PAGE);
        on_screen(&mut web, &ends, now);
        web.restart();
        assert!(orders(&ends).is_empty());
        let (mut web, ends) = source(VIDEO);
        on_screen(&mut web, &ends, now);
        web.position = Some(80.0);
        web.restart();
        assert_eq!((orders(&ends), web.position), (vec![Order::Restart], None));
        // Fechado na pausa longa, ele reabre do começo.
        web.drive(false, Some(Duration::ZERO), now);
        web.drive(false, Some(Duration::ZERO), now + POSITION_WAIT);
        web.restart();
        web.drive(true, LONG, at(now, 1000));
        assert!(matches!(orders(&ends).as_slice(), [Order::Open { start: None, .. }]));
    }

    #[test]
    fn the_window_gets_one_line_of_json() {
        assert_eq!(answer(&Ok("Um \"título\"\n".into())), r#"{"title":"Um \"título\"\n"}"#);
        for (why, text) in [
            (Failure::NoRuntime, "no_runtime"),
            (Failure::Network, "network"),
            (Failure::Refused, "refused"),
            (Failure::Crashed, "crashed"),
        ] {
            assert_eq!(answer(&Err((why, "x".into()))), format!(r#"{{"failure":"{text}"}}"#));
        }
    }

    /// Um processo de verdade: o programa dos testes não conhece `--web` e sai na hora, como um navegador que cai.
    #[test]
    fn a_process_that_leaves_is_noticed() {
        let mut web = WebSource::new("teste".into(), Address::parse(PAGE).unwrap(), Box::new(launch));
        let started = Instant::now();
        web.drive(true, LONG, started);
        while web.browser.is_some() && started.elapsed() < Duration::from_secs(20) {
            web.hear(Instant::now());
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(web.browser.is_none() && web.take_failure() && web.retry_at.is_some());
        finish();
        assert_eq!(OPEN.load(Ordering::SeqCst), 0, "a thread dele também acabou");
    }

    /// O motor cai no meio, sem tempo de avisar ninguém: o Windows encerra o navegador junto.
    #[test]
    fn the_browser_never_outlives_the_engine() {
        const ENGINE: &str = "KAGE_TESTE_MOTOR";
        if std::env::var_os(ENGINE).is_some() {
            // Aqui é o "motor", num processo à parte, com um programa demorado no lugar do navegador.
            let mut ping = Command::new("ping");
            ping.args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
            let child = ping.spawn().unwrap();
            tie(&child);
            println!("\nnavegador={}", child.id());
            std::process::exit(0);
        }
        use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
        let engine = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "web::tests::the_browser_never_outlives_the_engine", "--nocapture"])
            .env(ENGINE, "1")
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&engine.stdout);
        let browser: u32 = said.lines().find_map(|l| l.strip_prefix("navegador=")).expect("o número dele").parse().unwrap();
        // Se já nem dá para abrir, ele acabou.
        if let Ok(process) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, browser) } {
            let ended = unsafe { WaitForSingleObject(process, 5000) };
            let _ = unsafe { CloseHandle(process) };
            assert_eq!(ended, WAIT_OBJECT_0, "ficou um navegador sem motor");
        }
    }

    /// A ponta do navegador, com outro dispositivo de vídeo, como no outro processo.
    struct Painter {
        gpu: Gpu,
        texture: ID3D11Texture2D,
        mutex: IDXGIKeyedMutex,
        counter: HANDLE,
        view: MEMORY_MAPPED_VIEW_ADDRESS,
    }

    impl Painter {
        fn new((width, height): (u32, u32)) -> Self {
            use windows::Win32::Foundation::INVALID_HANDLE_VALUE;
            use windows::Win32::Graphics::Direct3D11::{
                D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX,
                D3D11_RESOURCE_MISC_SHARED_NTHANDLE,
            };
            use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
            use windows::Win32::System::Memory::{CreateFileMappingW, FILE_MAP_WRITE, PAGE_READWRITE};
            let gpu = Gpu::new().unwrap();
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
                MiscFlags: (D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0 | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0) as u32,
                ..Default::default()
            };
            unsafe {
                let mut texture = None;
                gpu.device.CreateTexture2D(&desc, None, Some(&mut texture)).unwrap();
                let texture = texture.unwrap();
                let counter = CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, 4, PCWSTR::null()).unwrap();
                let view = MapViewOfFile(counter, FILE_MAP_WRITE, 0, 0, 4);
                assert!(!view.Value.is_null());
                Self { mutex: texture.cast().unwrap(), gpu, texture, counter, view }
            }
        }

        /// Com os identificadores que o motor vai fechar.
        fn share(&self) -> News {
            use windows::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle};
            use windows::Win32::Graphics::Dxgi::{DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIResource1};
            use windows::Win32::System::Threading::GetCurrentProcess;
            unsafe {
                let access = DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0;
                let resource: IDXGIResource1 = self.texture.cast().unwrap();
                let texture = resource.CreateSharedHandle(None, access, PCWSTR::null()).unwrap();
                let (me, mut counter) = (GetCurrentProcess(), HANDLE::default());
                DuplicateHandle(me, self.counter, me, &mut counter, 0, false, DUPLICATE_SAME_ACCESS).unwrap();
                News::Frames(Shared {
                    texture: OwnedHandle::from_raw_handle(texture.0),
                    counter: OwnedHandle::from_raw_handle(counter.0),
                })
            }
        }

        /// `held`: quanto segurar a textura, já com o quadro anunciado.
        fn paint(&self, color: [f32; 4], held: Duration) {
            unsafe {
                self.mutex.AcquireSync(0, u32::MAX).unwrap();
                let mut target = None;
                self.gpu.device.CreateRenderTargetView(&self.texture, None, Some(&mut target)).unwrap();
                self.gpu.device.GetImmediateContext().unwrap().ClearRenderTargetView(&target.unwrap(), &color);
                AtomicU32::from_ptr(self.view.Value.cast()).fetch_add(1, Ordering::Release);
                std::thread::sleep(held);
                self.mutex.ReleaseSync(0).unwrap();
            }
        }
    }

    impl Drop for Painter {
        fn drop(&mut self) {
            unsafe {
                let _ = UnmapViewOfFile(self.view);
                let _ = windows::Win32::Foundation::CloseHandle(self.counter);
            }
        }
    }

    /// O azul, o verde e o vermelho do meio da imagem.
    fn middle(gpu: &Gpu, texture: &ID3D11Texture2D) -> [u8; 3] {
        use windows::Win32::Graphics::Direct3D11::{D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_USAGE_STAGING};
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            (desc.Usage, desc.BindFlags, desc.CPUAccessFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32);
            let mut staging = None;
            gpu.device.CreateTexture2D(&desc, None, Some(&mut staging)).unwrap();
            let (staging, context) = (staging.unwrap(), gpu.device.GetImmediateContext().unwrap());
            context.CopyResource(&staging, texture);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut map)).unwrap();
            let at = (desc.Height / 2 * map.RowPitch + desc.Width / 2 * 4) as usize;
            let pixel = std::slice::from_raw_parts((map.pData as *const u8).add(at), 3);
            let pixel = [pixel[0], pixel[1], pixel[2]];
            context.Unmap(&staging, 0);
            pixel
        }
    }

    /// O caminho das imagens inteiro, sem navegador e sem janela:
    /// `cargo test -p kage-engine the_picture_crosses -- --ignored --nocapture`.
    #[test]
    #[ignore = "precisa de placa de vídeo"]
    fn the_picture_crosses_from_the_browser_to_the_engine() {
        use windows::Win32::UI::WindowsAndMessaging::{MsgWaitForMultipleObjects, QS_ALLINPUT};
        const RED: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
        const GREEN: [f32; 4] = [0.0, 1.0, 0.0, 1.0];
        const BLUE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
        const FRAMES: u32 = 300;
        let (next, steps) = channel::<()>();
        let steps = RefCell::new(Some(steps));
        let launch = move || {
            let (orders, to_do) = channel();
            let (tell, news) = channel();
            let steps = steps.borrow_mut().take().expect("um navegador só");
            std::thread::spawn(move || {
                let Ok(Order::Open { width, height, thread, .. }) = to_do.recv() else { panic!("a primeira ordem abre a página") };
                unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).unwrap() };
                let first = Painter::new((width, height));
                first.paint(RED, Duration::ZERO);
                tell.send(first.share()).unwrap();
                nudge(thread);
                steps.recv().unwrap();
                first.paint(GREEN, Duration::ZERO);
                nudge(thread);
                steps.recv().unwrap();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(20));
                    nudge(thread);
                });
                first.paint(BLUE, Duration::from_millis(150));
                nudge(thread);
                steps.recv().unwrap();
                let Some(Order::Resize { width, height }) = to_do.try_iter().last() else { panic!("a página mudou de tamanho") };
                let second = Painter::new((width, height));
                second.paint(GREEN, Duration::ZERO);
                tell.send(second.share()).unwrap();
                nudge(thread);
                steps.recv().unwrap();
                for _ in 0..FRAMES {
                    second.paint(RED, Duration::ZERO);
                    nudge(thread);
                    std::thread::sleep(Duration::from_millis(8));
                }
                steps.recv().unwrap();
            });
            (orders, news)
        };
        crate::with_media_foundation(|| {
            let gpu = Gpu::new()?;
            let mut web = WebSource::new("teste".into(), Address::parse(PAGE).unwrap(), Box::new(launch));
            web.set_size((2560, 1440));
            // Dorme como o laço principal: só o aviso do navegador, ou a nova tentativa, o acorda a tempo.
            let wait = |web: &mut WebSource| -> Result<Duration> {
                let (started, mut slowest) = (Instant::now(), Duration::ZERO);
                loop {
                    crate::pump_messages();
                    let turn = Instant::now();
                    web.drive(true, LONG, turn);
                    let changed = web.tick(&gpu, turn)?;
                    slowest = slowest.max(turn.elapsed());
                    if changed {
                        return Ok(slowest);
                    }
                    assert!(started.elapsed() < Duration::from_secs(10), "a imagem não chegou");
                    let wake = web.next_wake(turn, LONG).map_or(5000, |at| at.saturating_duration_since(Instant::now()).as_millis() as u32);
                    unsafe { MsgWaitForMultipleObjects(None, false, wake.min(5000), QS_ALLINPUT) };
                }
            };
            let color = |web: &WebSource| middle(&gpu, &web.picture.as_ref().unwrap().texture);

            wait(&mut web)?;
            assert_eq!((color(&web), web.size(), web.frame()), ([0, 0, 255], (2560, 1440), 1));
            assert!(!web.tick(&gpu, Instant::now())?, "a mesma imagem não conta duas vezes");

            next.send(()).unwrap();
            let started = Instant::now();
            wait(&mut web)?;
            println!("cor nova em {:?}", started.elapsed());
            assert_eq!(color(&web), [0, 255, 0]);

            // O navegador fica 150 ms com a textura: o laço não espera por ele.
            next.send(()).unwrap();
            let slowest = wait(&mut web)?;
            println!("com a textura ocupada, a volta mais longa levou {slowest:?}");
            assert_eq!(color(&web), [255, 0, 0]);
            assert!(slowest < Duration::from_millis(30), "{slowest:?}");

            web.set_size((1280, 800));
            assert_eq!(web.size(), (2560, 1440), "até a nova chegar, vale a imagem que há");
            web.sync();
            next.send(()).unwrap();
            wait(&mut web)?;
            assert_eq!((color(&web), web.size()), ([0, 255, 0], (1280, 800)));

            next.send(()).unwrap();
            let (first, mut copying, mut idle) = (web.frame(), Vec::new(), Vec::new());
            while web.frame() < first + u64::from(FRAMES) * 9 / 10 {
                copying.push(wait(&mut web)?);
                let turn = Instant::now();
                web.tick(&gpu, turn)?;
                idle.push(turn.elapsed());
            }
            copying.sort();
            idle.sort();
            let half = copying.len() / 2;
            println!("cada imagem toma {:?} do laço (a pior, {:?}); sem novidade, {:?}", copying[half], copying.last(), idle[half]);

            // Na tela, com o encaixe dela.
            let rect = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
            let monitor = crate::monitors::Monitor { number: 1, device_name: String::new(), id: String::new(), rect, primary: true };
            let mut screen = Surface::waiting(&monitor, 0);
            screen.set_placement(layout::clip(&layout::place(web.size(), rect, crate::FitMode::Fill), rect), web.size());
            let mut source = crate::media::Source::Web(web);
            let shown = crate::scene::picture(&gpu, &mut screen, &source)?.expect("a página tem imagem");
            assert_eq!(middle(&gpu, &shown.texture), [0, 0, 255]);

            // O navegador cai: a última imagem continua valendo.
            next.send(()).unwrap();
            let crate::media::Source::Web(web) = &mut source else { unreachable!() };
            while web.browser.is_some() {
                web.tick(&gpu, Instant::now())?;
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(web.link.is_none() && web.picture().is_some() && web.retry_at.is_some());
            assert_eq!(color(web), [0, 0, 255]);
            Ok(())
        })
        .unwrap();
    }

    /// Janelas filhas de uma escondida, como nos outros testes da tela: nada aparece.
    #[test]
    #[ignore = "precisa de placa de vídeo"]
    fn the_screen_keeps_what_it_had_until_the_page_opens() {
        use crate::media::Source;
        use crate::scene::Scene;
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_EX_TOOLWINDOW, WS_POPUP};
        use windows_core::w;
        let file = std::env::temp_dir().join(format!("kage-guardada-{}.jpg", std::process::id()));
        crate::with_media_foundation(|| {
            let gpu = Gpu::new()?;
            thumb::save_pixels(&gpu.wic, &[0u8, 0, 255, 0].repeat(64 * 36), 64, 36, 1.0, &file)?;
            let layer = unsafe { CreateWindowExW(WS_EX_TOOLWINDOW, w!("STATIC"), w!(""), WS_POPUP, 0, 0, 8, 8, None, None, None, None)? };
            let rect = RECT { left: 0, top: 0, right: 640, bottom: 360 };
            let monitor = crate::monitors::Monitor { number: 1, device_name: String::new(), id: String::new(), rect, primary: true };
            let fit = |s: &mut Surface, size| s.set_placement(Some(layout::place(size, rect, crate::FitMode::Fill)), size);
            let is_red = |p: [u8; 3]| p[0] < 20 && p[1] < 20 && p[2] > 235;
            let page = || Source::Web(source(PAGE).0);
            let entry = |source| vec![(file.clone(), kage_core::Look::default(), source)];

            let mut before = Surface::new(&gpu, layer, &monitor, 0)?;
            fit(&mut before, (64, 36));
            let old = Scene::new(vec![before], entry(Source::open(&gpu, &file)?));
            // A página não abriu a tempo: a tela dela herda a janela e a imagem do wallpaper que saiu.
            let mut waiting = [Surface::waiting(&monitor, 0)];
            crate::retire(&gpu, &mut waiting, old);
            let [mut screen] = waiting;
            assert!(!screen.is_waiting() && screen.is_alive() && screen.is_holding());
            assert!(screen.show_now(&gpu, &page())?, "também para o protetor de tela");
            // Trocada de novo ainda sem abrir: a próxima cena recebe a mesma imagem.
            let mut second = Scene::new(vec![screen], entry(page()));
            let picture = second.snapshot(&gpu, rect)?.expect("a imagem guardada");
            assert!(is_red(middle(&gpu, &picture.texture)));
            assert!(second.snapshot(&gpu, rect)?.is_none(), "uma vez só");

            // Sem nada antes, a miniatura da página.
            let mut screen = Surface::new(&gpu, layer, &monitor, 0)?;
            assert!(!screen.show_now(&gpu, &page())?);
            let picture = crate::page_thumbnail(&gpu, &mut screen, &file, fit)?;
            assert!(is_red(middle(&gpu, &picture.texture)));
            screen.hold(picture);
            assert!(screen.draw_held(&gpu)?);
            drop((screen, second));
            unsafe { DestroyWindow(layer) }
        })
        .unwrap();
        let _ = std::fs::remove_file(&file);
    }
}
