//! Protetor de tela: depois de um tempo sem ninguém mexer no computador, o wallpaper que já está tocando
//! cobre todos os monitores, por cima de tudo.
//!
//! Nenhum vídeo é aberto de novo. Cada tela da cena troca a janela presa atrás dos ícones por outra, de topo,
//! e a pega de volta na saída. As janelas de topo são da guarda ([`guard`]), uma thread que só existe com o
//! protetor na tela: é ela que ouve a pessoa voltar, e tira as janelas mesmo que este lado não responda.
//!
//! Aqui fica o lado do laço principal: a hora de entrar, e o wallpaper indo e voltando.

mod decide;
mod guard;

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kage_core::ScreenSaver;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Power::{CallNtPowerInformation, ES_DISPLAY_REQUIRED, SystemExecutionState};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentThreadId, TerminateProcess};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    PostThreadMessageW, SPI_GETSCREENSAVERRUNNING, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW, WM_NULL,
};
use windows_core::BOOL;

use crate::gpu::Gpu;
use crate::log;
use crate::media::Source;
use crate::pause::Reason;
use crate::scene::Scene;
use crate::surface::{Screen, Surface};
use decide::{Busy, Clock, End, Facts, News, Phase, Pulse, busy, display_wanted_by_others, since_tick};

const TROUBLE: u8 = 1;
const CANCEL: u8 = 2;
/// Quanto esperar o protetor sair ao fechar o motor. Com a senha pedida, inclui o Windows bloquear a sessão.
const CLOSING: Duration = Duration::from_secs(3);

/// Parada a página, o pedido de tela acesa dela costuma cair em centésimos de segundo; uma página pesada demora
/// mais. De quanto em quanto tempo conferir, e quando concluir que o pedido é de outro programa.
const HUSH_AGAIN: Duration = Duration::from_millis(50);
const HUSH_LIMIT: Duration = Duration::from_millis(1500);

/// A pergunta em andamento (veja [`consider`]).
#[derive(Clone, Copy)]
struct Asking {
    next: Instant,
    until: Instant,
}

/// O que as duas threads sabem uma da outra.
struct Shared {
    phase: AtomicU8,
    /// Conta as voltas da guarda: parada, ela travou.
    beat: AtomicU32,
    ended: AtomicU8,
    /// Ninguém vê: o monitor apagou, ou o protetor do próprio Windows está na frente.
    resting: AtomicBool,
    lock_wanted: AtomicBool,
    lock_failed: AtomicBool,
    orders: AtomicU8,
    /// O laço principal está desenhando nas janelas do protetor.
    attached: AtomicBool,
    painted: AtomicBool,
    given_back: AtomicBool,
    released: AtomicBool,
    main_thread: u32,
    guard_thread: AtomicU32,
    /// O monitor e a janela que o cobre.
    windows: OnceLock<Vec<(RECT, isize)>>,
    /// Para o registro, que é escrito pelo laço principal: a guarda não espera por arquivo.
    problem: Mutex<Option<String>>,
}

impl Shared {
    fn new(lock_wanted: bool) -> Self {
        Self {
            phase: AtomicU8::new(Phase::Dimming as u8),
            beat: AtomicU32::new(0),
            ended: AtomicU8::new(0),
            resting: AtomicBool::new(false),
            lock_wanted: AtomicBool::new(lock_wanted),
            lock_failed: AtomicBool::new(false),
            orders: AtomicU8::new(0),
            attached: AtomicBool::new(false),
            painted: AtomicBool::new(false),
            given_back: AtomicBool::new(false),
            released: AtomicBool::new(false),
            main_thread: unsafe { GetCurrentThreadId() },
            guard_thread: AtomicU32::new(0),
            windows: OnceLock::new(),
            problem: Mutex::new(None),
        }
    }

    fn phase(&self) -> Phase {
        Phase::from_u8(self.phase.load(Ordering::SeqCst))
    }

    /// Só a guarda muda a fase. O laço principal pode estar dormindo.
    fn set_phase(&self, phase: Phase) {
        self.phase.store(phase as u8, Ordering::SeqCst);
        nudge(self.main_thread);
    }

