//! O laço do navegador: junta as ordens do motor com o que acontece na página.

use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use kage_core::web::{Address, Failure, Order, Report};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_NULL};

use crate::Shot;
use crate::browser::{Browser, Event, Fault, pump};
use crate::capture::Capture;
use crate::page::{Note, Playback, Target};
use crate::presence::{Presence, Room};
use crate::profile::Profile;
use crate::shared::Engine;

/// Sem imagem depois disto, a página não vai abrir.
const OPEN_LIMIT: Duration = Duration::from_secs(45);
/// Uma página que não diz se já se desenhou aparece do jeito que está.
const PAINT_LIMIT: Duration = Duration::from_secs(12);
/// Ao voltar da pausa, a imagem já existe: não vale a pena esperar muito por ela.
const WAKE_LIMIT: Duration = Duration::from_secs(2);
/// Quanto esperar a página pausar o que toca antes de suspendê-la assim mesmo.
const REST_LIMIT: Duration = Duration::from_secs(1);
/// O Chromium recusa suspender por uns instantes (som acabando, download no meio): tenta de novo.
const SUSPEND_AGAIN: Duration = Duration::from_secs(2);
const SUSPEND_TRIES: u32 = 10;
/// Uma página que cai é recarregada uma vez; se cair de novo antes disto, desiste.
const FORGIVE_AFTER: Duration = Duration::from_secs(600);
/// Depois do primeiro desenho, o tempo de as imagens e as animações de entrada terminarem para a foto.
const SETTLE: Duration = Duration::from_millis(1500);

/// Um erro do Windows no meio do caminho só acontece com o navegador caindo.
fn broken(error: windows_core::Error) -> Fault {
    (Failure::Crashed, error.to_string())
}

/// De quem se espera o sinal de que já há imagem.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Waiting {
    /// De ninguém: a imagem está indo para o motor.
    No,
    /// Do pedido com este número.
    Paint(u32),
    /// Do vídeo do YouTube começar a andar ou, nas outras páginas, do próximo documento.
    Play,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Awake {
    Yes,
    /// Pausando o que toca, até este instante.
    Resting(Instant),
    /// Suspenso, ou quase: ainda faltam tantas tentativas, a próxima neste instante.
    No { tries: u32, again: Option<Instant> },
}

struct Wallpaper {
    browser: Browser,
    capture: Capture,
    youtube: bool,
    size: (u32, u32),
    playback: Playback,
    applied: Playback,
    /// O motor quer a página andando.
    playing: bool,
    presence: Presence,
    awake: Awake,
    waiting: Waiting,
    /// Até quando esperar o sinal de `waiting`.
    show_by: Option<Instant>,
    /// Até quando esperar a primeira imagem.
    open_by: Option<Instant>,
    reloaded: Option<Instant>,
    /// Pedidos que chegaram com a página suspensa.
    resize_later: bool,
    restart_later: bool,
    /// Caiu suspensa: abre de novo quando for vista.
    reopen_later: bool,
    title: Option<String>,
    target: Target,
}

