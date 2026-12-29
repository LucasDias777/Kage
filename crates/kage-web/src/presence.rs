//! O monitor pode apagar com a página tocando.
//!
//! Enquanto um vídeo anda numa página à vista, o Chromium pede ao Windows para manter a tela acesa. Não há opção
//! dele que desligue isso, e o Windows não deixa outro processo retirar o pedido. Num wallpaper, o monitor nunca
//! apagaria. A saída: passado o tempo em que o Windows apagaria a tela, a página congela. O pedido cai na hora, o
//! Windows segue o caminho dele, e ela volta a andar quando alguém mexe no computador.
//!
//! Com som é diferente: alguém pode estar ouvindo, e a tela fica acesa como em qualquer vídeo.

use std::time::{Duration, Instant};

use windows::Win32::System::Power::{
    CallNtPowerInformation, ES_DISPLAY_REQUIRED, SYSTEM_POWER_POLICY, SystemExecutionState, SystemPowerPolicyCurrent,
};
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows::Win32::UI::WindowsAndMessaging::{
    SPI_GETSCREENSAVEACTIVE, SPI_GETSCREENSAVETIMEOUT, SYSTEM_PARAMETERS_INFO_ACTION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SystemParametersInfoW,
};

/// Com a página congelada, de quanto em quanto tempo ver se alguém voltou.
const WATCH: Duration = Duration::from_millis(250);
/// Congelada a página, quanto esperar para ver se ainda pedem a tela acesa. Uma página pesada demora a parar, e
/// outra página do Kage pode congelar logo em seguida.
const SETTLED: Duration = Duration::from_secs(2);
/// Outro programa quer a tela acesa (um filme): a página volta a andar e só depois disto tenta de novo.
const OTHERS: Duration = Duration::from_secs(300);
/// Sem ninguém longe, a conta é refeita ao menos neste intervalo: o tempo do Windows pode mudar.
const RARELY: Duration = Duration::from_secs(60);

/// O que o Windows diz agora.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    /// Há quanto tempo ninguém mexe no computador.
    pub idle: Duration,
    /// Depois de quanto tempo a tela apagaria; `None`, nunca.
    pub dark_after: Option<Duration>,
    /// Algum programa pede a tela acesa.
    pub wanted: bool,
}

impl Room {
    pub fn now() -> Self {
        #[cfg(debug_assertions)]
        if let Some(room) = Self::pretend() {
            return room;
        }
        Self { idle: idle(), dark_after: dark_after(), wanted: display_is_wanted() }
    }

    /// Para o `examples/motor.rs`, que não pode deixar o PC parado de verdade: ninguém mexe desde o começo do
    /// processo, a tela apagaria em `a` segundos e alguém volta em `b`.
    #[cfg(debug_assertions)]
    fn pretend() -> Option<Self> {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        let start = *START.get_or_init(Instant::now);
        let (a, b) = std::env::var("KAGE_WEB_AWAY_TEST").ok()?.split_once('-').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))?;
        let passed = start.elapsed();
        let idle = passed.checked_sub(Duration::from_secs(b)).unwrap_or(passed);
        Some(Self { idle, dark_after: Some(Duration::from_secs(a)), wanted: display_is_wanted() })
    }
}

/// Decide quando a página congela para a tela poder apagar.
pub struct Presence {
    /// Desde quando está congelada.
    away: Option<Instant>,
    /// Até quando não tentar de novo.
    not_before: Option<Instant>,
    pub next: Instant,
}

impl Presence {
    pub fn new(now: Instant) -> Self {
        Self { away: None, not_before: None, next: now }
    }

    pub fn is_away(&self) -> bool {
        self.away.is_some()
    }

    /// `silent`: a página está sem som.
    pub fn check(&mut self, now: Instant, room: Room, silent: bool) {
        let gone = room.dark_after.is_some_and(|after| room.idle >= after);
        if !gone {
            // Alguém voltou, e a história recomeça.
            (self.away, self.not_before) = (None, None);
            let left = room.dark_after.map_or(RARELY, |after| after - room.idle);
            self.next = now + left.clamp(Duration::from_secs(1), RARELY);
            return;
        }
        match self.away {
            Some(since) if room.wanted && now >= since + SETTLED => (self.away, self.not_before) = (None, Some(now + OTHERS)),
            Some(_) => {}
            // Sem ninguém pedindo a tela, o Windows a apaga sem ajuda.
            None if silent && room.wanted && self.not_before.is_none_or(|at| now >= at) => self.away = Some(now),
            None => {}
        }
        self.next = now + if self.is_away() { WATCH } else { Duration::from_secs(1) };
    }
}

