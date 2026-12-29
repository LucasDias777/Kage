//! Ícone do Kage na bandeja do sistema. Duplo clique abre a janela; o clique direito abre o menu:
//! Abrir o Kage, Fechar todos os wallpapers, Pausar wallpapers, Alterar wallpaper, Customizar
//! wallpaper, Barra de tarefas, o estado da atualização, Relatar um problema e Sair. Pausado pelo menu, o ícone
//! fica cinza. O motor também procura versão nova (logo depois de abrir e a cada 12 horas) e avisa:
//! pela janela do Kage, se ela estiver à vista; senão, por uma notificação do Windows; e, se o
//! Windows não a aceitar, pelo balão do ícone.
//!
//! Tudo roda na thread do motor, dentro do tratamento de mensagens da janela invisível dele;
//! só a consulta ao GitHub vai para outra thread e volta por mensagem.

use std::cell::RefCell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU8, AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

use kage_core::{BarScene, BarScenes, BarStyle, UiCommand, t, tf};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateDIBSection, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint,
    GetObjectW, HBITMAP, HGDIOBJ, ReleaseDC,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetSystemMetricsForDpi, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    SHDefExtractIconW, ShellExecuteW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, CreatePopupMenu, DestroyIcon, DestroyMenu, EnumWindows, GetCursorPos, GetIconInfo, GetPropW,
    HICON, HMENU, ICONINFO, IsIconic, MENU_ITEM_FLAGS, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_STRING, PostMessageW,
    RegisterWindowMessageW, SM_CXSMICON, SW_RESTORE, SW_SHOWNORMAL, SetForegroundWindow, SetMenuDefaultItem, ShowWindow,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenuEx, WM_CLOSE, WM_DISPLAYCHANGE, WM_LBUTTONDBLCLK, WM_NULL, WM_RBUTTONUP,
};
use windows_core::{BOOL, HSTRING, PCWSTR, w};

use crate::skinhost::{append, separator, theme_menus};
use crate::{carousel, log, monitors, toast, watch};

/// WM_APP + 48: aviso do ícone (clique, balão).
pub const MSG_TRAY: u32 = 0x8000 + 48;
/// WM_APP + 49: há versão nova e só resta o balão para avisar.
pub const MSG_UPDATE_BALLOON: u32 = 0x8000 + 49;
/// WM_USER + 5: clicaram no balão.
const NIN_BALLOONUSERCLICK: u32 = 0x0400 + 5;
const ICON_ID: u32 = 1;
const ISSUES_URL: &str = "https://github.com/LucasDias777/Kage/issues/new";
/// O ícone deve estar na bandeja; [`SHOWN`] diz se está.
static WANTED: AtomicBool = AtomicBool::new(false);
const TRY_ICON_AGAIN: Duration = Duration::from_secs(3);
const FIRST_CHECK: Duration = Duration::from_secs(20);
const CHECK_EVERY: Duration = Duration::from_secs(12 * 60 * 60);

const ID_OPEN: usize = 1;
const ID_CLOSE_ALL: usize = 2;
const ID_PAUSE: usize = 3;
const ID_CHANGE: usize = 4;
const ID_CUSTOMIZE: usize = 5;
const ID_UPDATE: usize = 6;
const ID_REPORT: usize = 7;
const ID_EXIT: usize = 8;
const ID_BAR: usize = 9;
const ID_BAR_OPTIONS: usize = 10;
const ID_BAR_REDO: usize = 11;
const ID_BAR_SYNC: usize = 12;
/// Os itens de cada situação da barra: a primeira começa aqui, e cada uma tem `BAR_STEP` números. Com cada
/// monitor por si, os do monitor 1 começam `BAR_MONITOR` depois, os do 2 no dobro, e assim por diante.
const ID_BAR_SCENES: usize = 100;
const BAR_STEP: usize = 10;
const BAR_MONITOR: usize = 100;
/// Dentro da situação: ligar, os cinco estilos a partir de `BAR_STYLE`, a cor, o botão da área de trabalho e a linha de cima.
const BAR_ON: usize = 0;
const BAR_STYLE: usize = 1;
const BAR_COLOR: usize = 6;
const BAR_PEEK: usize = 7;
const BAR_LINE: usize = 8;

