//! A cena que sai da tela numa troca de wallpaper. Ela continua tocando até a nova ter o que
//! mostrar: sem isso, o papel de parede do Windows aparecia por um instante a cada troca.

use std::path::{Path, PathBuf};
use std::time::Instant;

use windows::Win32::Foundation::{HWND, RECT};
use windows_core::Result;

use crate::desktop;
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

    /// Onde está a mídia deste arquivo com este ajuste, se a cena nova puder continuar com ela. Uma página continua
    /// com qualquer ajuste: abrir de novo leva segundos, e ela muda de velocidade sem parar.
    pub fn find(&self, file: &Path, look: &kage_core::Look) -> Option<usize> {
        self.slots.iter().position(|s| {
            s.file == file && s.source.as_ref().is_some_and(|m| s.look == *look || matches!(m, Source::Web(_)))
        })
    }

    /// Entrega a mídia para a cena nova: o vídeo segue de onde está, sem voltar ao começo.
    pub fn take(&mut self, slot: usize) -> Option<Source> {
        self.slots.get_mut(slot)?.source.take()
    }

    /// Fica muda: a nova já vai tocar, e dois sons juntos não podem.
    pub fn silence(&mut self) {
        for slot in &mut self.slots {
            match &mut slot.source {
                Some(Source::Video(video)) => video.silence(),
                Some(Source::Web(web)) => web.silence(),
                _ => {}
            }
        }
    }

    /// Continua tocando enquanto a cena nova se prepara. Um erro aqui não importa: ela está saindo.
    pub fn tick(&mut self, gpu: &Gpu) {
        for (i, slot) in self.slots.iter_mut().enumerate() {
            let changed = match &mut slot.source {
                Some(Source::Video(video)) => video.tick().unwrap_or(false),
                Some(Source::Gif(gif)) => gif.advance(Instant::now()).unwrap_or(false),
                Some(Source::Web(web)) => web.tick(gpu, Instant::now()).unwrap_or(false),
                _ => false,
            };
            let Some(source) = slot.source.as_ref().filter(|_| changed) else { continue };
            for s in self.surfaces.iter_mut().filter(|s| s.source == i) {
                let _ = match source {
                    Source::Video(video) => video.player().map_or(Ok(()), |player| s.draw_video(gpu, player)),
                    Source::Gif(gif) => s.draw_bitmap(gpu, Some(&gif.bitmap), gif.size),
                    Source::Web(web) => web.picture().map_or(Ok(()), |(bitmap, size)| s.draw_bitmap(gpu, Some(bitmap), size)),
                    Source::Still(_) => Ok(()),
                };
            }
        }
    }

    /// O que este monitor mostra agora, para a cena nova aparecer por cima aos poucos. `None` se a
    /// mídia foi para a cena nova (a imagem já é a mesma) ou se o vídeo soltou o decodificador.
    pub fn snapshot(&mut self, gpu: &Gpu, monitor: RECT) -> Result<Option<Snapshot>> {
        let Some(s) = self.surfaces.iter_mut().find(|s| s.monitor.rect == monitor) else { return Ok(None) };
        // A mídia dela nunca chegou a aparecer: a tela ainda mostra o que veio antes.
        if let Some(held) = s.release_held() {
            return Ok(Some(held));
        }
        let Some(source) = self.slots.get(s.source).and_then(|slot| slot.source.as_ref()) else { return Ok(None) };
        picture(gpu, s, source)
    }

    /// Se a cena tem a janela deste monitor.
    pub fn covers(&self, monitor: RECT) -> bool {
        self.surfaces.iter().any(|s| s.monitor.rect == monitor && s.is_alive())
    }

    /// Entrega a janela deste monitor para a cena nova.
    pub fn screen(&mut self, monitor: RECT) -> Option<Screen> {
        self.surfaces.iter_mut().find(|s| s.monitor.rect == monitor)?.give_up()
    }

    /// O protetor de tela saiu: volta às janelas atrás dos ícones, já com a imagem deste momento. Devolve o que era
    /// dele.
    pub fn uncover(&mut self, gpu: &Gpu) -> Vec<Screen> {
        let mut covers = Vec::new();
        for s in &mut self.surfaces {
            let Some(cover) = s.uncover() else { continue };
            covers.push(cover);
            if let Some(source) = self.slots.get(s.source).and_then(|slot| slot.source.as_ref()) {
                let _ = s.show_now(gpu, source);
            }
        }
        covers
    }

    /// Se sobrou janela que a cena nova não quis: ao sair, o papel de parede do Windows precisa ser
    /// redesenhado naquele monitor. Janela que já morreu com a camada dela não deixa nada para trás.
    pub fn uncovers(&self) -> bool {
        self.surfaces.iter().any(Surface::is_alive)
    }
}

