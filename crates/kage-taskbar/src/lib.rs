//! O subaplicativo do Kage que muda a aparência da barra de tarefas do Windows: um processo à parte, que o
//! motor abre com `kage-engine.exe --taskbar` quando a opção está ligada e fecha quando ela é desligada.
//!
//! Acorda por eventos do Windows (foco, abrir, fechar, minimizar, mover a janela da frente), decide a
//! aparência de cada monitor ([`decide`]) e pinta só as barras que mudaram ([`paint`]). No Windows 10 tudo é
//! feito de fora; a barra do Windows 11 pede uma peça dentro do Explorer ([`xaml`]).

mod decide;
mod paint;
mod shell;
mod watch;
mod xaml;

use std::time::{Duration, Instant, SystemTime};

use kage_core::{BarLook, BarScene, BarStyle, Config, Taskbar, WindowBy};
use windows::Win32::Foundation::{HANDLE, HWND, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromWindow};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, IsIconic, IsZoomed, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
    TranslateMessage,
};
use windows_core::Result;

use decide::{Open, World};
pub use paint::restore_all;

/// De quanto em quanto pedir de novo à peça do Windows 11 que ainda não respondeu.
const ASK_AGAIN: Duration = Duration::from_millis(250);
/// Trocado o tema, o Explorer refaz a barra do Windows 11 em alguns quadros. Aí pede de novo.
const XAML_SETTLES: Duration = Duration::from_millis(700);
/// Quanto o Explorer leva para pôr as barras no lugar quando os monitores mudam.
const MONITORS_SETTLE: Duration = Duration::from_millis(1500);
/// Espera depois de um evento: uma janela abrindo manda vários de uma vez.
const SETTLE: Duration = Duration::from_millis(15);
/// O menor tempo entre duas olhadas nas janelas, para um programa que não para quieto não pesar.
const BREATHE: Duration = Duration::from_millis(50);
/// O Iniciar avisa que abriu antes de ganhar o foco: até aqui, o monitor dele ainda pode mudar.
const START_SETTLES: Duration = Duration::from_millis(120);
/// Tentativas de ler a configuração ao abrir: a janela do Kage pode estar gravando.
const FIRST_READS: u32 = 5;
/// Conferência de tempos em tempos, para o que não avisa (janela de trás maximizada por um programa).
const HEARTBEAT: Duration = Duration::from_secs(2);
/// O Explorer repinta a barra ao abrir e fechar o Iniciar e a pesquisa, e quando o tema muda. Não avisa
/// quando termina: reaplica sem parar no começo, para ele não chegar a um quadro da tela, e depois mais
/// duas vezes.
const INSIST_EVERY: Duration = Duration::from_millis(4);
const INSIST_FOR: Duration = Duration::from_millis(140);
/// Trocando o tema, ele só repinta no meio da mudança toda, e às vezes duas vezes: até aqui, a rajada
/// continua.
const THEME_SETTLES: Duration = Duration::from_millis(2500);
/// Os reforços de uma troca de janela comum.
const LIGHT: usize = 3;
const INSIST_LATER: [Duration; 2] = [Duration::from_millis(250), Duration::from_millis(500)];
/// Fechando o Iniciar ou a pesquisa com a barra no normal, ele a repinta no normal mais uma vez. Pintar
/// antes disso piscaria: espera ele passar.
const LET_EXPLORER_PASS: Duration = Duration::from_millis(60);
/// Ao abrir o Iniciar, o Windows põe a pesquisa na frente por um instante. Só depois disto ela conta.
const SEARCH_SETTLES: Duration = Duration::from_millis(160);
/// Dois reinícios do Explorer neste intervalo: para de mexer nele até alguém mudar uma opção.
const CRASH_WINDOW: Duration = Duration::from_secs(30);

