//! O som do computador: volume geral e as ondas do que está tocando.
//!
//! As ondas vêm da captura do que sai para o alto-falante (o "loopback" do WASAPI): nenhum microfone é
//! ouvido e nada é gravado. A thread só existe enquanto uma skin de ondas está à vista.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kage_skins::Volume;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient, IAudioClient, IMMDevice,
    IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, eMultimedia, eRender,
};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows_core::Result;

fn default_output() -> Result<IMMDevice> {
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        devices.GetDefaultAudioEndpoint(eRender, eMultimedia)
    }
}

// ---------- volume ----------

/// Volume geral do Windows. A saída de som pode mudar (fone ligado), então ela é procurada de novo de
/// tempos em tempos.
#[derive(Default)]
pub struct Mixer {
    endpoint: RefCell<Option<(Instant, IAudioEndpointVolume)>>,
    last: RefCell<Option<Volume>>,
    read: Cell<Option<Instant>>,
}

const SAME_OUTPUT: Duration = Duration::from_secs(4);
const REUSE: Duration = Duration::from_millis(150);

impl Mixer {
    fn endpoint(&self) -> Option<IAudioEndpointVolume> {
        let mut slot = self.endpoint.borrow_mut();
        if slot.as_ref().is_none_or(|(at, _)| at.elapsed() > SAME_OUTPUT) {
            *slot = default_output().and_then(|d| unsafe { d.Activate(CLSCTX_ALL, None) }).ok().map(|e| (Instant::now(), e));
        }
        slot.as_ref().map(|(_, e)| e.clone())
    }

    pub fn volume(&self) -> Option<Volume> {
        if self.read.get().is_none_or(|at| at.elapsed() > REUSE) {
            self.read.set(Some(Instant::now()));
            *self.last.borrow_mut() = self.endpoint().and_then(|e| unsafe {
                Some(Volume {
                    level: (f64::from(e.GetMasterVolumeLevelScalar().ok()?) * 100.0).round(),
                    muted: e.GetMute().ok()?.as_bool(),
                    device: String::new(),
                })
            });
        }
        self.last.borrow().clone()
    }

    /// `SetVolume 30`, `ChangeVolume -5` ou `ToggleMute`, como no plugin do Rainmeter. Mexer no volume
    /// tira do mudo.
    pub fn command(&self, command: &str) -> bool {
        let (verb, value) = command.trim().split_once(' ').unwrap_or((command.trim(), ""));
        let amount: f64 = value.trim().parse().unwrap_or(0.0);
        let Some(endpoint) = self.endpoint() else { return true };
        self.read.set(None);
        let set = |percent: f64| unsafe {
            let _ = endpoint.SetMasterVolumeLevelScalar((percent.clamp(0.0, 100.0) / 100.0) as f32, std::ptr::null());
            let _ = endpoint.SetMute(false, std::ptr::null());
        };
        match verb.to_ascii_lowercase().as_str() {
            "setvolume" => set(amount),
            "changevolume" => set(unsafe { endpoint.GetMasterVolumeLevelScalar() }.map_or(0.0, |v| f64::from(v) * 100.0) + amount),
            "togglemute" => unsafe {
                let muted = endpoint.GetMute().is_ok_and(|m| m.as_bool());
                let _ = endpoint.SetMute(!muted, std::ptr::null());
            },
            _ => return false,
        }
        true
    }
}

// ---------- ondas ----------

/// Amostras de cada análise: 2048 a 48 kHz são 43 ms.
const WINDOW: usize = 2048;
/// Faixas guardadas, do grave ao agudo; cada skin pede quantas quiser.
const BANDS: usize = 96;
const LOWEST: f32 = 45.0;
const HIGHEST: f32 = 14_000.0;
const TICK: Duration = Duration::from_millis(16);
const IDLE: Duration = Duration::from_secs(3);

struct Shared {
    bands: Mutex<Vec<f32>>,
    asked: Mutex<Instant>,
    running: AtomicBool,
}

pub struct Waves(Arc<Shared>);

