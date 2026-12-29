//! Som dos wallpapers: o volume escolhido na janela do Kage e qual dos vídeos da cena o usa.
//!
//! O volume fica fora dos argumentos da cena de propósito: mudá-lo não pode refazer a cena, senão
//! o vídeo reiniciaria a cada toque na barra de volume.

use std::sync::atomic::{AtomicU8, Ordering};

use crate::monitors::Monitor;

/// De 0 (mudo) a 100. Sem configuração (modo de teste), o motor fica mudo.
static VOLUME: AtomicU8 = AtomicU8::new(0);

/// Lê o que a janela do Kage gravou.
pub fn configure(general: &kage_core::General) {
    VOLUME.store(general.volume, Ordering::Relaxed);
}

/// O volume de agora, já como o Media Engine espera (0 a 1).
pub fn level() -> f64 {
    gain(VOLUME.load(Ordering::Relaxed))
}

/// O ouvido percebe o volume em proporção, não em soma: com a conta direta, metade da barra soaria
/// quase como o máximo. O quadrado deixa 50% em -12 dB, perto do controle do próprio Windows.
fn gain(percent: u8) -> f64 {
    let share = f64::from(percent.min(100)) / 100.0;
    share * share
}

/// Qual fonte tem som, entre os vídeos e as páginas da cena e o monitor de cada um: a do monitor
/// principal, ou a do primeiro monitor que mostra um vídeo ou uma página. Fica a mesma até a cena mudar: se o som pulasse para
/// outro monitor a cada janela que cobre este, seria pior que o silêncio.
pub fn speaker<'a>(videos: impl Iterator<Item = (&'a Monitor, usize)>) -> Option<usize> {
    videos.min_by_key(|(monitor, _)| (!monitor.primary, monitor.number)).map(|(_, source)| source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::RECT;

    fn monitor(number: usize, primary: bool) -> Monitor {
        Monitor { number, device_name: String::new(), id: String::new(), rect: RECT::default(), primary }
    }

    #[test]
    fn volume_goes_from_mute_to_full_without_leaving_the_scale() {
        assert_eq!(gain(0), 0.0, "mudo de verdade");
        assert_eq!(gain(100), 1.0);
        assert_eq!(gain(255), 1.0, "config mexido à mão não passa do máximo");
        assert_eq!(gain(50), 0.25);
        assert!((1..=100).all(|p| gain(p) > gain(p - 1)), "cada passo da barra muda alguma coisa");
    }

    #[test]
    fn only_one_video_speaks_and_the_main_screen_comes_first() {
        let (left, main, right) = (monitor(1, false), monitor(2, true), monitor(3, false));
        assert_eq!(speaker([(&left, 0), (&main, 1), (&right, 2)].into_iter()), Some(1));
        // O principal mostra uma imagem, ou nada: fica o de menor número, seja qual for a ordem.
        assert_eq!(speaker([(&right, 2), (&left, 0)].into_iter()), Some(0));
        assert_eq!(speaker([(&right, 2)].into_iter()), Some(2));
        assert_eq!(speaker([(&left, 0), (&main, 0), (&right, 0)].into_iter()), Some(0), "o mesmo vídeo em todos");
        assert_eq!(speaker(std::iter::empty()), None, "só imagens");
    }
}
