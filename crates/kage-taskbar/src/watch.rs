//! Os avisos do Windows: a janela invisível do subaplicativo e os eventos das janelas dos outros programas.
//! Aqui só se anota o que aconteceu; quem age é o laço principal, com [`take`].

use std::cell::{Cell, RefCell};

use kage_core::{BarLook, MSG_QUIT, MSG_RELOAD, MSG_REPORT, MSG_START_OVER, MSG_TRY_LOOK, TASKBAR_WINDOW_CLASS};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromWindow};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification, UnregisterPowerSettingNotification,
};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::SystemServices::GUID_POWER_SAVING_STATUS;
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey, VK_F1,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyWindow, EVENT_OBJECT_CLOAKED,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_REORDER,
    EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_DESKTOPSWITCH, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, FindWindowW, GA_ROOT, GetAncestor, GetWindowThreadProcessId, IsZoomed, PBT_POWERSETTINGCHANGE, RegisterClassExW,
    RegisterWindowMessageW, RemovePropW, SPI_SETWORKAREA, SetPropW, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_CLOSE, WM_DISPLAYCHANGE,
    WM_DWMCOLORIZATIONCOLORCHANGED, WM_DWMCOMPOSITIONCHANGED, WM_ENDSESSION, WM_HOTKEY, WM_POWERBROADCAST, WM_SETTINGCHANGE, WM_THEMECHANGED, WM_WTSSESSION_CHANGE,
    WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows_core::{GUID, HSTRING, PCWSTR, Result, w};

use crate::shell::MSG_START_CHANGED;

/// `GUID_ENERGY_SAVER_STATUS`, do Windows 11.
const ENERGY_SAVER_STATUS: GUID = GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);
/// Começo e fim da espiada na área de trabalho. Não estão nos cabeçalhos do Windows.
const EVENT_SYSTEM_PEEKSTART: u32 = 0x21;
const EVENT_SYSTEM_PEEKEND: u32 = 0x22;

/// O que aconteceu desde a última consulta.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Told {
    pub quit: bool,
    pub reload: bool,
    pub report: bool,
    /// A aparência e o monitor dela ([`kage_core::monitor_key`]), ou zero para todos.
    pub try_look: Option<(BarLook, u32)>,
    /// O Explorer criou a barra de novo: reiniciou, ou só mudou a escala da tela principal.
    pub taskbar_created: bool,
    /// Ctrl+Alt+Shift+F1, ou "Refazer a barra" na bandeja.
    pub start_over: bool,
    /// Monitores, resolução ou área útil mudaram: as barras podem ser outras.
    pub bars_changed: bool,
    pub start_changed: bool,
    /// O Explorer pode ter repintado a barra.
    pub repainted: bool,
    /// O tema ou a cor do Windows mudou, ou a sessão voltou: o Explorer repinta tudo, sem pressa.
    pub theme: bool,
    /// Outra janela ganhou o foco.
    pub focus: bool,
    /// Alguma janela abriu, fechou, mudou de tamanho ou de foco.
    pub moved: bool,
}

thread_local! {
    static TOLD: RefCell<Told> = RefCell::default();
    static PEEKING: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    static ENERGY_SAVER: Cell<bool> = const { Cell::new(false) };
    /// A última janela que se mexeu: qual, em que monitor e se maximizada.
    static MOVED: Cell<(isize, isize, bool)> = const { Cell::new((0, 0, false)) };
}

fn tell(change: impl FnOnce(&mut Told)) {
    TOLD.with_borrow_mut(change);
}

pub fn take() -> Told {
    TOLD.take()
}

/// Chegou algo enquanto o laço trabalhava: não é hora de dormir.
pub fn has_news() -> bool {
    TOLD.with_borrow(|told| *told != Told::default())
}

pub fn peeking() -> bool {
    PEEKING.get()
}

/// O Explorer caiu, e com ele o aviso do fim da espiada.
pub fn forget_peek() {
    PEEKING.set(false);
}

pub fn energy_saver() -> bool {
    ENERGY_SAVER.get()
}

/// A janela de uma cópia que já está rodando.
pub fn running() -> Option<HWND> {
    unsafe { FindWindowW(&HSTRING::from(TASKBAR_WINDOW_CLASS), None) }.ok().filter(|h| !h.is_invalid())
}

pub fn has_ended(process: HANDLE) -> bool {
    unsafe { WaitForSingleObject(process, 0) == WAIT_OBJECT_0 }
}