/// Mantém a página até o motor mandar parar. As ordens chegam por `events`.
pub fn run(events: Receiver<Event>, sender: Sender<Event>, root: &Path) -> Result<(), Fault> {
    let (address, size, engine, start) = loop {
        match events.recv() {
            Ok(Event::Order(Order::Open { url, width, height, engine, thread, adapter, start })) => {
                let address = Address::parse(&url).ok_or_else(|| (Failure::Refused, "endereço que o Kage não abre".into()))?;
                break (address, (width.max(1), height.max(1)), Engine::open(engine, thread, adapter).map_err(broken)?, start);
            }
            Ok(Event::Order(Order::Quit) | Event::Gone) | Err(_) => return Ok(()),
            Ok(other) => eprintln!("antes de abrir: {other:?}"),
        }
    };
    let engine = Arc::new(engine);
    let (watched, gone) = (engine.clone(), sender.clone());
    std::thread::spawn(move || {
        watched.wait_exit();
        let _ = gone.send(Event::Gone);
        crate::leave_soon();
    });

    let profile = Profile::wallpaper(root).map_err(|e| (Failure::Crashed, format!("sem pasta de dados: {e}")))?;
    let target = Target::new(&address, start, false);
    let playback = Playback::default();
    let browser = Browser::open(target.clone(), &profile.folder, size, playback, sender.clone())?;
    let capture = Capture::start(browser.picture().map_err(broken)?, Some(engine), sender, waker());
    let mut wallpaper = Wallpaper {
        youtube: target.is_youtube(),
        browser,
        capture,
        size,
        playback,
        applied: playback,
        playing: true,
        presence: Presence::new(Instant::now()),
        awake: Awake::Yes,
        waiting: Waiting::Play,
        show_by: None,
        open_by: Some(Instant::now() + OPEN_LIMIT),
        reloaded: None,
        resize_later: false,
        restart_later: false,
        reopen_later: false,
        title: None,
        target,
    };
    let end = wallpaper.obey(&events);
    let Wallpaper { browser, capture, .. } = wallpaper;
    drop(capture);
    browser.close(Duration::from_secs(1));
    end
}

/// Acorda, de outra linha de execução, o laço de quem chama isto agora.
pub fn waker() -> impl Fn() + Send + Clone + 'static {
    let thread = unsafe { GetCurrentThreadId() };
    move || {
        let _ = unsafe { PostThreadMessageW(thread, WM_NULL, WPARAM(0), LPARAM(0)) };
    }
}

impl Wallpaper {
    fn obey(&mut self, events: &Receiver<Event>) -> Result<(), Fault> {
        loop {
            while let Ok(event) = events.try_recv() {
                if matches!(event, Event::Order(Order::Quit) | Event::Gone) {
                    return Ok(());
                }
                self.hear(event)?;
            }
            self.keep_time(Instant::now())?;
            // Depois da fila toda: arrastar o volume manda dezenas de ordens, e só a última importa.
            if self.applied != self.playback && self.awake == Awake::Yes {
                self.browser.apply(self.playback).map_err(broken)?;
                self.applied = self.playback;
            }
            let now = Instant::now();
            pump(self.next_time().map_or(Duration::MAX, |at| at.saturating_duration_since(now)));
        }
    }

    fn hear(&mut self, event: Event) -> Result<(), Fault> {
        match event {
            Event::Order(order) => self.order(order).map_err(broken)?,
            // No YouTube quem dá o sinal é o vídeo. Nas outras, a imagem anterior fica até a nova estar pronta.
            Event::Started if !self.youtube && self.awake == Awake::Yes => self.wait_paint(PAINT_LIMIT).map_err(broken)?,
            Event::Painted(number) if self.waiting == Waiting::Paint(number) => self.show(),
            Event::Title(text) => self.name(&text),
            Event::Note(note) => {
                if let Some(fault) = note.failure() {
                    return Err(fault);
                }
                if note == Note::Answered {
                    // Aberta de novo depois de cair, a nossa página volta ao som e à velocidade do começo.
                    self.applied = Playback::default();
                }
                if note == Note::Playing && self.waiting == Waiting::Play {
                    self.wait_paint(WAKE_LIMIT).map_err(broken)?;
                }
            }
            Event::Shown => {
                self.open_by = None;
                self.settle().map_err(broken)?;
            }
            Event::Rested(at) => {
                if let Some(at) = at.filter(|_| self.youtube && self.awake != Awake::Yes) {
                    crate::tell(&Report::Position { at });
                }
                if matches!(self.awake, Awake::Resting(_)) {
                    self.suspend(SUSPEND_TRIES).map_err(broken)?;
                }
            }
            Event::Suspended(done) => {
                if let Awake::No { tries, again } = &mut self.awake {
                    *again = (!done && *tries > 0).then(|| Instant::now() + SUSPEND_AGAIN);
                }
            }
            Event::PageFell(detail) => {
                let now = Instant::now();
                if self.reloaded.is_some_and(|at| now - at < FORGIVE_AFTER) {
                    return Err((Failure::Crashed, detail));
                }
                eprintln!("{detail}; recarregando");
                self.reloaded = Some(now);
                if self.awake == Awake::Yes { self.reopen().map_err(broken)? } else { self.reopen_later = true }
            }
            Event::Failed(fault) => return Err(fault),
            Event::BrowserFell(detail) | Event::CaptureLost(detail) => return Err((Failure::Crashed, detail)),
            // `Quit` e `Gone` já saíram do laço; o resto é um sinal que não se esperava mais.
            Event::Gone | Event::Started | Event::Painted(_) => {}
        }
        Ok(())
    }

