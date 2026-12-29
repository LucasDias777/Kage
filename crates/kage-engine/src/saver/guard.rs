//! A guarda do protetor de tela: a thread dona das janelas que cobrem os monitores. Ela ouve o teclado e o
//! mouse e tira as janelas sozinha, com prazo para tudo que depende do laço principal. Se ele travar (vídeo
//! que não abre, driver de vídeo reiniciando), a pessoa volta ao computador do mesmo jeito.
//!
//! O teclado e o mouse chegam por três caminhos, do mais completo ao mais simples: ganchos do Windows, que
//! também seguram a tecla que acordou para ela não cair no programa de baixo; as próprias janelas; e a hora
//! da última entrada, que o Windows conta mesmo quando os outros dois não ouvem.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, CloseHandle, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAK, DWMWA_TRANSITIONS_FORCEDISABLED, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    BLACK_BRUSH, GetMonitorInfoW, GetStockObject, HBRUSH, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{
    HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification, UnregisterPowerSettingNotification,
};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::SystemServices::GUID_SESSION_DISPLAY_STATUS;
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, OpenProcess, PROCESS_QUERY_INFORMATION, SetThreadPriority,
    THREAD_PRIORITY_ABOVE_NORMAL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE, DefWindowProcW, DestroyWindow, GetCursorPos,
    GetForegroundWindow, GetWindowThreadProcessId, HC_ACTION, HHOOK, HWND_TOPMOST, IsWindow,
    KBDLLHOOKSTRUCT, LLKHF_UP, LWA_ALPHA, MA_NOACTIVATE, MSLLHOOKSTRUCT, MsgWaitForMultipleObjects, PBT_APMRESUMESUSPEND,
    PBT_POWERSETTINGCHANGE, QS_ALLINPUT, RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_SHOWWINDOW, SetCursor, SetCursorPos, SetForegroundWindow, SetLayeredWindowAttributes, SetWindowPos,
    SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_CLOSE, WM_DISPLAYCHANGE, WM_KEYDOWN,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEHWHEEL, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_POINTERDOWN, WM_POWERBROADCAST, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR, WM_SYSKEYDOWN,
    WM_WTSSESSION_CHANGE, WM_XBUTTONDOWN, WM_XBUTTONUP, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows_core::{BOOL, PCWSTR, Result, w};

use super::decide::{Course, Event, Grip, News, Phase, Press, Travel, Unheard, dim_alpha, reveal_alpha};
use super::{Shared, last_input, windows_saver_is_running};

const CLASS: PCWSTR = w!("KageScreenSaver");
/// Conferência com o protetor quieto na tela, e durante o escurecer e a saída.
const CALM: Duration = Duration::from_millis(250);
const BRISK: Duration = Duration::from_millis(10);
/// A barra de tarefas e outros programas "sempre visíveis" sobem de novo por conta própria.
const RAISE_EVERY: Duration = Duration::from_secs(1);

const WTS_CONSOLE_DISCONNECT: usize = 0x2;
const WTS_REMOTE_CONNECT: usize = 0x3;
const WTS_SESSION_LOCK: usize = 0x7;

/// O que os ganchos e as janelas anotaram. Quem age é o laço da guarda.
#[derive(Default)]
struct Told {
    woke: bool,
    /// Chegou alguma entrada desde a última conferência, mesmo que só uma tremida do mouse.
    heard: bool,
    locked: bool,
    display_off: bool,
    display_changed: bool,
    /// Há janela do protetor por cima da tela.
    on_screen: bool,
    /// O protetor do Windows está na frente: a tecla é para ele.
    hands_off: bool,
    travel: Travel,
    grip: Grip,
}

thread_local! {
    static TOLD: RefCell<Told> = RefCell::default();
}

/// Nada aqui dentro chama o Windows: ele poderia voltar para os ganchos no meio.
fn told<R>(work: impl FnOnce(&mut Told) -> R) -> R {
    TOLD.with_borrow_mut(work)
}

