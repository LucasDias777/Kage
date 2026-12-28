//! Medidas das skins do Kage: o que o Rainmeter só tem por plugin (volume, lixeira, bateria, placa
//! de vídeo, clima...) ou não tem (cronômetro, contagem, Lua, programas mais pesados).

use super::Skin;
use crate::formula;
use crate::moon;
use crate::strftime::DateTime;
use crate::system::{Info, SystemProbe, WeatherState};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Extra {
    CpuCore,
    Uptime,
    BinCount,
    BinSize,
    GpuUsage,
    GpuMemory,
    GpuTemperature,
    GpuName,
    BatteryPercent,
    /// 0 sem bateria, 1 na bateria, 2 na tomada, 3 carregando.
    BatteryState,
    BatteryLeft,
    VolumeLevel,
    VolumeMute,
    Ping,
    ProcessName,
    ProcessValue,
    Weather(WeatherField),
    MoonLight,
    MoonIndex,
    MoonNextFull,
    MoonNextNew,
    Timer,
    Countdown,
    Text,
    Info(Info),
    DriveLabel,
    DriveLetter,
    DriveCount,
    /// Caixa de digitar: não tem valor; quem abre é o motor.
    Input,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum WeatherField {
    State,
    Place,
    Temperature,
    Feels,
    Humidity,
    Wind,
    Rain,
    Max,
    Min,
    Weekday,
    /// `W0` a `W9`: a skin troca pelo texto no idioma dela.
    Condition,
    /// `I0` a `I9`: a skin troca pelo desenho.
    Icon,
}

/// Um cronômetro da skin. Guarda o relógio de quando ligou, não uma soma de passos: com a skin
/// coberta por um jogo, a conta continua certa.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Timer {
    since: Option<f64>,
    before: f64,
    finished: bool,
}

impl Timer {
    fn elapsed(&self, clock: f64) -> f64 {
        self.before + self.since.map_or(0.0, |s| (clock - s).max(0.0))
    }

    /// 0 zerado, 1 andando, 2 pausado, 3 acabou.
    fn state(&self) -> u8 {
        match (self.finished, self.since, self.before > 0.0) {
            (true, ..) => 3,
            (_, Some(_), _) => 1,
            (_, None, true) => 2,
            _ => 0,
        }
    }

    fn command(&mut self, command: &str, clock: f64) -> bool {
        let running = self.since.is_some();
        match command.trim().to_ascii_lowercase().as_str() {
            "toggle" => return self.command(if running { "pause" } else { "start" }, clock),
            "start" if !running => {
                if self.finished {
                    *self = Self::default();
                }
                self.since = Some(clock);
            }
            "pause" if running => {
                self.before = self.elapsed(clock);
                self.since = None;
            }
            "start" | "pause" => {}
            "reset" => *self = Self::default(),
            "restart" => *self = Self { since: Some(clock), ..Self::default() },
            _ => return false,
        }
        true
    }
}

