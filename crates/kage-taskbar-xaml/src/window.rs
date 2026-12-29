//! A janela da barra, por baixo do XAML. Com o fundo transparente, aparecem quadrados com restos dos botões
//! antigos: o Explorer limpa a janela dele sem passar por cima das filhas. Aqui ela é limpa inteira.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, DCX_CACHE, DCX_WINDOW, FillRect, GetDCEx, GetStockObject, HBRUSH, InvalidateRect, ReleaseDC,
};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, WM_NCDESTROY, WM_PAINT};

const ID: usize = 0x4B41;

/// Liga ou desliga a limpeza. Repetir não faz mal.
pub fn keep_clean(bar: isize, on: bool) {
    let bar = HWND(bar as *mut _);
    unsafe {
        let changed = if on { SetWindowSubclass(bar, Some(on_message), ID, 0) } else { RemoveWindowSubclass(bar, Some(on_message), ID) };
        if changed.as_bool() {
            let _ = InvalidateRect(Some(bar), None, true);
        }
    }
}

unsafe extern "system" fn on_message(
    bar: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        match message {
            WM_PAINT => wipe(bar),
            WM_NCDESTROY => {
                let _ = RemoveWindowSubclass(bar, Some(on_message), ID);
            }
            _ => {}
        }
        DefSubclassProc(bar, message, wparam, lparam)
    }
}

/// Preto do GDI não tem opacidade: numa janela transparente, é o mesmo que nada.
unsafe fn wipe(bar: HWND) {
    let mut area = RECT::default();
    unsafe {
        let _ = GetClientRect(bar, &mut area);
        let canvas = GetDCEx(Some(bar), None, DCX_WINDOW | DCX_CACHE);
        if !canvas.is_invalid() {
            FillRect(canvas, &area, HBRUSH(GetStockObject(BLACK_BRUSH).0));
            ReleaseDC(Some(bar), canvas);
        }
    }
}
