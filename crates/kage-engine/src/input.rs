//! Caixa de digitar por cima de uma skin (a busca, a nota, o nome de uma tarefa).
//!
//! A janela da skin é uma imagem e não recebe teclado; esta é uma janela comum do Windows, sem moldura,
//! do tamanho e da cor do pedaço da skin que ela cobre. Enter confirma, Esc desiste. Na de várias
//! linhas, Enter quebra a linha e clicar fora guarda.

use std::cell::RefCell;
use std::path::Path;
use std::sync::Once;

use kage_skins::{Color, InputBox};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AddFontResourceExW, CLEARTYPE_QUALITY, CreateFontIndirectW, CreateSolidBrush, DeleteObject, FR_PRIVATE, FillRect, HBRUSH, HDC, HFONT,
    LOGFONTW, SetBkColor, SetTextColor,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::Input::KeyboardAndMouse::{SetFocus, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_WANTRETURN, GetClientRect,
    GetWindowTextLengthW, GetWindowTextW, IDC_IBEAM, LoadCursorW, PostMessageW, RegisterClassExW, SW_SHOW, SendMessageW, SetForegroundWindow,
    ShowWindow, WA_INACTIVE, WINDOW_STYLE, WM_ACTIVATE, WM_APP, WM_CHAR, WM_CTLCOLOREDIT, WM_ERASEBKGND, WM_KEYDOWN, WM_NCDESTROY,
    WM_SETFONT, WNDCLASSEXW, WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows_core::{HSTRING, PCWSTR, w};

const CLASS: PCWSTR = w!("KageCaixaDeTexto");
/// Fecha a caixa fora do tratamento da tecla; o WPARAM diz se é para guardar.
const MSG_FINISH: u32 = WM_APP + 1;

struct Open {
    window: HWND,
    edit: HWND,
    skin: HWND,
    action: String,
    multiline: bool,
    color: COLORREF,
    background: COLORREF,
    brush: HBRUSH,
    font: HFONT,
}

thread_local! {
    /// Uma caixa por vez.
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
}

fn colorref(c: Color) -> COLORREF {
    COLORREF(u32::from(c.r) | u32::from(c.g) << 8 | u32::from(c.b) << 16)
}

/// Abre a caixa no lugar pedido (`wanted.rect` já em pixels da tela) e põe o cursor nela.
pub fn open(skin: HWND, wanted: InputBox, fonts: &Path) {
    finish(true);
    load_fonts(fonts);
    register();
    let (x, y, w, h) = wanted.rect;
    let (x, y, w, h) = (x.round() as i32, y.round() as i32, w.round().max(40.0) as i32, h.round().max(16.0) as i32);
    let mut font = LOGFONTW { lfHeight: -(wanted.size_px.round() as i32), lfWeight: 400, lfQuality: CLEARTYPE_QUALITY, ..Default::default() };
    for (slot, unit) in font.lfFaceName.iter_mut().take(31).zip(wanted.face.encode_utf16()) {
        *slot = unit;
    }
    unsafe {
        let Ok(instance) = GetModuleHandleW(None) else { return };
        let Ok(window) =
            CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_TOPMOST, CLASS, w!("Kage"), WS_POPUP, x, y, w, h, None, None, Some(instance.into()), None)
        else {
            return;
        };
        // Na de uma linha, o campo fica no meio da altura; o Windows não alinha o texto sozinho.
        let line = (wanted.size_px * 1.35).round() as i32;
        let (top, height, style) = match wanted.multiline {
            true => (0, h, ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN),
            false => ((h - line).max(0) / 2, line.min(h), ES_AUTOHSCROLL),
        };
        let edit = CreateWindowExW(
            Default::default(),
            w!("EDIT"),
            &HSTRING::from(wanted.text.replace("\r\n", "\n").replace('\n', "\r\n")),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style as u32),
            0,
            top,
            w,
            height,
            Some(window),
            None,
            Some(instance.into()),
            None,
        );
        let Ok(edit) = edit else {
            let _ = DestroyWindow(window);
            return;
        };
        let _ = SetWindowSubclass(edit, Some(edit_proc), 1, 0);
        let font = CreateFontIndirectW(&font);
        SendMessageW(edit, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        let background = colorref(wanted.background);
        OPEN.set(Some(Open {
            window,
            edit,
            skin,
            action: wanted.action,
            multiline: wanted.multiline,
            color: colorref(wanted.color),
            background,
            brush: CreateSolidBrush(background),
            font,
        }));
        // Uma linha: tudo selecionado, para digitar por cima. Várias: o cursor no fim.
        let from = if wanted.multiline { WPARAM(usize::MAX >> 1) } else { WPARAM(0) };
        SendMessageW(edit, EM_SETSEL, Some(from), Some(LPARAM(-1)));
        let _ = ShowWindow(window, SW_SHOW);
        let _ = SetForegroundWindow(window);
        let _ = SetFocus(Some(edit));
    }
}

