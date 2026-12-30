//! Fotos das grades: as miniaturas dos wallpapers e as prévias das skins.
//!
//! Quem abre o arquivo e reduz a foto são linhas de execução próprias, e o card recebe a imagem no
//! tamanho exato dele. A rolagem nunca espera o disco, e desenhar vira só copiar. A foto que ainda
//! não chegou deixa o card com a cor de fundo, e só esse card é refeito quando ela chega.

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::SystemTime;

use image::imageops::FilterType;
use image::{DynamicImage, ImageReader, RgbaImage};
use slint::{Image, Model, ModelNotify, ModelRc, ModelTracker, Rgb8Pixel, Rgba8Pixel, SharedPixelBuffer};

/// Onde a foto aparece.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Frame {
    Wallpaper,
    Skin,
    /// Card pequeno do diálogo Carrossel.
    Pick,
    /// Um tamanho certo, em pontos: os exemplos do diálogo Carrossel.
    Exact(u16, u16),
}

/// Fundo das prévias de skin (`Theme.preview`). A prévia sai já pintada sobre ele.
const PREVIEW_BACKGROUND: [u8; 3] = [0x1a, 0x1a, 0x1a];

/// Menor largura de um card. Na grade eles crescem até ocupar a fileira inteira.
const CARD: f32 = 270.0;

/// Tamanho em que as fotos aparecem agora: a largura dos cards das grades e a escala da tela.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Look {
    card: f32,
    scale: f32,
}

impl Frame {
    /// Tamanho no card, em pontos (as mesmas contas do .slint).
    fn size(self, card: f32) -> (f32, f32) {
        let picture = (card * 152.0 / 270.0).round();
        match self {
            Self::Wallpaper => (card, picture),
            Self::Skin => (card - 24.0, picture - 44.0),
            Self::Pick => (125.0, 80.0),
            Self::Exact(w, h) => (f32::from(w), f32::from(h)),
        }
    }

    fn pixels(self, look: Look) -> (u32, u32) {
        let (w, h) = self.size(look.card);
        (((w * look.scale).round() as u32).max(1), ((h * look.scale).round() as u32).max(1))
    }
}

/// O que o card mostra.
pub enum Picture {
    Ready(Image),
    /// Ainda sendo aberta.
    Waiting,
    /// O arquivo não existe (a miniatura está sendo gerada) ou não abre.
    Missing,
}

type Key = (Arc<Path>, Frame);

/// Fotos prontas guardadas. Uma tela 4K cheia de cards usa uns 16 MB; o resto é folga para voltar
/// sem abrir de novo.
const MAX_BYTES: usize = 32 * 1024 * 1024;

struct Stored {
    image: Option<Image>,
    /// Tamanho em que foi feita. Mudou o card, ela serve esticada até a nova chegar.
    pixels: (u32, u32),
    modified: Option<SystemTime>,
    bytes: usize,
    used: u64,
    /// Última rodada em que a data do arquivo foi conferida.
    round: u64,
}

struct Shelf {
    stored: HashMap<Key, Stored>,
    asked: HashSet<Key>,
    bytes: usize,
    clock: u64,
    round: u64,
    look: Look,
    galleries: Vec<Weak<dyn Arrivals>>,
}

impl Default for Shelf {
    fn default() -> Self {
        Self { stored: HashMap::new(), asked: HashSet::new(), bytes: 0, clock: 0, round: 0, look: Look { card: CARD, scale: 1.0 }, galleries: Vec::new() }
    }
}

thread_local! {
    static SHELF: RefCell<Shelf> = RefCell::default();
}

impl Shelf {
    /// A foto como está agora; o que faltar é pedido, e a galeria fica sabendo quando chegar.
    fn get(&mut self, key: &Key) -> Picture {
        self.clock += 1;
        let Some(stored) = self.stored.get_mut(key) else {
            self.ask(key, None, true);
            return Picture::Waiting;
        };
        stored.used = self.clock;
        let picture = stored.image.clone().map_or(Picture::Missing, Picture::Ready);
        if stored.image.is_some() && stored.pixels != key.1.pixels(self.look) {
            self.ask(key, None, true);
        } else if stored.round != self.round {
            stored.round = self.round;
            let known = stored.modified;
            self.ask(key, Some(known), true);
        }
        picture
    }

