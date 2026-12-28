//! Valores do sistema para as skins, lidos do Windows: CPU, memória, disco, rede, a música tocando
//! (em `now_playing`) e o que as skins do Kage usam a mais (em `probe`).
//!
//! CPU e rede são diferenças entre duas leituras. Várias medidas pedindo o mesmo valor no mesmo
//! instante receberiam um intervalo de quase zero; por isso a leitura vale por 250 ms.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kage_skins::{Battery, DateTime, Drive, Gpu, Info, NowPlaying, Process, SystemProbe, Volume, Weather, WeatherState};

use crate::now_playing::MediaSource;
use crate::probe::{Sampler, audio, computer, graphics, net, processes, weather};
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessorPerformanceInformation};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;
use windows::Win32::System::WindowsProgramming::SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION;
use windows_core::HSTRING;

const REUSE: Duration = Duration::from_millis(250);
const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;

pub struct WinSystem {
    /// Última leitura da CPU: (quando, ocioso, total) e o percentual calculado.
    cpu_sample: Cell<Option<(Instant, u64, u64)>>,
    cpu_value: Cell<f64>,
    /// Última leitura da rede: (quando, bytes recebidos, bytes enviados) e a taxa calculada.
    net_sample: Cell<Option<(Instant, u64, u64)>>,
    net_value: Cell<(f64, f64)>,
    /// A música tocando no Windows (plugin NowPlaying).
    media: MediaSource,
    /// Idioma do Kage, para o nome da cidade no clima.
    language: String,
    started: Instant,
    /// Cada núcleo: (quando, ocioso e total de cada um) e o percentual calculado.
    cores: RefCell<Cores>,
    drives: RefCell<Option<(Instant, Vec<Drive>)>>,
    infos: RefCell<HashMap<u8, (Instant, String)>>,
    zones: RefCell<computer::Zones>,
    mixer: audio::Mixer,
    waves: audio::Waves,
    gpu: Sampler<Option<Gpu>>,
    bin: Sampler<(f64, f64)>,
    top: Sampler<processes::Top>,
    pings: RefCell<HashMap<String, Sampler<Option<f64>>>>,
    /// Uma por cidade. O leitor fica guardado: a skin que volta a aparecer não pergunta de novo à
    /// internet antes da hora.
    weathers: RefCell<HashMap<String, City>>,
}

#[derive(Default)]
struct Cores {
    at: Option<Instant>,
    before: Vec<(i64, i64)>,
    busy: Vec<f64>,
}

/// O clima de uma cidade: a leitura em segundo plano e o leitor, que lembra a última resposta.
type City = (Sampler<Weather>, Arc<Mutex<weather::Reader>>);

/// Discos e nomes mudam raramente.
const RARELY: Duration = Duration::from_secs(5);

impl WinSystem {
    pub fn new(language: &str) -> Self {
        Self {
            cpu_sample: Cell::default(),
            cpu_value: Cell::default(),
            net_sample: Cell::default(),
            net_value: Cell::default(),
            media: MediaSource::default(),
            language: language.to_string(),
            started: Instant::now(),
            cores: RefCell::default(),
            drives: RefCell::default(),
            infos: RefCell::default(),
            zones: RefCell::default(),
            mixer: audio::Mixer::default(),
            waves: audio::Waves::default(),
            gpu: Sampler::new(Duration::from_secs(1)),
            bin: Sampler::new(Duration::from_secs(2)),
            top: Sampler::new(Duration::from_secs(2)),
            pings: RefCell::default(),
            weathers: RefCell::default(),
        }
    }

    /// Outro idioma: a cidade do clima volta a ser procurada, com o nome nele.
    pub fn set_language(&mut self, language: &str) {
        if self.language != language {
            self.language = language.to_string();
            self.weathers.borrow_mut().clear();
        }
    }

    pub fn mixer(&self) -> &audio::Mixer {
        &self.mixer
    }

    /// Primeira leitura de CPU e rede, para a próxima já ter com o que comparar.
    pub fn prime(&self) {
        self.cpu_percent();
        self.network();
    }

