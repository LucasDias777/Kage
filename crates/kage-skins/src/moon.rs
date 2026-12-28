//! Fase da Lua pela conta de Meeus com os termos maiores: erra menos de uma hora, de sobra para
//! desenhar.

use crate::strftime::DateTime;

/// Duração média de uma lunação, em dias.
pub const LUNATION: f64 = 29.530_588_67;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moon {
    /// 0 nova, 0,25 crescente, 0,5 cheia, 0,75 minguante.
    pub phase: f64,
    /// Parte iluminada, de 0 a 1.
    pub light: f64,
}

/// A Lua no instante dado (a hora local serve: o fuso muda a fase em centésimos).
pub fn at(now: &DateTime) -> Moon {
    let julian = now.seconds() as f64 / 86_400.0 + 2_440_587.5;
    let t = (julian - 2_451_545.0) / 36_525.0;
    let rad = |degrees: f64| degrees.rem_euclid(360.0).to_radians();
    let elongation = 297.850_192_1 + 445_267.111_403_4 * t;
    let (d, sun, moon) = (rad(elongation), rad(357.529_109_2 + 35_999.050_290_9 * t), rad(134.963_396_4 + 477_198.867_505_5 * t));
    let apart = elongation + 6.289 * moon.sin() - 2.100 * sun.sin()
        + 1.274 * (2.0 * d - moon).sin()
        + 0.658 * (2.0 * d).sin()
        + 0.214 * (2.0 * moon).sin()
        + 0.110 * d.sin();
    let apart = apart.rem_euclid(360.0);
    Moon { phase: apart / 360.0, light: (1.0 - apart.to_radians().cos()) / 2.0 }
}

/// 0 nova, 1 crescente fina, 2 quarto crescente, 3 gibosa crescente, 4 cheia, 5 gibosa minguante,
/// 6 quarto minguante, 7 minguante fina.
pub fn index(phase: f64) -> usize {
    ((phase * 8.0 + 0.5).floor() as usize) % 8
}

/// Dias até a próxima lua com a fase dada (0,5 = cheia).
pub fn days_until(now: f64, wanted: f64) -> f64 {
    (wanted - now).rem_euclid(1.0) * LUNATION
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(text: &str) -> Moon {
        at(&DateTime::parse(text).unwrap())
    }

    #[test]
    fn known_moons() {
        // Horas em UTC do almanaque: nova em 06/01/2000 18:14, cheia em 21/01/2000 04:40 (eclipse).
        let new = on("2000-01-06 18:14").phase;
        assert!(!(0.005..=0.995).contains(&new), "{new}");
        assert!((on("2000-01-21 04:40").phase - 0.5).abs() < 0.005);
        // Eclipse solar de 08/04/2024 (nova às 18:21) e lua cheia de 27/12/2023 00:33.
        assert!(on("2024-04-08 18:21").light < 0.001);
        assert!(on("2023-12-27 00:33").light > 0.999);
    }

    #[test]
    fn names_and_countdown() {
        assert_eq!([0.0, 0.12, 0.25, 0.5, 0.75, 0.97].map(index), [0, 1, 2, 4, 6, 0]);
        assert!((days_until(0.25, 0.5) - LUNATION / 4.0).abs() < 1e-9);
        assert!((days_until(0.75, 0.5) - LUNATION * 0.75).abs() < 1e-9, "a cheia já passou: vai para a próxima");
    }
}