    fn ask(&mut self, key: &Key, known: Option<Option<SystemTime>>, now: bool) {
        if self.asked.insert(key.clone()) {
            workers().push(Job { key: key.clone(), pixels: key.1.pixels(self.look), known }, now);
        } else if now {
            // Pedida quando ainda estava longe: agora está à vista.
            workers().hurry(key);
        }
    }

    /// Guarda o que chegou. Verdadeiro quando o card muda.
    fn receive(&mut self, done: Done) -> bool {
        self.asked.remove(&done.key);
        let Outcome::Developed { modified, pixels } = done.outcome else {
            // Largada na fila sem abrir: se o card ainda está à vista, ele pede de novo.
            return !self.stored.contains_key(&done.key);
        };
        // O card mudou de tamanho no meio do caminho: ele pede de novo.
        let size = done.key.1.pixels(self.look);
        if pixels.as_ref().is_some_and(|p| (p.width(), p.height()) != size) {
            return true;
        }
        self.clock += 1;
        let bytes = pixels.as_ref().map_or(0, |p| p.as_bytes().len());
        let stored = Stored { image: pixels.map(Image::from_rgb8), pixels: size, modified, bytes, used: self.clock, round: self.round };
        self.bytes += bytes;
        if let Some(old) = self.stored.insert(done.key, stored) {
            self.bytes -= old.bytes;
        }
        self.make_room(MAX_BYTES);
        true
    }

    /// Passou do limite: saem as que não aparecem há mais tempo.
    fn make_room(&mut self, limit: usize) {
        if self.bytes <= limit {
            return;
        }
        let mut oldest: Vec<(u64, Key)> = self.stored.iter().filter(|(_, s)| s.bytes > 0).map(|(k, s)| (s.used, k.clone())).collect();
        oldest.sort_unstable_by_key(|(used, _)| *used);
        // Abre folga de uma vez, para não ordenar tudo a cada foto que chega.
        for (_, key) in oldest {
            if self.bytes <= limit / 8 * 7 {
                break;
            }
            if let Some(gone) = self.stored.remove(&key) {
                self.bytes -= gone.bytes;
            }
        }
    }
}

/// Algo pode ter mudado no disco: a data de cada foto à vista é conferida mais uma vez, por fora.
pub fn look_again() {
    SHELF.with_borrow_mut(|s| s.round += 1);
}

/// O arquivo acabou de ser gravado: quem o mostra pega a versão nova.
pub fn changed(path: &Path) {
    look_again();
    notify(|g| g.arrived(path));
}

/// Escala da tela (125% = 1,25). Mudou, as fotos são refeitas no tamanho novo.
pub fn set_scale(scale: f32) {
    set_look(|look| look.scale = scale);
}

/// Largura dos cards das grades. Mudou, as fotos são refeitas; até lá valem as que já estão lá.
pub fn set_card(width: f32) {
    set_look(|look| look.card = width.max(CARD));
}

fn set_look(change: impl Fn(&mut Look)) {
    let changed = SHELF.with_borrow_mut(|s| {
        let before = s.look;
        change(&mut s.look);
        s.look != before
    });
    if changed {
        notify(|g| g.all_changed());
    }
}

/// Avisa as galerias que ainda estão na tela.
fn notify(tell: impl Fn(&dyn Arrivals)) {
    let alive: Vec<Rc<dyn Arrivals>> = SHELF.with_borrow_mut(|s| {
        s.galleries.retain(|g| g.strong_count() > 0);
        s.galleries.iter().filter_map(Weak::upgrade).collect()
    });
    alive.iter().for_each(|g| tell(g.as_ref()));
}

/// Na linha da tela: recebe o que as outras terminaram.
fn deliver() {
    let done = std::mem::take(&mut *workers().done.lock().unwrap());
    let arrived: Vec<Arc<Path>> = SHELF.with_borrow_mut(|s| {
        done.into_iter().filter_map(|d| { let path = d.key.0.clone(); s.receive(d).then_some(path) }).collect()
    });
    if !arrived.is_empty() {
        notify(|g| arrived.iter().for_each(|path| g.arrived(path)));
    }
}

