//! Formato de data e hora do Rainmeter (o `strftime` do C da Microsoft).
//!
//! Os nomes saem em inglês, como no Rainmeter; as skins traduzem com `Substitute`.
//! O sinal `#` tira o zero à esquerda: `%#d` = "5" em vez de "05".

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    pub year: i32,
    /// 1 a 12.
    pub month: u32,
    pub day: u32,
    /// 0 = domingo.
    pub weekday: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// 1 a 366.
    pub day_of_year: u32,
}

impl DateTime {
    /// Dias desde 01/01/1970 (conta de Howard Hinnant, sem fuso).
    pub fn days(year: i32, month: u32, day: u32) -> i64 {
        let y = i64::from(year) - i64::from(month <= 2);
        let era = y.div_euclid(400);
        let of_era = y - era * 400;
        let of_year = (153 * (i64::from(month) + if month > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
        era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
    }

    /// Segundos desde 01/01/1970, no relógio desta data.
    pub fn seconds(&self) -> i64 {
        Self::days(self.year, self.month, self.day) * 86_400
            + i64::from(self.hour * 3600 + self.minute * 60 + self.second)
    }

    /// O contrário de [`DateTime::seconds`].
    pub fn from_seconds(seconds: i64) -> Self {
        let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400) as u32);
        // A mesma conta de Hinnant, ao contrário: eras de 400 anos que começam em 1º de março.
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let of_era = z - era * 146_097;
        let year_of_era = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted = (5 * of_year + 2) / 153;
        let day = (of_year - (153 * shifted + 2) / 5 + 1) as u32;
        let month = if shifted < 10 { shifted + 3 } else { shifted - 9 } as u32;
        let year = (year_of_era + era * 400 + i64::from(month <= 2)) as i32;
        Self {
            year,
            month,
            day,
            weekday: Self::weekday_of(year, month, day),
            hour: rest / 3600,
            minute: rest / 60 % 60,
            second: rest % 60,
            day_of_year: (days - Self::days(year, 1, 1) + 1) as u32,
        }
    }

    /// Dias do mês, de 28 a 31.
    pub fn month_length(year: i32, month: u32) -> u32 {
        let (next_year, next_month) = if month >= 12 { (year + 1, 1) } else { (year, month + 1) };
        (Self::days(next_year, next_month, 1) - Self::days(year, month, 1)) as u32
    }

    /// Dia da semana, 0 = domingo.
    pub fn weekday_of(year: i32, month: u32, day: u32) -> u32 {
        (Self::days(year, month, day) + 4).rem_euclid(7) as u32
    }

    /// Lê `2027-01-31` ou `2027-01-31 18:30`, e também `31/01/2027`. O que não existe não passa.
    pub fn parse(text: &str) -> Option<Self> {
        let (date, time) = text.trim().split_once([' ', 'T']).unwrap_or((text.trim(), ""));
        let parts: Vec<i32> = date.split(['-', '/', '.']).map(|p| p.trim().parse().ok()).collect::<Option<_>>()?;
        let [a, month, b] = parts[..] else { return None };
        let (year, month, day) = if a > 31 { (a, month as u32, b as u32) } else { (b, month as u32, a as u32) };
        if !(1601..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=Self::month_length(year, month)).contains(&day) {
            return None;
        }
        let mut clock = time.split(':').map(|p| p.trim().parse::<u32>().ok());
        let mut next = |max: u32| clock.next().flatten().unwrap_or(0).min(max);
        let (hour, minute, second) = (next(23), next(59), next(59));
        Some(Self {
            year,
            month,
            day,
            weekday: Self::weekday_of(year, month, day),
            hour,
            minute,
            second,
            day_of_year: (Self::days(year, month, day) - Self::days(year, 1, 1) + 1) as u32,
        })
    }
}

const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
    "December",
];

