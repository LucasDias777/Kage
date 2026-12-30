//! O `config.json` do Kage.

use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use kage_text::Language;
use serde::{Deserialize, Serialize};

use crate::Taskbar;
use crate::web::{self, Address};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaKind {
    #[default]
    Video,
    Image,
    Gif,
    /// Página da internet ou vídeo do YouTube (veja [`crate::web`]).
    Web,
}

pub fn kind_of(path: &Path) -> Option<MediaKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "mp4" | "m4v" | "mkv" | "webm" | "mov" | "avi" | "wmv" => Some(MediaKind::Video),
        "png" | "jpg" | "jpeg" | "bmp" | "webp" | "tif" | "tiff" | "jxr" => Some(MediaKind::Image),
        "gif" => Some(MediaKind::Gif),
        crate::web::SHORTCUT => Some(MediaKind::Web),
        _ => None,
    }
}

/// Extensões aceitas no seletor de arquivos.
pub const SUPPORTED_EXTENSIONS: &[&str] =
    &["mp4", "m4v", "mkv", "webm", "mov", "avi", "wmv", "png", "jpg", "jpeg", "bmp", "webp", "tif", "tiff", "gif"];

/// Ajustes de um wallpaper (o "Customizar"). Tudo em percentual: 100 = como o arquivo é.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// Velocidade do vídeo ou do GIF.
    pub speed: f32,
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self { speed: 100.0, brightness: 100.0, contrast: 100.0, saturation: 100.0 }
    }
}

impl Look {
    /// Cores sem ajuste: o vídeo vai direto do decodificador para a tela, sem passo extra.
    pub fn colors_untouched(&self) -> bool {
        self.brightness == 100.0 && self.contrast == 100.0 && self.saturation == 100.0
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wallpaper {
    pub id: String,
    pub title: String,
    pub path: PathBuf,
    /// O arquivo diz `image` para uma página: até a 0.1.9 o Kage não conhece `web`, e recusaria o arquivo
    /// inteiro. Ao ler, quem decide é a extensão.
    #[serde(serialize_with = "kind_for_older_versions")]
    pub kind: MediaKind,
    pub look: Look,
    /// Onde o arquivo estava antes de vir para a pasta do Kage; é para lá que ele volta.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<PathBuf>,
}

fn kind_for_older_versions<S: serde::Serializer>(kind: &MediaKind, to: S) -> Result<S::Ok, S::Error> {
    if *kind == MediaKind::Web { MediaKind::Image } else { *kind }.serialize(to)
}

/// Como os wallpapers se distribuem pelos monitores.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Arrangement {
    /// Cada monitor com o próprio wallpaper.
    #[default]
    PerScreen,
    /// Um wallpaper esticado por todos os monitores.
    Span,
    /// O mesmo wallpaper em todos.
    Duplicate,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    #[default]
    Fill,
    Fit,
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rule {
    Pause,
    Continue,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    #[default]
    PerScreen,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AppAction {
    Pause,
    Ignore,
    Release,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppRule {
    /// Executável, como "obs64.exe".
    pub exe: String,
    pub action: AppAction,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Performance {
    pub fullscreen: Rule,
    pub focus: Rule,
    pub battery: Rule,
    pub battery_saver: Rule,
    pub remote_desktop: Rule,
    pub scope: Scope,
    /// Segundos pausado até liberar o decodificador; `None` = nunca.
    pub release_after_secs: Option<u64>,
    /// Desbloqueado o computador, o wallpaper começa de novo em vez de seguir de onde parou.
    pub restart_after_lock: bool,
    pub apps: Vec<AppRule>,
}

impl Default for Performance {
    fn default() -> Self {
        Self {
            fullscreen: Rule::Pause,
            focus: Rule::Continue,
            battery: Rule::Pause,
            battery_saver: Rule::Pause,
            remote_desktop: Rule::Pause,
            scope: Scope::PerScreen,
            release_after_secs: Some(120),
            restart_after_lock: false,
            apps: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenAssignment {
    /// Identificação do monitor ([`crate::monitor_ids`]): o modelo da tela, como `DELA222`. Até a
    /// versão 0.1.3 era o nome do Windows (`\\.\DISPLAY1`), que muda numa troca de driver de vídeo;
    /// [`Config::adopt_monitor_ids`] converte.
    pub device: String,
    pub wallpaper: Option<String>,
}

/// Onde a skin fica.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkinAnchor {
    /// No X e Y escolhidos (como no Rainmeter).
    #[default]
    Free,
    /// Centralizada na horizontal num monitor, numa altura em percentual.
    Centered,
}

/// Camada da janela da skin (o `AlwaysOnTop` do Rainmeter, de -2 a 2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SkinLayer {
    /// Logo acima dos ícones da área de trabalho, e continua visível no Win+D.
    #[default]
    Desktop,
    /// Logo acima da área de trabalho.
    Bottom,
    /// Como uma janela comum.
    Normal,
    /// Acima das janelas.
    Top,
    /// Acima de tudo, reafirmado de tempos em tempos.
    Topmost,
}

impl SkinLayer {
    /// A partir do `AlwaysOnTop` do Rainmeter.ini.
    pub fn from_rainmeter(value: i32) -> Self {
        match value {
            -2 => Self::Desktop,
            -1 => Self::Bottom,
            1 => Self::Top,
            2 => Self::Topmost,
            _ => Self::Normal,
        }
    }
}

impl SkinHover {
    /// A partir do `OnHover` do Rainmeter.ini.
    pub fn from_rainmeter(value: i32) -> Self {
        match value {
            1 => Self::Hide,
            2 => Self::FadeIn,
            3 => Self::FadeOut,
            _ => Self::None,
        }
    }
}

/// O que a skin faz com o mouse em cima (o `OnHover` do Rainmeter).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkinHover {
    #[default]
    None,
    Hide,
    FadeIn,
    FadeOut,
}

/// Uma skin numa tela. A mesma skin pode estar em várias telas, cada uma com as próprias opções.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkinEntry {
    /// Identifica esta instância (a skin numa tela).
    pub id: String,
    /// `Mond\Clock`.
    pub config: String,
    /// Variante: um dos `.ini` da pasta.
    pub ini: PathBuf,
    /// Canto da skin na tela virtual (posição livre).
    pub x: f32,
    pub y: f32,
    pub active: bool,
    pub anchor: SkinAnchor,
    /// Monitor da skin, pela mesma identificação de [`ScreenAssignment::device`]; sem monitor, o principal.
    pub monitor: Option<String>,
    /// Altura do centro da skin, em percentual da altura do monitor (50 = centro).
    pub height_percent: f32,
    /// Opacidade de 1 a 255 (o `AlphaValue` do Rainmeter).
    pub alpha: u8,
    pub layer: SkinLayer,
    pub on_hover: SkinHover,
    pub click_through: bool,
    pub draggable: bool,
    pub keep_on_screen: bool,
    pub save_position: bool,
    pub snap_edges: bool,
    /// Tamanho em percentual (100 = o do arquivo da skin).
    pub scale: f32,
    /// Escolhas do usuário nesta skin (a cidade, a data, o texto da nota), pelo nome da variável.
    pub vars: BTreeMap<String, String>,
}

/// Limites do tamanho de uma skin, em percentual.
pub const SKIN_SCALE: (f32, f32) = (50.0, 250.0);

impl SkinEntry {
    /// Tamanho como fator (1,0 = 100%), sem os absurdos de um arquivo mexido à mão.
    pub fn scale_factor(&self) -> f32 {
        if self.scale.is_finite() { self.scale.clamp(SKIN_SCALE.0, SKIN_SCALE.1) / 100.0 } else { 1.0 }
    }

    /// Tamanho com que uma skin do Kage nasce numa tela: elas são desenhadas para 1440 linhas. Numa
    /// tela menor encolhem pouco, para a letra continuar legível.
    pub fn scale_for(screen_height: i32) -> f32 {
        ((screen_height as f32 / 1440.0 * 20.0).round() * 5.0).clamp(80.0, 200.0)
    }
}

impl Default for SkinEntry {
    fn default() -> Self {
        Self {
            id: String::new(),
            config: String::new(),
            ini: PathBuf::new(),
            x: 0.0,
            y: 0.0,
            active: false,
            anchor: SkinAnchor::Free,
            monitor: None,
            height_percent: 50.0,
            alpha: 255,
            layer: SkinLayer::Desktop,
            on_hover: SkinHover::None,
            click_through: false,
            draggable: true,
            keep_on_screen: true,
            save_position: true,
            snap_edges: true,
            scale: 100.0,
            vars: BTreeMap::new(),
        }
    }
}

/// Quantas skins podem ficar ligadas ao mesmo tempo, somando todas as telas.
pub const MAX_ACTIVE_SKINS: usize = 5;

/// A mesma skin em pacotes copiados para outra tela (`Mond` e `Mond2`) tem a mesma chave:
/// `mond\clock`. Os números no fim do nome do pacote saem.
pub fn skin_key(config: &str) -> String {
    let lower = config.to_lowercase().replace('/', "\\");
    match lower.split_once('\\') {
        Some((suite, rest)) => format!("{}\\{rest}", suite.trim_end_matches(|c: char| c.is_ascii_digit())),
        None => lower.trim_end_matches(|c: char| c.is_ascii_digit()).to_string(),
    }
}

/// Id novo para uma skin posta numa tela.
pub fn new_skin_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let mut hasher = DefaultHasher::new();
    std::time::SystemTime::now().hash(&mut hasher);
    COUNTER.fetch_add(1, Ordering::Relaxed).hash(&mut hasher);
    std::process::id().hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Tema da janela.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    /// Segue o modo claro ou escuro do Windows.
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Skins {
    pub enabled: bool,
    pub items: Vec<SkinEntry>,
    /// Chaves (`skin_key`) das skins marcadas como favoritas.
    pub favorites: Vec<String>,
    /// Chaves das skins tiradas da lista do Kage. Os arquivos continuam na pasta da skin.
    pub hidden: Vec<String>,
}

/// Carrossel: os wallpapers da tela trocam sozinhos de tempos em tempos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Carousel {
    pub enabled: bool,
    /// Tempo de cada wallpaper na tela, em segundos.
    pub every_secs: u64,
    /// Sorteia o próximo, sem repetir nenhum até todos passarem. Senão, segue a ordem da biblioteca.
    pub shuffle: bool,
    /// Só os de `chosen` entram. Sem nenhum escolhido, passam todos.
    pub only_chosen: bool,
    pub chosen: Vec<String>,
    /// Quando foi a última troca (segundos desde 1970): o tempo continua contando depois de reiniciar.
    pub changed_at: u64,
    /// Os que já passaram nesta volta do sorteio.
    pub seen: Vec<String>,
}

impl Default for Carousel {
    fn default() -> Self {
        Self {
            enabled: false,
            every_secs: 10 * 60,
            shuffle: false,
            only_chosen: false,
            chosen: Vec::new(),
            changed_at: 0,
            seen: Vec::new(),
        }
    }
}

/// Segundos desde 1970, para o [`Carousel::changed_at`].
pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Nome apresentável para um arquivo baixado: sem o endereço do site e sem os traços no lugar dos
/// espaços. `hiccup-and-toothless-motionbgs-com` vira `Hiccup and toothless`. Um nome que já tem
/// espaços foi escrito por alguém e fica como está.
pub fn tidy_title(stem: &str) -> String {
    if stem.contains(' ') || !stem.contains(['-', '_']) {
        return stem.to_string();
    }
    let mut words: Vec<&str> = stem.split(['-', '_', '.']).filter(|w| !w.is_empty()).collect();
    const SITES: [&str; 5] = ["motionbgs", "moewalls", "mylivewallpapers", "wallpaperwaifu", "desktophut"];
    if words.last().is_some_and(|w| w.eq_ignore_ascii_case("com")) {
        words.pop();
    }
    if words.len() > 1 && words.last().is_some_and(|w| SITES.iter().any(|s| w.eq_ignore_ascii_case(s))) {
        words.pop();
    }
    let text = words.join(" ");
    let mut letters = text.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().chain(letters).collect(),
        None => stem.to_string(),
    }
}

/// O nome de uma página na biblioteca enquanto o título dela não chega: o site, ou o código do vídeo.
pub fn address_name(address: &Address) -> String {
    match address {
        Address::Youtube { id, .. } => format!("YouTube {id}"),
        Address::Page(url) => {
            let site = url.split("://").nth(1).unwrap_or(url).split(['/', '?', '#']).next().unwrap_or_default();
            site.strip_prefix("www.").unwrap_or(site).to_string()
        }
    }
}

/// Título maior que isto é cortado: há site que põe um parágrafo inteiro nele.
const LONGEST_TITLE: usize = 120;

/// O título que a página se dá, pronto para a biblioteca: numa linha só e, nos vídeos, sem o nome do
/// YouTube no fim. Vazio, vale o nome do endereço.
pub fn page_title(text: &str, address: &Address) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = match address {
        Address::Youtube { .. } if line == "YouTube" => "",
        // Só o que o site acrescenta: o título do vídeo também pode terminar em "YouTube".
        Address::Youtube { .. } => line.strip_suffix("- YouTube").map_or(line.as_str(), str::trim_end),
        Address::Page(_) => &line,
    };
    if title.is_empty() { address_name(address) } else { title.chars().take(LONGEST_TITLE).collect() }
}

/// Sorteio que basta para wallpapers, sem depender de crate (xorshift64).
struct Dice(u64);

impl Dice {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit.max(1) as u64) as usize
    }
}

