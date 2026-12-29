//! As decisões do protetor de tela, sem o Windows: quando entra, em que ponto está, o que conta como
//! "a pessoa voltou" e quais teclas e cliques ficam com ele.

use std::time::{Duration, Instant};

use crate::pause::Reason;

// ---------- quando entra ----------

/// O intervalo entre duas conferências, e o menor deles: nunca mais que uma por segundo.
const CHECK_EVERY: Duration = Duration::from_secs(10);
const CHECK_AGAIN: Duration = Duration::from_secs(1);
/// Sem conferir há mais que isto, o computador estava suspenso. O tempo parado não conta: o protetor
/// apareceria na cara de quem acabou de ligar.
const ASLEEP: Duration = Duration::from_secs(30);
/// Menos que isto, a tela seria coberta de novo antes de dar tempo de mudar a opção.
const SHORTEST: Duration = Duration::from_secs(5);

/// O que impede o protetor de entrar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
    Locked,
    Remote,
    WindowsSaver,
    DisplayWanted,
    Fullscreen,
    Battery,
    App,
}

impl Busy {
    pub fn describe(self) -> &'static str {
        match self {
            Self::Locked => "sessão bloqueada",
            Self::Remote => "sessão remota",
            Self::WindowsSaver => "o protetor do Windows está na tela",
            Self::DisplayWanted => "um programa pediu a tela ligada",
            Self::Fullscreen => "app em tela cheia ou apresentação",
            Self::Battery => "na bateria",
            Self::App => "regra de app pausa o wallpaper",
        }
    }
}

/// Como o computador está na hora de conferir.
#[derive(Clone, Copy, Debug, Default)]
pub struct Facts {
    pub locked: bool,
    pub remote: bool,
    pub windows_saver: bool,
    pub display_wanted: bool,
    pub fullscreen: bool,
}

/// `reasons`: por que cada monitor está pausado. Coberto por janelas ou por um app em foco não impede; as
/// regras que poupam o computador, sim.
pub fn busy(facts: &Facts, reasons: &[Option<Reason>]) -> Option<Busy> {
    let paused_by = |test: fn(&Reason) -> bool| reasons.iter().flatten().any(test);
    let checks = [
        (facts.locked, Busy::Locked),
        (facts.remote, Busy::Remote),
        (facts.windows_saver, Busy::WindowsSaver),
        (facts.fullscreen, Busy::Fullscreen),
        (facts.display_wanted, Busy::DisplayWanted),
        (paused_by(|r| matches!(r, Reason::Battery | Reason::BatterySaver)), Busy::Battery),
        (paused_by(|r| matches!(r, Reason::App(_))), Busy::App),
    ];
    checks.into_iter().find(|(yes, _)| *yes).map(|(_, why)| why)
}

/// Se o pedido de tela acesa é de outro programa. Um vídeo tocando numa página também faz esse pedido, e o
/// Windows não diz de quem ele é: com página tocando (`page`), só conta depois de pará-la e perguntar de novo
/// (`asked`).
pub fn display_wanted_by_others(wanted: bool, page: bool, asked: bool) -> bool {
    wanted && (asked || !page)
}

/// Quanto tempo sem ninguém: o relógio que só anda enquanto o computador está parado de verdade.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    /// A última vez em que algo além da mão da pessoa contava como uso (vídeo tocando, tela cheia).
    active: Instant,
    checked: Instant,
    next: Instant,
}

impl Clock {
    pub fn new(now: Instant) -> Self {
        Self { active: now, checked: now, next: now }
    }

    pub fn is_due(&self, now: Instant) -> bool {
        now >= self.next
    }

    pub fn next(&self) -> Instant {
        self.next
    }

    /// Verdadeiro na hora de cobrir a tela. `untouched`: há quanto tempo ninguém mexe no computador.
    pub fn check(&mut self, now: Instant, after: Duration, untouched: Duration, busy: bool) -> bool {
        if busy || now.saturating_duration_since(self.checked) > ASLEEP {
            self.active = now;
        }
        self.checked = now;
        let still = untouched.min(now.saturating_duration_since(self.active));
        let left = after.max(SHORTEST).saturating_sub(still);
        self.next = now + left.clamp(CHECK_AGAIN, CHECK_EVERY);
        left.is_zero()
    }
}