pub fn format(fmt: &str, t: &DateTime) -> String {
    let mut out = String::new();
    let mut chars = fmt.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let no_pad = chars.peek() == Some(&'#');
        if no_pad {
            chars.next();
        }
        let Some(spec) = chars.next() else {
            out.push('%');
            break;
        };
        let num = |v: u32, width: usize| if no_pad { v.to_string() } else { format!("{v:0width$}") };
        let hour12 = if t.hour.is_multiple_of(12) { 12 } else { t.hour % 12 };
        let weekday = WEEKDAYS[(t.weekday % 7) as usize];
        let month = MONTHS[((t.month.clamp(1, 12)) - 1) as usize];
        match spec {
            'a' => out.push_str(&weekday[..3]),
            'A' => out.push_str(weekday),
            'b' | 'h' => out.push_str(&month[..3]),
            'B' => out.push_str(month),
            'd' => out.push_str(&num(t.day, 2)),
            'e' => out.push_str(&format!("{:>2}", t.day)),
            'H' => out.push_str(&num(t.hour, 2)),
            'I' => out.push_str(&num(hour12, 2)),
            'j' => out.push_str(&num(t.day_of_year, 3)),
            'm' => out.push_str(&num(t.month, 2)),
            'M' => out.push_str(&num(t.minute, 2)),
            'p' => out.push_str(if t.hour < 12 { "AM" } else { "PM" }),
            'S' => out.push_str(&num(t.second, 2)),
            'w' => out.push_str(&t.weekday.to_string()),
            'y' => out.push_str(&num((t.year % 100) as u32, 2)),
            'Y' => out.push_str(&t.year.to_string()),
            'x' => out.push_str(&format!("{:02}/{:02}/{:02}", t.month, t.day, t.year % 100)),
            'X' | 'T' => out.push_str(&format!("{:02}:{:02}:{:02}", t.hour, t.minute, t.second)),
            'R' => out.push_str(&format!("{:02}:{:02}", t.hour, t.minute)),
            '%' => out.push('%'),
            other => {
                out.push('%');
                out.push(other);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O momento do print da Mond: sexta, 13 de novembro de 2026, 20:47.
    pub(crate) fn friday_evening() -> DateTime {
        DateTime { year: 2026, month: 11, day: 13, weekday: 5, hour: 20, minute: 47, second: 5, day_of_year: 317 }
    }

    #[test]
    fn mond_formats() {
        let t = friday_evening();
        assert_eq!(format("%H:%M", &t), "20:47");
        assert_eq!(format("%A", &t), "Friday");
        assert_eq!(format("%d  %B,  %Y.", &t), "13  November,  2026.");
        assert_eq!(format("%p", &t), "PM");
    }

    #[test]
    fn hash_flag_removes_leading_zeros() {
        let t = DateTime { day: 5, hour: 7, month: 3, ..friday_evening() };
        assert_eq!(format("%d/%m %H", &t), "05/03 07");
        assert_eq!(format("%#d/%#m %#H", &t), "5/3 7");
        assert_eq!(format("%I %#I", &t), "07 7");
    }

    #[test]
    fn calendar_math() {
        assert_eq!(DateTime::days(1970, 1, 1), 0);
        assert_eq!(DateTime::weekday_of(2026, 11, 13), 5, "sexta");
        assert_eq!(DateTime::from_seconds(friday_evening().seconds()), friday_evening());
        for seconds in [0, 951_782_400, 1_709_164_800, 1_798_761_599, -1] {
            assert_eq!(DateTime::from_seconds(seconds).seconds(), seconds);
        }
        assert_eq!((DateTime::month_length(2028, 2), DateTime::month_length(2026, 12)), (29, 31));
        assert_eq!(friday_evening().seconds() - DateTime::parse("2026-11-13").unwrap().seconds(), 20 * 3600 + 47 * 60 + 5);
    }

    #[test]
    fn dates_are_read_in_both_orders() {
        let new_year = DateTime::parse("2027-01-01 18:30").unwrap();
        assert_eq!((new_year.day, new_year.hour, new_year.minute, new_year.day_of_year), (1, 18, 30, 1));
        assert_eq!(DateTime::parse("31/12/2026").unwrap().day_of_year, 365);
        for wrong in ["", "amanhã", "2026-13-01", "30/02/2026", "12/2026"] {
            assert_eq!(DateTime::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn midnight_and_noon_in_12h() {
        let midnight = DateTime { hour: 0, ..friday_evening() };
        let noon = DateTime { hour: 12, ..friday_evening() };
        assert_eq!(format("%I %p", &midnight), "12 AM");
        assert_eq!(format("%I %p", &noon), "12 PM");
    }
}