// ---------- galeria ----------

/// Item de lista com foto.
pub trait Pictured: Clone + 'static {
    /// O mesmo card, sem contar a foto.
    fn same(&self, other: &Self) -> bool;
    fn show(&mut self, picture: Picture);
}

trait Arrivals {
    fn arrived(&self, path: &Path);
    fn all_changed(&self);
}

/// Lista de cards com foto. A foto só é pedida quando o card aparece. A lista não muda depois de
/// criada: cada atualização da janela põe outra no lugar.
pub struct Gallery<T: Pictured> {
    frame: Frame,
    rows: Vec<(Arc<Path>, T)>,
    places: OnceCell<HashMap<Arc<Path>, usize>>,
    changes: ModelNotify,
}

/// Põe a lista na tela, se ela mudou. Igual, os cards ficam quietos e só as fotos são conferidas.
pub fn show<T: Pictured>(shown: &ModelRc<T>, frame: Frame, rows: impl Iterator<Item = (PathBuf, T)>, set: impl FnOnce(ModelRc<T>)) {
    let rows: Vec<(Arc<Path>, T)> = rows.map(|(path, item)| (Arc::from(path), item)).collect();
    let is_same = |gallery: &&Gallery<T>| {
        gallery.rows.len() == rows.len() && gallery.rows.iter().zip(&rows).all(|((path, item), (new_path, new))| path == new_path && item.same(new))
    };
    match shown.as_any().downcast_ref::<Gallery<T>>().filter(is_same) {
        Some(gallery) => gallery.check(),
        None => set(Gallery::model(frame, rows)),
    }
}

/// Fotos que vão aparecer se a pessoa for em frente: entram no fim da fila.
pub fn ahead(frame: Frame, paths: impl Iterator<Item = PathBuf>) {
    SHELF.with_borrow_mut(|s| {
        for key in paths.map(|path| (Arc::from(path), frame)) {
            if !s.stored.contains_key(&key) {
                s.ask(&key, None, false);
            }
        }
    });
}

impl<T: Pictured> Gallery<T> {
    fn model(frame: Frame, rows: Vec<(Arc<Path>, T)>) -> ModelRc<T> {
        let gallery = Rc::new(Self { frame, rows, places: OnceCell::new(), changes: ModelNotify::default() });
        let weak: Weak<dyn Arrivals> = Rc::downgrade(&gallery) as Weak<dyn Arrivals>;
        SHELF.with_borrow_mut(|s| s.galleries.push(weak));
        ModelRc::from(gallery)
    }

    /// A data de cada foto que já está pronta é conferida de novo, por fora.
    fn check(&self) {
        SHELF.with_borrow_mut(|s| {
            for (path, _) in &self.rows {
                let key = (path.clone(), self.frame);
                if s.stored.get(&key).is_some_and(|stored| stored.round != s.round) {
                    s.get(&key);
                }
            }
        });
    }

    /// Adianta as fotos em volta do que está à vista, para a rolagem achar tudo pronto.
    fn prepare(&self, shown: Range<usize>) {
        let len = shown.len();
        let around = (shown.end..shown.end + len).chain((shown.start.saturating_sub(len)..shown.start).rev());
        SHELF.with_borrow_mut(|s| {
            for (path, _) in around.filter_map(|row| self.rows.get(row)) {
                let key = (path.clone(), self.frame);
                if !s.stored.contains_key(&key) {
                    s.ask(&key, None, false);
                }
            }
        });
    }
}

/// A grade parou noutra fileira.
pub fn prepare<T: Pictured>(model: &ModelRc<T>, first: i32, count: i32) {
    if let Some(gallery) = model.as_any().downcast_ref::<Gallery<T>>() {
        let first = first.max(0) as usize;
        gallery.prepare(first..first + count.max(0) as usize);
    }
}