    fn publish(&self, windows: Vec<(RECT, isize)>) {
        let _ = self.windows.set(windows);
    }

    fn window_over(&self, monitor: RECT) -> Option<HWND> {
        let windows = self.windows.get()?;
        windows.iter().find(|(rect, _)| *rect == monitor).map(|(_, hwnd)| HWND(*hwnd as *mut _))
    }

    fn news(&self) -> News {
        let is = |flag: &AtomicBool| flag.load(Ordering::SeqCst);
        let orders = self.orders.load(Ordering::SeqCst);
        News {
            trouble: orders & TROUBLE != 0,
            cancelled: orders & CANCEL != 0,
            lock_failed: is(&self.lock_failed),
            lock_wanted: is(&self.lock_wanted),
            attached: is(&self.attached),
            painted: is(&self.painted),
            given_back: is(&self.given_back),
            released: is(&self.released),
            ..Default::default()
        }
    }

    fn order(&self, what: u8) {
        self.orders.fetch_or(what, Ordering::SeqCst);
        self.nudge_guard();
    }

    fn trouble(&self) {
        self.order(TROUBLE);
    }

    fn nudge_guard(&self) {
        nudge(self.guard_thread.load(Ordering::SeqCst));
    }

    fn fail(&self, problem: String) {
        if let Ok(mut slot) = self.problem.lock() {
            slot.get_or_insert(problem);
        }
    }
}

/// Acorda a outra thread. Se o aviso se perder, ela confere sozinha logo depois.
pub fn nudge(thread: u32) {
    if thread != 0 {
        let _ = unsafe { PostThreadMessageW(thread, WM_NULL, WPARAM(0), LPARAM(0)) };
    }
}

/// Um protetor em andamento.
struct Run {
    shared: Arc<Shared>,
    guard: JoinHandle<()>,
    pulse: Pulse,
    attached: bool,
    /// Já redesenhou com a janela à vista.
    confirmed: bool,
    rested: bool,
    /// O que era das janelas do protetor. Fica até elas saírem da tela: sem isto elas piscariam em preto.
    covers: Vec<Screen>,
}

thread_local! {
    static SETTINGS: Cell<ScreenSaver> = const { Cell::new(ScreenSaver { after_secs: None, lock_on_return: false, fade: true }) };
    static CLOCK: Cell<Option<Clock>> = const { Cell::new(None) };
    /// As páginas estão paradas, para saber se é delas o pedido de tela acesa.
    static ASKING: Cell<Option<Asking>> = const { Cell::new(None) };
    /// O último impedimento anotado no registro, para não repetir.
    static WAITING_FOR: Cell<Option<Busy>> = const { Cell::new(None) };
    static RUN: RefCell<Option<Run>> = const { RefCell::new(None) };
}

fn last_input() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let _ = unsafe { GetLastInputInfo(&mut info) };
    info.dwTime
}