/// Uma tecla, um botão ou a rodinha. Verdadeiro quando não deve passar adiante.
fn pressed(event: Event) -> bool {
    let now = Instant::now();
    told(|t| {
        t.heard = true;
        t.woke |= t.on_screen;
        let on_screen = t.on_screen;
        !t.hands_off && t.grip.takes(event, on_screen, now)
    })
}

fn moved(to: POINT) {
    let now = Instant::now();
    told(|t| {
        // Mostrar ou tirar uma janela debaixo do mouse também gera um "movimento", sem ninguém mexer.
        t.heard |= !t.travel.is_at((to.x, to.y));
        t.woke |= t.travel.moved(now, (to.x, to.y)) && t.on_screen;
    });
}

fn cursor() -> Option<POINT> {
    let mut at = POINT::default();
    unsafe { GetCursorPos(&mut at) }.is_ok().then_some(at)
}

pub fn run(shared: Arc<Shared>, monitors: Vec<RECT>, fade: bool, known_input: u32) {
    unsafe {
        shared.guard_thread.store(GetCurrentThreadId(), Ordering::SeqCst);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }
    let start = cursor().unwrap_or_default();
    told(|t| *t = Told { on_screen: true, travel: Travel::from((start.x, start.y)), ..Default::default() });
    let hooks = Hooks::new();
    let mut stage = match Stage::new(&monitors, fade) {
        Ok(stage) => stage,
        Err(e) => {
            shared.fail(format!("não criou as janelas: {e}"));
            shared.set_phase(Phase::Gone);
            return;
        }
    };
    shared.publish(stage.tops.iter().zip(&monitors).map(|(hwnd, rect)| (*rect, hwnd.0 as isize)).collect());

    let mut course = Course::new(Instant::now(), fade);
    let mut unheard = Unheard::new(known_input);
    let mut shown = Phase::Dimming;
    let mut raised = Instant::now();
    loop {
        crate::pump_messages();
        let now = Instant::now();
        shared.beat.fetch_add(1, Ordering::SeqCst);
        if let Some(at) = cursor() {
            moved(at);
        }
        let (windows_saver, last) = (windows_saver_is_running(), last_input());
        let (woke, locked, display_off, display_changed) = told(|t| {
            t.hands_off = windows_saver;
            t.woke |= unheard.woke(now, last, std::mem::take(&mut t.heard)) && t.on_screen;
            (t.woke, t.locked, t.display_off, std::mem::take(&mut t.display_changed))
        });
        shared.resting.store(display_off || windows_saver, Ordering::SeqCst);
        if (display_changed && !still_fits(&monitors)) || (windows_saver && shown < Phase::Showing) {
            shared.trouble();
        }

        let phase = course.step(now, &News { woke, locked, ..shared.news() });
        if phase != shown {
            stage.follow(phase, hooks.are_on());
            if phase == Phase::Locking {
                lock(&shared);
            }
            if !phase.is_on_screen() {
                told(|t| t.on_screen = false);
            }
            if let Some(end) = course.end() {
                shared.ended.store(end as u8, Ordering::SeqCst);
            }
            // O laço principal só sabe depois de a tela estar como a fase diz.
            shared.set_phase(phase);
            (shown, raised) = (phase, now);
            continue;
        }
        stage.fade(phase, course.spent(now));
        if phase == Phase::Gone && !told(|t| t.grip.is_holding(now)) {
            return;
        }
        if phase.is_on_screen() && !windows_saver && now.saturating_duration_since(raised) >= RAISE_EVERY {
            stage.raise();
            raised = now;
        }

        let calm = phase == Phase::Showing && stage.curtain.is_none() && !unheard.has_doubt();
        let timeout = if calm { CALM } else { BRISK };
        unsafe {
            MsgWaitForMultipleObjects(None, false, timeout.as_millis() as u32, QS_ALLINPUT);
        }
    }
}

