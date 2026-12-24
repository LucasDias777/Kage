//! Tamanho e posição da janela: o Kage abre do jeito que ela ficou por último.

use kage_core::WindowPlace;
use slint::winit_030::WinitWindowAccessor;
use slint::{PhysicalPosition, PhysicalSize};
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::IsIconic;

use crate::frame;
use crate::monitors::Monitor;

/// Faixa de cima da janela, com o nome e os botões, e quanto dela precisa ficar ao alcance do
/// mouse em cada ponta.
const TITLE_HEIGHT: f32 = 40.0;
const GRIP: f32 = 60.0;

/// Como a janela está agora. Maximizada, guarda só isso: o tamanho de antes continua valendo para
/// quando ela for restaurada. `None` minimizada ou antes de existir.
pub fn current(window: &slint::Window, before: Option<WindowPlace>) -> Option<WindowPlace> {
    let hwnd = frame::hwnd(window)?;
    if unsafe { IsIconic(hwnd) }.as_bool() {
        return None;
    }
    if frame::is_maximized(window) {
        return Some(WindowPlace { maximized: true, ..before.unwrap_or_default() });
    }
    measure(window)
}

/// Onde a janela está neste momento, maximizada ou não.
fn measure(window: &slint::Window) -> Option<WindowPlace> {
    window
        .with_winit_window(|w| {
            let (at, size, scale) = (w.outer_position().ok()?, w.inner_size(), w.scale_factor() as f32);
            Some(WindowPlace {
                x: at.x,
                y: at.y,
                width: size.width as f32 / scale,
                height: size.height as f32 / scale,
                maximized: false,
            })
        })
        .flatten()
}

/// Prepara a janela, antes de ela aparecer: onde ficou ou no meio da tela, sempre com o tamanho que
/// tinha. Na primeira vez, o tamanho `original` no meio do monitor principal.
pub fn restore(window: &slint::Window, place: Option<WindowPlace>, center: bool, original: (f32, f32), monitors: &[Monitor]) {
    if let Some(rect) = first_rect(place, center, original, monitors) {
        put(window, rect);
    }
    if place.is_some_and(|p| p.maximized) {
        window.set_maximized(true);
    }
}

/// Leva a janela para o meio do monitor em que está, sem mudar o tamanho. Maximizada, fica como está.
pub fn center(window: &slint::Window, monitors: &[Monitor]) {
    if frame::is_maximized(window) {
        return;
    }
    if let Some(here) = measure(window)
        && let Some(monitor) = monitor_of(&here, monitors)
    {
        put(window, centered((here.width, here.height), monitor));
    }
}

/// Tamanho original, no meio do monitor em que a janela está.
pub fn reset(window: &slint::Window, size: (f32, f32), monitors: &[Monitor]) {
    let here = measure(window).unwrap_or_default();
    window.set_maximized(false);
    if let Some(monitor) = monitor_of(&here, monitors) {
        put(window, centered(size, monitor));
    }
}

/// A janela dentro do monitor dela, em frações dele.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// Posição do monitor na lista.
    pub monitor: usize,
    pub corner: (f32, f32),
    pub size: (f32, f32),
    /// Canto que ela teria no meio do monitor.
    pub centered: (f32, f32),
}

/// Onde a janela está agora. `None` minimizada ou antes de existir.
pub fn spot(window: &slint::Window, monitors: &[Monitor]) -> Option<Spot> {
    let hwnd = frame::hwnd(window)?;
    if unsafe { IsIconic(hwnd) }.as_bool() {
        return None;
    }
    spot_of(&measure(window)?, frame::is_maximized(window), monitors)
}

fn spot_of(place: &WindowPlace, maximized: bool, monitors: &[Monitor]) -> Option<Spot> {
    let monitor = monitor_of(place, monitors)?;
    let index = monitors.iter().position(|m| std::ptr::eq(m, monitor))?;
    // Maximizada, o Windows põe as bordas para fora da tela: vale a área útil.
    let here = if maximized { monitor.work } else { rect_on(place, monitor) };
    let middle = centered((place.width, place.height), monitor);
    let (w, h) = ((monitor.rect.right - monitor.rect.left) as f32, (monitor.rect.bottom - monitor.rect.top) as f32);
    let corner = |r: RECT| ((r.left - monitor.rect.left) as f32 / w, (r.top - monitor.rect.top) as f32 / h);
    Some(Spot {
        monitor: index,
        corner: corner(here),
        size: ((here.right - here.left) as f32 / w, (here.bottom - here.top) as f32 / h),
        centered: corner(middle),
    })
}

