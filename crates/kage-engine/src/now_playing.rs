//! O que está tocando no Windows (Spotify, navegador, Filmes e TV...), pelos controles de mídia do
//! sistema: a mesma informação do quadrinho que aparece com as teclas de volume. Alimenta as skins
//! com o plugin NowPlaying e recebe os comandos dos botões delas. O player escolhido na skin
//! (`PlayerName`) não importa: vale o que o Windows diz que está tocando.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kage_skins::NowPlaying;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::{DataReader, IRandomAccessStreamReference};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows_core::AgileReference;

use crate::probe::lock;

/// De quanto em quanto tempo pergunta de novo ao Windows; no meio, a posição anda pelo relógio.
const REFRESH: Duration = Duration::from_secs(1);
/// Logo depois de um botão, pergunta bem mais vezes: o player leva um instante para mudar.
const QUICK_REFRESH: Duration = Duration::from_millis(150);
/// Por quanto tempo vale a pressa e o estado previsto depois de um botão.
const SETTLE: Duration = Duration::from_secs(2);
/// Unidade do TimeSpan e do DateTime do Windows: 100 ns.
const TICKS_PER_SECOND: f64 = 10_000_000.0;

/// Comandos dos botões (o `!CommandMeasure` do NowPlaying).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaCommand {
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    /// Segundos desde o começo da música.
    SetPosition(f64),
}

#[derive(Default)]
pub struct MediaSource {
    manager: RefCell<Option<Manager>>,
    /// Já tentou abrir o gerenciador. Ele só abre quando alguma skin usa o "tocando agora".
    opened: Cell<bool>,
    last: RefCell<Option<(Instant, Option<NowPlaying>)>>,
    /// Até quando perguntar com pressa, e o estado que o último botão deve trazer (tocando,
    /// pausado ou parado). Enquanto o player não confirma, a skin já mostra o estado novo.
    settle: Cell<Option<Instant>>,
    expected: Cell<Option<u8>>,
    cover: RefCell<Cover>,
}

/// A capa da música de agora. Ela vem do player, às vezes um instante depois do título, e é gravada num
/// arquivo por outra thread: esperar por ela aqui travaria o vídeo.
#[derive(Default)]
struct Cover {
    song: String,
    tries: u32,
    asked: Option<Instant>,
    file: Arc<Mutex<Option<PathBuf>>>,
}

/// Quantas vezes pedir a capa de uma música, e o intervalo.
const COVER_TRIES: u32 = 4;
const COVER_AGAIN: Duration = Duration::from_secs(2);
/// Uma capa maior que isto não é uma capa.
const COVER_MAX: u32 = 12 * 1024 * 1024;

impl Cover {
    fn of(&mut self, song: &str, picture: impl FnOnce() -> Option<IRandomAccessStreamReference>) -> Option<PathBuf> {
        if self.song != song {
            // A thread da música anterior pode terminar depois: ela escreve no lugar dela, não neste.
            *self = Self { song: song.to_string(), ..Default::default() };
        }
        let ready = lock(&self.file).clone();
        if ready.is_none() && self.tries < COVER_TRIES && self.asked.is_none_or(|at| at.elapsed() > COVER_AGAIN) {
            self.tries += 1;
            self.asked = Some(Instant::now());
            // A referência "ágil" é a forma do Windows de levar o objeto do player para outra thread.
            if let Some(picture) = picture().and_then(|p| AgileReference::new(&p).ok()) {
                let (slot, name) = (self.file.clone(), kage_core::wallpaper_id(Path::new(song)));
                std::thread::spawn(move || {
                    if let Some(file) = picture.resolve().ok().and_then(|p| save_cover(&p, &name)) {
                        *lock(&slot) = Some(file);
                    }
                });
            }
        }
        ready
    }
}