/// Há quanto tempo foi `tick`, na contagem de milissegundos do Windows, que dá a volta a cada 49 dias.
pub fn since_tick(now: u32, tick: u32) -> Duration {
    // Entre ler um e outro a pessoa pode ter mexido, e aí `tick` é o mais novo.
    let gone = now.wrapping_sub(tick) as i32;
    if gone < 0 && gone > -1000 { Duration::ZERO } else { Duration::from_millis(u64::from(gone as u32)) }
}

// ---------- em que ponto está ----------

pub const DIM: Duration = Duration::from_millis(1000);
pub const REVEAL: Duration = Duration::from_millis(700);
/// Quanto esperar a primeira imagem do wallpaper com a tela já preta.
const PICTURE_LIMIT: Duration = Duration::from_secs(5);
/// Quanto esperar o Windows bloquear a sessão antes de sair de qualquer jeito.
const LOCK_LIMIT: Duration = Duration::from_secs(2);
/// O aviso de bloqueio chega um instante antes de a tela da senha aparecer.
const LOCK_SETTLES: Duration = Duration::from_millis(300);
/// Quanto esperar o laço principal pôr a imagem atual na área de trabalho. Travado, ele não segura a tela.
const GIVE_BACK_LIMIT: Duration = Duration::from_millis(300);
/// Já fora da tela, quanto esperar ele soltar as janelas antes de destruí-las.
const RELEASE_LIMIT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Phase {
    /// A tela vai escurecendo.
    Dimming,
    /// Pronto para receber a imagem do wallpaper, ainda sem mostrá-la.
    Ready,
    Showing,
    /// A pessoa voltou, e o Windows está bloqueando a sessão atrás do protetor.
    Locking,
    /// Esperando a área de trabalho ter a imagem atual.
    Leaving,
    /// Fora da tela.
    Hidden,
    /// As janelas não existem mais.
    Gone,
}

impl Phase {
    const ALL: [Self; 7] =
        [Self::Dimming, Self::Ready, Self::Showing, Self::Locking, Self::Leaving, Self::Hidden, Self::Gone];

    pub fn from_u8(value: u8) -> Self {
        Self::ALL.get(usize::from(value)).copied().unwrap_or(Self::Gone)
    }

    /// Alguma janela do protetor está por cima da tela.
    pub fn is_on_screen(self) -> bool {
        self < Self::Hidden
    }
}

/// Por que saiu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum End {
    Input = 1,
    Locked,
    Trouble,
    Cancelled,
    NoPicture,
}

impl End {
    const ALL: [Self; 5] = [Self::Input, Self::Locked, Self::Trouble, Self::Cancelled, Self::NoPicture];

    pub fn from_u8(value: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|e| *e as u8 == value)
    }

    pub fn describe(self) -> &'static str {
        match self {
            Self::Input => "alguém voltou",
            Self::Locked => "a sessão foi bloqueada",
            Self::Trouble => "a cena, os monitores ou o motor mudaram",
            Self::Cancelled => "a opção foi desligada",
            Self::NoPicture => "o wallpaper não teve imagem a tempo",
        }
    }
}

/// O que aconteceu até agora. O que foi verdade uma vez continua sendo.
#[derive(Clone, Copy, Debug, Default)]
pub struct News {
    /// Tecla, clique, rodinha ou o mouse andando.
    pub woke: bool,
    /// O motor não tem mais como manter o protetor.
    pub trouble: bool,
    pub cancelled: bool,
    pub locked: bool,
    pub lock_failed: bool,
    pub lock_wanted: bool,
    /// O laço principal está desenhando nas janelas do protetor.
    pub attached: bool,
    pub painted: bool,
    pub given_back: bool,
    pub released: bool,
}

/// O andamento do protetor. Toda espera pelos outros tem limite: haja o que houver com o laço principal,
/// a tela volta.
#[derive(Clone, Copy, Debug)]
pub struct Course {
    phase: Phase,
    since: Instant,
    dim: Duration,
    locked_at: Option<Instant>,
    end: Option<End>,
}

impl Course {
    pub fn new(now: Instant, fade: bool) -> Self {
        let dim = if fade { DIM } else { Duration::ZERO };
        Self { phase: Phase::Dimming, since: now, dim, locked_at: None, end: None }
    }

