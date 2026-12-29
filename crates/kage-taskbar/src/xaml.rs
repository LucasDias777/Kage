//! O lado de fora da barra do Windows 11: leva a peça [`kage-taskbar-xaml`](../../kage-taskbar-xaml) para
//! dentro do Explorer, pela interface de diagnóstico XAML do Windows, e manda os pedidos para ela.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use kage_core::BarLook;
use kage_core::window::{WINDOWS_11, windows_build};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, MODULEENTRY32W, Module32FirstW, Module32NextW, TH32CS_SNAPMODULE,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, FindWindowExW, FindWindowW, GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, HWND_MESSAGE, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_COPYDATA,
};
use windows_core::{BOOL, GUID, HRESULT, HSTRING, PCWSTR, s, w};

use order::{CLSID, Order, VERSION, window_class};

/// O pedido, do jeito que a peça lê.
#[allow(dead_code)]
#[path = "../../kage-taskbar-xaml/src/order.rs"]
mod order;

static PIECE: &[u8] = include_bytes!(env!("KAGE_XAML_DLL"));

/// Cada conexão de diagnóstico tem um número, e as ocupadas respondem "não encontrado".
const CONNECTIONS: u32 = 50;
const NOT_FOUND: HRESULT = HRESULT(0x8007_0490_u32 as i32);
/// Quanto esperar para tentar de novo: logo depois de entrar no Windows, a barra ainda está nascendo.
const TRY_AGAIN: Duration = Duration::from_secs(2);
const MAX_TRIES: u32 = 15;
/// Abaixo de [`CONNECTIONS`], para sobrar para outro programa.
const MAX_ENTRIES: u32 = 40;
/// Depois de desistir, quanto esperar para tentar de novo.
const REST: Duration = Duration::from_secs(120);
const PATIENCE_MS: u32 = 300;

type Initialize = unsafe extern "system" fn(PCWSTR, u32, PCWSTR, PCWSTR, GUID, PCWSTR) -> HRESULT;

/// Como a barra é desenhada, e por isso por onde ela se muda.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A do Windows 10, também quando outro programa a traz de volta no 11: obedece de fora.
    Classic,
    /// A das primeiras versões do 11: só os botões são XAML, e o fundo ainda obedece de fora.
    Mixed,
    /// A do 11 de hoje: o fundo também é XAML, e só muda por dentro.
    Xaml,
    /// Ainda está nascendo. Mexer agora deixaria um efeito na janela que o XAML depois não cobre.
    Unborn,
}

pub fn kind_of(bar: HWND) -> Kind {
    if windows_build().0 < WINDOWS_11 {
        return Kind::Classic;
    }
    // A principal decide por todas: nas primeiras versões do 11, só ela tem as duas janelas.
    let process = process_of(bar);
    let main = unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.ok().filter(|main| process_of(*main) == process);
    match islands(main.unwrap_or(bar)).len() {
        0 if has_new_taskbar(process) => Kind::Unborn,
        0 => Kind::Classic,
        1 if islands(bar).is_empty() => Kind::Unborn,
        1 => Kind::Xaml,
        _ => Kind::Mixed,
    }
}

/// As janelas de dentro da barra que mostram XAML, em qualquer profundidade.
pub fn islands(bar: HWND) -> Vec<HWND> {
    unsafe extern "system" fn visit(child: HWND, data: LPARAM) -> BOOL {
        let (mut class, mut title) = ([0u16; 64], [0u16; 64]);
        let read = |name: &[u16], len: i32| String::from_utf16_lossy(&name[..len.max(0) as usize]);
        let (class_len, title_len) = unsafe { (GetClassNameW(child, &mut class), GetWindowTextW(child, &mut title)) };
        if read(&class, class_len) == "Windows.UI.Composition.DesktopWindowContentBridge"
            && read(&title, title_len) == "DesktopWindowXamlSource"
        {
            unsafe { &mut *(data.0 as *mut Vec<HWND>) }.push(child);
        }
        BOOL(1)
    }
    let mut found: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumChildWindows(Some(bar), Some(visit), LPARAM(&mut found as *mut Vec<HWND> as isize)) };
    found
}