/// Abre o subaplicativo e só volta quando ele fecha. `parent` é o processo do motor: se ele sumir, a barra
/// volta ao normal e isto acaba junto.
pub fn run(parent: Option<u32>, log: fn(&str)) -> Result<()> {
    if watch::running().is_some() {
        log("A barra de tarefas já está sendo cuidada por outra cópia.");
        return Ok(());
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let result = Keeper::new(parent, log).map(|keeper| keeper.map_or((), Keeper::keep));
    unsafe { CoUninitialize() };
    result
}

struct Keeper {
    log: fn(&str),
    config: Taskbar,
    file_date: Option<SystemTime>,
    /// Fechada junto com o resto; até lá, só precisa existir.
    _window: watch::Window,
    hooks: watch::Hooks,
    start: Option<shell::StartMenu>,
    /// Monitor em que o Iniciar abriu e quando, enquanto está aberto.
    start_monitor: Option<(isize, Instant)>,
    bars: Vec<paint::Bar>,
    /// O que [`paint::candidates`] viu quando `bars` foi montada.
    candidates: Vec<HWND>,
    /// O processo do Explorer na última conta.
    explorer: u32,
    looked: Option<Instant>,
    /// Só o Windows 11 usa.
    bridge: xaml::Bridge,
    /// Quando pedir de novo à peça o que já foi pedido.
    ask_again: Option<Instant>,
    /// Desde quando a pesquisa está na frente.
    searching: Option<Instant>,
    /// Aparência ainda sendo escolhida na janela do Kage.
    trying: Option<(BarLook, u32)>,
    /// Quem experimenta é a janela do Kage. Se ela sumir sem avisar, a experiência acaba.
    tried_by_window: bool,
    said_refused: bool,
    /// Quando procurar as barras de novo: ao trocar os monitores, o Explorer leva um instante para mudá-las.
    look_again: Option<Instant>,
    scenes: Vec<BarScene>,
    parent: Option<HANDLE>,
    /// Quando reaplicar, em ordem.
    insist: Vec<Instant>,
    /// Até quando o Explorer ainda pode repintar por causa do tema.
    theme_settles: Option<Instant>,
    /// Até quando deixar a barra no normal, com o Iniciar ou a pesquisa acabando de fechar.
    holding: Option<Instant>,
    explorer_restarts: Vec<Instant>,
    resting: bool,
}

impl Keeper {
    /// `None` se não há o que cuidar: o motor já fechou, ou a configuração não abre.
    fn new(parent: Option<u32>, log: fn(&str)) -> Result<Option<Self>> {
        // A janela vem antes da configuração: um aviso de mudança no meio do caminho não se perde.
        let window = watch::Window::create()?;
        let start = shell::StartMenu::new(window.hwnd())
            .inspect_err(|e| log(&format!("O Windows não avisa do menu Iniciar: {e}")))
            .ok();
        let parent = match parent.map(|pid| unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) {
            Some(Err(_)) => return Ok(None),
            Some(Ok(process)) => Some(process),
            None => None,
        };
        let read = (0..FIRST_READS).find_map(|n| {
            std::thread::sleep(Duration::from_millis(200) * n);
            load(log)
        });
        let Some(config) = read else { return Ok(None) };
        let keeper = Self {
            log,
            config,
            file_date: None,
            bridge: xaml::Bridge::new(window.hwnd(), log),
            ask_again: None,
            searching: None,
            _window: window,
            hooks: watch::Hooks::new(),
            start,
            start_monitor: None,
            bars: Vec::new(),
            candidates: Vec::new(),
            explorer: paint::explorer(),
            looked: None,
            trying: None,
            tried_by_window: false,
            said_refused: false,
            look_again: None,
            scenes: Vec::new(),
            parent,
            insist: Vec::new(),
            theme_settles: None,
            holding: None,
            explorer_restarts: Vec::new(),
            resting: false,
        };
        log("Barra de tarefas: começou.");
        Ok(Some(keeper))
    }

    fn keep(mut self) {
        self.find_bars(true);
        self.update();
        let mut heartbeat = Instant::now() + HEARTBEAT;
        let mut due: Option<Instant> = None;
        loop {
            pump();
            let told = watch::take();
            let now = Instant::now();
            if told.reload {
                // Com o arquivo estragado (mexido à mão, gravado pela metade), continua como estava.
                if let Some(config) = load(self.log) {
                    self.config = config;
                }
                self.trying = None;
                self.rest(false);
                self.bridge.start_over();
                due = Some(now);
            }
            if told.quit || !self.config.enabled || self.parent_is_gone() {
                break;
            }
            if told.try_look.is_some() {
                self.trying = told.try_look;
                self.tried_by_window = shell::kage_is_open();
                due = Some(now);
            }
            if told.start_over {
                (self.log)("Refazendo a barra do zero, a pedido.");
                self.trying = None;
                self.rest(false);
            }
            if told.taskbar_created {
                self.note_restart(now);
            }
            if told.taskbar_created || told.start_over {
                watch::forget_peek();
                self.start = shell::StartMenu::new(self._window.hwnd()).ok();
            }
            if told.taskbar_created || told.bars_changed || told.start_over {
                self.find_bars(told.taskbar_created || told.start_over);
                self.look_again = Some(now + MONITORS_SETTLE);
                due = Some(now);
            }
            if self.look_again.is_some_and(|at| now >= at) {
                self.look_again = None;
                self.find_bars(false);
                due = Some(now);
            }
            if told.start_changed {
                // Fechou, ou foi para outro monitor.
                self.start_monitor = None;
                due = Some(now);
            }
            if told.focus {
                // A pesquisa não avisa que abriu, e o Explorer repinta a barra nessa hora.
                if shell::front().search { self.insist_soon(now) } else { self.insist_lightly(now) }
            }
            if told.theme {
                self.theme_settles = Some(now + THEME_SETTLES);
            }
            if told.repainted {
                self.insist_soon(now);
                self.bars.iter_mut().for_each(paint::Bar::note_repaint);
                // O Explorer pode ter trocado o fundo XAML: pede agora e depois de ele terminar.
                self.bridge.start_over();
                self.bars.iter_mut().for_each(paint::Bar::ask_again);
                due.get_or_insert(now);
                self.ask_again = Some(now + XAML_SETTLES);
            }
            if self.ask_again.is_some_and(|at| now >= at) {
                self.ask_again = None;
                self.bars.iter_mut().for_each(paint::Bar::ask_again);
                due.get_or_insert(now);
            }
            if told.moved {
                let rested = self.looked.map_or(now, |at| at + BREATHE);
                due.get_or_insert(rested.max(now + SETTLE));
            }
            if now >= heartbeat {
                heartbeat = now + HEARTBEAT;
                due = Some(now);
                // Alguém mexeu no arquivo à mão, sem o Kage para avisar.
                if self.file_changed()
                    && let Some(config) = load(self.log)
                    && config != self.config
                {
                    self.config = config;
                    self.trying = None;
                }
                if self.start.is_none() {
                    self.start = shell::StartMenu::new(self._window.hwnd()).ok();
                }
                if self.trying.is_some() && self.tried_by_window && !shell::kage_is_open() {
                    self.trying = None;
                }
                if self.bars.iter().any(paint::Bar::has_changed) || self.candidates != paint::candidates() {
                    self.find_bars(false);
                }
                self.bars.iter().for_each(paint::Bar::insist);
            }
            if due.is_some_and(|at| now >= at) {
                due = self.update();
            }
            if self.insist.first().is_some_and(|at| now >= *at) {
                self.insist.retain(|at| *at > now);
                self.bars.iter().for_each(paint::Bar::insist);
                if self.insist.is_empty() {
                    self.bars.iter_mut().for_each(paint::Bar::cure);
                }
            }
            if told.report {
                self.report();
            }
            // Com o relógio comum do Windows, 4 ms viram 15.
            let _exact = (self.insist.len() > LIGHT || self.holding.is_some()).then(ExactClock::new);
            let wake = [Some(heartbeat), due, self.ask_again, self.look_again, self.insist.first().copied()].into_iter().flatten().min().unwrap_or(heartbeat);
            if !watch::has_news() {
                self.wait(wake.saturating_duration_since(Instant::now()));
            }
        }
        for bar in &mut self.bars {
            bar.restore();
            bar.settle(&mut self.bridge);
        }
        (self.log)("Barra de tarefas: devolvida ao Windows.");
    }

    fn wait(&self, longest: Duration) {
        // Arredonda para cima: com 0 ms sobrando, o laço giraria sem parar até a hora.
        let ms = longest.as_micros().div_ceil(1000) as u32;
        let handles: &[HANDLE] = self.parent.as_slice();
        unsafe {
            MsgWaitForMultipleObjects(Some(handles), false, ms, QS_ALLINPUT);
        }
    }

    fn parent_is_gone(&self) -> bool {
        self.parent.is_some_and(watch::has_ended)
    }

    /// Procura as barras. A que já estava aqui continua com o que foi aplicado nela, para não piscar, a
    /// menos que seja para começar do zero.
    fn find_bars(&mut self, afresh: bool) {
        self.candidates = paint::candidates();
        let mut known = if afresh { Vec::new() } else { std::mem::take(&mut self.bars) };
        self.bars = paint::bars()
            .into_iter()
            .map(|found| match known.iter().position(|bar| bar.is_same(&found)) {
                Some(n) => known.swap_remove(n).moved_to(found),
                None => found,
            })
            .collect();
        self.bridge.start_over();
        self.bars.iter_mut().for_each(paint::Bar::ask_again);
        self.scenes.clear();
        self.insist_soon(Instant::now());
    }

    /// Numa troca de janela comum o Explorer quase nunca repinta a barra: três reforços bastam.
    fn insist_lightly(&mut self, now: Instant) {
        if self.theme_settles.is_some_and(|until| now < until) || self.scenes.iter().any(|s| matches!(s, BarScene::Start | BarScene::Search)) {
            // O foco saindo do Iniciar ou da pesquisa chega antes de eles fecharem.
            return self.insist_soon(now);
        }
        if self.insist.is_empty() {
            self.insist = [Duration::ZERO, LET_EXPLORER_PASS, INSIST_LATER[0]].map(|after| now + after).into();
        }
    }

    fn insist_soon(&mut self, now: Instant) {
        let theme = self.theme_settles.map_or(Duration::ZERO, |until| until.saturating_duration_since(now));
        let during = INSIST_FOR.max(theme);
        let burst = during.as_millis() / INSIST_EVERY.as_millis();
        let often = (0..burst as u32).map(|n| INSIST_EVERY * n);
        self.insist = often.chain(INSIST_LATER.into_iter().filter(|after| *after > during)).map(|after| now + after).collect();
    }

    fn file_changed(&mut self) -> bool {
        let now = std::fs::metadata(kage_core::config_path()).and_then(|m| m.modified()).ok();
        std::mem::replace(&mut self.file_date, now) != now
    }

    /// Para de mexer na barra, ou volta. A janela do Kage vê a marca e oferece tentar de novo.
    fn rest(&mut self, resting: bool) {
        self.resting = resting;
        watch::mark(self._window.hwnd(), kage_core::TASKBAR_RESTING_PROP, resting);
    }

    /// Conta os reinícios do Explorer. Dois seguidos: pode ser culpa de alguém mexendo nele. O mesmo aviso
    /// vem quando muda a escala da tela, e aí o Explorer é o de antes.
    fn note_restart(&mut self, now: Instant) {
        let explorer = paint::explorer();
        let before = std::mem::replace(&mut self.explorer, explorer);
        // Zero: o Kage abriu antes dele, com o computador ligando.
        if before == explorer || before == 0 {
            return;
        }
        self.explorer_restarts.retain(|at| now - *at < CRASH_WINDOW);
        self.explorer_restarts.push(now);
        if self.explorer_restarts.len() >= 2 && !self.resting {
            self.rest(true);
            (self.log)("O Explorer reiniciou duas vezes em 30 s: a barra fica como o Windows desenha até você mudar uma opção.");
        }
    }

    /// Olha o que está aberto e pinta as barras que mudaram. Devolve quando olhar de novo, se ficou algo
    /// para daqui a pouco.
    fn update(&mut self) -> Option<Instant> {
        self.looked = Some(Instant::now());
        let front = shell::front();
        let cares = self.cares_for_windows();
        self.hooks.care_for_windows(cares);
        if cares {
            self.hooks.follow(HWND(front.window as *mut _), self.reads_titles());
        }
        let world = self.look_around(&front);
        let facts = |id: isize| kage_core::window::window_facts(HWND(id as *mut _));
        let now = Instant::now();
        let mut changed = false;
        let mut held = false;
        let mut scenes = Vec::with_capacity(self.bars.len());
        for (n, bar) in self.bars.iter_mut().enumerate() {
            // Sincronizadas, a escolha é uma só para todas.
            let monitor = (!self.config.sync).then_some(bar.monitor.0 as isize);
            let (scene, look) = match self.trying {
                _ if self.resting => (BarScene::Desktop, BarLook::of(BarStyle::Normal)),
                Some((look, only)) if only == 0 || only == kage_core::monitor_key(&bar.id) => (BarScene::Desktop, look),
                _ => decide::choose(self.config.on(&bar.id), &world, monitor, facts),
            };
            // Espiando a área de trabalho, o botão fica como estava.
            let peek_button = if world.peek { bar.shown().is_none_or(|s| s.peek_button) } else { look.peek_button };
            let look = BarLook { peek_button, ..look };
            let before = self.scenes.get(n).copied().unwrap_or(scene);
            if repaints_on_leaving(before, scene) && bar.is_normal() && look.style != BarStyle::Normal {
                let until = *self.holding.get_or_insert(now + LET_EXPLORER_PASS);
                if now < until {
                    held = true;
                    scenes.push(before);
                    continue;
                }
            }
            changed |= bar.shown() != Some(look);
            bar.show(look);
            scenes.push(scene);
        }
        if changed || scenes != self.scenes {
            // Só estas mexem com o Explorer; as outras são janelas dos programas.
            let is_shell = |s: &BarScene| matches!(s, BarScene::Start | BarScene::Search | BarScene::TaskView);
            let repaints = self.scenes.iter().chain(&scenes).any(is_shell);
            self.scenes = scenes;
            if repaints { self.insist_soon(now) } else { self.insist_lightly(now) }
        }
        if !held {
            self.holding = None;
        }
        if paint::take_refused() && !std::mem::replace(&mut self.said_refused, true) {
            (self.log)("O Windows não aceitou mudar a barra. Outro programa pode estar cuidando dela.");
        }
        self.bars.iter_mut().for_each(|bar| bar.settle(&mut self.bridge));
        watch::mark(self._window.hwnd(), kage_core::TASKBAR_STUCK_PROP, self.bridge.is_stuck());
        let start = self.start_monitor.map(|(_, since)| since + START_SETTLES).filter(|at| *at > now);
        let owing = self.bars.iter().any(paint::Bar::owes).then(|| now + ASK_AGAIN);
        let search = self.searching.map(|since| since + SEARCH_SETTLES).filter(|at| *at > now);
        [self.holding, owing, search, start].into_iter().flatten().min()
    }

    /// A barra muda com janela aberta ou maximizada.
    fn cares_for_windows(&self) -> bool {
        self.config.in_use().any(|s| s.window.enabled || s.maximized.enabled)
    }

    /// Alguma regra olha o título das janelas.
    fn reads_titles(&self) -> bool {
        let rules = self.config.in_use().flat_map(|s| s.window.rules.iter().chain(&s.maximized.rules)).map(|r| &r.window);
        rules.chain(&self.config.ignored).any(|w| w.by == WindowBy::Title)
    }

    fn look_around(&mut self, front: &shell::Front) -> World {
        let start_open = self.start.as_ref().is_some_and(shell::StartMenu::is_open);
        self.start_monitor = match self.start_monitor.filter(|_| start_open) {
            Some((_, since)) if since.elapsed() < START_SETTLES => Some((shell::front_monitor(), since)),
            Some(known) => Some(known),
            None => start_open.then(|| (shell::front_monitor(), Instant::now())),
        };
        let search = self.search_is_open(front.search, start_open).then(shell::front_monitor);
        // Um monitor sem barra não decide a dos outros.
        let has_bar = |monitor: isize| !self.config.sync || self.bars.iter().any(|b| b.monitor.0 as isize == monitor);
        let mut windows = self.open_windows();
        windows.retain(|w| has_bar(w.monitor));
        World {
            battery_saver: self.config.in_use().any(|s| s.battery_saver.enabled) && shell::battery_saver(),
            task_view: front.task_view,
            peek: watch::peeking(),
            start: self.start_monitor.map(|(monitor, _)| monitor),
            search,
            windows,
            front: front.window,
            front_monitor: Some(self.front_monitor(HWND(front.window as *mut _))).filter(|&m| has_bar(m)).unwrap_or_default(),
        }
    }

    fn front_monitor(&self, front: HWND) -> isize {
        if front.is_invalid() || kage_core::window::is_shell_window(front) || self.is_ignored(front) {
            return 0;
        }
        unsafe { MonitorFromWindow(front, MONITOR_DEFAULTTONULL) }.0 as isize
    }

    fn is_ignored(&self, hwnd: HWND) -> bool {
        !self.config.ignored.is_empty() && {
            let facts = kage_core::window::window_facts(hwnd);
            self.config.ignored.iter().any(|w| w.matches(&facts))
        }
    }

    fn search_is_open(&mut self, in_front: bool, start_open: bool) -> bool {
        if !in_front || start_open {
            self.searching = None;
            return false;
        }
        self.searching.get_or_insert_with(Instant::now).elapsed() >= SEARCH_SETTLES
    }

    fn open_windows(&self) -> Vec<Open> {
        if !self.cares_for_windows() {
            return Vec::new();
        }
        kage_core::window::top_windows()
            .into_iter()
            .filter(|&hwnd| !unsafe { IsIconic(hwnd) }.as_bool() && kage_core::window::is_app_window(hwnd) && !self.is_ignored(hwnd))
            .filter_map(|hwnd| {
                let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) };
                let maximized = unsafe { IsZoomed(hwnd) }.as_bool();
                (!monitor.is_invalid()).then_some(Open { id: hwnd.0 as isize, monitor: monitor.0 as isize, maximized })
            })
            .collect()
    }

    /// Anota no registro tudo o que decide a aparência agora.
    fn report(&mut self) {
        let front = shell::front();
        let world = self.look_around(&front);
        let mut lines = vec![format!(
            "O que a barra está vendo: Iniciar {}, pesquisa {}, Visão de tarefas {}, espiando {}, economia de bateria {}",
            place(world.start),
            place(world.search),
            yes(world.task_view),
            yes(world.peek),
            yes(shell::battery_saver()),
        )];
        lines.push(format!("  Monitores sincronizados: {}", yes(self.config.sync)));
        for (bar, scene) in self.bars.iter().zip(&self.scenes) {
            let look = bar.shown().unwrap_or_default();
            let own = if !self.config.sync && self.config.monitors.contains_key(&bar.id) { ", com a própria aparência" } else { "" };
            let color = look.color.hex();
            lines.push(format!("  Barra em {} ({}{own}): {scene:?}, {:?} {color}, {:?}", area(bar.monitor), bar.id, look.style, bar.kind()));
        }
        let (build, revision) = kage_core::window::windows_build();
        lines.push(format!("  Windows {build}.{revision}; {}", self.bridge.state()));
        for window in &world.windows {
            let facts = kage_core::window::window_facts(HWND(window.id as *mut _));
            lines.push(format!(
                "  Janela {}{} em {}: {} [{}]",
                if window.maximized { "maximizada" } else { "aberta" },
                if window.id == world.front { ", na frente," } else { "" },
                area(HMONITOR(window.monitor as *mut _)),
                facts.program,
                facts.class,
            ));
        }
        lines.iter().for_each(|line| (self.log)(line));
    }
}