    pub fn end(&self) -> Option<End> {
        self.end
    }

    /// Há quanto tempo está neste ponto.
    pub fn spent(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.since)
    }

    /// Avança no máximo uma fase: a guarda avisa cada uma antes de olhar de novo o que o outro lado fez.
    pub fn step(&mut self, now: Instant, news: &News) -> Phase {
        if news.locked {
            self.locked_at.get_or_insert(now);
        }
        if let Some(next) = self.next(now, news) {
            (self.phase, self.since) = (next, now);
        }
        self.phase
    }

    fn next(&mut self, now: Instant, news: &News) -> Option<Phase> {
        let spent = self.spent(now);
        let mut leave = |why: End, to: Phase| {
            self.end.get_or_insert(why);
            Some(to)
        };
        let why = [
            (news.cancelled, End::Cancelled),
            (news.locked, End::Locked),
            (news.woke, End::Input),
            (news.trouble, End::Trouble),
        ];
        let why = why.into_iter().find(|(yes, _)| *yes).map(|(_, why)| why);
        match (self.phase, why) {
            // Antes de cobrir a tela, mexer só desiste: a pessoa ainda estava aqui.
            (Phase::Dimming | Phase::Ready, Some(why)) => leave(why, Phase::Leaving),
            (Phase::Dimming, None) => (spent >= self.dim).then_some(Phase::Ready),
            (Phase::Ready, None) if news.painted => Some(Phase::Showing),
            (Phase::Ready, None) if spent >= PICTURE_LIMIT => leave(End::NoPicture, Phase::Leaving),
            (Phase::Ready, None) => None,
            // Saindo por um problema, a área de trabalho apareceria sem a senha para quem chegasse.
            (Phase::Showing, Some(why @ (End::Input | End::Trouble))) if news.lock_wanted => leave(why, Phase::Locking),
            (Phase::Showing, Some(why)) => leave(why, Phase::Leaving),
            (Phase::Showing, None) => None,
            (Phase::Locking, _) => {
                let locked = self.locked_at.is_some_and(|at| now.saturating_duration_since(at) >= LOCK_SETTLES);
                (locked || news.lock_failed || spent >= LOCK_LIMIT).then_some(Phase::Leaving)
            }
            (Phase::Leaving, _) => {
                (!news.attached || news.given_back || spent >= GIVE_BACK_LIMIT).then_some(Phase::Hidden)
            }
            (Phase::Hidden, _) => (!news.attached || news.released || spent >= RELEASE_LIMIT).then_some(Phase::Gone),
            (Phase::Gone, _) => None,
        }
    }
}

/// Quanto a tela está preta (0 a 255) escurecendo.
pub fn dim_alpha(spent: Duration) -> u8 {
    (soft(spent, DIM) * 255.0).round() as u8
}

/// Quanto ainda está preta com o wallpaper surgindo; `None` ao acabar.
pub fn reveal_alpha(spent: Duration) -> Option<u8> {
    (spent < REVEAL).then(|| 255 - (soft(spent, REVEAL) * 255.0).round() as u8)
}

/// 0 a 1, com começo e fim macios.
fn soft(spent: Duration, whole: Duration) -> f32 {
    let t = (spent.as_secs_f32() / whole.as_secs_f32()).min(1.0);
    t * t * (3.0 - 2.0 * t)
}

// ---------- o que acorda ----------

/// Quanto o mouse precisa andar, em pixels.
const TRAVEL: f32 = 12.0;
/// Parado por mais que isto, o caminho recomeça: a tremida de 1 pixel de um sensor, somada a noite
/// inteira, tiraria o protetor.
const STILL: Duration = Duration::from_millis(500);

/// O caminho do mouse. Soma os passos, e não a distância até o começo: girar em círculos também é mexer.
#[derive(Clone, Copy, Debug, Default)]
pub struct Travel {
    at: (i32, i32),
    moved: Option<Instant>,
    path: f32,
}

impl Travel {
    pub fn from(at: (i32, i32)) -> Self {
        Self { at, ..Default::default() }
    }

