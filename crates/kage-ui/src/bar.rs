//! A aba Barra de tarefas: o que a tela mostra e a conversa com o subaplicativo
//! (`kage-engine.exe --taskbar`), que é quem pinta a barra do Windows. Quem abre e fecha o
//! subaplicativo é o motor, pela configuração.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use kage_core::{BarColor, BarLook, BarScene, BarScenes, Taskbar, WindowMatch, t, tf};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetPropW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE};
use windows_core::{BOOL, HSTRING, w};

use crate::engine::{self, CpuReading, Usage};
use crate::{BarLookItem, BarNav, BarWindowItem};

/// As duas linhas do menu que não são situação.
pub const IGNORED: i32 = 7;
pub const ADVANCED: i32 = 8;

/// Largura do quadro do wallpaper por trás da prévia, e a da versão desfocada: sem detalhe nenhum, ela
/// pode ser bem menor.
const PICTURE_WIDTH: u32 = 1280;
const BLUR_WIDTH: u32 = 640;
/// Quanto desfocar a versão menor. Perto do que o Windows faz numa tela desse tamanho.
const BLUR: f32 = 9.0;

/// Quantos programas abertos a tela sugere.
const SUGGESTIONS: usize = 6;

/// Programas que também mudam a barra: arquivo e nome.
const RIVALS: [(&str, &str); 3] =
    [("translucenttb.exe", "TranslucentTB"), ("taskbarx.exe", "TaskbarX"), ("roundedtb.exe", "RoundedTB")];

/// `together`: há mais de um monitor, e o que acontece num vale para todos.
fn scene_words(scene: BarScene, together: bool) -> (&'static str, &'static str) {
    match scene {
        BarScene::Desktop => (t("Área de trabalho"), t("Quando nenhuma outra situação está valendo.")),
        BarScene::Window if together => (t("Janela aberta"), t("Com uma janela aberta em qualquer monitor.")),
        BarScene::Maximized if together => (t("Janela maximizada"), t("Com uma janela maximizada em qualquer monitor.")),
        BarScene::Window => (t("Janela aberta"), t("Com uma janela aberta no monitor.")),
        BarScene::Maximized => (t("Janela maximizada"), t("Com uma janela maximizada no monitor.")),
        BarScene::Start => (t("Menu Iniciar"), t("Enquanto o menu Iniciar está aberto.")),
        BarScene::Search => (t("Pesquisa"), t("Enquanto a pesquisa do Windows está aberta.")),
        BarScene::TaskView => (t("Visão de tarefas"), t("Enquanto a Visão de tarefas está aberta.")),
        BarScene::BatterySaver => (t("Economia de bateria"), t("Com a economia de bateria do Windows ligada.")),
    }
}

/// O menu à esquerda. Computador sem bateria não mostra a economia de bateria.
pub fn rows(bar: &Taskbar, scenes: &BarScenes, battery: bool, monitors: usize) -> Vec<BarNav> {
    let mut rows: Vec<BarNav> = BarScene::ALL
        .into_iter()
        .filter(|&scene| scene != BarScene::BatterySaver || battery)
        .map(|scene| {
            let (label, about) = scene_words(scene, bar.sync && monitors > 1);
            BarNav { scene: scene.index() as i32, label: label.into(), on: scenes.is_on(scene), about: about.into(), ..Default::default() }
        })
        .collect();
    let ignored = if bar.ignored.is_empty() { String::new() } else { bar.ignored.len().to_string() };
    rows.push(BarNav {
        scene: IGNORED,
        label: t("Janelas ignoradas").into(),
        note: ignored.into(),
        on: false,
        about: t("Não contam como janela aberta nem maximizada.").into(),
    });
    rows.push(BarNav { scene: ADVANCED, label: t("Avançado").into(), ..Default::default() });
    rows
}

/// "Efeitos de transparência", em Configurações › Personalização › Cores.
pub fn windows_effects() -> bool {
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let (mut value, mut size) = (1u32, 4u32);
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            w!("EnableTransparency"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
    };
    read.is_err() || value != 0
}