impl Extra {
    /// A medida pedida, se for uma destas. `option` lê uma opção da seção.
    pub(super) fn parse(kind: &str, option: &dyn Fn(&str) -> Option<String>) -> Option<Self> {
        let is = |key: &str, value: &str| option(key).is_some_and(|v| v.trim().eq_ignore_ascii_case(value));
        let on = |key: &str| option(key).and_then(|v| formula::number(&v)).is_some_and(|n| n != 0.0);
        // `Measure=Plugin` + `Plugin=RecycleManager` é o mesmo que `Measure=RecycleManager`.
        let plugin = option("Plugin").unwrap_or_default();
        let name = if kind == "plugin" { plugin.rsplit(['\\', '/']).next().unwrap_or_default().to_ascii_lowercase() } else { kind.to_string() };
        let field = |key: &str| option(key).unwrap_or_default().trim().to_ascii_lowercase();
        Some(match name.trim_end_matches(".dll") {
            "cpu" if option("Processor").and_then(|v| formula::number(&v)).is_some_and(|n| n >= 1.0) => Self::CpuCore,
            "uptime" => Self::Uptime,
            "recyclemanager" => if is("RecycleType", "Size") { Self::BinSize } else { Self::BinCount },
            "gpu" => match field("Field").as_str() {
                "memory" => Self::GpuMemory,
                "temperature" => Self::GpuTemperature,
                "name" => Self::GpuName,
                _ => Self::GpuUsage,
            },
            "battery" | "powerplugin" => match field(if name == "battery" { "Field" } else { "PowerState" }).as_str() {
                "state" | "status" | "acline" => Self::BatteryState,
                "lifetime" => Self::BatteryLeft,
                _ => Self::BatteryPercent,
            },
            "volume" | "win7audioplugin" => if is("Field", "Mute") { Self::VolumeMute } else { Self::VolumeLevel },
            "ping" | "pingplugin" => Self::Ping,
            "process" => if is("Field", "Name") { Self::ProcessName } else { Self::ProcessValue },
            "weather" => Self::Weather(match field("Field").as_str() {
                "state" => WeatherField::State,
                "place" => WeatherField::Place,
                "feels" => WeatherField::Feels,
                "humidity" => WeatherField::Humidity,
                "wind" => WeatherField::Wind,
                "rain" => WeatherField::Rain,
                "max" => WeatherField::Max,
                "min" => WeatherField::Min,
                "weekday" => WeatherField::Weekday,
                "condition" => WeatherField::Condition,
                "icon" => WeatherField::Icon,
                _ => WeatherField::Temperature,
            }),
            "moon" => match field("Field").as_str() {
                "index" => Self::MoonIndex,
                "full" => Self::MoonNextFull,
                "new" => Self::MoonNextNew,
                _ => Self::MoonLight,
            },
            "timer" => Self::Timer,
            "countdown" => Self::Countdown,
            "string" => Self::Text,
            "sysinfo" => Self::Info(match field("SysInfoType").as_str() {
                "user_name" => Info::UserName,
                "computer_name" => Info::ComputerName,
                "ip_address" | "host_address" => Info::IpAddress,
                "cpu_name" => Info::CpuName,
                "cpu_cores" => Info::Cores,
                _ => return None,
            }),
            "freediskspace" if on("Label") => Self::DriveLabel,
            "freediskspace" if on("Letter") => Self::DriveLetter,
            "freediskspace" if on("Count") => Self::DriveCount,
            "inputtext" => Self::Input,
            _ => return None,
        })
    }

    /// O texto é próprio (um nome, `05:00`), e não um número para o medidor formatar.
    pub(super) fn is_text(self) -> bool {
        matches!(
            self,
            Self::GpuName | Self::ProcessName | Self::Timer | Self::Text | Self::Info(_) | Self::DriveLabel | Self::DriveLetter | Self::Input
                | Self::Weather(WeatherField::Place | WeatherField::Condition | WeatherField::Icon)
        )
    }
}

/// O grupo do código da OMM: 0 limpo, 1 quase limpo, 2 algumas nuvens, 3 nublado, 4 névoa, 5 garoa,
/// 6 chuva, 7 pancadas, 8 neve, 9 trovoada.
fn condition(code: i32) -> usize {
    match code {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 3,
        45 | 48 => 4,
        51..=57 => 5,
        61..=67 => 6,
        71..=77 | 85 | 86 => 8,
        80..=82 => 7,
        95..=99 => 9,
        _ => 3,
    }
}

/// O desenho: 0 sol, 1 lua, 2 sol com nuvem, 3 lua com nuvem, 4 nuvem, 5 névoa, 6 garoa, 7 chuva,
/// 8 neve, 9 trovoada.
fn icon(code: i32, day: bool) -> usize {
    match condition(code) {
        0 => usize::from(!day),
        1 | 2 => 2 + usize::from(!day),
        3 => 4,
        4 => 5,
        5 => 6,
        6 | 7 => 7,
        other => other,
    }
}

/// `5:07` vira `05:07`; com hora, `1:05:07`.
fn timer_text(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) }
}

