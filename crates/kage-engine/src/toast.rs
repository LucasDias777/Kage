//! Notificação do Windows de versão nova, com os botões Instalar agora e Depois.
//!
//! Um programa fora da Loja só notifica com um nome registrado (`AppUserModelId`), que dá o título
//! e o ícone do cabeçalho. Os botões abrem um endereço `kage:...`: o Windows chama o `kage.exe` com
//! ele, e o clique funciona também depois, na central de notificações. Os dois registros ficam em
//! HKCU e só são gravados quando há versão nova para avisar.

use std::path::{Path, PathBuf};

use kage_core::{URL_LATER, URL_SCHEME, UiCommand, t, tf};
use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{NotificationSetting, ToastNotification, ToastNotificationManager};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
use windows_core::HSTRING;

const APP_ID: &str = "LucasDias777.Kage";
const LOGO: &[u8] = include_bytes!("../../../assets/brand/kage-notification.png");
/// A imagem larga de cima, no aviso de versão nova.
const HERO: &[u8] = include_bytes!("../../../assets/brand/kage-notification-topo.jpg");

fn logo_path() -> PathBuf {
    kage_core::data_dir().join("notificacao.png")
}

/// O Windows lê as imagens do disco: grava a que falta ou mudou de uma versão para outra.
fn place(image: &[u8], path: &Path) -> Result<(), String> {
    if std::fs::metadata(path).map(|m| m.len()).ok() == Some(image.len() as u64) {
        return Ok(());
    }
    std::fs::write(path, image).map_err(|e| format!("não gravou a imagem da notificação ({e})"))
}

/// Avisa que saiu a `version`. Erro quando o Windows não aceita (notificações desligadas).
pub fn show_update(version: &str, current: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("kage.exe");
    register(APP_ID, URL_SCHEME, &exe, &logo_path())?;
    let hero = kage_core::data_dir().join("notificacao-topo.jpg");
    place(HERO, &hero)?;
    send(APP_ID, "atualizacao", &update_xml(version, current, &logo_path(), &hero), true).map_err(|e| e.message())
}

/// O aviso de uma skin (o fim do cronômetro). Clicar nele só o fecha.
pub fn show_message(title: &str, text: &str) -> Result<(), String> {
    // Nos testes, o aviso não aparece na tela de quem está usando o computador.
    #[cfg(debug_assertions)]
    if std::env::var_os("KAGE_QUIET").is_some() {
        return Ok(());
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name("kage.exe");
    register(APP_ID, URL_SCHEME, &exe, &logo_path())?;
    send(APP_ID, "skin", &message_xml(title, text, &logo_path()), true).map_err(|e| e.message())
}

fn file_url(path: &Path) -> String {
    format!("file:///{}", path.display().to_string().replace('\\', "/"))
}

fn message_xml(title: &str, text: &str, logo: &Path) -> String {
    let logo = file_url(logo);
    let [title, text, logo] = [title, text, &logo].map(escape);
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{title}</text><text>{text}</text>\
         <image placement=\"appLogoOverride\" src=\"{logo}\"/></binding></visual></toast>"
    )
}

/// Tira da central de notificações o aviso de uma versão que já foi instalada.
pub fn clear() {
    if logo_path().exists() {
        let _ = ToastNotificationManager::History().and_then(|h| h.ClearWithId(&HSTRING::from(APP_ID)));
    }
}

fn register(app_id: &str, scheme: &str, exe: &Path, logo: &Path) -> Result<(), String> {
    place(LOGO, logo)?;
    let app = format!(r"Software\Classes\AppUserModelId\{app_id}");
    let url = format!(r"Software\Classes\{scheme}");
    set(&app, "DisplayName", "Kage")?;
    set(&app, "IconUri", &logo.display().to_string())?;
    set(&url, "", "URL:Kage")?;
    set(&url, "URL Protocol", "")?;
    set(&format!(r"{url}\DefaultIcon"), "", &format!("\"{}\",0", exe.display()))?;
    set(&format!(r"{url}\shell\open\command"), "", &format!("\"{}\" \"%1\"", exe.display()))
}

fn set(key: &str, name: &str, value: &str) -> Result<(), String> {
    let value = HSTRING::from(value);
    let mut bytes = value.to_vec();
    bytes.push(0);
    let size = (bytes.len() * 2) as u32;
    let (key, name) = (HSTRING::from(key), HSTRING::from(name));
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &key, &name, REG_SZ.0, Some(bytes.as_ptr().cast()), size) }
        .ok()
        .map_err(|e| format!("o Windows não registrou a notificação ({})", e.message()))
}

