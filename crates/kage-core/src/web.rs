//! Wallpaper de página da web: o endereço, o atalho que o guarda na biblioteca e a conversa entre o motor
//! e o navegador.
//!
//! Na biblioteca uma página é um atalho `.url`, o mesmo arquivo que o Windows cria ao arrastar um endereço
//! para a área de trabalho. Assim ela entra, muda de nome e sai como qualquer outro wallpaper.
//!
//! O navegador (WebView2) roda noutro processo, `kage-engine.exe --web`, que o motor abre só com uma página
//! na tela. O motor manda [`Order`] pela entrada dele e lê [`Report`] pela saída, um JSON por linha. A imagem
//! vem por uma textura da placa de vídeo dividida entre os dois (veja [`Report::Ready`]).

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows_core::{HSTRING, PCWSTR, w};

/// Extensão do atalho.
pub const SHORTCUT: &str = "url";

/// O que a pessoa pode pôr como wallpaper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    /// Endereço completo, sempre `https://` ou `http://`.
    Page(String),
    /// Vídeo do YouTube. `start`: em que segundo começa, se o endereço disser.
    Youtube { id: String, start: u32 },
}

impl Address {
    /// Lê o que a pessoa digitou ou colou. Sem `http`, entende `https`. Só aceita páginas da internet: nada
    /// de `file:`, `javascript:` ou `data:`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() || text.contains(char::is_whitespace) || text.chars().any(char::is_control) {
            return None;
        }
        // Um `://` mais adiante é parte do endereço: `web.archive.org/web/https://exemplo.com`.
        let is_scheme = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-');
        let (scheme, rest) = match text.split_once("://").filter(|(scheme, _)| is_scheme(scheme)) {
            Some((scheme, rest)) => (Some(scheme.to_ascii_lowercase()), rest),
            None => (None, text),
        };
        if scheme.as_deref().is_some_and(|s| s != "https" && s != "http") {
            return None;
        }
        let host_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (host, tail) = rest.split_at(host_end);
        // Nome e senha no endereço servem para enganar quem lê; dois-pontos sem porta não é endereço.
        let (name, port) = host.split_once(':').map_or((host, None), |(n, p)| (n, Some(p)));
        let fits = |c: char| c.is_alphanumeric() || matches!(c, '-' | '.' | '_');
        let named = name.contains('.') && !name.starts_with('.') && !name.ends_with('.') || name.eq_ignore_ascii_case("localhost");
        if !named || !name.chars().all(fits) || port.is_some_and(|p| p.parse::<u16>().is_err()) {
            return None;
        }
        let name = name.to_ascii_lowercase();
        if let Some((id, start)) = youtube(&name, tail) {
            return Some(Self::Youtube { id, start });
        }
        // Um servidor da própria casa quase nunca tem certificado.
        let at_home = name == "localhost" || name.parse::<std::net::Ipv4Addr>().is_ok();
        let scheme = scheme.as_deref().unwrap_or(if at_home { "http" } else { "https" });
        let port = port.map(|p| format!(":{p}")).unwrap_or_default();
        Some(Self::Page(format!("{scheme}://{name}{port}{}", if tail.is_empty() { "/".into() } else { plain(tail) })))
    }

    /// O endereço por extenso, como vai para o atalho.
    pub fn url(&self) -> String {
        match self {
            Self::Page(url) => url.clone(),
            Self::Youtube { id, start: 0 } => format!("https://www.youtube.com/watch?v={id}"),
            Self::Youtube { id, start } => format!("https://www.youtube.com/watch?v={id}&t={start}s"),
        }
    }
}

/// O caminho só com letras sem acento, como o navegador o escreve: o Windows lê o atalho noutra codificação.
fn plain(tail: &str) -> String {
    let mut out = String::with_capacity(tail.len());
    for c in tail.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            c.encode_utf8(&mut [0; 4]).bytes().for_each(|b| out.push_str(&format!("%{b:02X}")));
        }
    }
    out
}