fn windows_saver_is_running() -> bool {
    let mut running = BOOL(0);
    let asked = unsafe {
        SystemParametersInfoW(
            SPI_GETSCREENSAVERRUNNING,
            0,
            Some((&mut running as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    asked.is_ok() && running.as_bool()
}

/// Algum programa pediu para a tela ficar ligada, como os que tocam vídeo. O Windows junta aqui os pedidos de
/// todos os processos, pelos dois caminhos que existem (SetThreadExecutionState e PowerSetRequest).
fn display_is_wanted() -> bool {
    let mut state = 0u32;
    let asked = unsafe { CallNtPowerInformation(SystemExecutionState, None, 0, Some((&mut state as *mut u32).cast()), 4) };
    asked.is_ok() && state & ES_DISPLAY_REQUIRED.0 != 0
}

/// Só na versão de testes: `remoto` deixa o protetor entrar numa sessão remota (a Área Restrita do Windows é
/// uma), e `travar` prende o laço principal com o protetor na tela, para provar que ele sai assim mesmo.
fn testing(what: &str) -> bool {
    cfg!(debug_assertions) && std::env::var("KAGE_SAVER_TEST").is_ok_and(|v| v.split(',').any(|w| w.trim() == what))
}

/// Lê o que a janela do Kage gravou. Vale na hora, com o protetor na tela ou não.
pub fn configure(new: &ScreenSaver) {
    if SETTINGS.replace(*new) == *new {
        return;
    }
    CLOCK.set(None);
    ASKING.set(None);
    WAITING_FOR.set(None);
    RUN.with_borrow(|run| {
        let Some(run) = run else { return };
        run.shared.lock_wanted.store(new.lock_on_return, Ordering::SeqCst);
        if new.after_secs.is_none() {
            run.shared.order(CANCEL);
        }
    });
}

/// Confere se já é hora de entrar. Chamada a cada volta do laço, só pergunta ao Windows quando o relógio manda.
/// `page`: há uma página da web tocando.
pub fn consider(monitors: &[RECT], reasons: &[Option<Reason>], fullscreen: bool, page: bool) {
    let settings = SETTINGS.get();
    let Some(after) = settings.after_secs.map(Duration::from_secs) else { return };
    let now = Instant::now();
    let mut clock = CLOCK.get().unwrap_or_else(|| Clock::new(now));
    let running = RUN.with_borrow(|run| {
        // A tomada foi tirada ou abriu um programa com regra: quem não o deixaria entrar também o tira.
        if let (Some(run), Some(why)) = (run, busy(&Facts::default(), reasons)) {
            run.shared.fail(why.describe().into());
            run.shared.trouble();
        }
        run.is_some()
    });
    let asking = ASKING.get();
    if running || !asking.map_or_else(|| clock.is_due(now), |ask| now >= ask.next) {
        CLOCK.set(Some(clock));
        return;
    }
    let last = last_input();
    let untouched = since_tick(unsafe { GetTickCount() }, last);
    let (system, wanted) = (crate::watch::system_state(), display_is_wanted());
    ASKING.set(asking.filter(|ask| wanted && now < ask.until && untouched >= after).map(|ask| Asking { next: now + HUSH_AGAIN, ..ask }));
    if ASKING.get().is_some() {
        CLOCK.set(Some(clock));
        return;
    }
    let facts = Facts {
        locked: system.locked,
        remote: system.remote_session && !testing("remoto"),
        windows_saver: windows_saver_is_running(),
        display_wanted: display_wanted_by_others(wanted, page, asking.is_some()),
        fullscreen: fullscreen || crate::watch::is_presenting(),
    };
    let obstacle = busy(&facts, reasons);
    let enter = clock.check(now, after, untouched, obstacle.is_some());
    CLOCK.set(Some(clock));
    // Só interessa o que segurou o protetor na hora em que ele entraria.
    let waiting = obstacle.filter(|_| untouched >= after);
    if waiting != WAITING_FOR.replace(waiting)
        && let Some(why) = waiting
    {
        log(&format!("Protetor de tela: não entra agora ({}).", why.describe()));
    }
    if enter && wanted {
        // Chegou até aqui com alguém pedindo a tela: só pode ser a página. Para-a um instante e confere.
        ASKING.set(Some(Asking { next: now + HUSH_AGAIN, until: now + HUSH_LIMIT }));
    } else if enter {
        start(&settings, monitors.to_vec(), last);
    }
}

/// As páginas devem parar agora, por um instante (veja [`consider`]).
pub fn hushes_pages() -> bool {
    ASKING.get().is_some()
}

fn start(settings: &ScreenSaver, monitors: Vec<RECT>, last_input: u32) {
    let shared = Arc::new(Shared::new(settings.lock_on_return));
    let (theirs, fade, count) = (shared.clone(), settings.fade, monitors.len());
    let guard = std::thread::Builder::new()
        .name("protetor".into())
        .spawn(move || guard::run(theirs, monitors, fade, last_input));
    match guard {
        Ok(guard) => {
            log(&format!("Protetor de tela: entrando em {count} monitor(es)."));
            let pulse = Pulse::new(Instant::now());
            RUN.set(Some(Run { shared, guard, pulse, attached: false, confirmed: false, rested: false, covers: Vec::new() }));
        }
        Err(e) => log(&format!("Protetor de tela: não começou: {e}")),
    }
}

/// Quando acordar para a próxima conferência. Com o protetor na tela, quem acorda o laço é a guarda.
pub fn next_wake() -> Option<Instant> {
    SETTINGS.get().after_secs?;
    if RUN.with_borrow(Option::is_some) {
        return None;
    }
    ASKING.get().map(|ask| ask.next).or_else(|| CLOCK.get().map(|clock| clock.next()))
}

/// O protetor manda na pausa: `Some(None)`, tudo toca, porque nada o cobre; `Some(motivo)`, ninguém o vê.
/// Já vale enquanto a tela escurece, para o vídeo que soltou a memória reabrir a tempo.
pub fn reason() -> Option<Option<Reason>> {
    RUN.with_borrow(|run| {
        let shared = &run.as_ref()?.shared;
        (shared.phase() < Phase::Leaving).then(|| shared.resting.load(Ordering::SeqCst).then_some(Reason::Covered))
    })
}

/// O protetor cobre a tela: as skins não precisam de desenho nem podem subir por cima dele.
pub fn covers_screen() -> bool {
    RUN.with_borrow(|run| run.as_ref().is_some_and(|r| matches!(r.shared.phase(), Phase::Showing | Phase::Locking)))
}

/// Há janela do protetor por cima, mesmo que só a cortina do escurecer: nada do Kage pode subir.
pub fn is_in_front() -> bool {
    RUN.with_borrow(|run| run.as_ref().is_some_and(|r| r.shared.phase().is_on_screen()))
}

/// Acompanha a guarda: põe o wallpaper nas janelas do protetor e o traz de volta. `drawn` diz que telas já têm
/// imagem. Verdadeiro quando soltou memória de vídeo.
pub fn attend(
    gpu: &Gpu,
    surfaces: &mut [Surface],
    sources: &[Source],
    before: Option<&mut Scene>,
    drawn: &mut [bool],
) -> bool {
    let Some(mut run) = RUN.take() else { return false };
    let shared = run.shared.clone();
    // Se a guarda caiu, o Windows levou as janelas dela junto.
    let phase = if run.guard.is_finished() { Phase::Gone } else { shared.phase() };

    if phase.is_on_screen() && run.pulse.is_lost(Instant::now(), shared.beat.load(Ordering::SeqCst)) {
        give_up();
    }
    // No meio de uma troca de wallpaper, espera a cena nova assumir as telas.
    if phase == Phase::Ready && !run.attached && before.is_none() {
        attach(&mut run, gpu, surfaces, drawn);
    }
    // O carrossel pode trazer um monitor que a cena de antes não usava: ele nasce sem a janela do protetor.
    if phase == Phase::Showing && run.attached && before.is_none() {
        cover(&shared, gpu, surfaces, drawn);
    }
    // Uma imagem parada só é desenhada uma vez, e o Windows pode descartar um quadro de janela encoberta.
    if phase == Phase::Showing && run.attached && !run.confirmed {
        run.confirmed = true;
        for (s, seen) in surfaces.iter_mut().zip(drawn.iter_mut()).filter(|(s, _)| s.is_covered()) {
            *seen = s.show_now(gpu, &sources[s.source]).unwrap_or(false);
        }
    }
    // Vai parar aqui por horas, talvez: a janela de baixo já fica com a imagem deste ponto do vídeo.
    let resting = shared.resting.load(Ordering::SeqCst);
    if resting != run.rested && run.attached {
        run.rested = resting;
        let state = if resting { "parado (monitor apagado, ou o protetor do Windows na frente)" } else { "tocando de novo" };
        log(&format!("Protetor de tela: {state}."));
        for s in surfaces.iter_mut().filter(|_| resting) {
            let _ = s.refresh_below(gpu, &sources[s.source]);
        }
    }

    if phase >= Phase::Leaving && run.attached {
        run.attached = false;
        for (s, seen) in surfaces.iter_mut().zip(drawn) {
            if let Some(cover) = s.uncover() {
                run.covers.push(cover);
                // Sem imagem agora (vídeo reabrindo), a tela a recebe assim que ela vier.
                *seen = s.show_now(gpu, &sources[s.source]).unwrap_or(false);
            }
        }
        if let Some(before) = before {
            run.covers.extend(before.uncover(gpu));
        }
        if phase == Phase::Leaving {
            // A imagem de baixo entra na tela antes de a de cima sair.
            let _ = unsafe { DwmFlush() };
        }
        shared.given_back.store(true, Ordering::SeqCst);
        shared.nudge_guard();
    }
    let freed = phase >= Phase::Hidden && !run.covers.is_empty();
    if phase >= Phase::Hidden {
        run.covers.clear();
        shared.released.store(true, Ordering::SeqCst);
        shared.nudge_guard();
    }
    if phase == Phase::Gone {
        finish(&shared);
    } else {
        RUN.set(Some(run));
    }
    freed
}

fn attach(run: &mut Run, gpu: &Gpu, surfaces: &mut [Surface], drawn: &mut [bool]) {
    let shared = &run.shared;
    // Avisa e só então confere de novo; a guarda publica a fase e só então olha o aviso. Uma das duas vê a outra.
    shared.attached.store(true, Ordering::SeqCst);
    if shared.phase() != Phase::Ready {
        shared.attached.store(false, Ordering::SeqCst);
        return;
    }
    run.attached = true;
    cover(shared, gpu, surfaces, drawn);
}

/// Passa para as janelas do protetor as telas que ainda não estão nelas.
fn cover(shared: &Shared, gpu: &Gpu, surfaces: &mut [Surface], drawn: &mut [bool]) {
    for (s, seen) in surfaces.iter_mut().zip(drawn).filter(|(s, _)| !s.is_covered() && !s.is_waiting()) {
        let Some(window) = shared.window_over(s.monitor.rect) else { continue };
        match s.cover(gpu, window) {
            Ok(()) => *seen = false,
            Err(e) => fail(shared, &e),
        }
    }
}

/// Todas as telas já têm imagem: o protetor pode aparecer.
pub fn painted(all_drawn: bool) {
    RUN.with_borrow(|run| {
        let Some(run) = run.as_ref().filter(|r| r.attached && all_drawn) else { return };
        if !run.shared.painted.load(Ordering::SeqCst) {
            // O quadro precisa ter chegado ao compositor do Windows; antes disso a janela apareceria preta.
            let _ = unsafe { DwmFlush() };
            run.shared.painted.store(true, Ordering::SeqCst);
            run.shared.nudge_guard();
            if testing("travar") {
                log("Protetor de tela: prendendo o laço principal por 60 s, a pedido do teste.");
                std::thread::sleep(Duration::from_secs(60));
            }
        }
    });
}

/// Um desenho nas janelas do protetor falhou: ele sai, e a cena continua na área de trabalho.
pub fn draw_failed(error: &windows_core::Error) {
    RUN.with_borrow(|run| {
        if let Some(run) = run {
            fail(&run.shared, error);
        }
    });
}

fn fail(shared: &Shared, error: &windows_core::Error) {
    shared.fail(error.to_string());
    shared.trouble();
}

fn finish(shared: &Shared) {
    let why = End::from_u8(shared.ended.load(Ordering::SeqCst)).map_or("a guarda parou", End::describe);
    let problem = shared.problem.lock().ok().and_then(|mut p| p.take()).map(|p| format!(" [{p}]")).unwrap_or_default();
    log(&format!("Protetor de tela: saiu ({why}).{problem}"));
    // A contagem recomeça do zero, também quando saiu por um problema: sem isso ele entraria de novo em seguida.
    CLOCK.set(None);
}

/// A cena acabou ou não pôde continuar: o protetor sai. Não espera por ele. `leaving` é a cena que ficou na
/// tela, se houver, e volta para as janelas dela.
pub fn stop(gpu: &Gpu, leaving: Option<&mut Scene>) {
    RUN.with_borrow_mut(|run| {
        let Some(run) = run else { return };
        run.shared.trouble();
        run.attached = false;
        if let Some(scene) = leaving {
            run.covers.extend(scene.uncover(gpu));
        }
        run.covers.clear();
        run.shared.given_back.store(true, Ordering::SeqCst);
        run.shared.released.store(true, Ordering::SeqCst);
        run.shared.nudge_guard();
    });
}

/// O motor está fechando. Espera o protetor sair: com a senha pedida, a área de trabalho não pode aparecer antes.
pub fn close(gpu: &Gpu) {
    stop(gpu, None);
    let Some(run) = RUN.take() else { return };
    let limit = Instant::now() + CLOSING;
    while run.shared.phase() != Phase::Gone && !run.guard.is_finished() && Instant::now() < limit {
        std::thread::sleep(Duration::from_millis(10));
    }
    finish(&run.shared);
}

/// A guarda não dá sinal, e só ela pode tirar as janelas dela. Encerrar o motor é o único jeito de devolver a
/// tela: sem o processo, o Windows destrói as janelas.
fn give_up() -> ! {
    log("Protetor de tela: a guarda travou com a tela coberta. Encerrando o motor para devolver o computador.");
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), 1);
    }
    std::process::abort()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Power::{ES_CONTINUOUS, SetThreadExecutionState};

    #[test]
    fn a_program_asking_for_the_display_is_seen() {
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED) };
        let seen = display_is_wanted();
        unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        assert!(seen);
    }

    /// Se o vídeo do próprio wallpaper contasse como filme, o protetor nunca entraria. Não abre janela.
    #[test]
    #[ignore = "precisa de placa de vídeo e de um vídeo, de preferência com som, em KAGE_PROBE_VIDEO"]
    fn our_own_video_does_not_ask_for_the_display() {
        let file = std::path::PathBuf::from(std::env::var_os("KAGE_PROBE_VIDEO").expect("KAGE_PROBE_VIDEO"));
        assert!(!display_is_wanted(), "outro programa está pedindo a tela agora; feche e rode de novo");
        crate::with_media_foundation(|| {
            let gpu = Gpu::new()?;
            let mut source = Source::open(&gpu, &file)?;
            crate::wait_until_ready(&[&source], &mut || {})?;
            let Source::Video(video) = &mut source else { panic!("não é vídeo") };
            video.set_playing(&gpu, true)?;
            let (started, mut frames) = (Instant::now(), 0);
            while started.elapsed() < Duration::from_secs(3) {
                frames += u32::from(video.tick()?);
                assert!(!display_is_wanted(), "tocando há {:?}", started.elapsed());
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(frames > 20, "o vídeo não tocou: {frames} quadros");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn off_it_asks_for_nothing() {
        configure(&ScreenSaver::default());
        assert!(next_wake().is_none());
        consider(&[], &[], false, false);
        assert!(CLOCK.get().is_none() && reason().is_none() && !covers_screen());
    }

    #[test]
    fn on_it_waits_for_the_clock_and_a_change_starts_it_again() {
        // Um tempo que o computador de quem testa nunca alcança: a tela não é coberta.
        let settings = ScreenSaver { after_secs: Some(u64::from(u32::MAX)), ..Default::default() };
        configure(&settings);
        consider(&[], &[], false, true);
        assert!(!hushes_pages());
        let wait = next_wake().unwrap().saturating_duration_since(Instant::now());
        assert!(wait > Duration::from_millis(900) && wait <= Duration::from_secs(10), "{wait:?}");
        configure(&settings);
        assert!(CLOCK.get().is_some(), "a troca do carrossel recarrega a configuração sem zerar a conta");
        configure(&ScreenSaver { after_secs: Some(u64::from(u32::MAX) - 1), ..settings });
        assert!(CLOCK.get().is_none());
        configure(&ScreenSaver::default());
    }

    #[test]
    fn orders_and_answers_reach_the_guard() {
        let shared = Shared::new(true);
        assert!(shared.news().lock_wanted && !shared.news().trouble && !shared.news().cancelled);
        shared.order(CANCEL);
        shared.trouble();
        shared.painted.store(true, Ordering::SeqCst);
        let news = shared.news();
        assert!(news.trouble && news.cancelled && news.painted && !news.attached);
        let rect = RECT { left: 0, top: 0, right: 10, bottom: 10 };
        assert!(shared.window_over(rect).is_none());
        shared.publish(vec![(rect, 7)]);
        assert_eq!(shared.window_over(rect), Some(HWND(7 as *mut _)));
        assert!(shared.window_over(RECT { left: 1, ..rect }).is_none());
    }
}