/// Estado da procura de versão nova, como o item do menu mostra.
const CHECKING: u8 = 0;
const UP_TO_DATE: u8 = 1;
const AVAILABLE: u8 = 2;
const FAILED: u8 = 3;
const NOT_CHECKING: u8 = 4;

static OWNER: AtomicIsize = AtomicIsize::new(0);
static SHOWN: AtomicBool = AtomicBool::new(false);
static PAUSED: AtomicBool = AtomicBool::new(false);
static UPDATE: AtomicU8 = AtomicU8::new(CHECKING);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static LATEST: Mutex<String> = Mutex::new(String::new());
static ANNOUNCED: Mutex<String> = Mutex::new(String::new());

thread_local! {
    /// Ícone normal e o cinza (pausado). Só a thread do motor mexe neles.
    static ICONS: RefCell<Option<(HICON, HICON)>> = const { RefCell::new(None) };
}

/// Os wallpapers estão pausados pelo menu da bandeja (as skins continuam).
pub fn user_paused() -> bool {
    PAUSED.load(Ordering::SeqCst)
}

/// Prepara o ícone (sem mostrar) e começa a procurar versão nova em segundo plano.
pub fn init(owner: HWND) {
    OWNER.store(owner.0 as isize, Ordering::SeqCst);
    TASKBAR_CREATED.store(unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }, Ordering::SeqCst);
    ICONS.with(|icons| *icons.borrow_mut() = load_icons());
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK);
        loop {
            check_for_update();
            std::thread::sleep(CHECK_EVERY);
        }
    });
}

/// Mostra ou tira o ícone (opção "Ícone da bandeja do sistema").
pub fn set_visible(visible: bool) {
    WANTED.store(visible, Ordering::SeqCst);
    if visible == SHOWN.load(Ordering::SeqCst) {
        return;
    }
    if visible {
        if notify(NIM_ADD, |_| {}) {
            SHOWN.store(true, Ordering::SeqCst);
        }
    } else {
        notify(NIM_DELETE, |_| {});
        SHOWN.store(false, Ordering::SeqCst);
    }
}

/// Com o Windows ainda abrindo, o Explorer pode recusar o ícone. Tenta de novo até ele aceitar.
pub fn poll() {
    thread_local! {
        static TRIED: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) };
    }
    if !WANTED.load(Ordering::SeqCst) || SHOWN.load(Ordering::SeqCst) {
        return;
    }
    if TRIED.get().is_none_or(|at| at.elapsed() >= TRY_ICON_AGAIN) {
        TRIED.set(Some(std::time::Instant::now()));
        set_visible(true);
    }
}

/// Mudou a escala da tela: o ícone tem outro tamanho.
fn renew_icons() {
    let Some(fresh) = load_icons() else { return };
    let old = ICONS.with(|icons| icons.borrow_mut().replace(fresh));
    if SHOWN.load(Ordering::SeqCst) {
        notify(NIM_MODIFY, |_| {});
    }
    if let Some((normal, grey)) = old {
        unsafe {
            let _ = DestroyIcon(normal);
            if grey != normal {
                let _ = DestroyIcon(grey);
            }
        }
    }
}

/// Tira o ícone ao encerrar (sem isso ele fica na bandeja até alguém passar o mouse).
pub fn remove() {
    set_visible(false);
    ICONS.with(|icons| {
        if let Some((normal, grey)) = icons.borrow_mut().take() {
            unsafe {
                let _ = DestroyIcon(normal);
                let _ = DestroyIcon(grey);
            }
        }
    });
}