    fn order(&mut self, order: Order) -> windows_core::Result<()> {
        match order {
            Order::Play { on } => {
                self.playing = on;
                self.settle()?;
            }
            Order::Volume { level } => self.playback.set_level(level),
            Order::Speed { rate } => self.playback.set_rate(rate),
            Order::Resize { width, height } => {
                self.size = (width.max(1), height.max(1));
                self.capture.renew();
                if self.awake == Awake::Yes { self.resize()? } else { self.resize_later = true }
            }
            Order::Restart if self.awake == Awake::Yes => self.browser.restart()?,
            Order::Restart => self.restart_later = true,
            Order::Open { .. } => eprintln!("já há uma página aberta: outra precisa de outro processo"),
            // Já saiu do laço.
            Order::Quit => {}
        }
        Ok(())
    }

    /// Põe a página a andar ou a dormir, como deve estar agora.
    fn settle(&mut self) -> windows_core::Result<()> {
        let on = self.playing && !self.presence.is_away();
        match self.awake {
            // Sem imagem ainda, a pausa espera o primeiro quadro: é ele que fica parado na tela.
            Awake::Yes if !on && self.open_by.is_none() => self.rest(),
            Awake::Resting(_) | Awake::No { .. } if on => self.wake(),
            _ => Ok(()),
        }
    }

    fn resize(&mut self) -> windows_core::Result<()> {
        self.resize_later = false;
        self.capture.hide();
        self.browser.size(self.size)?;
        // Ainda abrindo, o sinal que já se espera serve; se ele já veio, ninguém mais mostraria a página.
        if self.open_by.is_none() || self.waiting == Waiting::No { self.wait_paint(WAKE_LIMIT) } else { Ok(()) }
    }

    fn rest(&mut self) -> windows_core::Result<()> {
        // Antes de esconder a página: escondida, o visual dela fica vazio.
        self.capture.hide();
        self.waiting = Waiting::No;
        self.show_by = None;
        self.awake = Awake::Resting(Instant::now() + REST_LIMIT);
        self.browser.rest()
    }

    fn suspend(&mut self, tries: u32) -> windows_core::Result<()> {
        self.awake = Awake::No { tries: tries - 1, again: None };
        self.browser.suspend()
    }

    fn wake(&mut self) -> windows_core::Result<()> {
        self.awake = Awake::Yes;
        if self.resize_later {
            self.resize_later = false;
            self.browser.size(self.size)?;
        }
        self.browser.wake()?;
        let restart = std::mem::take(&mut self.restart_later);
        if std::mem::take(&mut self.reopen_later) {
            return self.reopen();
        }
        if restart {
            self.browser.restart()?;
        }
        self.wait_paint(WAKE_LIMIT)
    }

    /// Recarrega a página que caiu. O motor fica com a última imagem até vir outra, no mesmo prazo de uma abertura.
    fn reopen(&mut self) -> windows_core::Result<()> {
        self.capture.hide();
        self.capture.renew();
        (self.waiting, self.show_by) = (Waiting::Play, None);
        self.open_by = Some(Instant::now() + OPEN_LIMIT);
        self.browser.reload()
    }

    fn wait_paint(&mut self, limit: Duration) -> windows_core::Result<()> {
        self.capture.hide();
        self.waiting = Waiting::Paint(self.browser.ask_painted()?);
        self.show_by = Some(Instant::now() + limit);
        Ok(())
    }

    fn show(&mut self) {
        self.waiting = Waiting::No;
        self.show_by = None;
        self.capture.show(self.size, self.youtube);
    }

