//! Páginas da web e vídeos do YouTube na janela: o endereço de cada atalho e o que dizer quando não dá.
//! O endereço, o atalho e a conversa com o navegador estão em [`kage_core::web`].

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::SystemTime;

use kage_core::web::{self, Address, Failure};
use kage_core::{MediaKind, Wallpaper, t};

/// Onde a Microsoft dá o WebView2 para quem só usa o PC.
pub const INSTALLER: &str = "https://developer.microsoft.com/microsoft-edge/webview2/consumer/";

/// Endereço maior que isto é cortado ao aparecer.
const LONGEST_SHOWN: usize = 200;

/// Este Windows abre páginas.
pub fn is_ready() -> bool {
    // Para ver os avisos de falta num PC que tem tudo. Não existe na versão publicada.
    #[cfg(debug_assertions)]
    if std::env::var_os("KAGE_NO_WEBVIEW").is_some() {
        return false;
    }
    web::runtime_version().is_some()
}

/// O endereço de um wallpaper, se ele é uma página. Guardado: a biblioteca pergunta a cada ação, e o atalho
/// não muda depois de feito (outro com o mesmo nome tem outra data).
pub fn address(w: &Wallpaper) -> Option<Address> {
    thread_local! {
        static KNOWN: RefCell<HashMap<PathBuf, (SystemTime, Address)>> = RefCell::default();
    }
    if w.kind != MediaKind::Web {
        return None;
    }
    let made = std::fs::metadata(&w.path).and_then(|m| m.modified()).ok()?;
    KNOWN.with_borrow_mut(|known| {
        if let Some((_, address)) = known.get(&w.path).filter(|(at, _)| *at == made) {
            return Some(address.clone());
        }
        let address = web::read_shortcut(&w.path)?;
        known.insert(w.path.clone(), (made, address.clone()));
        Some(address)
    })
}

/// O `page` das telas: 0 é um arquivo, 1 página, 2 vídeo do YouTube.
pub fn index(w: &Wallpaper) -> i32 {
    match (w.kind, address(w)) {
        (MediaKind::Web, Some(address)) => address_index(&address),
        (MediaKind::Web, None) => 1,
        _ => 0,
    }
}

pub fn address_index(address: &Address) -> i32 {
    if matches!(address, Address::Youtube { .. }) { 2 } else { 1 }
}

/// O endereço como se lê, sem o `https://`.
pub fn shown(address: &Address) -> String {
    let url = address.url();
    let text = url.strip_prefix("https://").unwrap_or(&url).trim_end_matches('/');
    match text.char_indices().nth(LONGEST_SHOWN) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text.to_string(),
    }
}

/// Por que a página não abriu.
pub fn problem(why: Failure) -> &'static str {
    match why {
        Failure::NoRuntime => t("Para usar páginas, instale o WebView2 da Microsoft"),
        Failure::Refused => t("Este vídeo não existe mais ou não pode tocar fora do YouTube"),
        Failure::Network | Failure::Crashed => t("A página não abriu. Confira a internet e tente de novo."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_shortcut_with_an_old_name_is_read_again() {
        let dir = std::env::temp_dir().join(format!("kage-enderecos-{}", std::process::id()));
        let enter = |text: &str| {
            let path = web::write_shortcut(&dir, &Address::parse(text).unwrap()).unwrap();
            Wallpaper { path, kind: MediaKind::Web, ..Default::default() }
        };
        let first = enter("https://exemplo.com/a");
        assert_eq!((address(&first).map(|a| shown(&a)).as_deref(), index(&first)), (Some("exemplo.com/a"), 1));
        std::fs::remove_file(&first.path).unwrap();
        assert_eq!((address(&first), index(&first)), (None, 1), "sem o arquivo ainda é uma página");
        std::thread::sleep(std::time::Duration::from_millis(20));
        let second = enter("https://exemplo.com/b");
        std::fs::rename(&second.path, &first.path).unwrap();
        let second = Wallpaper { path: first.path.clone(), ..second };
        assert_eq!(address(&second).map(|a| shown(&a)).as_deref(), Some("exemplo.com/b"));
        assert_eq!(index(&enter("https://youtu.be/dQw4w9WgXcQ")), 2);
        assert_eq!(index(&Wallpaper { path: first.path, ..Default::default() }), 0, "um vídeo não é página");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn addresses_are_shown_short() {
        let show = |text: &str| shown(&Address::parse(text).unwrap());
        assert_eq!(show("https://exemplo.com"), "exemplo.com");
        assert_eq!(show("http://exemplo.com/fundo?cor=azul"), "http://exemplo.com/fundo?cor=azul");
        assert_eq!(show(&format!("exemplo.com/{}", "á".repeat(500))).chars().count(), LONGEST_SHOWN + 1);
    }
}