pub fn look_item(look: &BarLook) -> BarLookItem {
    BarLookItem {
        style: look.style.index() as i32,
        color: slint::Color::from_rgb_u8(look.color.r, look.color.g, look.color.b),
        opacity: look.color.opacity(),
        hex: look.color.rgb_hex().into(),
        peek_button: look.peek_button,
        line: look.line,
        blur: look.blur_radius.into(),
    }
}

pub fn window_item(window: &WindowMatch, look: &BarLook, away: Option<&BarLook>) -> BarWindowItem {
    BarWindowItem {
        by: window.by.index() as i32,
        text: window.text.clone().into(),
        look: look_item(look),
        away_on: away.is_some(),
        away: look_item(away.unwrap_or(look)),
    }
}

/// A cor da tela com a opacidade dela. O estilo opaco não mexe na opacidade: ela volta quando o estilo
/// voltar a ser transparente.
pub fn color_from(color: slint::Color, opacity: f32) -> BarColor {
    BarColor::new(color.red(), color.green(), color.blue(), 0).with_opacity(opacity)
}

/// O código digitado, ou a cor de antes.
pub fn read_color(text: &str, now: slint::Color) -> slint::Color {
    BarColor::parse(text).map_or(now, |c| slint::Color::from_rgb_u8(c.r, c.g, c.b))
}

/// A opacidade do código, quando ele a traz (`#RGBA` e `#RRGGBBAA`).
pub fn read_opacity(text: &str, now: f32) -> f32 {
    let has_opacity = matches!(text.trim().trim_start_matches('#').len(), 4 | 8);
    BarColor::parse(text).filter(|_| has_opacity).map_or(now, |c| c.opacity().round())
}

pub fn write_color(color: slint::Color) -> String {
    BarColor::new(color.red(), color.green(), color.blue(), 255).rgb_hex()
}

/// A cor de destaque do Windows.
pub fn windows_color() -> slint::Color {
    let (mut argb, mut opaque) = (0u32, BOOL(0));
    let _ = unsafe { DwmGetColorizationColor(&mut argb, &mut opaque) };
    let [_, r, g, b] = argb.to_be_bytes();
    slint::Color::from_rgb_u8(r, g, b)
}

pub fn open_programs() -> Vec<String> {
    let mut names = kage_core::window::open_programs();
    names.retain(|n| !n.eq_ignore_ascii_case("kage.exe"));
    names.truncate(SUGGESTIONS);
    names
}

pub fn picture_path(id: &str) -> PathBuf {
    kage_core::thumbnails_dir().join("taskbar").join(format!("{id}.jpg"))
}

pub fn blur_path(id: &str) -> PathBuf {
    kage_core::thumbnails_dir().join("taskbar").join(format!("{id}-desfocado.jpg"))
}

/// Faz as duas imagens da prévia: um quadro do wallpaper e o mesmo quadro desfocado.
pub fn make_pictures(wallpaper: &Path, picture: &Path, blurred: &Path) -> bool {
    if !engine::make_sized(wallpaper, picture, PICTURE_WIDTH) {
        return false;
    }
    let Ok(image) = image::open(picture) else { return false };
    let height = (image.height() * BLUR_WIDTH / image.width().max(1)).max(1);
    let small = image::imageops::resize(&image.to_rgb8(), BLUR_WIDTH, height, image::imageops::FilterType::Triangle);
    image::imageops::fast_blur(&small, BLUR).save(blurred).is_ok()
}

// ---------- o subaplicativo ----------

fn window() -> Option<HWND> {
    let class = HSTRING::from(kage_core::TASKBAR_WINDOW_CLASS);
    unsafe { FindWindowW(&class, None) }.ok().filter(|h| !h.is_invalid())
}

pub fn is_running() -> bool {
    window().is_some()
}