/// Pede ao Windows para bloquear a sessão. Noutra thread: se a chamada demorar, o prazo da saída continua
/// correndo.
fn lock(shared: &Arc<Shared>) {
    let shared = shared.clone();
    std::thread::spawn(move || {
        if let Err(e) = unsafe { LockWorkStation() } {
            shared.fail(format!("o Windows não bloqueou a sessão: {e}"));
            shared.lock_failed.store(true, Ordering::SeqCst);
        }
    });
}

/// Os monitores cobertos continuam no mesmo lugar e do mesmo tamanho. Um monitor a mais é o laço principal que nota.
fn still_fits(monitors: &[RECT]) -> bool {
    let same = |rect: &RECT| unsafe {
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        GetMonitorInfoW(MonitorFromRect(rect, MONITOR_DEFAULTTONULL), &mut info).as_bool() && info.rcMonitor == *rect
    };
    monitors.iter().all(same)
}

// ---------- as janelas ----------

struct Stage {
    /// Uma por monitor, na ordem recebida. O laço principal desenha o wallpaper nelas.
    tops: Vec<HWND>,
    /// A cortina preta do escurecer, por cima de tudo. Vai embora assim que o wallpaper surge.
    curtain: Option<HWND>,
    /// Quem estava em foco, se o protetor precisou tomar o foco.
    focus_was: Option<HWND>,
    power: Option<HPOWERNOTIFY>,
}

impl Stage {
    fn new(monitors: &[RECT], fade: bool) -> Result<Self> {
        register();
        let mut stage = Self { tops: Vec::new(), curtain: None, focus_was: None, power: None };
        let base = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        for rect in monitors {
            let top = create(base, rect)?;
            stage.tops.push(top);
            // Encoberta pelo próprio Windows, ela já existe para receber quadros e ninguém a vê: quando aparece,
            // já tem a imagem.
            set_flag(top, DWMWA_CLOAK, true)?;
            show(top)?;
        }
        if let Some(&first) = stage.tops.first() {
            unsafe {
                let _ = WTSRegisterSessionNotification(first, NOTIFY_FOR_THIS_SESSION);
                stage.power =
                    RegisterPowerSettingNotification(first.into(), &GUID_SESSION_DISPLAY_STATUS, DEVICE_NOTIFY_WINDOW_HANDLE).ok();
            }
        }
        if fade {
            let curtain = create(base | WS_EX_LAYERED, &crate::layout::bounding(monitors.iter().copied()))?;
            stage.curtain = Some(curtain);
            unsafe { SetLayeredWindowAttributes(curtain, COLORREF(0), 0, LWA_ALPHA)? };
            show(curtain)?;
            stage.raise();
        }
        Ok(stage)
    }

    fn follow(&mut self, phase: Phase, hooked: bool) {
        match phase {
            Phase::Showing => {
                for &top in &self.tops {
                    let _ = set_flag(top, DWMWA_CLOAK, false);
                }
                self.raise();
                // Sem o mouse se mexer, o Windows não pergunta à janela nova qual é o cursor, e ele ficaria à vista.
                // Pôr no mesmo lugar o faz perguntar, e não conta como alguém mexendo.
                if let Some(at) = cursor() {
                    let _ = unsafe { SetCursorPos(at.x, at.y) };
                }
                self.take_focus(hooked);
            }
            Phase::Hidden | Phase::Gone => {
                self.give_focus_back();
                for hwnd in self.curtain.iter().chain(&self.tops) {
                    let _ = unsafe { ShowWindow(*hwnd, SW_HIDE) };
                }
                if phase == Phase::Gone {
                    self.destroy();
                }
            }
            _ => {}
        }
    }

    /// O preto da cortina neste ponto.
    fn fade(&mut self, phase: Phase, spent: Duration) {
        let Some(curtain) = self.curtain else { return };
        let alpha = match phase {
            Phase::Dimming => Some(dim_alpha(spent)),
            Phase::Ready => Some(255),
            Phase::Showing => reveal_alpha(spent),
            _ => return,
        };
        unsafe {
            let _ = match alpha {
                Some(alpha) => SetLayeredWindowAttributes(curtain, COLORREF(0), alpha, LWA_ALPHA),
                None => {
                    self.curtain = None;
                    DestroyWindow(curtain)
                }
            };
        }
    }