impl Skin {
    /// (valor, mínimo, máximo, texto) de uma medida destas.
    pub(super) fn extra_value(&mut self, index: usize, extra: Extra, now: &DateTime, system: &dyn SystemProbe) -> (f64, f64, f64, String) {
        let section = self.measures[index].section.clone();
        let number = |v: f64, max: f64| (v, 0.0, max, String::new());
        let text = |t: String| (0.0, 0.0, 1.0, t);
        let option = |key: &str| self.option(&section, key).unwrap_or_default();
        let at = |key: &str| self.number(&section, key).unwrap_or(0.0).max(0.0) as usize;
        match extra {
            Extra::CpuCore => number(system.cpu_core(at("Processor")), 100.0),
            Extra::Uptime => number(system.uptime(), 0.0),
            Extra::BinCount => number(system.recycle_bin().0, 0.0),
            Extra::BinSize => number(system.recycle_bin().1, 0.0),
            Extra::GpuUsage => number(system.gpu().map_or(0.0, |g| g.usage), 100.0),
            Extra::GpuMemory => {
                let g = system.gpu().unwrap_or_default();
                number(if self.flag(&section, "Total", false) { g.memory_total } else { g.memory_used }, g.memory_total)
            }
            Extra::GpuTemperature => number(system.gpu().and_then(|g| g.temperature).unwrap_or(0.0), 100.0),
            Extra::GpuName => text(system.gpu().map(|g| g.name).unwrap_or_default()),
            Extra::BatteryPercent => number(system.battery().map_or(0.0, |b| b.percent), 100.0),
            Extra::BatteryState => number(
                match system.battery() {
                    None => 0.0,
                    Some(b) if b.charging => 3.0,
                    Some(b) if b.plugged => 2.0,
                    Some(_) => 1.0,
                },
                3.0,
            ),
            Extra::BatteryLeft => number(system.battery().and_then(|b| b.seconds_left).unwrap_or(0.0), 0.0),
            Extra::VolumeLevel => number(system.volume().map_or(0.0, |v| v.level), 100.0),
            Extra::VolumeMute => number(f64::from(system.volume().is_some_and(|v| v.muted)), 1.0),
            Extra::Ping => {
                let address = Some(option("DestAddress")).filter(|a| !a.is_empty()).unwrap_or_else(|| "1.1.1.1".into());
                number(system.ping(&address).unwrap_or(0.0), 0.0)
            }
            Extra::ProcessName | Extra::ProcessValue => {
                let by_cpu = option("By").eq_ignore_ascii_case("CPU");
                let found = system.processes(by_cpu).into_iter().nth(at("Index").max(1) - 1).unwrap_or_default();
                if extra == Extra::ProcessName { text(found.name) } else { number(if by_cpu { found.cpu } else { found.memory }, 0.0) }
            }
            Extra::Weather(field) => {
                let w = system.weather(&option("Place"), option("Unit").eq_ignore_ascii_case("F"));
                let day = self.number(&section, "Forecast").map(|n| w.days.get(n.max(0.0) as usize).copied().unwrap_or_default());
                let today = day.or(w.days.first().copied()).unwrap_or_default();
                let code = day.map_or(w.code, |d| d.code);
                match field {
                    WeatherField::State => number(f64::from(w.state as u8), 3.0),
                    WeatherField::Place => text(w.place),
                    WeatherField::Temperature => number(w.temperature, 0.0),
                    WeatherField::Feels => number(w.feels, 0.0),
                    WeatherField::Humidity => number(w.humidity, 100.0),
                    WeatherField::Wind => number(w.wind, 0.0),
                    WeatherField::Rain => number(today.rain, 100.0),
                    WeatherField::Max => number(today.max, 0.0),
                    WeatherField::Min => number(today.min, 0.0),
                    WeatherField::Weekday => number(f64::from(today.weekday), 6.0),
                    WeatherField::Condition | WeatherField::Icon if w.state != WeatherState::Ready => text(String::new()),
                    WeatherField::Condition => text(format!("W{}", condition(code))),
                    WeatherField::Icon => text(format!("I{}", icon(code, w.day || day.is_some()))),
                }
            }
            Extra::MoonLight => number((moon::at(now).light * 100.0).round(), 100.0),
            Extra::MoonIndex => number(moon::index(moon::at(now).phase) as f64, 7.0),
            Extra::MoonNextFull => number(moon::days_until(moon::at(now).phase, 0.5).round(), 0.0),
            Extra::MoonNextNew => number(moon::days_until(moon::at(now).phase, 0.0).round(), 0.0),
            Extra::Timer => {
                let total = self.number(&section, "Seconds").unwrap_or(0.0).max(0.0);
                let down = option("Mode").eq_ignore_ascii_case("Down");
                let finish = self.option(&section, "OnFinishAction");
                let timer = &mut self.measures[index].timer;
                let mut elapsed = timer.elapsed(self.clock);
                if down && total > 0.0 && elapsed >= total && timer.since.is_some() {
                    *timer = Timer { since: None, before: total, finished: true };
                    self.pending.extend(finish.filter(|a| !a.trim().is_empty()));
                }
                if down {
                    elapsed = elapsed.min(total);
                }
                let shown = if down { (total - elapsed).ceil() } else { elapsed.floor() };
                (shown, 0.0, if total > 0.0 { total } else { 1.0 }, timer_text(shown))
            }
            Extra::Countdown => {
                // Sem data escolhida, conta para o próximo ano-novo.
                let date = option("Date");
                let target = match date.trim().is_empty() {
                    true => Some(DateTime::days(now.year + 1, 1, 1) * 86_400),
                    false => DateTime::parse(&date).map(|d| d.seconds()),
                };
                let left = target.map_or(0, |t| t - now.seconds());
                number(left as f64, 0.0)
            }
            Extra::Text => {
                let t = option("String");
                (t.trim().parse().unwrap_or(0.0), 0.0, 1.0, t)
            }
            Extra::Info(what) => text(system.info(what)),
            Extra::DriveLabel => text(self.drive(&section, system).map(|d| d.label).unwrap_or_default()),
            Extra::DriveLetter => text(self.drive(&section, system).map(|d| d.letter).unwrap_or_default()),
            Extra::DriveCount => number(system.drives().len() as f64, 0.0),
            Extra::Input => text(String::new()),
        }
    }

