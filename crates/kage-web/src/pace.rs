//! Quando olhar a página de novo: até 60 vezes por segundo com ela em movimento e bem menos parada.

use std::time::{Duration, Instant};

/// O limite de 60 quadros por segundo.
const PERIOD: Duration = Duration::from_nanos(1_000_000_000 / 60);
/// Nada mudou desde a última olhada: outra logo em seguida, para não atrasar um vídeo de 60 quadros.
const AGAIN: Duration = Duration::from_millis(4);
/// Sem mudança por este tempo, a página está parada.
const STILL_AFTER: Duration = Duration::from_secs(1);
/// De quanto em quanto tempo olhar uma página parada: um relógio atrasa no máximo isto, e ninguém vê.
const STILL_PERIOD: Duration = Duration::from_millis(100);

#[derive(Clone, Copy)]
pub struct Pace {
    due: Instant,
    changed: Instant,
}

impl Pace {
    pub fn new(now: Instant) -> Self {
        Self { due: now, changed: now }
    }

    /// Quanto falta para a próxima olhada.
    pub fn wait(&self, now: Instant) -> Duration {
        self.due.saturating_duration_since(now)
    }

    pub fn still(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.changed) >= STILL_AFTER
    }

    /// A página mudou, e o quadro foi entregue. Num monitor de 144 Hz os quadros não caem de 16,7 em 16,7 ms:
    /// a conta segue a cadência certa e perdoa parte do período, senão 60 virariam 48.
    pub fn moved(&mut self, now: Instant) {
        self.changed = now;
        self.due = (self.due + PERIOD).max(now + PERIOD / 3);
    }

    /// A página está igual, ou o quadro não pôde ser entregue.
    pub fn same(&mut self, now: Instant) {
        self.due = now + if self.still(now) { STILL_PERIOD } else { AGAIN };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quantos quadros saem em 1 s de uma página que muda a cada quadro do monitor.
    fn delivered(hertz: u32) -> usize {
        let start = Instant::now();
        let mut pace = Pace::new(start);
        (0..hertz)
            .map(|n| start + Duration::from_secs_f64(f64::from(n) / f64::from(hertz)))
            .filter(|&now| {
                let due = pace.wait(now).is_zero();
                if due {
                    pace.moved(now);
                }
                due
            })
            .count()
    }

    #[test]
    fn a_moving_page_reaches_sixty_and_never_passes() {
        assert_eq!(delivered(30), 30);
        assert_eq!(delivered(60), 60);
        for hertz in [75, 100, 120, 144, 164, 165, 240, 360] {
            assert!((58..=61).contains(&delivered(hertz)), "{hertz}: {}", delivered(hertz));
        }
    }

    #[test]
    fn a_page_that_stops_is_looked_at_less_and_wakes_at_once() {
        let start = Instant::now();
        let mut pace = Pace::new(start);
        pace.moved(start);
        pace.same(start + Duration::from_millis(20));
        assert_eq!(pace.wait(start + Duration::from_millis(20)), AGAIN);
        let later = start + STILL_AFTER;
        assert!(pace.still(later));
        pace.same(later);
        assert_eq!(pace.wait(later), STILL_PERIOD);
        // Voltou a mexer depois de muito tempo: sem quadros "atrasados" para compensar.
        let much_later = start + Duration::from_secs(60);
        pace.moved(much_later);
        assert!(!pace.still(much_later) && pace.wait(much_later) == PERIOD / 3);
    }
}
