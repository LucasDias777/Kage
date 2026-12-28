//! Valores do sistema para as medidas CPU, PhysicalMemory, SwapMemory, FreeDiskSpace, Net* e a
//! música tocando. Quem lê o Windows é o motor; aqui fica só a interface e o formato de número
//! do Rainmeter.

use std::path::PathBuf;

use crate::strftime::DateTime;

/// O que está tocando agora (os plugins NowPlaying e WebNowPlaying do Rainmeter).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlaying {
    pub artist: String,
    pub title: String,
    pub album: String,
    /// Posição e duração em segundos.
    pub position: f64,
    pub duration: f64,
    /// 0 parado, 1 tocando, 2 pausado (o STATE do NowPlaying).
    pub state: u8,
    /// Capa num arquivo, quando o player manda uma.
    pub cover: Option<PathBuf>,
}

/// Placa de vídeo mais usada.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gpu {
    pub name: String,
    /// 0 a 100.
    pub usage: f64,
    /// Memória de vídeo em bytes.
    pub memory_used: f64,
    pub memory_total: f64,
    /// Graus Celsius, quando o driver conta.
    pub temperature: Option<f64>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Battery {
    /// 0 a 100.
    pub percent: f64,
    pub plugged: bool,
    pub charging: bool,
    /// Quanto ainda dura, em segundos, quando o Windows sabe.
    pub seconds_left: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Volume {
    /// 0 a 100.
    pub level: f64,
    pub muted: bool,
    pub device: String,
}

/// Disco fixo ou removível com mídia.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drive {
    /// "C:".
    pub letter: String,
    pub label: String,
}