    /// Volta para a frente de tudo, com a cortina por último.
    fn raise(&self) {
        for hwnd in self.tops.iter().chain(&self.curtain) {
            let _ = show(*hwnd);
        }
    }

    /// Sem os ganchos, a tecla que acorda iria para o programa em foco: aí o protetor toma o foco. Com eles
    /// não precisa, e o programa de baixo nem percebe que o protetor passou. O Windows pode recusar.
    fn take_focus(&mut self, hooked: bool) {
        let Some(&first) = self.tops.first() else { return };
        unsafe {
            let front = GetForegroundWindow();
            if front.is_invalid() || (hooked && !is_out_of_reach(front)) {
                return;
            }
            if SetForegroundWindow(first).as_bool() {
                self.focus_was = Some(front);
            }
        }
    }

    fn give_focus_back(&mut self) {
        let Some(before) = self.focus_was.take() else { return };
        unsafe {
            if self.tops.contains(&GetForegroundWindow()) && IsWindow(Some(before)).as_bool() {
                let _ = SetForegroundWindow(before);
            }
        }
    }

    fn destroy(&mut self) {
        unsafe {
            if let Some(power) = self.power.take() {
                let _ = UnregisterPowerSettingNotification(power);
            }
            if let Some(&first) = self.tops.first() {
                let _ = WTSUnRegisterSessionNotification(first);
            }
            for hwnd in self.curtain.take().into_iter().chain(self.tops.drain(..)) {
                let _ = DestroyWindow(hwnd);
            }
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.destroy();
    }
}

/// Os ganchos não ouvem o teclado de um programa de administrador, e a janela não cobre o menu Iniciar nem
/// a central de ações: nesses casos só o foco resolve.
fn is_out_of_reach(front: HWND) -> bool {
    if kage_core::window::window_class(front) == "Windows.UI.Core.CoreWindow" {
        return true;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(front, Some(&mut pid));
        match OpenProcess(PROCESS_QUERY_INFORMATION, false, pid) {
            Ok(process) => {
                let _ = CloseHandle(process);
                false
            }
            Err(_) => true,
        }
    }
}

fn register() {
    static REGISTER: std::sync::Once = std::sync::Once::new();
    REGISTER.call_once(|| unsafe {
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: GetModuleHandleW(None).map(Into::into).unwrap_or_default(),
            // Preta enquanto não há imagem, e nos monitores sem wallpaper. Sem cursor: ele some sobre ela.
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);
    });
}

fn create(style: windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE, rect: &RECT) -> Result<HWND> {
    let hwnd = unsafe {
        CreateWindowExW(
            style,
            CLASS,
            w!("Kage"),
            WS_POPUP,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )?
    };
    // Sem a animação do Windows ao abrir e fechar: o protetor sai de uma vez.
    let _ = set_flag(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, true);
    Ok(hwnd)
}

fn set_flag(hwnd: HWND, what: DWMWINDOWATTRIBUTE, on: bool) -> Result<()> {
    let on = BOOL::from(on);
    unsafe { DwmSetWindowAttribute(hwnd, what, (&on as *const BOOL).cast(), size_of::<BOOL>() as u32) }
}

