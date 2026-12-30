//! O carrossel na janela: os tempos da lista e o resumo que aparece nas telas.

use kage_core::{Carousel, t, tf};

/// Tempos oferecidos, parecidos com os da apresentação de slides do Windows.
pub const TIMES: [(u64, &str); 10] = [
    (60, "1 minuto"),
    (5 * 60, "5 minutos"),
    (10 * 60, "10 minutos"),
    (15 * 60, "15 minutos"),
    (30 * 60, "30 minutos"),
    (3600, "1 hora"),
    (2 * 3600, "2 horas"),
    (6 * 3600, "6 horas"),
    (12 * 3600, "12 horas"),
    (24 * 3600, "1 dia"),
];

/// Quantos wallpapers aparecem nos exemplos dos dois modos.
pub const EXAMPLE: usize = 5;

/// Posição na lista do tempo gravado; um valor escrito à mão no arquivo cai no mais próximo.
pub fn time_index(secs: u64) -> usize {
    (0..TIMES.len()).min_by_key(|&i| TIMES[i].0.abs_diff(secs)).unwrap_or(0)
}

/// O tempo da posição na lista, no idioma da tela.
pub fn time_label(index: usize) -> &'static str {
    t(TIMES[index].1)
}

pub fn note(c: &Carousel) -> String {
    match c.enabled {
        true => tf("A cada {}", &[&time_label(time_index(c.every_secs))]),
        false => t("Desligado").into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_time_finds_itself_and_the_default_is_on_the_list() {
        for (i, (secs, _)) in TIMES.iter().enumerate() {
            assert_eq!(time_index(*secs), i);
        }
        assert_eq!(time_index(0), 0);
        assert_eq!(time_index(u64::MAX), 9);
        assert!(TIMES.iter().all(|(_, label)| kage_core::has_translation(label)));
        assert!(TIMES.iter().any(|(secs, _)| *secs == Carousel::default().every_secs));
        assert_eq!(note(&Carousel { enabled: true, ..Default::default() }), "A cada 10 minutos");
        assert_eq!(note(&Carousel::default()), "Desligado");
    }
}
