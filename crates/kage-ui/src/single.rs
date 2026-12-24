//! Uma janela do Kage por vez. A janela se marca (`SetPropW` com [`kage_core::UI_WINDOW_PROP`])
//! e recebe, por uma mensagem registrada, os pedidos do menu da bandeja e de uma segunda abertura
//! do `kage.exe`: aparecer, abrir Atualizações, Customizar ou Novidades.
//!
//! Depois de uma atualização é a versão antiga que abre a nova. A nova espera a antiga fechar em
//! vez de se entregar a ela: senão as duas sairiam e o Kage não voltaria para a tela.

use std::cell::{Cell, RefCell};
use std::os::windows::fs::MetadataExt;
use std::time::Duration;

use kage_core::UiCommand;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, GetForegroundWindow, GetPropW, GetWindowThreadProcessId, HWND_NOTOPMOST,
    HWND_TOPMOST, IsIconic, PostMessageW, RegisterWindowMessageW, RemovePropW, SW_RESTORE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SetForegroundWindow, SetPropW, SetWindowPos, ShowWindow, WM_CLOSE,
};
use windows_core::{BOOL, HSTRING};

/// `kage.exe --apos-atualizar <pid>`: aberto pela versão anterior, que está fechando.
pub const AFTER_UPDATE_ARG: &str = "--apos-atualizar";
/// Quanto esperar a versão anterior fechar sozinha e, depois, pedindo.
const LEAVES_ALONE: Duration = Duration::from_secs(5);
const LEAVES_ASKED: Duration = Duration::from_secs(10);

type OnCommand = Box<dyn Fn(UiCommand)>;

thread_local! {
    static COMMAND_MESSAGE: Cell<u32> = const { Cell::new(0) };
    static ON_COMMAND: RefCell<Option<OnCommand>> = RefCell::new(None);
}

fn command_message() -> u32 {
    unsafe { RegisterWindowMessageW(&HSTRING::from(kage_core::UI_COMMAND_MESSAGE)) }
}

/// O que veio depois de `flag` na linha de comando.
fn argument(flag: &str) -> Option<String> {
    std::env::args().skip_while(|a| a != flag).nth(1)
}

/// A tela pedida na linha de comando (`--abrir atualizacoes`) ou pela notificação do Windows
/// (`kage:atualizar`); sem pedido, só abrir.
pub fn command_from_args() -> UiCommand {
    let from_notification = std::env::args().skip(1).find_map(|a| kage_core::url_request(&a).and_then(UiCommand::from_arg));
    from_notification
        .or_else(|| argument("--abrir").and_then(|name| UiCommand::from_arg(&name)))
        .unwrap_or(UiCommand::Show)
}

/// A janela do Kage que já está aberta, se houver.
fn existing_window() -> Option<HWND> {
    unsafe extern "system" fn find(hwnd: HWND, data: LPARAM) -> BOOL {
        let found = unsafe { &mut *(data.0 as *mut Option<HWND>) };
        if !unsafe { GetPropW(hwnd, &HSTRING::from(kage_core::UI_WINDOW_PROP)) }.is_invalid() {
            *found = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut found: Option<HWND> = None;
    unsafe {
        let _ = EnumWindows(Some(find), LPARAM(&mut found as *mut Option<HWND> as isize));
    }
    found
}

fn process_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

/// Espera a versão anterior sair, quando esta acabou de tomar o lugar dela. Devolve o processo
/// esperado; `None` numa abertura comum.
pub fn wait_for_previous() -> Option<u32> {
    let pid = argument(AFTER_UPDATE_ARG).and_then(|pid| pid.parse().ok()).or_else(outdated_window)?;
    if !ended_within(pid, LEAVES_ALONE) {
        if let Some(hwnd) = existing_window().filter(|h| process_of(*h) == pid) {
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        ended_within(pid, LEAVES_ASKED);
    }
    Some(pid)
}

/// O processo da janela aberta, se ela for de uma versão que já foi trocada: começou antes de o
/// `kage.exe` de agora ser gravado e o arquivo antigo continua em uso. As versões até a 0.1.6
/// abrem a nova sem avisar que estão saindo.
fn outdated_window() -> Option<u32> {
    let pid = process_of(existing_window()?);
    let file = std::env::current_exe().and_then(std::fs::metadata).ok()?;
    let placed = file.creation_time().max(file.last_write_time());
    (started_at(pid)? < placed && crate::update::old_window_running()).then_some(pid)
}

/// Quando o processo começou, na contagem do Windows (a mesma das datas de arquivo).
fn started_at(pid: u32) -> Option<u64> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let [mut started, mut a, mut b, mut c] = [FILETIME::default(); 4];
        let read = GetProcessTimes(process, &mut started, &mut a, &mut b, &mut c);
        let _ = CloseHandle(process);
        read.ok()?;
        Some((started.dwHighDateTime as u64) << 32 | started.dwLowDateTime as u64)
    }
}

fn ended_within(pid: u32, limit: Duration) -> bool {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
        let ended = WaitForSingleObject(process, limit.as_millis() as u32) == WAIT_OBJECT_0;
        let _ = CloseHandle(process);
        ended
    }
}