/// Mensagens da janela invisível que são da bandeja. Devolve verdadeiro se tratou.
pub fn handle(msg: u32, lparam: LPARAM) -> bool {
    if msg == MSG_TRAY {
        match lparam.0 as u32 {
            WM_LBUTTONDBLCLK => open_ui(UiCommand::Show),
            WM_RBUTTONUP => show_menu(),
            NIN_BALLOONUSERCLICK => open_ui(UiCommand::Updates),
            _ => {}
        }
        return true;
    }
    if msg == MSG_UPDATE_BALLOON {
        show_balloon();
        return true;
    }
    if msg == WM_DISPLAYCHANGE {
        // Segue para quem mais cuida dela.
        renew_icons();
        return false;
    }
    let taskbar = TASKBAR_CREATED.load(Ordering::SeqCst);
    if taskbar != 0 && msg == taskbar {
        // O Explorer reiniciou: a bandeja nova não tem o ícone, e o wallpaper perdeu a camada
        // atrás dos ícones (o laço principal prende de novo).
        crate::watch::note_explorer_restart();
        // O mesmo aviso vem quando a escala da tela muda.
        SHOWN.store(false, Ordering::SeqCst);
        renew_icons();
        if WANTED.load(Ordering::SeqCst) {
            set_visible(true);
        }
        return true;
    }
    false
}

fn owner() -> HWND {
    HWND(OWNER.load(Ordering::SeqCst) as *mut _)
}

/// Adiciona, muda ou tira o ícone. `extra` completa os dados (balão).
fn notify(action: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE, extra: impl FnOnce(&mut NOTIFYICONDATAW)) -> bool {
    let icon = ICONS.with(|icons| icons.borrow().map(|(normal, grey)| if user_paused() { grey } else { normal }));
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: owner(),
        uID: ICON_ID,
        uFlags: NIF_MESSAGE | NIF_TIP | if icon.is_some() { NIF_ICON } else { Default::default() },
        uCallbackMessage: MSG_TRAY,
        hIcon: icon.unwrap_or_default(),
        ..Default::default()
    };
    let tip = if user_paused() { t("Kage (pausado)") } else { "Kage" };
    copy_text(&mut data.szTip, tip);
    extra(&mut data);
    unsafe { Shell_NotifyIconW(action, &data) }.as_bool()
}

fn copy_text(target: &mut [u16], text: &str) {
    let wide: Vec<u16> = text.encode_utf16().take(target.len() - 1).collect();
    target[..wide.len()].copy_from_slice(&wide);
    target[wide.len()] = 0;
}

/// Ícone pequeno do próprio .exe, no tamanho da bandeja nesta tela, e uma cópia cinza.
fn load_icons() -> Option<(HICON, HICON)> {
    let exe = std::env::current_exe().ok()?;
    // A bandeja fica no monitor principal, e a escala dele pode mudar com o Kage aberto.
    let dpi = unsafe {
        let main = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        let (mut x, mut y) = (96u32, 96u32);
        let _ = GetDpiForMonitor(main, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        x
    };
    let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, dpi) }.max(16) as u32;
    let mut small = HICON::default();
    unsafe { SHDefExtractIconW(&HSTRING::from(exe.as_os_str()), 0, 0, None, Some(&mut small), (size << 16) | size) }
        .ok()
        .ok()?;
    if small.is_invalid() {
        return None;
    }
    let grey = greyed(small).unwrap_or(small);
    Some((small, grey))
}

