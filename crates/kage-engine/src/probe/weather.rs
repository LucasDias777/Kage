//! Clima pelo Open-Meteo (gratuito, sem conta nem chave; dados sob CC BY 4.0). Só sai daqui o nome da
//! cidade que o usuário escreveu na skin; sem cidade, nada é pedido à internet.

use std::time::{Duration, Instant};

use kage_skins::{DateTime, Forecast, Weather, WeatherState};
use serde_json::Value;

const EVERY: Duration = Duration::from_secs(20 * 60);
const RETRY: Duration = Duration::from_secs(60);

pub struct Reader {
    place: String,
    language: String,
    found: Option<(f64, f64, String)>,
    last: Weather,
    next: Instant,
}

impl Reader {
    pub fn new(place: &str, language: &str) -> Self {
        Self {
            place: place.trim().to_string(),
            language: language.to_string(),
            found: None,
            last: Weather { state: WeatherState::Loading, ..Default::default() },
            next: Instant::now(),
        }
    }

    /// O clima de agora; só vai à internet a cada 20 minutos, ou em 1 minuto depois de falhar.
    pub fn read(&mut self) -> Weather {
        if Instant::now() >= self.next {
            match self.ask() {
                Some(weather) => (self.last, self.next) = (weather, Instant::now() + EVERY),
                None => {
                    // Sem internet, o que já estava na tela continua valendo.
                    if self.last.state != WeatherState::Ready {
                        self.last.state = WeatherState::Failed;
                    }
                    self.next = Instant::now() + RETRY;
                }
            }
        }
        self.last.clone()
    }

    fn ask(&mut self) -> Option<Weather> {
        if self.found.is_none() {
            let (name, region) = self.place.split_once(',').unwrap_or((&self.place, ""));
            let url = format!(
                "/v1/search?name={}&count=10&language={}&format=json",
                encode(name.trim()),
                encode(&self.language)
            );
            self.found = pick(&json("geocoding-api.open-meteo.com", &url)?, region);
        }
        let (latitude, longitude, name) = self.found.clone()?;
        let url = format!(
            "/v1/forecast?latitude={latitude}&longitude={longitude}\
             &current=temperature_2m,apparent_temperature,relative_humidity_2m,is_day,weather_code,wind_speed_10m\
             &daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max&forecast_days=5&timezone=auto"
        );
        parse(&json("api.open-meteo.com", &url)?, name)
    }
}

fn json(host: &str, path: &str) -> Option<Value> {
    serde_json::from_str(&super::net::get_text(host, path)?).ok()
}

/// Texto dentro de um endereço da internet.
pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A cidade da busca. Com "Umuarama, PR", a do estado ou país pedido; sem isso, a primeira (o
/// Open-Meteo manda as maiores na frente).
fn pick(answer: &Value, region: &str) -> Option<(f64, f64, String)> {
    let list = answer["results"].as_array()?;
    let wanted = region.trim().to_lowercase();
    let fits = |city: &&Value| {
        ["admin1", "country", "country_code"].iter().filter_map(|k| city[k].as_str()).any(|text| {
            let text = text.to_lowercase();
            // "PR" serve para "Paraná": as letras aparecem nessa ordem, começando pela primeira.
            let mut letters = text.chars();
            text.starts_with(&wanted)
                || (wanted.chars().count() == 2 && text.chars().next() == wanted.chars().next() && wanted.chars().all(|c| letters.any(|l| l == c)))
        })
    };
    let city = list.iter().find(|c| !wanted.is_empty() && fits(c)).or(list.first())?;
    Some((city["latitude"].as_f64()?, city["longitude"].as_f64()?, city["name"].as_str()?.to_string()))
}

fn parse(answer: &Value, place: String) -> Option<Weather> {
    let now = &answer["current"];
    let number = |key: &str| now[key].as_f64();
    let daily = &answer["daily"];
    let days = daily["time"]
        .as_array()?
        .iter()
        .enumerate()
        .filter_map(|(i, day)| {
            let at = |key: &str| daily[key][i].as_f64();
            Some(Forecast {
                code: at("weather_code")? as i32,
                max: at("temperature_2m_max")?,
                min: at("temperature_2m_min")?,
                rain: at("precipitation_probability_max").unwrap_or(0.0),
                weekday: DateTime::parse(day.as_str()?)?.weekday,
            })
        })
        .collect();
    Some(Weather {
        state: WeatherState::Ready,
        place,
        code: number("weather_code")? as i32,
        day: number("is_day") != Some(0.0),
        temperature: number("temperature_2m")?,
        feels: number("apparent_temperature").unwrap_or_default(),
        humidity: number("relative_humidity_2m").unwrap_or_default(),
        wind: number("wind_speed_10m").unwrap_or_default(),
        days,
    })
}

/// O Open-Meteo responde em graus Celsius e km/h.
pub fn in_fahrenheit(mut w: Weather) -> Weather {
    let f = |c: f64| c * 1.8 + 32.0;
    (w.temperature, w.feels, w.wind) = (f(w.temperature), f(w.feels), w.wind * 0.621_371);
    for day in &mut w.days {
        (day.max, day.min) = (f(day.max), f(day.min));
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_answer_of_the_service() {
        let answer = serde_json::json!({
            "current": {"temperature_2m": 23.4, "apparent_temperature": 24.9, "relative_humidity_2m": 61, "is_day": 0,
                        "weather_code": 61, "wind_speed_10m": 10.0},
            "daily": {"time": ["2026-12-27", "2026-12-28"], "weather_code": [61, 0], "temperature_2m_max": [27.1, 30.0],
                      "temperature_2m_min": [18.0, 19.2], "precipitation_probability_max": [80, null]}
        });
        let w = parse(&answer, "Umuarama".into()).unwrap();
        assert_eq!((w.state, w.day, w.code, w.days.len()), (WeatherState::Ready, false, 61, 2));
        assert_eq!((w.days[0].weekday, w.days[1].weekday, w.days[1].rain), (0, 1, 0.0), "domingo e segunda");
        let f = in_fahrenheit(w);
        assert_eq!((f.days[1].max, f.wind.round()), (86.0, 6.0));
        assert!(parse(&serde_json::json!({"error": true}), String::new()).is_none());
    }

    #[test]
    fn the_region_after_the_comma_chooses_the_city() {
        let city = |name: &str, state: &str, country: &str, latitude: f64| {
            serde_json::json!({"name": name, "admin1": state, "country": country, "country_code": "XX", "latitude": latitude, "longitude": 1.0})
        };
        let answer = serde_json::json!({"results": [
            city("Santa Maria", "Rio Grande do Sul", "Brasil", 1.0),
            city("Santa Maria", "Paraná", "Brasil", 2.0),
            city("Santa Maria", "California", "Estados Unidos", 3.0),
        ]});
        let at = |region: &str| pick(&answer, region).unwrap().0;
        assert_eq!([at(""), at(" PR"), at("paran"), at("Estados Unidos"), at("Marte")], [1.0, 2.0, 2.0, 3.0, 1.0]);
        assert!(pick(&serde_json::json!({}), "").is_none(), "cidade que não existe");
        assert_eq!(encode("São Paulo"), "S%C3%A3o%20Paulo");
    }

    #[test]
    #[ignore = "vai à internet"]
    fn asks_the_real_service() {
        let w = Reader::new("Curitiba, PR", "pt").read();
        assert_eq!((w.state, w.place.as_str(), w.days.len()), (WeatherState::Ready, "Curitiba", 5));
    }
}
