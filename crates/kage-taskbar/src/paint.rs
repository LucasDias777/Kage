//! Acha as barras de tarefas e muda a aparência delas.
//!
//! O efeito vem de `SetWindowCompositionAttribute`, a função do user32 com que o próprio Explorer pinta a
//! barra. Ela não é documentada nem está nos cabeçalhos: é procurada pelo nome. O Windows não deixa ler
//! de volta o efeito aplicado, por isso quem chama reaplica quando o Explorer pode ter mexido.

use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use kage_core::window::{WINDOWS_11, windows_build};
use kage_core::{BarLook, BarStyle};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateRectRgn, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFOEXW, MonitorFromPoint, MonitorFromWindow, SetWindowRgn};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{ABM_GETAUTOHIDEBAREX, APPBARDATA, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GA_ROOT, GWL_EXSTYLE, GetAncestor, GetClientRect, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsWindow, LWA_ALPHA, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, SetLayeredWindowAttributes, SetWindowLongPtrW, SW_HIDE, SW_SHOWNA, ShowWindow, WindowFromPoint, WM_DWMCOMPOSITIONCHANGED, WS_EX_LAYERED,
};
use windows_core::{BOOL, HSTRING, PCWSTR, s, w};

use crate::xaml::{Bridge, Kind, islands, kind_of};

const ACCENT_POLICY: u32 = 19;
/// Sem efeito nenhum.
const NOTHING: Accent = Accent { state: 0, flags: 0, color: 0, animation: 0 };
/// O desfoque e o acrílico, os estados que o Windows pode deixar de refazer.
const FIRST_BLUR: u32 = 3;
/// Pinta com a cor pedida, e não com a do tema.
const USE_COLOR: u32 = 2;
/// Pedidos seguidos à peça do Windows 11, um a cada 250 ms: dá tempo a um Explorer que está abrindo.
const MAX_ASKS: u32 = 160;
/// Quanto esperar o Explorer responder.
const PATIENCE_MS: u32 = 200;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Accent {
    state: u32,
    flags: u32,
    /// `0xAABBGGRR`.
    color: u32,
    animation: u32,
}

#[repr(C)]
struct Attribute {
    kind: u32,
    data: *mut c_void,
    size: usize,
}

/// O Windows não aceitou alguma mudança desde a última pergunta.
static REFUSED: AtomicBool = AtomicBool::new(false);

pub fn take_refused() -> bool {
    REFUSED.swap(false, Ordering::Relaxed)
}

type SetAttribute = unsafe extern "system" fn(HWND, *mut Attribute) -> BOOL;