/// Cópia do ícone em tons de cinza e mais apagada, para o estado pausado.
fn greyed(icon: HICON) -> Option<HICON> {
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let free = |b: HBITMAP| {
            if !b.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(b.0));
            }
        };
        let mut bitmap = BITMAP::default();
        let read = GetObjectW(HGDIOBJ(info.hbmColor.0), size_of::<BITMAP>() as i32, Some((&mut bitmap as *mut BITMAP).cast()));
        if read == 0 || bitmap.bmWidth <= 0 || bitmap.bmHeight <= 0 {
            free(info.hbmColor);
            free(info.hbmMask);
            return None;
        }
        let (width, height) = (bitmap.bmWidth, bitmap.bmHeight);
        let mut header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let dc = GetDC(None);
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        GetDIBits(dc, info.hbmColor, 0, height as u32, Some(pixels.as_mut_ptr().cast()), &mut header, DIB_RGB_COLORS);
        for px in pixels.as_chunks_mut::<4>().0 {
            let luma = (px[2] as u32 * 30 + px[1] as u32 * 59 + px[0] as u32 * 11) / 100;
            let grey = (luma * 3 / 4 + 40).min(255) as u8;
            px[0] = grey;
            px[1] = grey;
            px[2] = grey;
            px[3] = (px[3] as u32 * 3 / 4) as u8;
        }
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(Some(dc), &header, DIB_RGB_COLORS, &mut bits, None, 0);
        ReleaseDC(None, dc);
        let result = match color {
            Ok(color) if !bits.is_null() => {
                std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits.cast(), pixels.len());
                let grey_info = ICONINFO { fIcon: BOOL(1), hbmMask: info.hbmMask, hbmColor: color, ..Default::default() };
                let made = CreateIconIndirect(&grey_info).ok();
                free(color);
                made
            }
            _ => None,
        };
        free(info.hbmColor);
        free(info.hbmMask);
        result
    }
}

/// Consulta o GitHub e avisa se houver versão nova. Roda fora da thread do motor.
fn check_for_update() {
    let config = kage_core::Config::load_from(&kage_core::config_path()).unwrap_or_default();
    if !config.general.check_updates {
        UPDATE.store(NOT_CHECKING, Ordering::SeqCst);
        return;
    }
    UPDATE.store(CHECKING, Ordering::SeqCst);
    let current = kage_core::release::current_version();
    let state = match kage_core::release::latest() {
        Ok(Some(release)) if kage_core::release::is_newer(&release.version, &current) => {
            *LATEST.lock().unwrap_or_else(|e| e.into_inner()) = release.version;
            AVAILABLE
        }
        Ok(_) => {
            toast::clear();
            UP_TO_DATE
        }
        Err(e) => {
            log(&format!("Atualização: não deu para procurar ({e})"));
            FAILED
        }
    };
    UPDATE.store(state, Ordering::SeqCst);
    if state == AVAILABLE {
        announce_update(&config.general, &current);
    }
}

/// Avisa da versão nova, uma vez por versão enquanto o motor estiver aberto.
fn announce_update(general: &kage_core::General, current: &str) {
    let version = LATEST.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut announced = ANNOUNCED.lock().unwrap_or_else(|e| e.into_inner());
    if *announced == version || !general.may_announce(&version, kage_core::unix_now()) {
        return;
    }
    log(&format!("Atualização: versão {version} disponível"));
    if let Some(ui) = ui_window().filter(|ui| !unsafe { IsIconic(*ui) }.as_bool()) {
        ask_window(ui, UiCommand::NewVersion);
    } else if let Err(e) = toast::show_update(&version, current) {
        log(&format!("Atualização: o Windows não mostrou a notificação ({e})"));
        unsafe {
            let _ = PostMessageW(Some(owner()), MSG_UPDATE_BALLOON, WPARAM(0), LPARAM(0));
        }
    }
    *announced = version;
}

/// Balão do ícone, quando a notificação do Windows não saiu.
fn show_balloon() {
    if !SHOWN.load(Ordering::SeqCst) {
        return;
    }
    let version = LATEST.lock().unwrap_or_else(|e| e.into_inner()).clone();
    notify(NIM_MODIFY, |data| {
        data.uFlags |= NIF_INFO;
        data.dwInfoFlags = NIIF_INFO;
        copy_text(&mut data.szInfoTitle, &tf("Kage {} disponível", &[&version]));
        copy_text(&mut data.szInfo, t("Clique para ver o que muda e atualizar."));
    });
}

/// Manda um pedido à janela aberta do Kage.
fn ask_window(ui: HWND, command: UiCommand) {
    unsafe {
        let message = RegisterWindowMessageW(&HSTRING::from(kage_core::UI_COMMAND_MESSAGE));
        let _ = PostMessageW(Some(ui), message, WPARAM(command.code()), LPARAM(0));
    }
}