impl Default for Waves {
    fn default() -> Self {
        Self(Arc::new(Shared {
            bands: Mutex::new(vec![0.0; BANDS]),
            asked: Mutex::new(Instant::now()),
            running: AtomicBool::new(false),
        }))
    }
}

impl Waves {
    pub fn read(&self, count: usize) -> Vec<f32> {
        *super::lock(&self.0.asked) = Instant::now();
        if !self.0.running.swap(true, Ordering::SeqCst) {
            let shared = self.0.clone();
            std::thread::spawn(move || {
                listen(&shared);
                super::lock(&shared.bands).fill(0.0);
                shared.running.store(false, Ordering::SeqCst);
            });
        }
        resample(&super::lock(&self.0.bands), count)
    }
}

/// `count` faixas a partir das guardadas: a mais alta de cada trecho, para um pico não sumir.
fn resample(bands: &[f32], count: usize) -> Vec<f32> {
    let step = bands.len() as f32 / count.max(1) as f32;
    (0..count)
        .map(|i| {
            let from = (i as f32 * step) as usize;
            let to = (((i + 1) as f32 * step).ceil() as usize).clamp(from + 1, bands.len());
            // Duas casas: diferença menor não se vê, e uma skin parada não redesenha.
            (bands[from..to].iter().copied().fold(0.0, f32::max) * 100.0).round() / 100.0
        })
        .collect()
}

/// Ouve até ninguém mais perguntar. A saída de som pode sumir ou mudar: abre de novo.
fn listen(shared: &Shared) {
    let wanted = || super::lock(&shared.asked).elapsed() < IDLE;
    while wanted() {
        if let Ok(capture) = Capture::open() {
            let _ = capture.run(shared, &wanted);
        }
        super::lock(&shared.bands).fill(0.0);
        std::thread::sleep(Duration::from_millis(500));
    }
}

struct Capture {
    device: windows_core::PWSTR,
    client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: usize,
    rate: f32,
}

impl Capture {
    fn open() -> Result<Self> {
        unsafe {
            let device = default_output()?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            // O mixador do Windows trabalha sempre em ponto flutuante de 32 bits.
            let format: *mut WAVEFORMATEX = client.GetMixFormat()?;
            let (channels, rate) = ((*format).nChannels.max(1) as usize, (*format).nSamplesPerSec as f32);
            let float = (*format).wBitsPerSample == 32;
            let started = client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, format, None);
            CoTaskMemFree(Some(format.cast()));
            started?;
            if !float {
                return Err(windows_core::Error::from(windows::Win32::Foundation::E_NOTIMPL));
            }
            let capture = client.GetService()?;
            client.Start()?;
            Ok(Self { device: device.GetId()?, client, capture, channels, rate })
        }
    }

    fn run(&self, shared: &Shared, wanted: &dyn Fn() -> bool) -> Result<()> {
        let mut samples = vec![0.0f32; WINDOW];
        let mut levels = vec![0.0f32; BANDS];
        let mut checked = Instant::now();
        while wanted() {
            let fresh = self.take(&mut samples)?;
            if !fresh {
                // Nada tocando: o Windows não manda silêncio, manda nada.
                samples.rotate_left(WINDOW / 4);
                samples[WINDOW * 3 / 4..].fill(0.0);
            }
            let now = analyse(&samples, self.rate);
            for (level, target) in levels.iter_mut().zip(now) {
                // Sobe quase na hora e desce devagar, como um mostrador de verdade.
                *level += (target - *level) * if target > *level { 0.55 } else { 0.12 };
                if *level < 0.004 {
                    *level = 0.0;
                }
            }
            super::lock(&shared.bands).copy_from_slice(&levels);
            if checked.elapsed() > SAME_OUTPUT {
                checked = Instant::now();
                let same = default_output().and_then(|d| unsafe { d.GetId() }).is_ok_and(|id| unsafe {
                    let same = id.as_wide() == self.device.as_wide();
                    CoTaskMemFree(Some(id.0.cast()));
                    same
                });
                if !same {
                    return Ok(());
                }
            }
            std::thread::sleep(TICK);
        }
        Ok(())
    }

    /// Junta o que chegou às amostras, com os canais misturados. Falso quando não chegou nada.
    fn take(&self, samples: &mut Vec<f32>) -> Result<bool> {
        let mut any = false;
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                if silent {
                    samples.extend(std::iter::repeat_n(0.0, frames as usize));
                } else {
                    let all = std::slice::from_raw_parts(data.cast::<f32>(), frames as usize * self.channels);
                    samples.extend(all.chunks_exact(self.channels).map(|c| c.iter().sum::<f32>() / self.channels as f32));
                }
                self.capture.ReleaseBuffer(frames)?;
                any = true;
            }
        }
        let extra = samples.len() - WINDOW;
        samples.drain(..extra);
        Ok(any)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
            CoTaskMemFree(Some(self.device.0.cast()));
        }
    }
}

