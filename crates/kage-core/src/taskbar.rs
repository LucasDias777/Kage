//! A barra de tarefas no `config.json`: a aparência de cada situação (área de trabalho, janela
//! maximizada, menu Iniciar...), as regras por programa e as janelas que não contam.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Lê um campo; se o valor não servir, fica o padrão do tipo. Um deslize de quem edita o arquivo à mão não
/// pode levar o resto junto.
fn or_default<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(from: D) -> Result<T, D::Error> {
    // Passa por um valor solto: o erro do campo não interrompe a leitura do arquivo.
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Either<T> {
        Good(T),
        Bad(serde::de::IgnoredAny),
    }
    Ok(match Either::deserialize(from)? {
        Either::Good(value) => value,
        Either::Bad(_) => T::default(),
    })
}

/// Uma chave de ligar. O que não for `true` nem `false` deixa como o Kage nasce.
fn flag<'de, D: Deserializer<'de>, const BORN: bool>(from: D) -> Result<bool, D::Error> {
    Ok(or_default::<D, Option<bool>>(from)?.unwrap_or(BORN))
}

/// O raio, arredondado e dentro do limite. O que não for número vira o padrão.
fn blur_radius<'de, D: Deserializer<'de>>(from: D) -> Result<u16, D::Error> {
    let typed: Option<f64> = or_default(from)?;
    Ok(typed.map_or(BarLook::BLUR_RADIUS, |r| r.round().clamp(0.0, f64::from(BarLook::MAX_BLUR_RADIUS)) as u16))
}

/// Como a barra é pintada.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BarStyle {
    /// Como o Windows desenha.
    #[default]
    Normal,
    /// Cor lisa, sem nada por trás.
    Opaque,
    /// A cor por cima do wallpaper, sem desfocar.
    Clear,
    /// O que está atrás aparece desfocado.
    Blur,
    /// O desfoque com textura do Windows 10 e 11.
    Acrylic,
}

impl BarStyle {
    pub const ALL: [Self; 5] = [Self::Normal, Self::Opaque, Self::Clear, Self::Blur, Self::Acrylic];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }
}

/// Cor com opacidade. No arquivo, `#RRGGBBAA`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BarColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    /// 0 = invisível, 255 = cobre tudo.
    pub a: u8,
}

impl BarColor {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// `#RGB`, `#RGBA`, `#RRGGBB` ou `#RRGGBBAA`, com ou sem o `#`. Sem a opacidade, a cor cobre tudo.
    pub fn parse(text: &str) -> Option<Self> {
        let digits = text.trim().trim_start_matches('#');
        if !digits.is_ascii() || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let pair = |at: usize| u8::from_str_radix(&digits[at..at + 2], 16).ok();
        let single = |at: usize| u8::from_str_radix(&digits[at..=at], 16).ok().map(|v| v * 17);
        match digits.len() {
            3 => Some(Self::new(single(0)?, single(1)?, single(2)?, 255)),
            4 => Some(Self::new(single(0)?, single(1)?, single(2)?, single(3)?)),
            6 => Some(Self::new(pair(0)?, pair(2)?, pair(4)?, 255)),
            8 => Some(Self::new(pair(0)?, pair(2)?, pair(4)?, pair(6)?)),
            _ => None,
        }
    }

    pub fn hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
    }

    /// Só a cor, `#RRGGBB`: a opacidade tem o próprio controle na tela.
    pub fn rgb_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    /// Num número só, para ir numa mensagem do Windows.
    pub fn to_bits(self) -> u32 {
        u32::from_be_bytes([self.r, self.g, self.b, self.a])
    }

    pub fn from_bits(bits: u32) -> Self {
        let [r, g, b, a] = bits.to_be_bytes();
        Self { r, g, b, a }
    }

    /// Opacidade de 0 a 100.
    pub fn opacity(self) -> f32 {
        f32::from(self.a) * 100.0 / 255.0
    }

    pub fn with_opacity(self, percent: f32) -> Self {
        Self { a: (percent.clamp(0.0, 100.0) * 2.55).round() as u8, ..self }
    }
}

impl Serialize for BarColor {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&self.hex())
    }
}