    pub fn media(&self) -> &MediaSource {
        &self.media
    }
}

fn filetime(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64
}

impl SystemProbe for WinSystem {
    fn now_playing(&self) -> Option<NowPlaying> {
        self.media.snapshot()
    }

    fn cpu_percent(&self) -> f64 {
        let now = Instant::now();
        if let Some((at, _, _)) = self.cpu_sample.get()
            && now.duration_since(at) < REUSE
        {
            return self.cpu_value.get();
        }
        let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
            return self.cpu_value.get();
        }
        // O tempo de kernel já inclui o ocioso.
        let (idle, total) = (filetime(idle), filetime(kernel) + filetime(user));
        if let Some((_, prev_idle, prev_total)) = self.cpu_sample.get()
            && total > prev_total
        {
            let busy = 1.0 - (idle - prev_idle) as f64 / (total - prev_total) as f64;
            self.cpu_value.set((busy * 100.0).clamp(0.0, 100.0));
        }
        self.cpu_sample.set(Some((now, idle, total)));
        self.cpu_value.get()
    }

    fn memory(&self) -> (f64, f64) {
        let status = memory_status();
        let total = status.ullTotalPhys as f64;
        (total - status.ullAvailPhys as f64, total)
    }

    fn swap(&self) -> (f64, f64) {
        let status = memory_status();
        let total = status.ullTotalPageFile as f64;
        (total - status.ullAvailPageFile as f64, total)
    }

    fn disk(&self, drive: &str) -> Option<(f64, f64)> {
        let root = HSTRING::from(format!("{}\\", drive.trim_end_matches('\\')));
        let (mut total, mut free) = (0u64, 0u64);
        unsafe { GetDiskFreeSpaceExW(&root, None, Some(&mut total), Some(&mut free)) }.ok()?;
        Some((free as f64, total as f64))
    }

    fn network(&self) -> (f64, f64) {
        let now = Instant::now();
        if let Some((at, _, _)) = self.net_sample.get()
            && now.duration_since(at) < REUSE
        {
            return self.net_value.get();
        }
        let Some((received, sent)) = interface_octets() else { return self.net_value.get() };
        if let Some((at, prev_received, prev_sent)) = self.net_sample.get() {
            let seconds = now.duration_since(at).as_secs_f64().max(0.001);
            self.net_value.set((
                received.saturating_sub(prev_received) as f64 / seconds,
                sent.saturating_sub(prev_sent) as f64 / seconds,
            ));
        }
        self.net_sample.set(Some((now, received, sent)));
        self.net_value.get()
    }

    fn cpu_core(&self, core: usize) -> f64 {
        let mut cores = self.cores.borrow_mut();
        if cores.at.is_none_or(|at| at.elapsed() >= REUSE) {
            let now = core_times();
            if cores.before.len() == now.len() {
                cores.busy = now
                    .iter()
                    .zip(&cores.before)
                    .map(|(n, b)| if n.1 > b.1 { (1.0 - (n.0 - b.0) as f64 / (n.1 - b.1) as f64).clamp(0.0, 1.0) * 100.0 } else { 0.0 })
                    .collect();
            }
            cores.before = now;
            cores.at = Some(Instant::now());
        }
        cores.busy.get(core.wrapping_sub(1)).copied().unwrap_or(0.0)
    }

    fn gpu(&self) -> Option<Gpu> {
        self.gpu
            .get(|| {
                let mut reader = graphics::Reader::open();
                move || reader.as_mut().map(graphics::Reader::read)
            })
            .flatten()
    }

    fn battery(&self) -> Option<Battery> {
        computer::battery()
    }

    fn volume(&self) -> Option<Volume> {
        self.mixer.volume()
    }

    fn recycle_bin(&self) -> (f64, f64) {
        self.bin.get(|| computer::recycle_bin).unwrap_or_default()
    }

    fn uptime(&self) -> f64 {
        unsafe { GetTickCount64() as f64 / 1000.0 }
    }

    fn drives(&self) -> Vec<Drive> {
        let mut kept = self.drives.borrow_mut();
        if kept.as_ref().is_none_or(|(at, _)| at.elapsed() > RARELY) {
            *kept = Some((Instant::now(), computer::drives()));
        }
        kept.as_ref().map(|(_, d)| d.clone()).unwrap_or_default()
    }

    fn audio(&self, count: usize) -> Vec<f32> {
        self.waves.read(count)
    }

    fn ping(&self, address: &str) -> Option<f64> {
        let mut pings = self.pings.borrow_mut();
        let sampler = pings.entry(address.to_string()).or_insert_with(|| Sampler::new(Duration::from_secs(2)));
        let address = address.to_string();
        sampler.get(move || move || net::ping(&address)).flatten()
    }

    fn processes(&self, by_cpu: bool) -> Vec<Process> {
        let top = self.top.get(|| {
            let mut reader = processes::Reader::default();
            move || reader.read()
        });
        top.map(|t| if by_cpu { t.by_cpu } else { t.by_memory }).unwrap_or_default()
    }

    fn weather(&self, place: &str, fahrenheit: bool) -> Weather {
        let place = place.trim();
        if place.is_empty() {
            return Weather::default();
        }
        let mut all = self.weathers.borrow_mut();
        let (sampler, reader) = all.entry(place.to_lowercase()).or_insert_with(|| {
            (Sampler::new(Duration::from_secs(1)), Arc::new(Mutex::new(weather::Reader::new(place, &self.language))))
        });
        let reader = reader.clone();
        let weather = sampler
            .get(move || move || crate::probe::lock(&reader).read())
            .unwrap_or(Weather { state: WeatherState::Loading, ..Default::default() });
        if fahrenheit { weather::in_fahrenheit(weather) } else { weather }
    }

    fn time_in(&self, zone: &str) -> Option<DateTime> {
        self.zones.borrow_mut().now_in(zone)
    }

    fn info(&self, what: Info) -> String {
        let mut kept = self.infos.borrow_mut();
        let entry = kept.entry(what as u8).or_insert_with(|| (Instant::now(), computer::info(what)));
        if entry.0.elapsed() > RARELY {
            *entry = (Instant::now(), computer::info(what));
        }
        entry.1.clone()
    }

    fn clock(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }
}

