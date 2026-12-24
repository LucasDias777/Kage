//! A cena que sai da tela numa troca de wallpaper. Ela continua tocando até a nova ter o que
//! mostrar: sem isso, o papel de parede do Windows aparecia por um instante a cada troca.

use std::path::{Path, PathBuf};
use std::time::Instant;

use windows::Win32::Foundation::RECT;
use windows_core::Result;

use crate::gpu::Gpu;
use crate::media::Source;
use crate::surface::{Screen, Snapshot, Surface};

/// Uma mídia aberta e o que a identifica: o arquivo e o ajuste do "Customizar".
pub struct Slot {
    pub file: PathBuf,
    pub look: kage_core::Look,
    /// `None` depois que a cena nova a levou.
    source: Option<Source>,
}

pub struct Scene {
    surfaces: Vec<Surface>,
    slots: Vec<Slot>,
}

impl Scene {
    pub fn new(surfaces: Vec<Surface>, sources: Vec<(PathBuf, kage_core::Look, Source)>) -> Self {
        let slots = sources.into_iter().map(|(file, look, source)| Slot { file, look, source: Some(source) }).collect();
        Self { surfaces, slots }
    }

    /// Onde está a mídia deste arquivo com este ajuste, se a cena nova puder continuar com ela.
    pub fn find(&self, file: &Path, look: &kage_core::Look) -> Option<usize> {
        self.slots.iter().position(|s| s.source.is_some() && s.file == file && s.look == *look)
    }

    /// Entrega a mídia para a cena nova: o vídeo segue de onde está, sem voltar ao começo.
    pub fn take(&mut self, slot: usize) -> Option<Source> {
        self.slots.get_mut(slot)?.source.take()
    }

    /// Continua tocando enquanto a cena nova se prepara. Um erro aqui não importa: ela está saindo.
    pub fn tick(&mut self, gpu: &Gpu) {
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let changed = match &mut slot.source {
                Some(Source::Video(video)) => video.tick().unwrap_or(false),
                Some(Source::Gif(gif)) => gif.advance(Instant::now()).unwrap_or(false),
                _ => false,
            };
            let Some(source) = slot.source.as_ref().filter(|_| changed) else { continue };
            for s in self.surfaces.iter_mut().filter(|s| s.source == i) {
                let _ = match source {
                    Source::Video(video) => video.player().map_or(Ok(()), |player| s.draw_video(gpu, player)),
                    Source::Gif(gif) => s.draw_bitmap(gpu, Some(&gif.bitmap), gif.size),
                    Source::Still(_) => Ok(()),
                };
            }
        }
    }

    /// O que este monitor mostra agora, para a cena nova aparecer por cima aos poucos. `None` se a
    /// mídia foi para a cena nova (a imagem já é a mesma) ou se o vídeo soltou o decodificador.
    pub fn snapshot(&mut self, gpu: &Gpu, monitor: RECT) -> Result<Option<Snapshot>> {
        let Some(s) = self.surfaces.iter_mut().find(|s| s.monitor.rect == monitor) else { return Ok(None) };
        let Some(source) = self.slots.get(s.source).and_then(|slot| slot.source.as_ref()) else { return Ok(None) };
        let picture = s.blank(gpu)?;
        match source {
            Source::Video(video) => match video.player() {
                Some(player) => s.compose_video(gpu, player, &picture.texture)?,
                None => return Ok(None),
            },
            Source::Still(img) => s.compose_bitmap(gpu, Some(&img.bitmap), img.size, &picture.texture)?,
            Source::Gif(gif) => s.compose_bitmap(gpu, Some(&gif.bitmap), gif.size, &picture.texture)?,
        }
        Ok(Some(picture))
    }

    /// Se a cena tem a janela deste monitor.
    pub fn covers(&self, monitor: RECT) -> bool {
        self.surfaces.iter().any(|s| s.monitor.rect == monitor && s.is_alive())
    }

    /// Entrega a janela deste monitor para a cena nova.
    pub fn screen(&mut self, monitor: RECT) -> Option<Screen> {
        self.surfaces.iter_mut().find(|s| s.monitor.rect == monitor)?.give_up()
    }

    /// Se sobrou janela que a cena nova não quis: ao sair, o papel de parede do Windows precisa ser
    /// redesenhado naquele monitor.
    pub fn uncovers(&self) -> bool {
        self.surfaces.iter().any(|s| !s.is_waiting())
    }
}
