//! O que muda entre uma página qualquer e um vídeo do YouTube, e as decisões sobre as duas que não dependem
//! do navegador: endereços aceitos, recados do player e scripts.

use kage_core::web::{Address, Failure};
use serde::Deserialize;

/// O endereço da nossa página com o player. O YouTube exige que o programa se identifique pelo endereço que
/// incorpora o vídeo, com o nome dele como domínio; sem isso responde com o erro 153. `.kage` não existe na
/// internet, e nada aqui chega a sair para a rede: quem responde é o próprio Kage.
pub const PLAYER: &str = "https://lucasdias777.kage/";

const PLAYER_HTML: &str = include_str!("youtube.html");
const PAGE_JS: &str = include_str!("page.js");

/// Resolve quando já há o que mostrar: a página carregou, ou 1,5 s depois do primeiro texto ou imagem, para
/// um anúncio lento não segurar o wallpaper. Os dois quadros no fim garantem que isso já foi desenhado.
pub const PAINTED: &str = "new Promise(done => {
  const end = () => requestAnimationFrame(() => requestAnimationFrame(() => done(true)))
  if (document.readyState === 'complete') return end()
  addEventListener('load', end, { once: true })
  new PerformanceObserver((list, it) => {
    if (list.getEntriesByName('first-contentful-paint').length) { it.disconnect(); setTimeout(end, 1500) }
  }).observe({ type: 'paint', buffered: true })
})";

/// O som e a velocidade pedidos pelo motor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Playback {
    pub level: f64,
    pub rate: f64,
}

impl Default for Playback {
    fn default() -> Self {
        Self { level: 0.0, rate: 1.0 }
    }
}

impl Playback {
    pub fn set_level(&mut self, level: f64) {
        self.level = if level.is_finite() { level.clamp(0.0, 1.0) } else { 0.0 };
    }

    /// Fora desta faixa o Chromium recusa a velocidade.
    pub fn set_rate(&mut self, rate: f64) {
        self.rate = if rate.is_finite() { rate.clamp(0.0625, 16.0) } else { 1.0 };
    }
}

/// O recado da nossa página do YouTube.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "note", rename_all = "snake_case")]
pub enum Note {
    /// O player respondeu.
    Answered,
    Playing,
    /// A capa do vídeo está na tela (só na miniatura).
    Cover,
    /// O player ou a capa não chegaram.
    Unreachable,
    Error { code: i32 },
}

impl Note {
    /// A falha que o recado conta, se conta uma.
    pub fn failure(&self) -> Option<(Failure, String)> {
        match self {
            Self::Unreachable => Some((Failure::Network, "o YouTube não respondeu".into())),
            // 5 é um tropeço do próprio player; os outros são o vídeo que não existe ou não pode tocar aqui.
            Self::Error { code: 5 } => Some((Failure::Network, "o player do YouTube falhou (5)".into())),
            Self::Error { code } => Some((Failure::Refused, format!("o YouTube recusou o vídeo ({code})"))),
            Self::Answered | Self::Playing | Self::Cover => None,
        }
    }
}

/// O que abrir no navegador.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Page(String),
    /// `first`: o começo escolhido no endereço, para onde "Reiniciar" volta.
    Youtube { id: String, start: f64, first: f64, photo: bool },
}

impl Target {
    /// `start` vence o do endereço: é onde o vídeo parou. `photo`: a capa do vídeo no lugar dele.
    pub fn new(address: &Address, start: Option<f64>, photo: bool) -> Self {
        match address {
            Address::Page(url) => Self::Page(url.clone()),
            Address::Youtube { id, start: said } => {
                let first = f64::from(*said);
                Self::Youtube { id: id.clone(), start: start.filter(|s| s.is_finite() && *s >= 0.0).unwrap_or(first), first, photo }
            }
        }
    }

    pub fn is_youtube(&self) -> bool {
        matches!(self, Self::Youtube { .. })
    }

    pub fn url(&self) -> &str {
        match self {
            Self::Page(url) => url,
            Self::Youtube { .. } => PLAYER,
        }
    }

    /// A nossa página, no caso do YouTube.
    pub fn html(&self, playback: Playback) -> Option<String> {
        let Self::Youtube { id, start, first, photo } = self else { return None };
        let video = serde_json::json!({ "id": id, "start": start, "first": first, "level": playback.level, "rate": playback.rate, "photo": photo });
        Some(PLAYER_HTML.replace("__VIDEO__", &video.to_string()))
    }

    /// O script que entra em toda página antes dos dela. O player do YouTube é controlado só pela API oficial
    /// dele, sem script nosso dentro.
    pub fn injected(&self, playback: Playback) -> Option<String> {
        (!self.is_youtube()).then(|| PAGE_JS.replace("__LEVEL__", &playback.level.to_string()).replace("__RATE__", &playback.rate.to_string()))
    }

    pub fn apply(&self, playback: Playback) -> String {
        let wanted = serde_json::json!({ "level": playback.level, "rate": playback.rate });
        if self.is_youtube() { format!("kage.apply({wanted})") } else { event(&wanted) }
    }

    /// Para o que estiver tocando. No YouTube, devolve onde o vídeo estava.
    pub fn rest(&self) -> String {
        if self.is_youtube() { "kage.pause()".into() } else { event(&serde_json::json!({ "rest": true })) }
    }