fn idle() -> Duration {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let known = unsafe { GetLastInputInfo(&mut info) }.as_bool();
    // O contador do Windows dá a volta a cada 49 dias; a subtração, não.
    Duration::from_millis(if known { u64::from(unsafe { GetTickCount() }.wrapping_sub(info.dwTime)) } else { 0 })
}

/// O que vier antes: o monitor apagar ou o protetor de tela do Windows, que o mesmo pedido também segura.
fn dark_after() -> Option<Duration> {
    let mut policy = SYSTEM_POWER_POLICY::default();
    let size = size_of_val(&policy) as u32;
    let read = unsafe { CallNtPowerInformation(SystemPowerPolicyCurrent, None, 0, Some((&raw mut policy).cast()), size) };
    let monitor = if read.is_ok() { policy.VideoTimeout } else { 0 };
    let saver = if setting(SPI_GETSCREENSAVEACTIVE) != 0 { setting(SPI_GETSCREENSAVETIMEOUT) } else { 0 };
    [monitor, saver].into_iter().filter(|&secs| secs > 0).min().map(|secs| Duration::from_secs(secs.into()))
}

fn setting(which: SYSTEM_PARAMETERS_INFO_ACTION) -> u32 {
    let mut value = 0u32;
    let read = unsafe { SystemParametersInfoW(which, 0, Some((&raw mut value).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    if read.is_ok() { value } else { 0 }
}

/// O Windows junta aqui os pedidos de todos os programas.
fn display_is_wanted() -> bool {
    let mut state = 0u32;
    let asked = unsafe { CallNtPowerInformation(SystemExecutionState, None, 0, Some((&raw mut state).cast()), 4) };
    asked.is_ok() && state & ES_DISPLAY_REQUIRED.0 != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: Duration = Duration::from_secs(600);

    fn room(idle: u64, wanted: bool) -> Room {
        Room { idle: Duration::from_secs(idle), dark_after: Some(LIMIT), wanted }
    }

    #[test]
    fn a_silent_video_freezes_only_when_the_screen_would_go_dark() {
        let start = Instant::now();
        let mut presence = Presence::new(start);
        presence.check(start, room(599, true), true);
        assert!(!presence.is_away() && presence.next == start + Duration::from_secs(1));
        presence.check(start, room(600, true), true);
        assert!(presence.is_away());
        // O pedido era só da página: segue congelada até alguém voltar.
        presence.check(start + SETTLED, room(601, false), true);
        presence.check(start + SETTLED * 100, room(700, false), true);
        assert!(presence.is_away());
        presence.check(start + SETTLED * 101, room(0, false), true);
        assert!(!presence.is_away());
    }

    #[test]
    fn a_movie_in_another_program_leaves_the_page_alone() {
        let start = Instant::now();
        let mut presence = Presence::new(start);
        presence.check(start, room(600, true), true);
        // Logo depois de congelar, o pedido da própria página ainda pode estar caindo.
        presence.check(start + SETTLED / 2, room(600, true), true);
        assert!(presence.is_away());
        presence.check(start + SETTLED, room(600, true), true);
        presence.check(start + SETTLED + OTHERS / 2, room(750, true), true);
        assert!(!presence.is_away());
        presence.check(start + SETTLED + OTHERS, room(900, true), true);
        assert!(presence.is_away());
    }

    #[test]
    fn nothing_freezes_with_sound_without_a_video_or_with_the_screen_always_on() {
        let start = Instant::now();
        for (room, silent) in [(room(900, true), false), (room(900, false), true), (Room { dark_after: None, ..room(900, true) }, true)] {
            let mut presence = Presence::new(start);
            presence.check(start, room, silent);
            assert!(!presence.is_away(), "{room:?}");
        }
    }

    #[test]
    fn windows_answers() {
        assert!(idle() < Duration::from_secs(50 * 24 * 3600));
        assert!(dark_after().is_none_or(|after| after >= Duration::from_secs(1)));
    }
}
