//! O que o Kage precisa saber das janelas dos outros programas. A janela do Kage usa para sugerir os
//! programas abertos; o subaplicativo da barra, para saber o que está aberto e maximizado.

use std::sync::OnceLock;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GWL_EXSTYLE, GetClassNameW, GetWindowLongPtrW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use windows_core::{BOOL, PWSTR, w};

use crate::WindowFacts;

/// Janelas do próprio Windows: área de trabalho, barras, menu Iniciar, Visão de tarefas.
const SHELL_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "Windows.UI.Core.CoreWindow",
    "MultitaskingViewFrame",
    "ForegroundStaging",
    "TaskListThumbnailWnd",
    "XamlExplorerHostIslandWindow",
];

/// A janela é do próprio Windows, e não de um programa.
pub fn is_shell_window(hwnd: HWND) -> bool {
    SHELL_CLASSES.contains(&window_class(hwnd).as_str())
}

/// Moldura dos aplicativos da Loja: quem manda nela é o ApplicationFrameHost, e o programa de verdade
/// está na janela de dentro.
const STORE_FRAME: &str = "ApplicationFrameWindow";

pub fn window_class(hwnd: HWND) -> String {
    let mut buffer = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buffer) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..len])
}

pub fn window_title(hwnd: HWND) -> String {
    let mut buffer = [0u16; 512];
    let len = unsafe { GetWindowTextW(hwnd, &mut buffer) }.max(0) as usize;
    String::from_utf16_lossy(&buffer[..len])
}

/// "chrome.exe", ou vazio se o Windows não deixar ver.
pub fn process_name(pid: u32) -> String {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        if named.is_err() {
            return String::new();
        }
        let path = String::from_utf16_lossy(&buffer[..len as usize]);
        path.rsplit('\\').next().unwrap_or_default().to_string()
    }
}

/// O programa dono da janela.
pub fn window_program(hwnd: HWND) -> String {
    let pid_of = |hwnd: HWND| {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        pid
    };
    let mut pid = pid_of(hwnd);
    if window_class(hwnd) == STORE_FRAME
        && let Ok(inside) = unsafe { FindWindowExW(Some(hwnd), None, w!("Windows.UI.Core.CoreWindow"), None) }
    {
        pid = pid_of(inside);
    }
    process_name(pid)
}

pub fn window_facts(hwnd: HWND) -> WindowFacts {
    WindowFacts { program: window_program(hwnd), title: window_title(hwnd), class: window_class(hwnd) }
}

/// Janela escondida pelo Windows sem deixar de ser "visível": noutra área de trabalho virtual, ou um
/// aplicativo da Loja suspenso.
pub fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let _ = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4) };
    cloaked != 0
}

/// Uma janela de programa à vista. Minimizada também conta: quem pergunta decide.
pub fn is_app_window(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || is_cloaked(hwnd) {
            return false;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let tool = style & WS_EX_TOOLWINDOW.0 != 0;
        let passive = style & WS_EX_NOACTIVATE.0 != 0 && style & WS_EX_APPWINDOW.0 == 0;
        if tool || passive {
            return false;
        }
        let area = visible_bounds(hwnd);
        area.right > area.left && area.bottom > area.top && !is_shell_window(hwnd)
    }
}

/// Limites à vista, sem as bordas invisíveis de redimensionar.
pub fn visible_bounds(hwnd: HWND) -> RECT {
    let mut rect = RECT::default();
    unsafe {
        let size = size_of::<RECT>() as u32;
        if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&mut rect as *mut RECT).cast(), size).is_err() {
            let _ = GetWindowRect(hwnd, &mut rect);
        }
    }
    rect
}

/// Versão do Windows: compilação e revisão, como (19045, 7943).
pub fn windows_build() -> (u32, u32) {
    static FOUND: OnceLock<(u32, u32)> = OnceLock::new();
    *FOUND.get_or_init(|| {
        // Para ver num Windows 10 as telas do 11. Não existe na versão publicada.
        #[cfg(debug_assertions)]
        if let Some(build) = std::env::var("KAGE_WINDOWS_BUILD").ok().and_then(|b| b.parse().ok()) {
            return (build, 1);
        }
        let key = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        let mut text = [0u16; 16];
        let mut size = size_of_val(&text) as u32;
        let mut revision = 0u32;
        let mut revision_size = 4u32;
        unsafe {
            let build = w!("CurrentBuildNumber");
            let _ = RegGetValueW(HKEY_LOCAL_MACHINE, key, build, RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size));
            let _ = RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                w!("UBR"),
                RRF_RT_REG_DWORD,
                None,
                Some((&mut revision as *mut u32).cast()),
                Some(&mut revision_size),
            );
        }
        let len = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        (String::from_utf16_lossy(&text[..len]).parse().unwrap_or(0), revision)
    })
}

/// O computador tem bateria.
pub fn has_battery() -> bool {
    const NO_BATTERY: u8 = 128;
    const UNKNOWN: u8 = 255;
    let mut power = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut power) }.is_ok()
        && power.BatteryFlag != UNKNOWN
        && power.BatteryFlag & NO_BATTERY == 0
}

/// A primeira compilação do Windows 11, que tem outra barra de tarefas.
pub const WINDOWS_11: u32 = 22000;

/// As janelas de topo, da frente para trás.
pub fn top_windows() -> Vec<HWND> {
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        unsafe { &mut *(data.0 as *mut Vec<HWND>) }.push(hwnd);
        BOOL(1)
    }
    let mut windows: Vec<HWND> = Vec::with_capacity(256);
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut windows as *mut Vec<HWND> as isize));
    }
    windows
}

/// Os programas com janela aberta, do usado há menos tempo para o mais antigo, sem repetir.
pub fn open_programs() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for hwnd in top_windows().into_iter().filter(|&h| is_app_window(h)) {
        let name = window_program(hwnd);
        if !name.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            names.push(name);
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_tells_its_version() {
        assert!(windows_build().0 >= 10240, "{:?}", windows_build());
    }

    #[test]
    fn this_process_has_a_name_and_the_desktop_is_not_a_program() {
        let name = process_name(std::process::id());
        assert!(name.to_lowercase().ends_with(".exe"), "{name}");
        assert_eq!(process_name(u32::MAX), "");
        for hwnd in top_windows().into_iter().filter(|&h| is_app_window(h)) {
            assert!(!is_shell_window(hwnd));
        }
    }
}
