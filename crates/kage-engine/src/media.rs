//! Tipos de mídia aceitos e a fonte aberta de cada wallpaper.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows_core::Result;

use crate::gpu::Gpu;
use crate::image::{AnimatedGif, StillImage};
use crate::video::Player;
use crate::web::WebSource;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Video,
    Image,
    Gif,
    /// Página da internet ou vídeo do YouTube.
    Web,
}

pub fn kind_of(path: &Path) -> Option<MediaKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" | "mkv" | "webm" | "mov" | "avi" | "wmv" => Some(MediaKind::Video),
        "png" | "jpg" | "jpeg" | "bmp" | "webp" | "tif" | "tiff" | "jxr" => Some(MediaKind::Image),
        "gif" => Some(MediaKind::Gif),
        kage_core::web::SHORTCUT => Some(MediaKind::Web),
        _ => None,
    }
}

/// Uma mídia aberta. Monitores que mostram o mesmo arquivo dividem a mesma fonte.
pub enum Source {
    Video(VideoSource),
    Still(StillImage),
    Gif(AnimatedGif),
    Web(WebSource),
}

impl Source {
    pub fn open(gpu: &Gpu, path: &Path) -> Result<Self> {
        match kind_of(path) {
            Some(MediaKind::Video) => Ok(Self::Video(VideoSource::open(gpu, path)?)),
            Some(MediaKind::Image) => Ok(Self::Still(StillImage::open(gpu, path)?)),
            Some(MediaKind::Gif) => Ok(Self::Gif(AnimatedGif::open(gpu, path)?)),
            Some(MediaKind::Web) => Ok(Self::Web(WebSource::open(path)?)),
            None => Err(windows_core::Error::new(
                windows::Win32::Foundation::E_INVALIDARG,
                format!("formato não suportado: {}", path.display()),
            )),
        }
    }

    /// Tamanho em pixels; o vídeo só sabe depois de ler o cabeçalho, e o da página pode mudar no caminho.
    pub fn size(&self) -> Option<(u32, u32)> {
        match self {
            Self::Video(v) => v.size(),
            Self::Still(i) => Some(i.size),
            Self::Gif(g) => Some(g.size),
            Self::Web(w) => Some(w.size()),
        }
    }

    /// A página não segura ninguém: ela pode levar segundos para ter imagem, ou não ter nunca.
    pub fn is_ready(&self) -> bool {
        match self {
            Self::Video(v) => v.is_ready(),
            _ => true,
        }
    }
}

/// Quanto esperar o vídeo chegar ao ponto em que parou. Passou disso (arquivo que não aceita
/// salto), toca de onde estiver, para não ficar parado para sempre.
const SEEK_LIMIT: Duration = Duration::from_secs(5);
/// Folga ao comparar tempos de quadro: menos de meio quadro a 120 por segundo.
const FRAME_SLACK: f64 = 0.004;

/// Vídeo que pode soltar o decodificador quando fica muito tempo pausado e voltar de onde parou.
pub struct VideoSource {
    path: PathBuf,
    player: Option<Player>,
    size: Option<(u32, u32)>,
    playing: bool,
    start_pending: bool,
    /// Tempo do último quadro que foi para a tela, em segundos.
    shown_at: f64,
    /// Ponto a retomar depois de reabrir; fica até o quadro dele aparecer.
    resume_at: Option<f64>,
    resumed: Instant,
    /// Voltar ao começo com o decodificador aberto, que está no ponto em que parou.
    rewind: bool,
    /// Velocidade escolhida no "Customizar" (1 = normal).
    pub rate: f64,
    /// Som, de 0 (mudo) a 1. Vale a partir do próximo `tick`, também no decodificador reaberto.
    pub volume: f64,
}

impl VideoSource {
    fn open(gpu: &Gpu, path: &Path) -> Result<Self> {
        Ok(Self {
            path: path.to_path_buf(),
            player: Some(Player::open(gpu, path)?),
            size: None,
            playing: false,
            start_pending: false,
            shown_at: 0.0,
            resume_at: None,
            resumed: Instant::now(),
            rewind: false,
            rate: 1.0,
            volume: 0.0,
        })
    }

    pub fn player(&self) -> Option<&Player> {
        self.player.as_ref()
    }

    /// O reprodutor, se a imagem dele é a deste ponto do vídeo: reaberto, ele mostra o começo do arquivo até
    /// chegar aonde estava.
    pub fn current(&self) -> Option<&Player> {
        self.player.as_ref().filter(|_| self.resume_at.is_none())
    }

    pub fn is_ready(&self) -> bool {
        self.player.as_ref().is_none_or(Player::is_ready)
    }