    pub fn wake(&self) -> String {
        if self.is_youtube() { "kage.play()".into() } else { event(&serde_json::json!({ "rest": false })) }
    }

    /// Se a janela principal pode ir para o endereço. O vídeo do YouTube nunca sai da nossa página.
    pub fn may_go(&self, url: &str) -> bool {
        match self {
            Self::Page(_) => ["https://", "http://"].iter().any(|s| url.get(..s.len()).is_some_and(|u| u.eq_ignore_ascii_case(s))),
            Self::Youtube { .. } => url == PLAYER,
        }
    }

    /// O título para a biblioteca. Página sem título devolve um pedaço do endereço, que não interessa.
    pub fn title(&self, text: &str) -> Option<String> {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!text.is_empty() && !self.url().contains(text.trim_end_matches('/'))).then_some(text)
    }
}

fn event(detail: &serde_json::Value) -> String {
    format!("dispatchEvent(new CustomEvent('kage-wallpaper', {{ detail: {detail} }}))")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(url: &str) -> Target {
        Target::new(&Address::parse(url).unwrap(), None, false)
    }

    #[test]
    fn a_page_stays_on_the_internet_and_a_video_stays_on_our_page() {
        let page = target("https://exemplo.com");
        assert!(page.may_go("https://outro.com/x") && page.may_go("HTTP://outro.com"));
        for bad in ["file:///c:/windows/win.ini", "javascript:alert(1)", "data:text/html,oi", "steam://run/1", "mailto:a@b.c", "ms-settings:", "", "é"] {
            assert!(!page.may_go(bad), "{bad}");
        }
        let video = target("https://youtu.be/dQw4w9WgXcQ");
        assert!(video.may_go(PLAYER) && !video.may_go("https://www.youtube.com/") && !video.may_go("https://lucasdias777.kage.com/"));
    }

    #[test]
    fn the_player_page_carries_the_video_and_where_it_starts() {
        let address = Address::parse("https://youtu.be/dQw4w9WgXcQ?t=75").unwrap();
        let html = |start, photo| Target::new(&address, start, photo).html(Playback { level: 0.5, rate: 1.0 }).unwrap();
        let line = |html: &str| html.lines().find(|l| l.contains("dQw4w9WgXcQ")).unwrap().to_string();
        assert!(line(&html(None, false)).ends_with(r#"= {"first":75.0,"id":"dQw4w9WgXcQ","level":0.5,"photo":false,"rate":1.0,"start":75.0}"#));
        assert!(line(&html(Some(12.5), true)).contains(r#""photo":true,"rate":1.0,"start":12.5"#));
        for wrong in [f64::NAN, -1.0, f64::INFINITY] {
            assert!(line(&html(Some(wrong), false)).contains(r#""start":75.0"#));
        }
        assert!(!html(None, false).contains("__"));
        assert_eq!(target("exemplo.com").html(Playback::default()), None);
    }

    #[test]
    fn only_other_peoples_pages_get_our_script() {
        let script = target("exemplo.com").injected(Playback { level: 0.25, rate: 1.5 }).unwrap();
        assert!(script.trim_end().ends_with("(0.25, 1.5)") && !script.contains("__"));
        assert_eq!(target("https://youtu.be/dQw4w9WgXcQ").injected(Playback::default()), None);
    }

    #[test]
    fn sound_and_speed_never_leave_what_the_browser_takes() {
        let mut playback = Playback::default();
        assert_eq!((playback.level, playback.rate), (0.0, 1.0));
        for (asked, level, rate) in [(9.0, 1.0, 9.0), (-3.0, 0.0, 0.0625), (f64::NAN, 0.0, 1.0), (100.0, 1.0, 16.0)] {
            playback.set_level(asked);
            playback.set_rate(asked);
            assert_eq!((playback.level, playback.rate), (level, rate), "{asked}");
        }
    }

    #[test]
    fn notes_say_what_went_wrong() {
        let note = |text: &str| serde_json::from_str::<Note>(text).unwrap();
        assert_eq!(note(r#"{"note":"playing"}"#).failure(), None);
        assert_eq!(note(r#"{"note":"unreachable"}"#).failure().unwrap().0, Failure::Network);
        for code in [2, 100, 101, 150, 153] {
            assert_eq!(note(&format!(r#"{{"note":"error","code":{code}}}"#)).failure().unwrap().0, Failure::Refused, "{code}");
        }
        assert_eq!(note(r#"{"note":"error","code":5}"#).failure().unwrap().0, Failure::Network);
        assert!(serde_json::from_str::<Note>(r#"{"note":"outra"}"#).is_err());
    }

    #[test]
    fn a_title_is_never_a_piece_of_the_address() {
        let page = target("https://exemplo.com/fundo?cor=azul");
        assert_eq!(page.title("  Um\n fundo  azul "), Some("Um fundo azul".into()));
        for nothing in ["", " \n", "exemplo.com/fundo?cor=azul", "https://exemplo.com/fundo?cor=azul", "exemplo.com/"] {
            assert_eq!(page.title(nothing), None, "{nothing}");
        }
    }
}