/// Um programa aberto (os processos do mesmo programa somados).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Process {
    pub name: String,
    /// Percentual do processador inteiro.
    pub cpu: f64,
    /// Bytes.
    pub memory: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WeatherState {
    /// Nenhuma cidade escolhida.
    #[default]
    NoPlace = 0,
    Loading = 1,
    Ready = 2,
    /// Cidade não encontrada ou sem internet.
    Failed = 3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Forecast {
    /// Código da OMM (WMO 4677), como o Open-Meteo manda.
    pub code: i32,
    pub max: f64,
    pub min: f64,
    /// Chance de chuva, em percentual.
    pub rain: f64,
    /// 0 = domingo.
    pub weekday: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Weather {
    pub state: WeatherState,
    pub place: String,
    pub code: i32,
    pub day: bool,
    pub temperature: f64,
    pub feels: f64,
    pub humidity: f64,
    pub wind: f64,
    /// Hoje em primeiro.
    pub days: Vec<Forecast>,
}

/// Textos do computador (o plugin SysInfo do Rainmeter, no que o Kage usa).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Info {
    UserName,
    ComputerName,
    IpAddress,
    CpuName,
    Cores,
}

pub trait SystemProbe {
    /// Música tocando no Windows; `None` quando nada toca (ou não há quem leia).
    fn now_playing(&self) -> Option<NowPlaying> {
        None
    }
    /// Uso total do processador, 0 a 100.
    fn cpu_percent(&self) -> f64;
    /// Memória física (usada, total) em bytes.
    fn memory(&self) -> (f64, f64);
    /// Memória comprometida, RAM mais arquivo de paginação (usada, total) em bytes.
    fn swap(&self) -> (f64, f64);
    /// Disco (livre, total) em bytes. `drive` no formato do Rainmeter: "C:".
    fn disk(&self, drive: &str) -> Option<(f64, f64)>;
    /// Rede (entrada, saída) em bytes por segundo, somando as interfaces físicas.
    fn network(&self) -> (f64, f64);

    // O resto é das skins do Kage: quem não sabe ler devolve "não tem".

    /// Uso de um núcleo, a partir do 1.
    fn cpu_core(&self, _core: usize) -> f64 {
        0.0
    }
    fn gpu(&self) -> Option<Gpu> {
        None
    }
    /// `None` em computador sem bateria.
    fn battery(&self) -> Option<Battery> {
        None
    }
    fn volume(&self) -> Option<Volume> {
        None
    }
    /// Lixeira: quantidade de itens e bytes.
    fn recycle_bin(&self) -> (f64, f64) {
        (0.0, 0.0)
    }
    /// Segundos desde que o Windows ligou.
    fn uptime(&self) -> f64 {
        0.0
    }
    fn drives(&self) -> Vec<Drive> {
        Vec::new()
    }
    /// O som que está saindo, em `count` faixas do grave ao agudo, cada uma de 0 a 1.
    fn audio(&self, count: usize) -> Vec<f32> {
        vec![0.0; count]
    }
    /// Milissegundos até o endereço; `None` sem resposta.
    fn ping(&self, _address: &str) -> Option<f64> {
        None
    }
    /// Programas que mais pesam, do maior para o menor.
    fn processes(&self, _by_cpu: bool) -> Vec<Process> {
        Vec::new()
    }
    fn weather(&self, _place: &str, _fahrenheit: bool) -> Weather {
        Weather::default()
    }
    /// A hora em outro fuso, pelo nome do Windows ("Tokyo Standard Time").
    fn time_in(&self, _zone: &str) -> Option<DateTime> {
        None
    }
    fn info(&self, _what: Info) -> String {
        String::new()
    }
    /// Segundos num relógio que só anda para a frente, para cronômetros.
    fn clock(&self) -> f64 {
        0.0
    }
}

/// Sem sistema: tudo zero (testes e conferência de skin sem medir nada).
pub struct NoSystem;

impl SystemProbe for NoSystem {
    fn cpu_percent(&self) -> f64 {
        0.0
    }
    fn memory(&self) -> (f64, f64) {
        (0.0, 0.0)
    }
    fn swap(&self) -> (f64, f64) {
        (0.0, 0.0)
    }
    fn disk(&self, _drive: &str) -> Option<(f64, f64)> {
        None
    }
    fn network(&self) -> (f64, f64) {
        (0.0, 0.0)
    }
}

/// Números de exemplo para o card da skin na janela do Kage: sem música tocando, sem bateria ou
/// sem cidade escolhida, a skin sairia vazia. `cover` é a capa de exemplo do pacote.
#[derive(Default)]
pub struct Demo {
    pub cover: Option<PathBuf>,
    /// Quantas vezes a skin já atualizou: os números variam, para os gráficos terem desenho.
    pub step: std::cell::Cell<u32>,
}

impl Demo {
    /// Uma onda suave entre 0 e 1 que anda com as atualizações.
    fn wave(&self, seed: f64) -> f64 {
        let t = f64::from(self.step.get()) * 0.11 + seed;
        (t.sin() * 0.32 + (t * 2.3 + seed).sin() * 0.16 + (t * 5.1).sin() * 0.07 + 0.5).clamp(0.02, 0.98)
    }
}

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

impl SystemProbe for Demo {
    fn now_playing(&self) -> Option<NowPlaying> {
        Some(NowPlaying {
            artist: "Kage".into(),
            title: "Sombra e Luz".into(),
            album: "Kage".into(),
            position: 83.0,
            duration: 214.0,
            state: 1,
            cover: self.cover.clone(),
        })
    }
    fn clock(&self) -> f64 {
        self.step.set(self.step.get() + 1);
        0.0
    }
    fn cpu_percent(&self) -> f64 {
        (self.wave(0.4) * 70.0 + 5.0).round()
    }
    fn memory(&self) -> (f64, f64) {
        (17.4 * GIB, 32.0 * GIB)
    }
    fn swap(&self) -> (f64, f64) {
        (21.0 * GIB, 48.0 * GIB)
    }
    fn disk(&self, drive: &str) -> Option<(f64, f64)> {
        Some(if drive.starts_with(['C', 'c']) { (412.0 * GIB, 931.0 * GIB) } else { (1310.0 * GIB, 1863.0 * GIB) })
    }
    fn network(&self) -> (f64, f64) {
        (self.wave(2.0).powi(2) * 9_400_000.0, self.wave(4.4).powi(2) * 2_100_000.0)
    }
    fn cpu_core(&self, core: usize) -> f64 {
        [42.0, 18.0, 63.0, 27.0, 35.0, 12.0, 51.0, 22.0][core.saturating_sub(1) % 8]
    }
    fn gpu(&self) -> Option<Gpu> {
        Some(Gpu {
            name: "GeForce RTX".into(),
            usage: (self.wave(1.2) * 80.0 + 4.0).round(),
            memory_used: 5.2 * GIB,
            memory_total: 12.0 * GIB,
            temperature: Some(58.0),
        })
    }
    fn battery(&self) -> Option<Battery> {
        Some(Battery { percent: 76.0, plugged: false, charging: false, seconds_left: Some(3.0 * 3600.0 + 25.0 * 60.0) })
    }
    fn volume(&self) -> Option<Volume> {
        Some(Volume { level: 64.0, muted: false, device: "Kage".into() })
    }
    fn recycle_bin(&self) -> (f64, f64) {
        (24.0, 1.8 * GIB)
    }
    fn uptime(&self) -> f64 {
        2.0 * 86_400.0 + 5.0 * 3600.0 + 14.0 * 60.0
    }
    fn drives(&self) -> Vec<Drive> {
        vec![Drive { letter: "C:".into(), label: "Windows".into() }, Drive { letter: "D:".into(), label: "Kage".into() }]
    }
    fn audio(&self, count: usize) -> Vec<f32> {
        (0..count)
            .map(|i| {
                let t = i as f32 / count.max(1) as f32;
                let wave = (t * 19.0).sin() * 0.28 + (t * 43.0).sin() * 0.17 + 0.5;
                (wave * (1.0 - t * 0.55)).clamp(0.06, 1.0)
            })
            .collect()
    }
    fn ping(&self, _address: &str) -> Option<f64> {
        Some((self.wave(3.1) * 14.0 + 8.0).round())
    }
    fn processes(&self, by_cpu: bool) -> Vec<Process> {
        let of = |name: &str, cpu: f64, memory: f64| Process { name: name.into(), cpu, memory: memory * GIB };
        let mut list = vec![
            of("chrome", 6.4, 2.9),
            of("Code", 3.1, 1.7),
            of("Discord", 1.2, 0.8),
            of("explorer", 0.7, 0.4),
            of("Spotify", 0.9, 0.3),
        ];
        if by_cpu {
            list.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
        }
        list
    }
    fn weather(&self, _place: &str, fahrenheit: bool) -> Weather {
        let t = |c: f64| if fahrenheit { c * 1.8 + 32.0 } else { c };
        let day = |weekday, code, max: f64, min: f64, rain| Forecast { code, max: t(max), min: t(min), rain, weekday };
        Weather {
            state: WeatherState::Ready,
            place: "São Paulo".into(),
            code: 2,
            day: true,
            temperature: t(24.0),
            feels: t(25.0),
            humidity: 61.0,
            wind: 11.0,
            days: vec![
                day(0, 2, 27.0, 18.0, 20.0),
                day(1, 61, 23.0, 17.0, 80.0),
                day(2, 0, 28.0, 17.0, 0.0),
                day(3, 95, 25.0, 19.0, 70.0),
                day(4, 1, 29.0, 18.0, 10.0),
            ],
        }
    }
    fn time_in(&self, zone: &str) -> Option<DateTime> {
        let hours = match zone {
            "Eastern Standard Time" => -5,
            "GMT Standard Time" => 0,
            "Tokyo Standard Time" => 9,
            _ => return None,
        };
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
        Some(DateTime::from_seconds(now + hours * 3600))
    }
    fn info(&self, what: Info) -> String {
        match what {
            Info::UserName => "Kage".into(),
            Info::ComputerName => "KAGE".into(),
            Info::IpAddress => "192.168.0.10".into(),
            Info::CpuName => "Ryzen 7".into(),
            Info::Cores => "8".into(),
        }
    }
}

/// Como o medidor mostra um número (opções do medidor String).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NumberFormat {
    pub decimals: usize,
    /// 0 = sem; 1 = base 1024; 2 = base 1000.
    pub autoscale: u8,
    pub percentual: bool,
    pub scale: f64,
}