fn set_attribute() -> Option<SetAttribute> {
    static FOUND: OnceLock<Option<SetAttribute>> = OnceLock::new();
    *FOUND.get_or_init(|| unsafe {
        let user32 = LoadLibraryExW(w!("user32.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let address = GetProcAddress(user32, s!("SetWindowCompositionAttribute"))?;
        Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, SetAttribute>(address))
    })
}

/// O desfoque simples saiu do Windows 11 nas compilações seguintes à primeira; ali o acrílico faz as vezes.
fn has_blur((build, revision): (u32, u32)) -> bool {
    build < WINDOWS_11 || (build == WINDOWS_11 && revision >= 282)
}

/// O que mandar ao Windows. `None` no normal: aí quem pinta é o Explorer.
fn accent(look: &BarLook) -> Option<Accent> {
    accent_for(look, has_blur(windows_build()))
}

fn accent_for(look: &BarLook, blur: bool) -> Option<Accent> {
    let color = |alpha: u8| u32::from_le_bytes([look.color.r, look.color.g, look.color.b, alpha]);
    let alpha = look.color.a;
    let (state, flags, color) = match look.style {
        BarStyle::Normal => return None,
        BarStyle::Opaque => (1, USE_COLOR, color(255)),
        BarStyle::Clear => (2, USE_COLOR, color(alpha)),
        BarStyle::Blur if blur => (3, USE_COLOR, color(alpha)),
        // Com a cor totalmente invisível o Windows desliga o acrílico; 1 de 255 não se nota.
        BarStyle::Blur | BarStyle::Acrylic => (4, 0, color(alpha.max(1))),
    };
    Some(Accent { state, flags, color, animation: 0 })
}

/// Vai trocar um efeito nosso por outro. Vindo do normal, quem estava lá era o Explorer, e não é preciso;
/// na primeira vez não se sabe quem era. Só a cor mudar também não conta.
fn needs_clearing(before: Option<&BarLook>, now: Accent) -> bool {
    before.is_none_or(|before| accent(before).is_some_and(|before| before.state != now.state))
}

/// Uma barra de tarefas.
#[derive(Debug)]
pub struct Bar {
    pub hwnd: HWND,
    pub monitor: HMONITOR,
    /// A identificação do monitor, pela qual a configuração guarda a aparência dele.
    pub id: String,
    /// O botão "Mostrar área de trabalho". Só a barra principal tem.
    peek_button: Option<HWND>,
    /// O que foi aplicado por último.
    shown: Option<BarLook>,
    kind: Kind,
    /// O pedido que a peça do Windows 11 ainda não atendeu, e quantas vezes já foi feito.
    owed: Option<(BarLook, u32)>,
    /// O efeito mudou com a barra fora da vista, e o desfoque pode ter se perdido. Ver [`Bar::cure`].
    may_be_broken: bool,
}

impl Bar {
    fn new(hwnd: HWND, monitor: HMONITOR, id: String) -> Self {
        let child = |parent: HWND, class: PCWSTR| unsafe { FindWindowExW(Some(parent), None, class, None) }.ok();
        let peek_button = child(hwnd, w!("TrayNotifyWnd")).and_then(|tray| child(tray, w!("TrayShowDesktopButtonWClass")));
        Self { hwnd, monitor, id, peek_button, shown: None, kind: kind_of(hwnd), owed: None, may_be_broken: false }
    }

    /// Sumiu, ou terminou de nascer depois de ser vista: é preciso achá-la de novo.
    pub fn has_changed(&self) -> bool {
        !unsafe { IsWindow(Some(self.hwnd)) }.as_bool() || kind_of(self.hwnd) != self.kind
    }

    pub fn is_same(&self, found: &Bar) -> bool {
        self.hwnd == found.hwnd && self.kind == found.kind
    }

    /// A mesma barra, no monitor em que foi achada agora.
    pub fn moved_to(self, found: Bar) -> Self {
        Self { monitor: found.monitor, id: found.id, peek_button: found.peek_button, ..self }
    }

    pub fn shown(&self) -> Option<BarLook> {
        self.shown
    }

    /// Quem pintou por último foi o Explorer.
    pub fn is_normal(&self) -> bool {
        self.shown.is_some_and(|look| look.style == BarStyle::Normal)
    }

    /// Muda a barra. Repetir a aparência que já está nela não faz nada.
    pub fn show(&mut self, look: BarLook) {
        if self.kind == Kind::Unborn {
            return;
        }
        let before = self.shown.replace(look);
        if before == Some(look) {
            return;
        }
        if self.kind == Kind::Xaml {
            // A janela já é transparente: quem tem cor é o fundo de dentro.
            self.owed = Some((look, 0));
            return;
        }
        match accent(&look) {
            Some(accent) => {
                let clear = needs_clearing(before.as_ref(), accent);
                self.may_be_broken = !clear && !self.is_seen();
                self.paint(accent, clear);
            }
            // Da primeira vez também: a barra pode ter ficado com o efeito de quem fechou sem devolver.
            None if before.is_none_or(|b| b.style != BarStyle::Normal) => {
                self.may_be_broken = !self.is_seen();
                self.give_back();
            }
            None => {}
        }
        if before.is_none_or(|b| b.peek_button != look.peek_button) {
            self.show_peek_button(look.peek_button);
        }
        if self.kind == Kind::Mixed && before.is_none_or(|b| b.line != look.line) {
            self.show_line(look.line);
        }
    }

    /// Aplica de novo o que já devia estar na barra, porque o Explorer pode ter repintado por cima.
    pub fn insist(&self) {
        if self.kind == Kind::Xaml {
            return;
        }
        if let Some(accent) = self.shown.as_ref().and_then(accent) {
            self.paint(accent, false);
        }
        if self.shown.is_some_and(|look| !look.peek_button) && !self.peek_button_is_layered() {
            self.show_peek_button(false);
        }
    }

    fn peek_button_is_layered(&self) -> bool {
        let layered = WS_EX_LAYERED.0 as isize;
        self.peek_button.is_none_or(|button| unsafe { GetWindowLongPtrW(button, GWL_EXSTYLE) } & layered != 0)
    }

    /// Manda para a peça do Windows 11 o que ela ainda não atendeu.
    pub fn settle(&mut self, bridge: &mut Bridge) {
        if let Some((look, asked)) = self.owed {
            self.owed = (!bridge.ask(self.hwnd, &look)).then_some((look, asked + 1));
        }
    }

    /// Falta a peça atender, e ainda vale acordar só para pedir. Depois disto, pede quando acordar por
    /// outro motivo.
    pub fn owes(&self) -> bool {
        self.owed.is_some_and(|(_, asked)| asked < MAX_ASKS)
    }

    /// Pede de novo o que já está na barra e não depende só do efeito da janela.
    pub fn ask_again(&mut self) {
        match (self.kind, self.shown) {
            (Kind::Xaml, Some(look)) => self.owed = Some((look, 0)),
            // O recorte que deixa a linha à vista tem o tamanho que a barra tinha.
            (Kind::Mixed, Some(look)) if look.line => self.show_line(true),
            _ => {}
        }
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// O Explorer acabou de repintar esta barra. Fora da vista, o desfoque pode ter se perdido.
    pub fn note_repaint(&mut self) {
        let has_ours = self.shown.as_ref().and_then(accent).is_some();
        self.may_be_broken |= has_ours && self.kind != Kind::Xaml && !self.is_seen();
    }

    /// Religa o efeito que pode ter se perdido. Uma vez só: cada uma custa uns 25 ms de tela parada, e em
    /// sequência congelaria tudo.
    pub fn cure(&mut self) {
        if !std::mem::take(&mut self.may_be_broken) {
            return;
        }
        match self.shown.as_ref().and_then(accent) {
            Some(accent) if accent.state >= FIRST_BLUR => self.paint(accent, true),
            Some(_) => {}
            // O normal também tem desfoque. Se a barra já apareceu, está certa, e mexer piscaria.
            None if !self.is_seen() => {
                self.set(NOTHING);
                self.give_back();
            }
            None => {}
        }
    }

    /// O Windows nem sempre refaz o desfoque ao passar de um efeito para outro: a barra fica transparente,
    /// e pedir o mesmo de novo não adianta. Desligando antes, ele refaz.
    fn paint(&self, accent: Accent, clear: bool) {
        if clear {
            self.set(NOTHING);
        }
        self.set(accent);
    }

    fn set(&self, mut accent: Accent) {
        let Some(set) = set_attribute() else { return };
        let mut attribute =
            Attribute { kind: ACCENT_POLICY, data: (&mut accent as *mut Accent).cast(), size: size_of::<Accent>() };
        // Com o Explorer reiniciando, a barra some no meio do caminho, e isso não é recusa.
        if !unsafe { set(self.hwnd, &mut attribute) }.as_bool() && unsafe { IsWindow(Some(self.hwnd)) }.as_bool() {
            REFUSED.store(true, Ordering::Relaxed);
        }
    }

    /// Alguma parte da barra está à vista: nem escondida sozinha, nem coberta por um jogo em tela cheia.
    fn is_seen(&self) -> bool {
        let mut area = RECT::default();
        if unsafe { GetWindowRect(self.hwnd, &mut area) }.is_err() {
            return false;
        }
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        // Três pontos ao longo dela, esteja deitada ou em pé.
        [1, 2, 3].iter().any(|quarter| {
            let along = |start: i32, size: i32, is_long: bool| start + if is_long { size * quarter / 4 } else { size / 2 };
            let point = POINT { x: along(area.left, width, width >= height), y: along(area.top, height, height > width) };
            // Escondida, a janela continua existindo do lado de fora do monitor.
            let on_screen = !unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONULL) }.is_invalid();
            let top = unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) };
            // O Iniciar e a pesquisa passam por cima dela por um instante ao abrir e fechar, e não a tampam.
            on_screen && (top == self.hwnd || kage_core::window::is_shell_window(top))
        })
    }

    /// O Explorer se pinta de novo, do jeito dele.
    fn give_back(&self) {
        unsafe {
            SendMessageTimeoutW(
                self.hwnd,
                WM_DWMCOMPOSITIONCHANGED,
                WPARAM(1),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                PATIENCE_MS,
                None,
            );
        }
    }

    /// A linha de cima das primeiras versões do Windows 11. Umas a desenham numa janela própria; nas outras
    /// ela fica por baixo da janela dos botões, que a deixa ver quando perde a primeira fileira de pontos.
    fn show_line(&self, visible: bool) {
        unsafe {
            if let Ok(line) = FindWindowExW(Some(self.hwnd), None, w!("WorkerW"), None) {
                let _ = ShowWindow(line, if visible { SW_SHOWNA } else { SW_HIDE });
                return;
            }
            let Some(&buttons) = islands(self.hwnd).first() else { return };
            let mut area = RECT::default();
            let region = if visible && GetClientRect(buttons, &mut area).is_ok() {
                let line = (GetDpiForWindow(buttons) as f32 / 96.0).round() as i32;
                Some(CreateRectRgn(0, line, area.right, area.bottom))
            } else {
                None
            };
            SetWindowRgn(buttons, region, true);
        }
    }

    /// Escondido, o botão continua no lugar e clicável: só fica invisível.
    fn show_peek_button(&self, visible: bool) {
        let Some(button) = self.peek_button else { return };
        unsafe {
            let style = GetWindowLongPtrW(button, GWL_EXSTYLE);
            let layered = WS_EX_LAYERED.0 as isize;
            if visible {
                if style & layered != 0 {
                    SetWindowLongPtrW(button, GWL_EXSTYLE, style & !layered);
                }
            } else {
                if style & layered == 0 {
                    SetWindowLongPtrW(button, GWL_EXSTYLE, style | layered);
                }
                let _ = SetLayeredWindowAttributes(button, COLORREF(0), 1, LWA_ALPHA);
            }
        }
    }

    /// Como o Windows desenha, com o botão à vista.
    pub fn restore(&mut self) {
        self.shown = None;
        self.show(BarLook::of(BarStyle::Normal));
    }
}