/// Fundo da janela do Kage (diálogo "Tema").
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Backdrop {
    /// Cor lisa do tema.
    #[default]
    Default,
    /// O wallpaper que está na tela, desfocado.
    Dynamic,
    /// Uma imagem escolhida.
    Image(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    pub start_with_windows: bool,
    pub theme: ThemeChoice,
    /// Idioma da janela, da bandeja e das skins.
    pub language: Language,
    /// Com mais de um monitor, perguntar onde colocar o wallpaper clicado.
    pub ask_monitor: bool,
    pub backdrop: Backdrop,
    /// Imagens de fundo que o usuário já abriu, para escolher de novo.
    pub backdrops: Vec<PathBuf>,
    /// Som dos wallpapers, de 0 (mudo) a 100.
    pub volume: u8,
    /// Uma imagem do wallpaper como papel de parede do Windows: é o que aparece com o Kage fechado.
    pub desktop_picture: bool,
    /// Ícone na bandeja do sistema (o motor continua rodando sem ele).
    pub tray_icon: bool,
    /// Procurar versão nova no GitHub (janela ao abrir, motor de tempos em tempos).
    pub check_updates: bool,
    /// Abrir a janela no meio da tela, com o tamanho que ela tinha, em vez de onde ficou.
    pub center_window: bool,
    /// Última versão que a janela já abriu: a primeira abertura de uma mais nova conta que atualizou.
    pub seen_version: String,
    pub update_later: UpdateLater,
}

/// O wallpaper como protetor de tela.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScreenSaver {
    /// Segundos sem mexer no computador até começar; `None` = desligado.
    pub after_secs: Option<u64>,
    /// Ao voltar, o Windows pede a senha.
    pub lock_on_return: bool,
    /// A tela escurece aos poucos antes de começar.
    pub fade: bool,
}

impl Default for ScreenSaver {
    fn default() -> Self {
        Self { after_secs: None, lock_on_return: false, fade: true }
    }
}

/// "Depois" no aviso de versão nova.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateLater {
    pub version: String,
    /// Segundos desde 1970: até quando essa versão fica sem aviso.
    pub until: u64,
}

/// Quanto o "Depois" segura o aviso.
const LATER: u64 = 3 * 24 * 60 * 60;

impl General {
    /// Pode avisar que saiu a `version`: ninguém pediu para deixar para depois, ou o prazo passou.
    pub fn may_announce(&self, version: &str, now: u64) -> bool {
        self.update_later.version != version || now >= self.update_later.until
    }

    pub fn announce_later(&mut self, version: &str, now: u64) {
        self.update_later = UpdateLater { version: version.to_string(), until: now + LATER };
    }
}