/// Fecha a caixa aberta, se houver. `keep` manda o texto para a skin.
fn finish(keep: bool) {
    let Some(open) = OPEN.take() else { return };
    unsafe {
        if keep {
            let mut text = vec![0u16; GetWindowTextLengthW(open.edit).max(0) as usize + 1];
            let length = GetWindowTextW(open.edit, &mut text).max(0) as usize;
            let text = String::from_utf16_lossy(&text[..length]).replace("\r\n", "\n");
            crate::skinhost::typed(open.skin, open.action, text);
        }
        let _ = DestroyWindow(open.window);
        let _ = DeleteObject(open.font.into());
        let _ = DeleteObject(open.brush.into());
    }
}

/// As fontes do pacote não estão instaladas no Windows: valem só para este processo.
fn load_fonts(dir: &Path) {
    thread_local! {
        static LOADED: RefCell<Vec<std::path::PathBuf>> = const { RefCell::new(Vec::new()) };
    }
    LOADED.with_borrow_mut(|loaded| {
        if loaded.iter().any(|d| d == dir) {
            return;
        }
        loaded.push(dir.to_path_buf());
        for file in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
            if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("otf") || e.eq_ignore_ascii_case("ttf")) {
                unsafe { AddFontResourceExW(&HSTRING::from(file.as_os_str()), FR_PRIVATE, None) };
            }
        }
    });
}

fn register() {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| unsafe {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: GetModuleHandleW(None).map(Into::into).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_IBEAM).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);
    });
}

/// (janela aberta, várias linhas, cor do texto, cor do fundo, pincel), sem segurar o empréstimo durante
/// as chamadas ao Windows, que podem voltar para cá.
fn current() -> Option<(HWND, bool, COLORREF, COLORREF, HBRUSH)> {
    OPEN.with_borrow(|o| o.as_ref().map(|o| (o.window, o.multiline, o.color, o.background, o.brush)))
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ours = current().filter(|(window, ..)| *window == hwnd);
    match (msg, ours) {
        (WM_CTLCOLOREDIT, Some((_, _, color, background, brush))) => {
            let dc = HDC(wparam.0 as *mut _);
            unsafe {
                SetTextColor(dc, color);
                SetBkColor(dc, background);
            }
            return LRESULT(brush.0 as isize);
        }
        (WM_ERASEBKGND, Some((.., brush))) => {
            let mut rect = RECT::default();
            unsafe {
                let _ = GetClientRect(hwnd, &mut rect);
                FillRect(HDC(wparam.0 as *mut _), &rect, brush);
            }
            return LRESULT(1);
        }
        // Clicou fora: a nota guarda; a busca, que só vale com Enter, desiste.
        (WM_ACTIVATE, Some((_, multiline, ..))) if wparam.0 as u32 & 0xFFFF == WA_INACTIVE => {
            unsafe {
                let _ = PostMessageW(Some(hwnd), MSG_FINISH, WPARAM(multiline.into()), LPARAM(0));
            }
        }
        (MSG_FINISH, Some(_)) => {
            finish(wparam.0 != 0);
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn edit_proc(edit: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
    if let Some((window, multiline, ..)) = current() {
        let key = wparam.0 as u16;
        let enter = key == VK_RETURN.0 && !multiline;
        if msg == WM_KEYDOWN && (enter || key == VK_ESCAPE.0) {
            unsafe {
                let _ = PostMessageW(Some(window), MSG_FINISH, WPARAM(enter.into()), LPARAM(0));
            }
            return LRESULT(0);
        }
        // Sem isto o Windows apita a cada Enter ou Esc num campo de uma linha.
        if msg == WM_CHAR && (enter || key == VK_ESCAPE.0) {
            return LRESULT(0);
        }
    }
    if msg == WM_NCDESTROY {
        unsafe {
            let _ = windows::Win32::UI::Shell::RemoveWindowSubclass(edit, Some(edit_proc), 1);
        }
    }
    unsafe { DefSubclassProc(edit, msg, wparam, lparam) }
}