fn update_item() -> (MENU_ITEM_FLAGS, String) {
    match UPDATE.load(Ordering::SeqCst) {
        UP_TO_DATE => (MF_STRING | MF_GRAYED, t("O Kage está atualizado").into()),
        AVAILABLE => {
            let version = LATEST.lock().unwrap_or_else(|e| e.into_inner()).clone();
            (MF_STRING, tf("Atualização disponível: versão {}", &[&version]))
        }
        FAILED => (MF_STRING, t("Não deu para procurar atualização").into()),
        NOT_CHECKING => (MF_STRING, t("Procurar atualização").into()),
        _ => (MF_STRING | MF_GRAYED, t("Procurando atualização...").into()),
    }
}

fn show_menu() {
    let config = kage_core::Config::load_from(&kage_core::config_path()).unwrap_or_default();
    let has_wallpaper = config.current_wallpaper().is_some();
    let enabled = |on: bool| if on { MF_STRING } else { MF_STRING | MF_GRAYED };
    let owner = owner();
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        append(menu, MF_STRING, ID_OPEN, t("Abrir o Kage"));
        let _ = SetMenuDefaultItem(menu, ID_OPEN as u32, 0);
        separator(menu);
        append(menu, enabled(has_wallpaper), ID_CLOSE_ALL, t("Fechar todos os wallpapers"));
        append(menu, if user_paused() { MF_STRING | MF_CHECKED } else { MF_STRING }, ID_PAUSE, t("Pausar wallpapers"));
        let change = if config.carousel.enabled { t("Próximo wallpaper") } else { t("Alterar wallpaper") };
        append(menu, enabled(!config.library.is_empty()), ID_CHANGE, change);
        append(menu, enabled(has_wallpaper), ID_CUSTOMIZE, t("Customizar wallpaper"));
        separator(menu);
        if let Some(bar) = taskbar_menu(&config.taskbar) {
            append(menu, MF_POPUP, bar.0 as usize, t("Barra de tarefas"));
        }
        separator(menu);
        let (flags, text) = update_item();
        append(menu, flags, ID_UPDATE, &text);
        separator(menu);
        append(menu, MF_STRING, ID_REPORT, t("Relatar um problema"));
        separator(menu);
        append(menu, MF_STRING, ID_EXIT, t("Sair"));
        theme_menus(owner);
        // Sem a janela do motor em primeiro plano, o menu não fecha ao clicar fora.
        let _ = SetForegroundWindow(owner);
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let command = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, at.x, at.y, owner, None).0 as usize;
        let _ = PostMessageW(Some(owner), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        run(command);
    }
}

fn checked(on: bool) -> MENU_ITEM_FLAGS {
    if on { MF_STRING | MF_CHECKED } else { MF_STRING }
}

/// O submenu da barra: liga e desliga, uma lista por situação e o resto na janela.
unsafe fn taskbar_menu(bar: &kage_core::Taskbar) -> Option<HMENU> {
    let menu = unsafe { CreatePopupMenu() }.ok()?;
    append(menu, checked(bar.enabled), ID_BAR, t("Mudar a barra de tarefas"));
    let monitors = monitors::enumerate();
    if monitors.len() > 1 {
        append(menu, checked(bar.sync), ID_BAR_SYNC, t("Sincronizar os monitores"));
    }
    separator(menu);
    if monitors.len() > 1 && !bar.sync {
        for monitor in monitors.iter().take(kage_core::MAX_MONITORS) {
            let Ok(items) = (unsafe { CreatePopupMenu() }) else { continue };
            unsafe { add_scenes(items, bar.on(&monitor.id), monitor.number) };
            append(menu, MF_POPUP, items.0 as usize, &tf("Monitor {}", &[&monitor.number]));
        }
    } else {
        let only = monitors.first().map(|m| m.id.as_str()).unwrap_or_default();
        unsafe { add_scenes(menu, bar.on(only), 0) };
    }
    separator(menu);
    append(menu, if bar.enabled { MF_STRING } else { MF_STRING | MF_GRAYED }, ID_BAR_REDO, t("Refazer a barra"));
    append(menu, MF_STRING, ID_BAR_OPTIONS, t("Mais opções"));
    Some(menu)
}