/// As janelas que parecem barras, sem conferir de quem são: barato, para notar que uma nasceu ou sumiu.
pub fn candidates() -> Vec<HWND> {
    let mut found = Vec::new();
    for class in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
        let class = HSTRING::from(class);
        let mut last = None;
        while let Ok(hwnd) = unsafe { FindWindowExW(None, last, &class, None) } {
            found.push(hwnd);
            last = Some(hwnd);
        }
    }
    // A ordem do Windows muda quando uma barra passa por cima da outra; quem compara quer saber só se são
    // as mesmas.
    found.sort_by_key(|bar| bar.0 as isize);
    found
}

/// O processo do Explorer que tem a barra principal.
pub fn explorer() -> u32 {
    let mut pid = 0u32;
    if let Some(bar) = candidates().into_iter().find(|&bar| is_explorer(bar)) {
        unsafe { GetWindowThreadProcessId(bar, Some(&mut pid)) };
    }
    pid
}

/// Todas as barras: a principal e as dos outros monitores.
pub fn bars() -> Vec<Bar> {
    let hiding = hiding_bars();
    let monitor_of = |hwnd: HWND| {
        // Escondida, a barra fica fora da tela dela e o Windows a põe no monitor vizinho.
        let known = hiding.iter().find(|(bar, _)| *bar == hwnd).map(|(_, monitor)| *monitor);
        known.unwrap_or_else(|| unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })
    };
    let ids = monitor_ids();
    // Outros programas criam janelas com o mesmo nome de classe.
    let bars = candidates().into_iter().filter(|&bar| is_explorer(bar));
    bars.map(|bar| {
        let monitor = monitor_of(bar);
        let id = ids.iter().find(|(m, _)| *m == monitor).map(|(_, id)| id.clone()).unwrap_or_default();
        Bar::new(bar, monitor, id)
    })
    .collect()
}