    pub fn size(&self) -> Option<(u32, u32)> {
        self.size.or_else(|| self.player.as_ref()?.video_size())
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn is_released(&self) -> bool {
        self.player.is_none()
    }

    pub fn resume_position(&self) -> f64 {
        self.resume_at.unwrap_or(self.shown_at)
    }

    pub fn set_playing(&mut self, gpu: &Gpu, play: bool) -> Result<()> {
        if play == self.playing {
            return Ok(());
        }
        self.playing = play;
        if play {
            if self.player.is_none() {
                self.player = Some(Player::open(gpu, &self.path)?);
            }
            // Começa no `tick`, quando o arquivo estiver pronto.
            self.start_pending = true;
        } else {
            self.start_pending = false;
            if let Some(player) = &self.player {
                player.pause()?;
            }
        }
        Ok(())
    }

    /// Cala na hora, sem esperar o próximo `tick`.
    pub fn silence(&mut self) {
        self.volume = 0.0;
        self.sync_volume();
    }

    fn sync_volume(&self) {
        let Some(player) = &self.player else { return };
        // Até o ponto certo aparecer, o som também espera: seria o de um trecho que não se vê.
        let volume = if self.resume_at.is_some() { 0.0 } else { self.volume };
        // Um problema no som não derruba o wallpaper.
        if let Err(e) = player.set_volume(volume) {
            crate::log(&format!("Não mudou o volume do wallpaper: {e}"));
        }
    }

    /// Volta ao começo: agora, se está tocando, ou quando for tocar de novo.
    pub fn restart(&mut self) {
        if self.resume_position() <= 0.0 {
            return;
        }
        // Solto, o decodificador reabre no começo do arquivo de qualquer jeito.
        self.rewind = self.player.is_some();
        self.resume_at = Some(0.0);
        self.start_pending = self.playing;
    }

    /// Solta o decodificador e a memória dele, guardando a posição. Só vale pausado.
    pub fn release(&mut self) -> bool {
        if self.playing {
            return false;
        }
        if self.player.take().is_none() {
            return false;
        }
        // Coberto de novo antes de chegar ao ponto anterior: ele continua valendo.
        self.resume_at.get_or_insert(self.shown_at);
        self.rewind = false;
        true
    }

    /// Avança a fonte. Devolve true quando há quadro novo para desenhar.
    pub fn tick(&mut self) -> Result<bool> {
        let Some(player) = &self.player else { return Ok(false) };
        if let Some(hr) = player.error() {
            return Err(windows_core::Error::new(hr, "erro durante a reprodução"));
        }
        self.sync_volume();
        if self.start_pending && player.is_ready() {
            if self.size.is_none() {
                self.size = player.video_size();
            }
            if let Some(at) = self.resume_at.filter(|at| *at > 0.0 || self.rewind) {
                player.seek(at)?;
            }
            player.play()?;
            if self.rate != 1.0 {
                player.set_rate(self.rate)?;
            }
            self.start_pending = false;
            self.resumed = Instant::now();
        }
        if !self.playing || self.start_pending {
            return Ok(false);
        }
        let Some(time) = player.new_frame() else { return Ok(false) };
        // Reaberto, o vídeo entrega o começo do arquivo até o salto terminar. Mostrar esse quadro
        // fazia a imagem ir e voltar, como se encaixasse de novo: a tela continua com o último.
        if before_resume(self.resume_at, time) && self.resumed.elapsed() < SEEK_LIMIT {
            return Ok(false);
        }
        self.resume_at = None;
        self.shown_at = time;
        Ok(true)
    }
}

fn before_resume(resume_at: Option<f64>, time: f64) -> bool {
    resume_at.is_some_and(|at| time + FRAME_SLACK < at)
}

impl AnimatedGif {
    /// Pausar o GIF é só parar de avançar; ao voltar, o relógio recomeça de agora.
    pub fn set_playing(&mut self, play: bool, now: Instant) {
        if play && !self.playing {
            self.restart_clock(now);
        }
        self.playing = play;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_before_the_resume_point_stay_off_the_screen() {
        assert!(before_resume(Some(7.1), 0.0), "o começo do arquivo não aparece");
        assert!(before_resume(Some(7.1), 7.066));
        assert!(!before_resume(Some(7.1), 7.1), "o mesmo quadro que já estava na tela");
        assert!(!before_resume(Some(7.1), 7.133));
        assert!(!before_resume(None, 0.0), "primeira abertura ou volta ao começo do laço");
    }

    /// Vídeo com o decodificador solto, que não precisa de placa de vídeo.
    fn released(shown_at: f64, resume_at: Option<f64>) -> VideoSource {
        VideoSource {
            path: PathBuf::new(),
            player: None,
            size: None,
            playing: false,
            start_pending: false,
            shown_at,
            resume_at,
            resumed: Instant::now(),
            rewind: false,
            rate: 1.0,
            volume: 0.0,
        }
    }

    #[test]
    fn restarting_forgets_where_the_video_stopped() {
        for mut video in [released(50.0, Some(50.0)), released(50.0, None), released(0.0, Some(7.1))] {
            video.restart();
            assert_eq!(video.resume_position(), 0.0);
            assert!(!before_resume(video.resume_at, 0.0), "o começo do arquivo aparece");
            assert!(!video.rewind, "o decodificador reaberto já está no começo");
        }
    }

    #[test]
    fn detects_kind_by_extension_ignoring_case() {
        assert_eq!(kind_of(Path::new("a/katana.MP4")), Some(MediaKind::Video));
        assert_eq!(kind_of(Path::new("fundo.webp")), Some(MediaKind::Image));
        assert_eq!(kind_of(Path::new("chuva.gif")), Some(MediaKind::Gif));
        assert_eq!(kind_of(Path::new("exemplo.com.URL")), Some(MediaKind::Web));
        assert_eq!(kind_of(Path::new("leia.txt")), None);
        assert_eq!(kind_of(Path::new("sem-extensao")), None);
    }
}