impl<T: Pictured> Arrivals for Gallery<T> {
    fn arrived(&self, path: &Path) {
        let places = self.places.get_or_init(|| self.rows.iter().enumerate().map(|(row, (path, _))| (path.clone(), row)).collect());
        if let Some(row) = places.get(path) {
            self.changes.row_changed(*row);
        }
    }

    fn all_changed(&self) {
        self.changes.reset();
    }
}

impl<T: Pictured> Model for Gallery<T> {
    type Data = T;

    fn row_count(&self) -> usize {
        self.rows.len()
    }

    fn row_data(&self, row: usize) -> Option<T> {
        let (path, item) = self.rows.get(row)?;
        let mut item = item.clone();
        item.show(SHELF.with_borrow_mut(|s| s.get(&(path.clone(), self.frame))));
        Some(item)
    }

    fn model_tracker(&self) -> &dyn ModelTracker {
        &self.changes
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

// ---------- quem abre as fotos ----------

struct Job {
    key: Key,
    pixels: (u32, u32),
    /// Data da foto que a janela já tem: igual, não precisa abrir.
    known: Option<Option<SystemTime>>,
}

struct Done {
    key: Key,
    outcome: Outcome,
}

enum Outcome {
    Developed { modified: Option<SystemTime>, pixels: Option<SharedPixelBuffer<Rgb8Pixel>> },
    /// A que a janela tem ainda vale, ou a rolagem já passou dela.
    Nothing,
}

#[derive(Default)]
struct Workers {
    jobs: Mutex<Vec<Job>>,
    more: Condvar,
    done: Mutex<Vec<Done>>,
}

/// Pedidos esperando. Numa rolagem comprida os mais antigos já passaram.
const MAX_JOBS: usize = 400;

fn workers() -> &'static Workers {
    static WORKERS: OnceLock<Workers> = OnceLock::new();
    static STARTED: OnceLock<()> = OnceLock::new();
    let workers = WORKERS.get_or_init(Workers::default);
    STARTED.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
        for _ in 0..(cores / 2).clamp(1, 4) {
            std::thread::spawn(move || workers.work());
        }
    });
    workers
}

impl Workers {
    /// O que está à vista (`now`) passa na frente; o adiantado espera no fim da fila.
    fn push(&self, job: Job, now: bool) {
        let mut jobs = self.jobs.lock().unwrap();
        if now { jobs.push(job) } else { jobs.insert(0, job) }
        let passed: Vec<Job> = if jobs.len() > MAX_JOBS { jobs.drain(..MAX_JOBS / 4).collect() } else { Vec::new() };
        drop(jobs);
        self.more.notify_one();
        for job in passed {
            self.finish(Done { key: job.key, outcome: Outcome::Nothing });
        }
    }

    /// Passa para a frente um pedido que ainda espera.
    fn hurry(&self, key: &Key) {
        let mut jobs = self.jobs.lock().unwrap();
        if let Some(place) = jobs.iter().rposition(|job| job.key == *key).filter(|place| place + 1 < jobs.len()) {
            let job = jobs.remove(place);
            jobs.push(job);
        }
    }

    fn work(&self) {
        loop {
            let mut jobs = self.jobs.lock().unwrap();
            let job = loop {
                match jobs.pop() {
                    Some(job) => break job,
                    None => jobs = self.more.wait(jobs).unwrap(),
                }
            };
            drop(jobs);
            let modified = std::fs::metadata(&job.key.0).and_then(|m| m.modified()).ok();
            let outcome = if job.known == Some(modified) {
                Outcome::Nothing
            } else {
                let pixels = modified.and_then(|_| develop(&job.key.0, job.key.1, job.pixels));
                Outcome::Developed { modified, pixels }
            };
            self.finish(Done { key: job.key, outcome });
        }
    }

    /// Um aviso só para a tela, por mais fotos que terminem até ela atender.
    fn finish(&self, done: Done) {
        let mut waiting = self.done.lock().unwrap();
        waiting.push(done);
        if waiting.len() == 1 {
            drop(waiting);
            let _ = slint::invoke_from_event_loop(deliver);
        }
    }
}