/// A identificação de cada monitor, a mesma que a janela do Kage usa.
fn monitor_ids() -> Vec<(HMONITOR, String)> {
    unsafe extern "system" fn visit(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        unsafe { &mut *(data.0 as *mut Vec<HMONITOR>) }.push(monitor);
        BOOL(1)
    }
    let mut found: Vec<HMONITOR> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(visit), LPARAM(&mut found as *mut Vec<HMONITOR> as isize));
    }
    let places: Vec<(String, i32, i32)> = found
        .iter()
        .map(|&monitor| {
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            let _ = unsafe { GetMonitorInfoW(monitor, (&mut info as *mut MONITORINFOEXW).cast()) };
            let len = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
            let area = info.monitorInfo.rcMonitor;
            (String::from_utf16_lossy(&info.szDevice[..len]), area.left, area.top)
        })
        .collect();
    found.into_iter().zip(kage_core::monitor_ids(&places)).collect()
}

fn is_explorer(hwnd: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    kage_core::window::process_name(pid).eq_ignore_ascii_case("explorer.exe")
}

/// As barras que se escondem sozinhas e o monitor de cada uma, perguntando a cada borda de cada tela.
fn hiding_bars() -> Vec<(HWND, HMONITOR)> {
    unsafe extern "system" fn visit(monitor: HMONITOR, _: HDC, area: *mut RECT, data: LPARAM) -> BOOL {
        let found = unsafe { &mut *(data.0 as *mut Vec<(HWND, HMONITOR)>) };
        for edge in 0..4 {
            let mut ask = APPBARDATA {
                cbSize: size_of::<APPBARDATA>() as u32,
                uEdge: edge,
                rc: unsafe { *area },
                ..Default::default()
            };
            let bar = HWND(unsafe { SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &mut ask) } as *mut c_void);
            if !bar.is_invalid() {
                found.push((bar, monitor));
            }
        }
        BOOL(1)
    }
    let mut found: Vec<(HWND, HMONITOR)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(visit), LPARAM(&mut found as *mut Vec<(HWND, HMONITOR)> as isize));
    }
    found
}