/// Parou de mexer na barra, porque o Explorer caiu duas vezes seguidas.
pub fn is_resting() -> bool {
    is_marked(kage_core::TASKBAR_RESTING_PROP)
}

/// A barra do Windows 11 não deixou o Kage entrar.
pub fn is_stuck() -> bool {
    is_marked(kage_core::TASKBAR_STUCK_PROP)
}

fn is_marked(name: &str) -> bool {
    let name = HSTRING::from(name);
    window().is_some_and(|hwnd| !unsafe { GetPropW(hwnd, &name) }.is_invalid())
}

pub fn usage() -> Option<Usage> {
    thread_local! {
        static LAST: RefCell<Option<CpuReading>> = const { RefCell::new(None) };
    }
    engine::usage_of(window()?, &LAST)
}

fn tell(message: u32, wparam: usize, lparam: isize) {
    if let Some(hwnd) = window() {
        let _ = unsafe { PostMessageW(Some(hwnd), message, WPARAM(wparam), LPARAM(lparam)) };
    }
}

/// Mostra na barra uma aparência que ainda não foi gravada. Sem monitor, em todas.
pub fn try_look(look: &BarLook, monitor: Option<&str>) {
    let (wparam, lparam) = look.to_message(monitor);
    tell(kage_core::MSG_TRY_LOOK, wparam, lparam);
}

/// Volta ao que está gravado.
pub fn forget_try() {
    tell(kage_core::MSG_RELOAD, 0, 0);
}

pub fn quit() {
    tell(kage_core::MSG_QUIT, 0, 0);
}

/// Pede ao subaplicativo para anotar no registro o que está vendo.
pub fn write_report() {
    tell(kage_core::MSG_REPORT, 0, 0);
}

// ---------- outros programas que mexem na barra ----------

/// (número, nome) dos processos abertos que estão na lista.
fn rivals() -> Vec<(u32, &'static str)> {
    let mut found = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            let file = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if let Some((_, name)) = RIVALS.iter().find(|(exe, _)| file.eq_ignore_ascii_case(exe)) {
                found.push((entry.th32ProcessID, *name));
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    found
}

pub fn rival() -> Option<&'static str> {
    rivals().first().map(|(_, name)| *name)
}

/// Pede para o outro programa fechar, como se clicassem em Sair: assim ele devolve a barra antes.
pub fn close_rival() -> String {
    let rivals = rivals();
    let Some((_, name)) = rivals.first() else { return String::new() };
    for hwnd in kage_core::window::top_windows() {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if rivals.iter().any(|(rival, _)| *rival == pid) {
            let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
    }
    tf("Pedi para o {} fechar", &[name])
}

#[cfg(test)]
mod tests {
    use super::*;
    use kage_core::BarStyle;

    #[test]
    fn the_menu_marks_what_is_on() {
        let bar = Taskbar::default();
        let rows = rows(&bar, &bar.scenes, false, 1);
        assert_eq!(rows.iter().map(|r| r.scene).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, IGNORED, ADVANCED]);
        assert!(rows[0].on && rows[2].on);
        assert!(!rows[1].on, "janela aberta nasce desligada");
        assert_eq!(super::rows(&bar, &bar.scenes, true, 1).iter().map(|r| r.scene).collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn typed_colors_replace_the_current_one_only_when_they_are_colors() {
        let now = slint::Color::from_rgb_u8(1, 2, 3);
        assert_eq!(read_color("#fa0", now), slint::Color::from_rgb_u8(255, 170, 0));
        assert_eq!(read_color("azul", now), now);
        assert_eq!(write_color(now), "#010203");
        assert_eq!([read_opacity("#FF880080", 10.0), read_opacity("#FF8800", 10.0), read_opacity("#F80", 10.0)], [50.0, 10.0, 10.0]);
        let look = BarLook { color: color_from(now, 50.0), ..BarLook::of(BarStyle::Blur) };
        let item = look_item(&look);
        assert_eq!((item.color, item.opacity.round(), item.style), (now, 50.0, 3));
    }
}