/// Um submenu para cada situação. `monitor` é o número dele, ou zero quando o menu vale para todos.
unsafe fn add_scenes(menu: HMENU, bar: &BarScenes, monitor: usize) {
    let names = [
        t("Área de trabalho"),
        t("Janela aberta"),
        t("Janela maximizada"),
        t("Menu Iniciar"),
        t("Pesquisa"),
        t("Visão de tarefas"),
        t("Economia de bateria"),
    ];
    let has_battery = kage_core::window::has_battery();
    for (scene, name) in BarScene::ALL.into_iter().zip(names) {
        if scene == BarScene::BatterySaver && !has_battery {
            continue;
        }
        if let Some(items) = unsafe { scene_menu(bar, scene, monitor) } {
            append(menu, MF_POPUP, items.0 as usize, name);
        }
    }
}

unsafe fn scene_menu(bar: &BarScenes, scene: BarScene, monitor: usize) -> Option<HMENU> {
    let menu = unsafe { CreatePopupMenu() }.ok()?;
    let first = ID_BAR_SCENES + monitor * BAR_MONITOR + scene.index() * BAR_STEP;
    let look = bar.look(scene);
    if scene != BarScene::Desktop {
        append(menu, checked(bar.is_on(scene)), first + BAR_ON, t("Mudar a barra nesta situação"));
        separator(menu);
    }
    let names = [t("Normal"), t("Opaco"), t("Transparente"), t("Desfoque"), t("Acrílico")];
    for (style, name) in BarStyle::ALL.into_iter().zip(names) {
        append(menu, checked(bar.is_on(scene) && look.style == style), first + BAR_STYLE + style.index(), name);
    }
    separator(menu);
    let has_color = if look.style == BarStyle::Normal { MF_STRING | MF_GRAYED } else { MF_STRING };
    append(menu, has_color, first + BAR_COLOR, t("Escolher a cor"));
    if kage_core::window::windows_build().0 < kage_core::window::WINDOWS_11 {
        append(menu, checked(look.peek_button), first + BAR_PEEK, t("Exibir o botão Mostrar área de trabalho"));
    } else {
        append(menu, checked(look.line), first + BAR_LINE, t("Exibir a linha de cima"));
    }
    Some(menu)
}

fn run_scene_item(scene: BarScene, item: usize, monitor: usize) {
    if item == BAR_COLOR {
        open_ui(UiCommand::BarColor(scene, monitor));
        return;
    }
    let monitors = monitors::enumerate();
    // Zero é o menu que vale para todos; com um monitor só, é ele.
    let Some(id) = monitors.iter().find(|m| m.number == monitor.max(1)).map(|m| m.id.clone()) else { return };
    edit_config("Bandeja: aparência da barra de tarefas", |c| {
        if item >= BAR_STYLE && item < BAR_COLOR {
            c.taskbar.enabled = true;
        }
        let bar = c.taskbar.on_mut(&id);
        match item {
            BAR_ON => {
                if let Some(mode) = bar.mode_mut(scene) {
                    mode.enabled = !mode.enabled;
                }
            }
            BAR_PEEK => {
                let look = bar.look_mut(scene);
                look.peek_button = !look.peek_button;
            }
            BAR_LINE => {
                let look = bar.look_mut(scene);
                look.line = !look.line;
            }
            style => {
                // Escolher um estilo já liga: é o que se espera de quem clicou nele.
                bar.look_mut(scene).style = BarStyle::from_index(style - BAR_STYLE);
                if let Some(mode) = bar.mode_mut(scene) {
                    mode.enabled = true;
                }
            }
        }
        true
    });
}