fn put(window: &slint::Window, rect: RECT) {
    window.set_size(PhysicalSize::new((rect.right - rect.left) as u32, (rect.bottom - rect.top) as u32));
    window.set_position(PhysicalPosition::new(rect.left, rect.top));
}

/// Retângulo em pixels da tela, com o tamanho na escala deste monitor.
fn rect_on(place: &WindowPlace, monitor: &Monitor) -> RECT {
    RECT {
        left: place.x,
        top: place.y,
        right: place.x + (place.width * monitor.scale).round() as i32,
        bottom: place.y + (place.height * monitor.scale).round() as i32,
    }
}

/// Monitor em que está a maior parte da janela; fora de todos, o principal.
fn monitor_of<'a>(place: &WindowPlace, monitors: &'a [Monitor]) -> Option<&'a Monitor> {
    let shared = |m: &Monitor| {
        let r = rect_on(place, m);
        let w = r.right.min(m.rect.right) as i64 - r.left.max(m.rect.left) as i64;
        let h = r.bottom.min(m.rect.bottom) as i64 - r.top.max(m.rect.top) as i64;
        w.max(0) * h.max(0)
    };
    monitors
        .iter()
        .filter(|m| shared(m) > 0)
        .max_by_key(|m| shared(m))
        .or_else(|| monitors.iter().find(|m| m.primary))
        .or(monitors.first())
}

fn centered(size: (f32, f32), monitor: &Monitor) -> RECT {
    let work = monitor.work;
    let w = ((size.0 * monitor.scale).round() as i32).min(work.right - work.left);
    let h = ((size.1 * monitor.scale).round() as i32).min(work.bottom - work.top);
    let left = work.left + (work.right - work.left - w) / 2;
    let top = work.top + (work.bottom - work.top - h) / 2;
    RECT { left, top, right: left + w, bottom: top + h }
}

fn first_rect(place: Option<WindowPlace>, center: bool, original: (f32, f32), monitors: &[Monitor]) -> Option<RECT> {
    // Maximizada desde a primeira vez, ainda não há tamanho guardado.
    let sized = place.filter(|p| p.width >= 1.0 && p.height >= 1.0);
    let Some(p) = sized else {
        return Some(centered(original, monitor_of(&place.unwrap_or_default(), monitors)?));
    };
    if center { Some(centered((p.width, p.height), monitor_of(&p, monitors)?)) } else { opening_rect(&p, monitors) }
}