    fn name(&mut self, text: &str) {
        let title = self.target.title(text);
        if title.is_some() && title != self.title {
            self.title = title.clone();
            crate::tell(&Report::Title { text: title.unwrap_or_default() });
        }
    }

    fn next_time(&self) -> Option<Instant> {
        let awake = match self.awake {
            Awake::Yes => None,
            Awake::Resting(until) => Some(until),
            Awake::No { again, .. } => again,
        };
        let presence = self.playing.then_some(self.presence.next);
        [self.show_by, self.open_by, awake, presence].into_iter().flatten().min()
    }

    fn keep_time(&mut self, now: Instant) -> Result<(), Fault> {
        let late = |at: Option<Instant>| at.is_some_and(|at| now >= at);
        if late(self.open_by) {
            // Mesmo com o player já na tela: uma recusa de verdade ele conta (veja [`Note::Error`]).
            return Err((Failure::Network, format!("nenhuma imagem em {} s", OPEN_LIMIT.as_secs())));
        }
        if late(self.show_by) {
            self.show();
        }
        if self.playing && now >= self.presence.next {
            // Congelada, ela já estava calada, e perguntar a acordaria.
            let silent = self.playback.level <= 0.0 || self.presence.is_away() || !self.browser.is_heard();
            self.presence.check(now, Room::now(), silent);
            self.settle().map_err(broken)?;
        }
        match self.awake {
            Awake::Resting(until) if now >= until => self.suspend(SUSPEND_TRIES).map_err(broken),
            Awake::No { tries, again } if late(again) => self.suspend(tries).map_err(broken),
            _ => Ok(()),
        }
    }
}

/// Uma foto da página para a miniatura.
pub fn photo(address: &Address, size: (u32, u32), limit: Duration, root: &Path) -> Result<Shot, Fault> {
    let until = Instant::now() + limit;
    let profile = Profile::photo(root).map_err(|e| (Failure::Crashed, format!("sem pasta de dados: {e}")))?;
    let (sender, events) = channel();
    let target = Target::new(address, None, true);
    let shot = Browser::open(target.clone(), &profile.folder, size, Playback::default(), sender.clone()).and_then(|browser| {
        let shot = browser.picture().map_err(broken).and_then(|picture| {
            let capture = Capture::start(picture, None, sender, waker());
            pose(&target, &browser, &capture, &events, size, until)
        });
        browser.close(Duration::from_secs(3));
        shot
    });
    profile.discard();
    shot
}

fn pose(target: &Target, browser: &Browser, capture: &Capture, events: &Receiver<Event>, size: (u32, u32), until: Instant) -> Result<Shot, Fault> {
    let (mut title, mut asked, mut shown) = (String::new(), None, false);
    let mut ready = until;
    loop {
        while let Ok(event) = events.try_recv() {
            match event {
                Event::Started if !target.is_youtube() => asked = Some(browser.ask_painted().map_err(broken)?),
                Event::Painted(number) if asked == Some(number) => {
                    capture.show(size, false);
                    ready = until.min(Instant::now() + SETTLE);
                }
                Event::Title(text) => title = target.title(&text).unwrap_or(title),
                Event::Note(note) => {
                    if let Some(fault) = note.failure() {
                        return Err(fault);
                    }
                    if note == Note::Cover {
                        asked = Some(browser.ask_painted().map_err(broken)?);
                    }
                }
                Event::Shown => shown = true,
                Event::Failed(fault) => return Err(fault),
                Event::PageFell(detail) | Event::BrowserFell(detail) | Event::CaptureLost(detail) => return Err((Failure::Crashed, detail)),
                _ => {}
            }
        }
        let now = Instant::now();
        if now >= ready {
            if !shown && now < until {
                // A foto espera pelo menos um quadro.
                ready = until;
                continue;
            }
            let pixels = capture.photo().ok_or_else(|| (Failure::Network, "nenhuma imagem dentro do prazo".to_string()))?;
            return Ok(Shot { pixels, width: size.0, height: size.1, title });
        }
        pump(ready - now);
    }
}