/// Tempo ocioso e total de cada núcleo, desde que o Windows ligou.
fn core_times() -> Vec<(i64, i64)> {
    let mut list = vec![SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION::default(); 256];
    let mut size = 0u32;
    let bytes = size_of_val(list.as_slice()) as u32;
    let asked = unsafe { NtQuerySystemInformation(SystemProcessorPerformanceInformation, list.as_mut_ptr().cast(), bytes, &mut size) };
    if asked.is_err() {
        return Vec::new();
    }
    list.truncate(size as usize / size_of::<SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION>());
    // O tempo de núcleo já inclui o ocioso.
    list.iter().map(|c| (c.IdleTime, c.KernelTime + c.UserTime)).collect()
}

fn memory_status() -> MEMORYSTATUSEX {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let _ = unsafe { GlobalMemoryStatusEx(&mut status) };
    status
}

/// Bytes recebidos e enviados somando as placas físicas (sem loopback nem filtros virtuais).
fn interface_octets() -> Option<(u64, u64)> {
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table).is_err() || table.is_null() {
            return None;
        }
        let count = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts(std::ptr::addr_of!((*table).Table) as *const MIB_IF_ROW2, count);
        let (mut received, mut sent) = (0u64, 0u64);
        for row in rows {
            let flags = row.InterfaceAndOperStatusFlags._bitfield;
            let hardware = flags & 0b01 != 0;
            let filter = flags & 0b10 != 0;
            if hardware && !filter && row.Type != IF_TYPE_SOFTWARE_LOOPBACK {
                received += row.InOctets;
                sent += row.OutOctets;
            }
        }
        FreeMibTable(table as *const _);
        Some((received, sent))
    }
}