/// Abre a foto e deixa pronta para o card: no tamanho dele e sem transparência.
fn develop(path: &Path, frame: Frame, (w, h): (u32, u32)) -> Option<SharedPixelBuffer<Rgb8Pixel>> {
    let picture = ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let ready = match frame {
        Frame::Skin => inside(&on_background(picture.into_rgba8()), w, h),
        _ => picture.resize_to_fill(w, h, FilterType::Triangle).into_rgb8(),
    };
    Some(SharedPixelBuffer::clone_from_slice(ready.as_raw(), w, h))
}

/// Pinta a prévia sobre o fundo do card.
fn on_background(mut picture: RgbaImage) -> DynamicImage {
    for pixel in picture.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for (channel, background) in PREVIEW_BACKGROUND.iter().enumerate() {
            pixel[channel] = ((u16::from(pixel[channel]) * alpha + u16::from(*background) * (255 - alpha) + 127) / 255) as u8;
        }
        pixel[3] = 255;
    }
    DynamicImage::from(DynamicImage::from(picture).into_rgb8())
}

/// Inteira e no meio do quadro, com o fundo em volta.
fn inside(picture: &DynamicImage, w: u32, h: u32) -> image::RgbImage {
    let fitted = picture.resize(w, h, FilterType::Triangle).into_rgb8();
    let mut out = image::RgbImage::from_pixel(w, h, image::Rgb(PREVIEW_BACKGROUND));
    let (x, y) = ((w - fitted.width()) / 2, (h - fitted.height()) / 2);
    image::imageops::replace(&mut out, &fitted, i64::from(x), i64::from(y));
    out
}

/// Ícone que se repete em cada card, já desenhado no tamanho da tela. O Slint desenha o SVG de novo
/// a cada quadro; com dezenas deles à vista, pesava na rolagem.
pub fn icon(svg: &str, points: f32, scale: f32) -> Image {
    let size = (points * scale).round().max(1.0);
    let sized = svg.replacen("width=\"24\"", &format!("width=\"{size}\""), 1).replacen("height=\"24\"", &format!("height=\"{size}\""), 1);
    Image::load_from_svg_data(sized.as_bytes())
        .ok()
        .and_then(|image| image.to_rgba8_premultiplied())
        .map(Image::from_rgba8_premultiplied)
        .unwrap_or_default()
}

/// Para o Slint, duas imagens vazias são diferentes: sem isto, a tela se refaria com o que já está nela.
pub fn same_image(a: &Image, b: &Image) -> bool {
    a == b || (a.size().width == 0 && b.size().width == 0)
}

/// Uma imagem embutida na altura em que aparece, com o contorno suave. Uma vez só, e não a cada quadro.
pub fn reduced(embedded: &[u8], points: f32, scale: f32) -> Image {
    let Ok(picture) = image::load_from_memory(embedded) else { return Image::default() };
    let mut picture = picture.into_rgba8();
    // Já multiplicada pela transparência: senão a cor de fora entraria no contorno.
    for pixel in picture.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for channel in 0..3 {
            pixel[channel] = ((u16::from(pixel[channel]) * alpha + 127) / 255) as u8;
        }
    }
    let height = ((points * scale).round() as u32).max(1);
    let width = (picture.width() * height + picture.height() / 2) / picture.height();
    let mut ready = image::imageops::resize(&picture, width.max(1), height, FilterType::Lanczos3);
    // O filtro que deixa a borda nítida passa do ponto nela. Cor maior que a transparência dá a volta ao
    // somar com um fundo claro, e a logo ganharia pontos escuros no contorno.
    for pixel in ready.pixels_mut() {
        let alpha = pixel[3];
        pixel.0[..3].iter_mut().for_each(|channel| *channel = (*channel).min(alpha));
    }
    Image::from_rgba8_premultiplied(SharedPixelBuffer::clone_from_slice(ready.as_raw(), ready.width(), ready.height()))
}

/// Canto do diálogo por dentro da borda dele, em pontos.
const BANNER_CORNER: f32 = 7.0;