/// O Explorer repinta a barra ao sair destas situações.
fn repaints_on_leaving(before: BarScene, now: BarScene) -> bool {
    before != now && matches!(before, BarScene::Start | BarScene::Search)
}

/// O relógio do Windows em passos de 1 ms, só enquanto existir.
struct ExactClock;

impl ExactClock {
    fn new() -> Self {
        unsafe { timeBeginPeriod(1) };
        Self
    }
}

impl Drop for ExactClock {
    fn drop(&mut self) {
        unsafe { timeEndPeriod(1) };
    }
}

/// `None` com o arquivo estragado. Um campo errado dentro da parte da barra vira o padrão dele; a parte
/// inteira errada, não: seria desligar a barra por um deslize de quem editou.
fn load(log: fn(&str)) -> Option<Taskbar> {
    let config = Config::load_from(&kage_core::config_path()).inspect_err(|e| log(e)).ok()?;
    if config.taskbar_is_broken {
        log("A parte da barra de tarefas no config.json não abre; fica como estava.");
        return None;
    }
    Some(config.taskbar)
}

fn yes(value: bool) -> &'static str {
    if value { "sim" } else { "não" }
}

fn place(monitor: Option<isize>) -> String {
    monitor.map_or("fechado".into(), |m| format!("aberto em {}", area(HMONITOR(m as *mut _))))
}

/// "2560x1440 em 0,0".
fn area(monitor: HMONITOR) -> String {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetMonitorInfoW(monitor, &mut info) };
    let RECT { left, top, right, bottom } = info.rcMonitor;
    format!("{}x{} em {left},{top}", right - left, bottom - top)
}

fn pump() {
    let mut message = MSG::default();
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}