/// `%TEMP%\Kage\capa-<música>`: fica só a da música de agora.
fn save_cover(picture: &IRandomAccessStreamReference, name: &str) -> Option<PathBuf> {
    let stream = picture.OpenReadAsync().ok()?.join().ok()?;
    let size = u32::try_from(stream.Size().ok()?).ok().filter(|s| (1..=COVER_MAX).contains(s))?;
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let read = reader.LoadAsync(size).ok()?.join().ok()?;
    let mut bytes = vec![0u8; read as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    let folder = std::env::temp_dir().join("Kage");
    std::fs::create_dir_all(&folder).ok()?;
    let file = folder.join(format!("capa-{name}"));
    for old in std::fs::read_dir(&folder).ok()?.flatten().map(|e| e.path()) {
        if old != file && old.file_name().is_some_and(|n| n.to_string_lossy().starts_with("capa-")) {
            let _ = std::fs::remove_file(old);
        }
    }
    std::fs::write(&file, bytes).ok()?;
    Some(file)
}

impl MediaSource {
    /// O que está tocando agora, com a posição em dia.
    pub fn snapshot(&self) -> Option<NowPlaying> {
        let now = Instant::now();
        let settling = self.settle.get().is_some_and(|until| now < until);
        let refresh = if settling { QUICK_REFRESH } else { REFRESH };
        if let Some((at, info)) = self.last.borrow().as_ref()
            && now.duration_since(*at) < refresh
        {
            return moved(info, now.duration_since(*at));
        }
        let mut info = self.read();
        match (self.expected.get(), info.as_mut()) {
            // O player ainda não mudou: mostra o que o botão pediu até ele confirmar.
            (Some(state), Some(n)) if settling && n.state != state => n.state = state,
            _ => self.expected.set(None),
        }
        if !settling {
            self.settle.set(None);
        }
        *self.last.borrow_mut() = Some((now, info.clone()));
        info
    }

    /// Manda o comando ao player que está tocando. Sem player, não faz nada.
    pub fn command(&self, command: MediaCommand) {
        let Some(session) = self.session() else { return };
        let request = match command {
            MediaCommand::PlayPause => session.TryTogglePlayPauseAsync(),
            MediaCommand::Play => session.TryPlayAsync(),
            MediaCommand::Pause => session.TryPauseAsync(),
            MediaCommand::Stop => session.TryStopAsync(),
            MediaCommand::Next => session.TrySkipNextAsync(),
            MediaCommand::Previous => session.TrySkipPreviousAsync(),
            MediaCommand::SetPosition(seconds) => {
                session.TryChangePlaybackPositionAsync((seconds.max(0.0) * TICKS_PER_SECOND) as i64)
            }
        };
        let _ = request.and_then(|op| op.join());
        // O botão troca na hora pelo estado previsto, e as próximas leituras vêm com pressa até o
        // player confirmar.
        let now = Instant::now();
        let mut last = self.last.borrow_mut();
        let current = last.as_ref().and_then(|(at, info)| moved(info, now.duration_since(*at)));
        let expected = match command {
            MediaCommand::PlayPause => current.as_ref().map(|n| if n.state == 1 { 2 } else { 1 }),
            MediaCommand::Play => Some(1),
            MediaCommand::Pause => Some(2),
            MediaCommand::Stop => Some(0),
            _ => None,
        };
        self.expected.set(expected);
        self.settle.set(Some(now + SETTLE));
        *last = Some((
            now,
            current.map(|mut n| {
                if let Some(state) = expected {
                    n.state = state;
                }
                if let MediaCommand::SetPosition(seconds) = command {
                    n.position = seconds.max(0.0);
                }
                n
            }),
        ));
    }

    fn session(&self) -> Option<Session> {
        if !self.opened.replace(true) {
            *self.manager.borrow_mut() = Manager::RequestAsync().and_then(|op| op.join()).ok();
        }
        self.manager.borrow().as_ref()?.GetCurrentSession().ok()
    }

    fn read(&self) -> Option<NowPlaying> {
        let session = self.session()?;
        let properties = session.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
        let timeline = session.GetTimelineProperties().ok()?;
        let state = match session.GetPlaybackInfo().ok()?.PlaybackStatus().ok()? {
            Status::Playing => 1,
            Status::Paused => 2,
            _ => 0,
        };
        let start = timeline.StartTime().map(|t| seconds(t.Duration)).unwrap_or(0.0);
        let duration = (timeline.EndTime().map(|t| seconds(t.Duration)).unwrap_or(0.0) - start).max(0.0);
        let mut position = timeline.Position().map(|t| seconds(t.Duration)).unwrap_or(0.0) - start;
        // O player só atualiza a posição de vez em quando: soma o tempo desde a última vez.
        if state == 1
            && let Ok(updated) = timeline.LastUpdatedTime()
        {
            position = advance(position, seconds(now_filetime() - updated.UniversalTime), duration);
        }
        let text = |value: windows_core::Result<windows_core::HSTRING>| value.map(|s| s.to_string()).unwrap_or_default();
        let (artist, title, album) = (text(properties.Artist()), text(properties.Title()), text(properties.AlbumTitle()));
        let cover = self.cover.borrow_mut().of(&format!("{artist}|{title}|{album}"), || properties.Thumbnail().ok());
        Some(NowPlaying {
            artist,
            title,
            album,
            position: position.max(0.0),
            duration,
            state,
            cover,
        })
    }
}

/// A leitura guardada, com a posição andada pelo tempo que passou desde ela.
fn moved(info: &Option<NowPlaying>, elapsed: Duration) -> Option<NowPlaying> {
    info.clone().map(|mut n| {
        if n.state == 1 {
            n.position = advance(n.position, elapsed.as_secs_f64(), n.duration);
        }
        n
    })
}

fn seconds(ticks: i64) -> f64 {
    ticks as f64 / TICKS_PER_SECOND
}

/// Posição andando `elapsed` segundos, sem passar do fim (transmissão ao vivo não tem fim).
fn advance(position: f64, elapsed: f64, duration: f64) -> f64 {
    let moved = position + elapsed.max(0.0);
    if duration > 0.0 { moved.min(duration) } else { moved }
}

/// Agora no relógio do DateTime do Windows (100 ns desde 1601, UTC).
fn now_filetime() -> i64 {
    let t = unsafe { GetSystemTimeAsFileTime() };
    ((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_advances_but_never_past_the_end() {
        assert_eq!(advance(10.0, 2.5, 200.0), 12.5);
        assert_eq!(advance(199.0, 5.0, 200.0), 200.0);
        assert_eq!(advance(30.0, 5.0, 0.0), 35.0, "ao vivo, sem duração");
        assert_eq!(advance(30.0, -1.0, 200.0), 30.0, "relógio atrasado não volta a música");
    }
}