    /// O disco da medida: `DriveIndex=2` é o segundo que existir; senão, o `Drive=C:`.
    pub(super) fn drive(&self, section: &str, system: &dyn SystemProbe) -> Option<crate::system::Drive> {
        let drives = system.drives();
        match self.number(section, "DriveIndex") {
            Some(n) => drives.into_iter().nth((n.max(1.0) as usize) - 1),
            None => {
                let letter = self.option(section, "Drive").filter(|d| !d.is_empty()).unwrap_or_else(|| "C:".into());
                let known = drives.into_iter().find(|d| d.letter.eq_ignore_ascii_case(&letter));
                Some(known.unwrap_or(crate::system::Drive { letter, label: String::new() }))
            }
        }
    }

    /// `!CommandMeasure Foco Toggle`: ligar, pausar, zerar. Falso quando a medida não é cronômetro.
    pub fn timer_command(&mut self, measure: &str, command: &str) -> bool {
        let clock = self.clock;
        self.measures
            .iter_mut()
            .find(|m| m.section.eq_ignore_ascii_case(measure) && m.kind == super::MeasureKind::Extra(Extra::Timer))
            .is_some_and(|m| m.timer.command(command, clock))
    }

    /// Algum cronômetro está andando: o motor continua contando mesmo com a skin coberta.
    pub fn is_timing(&self) -> bool {
        self.measures.iter().any(|m| m.timer.since.is_some())
    }

    pub(super) fn timer_state(&self, measure: &super::Measure) -> u8 {
        measure.timer.state()
    }

    /// Ações que venceram desde a última vez (o fim de um cronômetro).
    pub fn take_pending(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timer_counts_only_while_running() {
        let mut t = Timer::default();
        assert_eq!((t.state(), t.elapsed(50.0)), (0, 0.0));
        assert!(t.command("Toggle", 10.0));
        assert_eq!((t.state(), t.elapsed(25.0)), (1, 15.0));
        assert!(t.command("toggle", 25.0));
        assert_eq!((t.state(), t.elapsed(99.0)), (2, 15.0), "pausado não anda");
        assert!(t.command("start", 100.0));
        assert_eq!(t.elapsed(101.0), 16.0);
        assert!(t.command("reset", 101.0));
        assert_eq!((t.state(), t.elapsed(200.0)), (0, 0.0));
        assert!(!t.command("dançar", 0.0));
        assert_eq!((timer_text(307.0), timer_text(3907.0)), ("05:07".into(), "1:05:07".into()));
    }

    #[test]
    fn weather_codes_become_ten_groups() {
        assert_eq!([0, 2, 3, 48, 53, 63, 81, 75, 96].map(condition), [0, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert_eq!((icon(0, true), icon(0, false), icon(2, false), icon(95, true), icon(1234, true)), (0, 1, 3, 9, 4));
    }
}