impl<'de> Deserialize<'de> for BarColor {
    /// Uma cor estragada à mão vira transparente em vez de derrubar o config.json inteiro.
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Ok(Self::parse(&or_default::<D, String>(from)?).unwrap_or_default())
    }
}

/// A aparência da barra numa situação.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarLook {
    #[serde(deserialize_with = "or_default")]
    pub style: BarStyle,
    pub color: BarColor,
    /// O botão "Mostrar área de trabalho", no fim da barra. Só no Windows 10.
    #[serde(deserialize_with = "flag::<_, true>")]
    pub peek_button: bool,
    /// A linha fina no alto da barra. Só no Windows 11.
    #[serde(deserialize_with = "flag::<_, true>")]
    pub line: bool,
    /// O raio do desfoque simples. Só no Windows 11: no 10 ele é fixo.
    #[serde(deserialize_with = "blur_radius")]
    pub blur_radius: u16,
}

impl Default for BarLook {
    fn default() -> Self {
        Self::of(BarStyle::Normal)
    }
}

impl BarLook {
    pub const BLUR_RADIUS: u16 = 9;
    pub const MAX_BLUR_RADIUS: u16 = 750;
    const PEEK_BIT: usize = 0x100;
    const LINE_BIT: usize = 0x200;

    /// Com um efeito, a linha de cima atrapalha: nasce escondida.
    pub const fn of(style: BarStyle) -> Self {
        let line = matches!(style, BarStyle::Normal);
        Self { style, color: BarColor::new(0, 0, 0, 0), peek_button: true, line, blur_radius: Self::BLUR_RADIUS }
    }

    /// Em dois números, para ir na mensagem [`crate::MSG_TRY_LOOK`]. Sem monitor, vale para todos.
    pub fn to_message(self, monitor: Option<&str>) -> (usize, isize) {
        let bit = |on: bool, bit: usize| if on { bit } else { 0 };
        let flags = bit(self.peek_button, Self::PEEK_BIT) | bit(self.line, Self::LINE_BIT);
        let monitor = monitor.map_or(0, monitor_key) as usize;
        (self.style.index() | flags | usize::from(self.blur_radius) << 16 | monitor << 32, self.color.to_bits() as isize)
    }

    /// A aparência e o monitor dela ([`monitor_key`]), ou zero se é para todos.
    pub fn from_message(wparam: usize, lparam: isize) -> (Self, u32) {
        let look = Self {
            style: BarStyle::from_index(wparam & 0xFF),
            color: BarColor::from_bits(lparam as u32),
            peek_button: wparam & Self::PEEK_BIT != 0,
            line: wparam & Self::LINE_BIT != 0,
            blur_radius: ((wparam >> 16) as u16).min(Self::MAX_BLUR_RADIUS),
        };
        (look, (wparam >> 32) as u32)
    }
}

/// Um número para a identificação de um monitor, que cabe numa mensagem do Windows. Nunca é zero.
pub fn monitor_key(id: &str) -> u32 {
    let sum = id.bytes().fold(0x811c_9dc5_u32, |sum, b| (sum ^ u32::from(b.to_ascii_uppercase())).wrapping_mul(0x0100_0193));
    sum.max(1)
}

/// As situações, na ordem da tela.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarScene {
    /// Só a área de trabalho à vista. Vale também quando nenhuma outra situação está ligada.
    Desktop,
    /// Há uma janela aberta no monitor.
    Window,
    /// Há uma janela maximizada no monitor.
    Maximized,
    Start,
    Search,
    TaskView,
    BatterySaver,
}

impl BarScene {
    pub const ALL: [Self; 7] =
        [Self::Desktop, Self::Window, Self::Maximized, Self::Start, Self::Search, Self::TaskView, Self::BatterySaver];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    /// Só estas duas olham para as janelas, e por isso aceitam regra por programa.
    pub fn takes_rules(self) -> bool {
        matches!(self, Self::Window | Self::Maximized)
    }
}

/// Por onde uma janela é reconhecida.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowBy {
    /// O executável, como "chrome.exe".
    #[default]
    Program,
    /// Um pedaço do título.
    Title,
    /// A classe da janela, como "Notepad".
    Class,
}