fn youtube(host: &str, tail: &str) -> Option<(String, u32)> {
    let site = host.strip_prefix("www.").or_else(|| host.strip_prefix("m.")).or_else(|| host.strip_prefix("music.")).unwrap_or(host);
    let tail = tail.split('#').next().unwrap_or_default();
    let (path, query) = tail.split_once('?').unwrap_or((tail, ""));
    let value = |name: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| v);
    let mut steps = path.split('/').filter(|s| !s.is_empty());
    let id = match site {
        "youtu.be" => steps.next()?,
        "youtube.com" | "youtube-nocookie.com" => match steps.next()? {
            "watch" => value("v")?,
            "embed" | "shorts" | "live" | "v" => steps.next()?,
            _ => return None,
        },
        _ => return None,
    };
    let valid = id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    valid.then(|| (id.to_string(), value("t").or_else(|| value("start")).map_or(0, seconds)))
}

/// `90`, `90s` ou `1h2m3s`.
fn seconds(text: &str) -> u32 {
    let (mut total, mut number) = (0u32, 0u32);
    for c in text.chars() {
        match c.to_digit(10) {
            Some(d) => number = number.saturating_mul(10).saturating_add(d),
            None => {
                let unit = match c {
                    'h' => 3600,
                    'm' => 60,
                    's' => 1,
                    _ => return 0,
                };
                total = total.saturating_add(number.saturating_mul(unit));
                number = 0;
            }
        }
    }
    total.saturating_add(number)
}

/// O endereço guardado num atalho. `None` se não é um atalho de página que o Kage aceite.
pub fn read_shortcut(file: &Path) -> Option<Address> {
    let bytes = std::fs::read(file).ok()?;
    // O Windows grava em ANSI; o endereço em si é sempre ASCII.
    let text = String::from_utf8_lossy(&bytes);
    // A mesma seção que o Windows usa: outra poderia mostrar um endereço e abrir outro.
    let mut lines = text.lines().map(str::trim).skip_while(|l| !l.eq_ignore_ascii_case("[InternetShortcut]")).skip(1);
    let line = lines.by_ref().take_while(|l| !l.starts_with('[')).find(|l| l.get(..4).is_some_and(|k| k.eq_ignore_ascii_case("url=")))?;
    Address::parse(&line[4..])
}

/// Grava o atalho na pasta, com um nome que só este endereço tem: a foto e os ajustes de uma página não passam
/// para outra do mesmo site. O `pagina-` evita nomes que o Windows recusa (`con.com`). Não escreve por cima.
pub fn write_shortcut(folder: &Path, address: &Address) -> io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let stem = match address {
        Address::Youtube { id, .. } => format!("youtube-{id}"),
        Address::Page(url) => {
            let site = url.split("://").nth(1).unwrap_or(url).split(['/', ':', '?', '#']).next().unwrap_or_default();
            // FNV-1a: o mesmo número em qualquer versão do Kage.
            let mark = url.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193));
            format!("pagina-{}-{mark:08x}", site.chars().take(60).collect::<String>())
        }
    };
    let text = format!("[InternetShortcut]\r\nURL={}\r\n", address.url());
    for n in 1.. {
        let name = if n == 1 { format!("{stem}.{SHORTCUT}") } else { format!("{stem} ({n}).{SHORTCUT}") };
        let path = folder.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => return io::Write::write_all(&mut file, text.as_bytes()).map(|_| path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    unreachable!("sempre há um número livre")
}

/// Onde o navegador guarda cache e cookies das páginas.
pub fn data_folder() -> PathBuf {
    crate::data_dir().join("navegador")
}

/// A versão do WebView2 instalado, ou `None`. O Windows 11 já vem com ele; no 10 ele chega pelo Windows Update.
pub fn runtime_version() -> Option<String> {
    const CLIENT: &str = r"Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    let read = |root: HKEY, base: &str| {
        let (key, mut text, mut size) = (HSTRING::from(format!(r"{base}\{CLIENT}")), [0u16; 64], 128u32);
        let got = unsafe {
            RegGetValueW(root, PCWSTR(key.as_ptr()), w!("pv"), RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size))
        };
        let len = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        // Desinstalado, o registro às vezes fica com a versão zerada.
        Some(String::from_utf16_lossy(&text[..len])).filter(|v| got.is_ok() && !v.is_empty() && v != "0.0.0.0")
    };
    read(HKEY_LOCAL_MACHINE, r"SOFTWARE\WOW6432Node").or_else(|| read(HKEY_CURRENT_USER, "Software"))
}