/// Número como o Rainmeter escreve: percentual do intervalo, ou dividido por `Scale`, e com
/// AutoScale as letras k, M, G, T depois de um espaço.
pub fn format_value(value: f64, min: f64, max: f64, f: &NumberFormat) -> String {
    let decimals = f.decimals;
    if f.percentual {
        let percent = if max > min { (value - min) / (max - min) * 100.0 } else { 0.0 };
        return format!("{percent:.decimals$}");
    }
    let mut v = value / if f.scale == 0.0 { 1.0 } else { f.scale };
    if f.autoscale == 0 {
        return format!("{v:.decimals$}");
    }
    let base = if f.autoscale == 2 { 1000.0 } else { 1024.0 };
    const SUFFIX: [&str; 5] = ["", "k", "M", "G", "T"];
    let mut i = 0;
    while v.abs() >= base && i < SUFFIX.len() - 1 {
        v /= base;
        i += 1;
    }
    format!("{v:.decimals$} {}", SUFFIX[i])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(decimals: usize, autoscale: u8, percentual: bool) -> NumberFormat {
        NumberFormat { decimals, autoscale, percentual, scale: 1.0 }
    }

    #[test]
    fn autoscale_uses_1024_and_suffixes() {
        let gib = 1024.0 * 1024.0 * 1024.0;
        assert_eq!(format_value(8.5 * gib, 0.0, 0.0, &fmt(1, 1, false)), "8.5 G");
        assert_eq!(format_value(1500.0, 0.0, 0.0, &fmt(1, 2, false)), "1.5 k");
        assert_eq!(format_value(512.0, 0.0, 0.0, &fmt(0, 1, false)), "512 ");
    }

    #[test]
    fn percentual_uses_min_and_max() {
        assert_eq!(format_value(4.0, 0.0, 16.0, &fmt(0, 0, true)), "25");
        assert_eq!(format_value(3.0, 0.0, 0.0, &fmt(0, 0, true)), "0", "sem intervalo, 0%");
        assert_eq!(format_value(2.0, 0.0, 8.0, &fmt(1, 0, true)), "25.0");
    }

    #[test]
    fn scale_divides_before_formatting() {
        let f = NumberFormat { decimals: 2, autoscale: 0, percentual: false, scale: 1000.0 };
        assert_eq!(format_value(1234.0, 0.0, 0.0, &f), "1.23");
    }
}
