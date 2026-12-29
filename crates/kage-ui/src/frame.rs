//! Moldura própria da janela. Sem a barra de título do Windows, o Kage desenha a dele na mesma
//! cor da janela; aqui ficam o arrastar, os dois cliques que maximizam, as bordas de
//! redimensionar e a sombra, que a janela sem moldura perde.

use std::cell::Cell;
use std::time::{Duration, Instant};

use slint::winit_030::WinitWindowAccessor;
use slint::winit_030::winit::platform::windows::WindowExtWindows;
use slint::winit_030::winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::winit::window::ResizeDirection;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Shell::SHDefExtractIconW;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, ICON_BIG, ICON_SMALL, IsZoomed, SendMessageW, WM_SETICON};
use windows_core::HSTRING;

/// Intervalo padrão do Windows para dois cliques.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

thread_local! {
    static LAST_TITLE_PRESS: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// A janela no Windows; `None` antes de o winit criar.
pub fn hwnd(window: &slint::Window) -> Option<HWND> {
    window
        .with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
            _ => None,
        })
        .flatten()
}

/// Maximizada agora, pelo Windows. O `is_maximized` do Slint só muda depois do aviso de tamanho, e
/// quem lê durante o aviso fica com o estado anterior.
pub fn is_maximized(window: &slint::Window) -> bool {
    hwnd(window).is_some_and(|hwnd| unsafe { IsZoomed(hwnd) }.as_bool())
}

/// Escala da tela principal (125% = 1,25), para antes de a janela existir.
pub fn system_scale() -> f32 {
    let dpi = unsafe { GetDpiForSystem() };
    dpi as f32 / 96.0
}

/// O ícone da janela no tamanho em que o Windows o mostra: 16 pontos no Alt+Tab e 24 na barra de tarefas.
/// Com um só, grande, ele encolhe sem suavizar, e o contorno da marca sai serrilhado.
pub fn use_icon(window: &slint::Window, scale: f32) {
    let (Some(hwnd), Ok(exe)) = (hwnd(window), std::env::current_exe()) else { return };
    let size = |points: f32| (points * scale).round() as u32;
    let (mut big, mut small) = (HICON::default(), HICON::default());
    let sizes = size(16.0) << 16 | size(24.0);
    let read = unsafe { SHDefExtractIconW(&HSTRING::from(exe.as_os_str()), 0, 0, Some(&mut big), Some(&mut small), sizes) };
    for (kind, icon) in [(ICON_BIG, big), (ICON_SMALL, small)] {
        if read.is_err() || icon.is_invalid() {
            continue;
        }
        let (kind, handle) = (WPARAM(kind as usize), LPARAM(icon.0 as isize));
        let before = unsafe { SendMessageW(hwnd, WM_SETICON, Some(kind), Some(handle)) };
        // O de antes saiu daqui mesmo, na outra escala.
        if before.0 != 0 {
            let _ = unsafe { DestroyIcon(HICON(before.0 as *mut _)) };
        }
    }
}

/// Sombra em volta da janela, como a das janelas com moldura.
pub fn add_shadow(window: &slint::Window) {
    window.with_winit_window(|w| w.set_undecorated_shadow(true));
}

/// Aperto na barra de título: arrasta a janela (o Windows cuida de encaixar nas bordas da tela)
/// ou, se for o segundo aperto seguido, maximiza e restaura.
pub fn press_title(window: &slint::Window) {
    let now = Instant::now();
    if LAST_TITLE_PRESS.get().is_some_and(|before| now.duration_since(before) < DOUBLE_CLICK) {
        LAST_TITLE_PRESS.set(None);
        toggle_maximize(window);
        return;
    }
    LAST_TITLE_PRESS.set(Some(now));
    window.with_winit_window(|w| {
        let _ = w.drag_window();
    });
}

pub fn toggle_maximize(window: &slint::Window) {
    window.set_maximized(!window.is_maximized());
}

/// Borda apertada, na ordem da janela: 0 esquerda, 1 direita, 2 cima, 3 baixo, 4 canto superior
/// esquerdo, 5 superior direito, 6 inferior esquerdo, 7 inferior direito.
pub fn start_resize(window: &slint::Window, edge: i32) {
    let direction = match edge {
        0 => ResizeDirection::West,
        1 => ResizeDirection::East,
        2 => ResizeDirection::North,
        3 => ResizeDirection::South,
        4 => ResizeDirection::NorthWest,
        5 => ResizeDirection::NorthEast,
        6 => ResizeDirection::SouthWest,
        _ => ResizeDirection::SouthEast,
    };
    window.with_winit_window(|w| {
        let _ = w.drag_resize_window(direction);
    });
}