/// O Explorer carregou a `Taskbar.dll`, que só existe no Windows 11. Sem resposta, vale que sim: pintar por
/// fora uma barra que ainda vai virar XAML deixaria a cor presa por baixo dela.
fn has_new_taskbar(process: u32) -> bool {
    let mut found = false;
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, process) else { return true };
        let mut module = MODULEENTRY32W { dwSize: size_of::<MODULEENTRY32W>() as u32, ..Default::default() };
        let mut more = Module32FirstW(snapshot, &mut module).is_ok();
        while more && !found {
            let len = module.szExePath.iter().position(|&c| c == 0).unwrap_or(module.szExePath.len());
            let path = String::from_utf16_lossy(&module.szExePath[..len]).to_lowercase();
            found = path.ends_with(r"\system32\taskbar.dll");
            more = Module32NextW(snapshot, &mut module).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

/// A ligação com o Explorer.
pub struct Bridge {
    owner: HWND,
    log: fn(&str),
    /// Explorer em que a peça já entrou.
    explorer: u32,
    tried: Option<Instant>,
    tries: u32,
    /// Quantas vezes já entrou neste Explorer, contando tudo: cada uma ocupa uma conexão até ele fechar.
    entries: u32,
    /// Está lá dentro, respondendo.
    is_inside: bool,
}

impl Bridge {
    pub fn new(owner: HWND, log: fn(&str)) -> Self {
        Self { owner, log, explorer: 0, tried: None, tries: 0, entries: 0, is_inside: false }
    }

    /// Esquece as tentativas que não deram certo: o que as impedia pode ter passado. Isto é chamado a cada
    /// troca de janela, então só depois de um tempo.
    pub fn start_over(&mut self) {
        if self.tried.is_none_or(|at| at.elapsed() >= REST) {
            (self.tries, self.tried) = (0, None);
        }
    }

    /// Desistiu, por enquanto: a barra segue como o Windows desenha.
    pub fn is_stuck(&self) -> bool {
        !self.is_inside && (self.tries >= MAX_TRIES || self.entries >= MAX_ENTRIES)
    }

    /// Para o registro.
    pub fn state(&self) -> String {
        match () {
            _ if windows_build().0 < WINDOWS_11 => "não precisa da peça do Windows 11".into(),
            _ if self.is_inside => "a peça está no Explorer".into(),
            _ if self.tried.is_none() => "a peça ainda não foi precisa".into(),
            _ => format!("a peça não respondeu ({} tentativas)", self.entries),
        }
    }

    /// Pede a aparência. Falso enquanto a peça não estiver pronta: quem chama pede de novo.
    pub fn ask(&mut self, bar: HWND, look: &BarLook) -> bool {
        let order = order_for(self.owner, bar, look);
        let window = self.window(bar);
        self.is_inside = window.is_some();
        if let Some(window) = window {
            return send(window, &order);
        }
        // Sem a peça lá dentro a barra já está como o Windows desenha: não é para isso que ela entra.
        if order.is_plain() {
            return true;
        }
        self.enter(bar);
        false
    }

    /// A janela de pedidos, no Explorer desta barra.
    fn window(&self, bar: HWND) -> Option<HWND> {
        let window = unsafe { FindWindowExW(Some(HWND_MESSAGE), None, &window_class(), None) }.ok()?;
        (process_of(window) == process_of(bar)).then_some(window)
    }

    /// Pede ao Windows para carregar a peça no Explorer, uma vez por Explorer.
    fn enter(&mut self, bar: HWND) {
        let explorer = process_of(bar);
        if explorer != self.explorer {
            (self.explorer, self.tries, self.tried, self.entries) = (explorer, 0, None, 0);
        }
        if self.tries >= MAX_TRIES || self.entries >= MAX_ENTRIES || self.tried.is_some_and(|at| at.elapsed() < TRY_AGAIN) {
            return;
        }
        self.tries += 1;
        self.entries += 1;
        self.tried = Some(Instant::now());
        let given_up = self.tries == MAX_TRIES;
        match load(explorer) {
            Ok(()) if given_up => (self.log)("Windows 11: a peça está no Explorer, mas não acha o fundo da barra nesta versão."),
            Ok(()) if self.tries == 1 => (self.log)("Windows 11: a peça da barra foi para o Explorer."),
            Ok(()) => {}
            Err(reason) if self.tries == 1 || given_up => {
                (self.log)(&format!("Windows 11: a peça da barra não entrou (tentativa {}): {reason}", self.tries));
            }
            Err(_) => {}
        }
    }
}

fn order_for(owner: HWND, bar: HWND, look: &BarLook) -> Order {
    Order {
        owner: owner.0 as isize,
        bar: bar.0 as isize,
        style: look.style.index() as u32,
        color: look.color.to_bits(),
        line: look.line as u32,
        blur: look.blur_radius.into(),
    }
}

fn send(window: HWND, order: &Order) -> bool {
    let data = COPYDATASTRUCT {
        dwData: VERSION,
        cbData: size_of::<Order>() as u32,
        lpData: (order as *const Order).cast_mut().cast(),
    };
    let mut done = 0usize;
    let lparam = LPARAM(&data as *const COPYDATASTRUCT as isize);
    unsafe {
        SendMessageTimeoutW(window, WM_COPYDATA, WPARAM(0), lparam, SMTO_ABORTIFHUNG, PATIENCE_MS, Some(&mut done));
    }
    done == 1
}

fn process_of(window: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    pid
}

fn load(process: u32) -> Result<(), String> {
    let piece = unpack()?;
    let text = |e: windows_core::Error| e.message();
    let xaml = unsafe { LoadLibraryExW(w!("Windows.UI.Xaml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_err(text)?;
    let address = unsafe { GetProcAddress(xaml, s!("InitializeXamlDiagnosticsEx")) }.ok_or("o Windows não tem o diagnóstico XAML")?;
    let initialize = unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, Initialize>(address) };
    let piece = HSTRING::from(piece.as_os_str());
    let mut result = NOT_FOUND;
    for number in 1..=CONNECTIONS {
        let connection = HSTRING::from(format!("VisualDiagConnection{number}"));
        result = unsafe {
            initialize(PCWSTR(connection.as_ptr()), process, PCWSTR::null(), PCWSTR(piece.as_ptr()), CLSID, PCWSTR::null())
        };
        if result != NOT_FOUND {
            break;
        }
    }
    result.ok().map_err(|e| format!("{} (0x{:08X})", e.message(), e.code().0))
}

/// Grava a peça na pasta do Kage. O nome traz o conteúdo: a de uma versão anterior pode estar em uso, e
/// arquivo em uso não se troca.
fn unpack() -> Result<PathBuf, String> {
    let folder = kage_core::data_dir().join("windows-11");
    let mark = PIECE.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3));
    let path = folder.join(format!("barra-{mark:016x}.dll"));
    if std::fs::read(&path).is_ok_and(|bytes| bytes == PIECE) {
        return Ok(path);
    }
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    // As de versões anteriores saem quando o Explorer não as usa mais.
    for old in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
        let _ = std::fs::remove_file(old.path());
    }
    std::fs::write(&path, PIECE).map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, WINDOW_EX_STYLE, WNDCLASSW, WS_CHILD, WS_POPUP,
    };

    #[test]
    fn the_islands_inside_a_bar_are_counted() {
        unsafe extern "system" fn plain(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> windows::Win32::Foundation::LRESULT {
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let bridge = w!("Windows.UI.Composition.DesktopWindowContentBridge");
        let window = |class: PCWSTR, title: PCWSTR, parent: Option<HWND>| unsafe {
            let style = if parent.is_some() { WS_CHILD } else { WS_POPUP };
            CreateWindowExW(WINDOW_EX_STYLE(0), class, title, style, 0, 0, 9, 9, parent, None, None, None).unwrap()
        };
        let class = WNDCLASSW { lpfnWndProc: Some(plain), lpszClassName: bridge, ..Default::default() };
        unsafe { RegisterClassW(&class) };
        let bar = window(w!("Static"), w!("barra"), None);
        assert_eq!(islands(bar).len(), 0);
        window(bridge, w!("outra coisa"), Some(bar));
        assert_eq!(islands(bar).len(), 0, "o título também conta");
        let one = window(bridge, w!("DesktopWindowXamlSource"), Some(bar));
        assert_eq!(islands(bar), [one]);
        window(bridge, w!("DesktopWindowXamlSource"), Some(bar));
        assert_eq!(islands(bar).len(), 2);
        let _ = unsafe { DestroyWindow(bar) };
        assert!(!has_new_taskbar(std::process::id()));
    }

    #[test]
    fn only_the_windows_look_needs_no_piece() {
        use kage_core::BarStyle;
        assert!(order_for(HWND::default(), HWND::default(), &BarLook::of(BarStyle::Normal)).is_plain());
        let hidden = BarLook { line: false, ..BarLook::of(BarStyle::Normal) };
        assert!(!order_for(HWND::default(), HWND::default(), &hidden).is_plain());
        assert!(!order_for(HWND::default(), HWND::default(), &BarLook::of(BarStyle::Clear)).is_plain());
    }
}