/// Devolve todas as barras ao Windows.
pub fn restore_all() {
    for bar in &mut bars() {
        bar.restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kage_core::BarColor;

    #[test]
    fn every_style_becomes_what_windows_expects() {
        let look = |style, alpha| BarLook { color: BarColor::new(0x11, 0x22, 0x33, alpha), ..BarLook::of(style) };
        assert_eq!(accent_for(&look(BarStyle::Normal, 9), true), None);
        let sent = |style, alpha| accent_for(&look(style, alpha), true).map(|a| (a.state, a.flags, a.color)).unwrap();
        assert_eq!(sent(BarStyle::Opaque, 0), (1, 2, 0xFF332211), "opaco cobre tudo");
        assert_eq!(sent(BarStyle::Clear, 0x80), (2, 2, 0x80332211));
        assert_eq!(sent(BarStyle::Blur, 0), (3, 2, 0x00332211));
        assert_eq!(sent(BarStyle::Acrylic, 0), (4, 0, 0x01332211), "invisível de todo desligaria o acrílico");
        assert_eq!(sent(BarStyle::Acrylic, 0x40), (4, 0, 0x40332211));
        assert_eq!(accent_for(&look(BarStyle::Blur, 0), false).unwrap().state, 4, "sem desfoque, vai o acrílico");
        assert_eq!(size_of::<Accent>(), 16);
        assert!(has_blur((19045, 1)) && has_blur((22000, 282)) && !has_blur((22000, 100)) && !has_blur((22631, 4000)));
    }

    #[test]
    fn the_effect_is_turned_off_between_two_of_ours() {
        let accent = |style| accent_for(&BarLook::of(style), true).unwrap();
        assert!(needs_clearing(None, accent(BarStyle::Acrylic)), "ao abrir, não se sabe o que estava lá");
        assert!(needs_clearing(Some(&BarLook::of(BarStyle::Clear)), accent(BarStyle::Acrylic)));
        assert!(!needs_clearing(Some(&BarLook::of(BarStyle::Normal)), accent(BarStyle::Acrylic)), "fechando o Iniciar, piscaria");
        let tinted = BarLook { color: BarColor::new(1, 2, 3, 99), ..BarLook::of(BarStyle::Acrylic) };
        assert!(!needs_clearing(Some(&tinted), accent(BarStyle::Acrylic)), "arrastando a cor, piscaria");
    }

    #[test]
    fn windows_has_the_function() {
        assert!(set_attribute().is_some());
    }
}