impl WindowBy {
    pub const ALL: [Self; 3] = [Self::Program, Self::Title, Self::Class];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }
}

/// O que se sabe de uma janela para comparar com as regras.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowFacts {
    /// Nome do executável, sem a pasta.
    pub program: String,
    pub title: String,
    pub class: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowMatch {
    #[serde(deserialize_with = "or_default")]
    pub by: WindowBy,
    #[serde(deserialize_with = "or_default")]
    pub text: String,
}

impl WindowMatch {
    /// O texto digitado na tela, arrumado: programa em minúsculas e com `.exe`. Vazio não vale.
    pub fn typed(by: WindowBy, text: &str) -> Option<Self> {
        let mut text = text.trim().to_string();
        if text.is_empty() {
            return None;
        }
        if by == WindowBy::Program {
            text = text.rsplit(['\\', '/']).next().unwrap_or_default().to_lowercase();
            if !text.ends_with(".exe") {
                text.push_str(".exe");
            }
        }
        Some(Self { by, text })
    }

    /// Programa e classe pelo nome inteiro; título, por um pedaço. Maiúsculas não contam.
    pub fn matches(&self, window: &WindowFacts) -> bool {
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        match self.by {
            _ if self.text.is_empty() => false,
            WindowBy::Program => same(&window.program, &self.text),
            WindowBy::Class => same(&window.class, &self.text),
            WindowBy::Title => window.title.to_lowercase().contains(&self.text.to_lowercase()),
        }
    }
}

/// Uma janela com aparência própria.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarRule {
    #[serde(deserialize_with = "or_default")]
    pub window: WindowMatch,
    #[serde(deserialize_with = "or_default")]
    pub look: BarLook,
    /// Janela maximizada que não está em foco. Sem isto, vale sempre `look`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unfocused: Option<BarLook>,
}

/// Uma situação que se liga e desliga.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarMode {
    #[serde(deserialize_with = "flag::<_, false>")]
    pub enabled: bool,
    #[serde(deserialize_with = "or_default")]
    pub look: BarLook,
    /// A primeira que servir vale. Só em janela aberta e maximizada.
    #[serde(deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<BarRule>,
}

impl BarMode {
    fn of(enabled: bool, style: BarStyle) -> Self {
        Self { enabled, look: BarLook::of(style), rules: Vec::new() }
    }
}

/// A aparência em cada situação.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarScenes {
    #[serde(deserialize_with = "or_default")]
    pub desktop: BarLook,
    #[serde(deserialize_with = "or_default")]
    pub window: BarMode,
    #[serde(deserialize_with = "or_default")]
    pub maximized: BarMode,
    #[serde(deserialize_with = "or_default")]
    pub start: BarMode,
    #[serde(deserialize_with = "or_default")]
    pub search: BarMode,
    #[serde(deserialize_with = "or_default")]
    pub task_view: BarMode,
    #[serde(deserialize_with = "or_default")]
    pub battery_saver: BarMode,
}