impl Default for General {
    fn default() -> Self {
        Self {
            start_with_windows: false,
            language: Language::default(),
            theme: ThemeChoice::System,
            ask_monitor: true,
            backdrop: Backdrop::Default,
            backdrops: Vec::new(),
            volume: 0,
            desktop_picture: false,
            tray_icon: true,
            check_updates: true,
            center_window: false,
            seen_version: String::new(),
            update_later: UpdateLater::default(),
        }
    }
}

/// Como a janela do Kage ficou por último.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowPlace {
    /// Canto da janela, em pixels da tela.
    pub x: i32,
    pub y: i32,
    /// Tamanho sem a escala do Windows, para valer igual em monitores com escalas diferentes.
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

/// Barra da esquerda (biblioteca e skins): aberta ou só com os ícones, e a largura dela aberta.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SideMenu {
    pub closed: bool,
    pub width: f32,
}

impl Default for SideMenu {
    fn default() -> Self {
        Self { closed: false, width: 248.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub library: Vec<Wallpaper>,
    pub arrangement: Arrangement,
    pub fit: Fit,
    /// Wallpaper de cada monitor (disposição Tela).
    pub screens: Vec<ScreenAssignment>,
    /// Wallpaper das disposições Span e Duplicar.
    pub shared: Option<String>,
    pub performance: Performance,
    pub skins: Skins,
    pub carousel: Carousel,
    pub taskbar: Taskbar,
    /// A parte da barra no arquivo não era do formato certo, e virou o padrão.
    #[serde(skip)]
    pub taskbar_is_broken: bool,
    pub screen_saver: ScreenSaver,
    pub general: General,
    /// Tamanho e posição da janela; sem isso, ela abre no tamanho original.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window: Option<WindowPlace>,
    pub side_menu: SideMenu,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            library: Vec::new(),
            arrangement: Arrangement::PerScreen,
            fit: Fit::Fill,
            screens: Vec::new(),
            shared: None,
            performance: Performance::default(),
            skins: Skins::default(),
            carousel: Carousel::default(),
            taskbar: Taskbar::default(),
            taskbar_is_broken: false,
            screen_saver: ScreenSaver::default(),
            general: General::default(),
            window: None,
            side_menu: SideMenu::default(),
        }
    }
}