/// Força de cada faixa, de 0 a 1, em escala de decibéis.
fn analyse(samples: &[f32], rate: f32) -> Vec<f32> {
    let n = samples.len();
    let mut re: Vec<f32> = samples
        .iter()
        .enumerate()
        .map(|(i, s)| s * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (n - 1) as f32).cos()))
        .collect();
    let mut im = vec![0.0; n];
    fft(&mut re, &mut im);
    let bin = rate / n as f32;
    let edge = |i: usize| LOWEST * (HIGHEST / LOWEST).powf(i as f32 / BANDS as f32) / bin;
    (0..BANDS)
        .map(|i| {
            let (from, to) = (edge(i), edge(i + 1));
            let first = (from.floor() as usize).clamp(1, n / 2 - 1);
            let last = (to.ceil() as usize).clamp(first + 1, n / 2);
            let peak = (first..last).map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt()).fold(0.0, f32::max);
            // A janela de Hann vale metade: um tom cheio dá n/4.
            let decibels = 20.0 * (peak / (n as f32 / 4.0)).max(1e-7).log10();
            // O agudo tem bem menos energia numa música: ganha um empurrão para aparecer.
            let lift = i as f32 / BANDS as f32 * 14.0;
            ((decibels + lift + 62.0) / 56.0).clamp(0.0, 1.0)
        })
        .collect()
}

/// Transformada rápida de Fourier, no lugar (tamanho potência de 2).
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let (sin, cos) = (-std::f32::consts::TAU / len as f32).sin_cos();
        for start in (0..n).step_by(len) {
            let (mut wr, mut wi) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                (re[b], im[b]) = (re[a] - tr, im[a] - ti);
                (re[a], im[a]) = (re[a] + tr, im[a] + ti);
                (wr, wi) = (wr * cos - wi * sin, wr * sin + wi * cos);
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hertz: f32, volume: f32) -> Vec<f32> {
        (0..WINDOW).map(|i| (std::f32::consts::TAU * hertz * i as f32 / 48_000.0).sin() * volume).collect()
    }

    #[test]
    fn a_tone_lights_its_own_band() {
        for hertz in [100.0, 1_000.0, 8_000.0] {
            let bands = analyse(&tone(hertz, 0.5), 48_000.0);
            let loudest = (0..BANDS).max_by(|a, b| bands[*a].total_cmp(&bands[*b])).unwrap();
            let center = LOWEST * (HIGHEST / LOWEST).powf((loudest as f32 + 0.5) / BANDS as f32);
            assert!((center / hertz).log2().abs() < 0.35, "{hertz} Hz acendeu {center} Hz");
        }
        assert!(analyse(&vec![0.0; WINDOW], 48_000.0).iter().all(|v| *v == 0.0), "silêncio não acende nada");
    }

    #[test]
    fn any_number_of_bands_keeps_the_peaks() {
        let mut bands = vec![0.0; BANDS];
        bands[40] = 0.876;
        for count in [1, 7, 32, 96, 200] {
            let out = resample(&bands, count);
            assert_eq!(out.len(), count);
            assert_eq!(out.iter().copied().fold(0.0, f32::max), 0.88);
        }
    }
}