/// A faixa da tela da atualização: a primeira foto que abrir, ou `art`, acesa e apagada (escura e sem cor). Embaixo
/// as duas terminam na cor do diálogo (`ground`), e os cantos de cima já vêm redondos: o Slint não os recorta.
pub fn banner(photos: impl IntoIterator<Item = PathBuf>, art: &[u8], (width, height): (f32, f32), ground: [u8; 3]) -> Option<(Image, Image)> {
    let open = |path: PathBuf| ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok();
    let picture = photos.into_iter().find_map(open).or_else(|| image::load_from_memory(art).ok())?;
    let scale = SHELF.with_borrow(|s| s.look.scale);
    let [w, h] = [width, height].map(|side| ((side * scale).round() as u32).max(1));
    let picture = picture.resize_to_fill(w, h, FilterType::Triangle).into_rgb8();
    let radius = BANNER_CORNER * scale;
    let mut ready = [SharedPixelBuffer::<Rgba8Pixel>::new(w, h), SharedPixelBuffer::new(w, h)];
    let [on, off] = ready.each_mut().map(SharedPixelBuffer::make_mut_slice);
    for ((x, y, pixel), place) in picture.enumerate_pixels().zip(0..) {
        // Entra devagar e chega devagar: um degradê reto deixaria uma linha visível no começo dele.
        let down = ((y as f32 / h as f32 - 0.3) / 0.62).clamp(0.0, 1.0);
        let faded = down * down * (3.0 - 2.0 * down);
        let across = (radius - (x as f32 + 0.5)).max(x as f32 + 0.5 - (w as f32 - radius)).max(0.0);
        let up = (radius - (y as f32 + 0.5)).max(0.0);
        let alpha = (radius + 0.5 - across.hypot(up)).clamp(0.0, 1.0);
        let [r, g, b] = pixel.0.map(f32::from);
        let gray = (0.299 * r + 0.587 * g + 0.114 * b) * 0.4;
        let paint = |color: [f32; 3]| {
            let mut out = [0, 1, 2].map(|i| ((color[i] + (f32::from(ground[i]) - color[i]) * faded) * alpha).round() as u8).into_iter();
            let mut next = || out.next().unwrap_or_default();
            Rgba8Pixel::new(next(), next(), next(), (alpha * 255.0).round() as u8)
        };
        on[place] = paint([r, g, b]);
        off[place] = paint([gray; 3]);
    }
    let [on, off] = ready.map(Image::from_rgba8_premultiplied);
    Some((on, off))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str) -> Key {
        (Arc::from(Path::new(name)), Frame::Wallpaper)
    }

    const PLAIN: Look = Look { card: CARD, scale: 1.0 };

    fn photo(look: Look) -> Outcome {
        let (w, h) = Frame::Wallpaper.pixels(look);
        Outcome::Developed { modified: Some(SystemTime::UNIX_EPOCH), pixels: Some(SharedPixelBuffer::new(w, h)) }
    }

    #[test]
    fn the_same_list_stays_on_the_screen() {
        #[derive(Clone)]
        struct Card(u32);
        impl Pictured for Card {
            fn same(&self, other: &Self) -> bool {
                self.0 == other.0
            }
            fn show(&mut self, _: Picture) {}
        }
        let rows = |numbers: [u32; 3]| numbers.map(|n| (PathBuf::from(format!("{n}.jpg")), Card(n))).into_iter();
        let mut shown = ModelRc::default();
        let mut swaps = 0;
        for numbers in [[1, 2, 3], [1, 2, 3], [1, 3, 2], [1, 3, 2]] {
            let mut next = None;
            super::show(&shown, Frame::Wallpaper, rows(numbers), |list| next = Some(list));
            if let Some(list) = next {
                (shown, swaps) = (list, swaps + 1);
            }
        }
        assert_eq!(swaps, 2, "só a primeira lista e a ordem nova trocam");
        assert!(same_image(&Image::default(), &Image::default()), "para o Slint, duas vazias são diferentes");
        assert!(!same_image(&Image::default(), &reduced(include_bytes!("../../../assets/brand/kage-icon-256.png"), 16.0, 1.0)));
    }

    #[test]
    fn the_logo_comes_in_the_exact_size_of_the_screen() {
        let size = |points, scale| {
            let ready = reduced(include_bytes!("../../../assets/brand/kage-logo-escuro.webp"), points, scale).size();
            (ready.width, ready.height)
        };
        assert_eq!([size(24.0, 1.0), size(48.0, 1.0)], [(77, 24), (154, 48)]);
        assert_eq!([size(24.0, 1.5), size(48.0, 1.5)], [(115, 36), (231, 72)]);
        assert_eq!(reduced(b"nada", 24.0, 1.0).size().width, 0, "sem a imagem, fica o lugar vazio");
    }

    #[test]
    fn the_logo_never_overflows_on_a_light_background() {
        let logos: [&[u8]; 3] = [
            include_bytes!("../../../assets/brand/kage-logo-claro.webp"),
            include_bytes!("../../../assets/brand/kage-logo-escuro.webp"),
            include_bytes!("../../../assets/brand/kage-icon-256.png"),
        ];
        for (logo, scale) in logos.iter().flat_map(|l| [1.0, 1.25, 1.5, 1.75, 2.0].map(|s| (l, s))) {
            let pixels = reduced(logo, 24.0, scale).to_rgba8_premultiplied().unwrap();
            assert!(pixels.as_slice().iter().all(|p| p.r.max(p.g).max(p.b) <= p.a), "escala {scale}");
        }
    }

    #[test]
    fn the_banner_melts_into_the_dialog() {
        let folder = std::env::temp_dir().join(format!("kage-faixa-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let photo = folder.join("foto.png");
        image::RgbImage::from_pixel(160, 90, image::Rgb([200, 40, 40])).save(&photo).unwrap();
        let art = include_bytes!("../../../assets/brand/kage-atualizacao.webp");
        let ground = [0x26, 0x26, 0x28];
        let (on, off) = banner([folder.join("nao-existe.jpg"), photo], art, (598.0, 230.0), ground).unwrap();
        let read = |image: &Image| image.to_rgba8_premultiplied().unwrap();
        let (on, off) = (read(&on), read(&off));
        assert_eq!((on.width(), on.height()), (598, 230));
        let at = |pixels: &SharedPixelBuffer<Rgba8Pixel>, x: usize, y: usize| pixels.as_slice()[y * 598 + x];
        assert_eq!(at(&on, 300, 10), Rgba8Pixel::new(200, 40, 40, 255), "em cima, a foto como ela é");
        let dim = at(&off, 300, 10);
        assert!(dim.r == dim.g && dim.g == dim.b && dim.r < 60, "a apagada é escura e sem cor");
        for pixels in [&on, &off] {
            assert_eq!(at(pixels, 300, 229), Rgba8Pixel::new(ground[0], ground[1], ground[2], 255), "embaixo, a cor do diálogo");
            assert_eq!([at(pixels, 0, 0).a, at(pixels, 597, 0).a, at(pixels, 0, 229).a], [0, 0, 255], "só os cantos de cima são redondos");
            assert!(pixels.as_slice().iter().all(|p| p.r.max(p.g).max(p.b) <= p.a));
        }
        let (art_alone, _) = banner([], art, (598.0, 230.0), ground).unwrap();
        assert_eq!(art_alone.size().width, 598, "sem wallpaper, a arte da marca");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_least_seen_leave_first() {
        let mut shelf = Shelf::default();
        let one = 270 * 152 * 3;
        for i in 0..10 {
            assert!(shelf.receive(Done { key: key(&format!("{i}")), outcome: photo(PLAIN) }));
        }
        assert_eq!(shelf.bytes, 10 * one);
        shelf.stored.get_mut(&key("0")).unwrap().used = 1000;
        shelf.make_room(8 * one);
        assert_eq!(shelf.stored.len(), 7, "abre folga de uma vez");
        assert!(shelf.stored.contains_key(&key("0")), "vista agora há pouco: fica");
        assert!(!shelf.stored.contains_key(&key("1")));
        assert_eq!(shelf.bytes, 7 * one);
    }

    #[test]
    fn frames_follow_the_card() {
        assert_eq!(Frame::Wallpaper.pixels(PLAIN), (270, 152));
        assert_eq!(Frame::Skin.pixels(PLAIN), (246, 108));
        let wide = Look { card: 318.0, scale: 1.0 };
        assert_eq!(Frame::Wallpaper.pixels(wide), (318, 179));
        assert_eq!(Frame::Skin.pixels(wide), (294, 135));
        assert_eq!(Frame::Pick.pixels(wide), (125, 80), "o diálogo do carrossel não muda");
    }

    #[test]
    fn a_photo_in_another_size_is_replaced() {
        let wide = Look { card: 318.0, scale: 1.5 };
        let mut shelf = Shelf { look: wide, ..Default::default() };
        assert!(shelf.receive(Done { key: key("a"), outcome: photo(PLAIN) }), "chegou tarde: o card pede de novo");
        assert!(shelf.stored.is_empty());
        assert!(shelf.receive(Done { key: key("a"), outcome: photo(wide) }));
        assert_eq!(shelf.stored.len(), 1);
        assert!(!shelf.receive(Done { key: key("a"), outcome: Outcome::Nothing }), "nada mudou: o card fica quieto");
        assert!(shelf.receive(Done { key: key("b"), outcome: Outcome::Nothing }), "largada na fila: o card pede de novo");
        // O card mudou: a foto de antes continua na tela enquanto a nova é feita.
        shelf.look = PLAIN;
        assert!(matches!(shelf.get(&key("a")), Picture::Ready(_)) && shelf.asked.contains(&key("a")));
    }

    #[test]
    fn what_comes_into_view_goes_first() {
        let queue = Workers::default();
        let job = |name: &str| Job { key: key(name), pixels: (1, 1), known: None };
        let order = |q: &Workers| -> Vec<String> { q.jobs.lock().unwrap().iter().rev().map(|j| j.key.0.display().to_string()).collect() };
        queue.push(job("a"), true);
        queue.push(job("longe"), false);
        queue.push(job("b"), true);
        assert_eq!(order(&queue), ["b", "a", "longe"], "o adiantado espera no fim");
        queue.hurry(&key("longe"));
        assert_eq!(order(&queue), ["longe", "b", "a"]);
        queue.hurry(&key("outra"));
        assert_eq!(order(&queue), ["longe", "b", "a"], "a que já saiu da fila não muda nada");
    }

    #[test]
    fn develops_to_the_exact_size() {
        let folder = std::env::temp_dir().join(format!("kage-fotos-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let wide = folder.join("larga.png");
        // Metade esquerda vermelha, direita azul: o corte tem de ser no meio.
        image::RgbImage::from_fn(800, 200, |x, _| if x < 400 { image::Rgb([255, 0, 0]) } else { image::Rgb([0, 0, 255]) }).save(&wide).unwrap();
        let out = develop(&wide, Frame::Wallpaper, (270, 152)).unwrap();
        assert_eq!((out.width(), out.height()), (270, 152));
        let row = &out.as_slice()[..270];
        assert_eq!((row[0], row[269]), (Rgb8Pixel::new(255, 0, 0), Rgb8Pixel::new(0, 0, 255)));

        let tall = folder.join("alta.png");
        RgbaImage::from_fn(100, 400, |_, y| image::Rgba([255, 255, 255, if y < 200 { 255 } else { 0 }])).save(&tall).unwrap();
        let out = develop(&tall, Frame::Skin, (246, 108)).unwrap();
        let at = |x: usize, y: usize| out.as_slice()[y * 246 + x];
        let background = Rgb8Pixel::new(0x1a, 0x1a, 0x1a);
        assert_eq!(at(0, 54), background, "sobra dos lados");
        assert_eq!(at(123, 10), Rgb8Pixel::new(255, 255, 255));
        assert_eq!(at(123, 100), background, "a parte transparente mostra o fundo");
        assert!(develop(&folder.join("nao-existe.png"), Frame::Skin, (246, 108)).is_none());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn icons_come_out_in_the_size_of_the_screen() {
        for (scale, size) in [(1.0, 17), (1.25, 21), (2.0, 34)] {
            let icon = icon(include_str!("../ui/icons/sliders-vertical.svg"), 17.0, scale);
            assert_eq!((icon.size().width, icon.size().height), (size, size));
        }
    }
}