/// A imagem que a tela mostra agora, com o encaixe e as cores dela, sem a passagem de um wallpaper para o
/// outro. `None` se o vídeo soltou o decodificador ou ainda não voltou ao ponto em que estava, ou se a
/// página ainda não abriu.
pub fn picture(gpu: &Gpu, s: &mut Surface, source: &Source) -> Result<Option<Snapshot>> {
    let picture = match source {
        Source::Video(video) => {
            let Some(player) = video.current() else { return Ok(None) };
            let picture = s.blank(gpu)?;
            s.compose_video(gpu, player, &picture.texture)?;
            picture
        }
        Source::Still(img) => {
            let picture = s.blank(gpu)?;
            s.compose_bitmap(gpu, Some(&img.bitmap), img.size, &picture.texture)?;
            picture
        }
        Source::Gif(gif) => {
            let picture = s.blank(gpu)?;
            s.compose_bitmap(gpu, Some(&gif.bitmap), gif.size, &picture.texture)?;
            picture
        }
        Source::Web(web) => {
            let Some((bitmap, size)) = web.picture() else { return Ok(None) };
            let picture = s.blank(gpu)?;
            s.compose_bitmap(gpu, Some(bitmap), size, &picture.texture)?;
            picture
        }
    };
    Ok(Some(picture))
}

/// Janelas novas na camada de agora, com as mesmas mídias: o vídeo segue de onde está. Marca em `drawn`
/// quais já têm imagem (a de um vídeo sem decodificador vem depois).
pub fn hang_again(gpu: &Gpu, surfaces: &mut [Surface], sources: &[Source], drawn: &mut [bool]) -> Result<HWND> {
    let workerw = desktop::find_workerw()?;
    for (s, drawn) in surfaces.iter_mut().zip(drawn) {
        s.hang_again(gpu, workerw)?;
        // Com o protetor de tela por cima, a janela dele pode sumir neste instante: a cena não acaba por isso.
        *drawn = s.show_now(gpu, &sources[s.source]).unwrap_or(false);
    }
    Ok(workerw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web::WebSource;

    #[test]
    fn a_page_goes_on_with_another_look_and_only_once() {
        let file = std::env::temp_dir().join(format!("kage-cena-{}.url", std::process::id()));
        std::fs::write(&file, "[InternetShortcut]\r\nURL=https://exemplo.com/\r\n").unwrap();
        let look = kage_core::Look::default();
        let page = Source::Web(WebSource::open(&file).unwrap());
        let mut scene = Scene::new(Vec::new(), vec![(file.clone(), look, page)]);
        let faster = kage_core::Look { speed: 150.0, brightness: 80.0, ..look };
        assert_eq!(scene.find(&file, &faster), Some(0), "velocidade e cor não recarregam a página");
        assert_eq!(scene.find(Path::new("outra.url"), &look), None);
        assert!(scene.take(0).is_some());
        assert_eq!(scene.find(&file, &look), None, "já foi para a cena nova");
        std::fs::write(&file, "nada").unwrap();
        assert!(WebSource::open(&file).is_err(), "atalho estragado: um arquivo que não abre");
        let _ = std::fs::remove_file(&file);
    }
}