/// Mostra na frente de tudo, sem tirar o foco de ninguém. O `ShowWindow` não serve: na primeira vez ele obedece
/// a quem abriu o motor, que pode ter pedido tudo escondido.
fn show(hwnd: HWND) -> Result<()> {
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW;
    unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_SETCURSOR => {
            unsafe { SetCursor(None) };
            return LRESULT(1);
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            if let Some(at) = cursor() {
                moved(at);
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_MOUSEWHEEL
        | WM_MOUSEHWHEEL | WM_POINTERDOWN | WM_CLOSE => {
            told(|t| t.woke = true);
            return LRESULT(0);
        }
        // Ligaram o computador que estava suspenso.
        WM_POWERBROADCAST if wparam.0 == PBT_APMRESUMESUSPEND as usize => told(|t| t.woke = true),
        WM_POWERBROADCAST if wparam.0 == PBT_POWERSETTINGCHANGE as usize && lparam.0 != 0 => {
            let setting = unsafe { &*(lparam.0 as *const POWERBROADCAST_SETTING) };
            if setting.PowerSetting == GUID_SESSION_DISPLAY_STATUS {
                let off = setting.Data[0] == 0;
                told(|t| t.display_off = off);
            }
        }
        // Bloqueada, trocada por outro usuário ou aberta de longe: a tela já não é desta pessoa.
        WM_WTSSESSION_CHANGE if matches!(wparam.0, WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_CONNECT) => {
            told(|t| t.locked = true);
        }
        WM_DISPLAYCHANGE => told(|t| t.display_changed = true),
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

// ---------- os ganchos ----------

/// Só existem com o protetor na tela.
struct Hooks(Vec<HHOOK>);

impl Hooks {
    fn new() -> Self {
        let module: Option<HINSTANCE> = unsafe { GetModuleHandleW(None) }.ok().map(Into::into);
        let keyboard = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), module, 0) };
        let mouse = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), module, 0) };
        Self([keyboard, mouse].into_iter().flatten().collect())
    }

    fn are_on(&self) -> bool {
        self.0.len() == 2
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        for hook in self.0.drain(..) {
            let _ = unsafe { UnhookWindowsHookEx(hook) };
        }
    }
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let key = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let press = Press::Key(key.vkCode);
        let up = key.flags.0 & LLKHF_UP.0 != 0;
        if pressed(if up { Event::Up(press) } else { Event::Down(press) }) {
            return LRESULT(1);
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn on_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let mouse = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        // Os dois botões de lado dividem a mesma mensagem.
        let side = Press::Button(3 + (mouse.mouseData >> 16));
        let event = match wparam.0 as u32 {
            WM_LBUTTONDOWN => Some(Event::Down(Press::Button(0))),
            WM_LBUTTONUP => Some(Event::Up(Press::Button(0))),
            WM_RBUTTONDOWN => Some(Event::Down(Press::Button(1))),
            WM_RBUTTONUP => Some(Event::Up(Press::Button(1))),
            WM_MBUTTONDOWN => Some(Event::Down(Press::Button(2))),
            WM_MBUTTONUP => Some(Event::Up(Press::Button(2))),
            WM_XBUTTONDOWN => Some(Event::Down(side)),
            WM_XBUTTONUP => Some(Event::Up(side)),
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => Some(Event::Wheel),
            _ => None,
        };
        match event {
            Some(event) if pressed(event) => return LRESULT(1),
            Some(_) => {}
            // O movimento sempre passa: retido, o cursor congelaria.
            None => moved(mouse.pt),
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A guarda sozinha, sem ninguém respondendo do outro lado, escurece a tela e a devolve.
    #[test]
    #[ignore = "cobre a tela principal de preto por uns 6 s: só na Área Restrita do Windows"]
    fn leaves_by_itself_when_the_main_loop_never_answers() {
        let main = crate::monitors::enumerate().into_iter().find(|m| m.primary).expect("monitor principal").rect;
        let shared = Arc::new(Shared::new(false));
        let theirs = shared.clone();
        let started = Instant::now();
        let guard = std::thread::spawn(move || run(theirs, vec![main], true, last_input()));
        while shared.window_over(main).is_none() {
            assert!(started.elapsed() < Duration::from_secs(2), "as janelas não apareceram");
            std::thread::sleep(Duration::from_millis(5));
        }
        let window = shared.window_over(main).unwrap();
        assert!(unsafe { IsWindow(Some(window)) }.as_bool());
        guard.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
        assert_eq!(shared.phase(), Phase::Gone);
        assert!(!unsafe { IsWindow(Some(window)) }.as_bool(), "sobrou janela por cima da tela");
    }
}