/// Marca a janela do subaplicativo como em pausa ([`kage_core::TASKBAR_RESTING_PROP`]).
pub fn mark(window: HWND, name: &str, on: bool) {
    let name = HSTRING::from(name);
    unsafe {
        if on {
            let _ = SetPropW(window, &name, Some(HANDLE(1 as *mut _)));
        } else {
            let _ = RemovePropW(window, &name);
        }
    }
}

/// Janela invisível de topo: só as de topo recebem os avisos de tela, de energia e do Explorer.
pub struct Window {
    hwnd: HWND,
    power: Vec<HPOWERNOTIFY>,
}

impl Window {
    pub fn create() -> Result<Self> {
        let class_name = HSTRING::from(TASKBAR_WINDOW_CLASS);
        unsafe {
            TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
            let instance = GetModuleHandleW(None)?;
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(on_message),
                hInstance: instance.into(),
                lpszClassName: PCWSTR(class_name.as_ptr()),
                ..Default::default()
            };
            RegisterClassExW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                &class_name,
                w!("Kage"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            let _ = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
            let power = [GUID_POWER_SAVING_STATUS, ENERGY_SAVER_STATUS]
                .iter()
                .filter_map(|kind| RegisterPowerSettingNotification(hwnd.into(), kind, DEVICE_NOTIFY_WINDOW_HANDLE).ok())
                .collect();
            // Se outro programa já usa o atalho, fica com ele.
            let keys = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
            let _ = RegisterHotKey(Some(hwnd), 1, keys, VK_F1.0.into());
            Ok(Self { hwnd, power })
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            for power in self.power.drain(..) {
                let _ = UnregisterPowerSettingNotification(power);
            }
            let _ = UnregisterHotKey(Some(self.hwnd), 1);
            let _ = WTSUnRegisterSessionNotification(self.hwnd);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn on_message(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        MSG_QUIT | WM_CLOSE => {
            tell(|t| t.quit = true);
            return LRESULT(0);
        }
        // Recarregar desiste da aparência que estava sendo experimentada antes dele, e não da que vier depois.
        MSG_RELOAD => tell(|t| (t.reload, t.try_look) = (true, None)),
        MSG_REPORT => tell(|t| t.report = true),
        MSG_START_OVER => tell(|t| t.start_over = true),
        MSG_TRY_LOOK => tell(|t| t.try_look = Some(kage_core::BarLook::from_message(wparam.0, lparam.0))),
        MSG_START_CHANGED => tell(|t| (t.start_changed, t.repainted) = (true, true)),
        WM_ENDSESSION if wparam.0 != 0 => tell(|t| t.quit = true),
        WM_DISPLAYCHANGE => tell(|t| t.bars_changed = true),
        WM_SETTINGCHANGE if wparam.0 == SPI_SETWORKAREA.0 as usize => tell(|t| t.bars_changed = true),
        WM_HOTKEY => tell(|t| t.start_over = true),
        // Voltar da suspensão, desbloquear, trocar de tema ou de cor: o Explorer repinta tudo.
        WM_SETTINGCHANGE
        | WM_THEMECHANGED
        | WM_DWMCOLORIZATIONCOLORCHANGED
        | WM_DWMCOMPOSITIONCHANGED
        | WM_WTSSESSION_CHANGE
        | WM_POWERBROADCAST => {
            if message == WM_POWERBROADCAST && wparam.0 == PBT_POWERSETTINGCHANGE as usize {
                note_power(lparam);
            }
            tell(|t| (t.repainted, t.theme, t.moved) = (true, true, true));
        }
        created if created != 0 && created == TASKBAR_CREATED.get() => tell(|t| t.taskbar_created = true),
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// Guarda a economia de energia do Windows 11, que não aparece em mais lugar nenhum.
fn note_power(lparam: LPARAM) {
    if lparam.0 == 0 {
        return;
    }
    let setting = unsafe { &*(lparam.0 as *const POWERBROADCAST_SETTING) };
    if setting.PowerSetting == ENERGY_SAVER_STATUS {
        ENERGY_SAVER.set(setting.Data[0] != 0);
    }
}

/// Os eventos das janelas dos outros programas.
pub struct Hooks {
    always: Vec<HWINEVENTHOOK>,
    /// Abrir, fechar e minimizar, de todos os programas. São os que mais chegam, e só servem a quem muda a
    /// barra com janela aberta ou maximizada.
    windows: Vec<HWINEVENTHOOK>,
    /// Movimento e título, só do programa da frente: o Windows manda esses eventos a cada passo do mouse,
    /// e ouvir os de todos custaria processador o tempo inteiro.
    front: Vec<HWINEVENTHOOK>,
    followed: (u32, bool),
}

impl Hooks {
    pub fn new() -> Self {
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_DESKTOPSWITCH, EVENT_SYSTEM_PEEKEND),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ];
        let always = ranges.into_iter().filter_map(|(from, to)| listen(from, to, 0)).collect();
        Self { always, windows: Vec::new(), front: Vec::new(), followed: (0, false) }
    }

    /// Ouve as janelas dos programas, ou para de ouvir.
    pub fn care_for_windows(&mut self, yes: bool) {
        if yes == !self.windows.is_empty() {
            return;
        }
        drop_hooks(&mut self.windows);
        if yes {
            let ranges = [(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND), (EVENT_OBJECT_DESTROY, EVENT_OBJECT_REORDER)];
            self.windows = ranges.into_iter().filter_map(|(from, to)| listen(from, to, 0)).collect();
        } else {
            drop_hooks(&mut self.front);
            self.followed = (0, false);
        }
    }

    /// Passa a ouvir o movimento das janelas do programa desta aqui e, se alguma regra precisar, o título.
    pub fn follow(&mut self, window: HWND, titles: bool) {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if self.followed == (pid, titles) {
            return;
        }
        self.followed = (pid, titles);
        drop_hooks(&mut self.front);
        if pid != 0 {
            let title = titles.then_some(EVENT_OBJECT_NAMECHANGE);
            let events = [Some(EVENT_OBJECT_LOCATIONCHANGE), title].into_iter().flatten();
            self.front = events.filter_map(|e| listen(e, e, pid)).collect();
        }
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        drop_hooks(&mut self.always);
        drop_hooks(&mut self.windows);
        drop_hooks(&mut self.front);
    }
}

fn listen(from: u32, to: u32, pid: u32) -> Option<HWINEVENTHOOK> {
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    Some(unsafe { SetWinEventHook(from, to, None, Some(on_event), pid, 0, flags) }).filter(|h| !h.is_invalid())
}

fn drop_hooks(hooks: &mut Vec<HWINEVENTHOOK>) {
    for hook in hooks.drain(..) {
        let _ = unsafe { UnhookWinEvent(hook) };
    }
}

unsafe extern "system" fn on_event(_: HWINEVENTHOOK, event: u32, hwnd: HWND, object: i32, child: i32, _: u32, _: u32) {
    match event {
        EVENT_SYSTEM_PEEKSTART => PEEKING.set(true),
        EVENT_SYSTEM_PEEKEND => PEEKING.set(false),
        EVENT_SYSTEM_FOREGROUND => tell(|t| t.focus = true),
        EVENT_SYSTEM_DESKTOPSWITCH => {}
        // O resto só interessa da janela em si, e não do que está dentro dela.
        _ if object != 0 || child != 0 || hwnd.is_invalid() => return,
        // Destruída, ela já não responde e conta sempre; o que ainda responde e está dentro de outra, não.
        EVENT_OBJECT_HIDE | EVENT_OBJECT_DESTROY => {
            let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
            if !root.is_invalid() && root != hwnd {
                return;
            }
        }
        EVENT_OBJECT_SHOW | EVENT_OBJECT_LOCATIONCHANGE | EVENT_OBJECT_NAMECHANGE
            if unsafe { GetAncestor(hwnd, GA_ROOT) } != hwnd =>
        {
            return;
        }
        // Arrastar manda um destes por passo do mouse; só interessa trocar de monitor ou maximizar.
        EVENT_OBJECT_LOCATIONCHANGE => {
            let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) };
            let now = (hwnd.0 as isize, monitor.0 as isize, unsafe { IsZoomed(hwnd) }.as_bool());
            if MOVED.replace(now) == now {
                return;
            }
        }
        // A barra de um monitor que acabou de ligar.
        EVENT_OBJECT_SHOW if kage_core::window::window_class(hwnd) == "Shell_SecondaryTrayWnd" => {
            tell(|t| t.bars_changed = true);
        }
        _ => {}
    }
    tell(|t| t.moved = true);
}