/// O que o motor manda ao navegador.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "order", rename_all = "snake_case")]
pub enum Order {
    /// Sempre a primeira. `thread`: a do laço do motor, que recebe um `WM_NULL` a cada quadro novo, para
    /// acordar. `engine`: o processo do motor, que recebe as cópias dos identificadores de [`Report::Ready`].
    /// `adapter`: a placa de vídeo dele (o LUID do Windows); a textura não passa de uma placa para outra.
    /// `start`: em que segundo o vídeo começa, se veio de uma pausa longa.
    Open { url: String, width: u32, height: u32, engine: u32, thread: u32, adapter: Option<i64>, start: Option<f64> },
    /// Falso: a página para de verdade (vídeo pausado, navegador suspenso) e não vem mais quadro. Com ela para
    /// também o pedido do Chromium ao Windows para manter a tela acesa, que todo vídeo à vista faz.
    Play { on: bool },
    /// 0 (mudo, como a página abre) a 1.
    Volume { level: f64 },
    /// 1 = normal. Só muda vídeo.
    Speed { rate: f64 },
    /// O tamanho em que a página é desenhada, em pixels. Vem outro [`Report::Ready`]; com a página pausada, só
    /// quando ela voltar a andar.
    Resize { width: u32, height: u32 },
    /// Volta ao começo: o vídeo do início, ou a página recarregada.
    Restart,
    Quit,
}

