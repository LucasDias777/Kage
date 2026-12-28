//! O que as skins do Kage leem do Windows e que demora ou mora longe: placa de vídeo, som, programas,
//! ping, clima e Lixeira.
//!
//! O motor toca o vídeo na mesma thread em que atualiza as skins, então nada aqui pode segurar essa
//! thread. Cada leitura roda numa thread própria ([`Sampler`]), que só existe enquanto alguma skin
//! pergunta: sem skin na tela, não há custo.

pub mod audio;
pub mod computer;
pub mod graphics;
pub mod net;
pub mod processes;
pub mod weather;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Sem ninguém perguntando por este tempo, a leitura para.
const IDLE: Duration = Duration::from_secs(8);

struct Shared<T> {
    value: Mutex<Option<T>>,
    asked: Mutex<Instant>,
    running: AtomicBool,
}

/// Um valor lido de tempos em tempos por uma thread própria. `get` devolve o último na hora.
pub struct Sampler<T> {
    shared: Arc<Shared<T>>,
    every: Duration,
}

/// Uma thread que morreu com a trava na mão não derruba as skins: vale o último valor.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

impl<T: Clone + Send + 'static> Sampler<T> {
    pub fn new(every: Duration) -> Self {
        Self {
            shared: Arc::new(Shared { value: Mutex::new(None), asked: Mutex::new(Instant::now()), running: AtomicBool::new(false) }),
            every,
        }
    }

    /// O último valor lido. `start` roda na thread nova e devolve a função que lê.
    pub fn get<R: FnMut() -> T>(&self, start: impl FnOnce() -> R + Send + 'static) -> Option<T> {
        *lock(&self.shared.asked) = Instant::now();
        if !self.shared.running.swap(true, Ordering::SeqCst) {
            let (shared, every) = (self.shared.clone(), self.every);
            std::thread::spawn(move || {
                let mut read = start();
                loop {
                    let value = read();
                    *lock(&shared.value) = Some(value);
                    let next = Instant::now() + every;
                    while Instant::now() < next {
                        std::thread::sleep(every.min(Duration::from_millis(250)));
                        if lock(&shared.asked).elapsed() > IDLE {
                            shared.running.store(false, Ordering::SeqCst);
                            return;
                        }
                    }
                }
            });
        }
        lock(&self.shared.value).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampler_reads_in_the_background_and_answers_at_once() {
        let sampler = Sampler::new(Duration::from_millis(10));
        let start = || {
            let mut n = 0;
            move || {
                n += 1;
                n
            }
        };
        assert_eq!(sampler.get(start), None, "a primeira pergunta não espera");
        std::thread::sleep(Duration::from_millis(120));
        let first = sampler.get(start).unwrap();
        std::thread::sleep(Duration::from_millis(120));
        assert!(first >= 1 && sampler.get(start).unwrap() > first, "a mesma thread continua contando");
    }
}