impl Default for BarScenes {
    fn default() -> Self {
        // No Windows 10 o Iniciar e a pesquisa saem de dentro da barra, e ela fica melhor na cor deles. No 11
        // eles flutuam.
        let joined = crate::window::windows_build().0 < crate::window::WINDOWS_11;
        Self {
            desktop: BarLook::of(BarStyle::Clear),
            window: BarMode::of(false, BarStyle::Clear),
            maximized: BarMode::of(true, BarStyle::Blur),
            start: BarMode::of(joined, BarStyle::Normal),
            search: BarMode::of(joined, BarStyle::Normal),
            task_view: BarMode::of(true, BarStyle::Normal),
            battery_saver: BarMode::of(false, BarStyle::Opaque),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Taskbar {
    /// O subaplicativo da barra fica aberto.
    #[serde(deserialize_with = "flag::<_, false>")]
    pub enabled: bool,
    /// As barras de todos os monitores ficam sempre iguais e mudam juntas: o que acontece num monitor vale
    /// para todos. Desligado, cada uma segue o monitor dela e pode ter a própria aparência.
    #[serde(deserialize_with = "flag::<_, true>")]
    pub sync: bool,
    /// A aparência com a sincronia ligada, e a de um monitor que ainda não tem a dele.
    #[serde(flatten)]
    pub scenes: BarScenes,
    /// A de cada monitor, pela identificação dele ([`crate::monitor_ids`]). Fica guardada com a sincronia
    /// ligada, mas não vale.
    #[serde(deserialize_with = "or_default", skip_serializing_if = "BTreeMap::is_empty")]
    pub monitors: BTreeMap<String, BarScenes>,
    /// Janelas que não contam como abertas nem maximizadas.
    #[serde(deserialize_with = "or_default")]
    pub ignored: Vec<WindowMatch>,
}

impl Default for Taskbar {
    fn default() -> Self {
        Self { enabled: false, sync: true, scenes: BarScenes::default(), monitors: BTreeMap::new(), ignored: Vec::new() }
    }
}

impl Taskbar {
    /// O que vale num monitor.
    pub fn on(&self, monitor: &str) -> &BarScenes {
        let own = || self.monitors.iter().find(|(id, _)| id.eq_ignore_ascii_case(monitor)).map(|(_, own)| own);
        if self.sync { &self.scenes } else { own().unwrap_or(&self.scenes) }
    }

    /// Para mudar o que vale num monitor. Com a sincronia desligada, ele ganha a própria aparência.
    pub fn on_mut(&mut self, monitor: &str) -> &mut BarScenes {
        if self.sync {
            return &mut self.scenes;
        }
        let known = self.monitors.keys().find(|id| id.eq_ignore_ascii_case(monitor)).cloned();
        self.monitors.entry(known.unwrap_or_else(|| monitor.to_string())).or_insert_with(|| self.scenes.clone())
    }

    /// Liga a sincronia com a aparência deste monitor. A de cada um fica guardada para quando desligar.
    pub fn sync_from(&mut self, monitor: &str) {
        self.scenes = self.on(monitor).clone();
        self.sync = true;
    }

    /// Leva a aparência de um monitor para todos.
    pub fn use_everywhere(&mut self, monitor: &str) {
        self.scenes = self.on(monitor).clone();
        self.monitors.clear();
    }

    /// Todas as que podem estar valendo agora.
    pub fn in_use(&self) -> impl Iterator<Item = &BarScenes> {
        std::iter::once(&self.scenes).chain(self.monitors.values().filter(|_| !self.sync))
    }
}

impl BarScenes {
    /// A situação que se liga e desliga; a área de trabalho não tem chave.
    pub fn mode(&self, scene: BarScene) -> Option<&BarMode> {
        Some(match scene {
            BarScene::Desktop => return None,
            BarScene::Window => &self.window,
            BarScene::Maximized => &self.maximized,
            BarScene::Start => &self.start,
            BarScene::Search => &self.search,
            BarScene::TaskView => &self.task_view,
            BarScene::BatterySaver => &self.battery_saver,
        })
    }

    pub fn mode_mut(&mut self, scene: BarScene) -> Option<&mut BarMode> {
        Some(match scene {
            BarScene::Desktop => return None,
            BarScene::Window => &mut self.window,
            BarScene::Maximized => &mut self.maximized,
            BarScene::Start => &mut self.start,
            BarScene::Search => &mut self.search,
            BarScene::TaskView => &mut self.task_view,
            BarScene::BatterySaver => &mut self.battery_saver,
        })
    }

    pub fn is_on(&self, scene: BarScene) -> bool {
        self.mode(scene).is_none_or(|m| m.enabled)
    }

    pub fn look(&self, scene: BarScene) -> BarLook {
        self.mode(scene).map_or(self.desktop, |m| m.look)
    }

    pub fn look_mut(&mut self, scene: BarScene) -> &mut BarLook {
        // Duas idas porque o empréstimo de `mode_mut` não pode sobreviver ao caso da área de trabalho.
        if scene == BarScene::Desktop {
            return &mut self.desktop;
        }
        match self.mode_mut(scene) {
            Some(mode) => &mut mode.look,
            None => unreachable!("só a área de trabalho não tem modo"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_read_in_every_form_people_type() {
        assert_eq!(BarColor::parse("#1E90FF80"), Some(BarColor::new(0x1E, 0x90, 0xFF, 0x80)));
        assert_eq!(BarColor::parse(" 1e90ff "), Some(BarColor::new(0x1E, 0x90, 0xFF, 255)));
        assert_eq!(BarColor::parse("#fa0"), Some(BarColor::new(255, 170, 0, 255)));
        assert_eq!(BarColor::parse("#fa08"), Some(BarColor::new(255, 170, 0, 136)));
        for wrong in ["", "#", "#12", "#12345", "#1234567", "azul", "#ggg", "#çççççç", "+12345"] {
            assert_eq!(BarColor::parse(wrong), None, "{wrong}");
        }
        let color = BarColor::new(1, 2, 3, 4);
        assert_eq!(BarColor::parse(&color.hex()), Some(color));
        assert_eq!(BarColor::from_bits(color.to_bits()), color);
        assert_eq!(color.rgb_hex(), "#010203");
    }

    #[test]
    fn opacity_goes_and_comes_back() {
        for percent in 0..=100 {
            let color = BarColor::default().with_opacity(percent as f32);
            assert_eq!(color.opacity().round() as i32, percent);
        }
        assert_eq!(BarColor::default().with_opacity(100.0).a, 255);
        assert_eq!(BarColor::default().with_opacity(-3.0).a, 0);
    }

    #[test]
    fn the_config_survives_the_file_and_old_files_get_the_defaults() {
        let mut bar = Taskbar { enabled: true, ..Default::default() };
        bar.scenes.desktop.color = BarColor::new(9, 8, 7, 6);
        bar.monitors.insert("DELA222".into(), BarScenes { desktop: BarLook::of(BarStyle::Opaque), ..Default::default() });
        bar.scenes.maximized.rules.push(BarRule {
            window: WindowMatch { by: WindowBy::Title, text: "Kage".into() },
            look: BarLook { peek_button: false, ..BarLook::of(BarStyle::Acrylic) },
            unfocused: Some(BarLook::of(BarStyle::Clear)),
        });
        bar.ignored.push(WindowMatch { by: WindowBy::Class, text: "Notepad".into() });
        let text = serde_json::to_string(&bar).unwrap();
        assert!(text.contains("#09080706"), "{text}");
        assert_eq!(serde_json::from_str::<Taskbar>(&text).unwrap(), bar);
        assert_eq!(serde_json::from_str::<Taskbar>("{}").unwrap(), Taskbar::default());
        let bad: Taskbar = serde_json::from_str(r##"{"desktop":{"style":"blur","color":"azul"}}"##).unwrap();
        assert_eq!((bad.scenes.desktop.style, bad.scenes.desktop.color), (BarStyle::Blur, BarColor::default()));
        let worse = r##"{"enabled":true,"desktop":{"style":"neon","color":"#112233"},"window":7,"maximized":{"enabled":true,"look":{"style":"opaque"}}}"##;
        let worse: Taskbar = serde_json::from_str(worse).unwrap();
        assert!(worse.enabled && !worse.scenes.window.enabled);
        assert_eq!((worse.scenes.desktop.style, worse.scenes.desktop.color.g), (BarStyle::Normal, 0x22), "só o campo errado muda");
        assert_eq!(worse.scenes.maximized.look.style, BarStyle::Opaque);
        let words = r#"{"enabled":true,"sync":"sim","desktop":{"style":"blur","color":5,"line":"não"},"start":{"enabled":1,"look":{"style":"clear"}}}"#;
        let words: Taskbar = serde_json::from_str(words).unwrap();
        assert!(words.enabled && words.sync && words.scenes.desktop.line && !words.scenes.start.enabled);
        assert_eq!((words.scenes.desktop.style, words.scenes.start.look.style), (BarStyle::Blur, BarStyle::Clear));
    }

    #[test]
    fn each_monitor_can_have_its_own_look_or_follow_the_others() {
        let mut bar = Taskbar::default();
        assert!(bar.sync, "nasce sincronizada");
        bar.on_mut("A").desktop.style = BarStyle::Opaque;
        assert_eq!([bar.on("A"), bar.on("B")].map(|s| s.desktop.style), [BarStyle::Opaque; 2], "sincronizada, muda em todos");
        assert!(bar.monitors.is_empty());
        bar.sync = false;
        assert_eq!([bar.on("A"), bar.on("B")].map(|s| s.desktop.style), [BarStyle::Opaque; 2], "sem a própria, vale a de todos");
        bar.on_mut("B").desktop.style = BarStyle::Blur;
        bar.on_mut("b").window.enabled = true;
        assert_eq!((bar.monitors.len(), bar.on("b").desktop.style, bar.on("A").desktop.style), (1, BarStyle::Blur, BarStyle::Opaque));
        assert_eq!(bar.in_use().count(), 2);
        bar.sync_from("B");
        assert_eq!([bar.on("A"), bar.on("B")].map(|s| s.desktop.style), [BarStyle::Blur; 2], "vale a do monitor escolhido");
        assert_eq!((bar.monitors.len(), bar.in_use().count()), (1, 1), "a de cada um fica guardada");
        bar.sync = false;
        assert_eq!(bar.on("B").desktop.style, BarStyle::Blur);
        bar.use_everywhere("B");
        assert_eq!([bar.on("A"), bar.on("B"), bar.on("C")].map(|s| s.desktop.style), [BarStyle::Blur; 3]);
        assert!(bar.monitors.is_empty() && bar.scenes.window.enabled);
    }

    #[test]
    fn a_look_survives_the_trip_in_a_message() {
        for style in BarStyle::ALL {
            for (peek_button, line, blur_radius) in [(true, false, 0), (false, true, 750), (true, true, 9)] {
                let look = BarLook { style, color: BarColor::new(0xF1, 2, 3, 0xF4), peek_button, line, blur_radius };
                let (wparam, lparam) = look.to_message(None);
                assert_eq!(BarLook::from_message(wparam, lparam), (look, 0));
                let (wparam, lparam) = look.to_message(Some("DELA222"));
                assert_eq!(BarLook::from_message(wparam, lparam), (look, monitor_key("dela222")));
            }
        }
    }

    #[test]
    fn the_blur_radius_takes_any_number_and_nothing_else() {
        let read = |text: &str| serde_json::from_str::<BarLook>(&format!(r#"{{"style":"blur","blur_radius":{text}}}"#)).unwrap().blur_radius;
        assert_eq!([read("12"), read("9.6"), read("-4"), read("9000"), read("\"muito\""), read("null")], [12, 10, 0, 750, 9, 9]);
        assert_eq!(serde_json::from_str::<BarLook>(r#"{"style":"blur"}"#).unwrap().blur_radius, 9);
    }

    #[test]
    fn windows_are_recognized_by_program_title_and_class() {
        let window = WindowFacts { program: "Chrome.exe".into(), title: "Vídeo Ação - Chrome".into(), class: "Chrome_WidgetWin_1".into() };
        let matches = |by, text: &str| WindowMatch::typed(by, text).is_some_and(|m| m.matches(&window));
        assert!(matches(WindowBy::Program, "chrome"));
        assert!(matches(WindowBy::Program, r"C:\Programas\CHROME.EXE"));
        assert!(!matches(WindowBy::Program, "chrom"));
        assert!(matches(WindowBy::Title, "AÇÃO"));
        assert!(!matches(WindowBy::Title, "firefox"));
        assert!(matches(WindowBy::Class, "chrome_widgetwin_1"));
        assert!(!matches(WindowBy::Class, "chrome"), "a classe é o nome inteiro");
        assert!(WindowMatch::typed(WindowBy::Title, "  ").is_none());
        assert!(!WindowMatch::default().matches(&window), "regra vazia não vale para tudo");
    }

    #[test]
    fn every_scene_reaches_its_own_look() {
        let mut bar = BarScenes::default();
        for (i, scene) in BarScene::ALL.into_iter().enumerate() {
            assert_eq!(BarScene::from_index(scene.index()), Some(scene));
            bar.look_mut(scene).color.r = i as u8 + 1;
        }
        for (i, scene) in BarScene::ALL.into_iter().enumerate() {
            assert_eq!(bar.look(scene).color.r, i as u8 + 1, "{scene:?}");
        }
        assert!(bar.is_on(BarScene::Desktop) && !bar.is_on(BarScene::Window));
        assert_eq!(BarScene::from_index(7), None);
    }
}