/// O que o navegador conta ao motor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "report", rename_all = "snake_case")]
pub enum Report {
    /// Já há imagem. `texture` é um identificador do Windows que vale no processo do motor: uma textura
    /// B8G8R8A8 (`ID3D11Device1::OpenSharedResource1`) com `IDXGIKeyedMutex`, sempre na chave 0. `counter` é
    /// uma memória dividida (`MapViewOfFile`, 4 bytes) com o número do último quadro. O motor fecha os dois.
    /// Vem de novo a cada mudança de tamanho (e se a página cair e voltar), e os anteriores deixam de receber quadros.
    Ready { width: u32, height: u32, texture: u64, counter: u64 },
    Title { text: String },
    /// Onde o vídeo está, em segundos, ao pausar.
    Position { at: f64 },
    /// Não deu. O navegador sai em seguida.
    Failed { why: Failure, detail: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Failure {
    /// O WebView2 não está instalado neste Windows.
    NoRuntime,
    /// Sem internet, ou o site não respondeu.
    Network,
    /// O dono do vídeo não deixa tocar fora do YouTube, ou o vídeo não existe mais.
    Refused,
    /// O navegador caiu.
    Crashed,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(url: &str) -> Option<Address> {
        Some(Address::Page(url.into()))
    }

    #[test]
    fn pages_are_always_complete_internet_addresses() {
        assert_eq!(Address::parse(" exemplo.com "), page("https://exemplo.com/"));
        assert_eq!(Address::parse("HTTP://Exemplo.com:8080/A?b=C#d"), page("http://exemplo.com:8080/A?b=C#d"));
        assert_eq!(Address::parse("https://são.exemplo.com"), page("https://são.exemplo.com/"));
        assert_eq!(Address::parse("localhost:3000/tela"), page("http://localhost:3000/tela"));
        assert_eq!(Address::parse("192.168.0.10:8123"), page("http://192.168.0.10:8123/"));
        assert_eq!(Address::parse("https://192.168.0.10"), page("https://192.168.0.10/"));
        assert_eq!(Address::parse("web.archive.org/web/https://exemplo.com"), page("https://web.archive.org/web/https://exemplo.com"));
        assert_eq!(Address::parse("x.com/?u=https://y.com"), page("https://x.com/?u=https://y.com"));
        assert_eq!(Address::parse("meu_site.exemplo.com"), page("https://meu_site.exemplo.com/"));
        assert_eq!(Address::parse("pt.wikipedia.org/wiki/São_Paulo"), page("https://pt.wikipedia.org/wiki/S%C3%A3o_Paulo"));
        for bad in ["", "gato", "file:///c:/x.html", "javascript:alert(1)", "data:text/html,oi", "a b.com", "https://", "ana@banco.com", "x.com:porta", ".com", "ftp://x.com"] {
            assert_eq!(Address::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn every_youtube_address_is_the_same_video() {
        let video = |start| Some(Address::Youtube { id: "dQw4w9WgXcQ".into(), start });
        for (text, start) in [
            ("https://www.youtube.com/watch?v=dQw4w9WgXcQ", 0),
            ("youtube.com/watch?list=abc&v=dQw4w9WgXcQ&t=90s", 90),
            ("https://youtu.be/dQw4w9WgXcQ?si=xyz&t=75", 75),
            ("https://m.youtube.com/shorts/dQw4w9WgXcQ", 0),
            ("https://music.youtube.com/watch?v=dQw4w9WgXcQ&t=1h2m3s", 3723),
            ("https://www.youtube-nocookie.com/embed/dQw4w9WgXcQ?start=5", 5),
            ("https://www.youtube.com/live/dQw4w9WgXcQ#x", 0),
        ] {
            let address = Address::parse(text);
            assert_eq!(address, video(start), "{text}");
            assert_eq!(Address::parse(&address.unwrap().url()), video(start), "ida e volta");
        }
        assert!(matches!(Address::parse("https://www.youtube.com/@canal"), Some(Address::Page(_))));
        assert!(matches!(Address::parse("https://www.youtube.com/watch?v=curto"), Some(Address::Page(_))));
    }

    #[test]
    fn a_shortcut_keeps_the_address_and_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("kage-atalho-{}", std::process::id()));
        let address = Address::parse("https://exemplo.com/fundo?cor=azul").unwrap();
        let (first, second) = (write_shortcut(&dir, &address).unwrap(), write_shortcut(&dir, &address).unwrap());
        assert_ne!(first, second);
        let name = first.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("pagina-exemplo.com-") && name.ends_with(".url"), "{name}");
        assert_eq!(read_shortcut(&second), Some(address));
        let other = write_shortcut(&dir, &Address::parse("https://exemplo.com/outra").unwrap()).unwrap();
        assert!(!other.file_name().unwrap().to_string_lossy().starts_with(name.trim_end_matches(".url")), "outro endereço, outro nome");
        assert!(write_shortcut(&dir, &Address::parse("con.com").unwrap()).is_ok(), "nome reservado no Windows");
        // Como o Windows grava, com outras linhas junto.
        std::fs::write(&first, "[{000214A0-0000-0000-C000-000000000046}]\r\nProp3=19,11\r\n[InternetShortcut]\r\nIDList=\r\nUrl=https://exemplo.com/\r\n").unwrap();
        assert_eq!(read_shortcut(&first), page("https://exemplo.com/"));
        std::fs::write(&first, "[InternetShortcut]\r\nURL=file:///c:/x.exe\r\n").unwrap();
        assert_eq!(read_shortcut(&first), None);
        std::fs::write(&first, "[x]\r\nURL=https://ok.com\r\n[InternetShortcut]\r\nURL=file:///c:/x.exe\r\n").unwrap();
        assert_eq!(read_shortcut(&first), None, "o endereço é o que o Windows abriria");
        std::fs::write(&first, "[InternetShortcut]\r\nA=1\r\n[x]\r\nURL=https://ok.com\r\n").unwrap();
        assert_eq!(read_shortcut(&first), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_installed_version_looks_like_one() {
        // Um PC sem o WebView2 também é válido.
        if let Some(version) = runtime_version() {
            assert!(version.split('.').count() == 4 && version.split('.').all(|n| n.parse::<u32>().is_ok()), "{version}");
        }
    }

    #[test]
    fn orders_and_reports_are_one_line_each() {
        let order = Order::Open { url: "https://x.com/".into(), width: 1, height: 2, engine: 3, thread: 4, adapter: Some(5), start: None };
        let line = serde_json::to_string(&order).unwrap();
        assert!(line.starts_with(r#"{"order":"open""#) && !line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Order>(&line).unwrap(), order);
        let report = Report::Failed { why: Failure::NoRuntime, detail: "a\nb".into() };
        let line = serde_json::to_string(&report).unwrap();
        assert!(!line.contains('\n'), "{line}");
        assert_eq!(serde_json::from_str::<Report>(&line).unwrap(), report);
    }
}