impl Config {
    /// Lê o arquivo; sem arquivo, a configuração padrão.
    pub fn load_from(path: &Path) -> Result<Self, String> {
        let mut config: Self = match std::fs::read_to_string(path) {
            // Editores do Windows (e o PowerShell 5) gravam UTF-8 com BOM: o serde não aceita.
            Ok(text) => Self::parse(text.strip_prefix('\u{feff}').unwrap_or(&text))
                .map_err(|e| format!("config.json inválido: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(format!("não abriu {}: {e}", path.display())),
        };
        config.ensure_skin_ids();
        Ok(config)
    }

    /// Um deslize na parte da barra de tarefas não pode custar a biblioteca e as skins: ela é lida à parte.
    fn parse(text: &str) -> serde_json::Result<Self> {
        let mut whole: serde_json::Value = serde_json::from_str(text)?;
        let bar = whole.as_object_mut().and_then(|parts| parts.remove("taskbar"));
        // Um wallpaper de um tipo que esta versão não conhece fica de fora sozinho, sem levar os outros.
        if let Some(library) = whole.get_mut("library").and_then(|l| l.as_array_mut()) {
            library.retain(|w| Wallpaper::deserialize(w).is_ok());
        }
        let mut config: Self = serde_json::from_value(whole)?;
        for w in config.library.iter_mut().filter(|w| kind_of(&w.path) == Some(MediaKind::Web)) {
            w.kind = MediaKind::Web;
        }
        if let Some(bar) = bar {
            match serde_json::from_value(bar) {
                Ok(bar) => config.taskbar = bar,
                Err(_) => config.taskbar_is_broken = true,
            }
        }
        Ok(config)
    }

    /// Lê do disco, muda e grava de volta. É como o motor guarda o que o usuário fez direto
    /// na skin (arrastar, menu do clique direito) sem apagar o que a janela gravou.
    pub fn edit_file(path: &Path, change: impl FnOnce(&mut Self)) -> Result<(), String> {
        let mut config = Self::load_from(path)?;
        change(&mut config);
        config.save_to(path)
    }

    /// Skins de arquivos antigos, sem id: o id sai do nome, do `.ini` e da ordem, igual em
    /// quem ler o arquivo (janela e motor), até a janela gravar de novo.
    pub fn ensure_skin_ids(&mut self) {
        for (index, entry) in self.skins.items.iter_mut().enumerate() {
            if entry.id.is_empty() {
                let mut hasher = DefaultHasher::new();
                entry.config.to_lowercase().hash(&mut hasher);
                entry.ini.to_string_lossy().to_lowercase().hash(&mut hasher);
                index.hash(&mut hasher);
                entry.id = format!("{:016x}", hasher.finish());
            }
        }
    }

    pub fn skin(&self, id: &str) -> Option<&SkinEntry> {
        self.skins.items.iter().find(|e| e.id == id)
    }

    pub fn skin_mut(&mut self, id: &str) -> Option<&mut SkinEntry> {
        self.skins.items.iter_mut().find(|e| e.id == id)
    }

    pub fn is_favorite(&self, key: &str) -> bool {
        self.skins.favorites.iter().any(|f| f == key)
    }

    pub fn set_favorite(&mut self, key: &str, favorite: bool) {
        self.skins.favorites.retain(|f| f != key);
        if favorite {
            self.skins.favorites.push(key.to_string());
        }
    }

    pub fn is_hidden(&self, key: &str) -> bool {
        self.skins.hidden.iter().any(|h| h == key)
    }

    /// Tira a skin da lista do Kage (e de todas as telas) ou devolve à lista.
    pub fn set_hidden(&mut self, key: &str, hidden: bool) {
        self.skins.hidden.retain(|h| h != key);
        if hidden {
            self.skins.hidden.push(key.to_string());
            for e in self.skins.items.iter_mut().filter(|e| skin_key(&e.config) == key) {
                e.active = false;
            }
        }
    }

    pub fn load() -> Self {
        Self::load_from(&crate::config_path()).unwrap_or_default()
    }

    /// Grava num arquivo temporário e troca de nome: o motor nunca lê um arquivo pela metade.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let temp = path.with_extension("json.tmp");
        std::fs::write(&temp, text).map_err(|e| e.to_string())?;
        std::fs::rename(&temp, path).map_err(|e| e.to_string())
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(&crate::config_path())
    }

    pub fn wallpaper(&self, id: &str) -> Option<&Wallpaper> {
        self.library.iter().find(|w| w.id == id)
    }

    /// Acrescenta um arquivo à biblioteca. Se já estiver lá, devolve o existente. Confere também
    /// o caminho: um arquivo que mudou de pasta guarda o id antigo (e o monitor onde estava).
    pub fn add_file(&mut self, path: &Path) -> Option<&Wallpaper> {
        let kind = kind_of(path)?;
        let id = wallpaper_id(path);
        let same_path = |w: &Wallpaper| w.path.to_string_lossy().eq_ignore_ascii_case(&path.to_string_lossy());
        if let Some(existing) = self.library.iter().position(|w| w.id == id || same_path(w)) {
            return self.library.get(existing);
        }
        // O nome do atalho de uma página é só do arquivo: quem ela é está no endereço.
        let address = if kind == MediaKind::Web { web::read_shortcut(path) } else { None };
        self.library.push(Wallpaper {
            title: match address {
                Some(address) => address_name(&address),
                None => path.file_stem().map(|s| tidy_title(&s.to_string_lossy())).unwrap_or_default(),
            },
            path: path.to_path_buf(),
            kind,
            look: Look::default(),
            origin: None,
            id: id.clone(),
        });
        self.wallpaper(&id)
    }

    /// Acrescenta um arquivo que acabou de vir de `origin` para a pasta do Kage. O nome dele na
    /// biblioteca é o de antes, mesmo que na pasta do Kage tenha ganhado um número.
    pub fn add_moved(&mut self, path: &Path, origin: &Path) {
        let Some(id) = self.add_file(path).map(|w| w.id.clone()) else { return };
        if let Some(w) = self.library.iter_mut().find(|w| w.id == id) {
            w.origin = Some(origin.to_path_buf());
            w.title = origin.file_stem().map(|s| tidy_title(&s.to_string_lossy())).unwrap_or_default();
        }
    }

    /// Tira da biblioteca e de qualquer monitor que o use.
    pub fn remove(&mut self, id: &str) {
        self.library.retain(|w| w.id != id);
        self.carousel.chosen.retain(|c| c != id);
        self.carousel.seen.retain(|c| c != id);
        self.take_off_screens(id);
    }

    /// Tira só da tela, em todos os monitores. Verdadeiro se ele estava em algum.
    pub fn take_off_screens(&mut self, id: &str) -> bool {
        let mut was_on_screen = false;
        for s in &mut self.screens {
            if s.wallpaper.as_deref() == Some(id) {
                s.wallpaper = None;
                was_on_screen = true;
            }
        }
        if self.shared.as_deref() == Some(id) {
            self.shared = None;
            was_on_screen = true;
        }
        was_on_screen
    }

    pub fn screen_wallpaper(&self, device: &str) -> Option<&str> {
        self.screens.iter().find(|s| s.device.eq_ignore_ascii_case(device))?.wallpaper.as_deref()
    }

    /// Passa o que foi gravado pelo nome do Windows (`\\.\DISPLAY1`) para a identificação estável
    /// do monitor, nos monitores conectados agora: `pairs` traz (nome do Windows, identificação).
    /// Se o monitor já tem escolha pela identificação, ela vale e a antiga sai. Devolve se mudou.
    pub fn adopt_monitor_ids(&mut self, pairs: &[(String, String)]) -> bool {
        let mut changed = false;
        for (name, id) in pairs {
            if name.eq_ignore_ascii_case(id) {
                continue;
            }
            if let Some(at) = self.screens.iter().position(|s| s.device.eq_ignore_ascii_case(name)) {
                if self.screens.iter().any(|s| s.device.eq_ignore_ascii_case(id)) {
                    self.screens.remove(at);
                } else {
                    self.screens[at].device = id.clone();
                }
                changed = true;
            }
            for entry in &mut self.skins.items {
                if entry.monitor.as_deref().is_some_and(|m| m.eq_ignore_ascii_case(name)) {
                    entry.monitor = Some(id.clone());
                    changed = true;
                }
            }
            if let Some(own) = self.taskbar.monitors.remove(name) {
                self.taskbar.monitors.entry(id.clone()).or_insert(own);
                changed = true;
            }
        }
        changed
    }

    /// Põe o wallpaper num monitor (disposição Tela).
    pub fn assign(&mut self, device: &str, id: Option<&str>) {
        let id = id.map(str::to_string);
        match self.screens.iter_mut().find(|s| s.device.eq_ignore_ascii_case(device)) {
            Some(s) => s.wallpaper = id,
            None => self.screens.push(ScreenAssignment { device: device.to_string(), wallpaper: id }),
        }
    }

    /// Coloca o wallpaper só em um monitor. Vindo de Span ou Duplicar, os outros monitores
    /// ficam com o que já mostravam.
    pub fn put_on_screen(&mut self, devices: &[String], device: &str, id: &str) {
        if self.arrangement != Arrangement::PerScreen {
            if let Some(shared) = self.shared.clone() {
                for d in devices {
                    self.assign(d, Some(&shared));
                }
            }
            self.arrangement = Arrangement::PerScreen;
        }
        self.assign(device, Some(id));
    }

    /// Fecha todos os wallpapers (volta o papel de parede normal do Windows).
    pub fn clear_wallpapers(&mut self) {
        self.screens.iter_mut().for_each(|s| s.wallpaper = None);
        self.shared = None;
    }

    /// O wallpaper na tela agora: o de Span e Duplicar, ou o do primeiro monitor que tem um.
    pub fn current_wallpaper(&self) -> Option<&str> {
        let id = match self.arrangement {
            Arrangement::PerScreen => self.screens.iter().find_map(|s| s.wallpaper.as_deref()),
            _ => self.shared.as_deref(),
        }?;
        self.wallpaper(id).map(|w| w.id.as_str())
    }

    /// "Alterar wallpaper" da bandeja: um wallpaper sorteado da biblioteca em cada monitor
    /// (disposição Tela) ou no de Span e Duplicar, diferente do que estava quando dá. Na disposição
    /// Tela vale a regra do carrossel: monitores iguais continuam iguais, e diferentes, diferentes.
    /// `seed` vem do relógio. Sem nada na biblioteca, não muda nada e devolve falso.
    pub fn random_wallpapers(&mut self, devices: &[String], seed: u64) -> bool {
        if self.library.is_empty() {
            return false;
        }
        let pool = self.library.iter().map(|w| w.id.clone()).collect();
        let mut draw = Draw::new(pool, true, Vec::new(), seed);
        match self.arrangement {
            Arrangement::PerScreen => {
                let empty: Vec<&String> = devices.iter().filter(|d| self.screen_wallpaper(d).is_none()).collect();
                self.change_screens(devices, &mut draw);
                for device in empty {
                    self.assign(device, Some(&draw.next(None)));
                }
            }
            _ => self.shared = Some(draw.next(self.shared.as_deref())),
        }
        true
    }

    /// Os wallpapers do carrossel, na ordem da biblioteca.
    pub fn carousel_pool(&self) -> Vec<&Wallpaper> {
        let c = &self.carousel;
        let chosen: Vec<&Wallpaper> =
            self.library.iter().filter(|w| c.only_chosen && c.chosen.contains(&w.id)).collect();
        if chosen.is_empty() { self.library.iter().collect() } else { chosen }
    }

    /// Troca os wallpapers da tela pelos próximos do carrossel e marca a hora. Na disposição Tela,
    /// monitores com o mesmo wallpaper trocam juntos e os diferentes continuam diferentes; um
    /// monitor sem wallpaper continua sem, a não ser que nenhum tenha. `usable` deixa de fora os que
    /// não dá para abrir (arquivo que sumiu). Falso quando não há outro para pôr no lugar.
    pub fn next_in_carousel(&mut self, devices: &[String], seed: u64, now: u64, usable: impl Fn(&Wallpaper) -> bool) -> bool {
        self.carousel.changed_at = now;
        let Some(mut draw) = self.carousel_draw(seed, usable) else { return false };
        let before = (self.screens.clone(), self.shared.clone());
        match self.arrangement {
            Arrangement::PerScreen => {
                let on_screen: Vec<&str> = devices.iter().filter_map(|d| self.screen_wallpaper(d)).collect();
                if on_screen.is_empty() {
                    for device in devices {
                        self.assign(device, Some(&draw.next(None)));
                    }
                } else if draw.pool.len() == 1 && on_screen.iter().any(|w| *w != on_screen[0]) {
                    // Um só para monitores diferentes: iria para todos, e daí em diante trocariam juntos.
                    return false;
                } else {
                    self.change_screens(devices, &mut draw);
                }
            }
            _ => self.shared = Some(draw.next(self.shared.as_deref())),
        }
        self.carousel.seen = draw.seen;
        before != (self.screens.clone(), self.shared.clone())
    }

    /// Dá a cada monitor, menos o `keep`, um wallpaper do carrossel diferente dos outros. É o "um em
    /// cada monitor" escolhido com o carrossel ligado e todos iguais: iguais, trocariam juntos.
    pub fn separate_screens(&mut self, devices: &[String], keep: &str, seed: u64, usable: impl Fn(&Wallpaper) -> bool) {
        let Some(mut draw) = self.carousel_draw(seed, usable) else { return };
        draw.taken.extend(self.screen_wallpaper(keep).map(str::to_string));
        for device in devices.iter().filter(|d| !d.eq_ignore_ascii_case(keep)) {
            let id = draw.next(self.screen_wallpaper(device));
            self.assign(device, Some(&id));
        }
        self.carousel.seen = draw.seen;
    }

    /// O sorteio com os wallpapers do carrossel; `None` sem nenhum que abra.
    fn carousel_draw(&self, seed: u64, usable: impl Fn(&Wallpaper) -> bool) -> Option<Draw> {
        let pool: Vec<String> = self.carousel_pool().into_iter().filter(|w| usable(w)).map(|w| w.id.clone()).collect();
        (!pool.is_empty()).then(|| Draw::new(pool, self.carousel.shuffle, self.carousel.seen.clone(), seed))
    }

    /// Troca o wallpaper dos monitores conectados (`devices`) que têm um. A troca é por wallpaper e
    /// não por monitor: quem mostra o mesmo recebe o mesmo, até o monitor que está desligado agora.
    fn change_screens(&mut self, devices: &[String], draw: &mut Draw) {
        let mut changes: Vec<(String, String)> = Vec::new();
        for current in devices.iter().filter_map(|d| self.screen_wallpaper(d)) {
            if !changes.iter().any(|(from, _)| from == current) {
                changes.push((current.to_string(), draw.next(Some(current))));
            }
        }
        for screen in &mut self.screens {
            let Some(id) = &screen.wallpaper else { continue };
            if let Some((_, to)) = changes.iter().find(|(from, _)| from == id) {
                screen.wallpaper = Some(to.clone());
            } else if let Some((from, _)) = changes.iter().find(|(_, to)| to == id) {
                // Monitor desligado, com o wallpaper que acabou de ir para outro: fica com o que esse
                // outro largou. Iguais por acaso, os dois passariam a trocar juntos.
                screen.wallpaper = Some(from.clone());
            }
        }
    }
}

/// Um passo da demonstração do carrossel: quem está na tela e quem já passou nesta volta.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ExampleTurn {
    pub at: usize,
    pub passed: Vec<bool>,
}