fn run(command: usize) {
    match command {
        ID_BAR => edit_config("Bandeja: barra de tarefas", |c| {
            c.taskbar.enabled = !c.taskbar.enabled;
            true
        }),
        ID_BAR_SYNC => edit_config("Bandeja: monitores da barra de tarefas", |c| {
            c.taskbar.sync = !c.taskbar.sync;
            true
        }),
        ID_BAR_OPTIONS => open_ui(UiCommand::Taskbar),
        ID_BAR_REDO => crate::taskbar::start_over(),
        id if id >= ID_BAR_SCENES => {
            let (monitor, item) = ((id - ID_BAR_SCENES) / BAR_MONITOR, (id - ID_BAR_SCENES) % BAR_MONITOR);
            if let Some(scene) = BarScene::from_index(item / BAR_STEP) {
                run_scene_item(scene, item % BAR_STEP, monitor);
            }
        }
        ID_OPEN => open_ui(UiCommand::Show),
        ID_CLOSE_ALL => edit_config("Bandeja: wallpapers fechados", |c| {
            c.clear_wallpapers();
            true
        }),
        ID_PAUSE => {
            let paused = !PAUSED.fetch_xor(true, Ordering::SeqCst);
            log(if paused { "Bandeja: wallpapers pausados" } else { "Bandeja: wallpapers de volta" });
            if SHOWN.load(Ordering::SeqCst) {
                notify(NIM_MODIFY, |_| {});
            }
        }
        ID_CHANGE if kage_core::Config::load().carousel.enabled => carousel::advance("Bandeja: próximo do carrossel"),
        ID_CHANGE => {
            let monitors = monitors::enumerate();
            let pairs = monitors::id_pairs(&monitors);
            let devices: Vec<String> = monitors.into_iter().map(|m| m.id).collect();
            edit_config("Bandeja: wallpaper sorteado", |c| {
                c.adopt_monitor_ids(&pairs);
                c.random_wallpapers(&devices, seed())
            });
        }
        ID_CUSTOMIZE => open_ui(UiCommand::Customize),
        ID_UPDATE => {
            if UPDATE.load(Ordering::SeqCst) == NOT_CHECKING {
                UPDATE.store(CHECKING, Ordering::SeqCst);
            }
            open_ui(UiCommand::Updates);
        }
        ID_REPORT => open_url(ISSUES_URL),
        ID_EXIT => {
            if let Some(ui) = ui_window() {
                unsafe {
                    let _ = PostMessageW(Some(ui), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            log("Bandeja: Sair");
            watch::request_quit();
        }
        _ => {}
    }
}

/// Muda o config.json como a janela faria e recarrega o motor.
/// Semente de sorteio, do relógio.
pub fn seed() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
}

pub fn edit_config(message: &str, change: impl FnOnce(&mut kage_core::Config) -> bool) {
    let mut changed = false;
    match kage_core::Config::edit_file(&kage_core::config_path(), |c| changed = change(c)) {
        Ok(()) if changed => {
            log(message);
            watch::request_reload();
        }
        Ok(()) => {}
        Err(e) => log(&format!("Bandeja: não salvou ({e})")),
    }
}

/// A janela do Kage aberta, achada pela marca que ela põe em si mesma.
fn ui_window() -> Option<HWND> {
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

/// Traz a janela do Kage para a frente (ou abre) já na tela pedida.
pub fn open_ui(command: UiCommand) {
    if let Some(ui) = ui_window() {
        unsafe {
            if IsIconic(ui).as_bool() {
                let _ = ShowWindow(ui, SW_RESTORE);
            }
            let _ = SetForegroundWindow(ui);
        }
        if command != UiCommand::Show {
            ask_window(ui, command);
        }
        return;
    }
    let exe = std::env::current_exe().unwrap_or_default().with_file_name("kage.exe");
    let mut process = std::process::Command::new(&exe);
    if command != UiCommand::Show {
        process.args(["--abrir", &command.arg()]);
    }
    if let Err(e) = process.spawn() {
        log(&format!("Bandeja: não abriu a janela ({}): {e}", exe.display()));
    }
}

fn open_url(url: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tip_text_is_cut_to_fit_and_ends_with_zero() {
        let mut buffer = [1u16; 8];
        copy_text(&mut buffer, "Kage (pausado)");
        assert_eq!(String::from_utf16_lossy(&buffer[..7]), "Kage (p");
        assert_eq!(buffer[7], 0);
    }
}