/// Antes de abrir a versão nova: esta janela deixa de ser "a janela do Kage" e não recebe mais
/// pedidos.
pub fn let_go(window: &slint::Window) {
    if let Some(hwnd) = crate::frame::hwnd(window) {
        let _ = unsafe { RemovePropW(hwnd, &HSTRING::from(kage_core::UI_WINDOW_PROP)) };
    }
}

/// Deixa o processo recém-aberto tomar a frente da tela.
pub fn allow_front(pid: u32) {
    let _ = unsafe { AllowSetForegroundWindow(pid) };
}

/// Traz a janela para a frente. Se o Windows não der a vez, ela ao menos fica por cima das outras.
pub fn bring_forward(window: &slint::Window) {
    let Some(hwnd) = crate::frame::hwnd(window) else { return };
    unsafe {
        let _ = SetForegroundWindow(hwnd);
        if GetForegroundWindow() != hwnd {
            for place in [HWND_TOPMOST, HWND_NOTOPMOST] {
                let _ = SetWindowPos(hwnd, Some(place), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }
}

/// Se já há uma janela aberta, traz ela para a frente com o pedido e devolve verdadeiro: esta
/// cópia pode sair sem abrir outra. A janela do processo `leaving` não conta.
pub fn hand_over(command: UiCommand, leaving: Option<u32>) -> bool {
    let Some(hwnd) = existing_window().filter(|h| Some(process_of(*h)) != leaving) else { return false };
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
        if command != UiCommand::Show {
            let _ = PostMessageW(Some(hwnd), command_message(), WPARAM(command as usize), LPARAM(0));
        }
    }
    true
}

/// Marca a janela e passa a atender os pedidos. Chamar depois que a janela do winit existe.
pub fn install(window: &slint::Window, on_command: impl Fn(UiCommand) + 'static) {
    let Some(hwnd) = crate::frame::hwnd(window) else { return };
    COMMAND_MESSAGE.set(command_message());
    ON_COMMAND.with(|c| *c.borrow_mut() = Some(Box::new(on_command)));
    unsafe {
        let _ = SetPropW(hwnd, &HSTRING::from(kage_core::UI_WINDOW_PROP), Some(HANDLE(std::ptr::dangling_mut())));
        let _ = SetWindowSubclass(hwnd, Some(subclass), 1, 0);
    }
}

unsafe extern "system" fn subclass(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
    let wanted = COMMAND_MESSAGE.get();
    if wanted != 0 && msg == wanted {
        if let Some(command) = UiCommand::from_code(wparam.0) {
            // Fora do tratamento da mensagem, para a tela não ser mexida no meio de um evento.
            slint::Timer::single_shot(Duration::ZERO, move || {
                ON_COMMAND.with(|c| {
                    if let Some(run) = c.borrow().as_ref() {
                        run(command);
                    }
                });
            });
        }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}