    /// Verdadeiro quando já andou de verdade. A mesma posição duas vezes não soma nada: o mesmo passo pode
    /// chegar por mais de um caminho.
    pub fn moved(&mut self, now: Instant, to: (i32, i32)) -> bool {
        if to == self.at {
            return false;
        }
        if self.moved.is_none_or(|at| now.saturating_duration_since(at) > STILL) {
            self.path = 0.0;
        }
        let (x, y) = (to.0 as f32 - self.at.0 as f32, to.1 as f32 - self.at.1 as f32);
        self.path += x.hypot(y);
        (self.at, self.moved) = (to, Some(now));
        self.path >= TRAVEL
    }

    pub fn is_at(&self, place: (i32, i32)) -> bool {
        self.at == place
    }
}

/// Quanto esperar a tecla ou o mouse chegarem à guarda antes de concluir que não vão chegar.
const HEAR_WITHIN: Duration = Duration::from_millis(50);

/// Compara a última entrada que o Windows registrou com a que a guarda ouviu. Entrada que ninguém ouviu
/// (programa de administrador em foco, gancho que o Windows desligou) também tira o protetor.
#[derive(Clone, Copy, Debug)]
pub struct Unheard {
    known: u32,
    doubt: Option<Instant>,
}

impl Unheard {
    pub fn new(known: u32) -> Self {
        Self { known, doubt: None }
    }

    pub fn has_doubt(&self) -> bool {
        self.doubt.is_some()
    }

    /// `last`: o tempo da última entrada, do Windows. `heard`: a guarda ouviu algo desde a última vez.
    pub fn woke(&mut self, now: Instant, last: u32, heard: bool) -> bool {
        if heard || last == self.known {
            (self.known, self.doubt) = (last, None);
            return false;
        }
        now.saturating_duration_since(*self.doubt.get_or_insert(now)) >= HEAR_WITHIN
    }
}

// ---------- o que não chega ao programa de baixo ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Key(u32),
    Button(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Down(Press),
    Up(Press),
    Wheel,
}

/// Quanto segurar a tecla ou o botão que acordou, se ele não for solto.
const HOLD_LIMIT: Duration = Duration::from_secs(3);
/// Os outros dentes do mesmo giro da rodinha.
const WHEEL_TAIL: Duration = Duration::from_millis(400);

/// O que acordou o protetor fica com ele até ser solto: sem isso, a repetição da tecla e o fim do clique
/// cairiam no programa de baixo assim que a janela sumisse.
#[derive(Clone, Copy, Debug, Default)]
pub struct Grip {
    held: Option<(Press, Instant)>,
    wheel: Option<Instant>,
}

impl Grip {
    pub fn is_holding(&self, now: Instant) -> bool {
        let within = |at: Instant, limit| now.saturating_duration_since(at) < limit;
        self.held.is_some_and(|(_, at)| within(at, HOLD_LIMIT)) || self.wheel.is_some_and(|at| within(at, WHEEL_TAIL))
    }

    /// Verdadeiro quando o evento não deve passar adiante.
    pub fn takes(&mut self, event: Event, on_screen: bool, now: Instant) -> bool {
        if !on_screen && !self.is_holding(now) {
            *self = Self::default();
            return false;
        }
        match event {
            Event::Down(press) => {
                let alike = self.held.is_some_and(|(held, _)| matches!(held, Press::Key(_)) == matches!(press, Press::Key(_)));
                if on_screen && self.held.is_none() {
                    self.held = Some((press, now));
                }
                // Num atalho, a segunda tecla iria sozinha: Ctrl+S viraria um "s" no texto.
                on_screen || alike
            }
            Event::Up(press) => match self.held {
                Some((held, _)) if held == press => {
                    self.held = None;
                    true
                }
                // Já estava apertada antes: quem a viu descer precisa vê-la subir.
                held => on_screen && held.is_some(),
            },
            Event::Wheel => {
                let goes_on = on_screen || self.wheel.is_some();
                if goes_on {
                    self.wheel = Some(now);
                }
                goes_on
            }
        }
    }
}

// ---------- a guarda está viva? ----------

/// Quantas conferências seguidas sem sinal, cada uma a pelo menos um segundo da outra. Conta as vezes, e
/// não o tempo: o computador pode ter ficado suspenso no meio.
const STRIKES: u32 = 5;