/// Onde abrir: exatamente como ficou, se a barra de cima inteira está ao alcance do mouse. Com o
/// monitor desligado ou com a resolução menor, a janela vem para dentro de um que existe.
fn opening_rect(place: &WindowPlace, monitors: &[Monitor]) -> Option<RECT> {
    let monitor = monitor_of(place, monitors)?;
    let rect = rect_on(place, monitor);
    let (grip, middle) = ((GRIP * monitor.scale) as i32, (TITLE_HEIGHT * monitor.scale / 2.0) as i32);
    let seen = |x: i32, y: i32| {
        monitors.iter().any(|m| (m.work.left..m.work.right).contains(&x) && (m.work.top..m.work.bottom).contains(&y))
    };
    if seen(rect.left + grip, rect.top + middle) && seen(rect.right - grip, rect.top + middle) {
        return Some(rect);
    }
    let touches = rect.left < monitor.rect.right
        && rect.right > monitor.rect.left
        && rect.top < monitor.rect.bottom
        && rect.bottom > monitor.rect.top;
    if !touches {
        return Some(centered((place.width, place.height), monitor));
    }
    let work = monitor.work;
    let w = (rect.right - rect.left).min(work.right - work.left);
    let h = (rect.bottom - rect.top).min(work.bottom - work.top);
    let left = rect.left.clamp(work.left, work.right - w);
    let top = rect.top.clamp(work.top, work.bottom - h);
    Some(RECT { left, top, right: left + w, bottom: top + h })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    fn monitor(number: usize, r: RECT, scale: f32) -> Monitor {
        Monitor {
            number,
            device: String::new(),
            name: String::new(),
            rect: r,
            work: RECT { bottom: r.bottom - (40.0 * scale) as i32, ..r },
            scale,
            primary: number == 1,
        }
    }

    fn two() -> Vec<Monitor> {
        vec![monitor(1, rect(0, 0, 2560, 1440), 1.0), monitor(2, rect(-1920, 0, 0, 1080), 1.0)]
    }

    fn place(x: i32, y: i32, width: f32, height: f32) -> WindowPlace {
        WindowPlace { x, y, width, height, maximized: false }
    }

    #[test]
    fn opens_exactly_where_it_was_left() {
        for p in [place(300, 200, 1400.0, 900.0), place(-1900, 10, 1200.0, 700.0), place(1000, 900, 1500.0, 900.0)] {
            let r = opening_rect(&p, &two()).unwrap();
            assert_eq!((r.left, r.top), (p.x, p.y));
            assert_eq!((r.right - r.left, r.bottom - r.top), (p.width as i32, p.height as i32));
        }
        // Atravessada nos dois monitores também fica como estava.
        let across = opening_rect(&place(-700, 100, 1500.0, 800.0), &two()).unwrap();
        assert_eq!(across, rect(-700, 100, 800, 900));
    }

    #[test]
    fn comes_back_to_a_screen_that_exists() {
        // O segundo monitor foi desligado: abre no meio do principal, com o mesmo tamanho.
        let only = vec![monitor(1, rect(0, 0, 2560, 1440), 1.0)];
        let r = opening_rect(&place(-1900, 10, 1200.0, 700.0), &only).unwrap();
        assert_eq!(r, rect(680, 350, 1880, 1050));
        // Resolução menor: cabe na tela, com os botões da janela à mostra.
        let small = vec![monitor(1, rect(0, 0, 1366, 768), 1.0)];
        let r = opening_rect(&place(300, 200, 1400.0, 900.0), &small).unwrap();
        assert_eq!(r, rect(0, 0, 1366, 728));
        // Barra de cima escondida acima da tela: desce até aparecer.
        let r = opening_rect(&place(300, -200, 1400.0, 900.0), &only).unwrap();
        assert_eq!(r, rect(300, 0, 1700, 900));
        assert_eq!(opening_rect(&place(0, 0, 1400.0, 900.0), &[]), None);
    }

    #[test]
    fn size_follows_the_scale_of_the_screen() {
        let mixed = vec![monitor(1, rect(0, 0, 2560, 1440), 1.0), monitor(2, rect(2560, 0, 6400, 2160), 1.5)];
        let r = opening_rect(&place(2800, 100, 1400.0, 900.0), &mixed).unwrap();
        assert_eq!((r.right - r.left, r.bottom - r.top), (2100, 1350));
    }

    #[test]
    fn centered_keeps_the_size_and_the_screen() {
        let original = (1444.0, 900.0);
        let left = place(-1900, 10, 1200.0, 700.0);
        assert_eq!(first_rect(Some(left), false, original, &two()).unwrap(), rect(-1900, 10, -700, 710));
        assert_eq!(first_rect(Some(left), true, original, &two()).unwrap(), rect(-1560, 170, -360, 870));
        // Primeira vez, ou maximizada desde a primeira vez: tamanho original no monitor principal.
        for nothing in [None, Some(WindowPlace { maximized: true, ..Default::default() })] {
            for center in [false, true] {
                assert_eq!(first_rect(nothing, center, original, &two()).unwrap(), rect(558, 250, 2002, 1150));
            }
        }
        assert_eq!(first_rect(None, false, original, &[]), None);
    }

    #[test]
    fn spot_is_relative_to_the_monitor() {
        // Metade do segundo monitor (1920x1080, à esquerda do principal), no canto de cima.
        let left = spot_of(&place(-1920, 0, 960.0, 540.0), false, &two()).unwrap();
        assert_eq!((left.monitor, left.corner, left.size), (1, (0.0, 0.0), (0.5, 0.5)));
        assert_eq!(left.centered, (0.25, 250.0 / 1080.0));
        // Maximizada: a área útil inteira.
        let full = spot_of(&place(-8, -8, 2576.0, 1416.0), true, &two()).unwrap();
        assert_eq!((full.monitor, full.corner, full.size), (0, (0.0, 0.0), (1.0, 1400.0 / 1440.0)));
        assert_eq!(spot_of(&place(0, 0, 960.0, 540.0), false, &[]), None);
    }

    #[test]
    fn default_size_is_centered_and_fits() {
        assert_eq!(centered((1400.0, 900.0), &two()[0]), rect(580, 250, 1980, 1150));
        let small = monitor(1, rect(0, 0, 1366, 768), 1.0);
        assert_eq!(centered((1400.0, 900.0), &small), rect(0, 0, 1366, 728));
    }
}