fn update_xml(version: &str, current: &str, logo: &Path, hero: &Path) -> String {
    let (logo, hero) = (file_url(logo), file_url(hero));
    let [open, install] = [UiCommand::Updates, UiCommand::Install].map(|c| format!("{URL_SCHEME}:{}", c.arg()));
    let later = format!("{URL_SCHEME}:{URL_LATER}/{version}");
    let [open, install, later, logo, hero, title, text, now, after] = [
        &open,
        &install,
        &later,
        &logo,
        &hero,
        &tf("Kage {} disponível", &[&version]),
        &tf("Você está na {}. Instalar leva alguns segundos e mantém wallpapers, skins e configurações.", &[&current]),
        t("Instalar agora"),
        t("Depois"),
    ]
    .map(escape);
    format!(
        "<toast launch=\"{open}\" activationType=\"protocol\"><visual><binding template=\"ToastGeneric\">\
         <text>{title}</text><text>{text}</text><image placement=\"appLogoOverride\" src=\"{logo}\"/>\
         <image placement=\"hero\" src=\"{hero}\"/></binding></visual>\
         <actions><action content=\"{now}\" activationType=\"protocol\" arguments=\"{install}\"/>\
         <action content=\"{after}\" activationType=\"protocol\" arguments=\"{later}\"/></actions></toast>"
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// `popup` falso manda direto para a central de notificações, sem aparecer na tela.
fn send(app_id: &str, tag: &str, xml: &str, popup: bool) -> windows_core::Result<()> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(xml))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    toast.SetTag(&HSTRING::from(tag))?;
    toast.SetSuppressPopup(!popup)?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))?;
    // Para um programa registrado só pelo nome, o Windows pode não saber responder: mostra assim mesmo.
    if notifier.Setting().is_ok_and(|s| s != NotificationSetting::Enabled) {
        return Err(windows_core::Error::new(windows::Win32::Foundation::E_ACCESSDENIED, "notificações desligadas para o Kage"));
    }
    notifier.Show(&toast)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::RegDeleteTreeW;

    #[test]
    fn the_notice_is_valid_xml_even_with_a_strange_version() {
        let folder = Path::new(r"C:\Users\João & Cia");
        let xml = update_xml("0.2.0<&\">", "0.1.7", &folder.join("notificacao.png"), &folder.join("notificacao-topo.jpg"));
        let document = XmlDocument::new().unwrap();
        document.LoadXml(&HSTRING::from(xml.as_str())).unwrap();
        document.LoadXml(&HSTRING::from(message_xml("Foco <1>", "\"Pausa\" & café", Path::new(r"C:\Kage\n.png")))).unwrap();
        for piece in ["kage:atualizacoes", "kage:atualizar", "kage:depois/0.2.0", "file:///C:/Users/", "placement=\"hero\""] {
            assert!(xml.contains(piece), "{piece}");
        }
    }

    /// Usa um nome de teste e não aparece na tela: vai para a central de notificações e sai de lá.
    #[test]
    #[ignore = "mexe no registro e na central de notificações do usuário"]
    fn windows_accepts_the_notice() {
        let (app, scheme) = ("LucasDias777.Kage.Teste", "kage-teste");
        let [logo, hero] = ["kage-notificacao-teste.png", "kage-notificacao-topo-teste.jpg"].map(|name| std::env::temp_dir().join(name));
        register(app, scheme, Path::new(r"C:\Kage\kage.exe"), &logo).unwrap();
        place(HERO, &hero).unwrap();
        let sent = send(app, "atualizacao", &update_xml("9.9.9", "0.1.7", &logo, &hero), false);
        std::thread::sleep(std::time::Duration::from_millis(500));
        let history = ToastNotificationManager::History().unwrap();
        let id = HSTRING::from(app);
        let kept = history.GetHistoryWithId(&id).and_then(|list| list.Size());
        let _ = history.ClearWithId(&id);
        for key in [format!(r"Software\Classes\AppUserModelId\{app}"), format!(r"Software\Classes\{scheme}")] {
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) }.ok().unwrap();
        }
        let _ = [logo, hero].map(std::fs::remove_file);
        sent.unwrap();
        assert_eq!(kept.unwrap(), 1);
    }
}
