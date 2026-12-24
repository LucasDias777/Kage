//! Carrossel: troca os wallpapers da tela sozinho, no tempo escolhido.
//!
//! A troca é uma mudança comum no `config.json` (a janela do Kage vê o wallpaper novo) seguida de
//! um pedido de recarga. A hora dela fica gravada, para o tempo continuar contando depois de o
//! computador reiniciar. Com todos os monitores cobertos (jogo, janela maximizada, tela bloqueada)
//! ou os wallpapers pausados na bandeja, ela espera: trocar o que ninguém vê só gastaria.

use std::cell::Cell;
use std::time::{Duration, Instant};

use crate::{monitors, tray};

/// Depois de um wallpaper que não abriu, quanto esperar para passar ao próximo.
const AFTER_ERROR: Duration = Duration::from_secs(3);
/// Maior espera de uma vez: o relógio do computador pode ser acertado no meio.
const LONGEST_WAIT: Duration = Duration::from_secs(600);

#[derive(Clone, Copy)]
struct Clock {
    enabled: bool,
    every: u64,
    changed_at: u64,
    /// Troca adiantada por um erro.
    skip_at: Option<Instant>,
}

thread_local! {
    static CLOCK: Cell<Clock> = const { Cell::new(Clock { enabled: false, every: 0, changed_at: 0, skip_at: None }) };
}

/// Lê o que a janela do Kage gravou.
pub fn configure(c: &kage_core::Carousel) {
    // Um relógio atrasado, ou um carrossel que nunca trocou, começa a contar agora.
    let now = kage_core::unix_now();
    let changed_at = if c.changed_at == 0 || c.changed_at > now { now } else { c.changed_at };
    CLOCK.set(Clock { enabled: c.enabled, every: c.every_secs.max(5), changed_at, skip_at: None });
}

/// Quanto falta para a próxima troca, com `now` em segundos desde 1970.
fn remaining(clock: &Clock, now: u64) -> Duration {
    Duration::from_secs((clock.changed_at + clock.every).saturating_sub(now).min(clock.every))
}

/// Quando acordar para a próxima troca. Nada a fazer enquanto ninguém vê a tela: quando ela
/// aparecer, o motor acorda de qualquer jeito.
pub fn next_wake(now: Instant, visible: bool) -> Option<Instant> {
    let clock = CLOCK.get();
    if !clock.enabled || !visible {
        return None;
    }
    let due = now + remaining(&clock, kage_core::unix_now()).min(LONGEST_WAIT);
    Some(clock.skip_at.map_or(due, |skip| due.min(skip)))
}

/// Troca se já deu a hora.
pub fn poll(visible: bool) {
    let clock = CLOCK.get();
    if !clock.enabled || !visible {
        return;
    }
    let skipping = clock.skip_at.is_some_and(|at| Instant::now() >= at);
    if skipping || remaining(&clock, kage_core::unix_now()).is_zero() {
        advance("Carrossel: próximo wallpaper");
    }
}

/// O wallpaper da vez não abriu: passa adiante logo, sem deixar a tela vazia o tempo todo dele.
pub fn skip_soon() {
    let mut clock = CLOCK.get();
    clock.skip_at = Some(Instant::now() + AFTER_ERROR);
    CLOCK.set(clock);
}

/// Troca agora pelos próximos.
pub fn advance(message: &str) {
    let monitors = monitors::enumerate();
    let pairs = monitors::id_pairs(&monitors);
    let devices: Vec<String> = monitors.into_iter().map(|m| m.id).collect();
    let now = kage_core::unix_now();
    // Marca aqui também: se não houver outro wallpaper ou a gravação falhar, não insiste sem parar.
    let mut clock = CLOCK.get();
    (clock.changed_at, clock.skip_at) = (now, None);
    CLOCK.set(clock);
    tray::edit_config(message, |c| {
        c.adopt_monitor_ids(&pairs);
        c.next_in_carousel(&devices, tray::seed(), now, |w| w.path.is_file())
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_the_time_even_across_a_restart() {
        let clock = |changed_at| Clock { enabled: true, every: 600, changed_at, skip_at: None };
        assert_eq!(remaining(&clock(1000), 1000), Duration::from_secs(600));
        assert_eq!(remaining(&clock(1000), 1450), Duration::from_secs(150));
        assert!(remaining(&clock(1000), 9000).is_zero(), "o computador ficou desligado: troca ao voltar");
        assert_eq!(remaining(&clock(5000), 1000), Duration::from_secs(600), "relógio atrasado não trava a troca");
    }

    #[test]
    fn waits_while_nobody_is_looking() {
        let now = Instant::now();
        configure(&kage_core::Carousel { enabled: true, every_secs: 60, changed_at: kage_core::unix_now(), ..Default::default() });
        assert!(next_wake(now, false).is_none());
        let wake = next_wake(now, true).unwrap().duration_since(now);
        assert!(wake > Duration::from_secs(57) && wake <= Duration::from_secs(60), "{wake:?}");
        skip_soon();
        assert!(next_wake(now, true).unwrap().duration_since(now) < Duration::from_secs(4));
        configure(&kage_core::Carousel::default());
        assert!(next_wake(now, true).is_none(), "desligado");
    }
}