/// O carrossel com `count` wallpapers, pela regra de verdade: três voltas, que recomeçam sem repetir o último.
pub fn carousel_example(count: usize, shuffle: bool) -> Vec<ExampleTurn> {
    let pool: Vec<String> = (0..count).map(|i| i.to_string()).collect();
    if pool.is_empty() {
        return Vec::new();
    }
    let walk = |seed: u64| {
        let (mut turns, mut seen, mut current) = (Vec::new(), Vec::new(), None::<String>);
        for step in 0..count as u64 * 3 {
            let mut draw = Draw::new(pool.clone(), shuffle, std::mem::take(&mut seen), seed.wrapping_add(step).wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let next = draw.next(current.as_deref());
            let at = pool.iter().position(|id| *id == next).unwrap_or(0);
            seen = draw.seen;
            let passed = (0..count).map(|i| i != at && if shuffle { seen.contains(&pool[i]) } else { i < at }).collect();
            turns.push(ExampleTurn { at, passed });
            current = Some(next);
        }
        turns
    };
    // Um sorteio pode sair quase em ordem: fica o primeiro que mostra a diferença logo na primeira volta.
    let clear = |turns: &[ExampleTurn]| {
        let steps = turns[..count].windows(2).filter(|w| w[1].at == w[0].at + 1).count();
        turns[0].at != 0 && steps == 0 && turns[0].at != turns[turns.len() - 1].at
    };
    if !shuffle {
        return walk(0);
    }
    (1..500).map(walk).find(|turns| clear(turns)).unwrap_or_else(|| walk(1))
}

/// Escolhe os próximos wallpapers numa troca, sem dar o mesmo duas vezes quando dá.
struct Draw {
    pool: Vec<String>,
    shuffle: bool,
    /// Os que já passaram nesta volta do sorteio.
    seen: Vec<String>,
    /// Os que já saíram nesta troca.
    taken: Vec<String>,
    dice: Dice,
}

impl Draw {
    /// `pool` não pode estar vazia.
    fn new(pool: Vec<String>, shuffle: bool, mut seen: Vec<String>, seed: u64) -> Self {
        seen.retain(|id| pool.contains(id));
        Self { pool, shuffle, seen, taken: Vec::new(), dice: Dice::new(seed) }
    }

    /// O que entra no lugar de `current`. Sem opção melhor (só um wallpaper, ou mais monitores que
    /// wallpapers), repete.
    fn next(&mut self, current: Option<&str>) -> String {
        let Self { pool, shuffle, seen, taken, dice } = self;
        let fresh = |id: &String| Some(id.as_str()) != current && !taken.contains(id);
        let at = current.and_then(|c| pool.iter().position(|p| p == c));
        let chosen = if *shuffle {
            if let Some(c) = current
                && at.is_some()
                && !seen.iter().any(|s| s == c)
            {
                seen.push(c.to_string());
            }
            let mut left: Vec<&String> = pool.iter().filter(|id| fresh(id) && !seen.contains(id)).collect();
            if left.is_empty() {
                // Todos já passaram: começa outra volta.
                seen.clear();
                left = pool.iter().filter(|id| fresh(id)).collect();
            }
            if left.is_empty() { None } else { Some(left[dice.below(left.len())].clone()) }
        } else {
            let start = at.map_or(0, |i| i + 1);
            (0..pool.len()).map(|step| &pool[(start + step) % pool.len()]).find(|id| fresh(id)).cloned()
        };
        let id = chosen.unwrap_or_else(|| current.map_or_else(|| pool[0].clone(), str::to_string));
        taken.push(id.clone());
        if *shuffle && !seen.contains(&id) {
            seen.push(id.clone());
        }
        id
    }
}

/// Identificador estável a partir do caminho (o mesmo arquivo não entra duas vezes).
pub fn wallpaper_id(path: &Path) -> String {
    let mut hasher = DefaultHasher::new();
    path.to_string_lossy().to_lowercase().hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_config_from_before_starts_muted_and_without_a_screen_saver() {
        let old: Config = serde_json::from_str(r#"{"version":1,"general":{"tray_icon":true},"performance":{"focus":"pause"}}"#).unwrap();
        assert_eq!((old.general.volume, old.general.desktop_picture, old.performance.restart_after_lock), (0, false, false));
        assert_eq!(old.screen_saver, ScreenSaver { after_secs: None, lock_on_return: false, fade: true });
        let mut new = old.clone();
        (new.general.volume, new.screen_saver.after_secs) = (40, Some(300));
        let back: Config = serde_json::from_str(&serde_json::to_string(&new).unwrap()).unwrap();
        assert_eq!(back, new);
    }

    #[test]
    fn side_menu_starts_open_and_is_remembered() {
        let old: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(old.side_menu, SideMenu { closed: false, width: 248.0 }, "config de antes da barra que recolhe");
        let kept = Config { side_menu: SideMenu { closed: true, width: 320.0 }, ..Default::default() };
        let read: Config = serde_json::from_str(&serde_json::to_string(&kept).unwrap()).unwrap();
        assert_eq!(read.side_menu, kept.side_menu);
    }

    #[test]
    fn later_holds_the_notice_of_that_version_only_for_some_days() {
        let mut general = General::default();
        assert!(general.may_announce("0.2.0", 1_000));
        general.announce_later("0.2.0", 1_000);
        assert!(!general.may_announce("0.2.0", 1_000 + LATER - 1));
        assert!(general.may_announce("0.2.0", 1_000 + LATER), "o prazo passou");
        assert!(general.may_announce("0.3.0", 1_001), "saiu outra versão");
    }

    fn with_library(names: &[&str]) -> (Config, Vec<String>) {
        let mut cfg = Config::default();
        let ids = names.iter().map(|n| cfg.add_file(Path::new(&format!("C:/w/{n}.mp4"))).unwrap().id.clone()).collect();
        (cfg, ids)
    }

    #[test]
    fn carousel_walks_the_library_and_monitors_never_match() {
        let (mut cfg, ids) = with_library(&["a", "b", "c", "d"]);
        let devices = ["A".to_string(), "B".to_string()];
        assert!(cfg.next_in_carousel(&devices, 1, 100, |_| true), "sem nada na tela, começa");
        assert_eq!(cfg.carousel.changed_at, 100);
        let on = |cfg: &Config| devices.iter().map(|d| ids.iter().position(|i| Some(i.as_str()) == cfg.screen_wallpaper(d)).unwrap()).collect::<Vec<_>>();
        assert_eq!(on(&cfg), [0, 1]);
        let mut passed = std::collections::HashSet::new();
        for _ in 0..4 {
            cfg.next_in_carousel(&devices, 1, 0, |_| true);
            let now = on(&cfg);
            assert_ne!(now[0], now[1], "dois monitores com o mesmo wallpaper");
            passed.extend(now);
        }
        assert_eq!(passed.len(), 4, "todos passam");
        // Monitor deixado sem wallpaper continua sem.
        cfg.assign("B", None);
        cfg.next_in_carousel(&devices, 1, 0, |_| true);
        assert_eq!(cfg.screen_wallpaper("B"), None);
    }

    /// O que cada tela mostra, pela posição na biblioteca.
    fn shown(cfg: &Config, ids: &[String], devices: &[String]) -> Vec<Option<usize>> {
        devices.iter().map(|d| cfg.screen_wallpaper(d).map(|w| ids.iter().position(|i| i == w).unwrap())).collect()
    }

    fn reopen(cfg: &Config) -> Config {
        serde_json::from_str(&serde_json::to_string(cfg).unwrap()).unwrap()
    }

    #[test]
    fn carousel_keeps_equal_screens_equal_and_different_ones_different() {
        let devices = ["A".to_string(), "B".to_string()];
        for shuffle in [false, true] {
            for equal in [true, false] {
                let (mut cfg, ids) = with_library(&["a", "b", "c", "d", "e"]);
                cfg.carousel.shuffle = shuffle;
                cfg.assign("A", Some(&ids[0]));
                cfg.assign("B", Some(&ids[if equal { 0 } else { 1 }]));
                for step in 0..200u64 {
                    // O computador reinicia a cada troca.
                    cfg = reopen(&cfg);
                    let before = shown(&cfg, &ids, &devices);
                    // De vez em quando só um dos monitores está ligado na hora da troca.
                    let on = match step % 4 {
                        1 => &devices[..1],
                        3 => &devices[1..],
                        _ => &devices[..],
                    };
                    assert!(cfg.next_in_carousel(on, step * 31 + 7, step, |_| true));
                    let now = shown(&cfg, &ids, &devices);
                    assert_eq!(now[0] == now[1], equal, "sorteio {shuffle}, troca {step}: {before:?} -> {now:?}");
                    assert!(on.iter().all(|d| { let i = (d == "B") as usize; now[i] != before[i] }), "quem está ligado troca");
                    assert_eq!(cfg.arrangement, Arrangement::PerScreen, "o modo não muda sozinho");
                }
            }
        }
    }

    #[test]
    fn carousel_with_three_screens_moves_the_equal_pair_together() {
        let (mut cfg, ids) = with_library(&["a", "b", "c", "d"]);
        let devices = ["A".to_string(), "B".to_string(), "C".to_string()];
        for (d, i) in [("A", 0), ("B", 2), ("C", 0)] {
            cfg.assign(d, Some(&ids[i]));
        }
        for _ in 0..12 {
            cfg.next_in_carousel(&devices, 1, 0, |_| true);
            let now = shown(&cfg, &ids, &devices);
            assert!(now[0] == now[2] && now[0] != now[1], "{now:?}");
        }
    }

    #[test]
    fn a_single_chosen_wallpaper_does_not_join_different_screens() {
        let (mut cfg, ids) = with_library(&["a", "b", "c"]);
        let devices = ["A".to_string(), "B".to_string()];
        cfg.assign("A", Some(&ids[0]));
        cfg.assign("B", Some(&ids[1]));
        cfg.carousel.only_chosen = true;
        cfg.carousel.chosen = vec![ids[1].clone()];
        assert!(!cfg.next_in_carousel(&devices, 1, 9, |_| true));
        assert_eq!((shown(&cfg, &ids, &devices), cfg.carousel.changed_at), (vec![Some(0), Some(1)], 9));
        // Iguais, os dois vão para o escolhido.
        cfg.assign("B", Some(&ids[0]));
        assert!(cfg.next_in_carousel(&devices, 1, 9, |_| true));
        assert_eq!(shown(&cfg, &ids, &devices), [Some(1), Some(1)]);
    }

    #[test]
    fn one_per_screen_with_the_carousel_on_separates_them_at_once() {
        let devices = ["A".to_string(), "B".to_string(), "C".to_string()];
        for shuffle in [false, true] {
            let (mut cfg, ids) = with_library(&["a", "b", "c", "d"]);
            cfg.carousel.shuffle = shuffle;
            devices.iter().for_each(|d| cfg.assign(d, Some(&ids[2])));
            cfg.separate_screens(&devices, "B", 5, |_| true);
            let now = shown(&cfg, &ids, &devices);
            assert_eq!(now[1], Some(2), "o monitor escolhido fica como estava");
            assert!(now[0] != now[1] && now[2] != now[1] && now[0] != now[2], "{now:?}");
        }
        // Com um wallpaper só, não há o que separar.
        let (mut cfg, ids) = with_library(&["a"]);
        devices.iter().for_each(|d| cfg.assign(d, Some(&ids[0])));
        cfg.separate_screens(&devices, "A", 5, |_| true);
        assert_eq!(shown(&cfg, &ids, &devices), [Some(0); 3]);
    }

    #[test]
    fn random_wallpaper_respects_equal_and_different_screens() {
        let (mut cfg, ids) = with_library(&["a", "b", "c"]);
        let devices = ["A".to_string(), "B".to_string()];
        for equal in [true, false] {
            cfg.assign("A", Some(&ids[0]));
            cfg.assign("B", Some(&ids[if equal { 0 } else { 1 }]));
            for seed in 1..60 {
                let before = shown(&cfg, &ids, &devices);
                cfg.random_wallpapers(&devices, seed);
                let now = shown(&cfg, &ids, &devices);
                assert_eq!(now[0] == now[1], equal, "{before:?} -> {now:?}");
                assert_ne!(now[0], before[0]);
            }
        }
        assert!(cfg.carousel.seen.is_empty(), "não mexe na volta do carrossel");
    }

    #[test]
    fn the_carousel_example_follows_the_real_rule() {
        let order = |count, shuffle| carousel_example(count, shuffle).iter().map(|t| t.at).collect::<Vec<_>>();
        assert_eq!(order(3, false), [0, 1, 2, 0, 1, 2, 0, 1, 2]);
        assert_eq!(carousel_example(3, false)[2].passed, [true, true, false]);
        for count in 1..=5 {
            let turns = carousel_example(count, true);
            assert_eq!(turns.len(), count * 3);
            for (step, turn) in turns.iter().enumerate() {
                // Em cada volta passam todos, sem repetir, e a volta nova começa do zero.
                assert_eq!(turn.passed.iter().filter(|p| **p).count(), step % count, "{count}: {turns:?}");
                assert!(!turn.passed[turn.at]);
                assert!(count == 1 || turn.at != turns[(step + 1) % turns.len()].at || count == 2, "{count}: {turns:?}");
            }
        }
        let five = order(5, true);
        assert!(five[0] != 0 && five[..5].windows(2).all(|w| w[1] != w[0] + 1), "{five:?}");
        assert!(carousel_example(0, true).is_empty());
    }

    #[test]
    fn carousel_shuffles_without_repeating_until_all_pass() {
        let (mut cfg, ids) = with_library(&["a", "b", "c", "d", "e"]);
        cfg.arrangement = Arrangement::Span;
        cfg.carousel.shuffle = true;
        cfg.shared = Some(ids[2].clone());
        for round in 0..20u64 {
            let mut passed = vec![cfg.shared.clone().unwrap()];
            let steps = if round == 0 { 4 } else { 5 };
            for step in 0..steps {
                let before = cfg.shared.clone();
                assert!(cfg.next_in_carousel(&[], round * 31 + step + 7, 0, |_| true));
                assert_ne!(cfg.shared, before, "nunca o mesmo duas vezes seguidas");
                passed.push(cfg.shared.clone().unwrap());
            }
            if round == 0 {
                passed.sort();
                passed.dedup();
                assert_eq!(passed.len(), 5, "a primeira volta passa por todos");
            }
        }
    }

    #[test]
    fn carousel_uses_only_the_chosen_and_skips_missing_files() {
        let (mut cfg, ids) = with_library(&["a", "b", "c", "d"]);
        cfg.arrangement = Arrangement::Duplicate;
        cfg.carousel.only_chosen = true;
        assert_eq!(cfg.carousel_pool().len(), 4, "sem nenhum escolhido, passam todos");
        cfg.carousel.chosen = vec![ids[3].clone(), ids[1].clone()];
        cfg.shared = Some(ids[0].clone());
        let mut order = Vec::new();
        for _ in 0..4 {
            cfg.next_in_carousel(&[], 1, 0, |_| true);
            order.push(cfg.shared.clone().unwrap());
        }
        assert_eq!(order, [&ids[1], &ids[3], &ids[1], &ids[3]].map(|i| i.clone()));
        // Um dos escolhidos sumiu do disco: não há outro para pôr no lugar.
        let gone = ids[1].clone();
        assert!(!cfg.next_in_carousel(&[], 1, 5, |w| w.id != gone));
        assert_eq!((cfg.shared.as_ref(), cfg.carousel.changed_at), (Some(&ids[3]), 5), "marca a hora para não insistir");
        cfg.remove(&ids[3]);
        assert_eq!(cfg.carousel.chosen, [ids[1].clone()]);
        assert!(!Config::default().next_in_carousel(&["A".into()], 1, 0, |_| true), "biblioteca vazia");
    }

    #[test]
    fn downloaded_names_become_titles() {
        for (stem, title) in [
            ("hiccup-and-toothless-motionbgs-com", "Hiccup and toothless"),
            ("lonely-angel-moewalls-com", "Lonely angel"),
            ("Chuva_na_janela", "Chuva na janela"),
            ("1764666864", "1764666864"),
            ("Meu vídeo - final_v2", "Meu vídeo - final_v2"),
            ("motionbgs-com", "Motionbgs"),
            ("---", "---"),
        ] {
            assert_eq!(tidy_title(stem), title);
        }
    }

    #[test]
    fn a_page_is_called_by_its_title_or_by_its_address() {
        let name = |text: &str, title: &str| page_title(title, &Address::parse(text).unwrap());
        assert_eq!(name("https://exemplo.com/fundo?cor=azul", "  Um\n fundo  azul "), "Um fundo azul");
        assert_eq!(name("https://www.exemplo.com:8080/fundo", ""), "exemplo.com:8080");
        assert_eq!(name("https://exemplo.com/", "Meu canal - YouTube"), "Meu canal - YouTube");
        assert_eq!(name("https://youtu.be/dQw4w9WgXcQ", "Chuva à noite - YouTube"), "Chuva à noite");
        assert_eq!(name("https://youtu.be/dQw4w9WgXcQ", "Como crescer no YouTube"), "Como crescer no YouTube");
        for empty in ["", " - YouTube", "YouTube"] {
            assert_eq!(name("https://youtu.be/dQw4w9WgXcQ", empty), "YouTube dQw4w9WgXcQ", "{empty:?}");
        }
        assert_eq!(name("exemplo.com", &"á".repeat(500)).chars().count(), LONGEST_TITLE);
    }

    #[test]
    fn a_shortcut_enters_the_library_named_by_its_address() {
        let dir = std::env::temp_dir().join(format!("kage-pagina-{}", std::process::id()));
        let file = web::write_shortcut(&dir, &Address::parse("https://www.exemplo.com/a-b_c").unwrap()).unwrap();
        let mut cfg = Config::default();
        let entered = cfg.add_file(&file).unwrap();
        assert_eq!((entered.kind, entered.title.as_str()), (MediaKind::Web, "exemplo.com"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_older_kage_still_reads_a_library_with_pages() {
        let mut cfg = Config::default();
        cfg.library.push(Wallpaper { id: "p".into(), path: r"C:\b\pagina-x.com-1.url".into(), kind: MediaKind::Web, ..Default::default() });
        cfg.library.push(Wallpaper { id: "v".into(), path: r"C:\b\chuva.mp4".into(), ..Default::default() });
        let text = serde_json::to_string(&cfg).unwrap();
        assert!(!text.contains(r#""web""#) && text.contains(r#""kind":"image""#), "{text}");
        let back = Config::parse(&text).unwrap();
        assert_eq!(back.library, cfg.library, "aqui ela volta a ser página");
        // E um tipo de uma versão mais nova que esta fica de fora sozinho.
        let newer = text.replace(r#""kind":"video""#, r#""kind":"holograma""#);
        let back = Config::parse(&newer).unwrap();
        assert_eq!(back.library.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["p"]);
    }

    #[test]
    fn random_wallpaper_changes_what_is_on_screen() {
        let mut cfg = Config::default();
        assert!(!cfg.random_wallpapers(&["A".into()], 7), "biblioteca vazia não muda nada");
        let a = cfg.add_file(Path::new(r"C:a.mp4")).unwrap().id.clone();
        let b = cfg.add_file(Path::new(r"C:.mp4")).unwrap().id.clone();
        cfg.assign("A", Some(&a));
        for seed in 1..20 {
            cfg.assign("A", Some(&a));
            cfg.random_wallpapers(&["A".into(), "B".into()], seed);
            assert_eq!(cfg.screen_wallpaper("A"), Some(b.as_str()), "sempre um diferente do que estava");
            assert!(cfg.screen_wallpaper("B").is_some(), "monitor sem wallpaper também ganha um");
        }
        assert_eq!(cfg.current_wallpaper(), Some(b.as_str()));
        cfg.arrangement = Arrangement::Duplicate;
        cfg.shared = Some(b.clone());
        cfg.random_wallpapers(&[], 3);
        assert_eq!(cfg.shared.as_deref(), Some(a.as_str()));
        cfg.clear_wallpapers();
        assert_eq!(cfg.current_wallpaper(), None);
    }

    #[test]
    fn a_file_saved_with_bom_still_opens() {
        let dir = std::env::temp_dir().join(format!("kage-core-bom-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let mut cfg = Config::default();
        cfg.general.seen_version = "0.1.0".into();
        std::fs::write(&path, format!("\u{feff}{}", serde_json::to_string(&cfg).unwrap())).unwrap();
        assert_eq!(Config::load_from(&path).unwrap().general.seen_version, "0.1.0");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_gives_defaults_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("kage-core-{}", std::process::id()));
        let path = dir.join("config.json");
        let _ = std::fs::remove_file(&path);
        let mut cfg = Config::load_from(&path).unwrap();
        assert_eq!(cfg, Config::default());
        assert_eq!(cfg.performance.release_after_secs, Some(120));

        let video = PathBuf::from(r"C:\Videos\Montanha.MP4");
        let id = cfg.add_file(&video).unwrap().id.clone();
        assert_eq!(cfg.add_file(&video).unwrap().id, id, "o mesmo arquivo não duplica");
        assert_eq!(cfg.library.len(), 1);
        assert_eq!(cfg.library[0].title, "Montanha");
        assert_eq!(cfg.library[0].kind, MediaKind::Video);
        assert!(cfg.add_file(Path::new("leia.txt")).is_none());

        cfg.assign(r"\\.\DISPLAY1", Some(&id));
        cfg.arrangement = Arrangement::Span;
        cfg.shared = Some(id.clone());
        cfg.save_to(&path).unwrap();
        let back = Config::load_from(&path).unwrap();
        assert_eq!(back, cfg);
        assert_eq!(back.screen_wallpaper(r"\\.\display1"), Some(id.as_str()));
    }

    #[test]
    fn remove_clears_assignments() {
        let mut cfg = Config::default();
        let id = cfg.add_file(Path::new(r"C:\a.gif")).unwrap().id.clone();
        cfg.assign(r"\\.\DISPLAY2", Some(&id));
        cfg.shared = Some(id.clone());
        cfg.remove(&id);
        assert!(cfg.library.is_empty());
        assert_eq!(cfg.screen_wallpaper(r"\\.\DISPLAY2"), None);
        assert_eq!(cfg.shared, None);
    }

    #[test]
    fn taking_off_the_screens_keeps_it_in_the_library() {
        let mut cfg = Config::default();
        let id = cfg.add_file(Path::new(r"C:\a.mp4")).unwrap().id.clone();
        assert!(!cfg.take_off_screens(&id));
        cfg.assign("A", Some(&id));
        assert!(cfg.take_off_screens(&id));
        assert_eq!((cfg.library.len(), cfg.screen_wallpaper("A")), (1, None));
    }

    #[test]
    fn a_moved_file_remembers_where_it_came_from() {
        let mut cfg = Config::default();
        cfg.add_moved(Path::new(r"C:\Kage\Biblioteca\Chuva (2).mp4"), Path::new(r"D:\Wallpaper\Chuva.mp4"));
        let back: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(back.library[0].origin.as_deref(), Some(Path::new(r"D:\Wallpaper\Chuva.mp4")));
        assert_eq!(back.library[0].title, "Chuva", "o nome é o de antes, sem o número");
        // Quem já usava o Kage não tem a origem guardada, e o arquivo continua abrindo.
        let old: Config = serde_json::from_str(r#"{ "library": [ { "id": "1", "path": "C:\\v.mp4" } ] }"#).unwrap();
        assert_eq!(old.library[0].origin, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("origin"));
    }

    #[test]
    fn choosing_one_screen_after_duplicate_keeps_the_others() {
        let mut cfg = Config::default();
        let a = cfg.add_file(Path::new(r"C:\a.mp4")).unwrap().id.clone();
        let b = cfg.add_file(Path::new(r"C:\b.mp4")).unwrap().id.clone();
        cfg.arrangement = Arrangement::Duplicate;
        cfg.shared = Some(a.clone());
        let devices = vec![r"\\.\DISPLAY1".to_string(), r"\\.\DISPLAY2".to_string()];
        cfg.put_on_screen(&devices, r"\\.\DISPLAY1", &b);
        assert_eq!(cfg.arrangement, Arrangement::PerScreen);
        assert_eq!(cfg.screen_wallpaper(r"\\.\DISPLAY1"), Some(b.as_str()));
        assert_eq!(cfg.screen_wallpaper(r"\\.\DISPLAY2"), Some(a.as_str()), "o monitor 2 continua com o que mostrava");
        assert!(cfg.general.ask_monitor);
    }

    #[test]
    fn skin_entries_default_to_free_and_center_height() {
        let cfg: Config = serde_json::from_str(r#"{ "skins": { "items": [ { "config": "Mond\\Clock", "x": 984, "y": 300 } ] } }"#).unwrap();
        let entry = &cfg.skins.items[0];
        assert_eq!(entry.anchor, SkinAnchor::Free);
        assert_eq!(entry.height_percent, 50.0);
        assert_eq!((entry.x, entry.y), (984.0, 300.0));
        assert_eq!(cfg.general.theme, ThemeChoice::System);
    }

    #[test]
    fn copied_suites_share_the_same_skin_key() {
        assert_eq!(skin_key("Mond\\Clock"), "mond\\clock");
        assert_eq!(skin_key("Mond2\\Clock"), "mond\\clock");
        assert_eq!(skin_key("Painel\\Disk"), "painel\\disk");
        assert_eq!(skin_key("Pacote 3\\Sub2\\Relogio"), "pacote \\sub2\\relogio", "só o nome do pacote perde o número");
    }

    #[test]
    fn old_skins_get_the_same_id_everywhere_and_rainmeter_defaults() {
        let text = r#"{ "skins": { "items": [ { "config": "Mond\\Clock", "ini": "C:\\a.ini" }, { "config": "Mond2\\Clock" } ] } }"#;
        let dir = std::env::temp_dir().join(format!("kage-core-ids-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        std::fs::write(&path, text).unwrap();
        let one = Config::load_from(&path).unwrap();
        let two = Config::load_from(&path).unwrap();
        assert_eq!(one.skins.items[0].id, two.skins.items[0].id, "janela e motor calculam o mesmo id");
        assert_ne!(one.skins.items[0].id, one.skins.items[1].id);
        let entry = &one.skins.items[0];
        assert_eq!((entry.alpha, entry.layer, entry.on_hover), (255, SkinLayer::Desktop, SkinHover::None));
        assert!(entry.draggable && entry.keep_on_screen && entry.save_position && entry.snap_edges && !entry.click_through);

        let id = entry.id.clone();
        Config::edit_file(&path, |c| c.skin_mut(&id).unwrap().x = 42.0).unwrap();
        assert_eq!(Config::load_from(&path).unwrap().skin(&id).unwrap().x, 42.0);
        assert_ne!(new_skin_id(), new_skin_id());
    }

    #[test]
    fn hiding_a_skin_turns_off_every_screen_and_can_be_undone() {
        let mut cfg: Config = serde_json::from_str(
            r#"{ "skins": { "items": [
                { "config": "Mond\\Weather", "active": true },
                { "config": "Mond2\\Weather", "active": true },
                { "config": "Mond\\Clock", "active": true } ] } }"#,
        )
        .unwrap();
        cfg.set_hidden("mond\\weather", true);
        assert!(cfg.is_hidden("mond\\weather"));
        assert!(!cfg.skins.items[0].active && !cfg.skins.items[1].active, "sai de todas as telas");
        assert!(cfg.skins.items[2].active, "as outras skins não mudam");
        cfg.set_hidden("mond\\weather", false);
        assert!(!cfg.is_hidden("mond\\weather"));
    }

    #[test]
    fn look_and_backdrop_round_trip() {
        let mut cfg = Config::default();
        cfg.add_file(Path::new(r"C:\v.mp4"));
        assert!(cfg.library[0].look.colors_untouched());
        cfg.library[0].look.saturation = 140.0;
        cfg.general.backdrop = Backdrop::Image(PathBuf::from(r"C:\fundo.png"));
        cfg.set_favorite("mond\\clock", true);
        let back: Config = serde_json::from_str(&serde_json::to_string(&cfg).unwrap()).unwrap();
        assert_eq!(back, cfg);
        assert!(!back.library[0].look.colors_untouched());
        assert!(back.is_favorite("mond\\clock"));
    }

    #[test]
    fn windows_names_become_stable_monitor_ids() {
        let mut cfg = Config::default();
        let a = cfg.add_file(Path::new(r"C:\a.mp4")).unwrap().id.clone();
        let b = cfg.add_file(Path::new(r"C:\b.mp4")).unwrap().id.clone();
        // Como a 0.1.3 deixou o config depois da troca de driver: nomes velhos e novos.
        cfg.assign(r"\\.\DISPLAY1", Some(&a));
        cfg.assign(r"\\.\DISPLAY6", Some(&a));
        cfg.assign(r"\\.\DISPLAY7", Some(&b));
        cfg.assign("AOC2402", Some(&a));
        cfg.skins.items.push(SkinEntry { id: "s1".into(), monitor: Some(r"\\.\display6".into()), ..Default::default() });
        cfg.skins.items.push(SkinEntry { id: "s2".into(), monitor: Some(r"\\.\DISPLAY1".into()), ..Default::default() });

        let pairs = [(r"\\.\DISPLAY6".to_string(), "DELA222".to_string()), (r"\\.\DISPLAY7".to_string(), "AOC2402".to_string())];
        assert!(cfg.adopt_monitor_ids(&pairs));
        assert_eq!(cfg.screen_wallpaper("DELA222"), Some(a.as_str()));
        assert_eq!(cfg.screen_wallpaper("AOC2402"), Some(a.as_str()), "a escolha já feita pela identificação vale");
        assert_eq!(cfg.screen_wallpaper(r"\\.\DISPLAY7"), None, "o nome velho sai");
        assert_eq!(cfg.screen_wallpaper(r"\\.\DISPLAY1"), Some(a.as_str()), "monitor que não está conectado não muda");
        assert_eq!(cfg.skins.items[0].monitor.as_deref(), Some("DELA222"));
        assert_eq!(cfg.skins.items[1].monitor.as_deref(), Some(r"\\.\DISPLAY1"));
        assert!(!cfg.adopt_monitor_ids(&pairs), "a segunda vez não muda nada");

        // Monitor sem modelo fica com o nome do Windows, sem mudança.
        assert!(!cfg.adopt_monitor_ids(&[(r"\\.\DISPLAY1".to_string(), r"\\.\DISPLAY1".to_string())]));
    }

    #[test]
    fn old_or_partial_files_still_load() {
        let cfg: Config = serde_json::from_str(r#"{ "arrangement": "duplicate", "performance": { "focus": "pause" } }"#).unwrap();
        assert_eq!(cfg.arrangement, Arrangement::Duplicate);
        assert_eq!(cfg.performance.focus, Rule::Pause);
        assert_eq!(cfg.performance.fullscreen, Rule::Pause, "o que falta vem do padrão");
    }
}
