//! O que o próprio Windows está mostrando: menu Iniciar, pesquisa, Visão de tarefas e a economia de
//! bateria.

use std::rc::Rc;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_MENU};
use windows::Win32::UI::Shell::{
    AppVisibility, IAppVisibility, IAppVisibilityEvents, IAppVisibilityEvents_Impl, MONITOR_APP_VISIBILITY,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetForegroundWindow, GetPropW, PostMessageW};
use windows_core::{BOOL, HSTRING, Result, implement};

/// O menu Iniciar abriu ou fechou.
pub const MSG_START_CHANGED: u32 = 0x8000 + 64;

/// Quem desenha a pesquisa em cada versão do Windows.
const SEARCH_PROGRAMS: [&str; 3] = ["searchapp.exe", "searchui.exe", "searchhost.exe"];
/// Onde o Explorer mostra miniaturas de janela, no Windows 10 e no 11: a Visão de tarefas, mas também o
/// Alt+Tab e o ajudante de encaixe.
const SWITCHER_CLASSES: [&str; 2] = ["MultitaskingViewFrame", "XamlExplorerHostIslandWindow"];
const CORE_WINDOW: &str = "Windows.UI.Core.CoreWindow";

#[implement(IAppVisibilityEvents)]
struct StartWatcher {
    owner: HWND,
}

impl IAppVisibilityEvents_Impl for StartWatcher_Impl {
    fn AppVisibilityOnMonitorChanged(
        &self,
        _: HMONITOR,
        _: MONITOR_APP_VISIBILITY,
        _: MONITOR_APP_VISIBILITY,
    ) -> Result<()> {
        Ok(())
    }

    fn LauncherVisibilityChange(&self, _visible: BOOL) -> Result<()> {
        unsafe { PostMessageW(Some(self.owner), MSG_START_CHANGED, WPARAM(0), LPARAM(0)) }
    }
}

/// O aviso do menu Iniciar. Ligado enquanto existir.
pub struct StartMenu {
    service: IAppVisibility,
    cookie: u32,
    /// O aviso não pode ir para outra thread.
    _here: Rc<()>,
}

impl StartMenu {
    pub fn new(owner: HWND) -> Result<Self> {
        unsafe {
            let service: IAppVisibility = CoCreateInstance(&AppVisibility, None, CLSCTX_INPROC_SERVER)?;
            let events: IAppVisibilityEvents = StartWatcher { owner }.into();
            let cookie = service.Advise(&events)?;
            Ok(Self { service, cookie, _here: Rc::new(()) })
        }
    }

    pub fn is_open(&self) -> bool {
        unsafe { self.service.IsLauncherVisible() }.is_ok_and(|v| v.as_bool())
    }
}

impl Drop for StartMenu {
    fn drop(&mut self) {
        let _ = unsafe { self.service.Unadvise(self.cookie) };
    }
}

/// O que está na frente de tudo.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Front {
    pub window: isize,
    pub search: bool,
    pub task_view: bool,
}

pub fn front() -> Front {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_invalid() {
        return Front::default();
    }
    let class = kage_core::window::window_class(hwnd);
    // O nome do programa só interessa para as janelas de sistema: é a parte mais cara.
    let program = if class == CORE_WINDOW { kage_core::window::window_program(hwnd) } else { String::new() };
    Front {
        window: hwnd.0 as isize,
        search: SEARCH_PROGRAMS.iter().any(|name| program.eq_ignore_ascii_case(name)),
        // Com a linha do tempo, a do Windows 10 é uma janela do próprio Explorer.
        task_view: program.eq_ignore_ascii_case("explorer.exe")
            || (SWITCHER_CLASSES.contains(&class.as_str()) && fills_monitor(hwnd) && !alt_is_down()),
    }
}

/// O Alt+Tab e o ajudante de encaixe ocupam só um pedaço da tela.
fn fills_monitor(hwnd: HWND) -> bool {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) };
    let (window, screen) = (kage_core::window::visible_bounds(hwnd), info.rcMonitor);
    window.left <= screen.left && window.top <= screen.top && window.right >= screen.right && window.bottom >= screen.bottom
}

fn alt_is_down() -> bool {
    unsafe { GetAsyncKeyState(VK_MENU.0.into()) < 0 }
}

/// O monitor da janela da frente. O Iniciar e a pesquisa ganham o foco no monitor em que abrem.
pub fn front_monitor() -> isize {
    unsafe {
        let hwnd = GetForegroundWindow();
        let fallback = if hwnd.is_invalid() { MONITOR_DEFAULTTOPRIMARY } else { MONITOR_DEFAULTTONEAREST };
        MonitorFromWindow(hwnd, fallback).0 as isize
    }
}

/// A economia de bateria de sempre, ou a de energia que o Windows 11 tem também na tomada.
pub fn battery_saver() -> bool {
    let mut power = SYSTEM_POWER_STATUS::default();
    let classic = unsafe { GetSystemPowerStatus(&mut power) }.is_ok() && power.SystemStatusFlag == 1;
    classic || crate::watch::energy_saver()
}

/// A janela do Kage está aberta.
pub fn kage_is_open() -> bool {
    unsafe extern "system" fn find(hwnd: HWND, data: LPARAM) -> BOOL {
        let is_kage = !unsafe { GetPropW(hwnd, &HSTRING::from(kage_core::UI_WINDOW_PROP)) }.is_invalid();
        unsafe { *(data.0 as *mut bool) |= is_kage };
        BOOL((!is_kage).into())
    }
    let mut found = false;
    unsafe {
        let _ = EnumWindows(Some(find), LPARAM(&mut found as *mut bool as isize));
    }
    found
}