#[derive(Clone, Copy, Debug)]
pub struct Pulse {
    beat: u32,
    at: Instant,
    strikes: u32,
}

impl Pulse {
    pub fn new(now: Instant) -> Self {
        Self { beat: 0, at: now, strikes: 0 }
    }

    pub fn is_lost(&mut self, now: Instant, beat: u32) -> bool {
        if beat != self.beat {
            *self = Self { beat, at: now, strikes: 0 };
        } else if now.saturating_duration_since(self.at) >= Duration::from_secs(1) {
            (self.at, self.strikes) = (now, self.strikes + 1);
        }
        self.strikes >= STRIKES
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;
    const SECS: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn enters_only_after_the_whole_time_and_checks_at_most_once_a_second() {
        let start = Instant::now();
        let mut clock = Clock::new(start);
        let after = SECS(60);
        let (mut now, mut checks) = (start, 0);
        while !clock.check(now, after, now - start, false) {
            checks += 1;
            assert!(clock.next() - now >= CHECK_AGAIN && clock.next() - now <= CHECK_EVERY);
            assert!(!clock.is_due(now) && clock.is_due(clock.next()));
            now = clock.next();
        }
        assert_eq!((now - start, checks), (after, 6), "entra na hora exata, dormindo o resto");
    }

    #[test]
    fn touching_the_computer_starts_the_count_again() {
        let start = Instant::now();
        let mut clock = Clock::new(start);
        assert!(!clock.check(start + SECS(10), SECS(20), SECS(10), false));
        assert!(!clock.check(start + SECS(20), SECS(20), SECS(3), false), "mexeu há 3 s");
        assert_eq!(clock.next(), start + SECS(30));
        assert!(clock.check(start + SECS(37), SECS(20), SECS(20), false));
    }

    #[test]
    fn a_film_counts_as_someone_there_until_it_ends() {
        let start = Instant::now();
        let mut clock = Clock::new(start);
        for i in 1..=60 {
            assert!(!clock.check(start + SECS(i * 10), SECS(60), SECS(i * 10), true));
        }
        let end = start + SECS(600);
        let mut now = end + SECS(10);
        while !clock.check(now, SECS(60), now - start, false) {
            now = clock.next();
        }
        assert_eq!(now, end + SECS(60), "conta do fim do filme: não cobre os créditos");
    }

    #[test]
    fn a_page_does_not_hold_the_screen_and_a_film_does() {
        assert!(!display_wanted_by_others(false, true, true), "parada a página, ninguém mais pede");
        assert!(!display_wanted_by_others(true, true, false), "pode ser ela: pergunta antes");
        assert!(display_wanted_by_others(true, true, true), "parada, e ainda pedem: é um filme");
        assert!(display_wanted_by_others(true, false, false));
    }

    #[test]
    fn time_asleep_does_not_count() {
        let start = Instant::now();
        let mut clock = Clock::new(start);
        assert!(!clock.check(start + SECS(10), SECS(60), SECS(10), false));
        let woke = start + SECS(8 * 3600);
        assert!(!clock.check(woke, SECS(60), SECS(8 * 3600), false), "acabou de voltar da suspensão");
        assert_eq!(clock.next(), woke + CHECK_EVERY);
    }

    #[test]
    fn a_time_of_zero_does_not_lock_the_person_out() {
        let start = Instant::now();
        let mut clock = Clock::new(start);
        assert!(!clock.check(start, Duration::ZERO, Duration::ZERO, false));
        assert!(!clock.check(start + SECS(4), Duration::ZERO, SECS(4), false));
        assert!(clock.check(start + SECS(5), Duration::ZERO, SECS(5), false));
    }

    #[test]
    fn the_windows_counter_wraps_around() {
        assert_eq!(since_tick(5_000, 2_000), SECS(3));
        assert_eq!(since_tick(500, u32::MAX - 499), SECS(1));
        assert_eq!(since_tick(2_000, 2_010), Duration::ZERO, "mexeu entre as duas leituras");
        assert_eq!(since_tick(3_000_000_000, 0), MS(3_000_000_000), "34 dias parado");
    }

    #[test]
    fn covered_windows_do_not_stop_it_and_saving_rules_do() {
        let free = Facts::default();
        for harmless in [None, Some(Reason::Covered), Some(Reason::Focus)] {
            assert_eq!(busy(&free, &[harmless, None]), None);
        }
        assert_eq!(busy(&free, &[Some(Reason::Battery)]), Some(Busy::Battery));
        assert_eq!(busy(&free, &[Some(Reason::BatterySaver)]), Some(Busy::Battery));
        assert_eq!(busy(&free, &[None, Some(Reason::App("obs64.exe".into()))]), Some(Busy::App));
        let cases = [
            (Facts { locked: true, ..free }, Busy::Locked),
            (Facts { remote: true, ..free }, Busy::Remote),
            (Facts { windows_saver: true, ..free }, Busy::WindowsSaver),
            (Facts { display_wanted: true, ..free }, Busy::DisplayWanted),
            (Facts { fullscreen: true, ..free }, Busy::Fullscreen),
        ];
        for (facts, why) in cases {
            assert_eq!(busy(&facts, &[None]), Some(why));
        }
    }

    impl Course {
        /// Avança até onde estas notícias levam.
        fn settle(&mut self, now: Instant, news: &News) -> Phase {
            let before = self.phase;
            if self.step(now, news) == before { before } else { self.settle(now, news) }
        }
    }

    /// O laço principal respondendo a tudo na hora.
    fn helped(news: News) -> News {
        News { attached: true, painted: true, given_back: true, released: true, ..news }
    }

    /// Protetor já na tela.
    fn showing(start: Instant) -> Course {
        let mut course = Course::new(start, false);
        assert_eq!(course.settle(start, &News { attached: true, painted: true, ..Default::default() }), Phase::Showing);
        course
    }

    #[test]
    fn goes_dark_waits_for_the_picture_and_shows() {
        let start = Instant::now();
        let mut course = Course::new(start, true);
        let quiet = News::default();
        assert_eq!(course.settle(start + MS(500), &quiet), Phase::Dimming);
        assert_eq!(course.settle(start + DIM, &quiet), Phase::Ready);
        let attached = News { attached: true, ..quiet };
        assert_eq!(course.settle(start + DIM + MS(40), &attached), Phase::Ready, "sem imagem não aparece");
        assert_eq!(course.settle(start + DIM + MS(60), &News { painted: true, ..attached }), Phase::Showing);
        assert_eq!(course.end(), None);
        assert_eq!(Course::new(start, false).settle(start, &quiet), Phase::Ready, "sem escurecer, direto");
    }

    #[test]
    fn touching_while_it_goes_dark_gives_up_at_once_and_never_locks() {
        let start = Instant::now();
        let mut course = Course::new(start, true);
        let news = News { woke: true, lock_wanted: true, ..Default::default() };
        assert_eq!(course.settle(start + MS(300), &news), Phase::Gone);
        assert_eq!(course.end(), Some(End::Input));
    }

    #[test]
    fn a_picture_that_never_comes_does_not_leave_the_screen_black() {
        let start = Instant::now();
        for attached in [false, true] {
            let mut course = Course::new(start, true);
            let news = News { attached, ..Default::default() };
            course.settle(start + DIM, &news);
            assert_eq!(course.settle(start + DIM + PICTURE_LIMIT - MS(1), &news), Phase::Ready);
            assert!(course.settle(start + DIM + PICTURE_LIMIT, &news) >= Phase::Leaving);
            assert_eq!(course.end(), Some(End::NoPicture));
            assert!(!course.settle(start + DIM + PICTURE_LIMIT + GIVE_BACK_LIMIT, &news).is_on_screen());
        }
    }

    #[test]
    fn leaves_only_after_the_desktop_has_the_current_picture() {
        let start = Instant::now();
        let mut course = showing(start);
        let woke = News { woke: true, attached: true, painted: true, ..Default::default() };
        assert_eq!(course.settle(start + SECS(9), &woke), Phase::Leaving);
        assert_eq!(course.settle(start + SECS(9) + MS(16), &News { given_back: true, ..woke }), Phase::Hidden);
        assert_eq!(course.settle(start + SECS(9) + MS(20), &helped(woke)), Phase::Gone);
    }

    #[test]
    fn always_leaves_even_with_the_main_loop_frozen() {
        let start = Instant::now();
        let frozen = News { attached: true, painted: true, ..Default::default() };
        let reasons = [
            News { woke: true, ..frozen },
            News { trouble: true, ..frozen },
            News { cancelled: true, ..frozen },
            News { locked: true, ..frozen },
        ];
        for lock_wanted in [false, true] {
            for news in reasons {
                let news = News { lock_wanted, ..news };
                let mut course = showing(start);
                let (mut now, mut hidden) = (start, None);
                while course.phase != Phase::Gone {
                    assert!(now - start < SECS(5), "{news:?} preso em {:?}", course.phase);
                    now += MS(10);
                    if !course.settle(now, &news).is_on_screen() {
                        hidden.get_or_insert(now - start);
                    }
                }
                let limit = if lock_wanted { LOCK_LIMIT } else { Duration::ZERO } + GIVE_BACK_LIMIT + MS(20);
                assert!(hidden.unwrap() <= limit, "{news:?}: {hidden:?}");
            }
        }
    }

    #[test]
    fn stays_up_until_the_session_is_really_locked() {
        let start = Instant::now();
        let mut course = showing(start);
        let woke = helped(News { woke: true, lock_wanted: true, ..Default::default() });
        assert_eq!(course.settle(start, &woke), Phase::Locking);
        assert_eq!(course.settle(start + MS(700), &woke), Phase::Locking);
        let locked = News { locked: true, ..woke };
        assert_eq!(course.settle(start + MS(710), &locked), Phase::Locking, "a tela da senha ainda está chegando");
        assert_eq!(course.settle(start + MS(710) + LOCK_SETTLES, &locked), Phase::Gone);
        assert_eq!(course.end(), Some(End::Input));

        let mut refused = showing(start);
        refused.settle(start, &woke);
        assert_eq!(refused.settle(start + MS(20), &News { lock_failed: true, ..woke }), Phase::Gone, "o Windows não deixou bloquear");
    }

    #[test]
    fn trouble_locks_too_and_turning_the_option_off_does_not() {
        let start = Instant::now();
        let lock = helped(News { lock_wanted: true, ..Default::default() });
        assert_eq!(showing(start).settle(start, &News { trouble: true, ..lock }), Phase::Locking);
        assert_eq!(showing(start).settle(start, &News { cancelled: true, ..lock }), Phase::Gone);
        assert_eq!(showing(start).settle(start, &News { locked: true, ..lock }), Phase::Gone, "já está bloqueada");
    }

    #[test]
    fn phases_and_endings_survive_the_trip_between_threads() {
        for phase in Phase::ALL {
            assert_eq!(Phase::from_u8(phase as u8), phase);
        }
        assert_eq!(Phase::from_u8(200), Phase::Gone);
        for end in End::ALL {
            assert_eq!(End::from_u8(end as u8), Some(end));
        }
        assert_eq!(End::from_u8(0), None);
    }

    #[test]
    fn the_curtain_closes_and_opens_without_steps() {
        assert_eq!((dim_alpha(Duration::ZERO), dim_alpha(DIM), dim_alpha(DIM * 2)), (0, 255, 255));
        assert_eq!((reveal_alpha(Duration::ZERO), reveal_alpha(REVEAL)), (Some(255), None));
        let dim: Vec<u8> = (0..=100).map(|i| dim_alpha(DIM / 100 * i)).collect();
        assert!(dim.windows(2).all(|w| w[1] >= w[0] && w[1] - w[0] < 6), "{dim:?}");
    }

    #[test]
    fn the_mouse_has_to_really_move() {
        let start = Instant::now();
        let mut desk_bump = Travel::from((100, 100));
        assert!(!desk_bump.moved(start, (102, 101)));
        assert!(!desk_bump.moved(start + MS(20), (100, 100)));
        assert!(!desk_bump.moved(start + MS(30), (100, 100)), "a mesma posição não soma");

        let mut circles = Travel::from((0, 0));
        let round = [(3, 0), (3, 3), (0, 3), (0, 0)];
        let woke = (0..8).find(|&i| circles.moved(start + MS(10 * i), round[i as usize % 4]));
        assert_eq!(woke, Some(3), "12 pixels de caminho, no mesmo lugar");

        let mut sensor = Travel::from((0, 0));
        for i in 0..10_000 {
            assert!(!sensor.moved(start + SECS(i), ((i % 2) as i32, 0)), "tremida de 1 pixel a noite toda");
        }
        assert!(Travel::from((0, 0)).moved(start, (400, 300)));
        assert!(Travel::from((i32::MIN, 0)).moved(start, (i32::MAX, 0)));
    }

    #[test]
    fn input_nobody_heard_wakes_too() {
        let start = Instant::now();
        let mut unheard = Unheard::new(100);
        assert!(!unheard.woke(start, 100, false));
        assert!(!unheard.woke(start, 130, false), "pode ainda estar chegando");
        assert!(unheard.has_doubt());
        assert!(!unheard.woke(start + MS(10), 130, true), "era a tremida do mouse");
        assert!(!unheard.has_doubt());
        assert!(!unheard.woke(start + SECS(1), 900, false));
        assert!(unheard.woke(start + SECS(1) + HEAR_WITHIN, 900, false));
    }

    #[test]
    fn the_key_that_wakes_never_reaches_the_program() {
        let start = Instant::now();
        let space = Press::Key(0x20);
        let mut grip = Grip::default();
        assert!(grip.takes(Event::Down(space), true, start));
        // A janela já saiu e a tecla continua apertada: as repetições ficam aqui.
        for i in 0..10 {
            assert!(grip.takes(Event::Down(space), false, start + MS(500 + 30 * i)));
        }
        assert!(grip.takes(Event::Up(space), false, start + MS(900)));
        assert!(!grip.is_holding(start + MS(901)));
        assert!(!grip.takes(Event::Down(space), false, start + MS(950)), "a seguinte já é da pessoa");
    }

    #[test]
    fn a_shortcut_does_not_leave_half_of_itself_below() {
        let start = Instant::now();
        let (ctrl, s) = (Press::Key(0xA2), Press::Key(0x53));
        let mut grip = Grip::default();
        assert!(grip.takes(Event::Down(ctrl), true, start));
        assert!(grip.takes(Event::Down(s), false, start + MS(80)));
        assert!(!grip.takes(Event::Down(Press::Button(0)), false, start + MS(90)), "o mouse já é livre");
        assert!(grip.takes(Event::Up(ctrl), false, start + MS(200)));
        assert!(!grip.takes(Event::Down(s), false, start + MS(300)));
    }

    #[test]
    fn clicks_wheel_and_stuck_keys() {
        let start = Instant::now();
        let left = Press::Button(0);
        let mut grip = Grip::default();
        assert!(!grip.takes(Event::Up(Press::Key(9)), true, start), "descia antes do protetor");
        assert!(grip.takes(Event::Down(left), true, start));
        assert!(grip.takes(Event::Up(left), false, start + MS(90)), "o fim do clique também não passa");

        let mut wheel = Grip::default();
        assert!(wheel.takes(Event::Wheel, true, start));
        assert!(wheel.takes(Event::Wheel, false, start + MS(200)) && wheel.takes(Event::Wheel, false, start + MS(500)));
        assert!(!wheel.takes(Event::Wheel, false, start + SECS(2)));

        let mut stuck = Grip::default();
        assert!(stuck.takes(Event::Down(left), true, start));
        assert!(!stuck.takes(Event::Down(left), false, start + HOLD_LIMIT), "nunca prende para sempre");
        assert!(!Grip::default().takes(Event::Down(left), false, start), "sem protetor, nada é retido");
    }

    #[test]
    fn a_silent_guard_is_noticed_but_a_nap_is_not() {
        let start = Instant::now();
        let mut pulse = Pulse::new(start);
        assert!((0..100).all(|i| !pulse.is_lost(start + SECS(i), i as u32 + 1)));
        let mut pulse = Pulse::new(start);
        pulse.is_lost(start, 7);
        assert!(!pulse.is_lost(start + SECS(8 * 3600), 7), "o computador dormiu");
        let mut pulse = Pulse::new(start);
        let lost = (0..200).find(|&i| pulse.is_lost(start + MS(100 * i), 0));
        assert_eq!(lost, Some(50), "cinco segundos sem sinal");
    }
}
