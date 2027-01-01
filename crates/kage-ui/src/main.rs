//! Janela do Kage: biblioteca, skins e configurações.
//!
//! Ela só edita o `config.json` e avisa o motor; quem toca o wallpaper e abre as skins é o
//! `kage-engine`. Quando o motor grava algo (skin arrastada, menu do clique direito), a janela
//! relê o arquivo. Fechada, a janela não gasta nada.

#![windows_subsystem = "windows"]

mod bar;
mod carousel;
mod engine;
mod files;
mod frame;
mod monitors;
mod notes;
mod pages;
mod pictures;
mod place;
mod search;
mod single;
mod skinhome;
mod skinlist;
mod skinpack;
mod startup;
mod theme;
mod update;
mod webpage;

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicI32, Ordering};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime};

use kage_core::{
    AppAction, AppRule, Arrangement, Backdrop, BarLook, BarRule, BarScene, BarScenes, BarStyle, Config, Fit, Language, Look, MAX_ACTIVE_SKINS, MediaKind, Rule, Scope,
    SideMenu, SkinAnchor, SkinEntry, SkinHover, SkinLayer, Taskbar, ThemeChoice, Wallpaper, WindowBy, WindowMatch, skin_key, t, tf,
};
use kage_core::web::{self, Address, Failure};
use kage_skins::OptionKind;
use files::{Done, Jobs, Leave};
use pages::Page;
use pictures::{Frame, Picture, Pictured};
use skinlist::{Filter, SkinGroup};
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

slint::include_modules!();

struct State {
    config: Config,
    /// O config.json como estava na última leitura ou gravação, para saber o que mudou aqui.
    known: Config,
    monitors: Vec<monitors::Monitor>,
    /// Último monitor escolhido.
    selected: usize,
    /// As skins do Kage.
    skins_path: PathBuf,
    /// As do Rainmeter, quando ele existe no PC.
    rainmeter_path: Option<PathBuf>,
    groups: Vec<SkinGroup>,
    skin_filter: Filter,
    skin_search: String,
    /// Skin aberta no diálogo das telas ou nas configurações.
    skin_open: Option<String>,
    /// Qual das telas dela está nas configurações.
    skin_instance: usize,
    /// 0 todos, 1 vídeos, 2 imagens, 3 GIFs, 4 páginas da web.
    filter: i32,
    search: String,
    /// Página da biblioteca e a das skins, contando de 0.
    page: usize,
    skin_page: usize,
    /// Wallpaper clicado, esperando a escolha do monitor.
    pending: Option<String>,
    /// Wallpaper do menu do card (Sobre, Customizar, Editar).
    menu_target: Option<String>,
    /// Data do config.json na última leitura ou gravação desta janela.
    known_mtime: Option<SystemTime>,
    /// Arquivos entrando e saindo da pasta do Kage.
    jobs: Jobs,
    /// Wallpapers que estão saindo da biblioteca.
    leaving: HashSet<String>,
    /// Páginas abertas agora para uma foto nova, a pedido.
    shooting: HashSet<String>,
    /// Skin aberta na visualização: o motor a desenha enquanto isto existir.
    skin_preview: Option<engine::SkinPreview>,
    adding: Adding,
    /// Linha aberta na aba Barra de tarefas: uma situação, ou `bar::IGNORED` e `bar::ADVANCED`.
    bar_place: i32,
    /// O monitor que a aba mostra quando cada um tem a própria aparência.
    bar_monitor: Option<String>,
    /// De quem é a cor aberta no seletor: -1 a situação, 0 em diante a regra, ou [`NOT_PICKING`].
    bar_picking: i32,
}

impl State {
    /// A pasta de skins onde este `.ini` está: a do Kage ou a do Rainmeter.
    fn skins_root(&self, ini: &Path) -> &Path {
        self.rainmeter_path.as_deref().filter(|folder| ini.starts_with(folder)).unwrap_or(&self.skins_path)
    }
}

/// O que está aberto no modal "Adicionar".
#[derive(Default)]
struct Adding {
    rows: Rc<VecModel<AddItem>>,
    /// Wallpaper de cada linha, depois que o arquivo entrou.
    ids: Vec<Option<String>>,
    /// Levas de arquivos ainda chegando.
    running: usize,
    /// Pacote de skins sendo conferido.
    pack: Option<skinpack::Pack>,
    /// Skins que acabaram de entrar.
    installed: Vec<String>,
    /// O modal foi aberto por um arquivo passando por cima da janela.
    opened_by_hover: bool,
    /// Arquivos soltos na janela: o Windows avisa um por um.
    dropped: Vec<PathBuf>,
}

type Shared = Rc<RefCell<State>>;

/// Opções de "liberar memória quando pausado", na ordem da caixa de seleção.
const RELEASE_CHOICES: [Option<u64>; 6] = [None, Some(30), Some(60), Some(120), Some(300), Some(600)];
/// Tempos do protetor de tela, em segundos, na ordem da lista de app.slint.
const SAVER_TIMES: [Option<u64>; 9] = [None, Some(60), Some(120), Some(180), Some(300), Some(600), Some(900), Some(1800), Some(3600)];
/// Camadas e "passar o mouse" na ordem das listas da janela.
const LAYERS: [SkinLayer; 5] = [SkinLayer::Topmost, SkinLayer::Top, SkinLayer::Normal, SkinLayer::Bottom, SkinLayer::Desktop];
const HOVERS: [SkinHover; 4] = [SkinHover::None, SkinHover::Hide, SkinHover::FadeIn, SkinHover::FadeOut];
/// Altura do centro de uma skin recém-ligada, em percentual da altura da tela. Vale igual para o
/// Relógio que já vem ligado e para a skin ligada pela aba Skins.
const NEW_SKIN_HEIGHT: f32 = 35.0;
/// Os diálogos Sobre o Kage, Atualizações, Novidades e Carrossel (`dialog` no app.slint).
const ABOUT_DIALOG: i32 = 9;
const UPDATE_DIALOG: i32 = 10;
const NEWS_DIALOG: i32 = 11;
const CAROUSEL_DIALOG: i32 = 13;
/// Situação da atualização (`update-state` no app.slint).
const NOT_SEARCHED: i32 = 0;
const SEARCHING: i32 = 1;
const UP_TO_DATE: i32 = 2;
const FOUND: i32 = 3;
const INSTALLING: i32 = 4;
const FAILED: i32 = 5;
/// Nenhuma cor da barra de tarefas aberta no seletor.
const NOT_PICKING: i32 = -2;
/// Quanto esperar os cards pararem de mudar de tamanho para refazer as fotos.
const CARDS_SETTLE: Duration = Duration::from_millis(120);
/// Quanto a grade precisa ficar quieta para adiantar a página seguinte.
const CALM_AFTER: Duration = Duration::from_millis(500);
/// Quanto esperar a janela parar de mexer para guardar o tamanho e a posição.
const PLACE_SETTLES: Duration = Duration::from_millis(600);

fn main() -> Result<(), slint::PlatformError> {
    // Conferência da versão recém-instalada, e o "Depois" da notificação do Windows: sem janela.
    if std::env::args().any(|a| a == update::CHECK_ARG) || later_from_args() {
        return Ok(());
    }
    // Aberta pela versão anterior, que está saindo: espera ela fechar para tomar o lugar.
    let previous = single::wait_for_previous();
    // Já aberta (pelo Menu Iniciar ou pela bandeja): a janela que existe aparece com o pedido.
    let command = single::command_from_args();
    if single::hand_over(command, previous) {
        return Ok(());
    }
    // O estado vem antes da janela: nele está o idioma em que ela nasce.
    let state: Shared = Rc::new(RefCell::new(load_state()));
    let ui = App::new()?;
    speak(&ui, state.borrow().config.general.language);
    ui.set_version(update::current_version().into());
    {
        let s = state.borrow();
        let original = (ui.get_default_width(), ui.get_default_height());
        place::restore(ui.window(), s.config.window, s.config.general.center_window, original, &s.monitors);
        ui.set_menu_width(s.config.side_menu.width.clamp(200.0, 400.0));
        ui.set_menu_closed(s.config.side_menu.closed);
    }
    if !engine::is_running() {
        let _ = engine::start();
    }
    use_scale(&ui, frame::system_scale());
    ui.set_web_ready(webpage::is_ready());
    refresh(&ui, &state.borrow());
    spawn_thumbnails(&ui, &state.borrow());
    spawn_skin_previews(&ui, &state.borrow());
    spawn_backdrop(&ui, &state.borrow());

    let toast_timer = Rc::new(Timer::default());
    wire(&ui, &state, &toast_timer);
    wire_bar(&ui, &state, &toast_timer);
    wire_updates(&ui, &state, &toast_timer);

    clean_old_previews();

    // Atualização: limpa a troca anterior, conta que atualizou e procura versão nova alguns
    // segundos depois de abrir.
    update::clean_leftovers();
    welcome_new_version(&ui, &state);
    run_ui_command(&ui, &state, &toast_timer, command);
    let first_check = Timer::default();
    if state.borrow().config.general.check_updates {
        let (weak, state) = (ui.as_weak(), state.clone());
        first_check.start(TimerMode::SingleShot, Duration::from_secs(4), move || {
            // Um pedido da notificação ou da bandeja pode já ter procurado.
            if let Some(ui) = weak.upgrade().filter(|ui| ui.get_update_state() == NOT_SEARCHED) {
                start_update_check(&ui, &state, false);
            }
        });
    }

    // A cada 2 s: estado do motor, tema do Windows e o config.json gravado pelo motor.
    let status_timer = Timer::default();
    let weak = ui.as_weak();
    let watched = state.clone();
    status_timer.start(TimerMode::Repeated, Duration::from_secs(2), move || {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_tab() == 2 && !ui.get_settings_open() && ui.get_dialog() == 0 {
            update_monitors(&ui, &watched);
        }
        update_engine_status(&ui);
        let changed_on_disk = {
            let s = watched.borrow();
            config_mtime() != s.known_mtime
        };
        if changed_on_disk {
            let mut s = watched.borrow_mut();
            if let Ok(config) = Config::load_from(&kage_core::config_path()) {
                s.known = config.clone();
                s.config = config;
            }
            s.known_mtime = config_mtime();
            drop(s);
            refresh(&ui, &watched.borrow());
            // O carrossel trocou o wallpaper: o fundo "Dinâmico" acompanha.
            spawn_backdrop(&ui, &watched.borrow());
        }
        use_theme(&ui, theme::is_dark(watched.borrow().config.general.theme));
    });
    update_engine_status(&ui);
    // A janela do winit só existe depois que o laço de eventos começa: aí entram a sombra e o
    // aviso de maximizado (Win+seta, arrastar até o topo) para o ícone do botão acompanhar.
    let weak = ui.as_weak();
    let (single_state, single_timer) = (state.clone(), toast_timer.clone());
    let single_timer_for_drops = toast_timer.clone();
    let placed = state.clone();
    let _ = slint::spawn_local(async move {
        use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent, winit::keyboard::ModifiersState};
        let Some(ui) = weak.upgrade() else { return };
        if ui.window().winit_window().await.is_err() {
            return;
        }
        frame::add_shadow(ui.window());
        use_scale(&ui, ui.window().scale_factor());
        if previous.is_some() {
            single::bring_forward(ui.window());
        }
        ui.set_is_maximized(frame::is_maximized(ui.window()));
        show_place(&ui, &placed.borrow().monitors);
        let commands = (ui.as_weak(), single_state.clone(), single_timer.clone());
        single::install(ui.window(), move |command| {
            if let Some(ui) = commands.0.upgrade() {
                run_ui_command(&ui, &commands.1, &commands.2, command);
            }
        });
        let weak = ui.as_weak();
        let settled = Timer::default();
        let landed = Timer::default();
        let (landing, landing_toast) = (placed.clone(), single_timer_for_drops);
        let held = Cell::new(ModifiersState::empty());
        ui.window().on_winit_window_event(move |window, event| {
            if let Some(ui) = weak.upgrade() {
                note_press(&ui, window.scale_factor(), event);
                // Ctrl+B recolhe e abre a barra da esquerda, onde quer que o teclado esteja.
                if let WindowEvent::ModifiersChanged(now) = event {
                    held.set(now.state());
                }
                if held.get() == ModifiersState::CONTROL && is_letter(event, "b") {
                    ui.invoke_toggle_menu();
                }
            }
            match event {
                // Foi para um monitor com outra escala.
                WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                    if let Some(ui) = weak.upgrade() {
                        use_scale(&ui, *scale_factor as f32);
                    }
                }
                WindowEvent::HoveredFile(path) => {
                    if let Some(ui) = weak.upgrade() {
                        file_over(&ui, &landing, path);
                    }
                }
                WindowEvent::HoveredFileCancelled => {
                    if let Some(ui) = weak.upgrade() {
                        file_gone(&ui, &landing);
                    }
                }
                WindowEvent::DroppedFile(path) => {
                    if let Ok(mut s) = landing.try_borrow_mut() {
                        s.adding.dropped.push(path.clone());
                    }
                    // Os outros da mesma leva chegam em seguida.
                    let (weak, state, toast) = (weak.clone(), landing.clone(), landing_toast.clone());
                    landed.start(TimerMode::SingleShot, Duration::from_millis(80), move || {
                        if let Some(ui) = weak.upgrade() {
                            files_dropped(&ui, &state, &toast);
                        }
                    });
                }
                _ => {}
            }
            if matches!(event, WindowEvent::Resized(_))
                && let Some(ui) = weak.upgrade()
            {
                ui.set_is_maximized(frame::is_maximized(window));
            }
            // Mexeu e parou: guarda na hora, sem esperar fechar (o PC pode desligar antes).
            if matches!(event, WindowEvent::Resized(_) | WindowEvent::Moved(_)) {
                if let (Some(ui), Ok(s)) = (weak.upgrade(), placed.try_borrow()) {
                    show_place(&ui, &s.monitors);
                }
                let (weak, state) = (weak.clone(), placed.clone());
                settled.start(TimerMode::SingleShot, PLACE_SETTLES, move || {
                    if let Some(ui) = weak.upgrade() {
                        remember_place(&ui, &state);
                    }
                });
            }
            EventResult::Propagate
        });
    });
    // Fechar a janela encerra o processo (sem isso o Slint só a esconde). O motor continua.
    let (weak, closing) = (ui.as_weak(), state.clone());
    ui.window().on_close_requested(move || {
        if let Some(ui) = weak.upgrade() {
            remember_place(&ui, &closing);
            ui.invoke_forget_bar_color();
        }
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });
    ui.run()
}

/// Põe a janela num idioma: os textos das telas trocam na hora, e o que é montado aqui vem de novo.
fn speak(ui: &App, language: Language) {
    kage_core::set_language(language);
    let _ = slint::select_bundled_translation(language.code());
    ui.set_language(language.index() as i32);
    let times: Vec<SharedString> = (0..carousel::TIMES.len()).map(|i| carousel::time_label(i).into()).collect();
    ui.set_carousel_times(ModelRc::new(VecModel::from(times)));
    ui.set_release_notes(release_notes_model());
}

/// Outra página, outro filtro ou outra busca: só a biblioteca muda.
fn turn_library(ui: &App, state: &Shared, change: impl FnOnce(&mut State)) {
    let mut s = state.borrow_mut();
    change(&mut s);
    s.page = Page::new(s.page, found_wallpapers(&s).len()).index;
    drop(s);
    refresh_library(ui, &state.borrow());
}

/// O mesmo, na aba Skins.
fn turn_skins(ui: &App, state: &Shared, change: impl FnOnce(&mut State)) {
    let mut s = state.borrow_mut();
    change(&mut s);
    s.skin_page = Page::new(s.skin_page, found_skins(&s).len()).index;
    drop(s);
    refresh_skins(ui, &state.borrow());
}

/// A skin aberta e as telas onde ela está.
fn show_open_skin(ui: &App, state: &Shared) {
    let s = state.borrow();
    refresh_monitors(ui, &s);
    refresh_open_skin(ui, &s);
}

fn config_mtime() -> Option<SystemTime> {
    std::fs::metadata(kage_core::config_path()).and_then(|m| m.modified()).ok()
}

/// Lê o config.json. Se ele existir e não abrir, é posto de lado (`config.ilegivel-<data>.json`)
/// antes de a janela começar do zero: gravar por cima apagaria a configuração do usuário.
fn load_config_or_set_aside() -> Config {
    let path = kage_core::config_path();
    match Config::load_from(&path) {
        Ok(config) => config,
        Err(_) => {
            let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            let _ = std::fs::rename(&path, path.with_file_name(format!("config.ilegivel-{stamp}.json")));
            Config::default()
        }
    }
}

/// Põe na lista os arquivos da pasta do Kage que não estão nela: a configuração se perdeu, ou o
/// Kage foi fechado entre mover o arquivo e gravar. Sem isso eles ficariam esquecidos na pasta.
fn adopt_library_files(config: &mut Config) {
    let library = kage_core::library::dir();
    kage_core::library::clean_leftovers(&library);
    let Ok(entries) = std::fs::read_dir(&library) else { return };
    let before = config.library.len();
    for path in entries.flatten().map(|e| e.path()) {
        // Um atalho que não é de página não tem o que mostrar.
        if kage_core::kind_of(&path) != Some(MediaKind::Web) || web::read_shortcut(&path).is_some() {
            config.add_file(&path);
        }
    }
    if config.library.len() != before {
        let _ = config.save();
    }
}

fn load_state() -> State {
    let first_run = !kage_core::config_path().exists();
    let mut config = load_config_or_set_aside();
    if first_run {
        config.general.language = Language::from_windows(unsafe { GetUserDefaultUILanguage() });
    }
    kage_core::set_language(config.general.language);
    let setup = kage_skins::rainmeter::default_ini().and_then(|p| kage_skins::rainmeter::read(&p).ok());
    let skins_path = kage_core::skins_dir();
    let rainmeter_path = setup.as_ref().map(|s| s.skins_path.clone());
    let old_path = rainmeter_path.clone().unwrap_or_else(skinhome::rainmeter_default);
    if skinhome::move_in(&mut config, &old_path, &skins_path, rainmeter_path.is_none()) {
        let _ = config.save();
    }
    let monitors = monitors::enumerate();
    // Até a 0.3.1 o config guardava o monitor pelo nome do Windows (\\.\DISPLAY1), que muda numa
    // troca de driver de vídeo: passa para o modelo da tela.
    if config.adopt_monitor_ids(&monitors::id_pairs(&monitors)) {
        let _ = config.save();
    }
    adopt_library_files(&mut config);
    let primary = monitors.iter().find(|m| m.primary).or(monitors.first());
    // O Relógio do Kage vai para a pasta de skins (ou tem as fontes atualizadas) a cada abertura.
    let small_screen = primary.is_some_and(|m| m.rect.bottom - m.rect.top < 1440);
    let _ = kage_skins::bundled::install(&skins_path, small_screen);
    // Primeira vez: já traz as skins ativas do Rainmeter nas mesmas posições; elas ficam
    // desligadas até o usuário ligar o desenho das skins.
    if config.skins.items.is_empty()
        && let Some(setup) = &setup
    {
        config.skins.items = setup
            .active
            .iter()
            .take(MAX_ACTIVE_SKINS)
            .map(|a| entry_from_rainmeter(a, &monitors))
            .collect();
    }
    // Primeira vez sem skins do Rainmeter: o Relógio já aparece, centralizado na tela principal.
    let clock_ini = kage_skins::bundled::clock_ini(&skins_path);
    if first_run && config.skins.items.is_empty() && clock_ini.is_file() {
        config.skins.items.push(SkinEntry {
            id: kage_core::new_skin_id(),
            config: kage_skins::bundled::CLOCK_CONFIG.to_string(),
            ini: clock_ini,
            active: true,
            anchor: SkinAnchor::Centered,
            monitor: primary.map(|m| m.device.clone()),
            height_percent: NEW_SKIN_HEIGHT,
            ..Default::default()
        });
        config.skins.enabled = true;
        let _ = config.save();
    }
    let selected = monitors.iter().position(|m| m.primary).unwrap_or(0);
    let groups = skinlist::groups(skinhome::installed(&skins_path, rainmeter_path.as_deref()));
    State {
        known: config.clone(),
        config,
        monitors,
        selected,
        skins_path,
        rainmeter_path,
        groups,
        skin_filter: Filter::All,
        skin_search: String::new(),
        skin_open: None,
        skin_instance: 0,
        filter: 0,
        search: String::new(),
        page: 0,
        skin_page: 0,
        pending: None,
        menu_target: None,
        known_mtime: config_mtime(),
        jobs: Jobs::default(),
        leaving: HashSet::new(),
        shooting: HashSet::new(),
        skin_preview: None,
        adding: Adding::default(),
        bar_place: 0,
        bar_monitor: None,
        bar_picking: NOT_PICKING,
    }
}

fn entry_from_rainmeter(a: &kage_skins::rainmeter::ActiveSkin, monitors: &[monitors::Monitor]) -> SkinEntry {
    SkinEntry {
        id: kage_core::new_skin_id(),
        config: a.config.clone(),
        ini: a.ini.clone(),
        x: a.x,
        y: a.y,
        active: true,
        anchor: SkinAnchor::Free,
        monitor: monitor_at(monitors, a.x as i32, a.y as i32).map(|m| m.device.clone()),
        alpha: a.options.alpha,
        layer: SkinLayer::from_rainmeter(a.options.always_on_top),
        on_hover: SkinHover::from_rainmeter(a.options.on_hover),
        click_through: a.options.click_through,
        draggable: a.options.draggable,
        keep_on_screen: a.options.keep_on_screen,
        save_position: a.options.save_position,
        snap_edges: a.options.snap_edges,
        ..Default::default()
    }
}

fn monitor_at(monitors: &[monitors::Monitor], x: i32, y: i32) -> Option<&monitors::Monitor> {
    monitors.iter().find(|m| x >= m.rect.left && x < m.rect.right && y >= m.rect.top && y < m.rect.bottom)
}

// ---------- imagens (com cache: o refresh roda a cada ação) ----------

/// Imagens soltas guardadas (monitores, diálogos, fundos), uns 400 KB cada; as das grades ficam em
/// [`pictures`]. Passou disto, sai a que não aparece há mais tempo.
const MAX_IMAGES: usize = 40;

struct CachedImage {
    modified: SystemTime,
    image: Image,
    used: u64,
}

#[derive(Default)]
struct ImageCache {
    images: HashMap<PathBuf, CachedImage>,
    clock: u64,
}

impl ImageCache {
    fn get(&mut self, path: &Path, modified: SystemTime) -> Option<Image> {
        self.clock += 1;
        let cached = self.images.get_mut(path).filter(|c| c.modified == modified)?;
        cached.used = self.clock;
        Some(cached.image.clone())
    }

    fn insert(&mut self, path: &Path, modified: SystemTime, image: Image) {
        self.clock += 1;
        self.images.insert(path.to_path_buf(), CachedImage { modified, image, used: self.clock });
        while self.images.len() > MAX_IMAGES {
            let Some(oldest) = self.images.iter().min_by_key(|(_, c)| c.used).map(|(p, _)| p.clone()) else { return };
            self.images.remove(&oldest);
        }
    }
}

thread_local! {
    static IMAGES: RefCell<ImageCache> = RefCell::default();
}

fn load_image(path: &Path) -> Option<Image> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    if let Some(image) = IMAGES.with_borrow_mut(|c| c.get(path, modified)) {
        return Some(image);
    }
    let image = Image::load_from_path(path).ok()?;
    IMAGES.with_borrow_mut(|c| c.insert(path, modified, image.clone()));
    Some(image)
}

fn image_or_empty(path: Option<PathBuf>) -> (Image, bool) {
    match path.and_then(|p| load_image(&p)) {
        Some(image) => (image, true),
        None => (Image::default(), false),
    }
}

/// Onde fica a miniatura que o motor gera, exista ela ou não.
fn thumbnail_file(id: &str) -> PathBuf {
    kage_core::thumbnails_dir().join(format!("{id}.jpg"))
}

/// A miniatura, se já foi gerada.
fn thumbnail_path(id: &str) -> Option<PathBuf> {
    Some(thumbnail_file(id)).filter(|p| p.is_file())
}

fn thumbnail(w: &Wallpaper) -> (Image, bool) {
    image_or_empty(thumbnail_path(&w.id))
}

impl Pictured for WallpaperItem {
    fn same(&self, other: &Self) -> bool {
        (&self.id, &self.title, &self.kind, self.in_use) == (&other.id, &other.title, &other.kind, other.in_use)
    }

    fn show(&mut self, picture: Picture) {
        (self.thumb, self.has_thumb, self.waiting) = card_picture(picture);
    }
}

impl Pictured for CarouselItem {
    fn same(&self, other: &Self) -> bool {
        (&self.title, self.page, self.picked) == (&other.title, other.page, other.picked)
    }

    fn show(&mut self, picture: Picture) {
        (self.thumb, self.has_thumb, _) = card_picture(picture);
    }
}

impl Pictured for SkinCard {
    fn same(&self, other: &Self) -> bool {
        let look = |c: &Self| (c.key.clone(), c.name.clone(), c.suite.clone(), c.screens.clone(), c.active, c.favorite);
        look(self) == look(other)
    }

    fn show(&mut self, picture: Picture) {
        (self.preview, self.has_preview, self.waiting) = card_picture(picture);
    }
}

/// Foto, se existe e se ainda está sendo aberta.
fn card_picture(picture: Picture) -> (Image, bool, bool) {
    match picture {
        Picture::Ready(image) => (image, true, false),
        Picture::Waiting => (Image::default(), false, true),
        Picture::Missing => (Image::default(), false, false),
    }
}

/// Claro ou escuro. A logo é outra em cada um.
fn use_theme(ui: &App, dark: bool) {
    if ui.get_dark() != dark {
        ui.set_dark(dark);
        draw_brand(ui, None);
        redraw_banner(ui);
    }
}

/// A marca no tamanho exato desta tela: a logo da barra de título e, com eles abertos, a do Sobre e o
/// símbolo do cartão de atualização.
fn draw_brand(ui: &App, new_scale: Option<f32>) {
    const TITLE: f32 = 24.0;
    const ABOUT: f32 = 48.0;
    const CARD: f32 = 36.0;
    thread_local! {
        static SCALE: Cell<f32> = const { Cell::new(1.0) };
        /// O tema e a escala em que cada peça já está pronta.
        static DONE: Cell<[(bool, f32); 3]> = const { Cell::new([(false, 0.0); 3]) };
    }
    if let Some(scale) = new_scale {
        SCALE.set(scale);
    }
    let (dark, scale, drawn) = (ui.get_dark(), SCALE.get(), ui.global::<Drawn>());
    let logo: &[u8] = if dark {
        include_bytes!("../../../assets/brand/kage-logo-escuro.webp")
    } else {
        include_bytes!("../../../assets/brand/kage-logo-claro.webp")
    };
    let symbol = include_bytes!("../../../assets/brand/kage-icon-256.png");
    let mut done = DONE.get();
    let mut missing = |place: usize, needed: bool| needed && std::mem::replace(&mut done[place], (dark, scale)) != (dark, scale);
    if missing(0, true) {
        drawn.set_logo(pictures::reduced(logo, TITLE, scale));
    }
    if missing(1, ui.get_dialog() == ABOUT_DIALOG) {
        drawn.set_big_logo(pictures::reduced(logo, ABOUT, scale));
    }
    if missing(2, ui.get_update_card()) {
        drawn.set_symbol(pictures::reduced(symbol, CARD, scale));
    }
    DONE.set(done);
}

/// Ícones dos cards, a marca, o ícone da janela e as fotos das grades no tamanho da tela em que ela está.
fn use_scale(ui: &App, scale: f32) {
    pictures::set_scale(scale);
    frame::use_icon(ui.window(), scale);
    let drawn = ui.global::<Drawn>();
    drawn.set_options(pictures::icon(include_str!("../ui/icons/sliders-vertical.svg"), 17.0, scale));
    drawn.set_star(pictures::icon(include_str!("../ui/icons/star.svg"), 16.0, scale));
    draw_brand(ui, Some(scale));
    redraw_banner(ui);
}

/// Tamanho da faixa da tela da atualização, em pontos (o mesmo de update-screen.slint).
const BANNER: (f32, f32) = (598.0, 230.0);

/// A faixa da tela da atualização: o wallpaper em uso ou, sem ele, a arte da marca. Fechada a tela, as imagens
/// não ficam na memória.
fn draw_banner(ui: &App, s: &State) {
    let drawn = ui.global::<Drawn>();
    if ui.get_dialog() != UPDATE_DIALOG {
        if drawn.get_banner().size().width > 0 {
            drawn.set_banner(Image::default());
            drawn.set_banner_off(Image::default());
        }
        return;
    }
    let used = used_ids(s).into_iter().next();
    // O quadro grande, o mesmo da prévia da barra de tarefas; enquanto ele não fica pronto, a miniatura.
    let photos = used.into_iter().flat_map(|id| [bar::picture_path(&id), thumbnail_file(&id)]);
    let ground = ui.global::<Theme>().get_dialog();
    let art = include_bytes!("../../../assets/brand/kage-atualizacao.webp");
    if let Some((on, off)) = pictures::banner(photos, art, BANNER, [ground.red(), ground.green(), ground.blue()]) {
        drawn.set_banner(on);
        drawn.set_banner_off(off);
    }
}

/// Mudou o tema, a escala ou a foto: a faixa que está na tela é refeita.
fn redraw_banner(ui: &App) {
    if ui.get_dialog() == UPDATE_DIALOG {
        ui.invoke_banner_shown();
    }
}

/// O quadro grande do wallpaper em uso, para a faixa sair nítida.
fn spawn_banner(ui: &App, s: &State) {
    if let Some(id) = used_ids(s).into_iter().next() {
        spawn_large_picture(ui, s, &id);
    }
}

/// Fim do nome das prévias de agora. O `-d` separa das antigas (fundo pintado, desenho fora do meio,
/// um idioma só).
const PREVIEW_END: &str = "-d.png";

/// Uma prévia por idioma: os textos da skin mudam com ele.
fn skin_preview_path(key: &str) -> PathBuf {
    let name = format!("{}-{}{PREVIEW_END}", kage_core::wallpaper_id(Path::new(key)), kage_core::language().code());
    kage_core::thumbnails_dir().join("skins").join(name)
}

/// Apaga as prévias do jeito das versões anteriores.
fn clean_old_previews() {
    let Ok(entries) = std::fs::read_dir(kage_core::thumbnails_dir().join("skins")) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        if path.extension().is_some_and(|e| e == "png") && !path.to_string_lossy().ends_with(PREVIEW_END) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Versão minúscula (desfocada) de uma imagem, para o fundo da janela.
fn blurred_path(source: &Path) -> PathBuf {
    kage_core::thumbnails_dir().join("blur").join(format!("{}.jpg", kage_core::wallpaper_id(source)))
}

fn small_path(source: &Path) -> PathBuf {
    kage_core::thumbnails_dir().join("backdrops").join(format!("{}.jpg", kage_core::wallpaper_id(source)))
}

/// Imagem por trás do fundo atual: o wallpaper da tela (Dinâmico) ou a escolhida.
fn backdrop_source(s: &State) -> Option<PathBuf> {
    match &s.config.general.backdrop {
        Backdrop::Default => None,
        Backdrop::Dynamic => used_ids(s).first().and_then(|id| s.config.wallpaper(id)).and_then(|w| thumbnail_path(&w.id)),
        Backdrop::Image(path) => Some(path.clone()),
    }
}

/// O selo do card.
fn kind_label(w: &Wallpaper) -> &'static str {
    match w.kind {
        MediaKind::Video => t("VÍDEO"),
        MediaKind::Image => t("IMAGEM"),
        MediaKind::Gif => "GIF",
        MediaKind::Web if webpage::index(w) == 2 => "YOUTUBE",
        MediaKind::Web => "WEB",
    }
}

fn kind_matches(filter: i32, kind: MediaKind) -> bool {
    match filter {
        1 => kind == MediaKind::Video,
        2 => kind == MediaKind::Image,
        3 => kind == MediaKind::Gif,
        4 => kind == MediaKind::Web,
        _ => true,
    }
}

/// Wallpapers que estão na tela agora.
fn used_ids(s: &State) -> Vec<String> {
    match s.config.arrangement {
        Arrangement::PerScreen => s
            .monitors
            .iter()
            .filter_map(|m| s.config.screen_wallpaper(&m.device).map(str::to_string))
            .collect(),
        _ => s.config.shared.iter().cloned().collect(),
    }
}

fn devices(s: &State) -> Vec<String> {
    s.monitors.iter().map(|m| m.device.clone()).collect()
}

fn title_of(s: &State, id: &str) -> String {
    s.config.wallpaper(id).map(|w| w.title.clone()).unwrap_or_default()
}

/// Aplica sem perguntar: no último monitor escolhido, ou em todos em Span e Duplicar.
fn apply_directly(s: &mut State, id: &str) -> String {
    let title = title_of(s, id);
    // O escolhido à mão fica o tempo inteiro dele antes de o carrossel trocar.
    s.config.carousel.changed_at = kage_core::unix_now();
    match s.config.arrangement {
        Arrangement::PerScreen => match s.monitors.get(s.selected).cloned() {
            Some(m) => {
                let all = devices(s);
                s.config.put_on_screen(&all, &m.device, id);
                tf("{} no monitor {}", &[&title, &m.number])
            }
            None => t("Nenhum monitor encontrado").into(),
        },
        _ => {
            s.config.shared = Some(id.to_string());
            tf("{} em todos os monitores", &[&title])
        }
    }
}

/// Abre "Usar wallpaper", já no jeito que está valendo e no último monitor escolhido.
fn ask_where(ui: &App, s: &mut State, id: &str) {
    s.pending = Some(id.to_string());
    ui.set_pending_title(title_of(s, id).into());
    ui.set_pending_thumb(image_or_empty(thumbnail_path(id)).0);
    ui.set_pending_page(s.config.wallpaper(id).map_or(0, webpage::index));
    ui.set_use_mode(match s.config.arrangement {
        Arrangement::PerScreen => 0,
        Arrangement::Duplicate => 1,
        Arrangement::Span => 2,
    });
    ui.set_use_monitor(s.selected as i32);
    ui.set_dialog(3);
}

/// Passa a tela para os próximos do carrossel. Falso quando não há outro.
fn next_in_carousel(s: &mut State) -> bool {
    let all = devices(s);
    s.config.next_in_carousel(&all, seed(), kage_core::unix_now(), |w| w.path.is_file())
}

/// Semente de sorteio, do relógio.
fn seed() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
}

fn target_label(s: &State) -> String {
    let many = s.monitors.len() > 1;
    match s.config.arrangement {
        Arrangement::PerScreen if many && s.config.general.ask_monitor => {
            t("Clique num wallpaper para escolher em qual monitor ele fica.").into()
        }
        Arrangement::PerScreen if many => match s.monitors.get(s.selected) {
            Some(m) => tf("Clique num wallpaper para aplicar no monitor {}.", &[&m.number]),
            None => String::new(),
        },
        Arrangement::PerScreen => t("Clique num wallpaper para aplicar.").into(),
        Arrangement::Span => t("O wallpaper atravessa todos os monitores.").into(),
        Arrangement::Duplicate => t("O mesmo wallpaper em todos os monitores.").into(),
    }
}

fn rule_index(rule: Rule) -> i32 {
    if rule == Rule::Pause { 0 } else { 1 }
}

fn rule_from(index: i32) -> Rule {
    if index == 0 { Rule::Pause } else { Rule::Continue }
}

fn release_index(secs: Option<u64>) -> i32 {
    RELEASE_CHOICES.iter().position(|c| *c == secs).unwrap_or(3) as i32
}

fn theme_index(choice: ThemeChoice) -> i32 {
    match choice {
        ThemeChoice::System => 0,
        ThemeChoice::Light => 1,
        ThemeChoice::Dark => 2,
    }
}

// ---------- skins ----------

/// Monitor de uma skin: o gravado, o que contém a posição livre, ou o principal.
fn skin_monitor<'a>(s: &'a State, e: &SkinEntry) -> Option<&'a monitors::Monitor> {
    e.monitor
        .as_deref()
        .and_then(|d| s.monitors.iter().find(|m| m.device.eq_ignore_ascii_case(d)))
        .or_else(|| if e.anchor == SkinAnchor::Free { monitor_at(&s.monitors, e.x as i32, e.y as i32) } else { None })
        .or_else(|| s.monitors.iter().find(|m| m.primary))
}

/// Índices das telas onde a skin está ligada, na ordem dos monitores.
fn instances(s: &State, key: &str) -> Vec<usize> {
    let mut list: Vec<usize> = s
        .config
        .skins
        .items
        .iter()
        .enumerate()
        .filter(|(_, e)| e.active && skin_key(&e.config) == key)
        .map(|(i, _)| i)
        .collect();
    list.sort_by_key(|&i| skin_monitor(s, &s.config.skins.items[i]).map_or(usize::MAX, |m| m.number));
    list
}

fn active_count(config: &Config) -> usize {
    config.skins.items.iter().filter(|e| e.active).count()
}

fn screens_label(s: &State, key: &str) -> String {
    instances(s, key)
        .iter()
        .filter_map(|&i| skin_monitor(s, &s.config.skins.items[i]).map(|m| tf("Tela {}", &[&m.number])))
        .collect::<Vec<_>>()
        .join(" · ")
}

fn group_matches(s: &State, g: &SkinGroup) -> bool {
    !s.config.is_hidden(&g.key)
        && search::Query::new(&s.skin_search).matches(&g.searchable())
        && s.skin_filter.matches(g, &s.config)
}

/// A tela da skin aberta nas configurações.
fn current_instance(s: &State) -> Option<usize> {
    let key = s.skin_open.as_deref()?;
    instances(s, key).get(s.skin_instance).copied()
}

/// As skins do Kage nascem do tamanho certo para a tela; as de terceiros, no tamanho do arquivo. O
/// Relógio já vem menor no arquivo quando a tela principal é pequena.
fn new_skin_scale(s: &State, group: &SkinGroup, monitor: &monitors::Monitor) -> f32 {
    let height = |m: &monitors::Monitor| m.rect.bottom - m.rect.top;
    let small_clock = group.config == kage_skins::bundled::CLOCK_CONFIG && s.monitors.iter().any(|m| m.primary && height(m) < 1440);
    if !group.is_bundled() || small_clock { 100.0 } else { SkinEntry::scale_for(height(monitor)) }
}

fn alpha_for_item(item: i32) -> u8 {
    if item >= 10 { 1 } else { (255 - item.clamp(0, 9) * 230 / 9) as u8 }
}

fn item_for_alpha(alpha: u8) -> i32 {
    if alpha <= 1 { 10 } else { ((255.0 - alpha as f32) * 9.0 / 230.0).round().clamp(0.0, 9.0) as i32 }
}

/// Põe na tela tudo o que vem da configuração. Quem muda uma parte só chama a dela.
fn refresh(ui: &App, s: &State) {
    pictures::look_again();
    refresh_theme(ui, s);
    refresh_library(ui, s);
    refresh_monitors(ui, s);
    refresh_carousel(ui, s);
    refresh_adding(ui, s);
    refresh_performance(ui, s);
    refresh_skins(ui, s);
    refresh_open_skin(ui, s);
    refresh_bar(ui, s);
    if ui.get_dialog() == UPDATE_DIALOG {
        draw_banner(ui, s);
    }

    // Geral e sistema
    let general = &s.config.general;
    ui.set_start_with_windows(startup::is_enabled(&engine::exe_path()));
    ui.set_check_updates(general.check_updates);
    ui.set_tray_icon(general.tray_icon);
    ui.set_window_opening(general.center_window as i32);
    ui.set_data_path(kage_core::data_dir().display().to_string().into());
    ui.set_volume(general.volume.min(100).into());
    ui.set_desktop_picture(general.desktop_picture);
    ui.set_restart_after_lock(s.config.performance.restart_after_lock);
    let saver = &s.config.screen_saver;
    ui.set_saver_time(saver_index(saver.after_secs));
    ui.set_saver_lock(saver.lock_on_return);
    ui.set_saver_fade(saver.fade);
}

/// Posição na lista do tempo do protetor de tela; um valor escrito à mão cai no mais próximo.
fn saver_index(after: Option<u64>) -> i32 {
    let Some(secs) = after else { return 0 };
    let nearest = (1..SAVER_TIMES.len()).min_by_key(|&i| SAVER_TIMES[i].unwrap_or(0).abs_diff(secs));
    nearest.unwrap_or(0) as i32
}

/// Troca uma lista da tela só quando ela mudou: lista nova refaz tudo o que a mostra.
fn show_list<T: Clone + PartialEq + 'static>(shown: ModelRc<T>, rows: Vec<T>, set: impl FnOnce(ModelRc<T>)) {
    show_list_by(shown, rows, T::eq, set);
}

/// O mesmo, dizendo o que é um item igual: quem tem foto não pode ser comparado inteiro.
fn show_list_by<T: Clone + 'static>(shown: ModelRc<T>, rows: Vec<T>, same: impl Fn(&T, &T) -> bool, set: impl FnOnce(ModelRc<T>)) {
    if shown.row_count() != rows.len() || !shown.iter().zip(&rows).all(|(old, new)| same(&old, new)) {
        set(ModelRc::new(VecModel::from(rows)));
    }
}

/// Troca uma imagem da tela só quando ela é outra.
fn show_image(shown: Image, image: Image, set: impl FnOnce(Image)) {
    if !pictures::same_image(&shown, &image) {
        set(image);
    }
}

/// Troca a barra das páginas só quando ela mudou.
fn show_pages(shown: PageInfo, pages: PageInfo, set: impl FnOnce(PageInfo)) {
    if (shown.page, shown.pages, shown.total, &shown.summary) != (pages.page, pages.pages, pages.total, &pages.summary) {
        set(pages);
    }
}

impl MonitorItem {
    fn same(&self, other: &Self) -> bool {
        let place = |m: &Self| (m.number, m.x, m.y, m.w, m.h, m.primary, m.marked, m.has_thumb);
        let words = |m: &Self| (m.label.clone(), m.wallpaper_id.clone(), m.wallpaper_title.clone(), m.page);
        place(self) == place(other) && words(self) == words(other) && pictures::same_image(&self.thumb, &other.thumb)
    }
}

impl SkinChoice {
    fn same(&self, other: &Self) -> bool {
        let words = |c: &Self| [c.name.clone(), c.label.clone(), c.help.clone(), c.value.clone()];
        (self.kind, self.picked, words(self)) == (other.kind, other.picked, words(other)) && self.labels.iter().eq(other.labels.iter())
    }
}

impl PackSkin {
    fn same(&self, other: &Self) -> bool {
        (&self.name, &self.warning, self.has_preview, self.picked) == (&other.name, &other.warning, other.has_preview, other.picked)
            && pictures::same_image(&self.preview, &other.preview)
    }
}

impl BackdropItem {
    fn same(&self, other: &Self) -> bool {
        (&self.title, &self.subtitle, self.has_thumb, self.removable) == (&other.title, &other.subtitle, other.has_thumb, other.removable)
            && pictures::same_image(&self.thumb, &other.thumb)
    }
}

/// O tema e o fundo da janela (diálogo Tema).
fn refresh_theme(ui: &App, s: &State) {
    let cfg = &s.config;
    use_theme(ui, theme::is_dark(cfg.general.theme));
    ui.set_theme_choice(theme_index(cfg.general.theme));
    let (backdrop, has_backdrop) = image_or_empty(backdrop_source(s).map(|p| blurred_path(&p)));
    show_image(ui.get_backdrop_image(), backdrop, |image| ui.set_backdrop_image(image));
    ui.set_has_backdrop(has_backdrop);
    let dynamic = used_ids(s).first().and_then(|id| cfg.wallpaper(id)).map(thumbnail).unwrap_or_default();
    let mut backdrops = vec![
        BackdropItem {
            title: t("Padrão").into(),
            subtitle: t("Cor lisa do tema").into(),
            thumb: Image::default(),
            has_thumb: false,
            removable: false,
        },
        BackdropItem {
            title: t("Dinâmico").into(),
            subtitle: t("Adaptar ao wallpaper da tela").into(),
            thumb: dynamic.0,
            has_thumb: dynamic.1,
            removable: false,
        },
    ];
    for path in &cfg.general.backdrops {
        let (thumb, has_thumb) = image_or_empty(Some(small_path(path)));
        backdrops.push(BackdropItem {
            title: path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into(),
            subtitle: t("Imagem escolhida").into(),
            thumb,
            has_thumb,
            removable: true,
        });
    }
    show_list_by(ui.get_backdrops(), backdrops, BackdropItem::same, |list| ui.set_backdrops(list));
    ui.set_backdrop_choice(match &cfg.general.backdrop {
        Backdrop::Default => 0,
        Backdrop::Dynamic => 1,
        Backdrop::Image(p) => cfg.general.backdrops.iter().position(|b| b == p).map_or(0, |i| i as i32 + 2),
    });
}

/// Os wallpapers que passam pelo filtro e pela busca, em todas as páginas.
fn found_wallpapers(s: &State) -> Vec<&Wallpaper> {
    let search = search::Query::new(&s.search);
    // De uma página o endereço também serve: "youtube", o nome do site.
    let named = |w: &Wallpaper| search.matches(&w.title) || webpage::address(w).is_some_and(|a| search.matches(&a.url()));
    s.config.library.iter().filter(|w| kind_matches(s.filter, w.kind) && named(w)).collect()
}

/// A biblioteca: a página aberta, a barra das páginas e o menu à esquerda.
fn refresh_library(ui: &App, s: &State) {
    let cfg = &s.config;
    let used = used_ids(s);
    let found = found_wallpapers(s);
    let page = Page::new(s.page, found.len());
    let items = page.slice(&found).iter().map(|w| {
        let item = WallpaperItem {
            id: w.id.clone().into(),
            title: w.title.clone().into(),
            kind: kind_label(w).into(),
            page: webpage::index(w),
            in_use: used.contains(&w.id),
            ..Default::default()
        };
        (thumbnail_file(&w.id), item)
    });
    pictures::show(&ui.get_wallpapers(), Frame::Wallpaper, items, |list| ui.set_wallpapers(list));
    show_pages(ui.get_library_pages(), page.info(t("1 wallpaper"), "{} a {} de {} wallpapers"), |pages| ui.set_library_pages(pages));
    let count = |f: i32| cfg.library.iter().filter(|w| kind_matches(f, w.kind)).count() as i32;
    ui.set_filter(s.filter);
    ui.set_count_all(count(0));
    ui.set_count_video(count(1));
    ui.set_count_image(count(2));
    ui.set_count_gif(count(3));
    ui.set_count_web(count(4));
    ui.set_target_label(target_label(s).into());
    ui.set_ask_monitor(cfg.general.ask_monitor);
}

/// Os monitores (no diálogo das skins, marca onde a skin aberta está ligada).
fn refresh_monitors(ui: &App, s: &State) {
    let cfg = &s.config;
    let marked: Vec<String> = s
        .skin_open
        .as_deref()
        .map(|key| instances(s, key).iter().filter_map(|&i| skin_monitor(s, &cfg.skins.items[i]).map(|m| m.device.clone())).collect())
        .unwrap_or_default();
    let (mut left, mut top, mut right, mut bottom) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for m in &s.monitors {
        left = left.min(m.rect.left);
        top = top.min(m.rect.top);
        right = right.max(m.rect.right);
        bottom = bottom.max(m.rect.bottom);
    }
    let monitor_items: Vec<MonitorItem> = s
        .monitors
        .iter()
        .map(|m| {
            let id = match cfg.arrangement {
                Arrangement::PerScreen => cfg.screen_wallpaper(&m.device),
                _ => cfg.shared.as_deref(),
            };
            let wallpaper = id.and_then(|id| cfg.wallpaper(id));
            let (thumb, has_thumb) = wallpaper.map(thumbnail).unwrap_or_default();
            MonitorItem {
                number: m.number as i32,
                label: tf("Monitor {}", &[&m.number]).into(),
                x: m.rect.left as f32,
                y: m.rect.top as f32,
                w: (m.rect.right - m.rect.left) as f32,
                h: (m.rect.bottom - m.rect.top) as f32,
                primary: m.primary,
                wallpaper_id: wallpaper.map(|w| w.id.clone()).unwrap_or_default().into(),
                wallpaper_title: wallpaper.map(|w| w.title.clone()).unwrap_or_else(|| t("Sem wallpaper").into()).into(),
                page: wallpaper.map_or(0, webpage::index),
                thumb,
                has_thumb,
                marked: marked.iter().any(|d| d.eq_ignore_ascii_case(&m.device)),
            }
        })
        .collect();
    show_list_by(ui.get_monitors(), monitor_items, MonitorItem::same, |list| ui.set_monitors(list));
    let labels: Vec<SharedString> = s.monitors.iter().map(|m| tf("Monitor {}", &[&m.number]).into()).collect();
    show_list(ui.get_monitor_labels(), labels, |list| ui.set_monitor_labels(list));
    if !s.monitors.is_empty() {
        ui.set_map_x(left as f32);
        ui.set_map_y(top as f32);
        ui.set_map_w((right - left).max(1) as f32);
        ui.set_map_h((bottom - top).max(1) as f32);
    }
    ui.set_selected_monitor(s.selected as i32);
    ui.set_arrangement(match cfg.arrangement {
        Arrangement::PerScreen => 0,
        Arrangement::Span => 1,
        Arrangement::Duplicate => 2,
    });
    ui.set_fit(match cfg.fit {
        Fit::Fill => 0,
        Fit::Fit => 1,
        Fit::Stretch => 2,
    });
}

/// O carrossel. Os cards dele são a biblioteca inteira: só com o diálogo aberto.
fn refresh_carousel(ui: &App, s: &State) {
    let (cfg, c) = (&s.config, &s.config.carousel);
    ui.set_carousel_on(c.enabled);
    ui.set_carousel_note(carousel::note(c).into());
    ui.set_carousel_time(carousel::time_index(c.every_secs) as i32);
    ui.set_carousel_order(c.shuffle as i32);
    ui.set_carousel_which(c.only_chosen as i32);
    ui.set_carousel_picked(cfg.library.iter().filter(|w| c.chosen.contains(&w.id)).count() as i32);
    if ui.get_dialog() == CAROUSEL_DIALOG {
        let list = cfg.library.iter().map(|w| {
            let (title, page) = (w.title.clone().into(), webpage::index(w));
            let item = CarouselItem { title, page, picked: c.chosen.contains(&w.id), ..Default::default() };
            (thumbnail_file(&w.id), item)
        });
        pictures::show(&ui.get_carousel_items(), Frame::Pick, list, |list| ui.set_carousel_items(list));
        show_carousel_examples(ui, cfg);
    }
}

/// Os exemplos dos dois modos, com os primeiros wallpapers do carrossel que já têm foto. Sem dois deles, vão
/// cartões coloridos no lugar (um caminho que não existe).
fn show_carousel_examples(ui: &App, cfg: &Config) {
    let with_photo = |list: Vec<&Wallpaper>| list.into_iter().filter_map(|w| thumbnail_path(&w.id)).take(carousel::EXAMPLE).collect::<Vec<_>>();
    let mut photos = with_photo(cfg.carousel_pool());
    if photos.len() < 3 {
        photos = with_photo(cfg.library.iter().collect());
    }
    if photos.len() < 2 {
        photos = (0..carousel::EXAMPLE).map(|i| PathBuf::from(format!("exemplo-{i}"))).collect();
    }
    let rows = || photos.iter().map(|path| (path.clone(), CarouselItem { title: path.to_string_lossy().as_ref().into(), ..Default::default() }));
    let count = photos.len();
    if ui.get_carousel_screens().row_count() != count || ui.get_carousel_turns().row_count() == 0 {
        let turns = |shuffle| -> ModelRc<CarouselTurn> {
            let turns = kage_core::carousel_example(count, shuffle).into_iter();
            ModelRc::new(VecModel::from_iter(turns.map(|t| CarouselTurn { at: t.at as i32, passed: ModelRc::new(VecModel::from(t.passed)) })))
        };
        ui.set_carousel_turns(turns(false));
        ui.set_carousel_drawn(turns(true));
    }
    pictures::show(&ui.get_carousel_screens(), Frame::Exact(160, 90), rows(), |list| ui.set_carousel_screens(list));
    pictures::show(&ui.get_carousel_film(), Frame::Exact(54, 30), rows(), |list| ui.set_carousel_film(list));
    pictures::show(&ui.get_carousel_film_small(), Frame::Exact(36, 20), rows(), |list| ui.set_carousel_film_small(list));
}

/// As regras de desempenho.
fn refresh_performance(ui: &App, s: &State) {
    let p = &s.config.performance;
    ui.set_fullscreen_rule(rule_index(p.fullscreen));
    ui.set_focus_rule(rule_index(p.focus));
    ui.set_battery_rule(rule_index(p.battery));
    ui.set_saver_rule(rule_index(p.battery_saver));
    ui.set_remote_rule(rule_index(p.remote_desktop));
    ui.set_scope(if p.scope == Scope::All { 1 } else { 0 });
    ui.set_release_index(release_index(p.release_after_secs));
    let rules: Vec<AppRuleItem> = p
        .apps
        .iter()
        .map(|a| AppRuleItem {
            exe: a.exe.clone().into(),
            action: match a.action {
                AppAction::Pause => 0,
                AppAction::Ignore => 1,
                AppAction::Release => 2,
            },
        })
        .collect();
    show_list(ui.get_app_rules(), rules, |list| ui.set_app_rules(list));
}

/// As skins que passam pelo filtro e pela busca, em todas as páginas.
fn found_skins(s: &State) -> Vec<&SkinGroup> {
    s.groups.iter().filter(|g| group_matches(s, g)).collect()
}

/// A aba Skins: a página aberta, a barra das páginas e o menu à esquerda.
fn refresh_skins(ui: &App, s: &State) {
    let cfg = &s.config;
    ui.set_skins_enabled(cfg.skins.enabled);
    ui.set_active_skins(active_count(cfg) as i32);
    ui.set_max_skins(MAX_ACTIVE_SKINS as i32);

    // Skins tiradas da lista não entram nos contadores nem nos cards.
    let filters = skinlist::filters(&s.groups, cfg);
    let count = |f: &Filter| s.groups.iter().filter(|g| !cfg.is_hidden(&g.key) && f.matches(g, cfg)).count() as i32;
    ui.set_hidden_skins(s.groups.iter().filter(|g| cfg.is_hidden(&g.key)).count() as i32);
    let rows: Vec<NavCount> = filters.iter().map(|f| NavCount { label: f.label().into(), count: count(f), icon: f.icon() }).collect();
    show_list(ui.get_skin_filters(), rows, |list| ui.set_skin_filters(list));
    ui.set_skin_filter(filters.iter().position(|f| *f == s.skin_filter).unwrap_or(0) as i32);

    let found = found_skins(s);
    let page = Page::new(s.skin_page, found.len());
    let cards = page.slice(&found).iter().map(|g| {
        let screens = screens_label(s, &g.key);
        let card = SkinCard {
            key: g.key.clone().into(),
            name: g.name().into(),
            suite: g.suite.to_uppercase().into(),
            active: !screens.is_empty(),
            screens: screens.into(),
            favorite: cfg.is_favorite(&g.key),
            ..Default::default()
        };
        (skin_preview_path(&g.key), card)
    });
    pictures::show(&ui.get_skin_cards(), Frame::Skin, cards, |list| ui.set_skin_cards(list));
    show_pages(ui.get_skin_pages(), page.info(t("1 skin"), "{} a {} de {} skins"), |pages| ui.set_skin_pages(pages));
}

/// A skin aberta: o diálogo das telas e as configurações por tela.
fn refresh_open_skin(ui: &App, s: &State) {
    let cfg = &s.config;
    let Some(group) = s.skin_open.as_deref().and_then(|k| s.groups.iter().find(|g| g.key == k)) else { return };
    ui.set_skin_name(group.name().into());
    ui.set_skin_suite(group.suite.clone().into());
    let (preview, has_preview) = image_or_empty(Some(skin_preview_path(&group.key)));
    show_image(ui.get_skin_preview(), preview, |image| ui.set_skin_preview(image));
    ui.set_skin_has_preview(has_preview);
    let list = instances(s, &group.key);
    let labels: Vec<SharedString> = list
        .iter()
        .map(|&i| skin_monitor(s, &cfg.skins.items[i]).map_or(t("Tela").to_string(), |m| tf("Tela {}", &[&m.number])).into())
        .collect();
    show_list(ui.get_skin_instances(), labels, |list| ui.set_skin_instances(list));
    let current = s.skin_instance.min(list.len().saturating_sub(1));
    ui.set_skin_instance(current as i32);
    let Some(entry) = list.get(current).map(|&i| &cfg.skins.items[i]) else { return };
    ui.set_s_anchor(if entry.anchor == SkinAnchor::Centered { 0 } else { 1 });
    ui.set_s_height(entry.height_percent);
    ui.set_s_x(format!("{}", entry.x).into());
    ui.set_s_y(format!("{}", entry.y).into());
    let variants = kage_skins::rainmeter::variants(&entry.ini);
    let names: Vec<SharedString> =
        variants.iter().map(|v| v.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into()).collect();
    show_list(ui.get_s_variants(), names, |list| ui.set_s_variants(list));
    ui.set_s_variant(variants.iter().position(|v| *v == entry.ini).unwrap_or(0) as i32);
    ui.set_s_scale(entry.scale_factor() * 100.0);
    show_list_by(ui.get_s_options(), skin_options(s, entry), SkinChoice::same, |list| ui.set_s_options(list));
    ui.set_s_alpha(item_for_alpha(entry.alpha));
    ui.set_s_layer(LAYERS.iter().position(|l| *l == entry.layer).unwrap_or(4) as i32);
    ui.set_s_hover(HOVERS.iter().position(|h| *h == entry.on_hover).unwrap_or(0) as i32);
    ui.set_s_click(entry.click_through);
    ui.set_s_drag(entry.draggable);
    ui.set_s_keep(entry.keep_on_screen);
    ui.set_s_snap(entry.snap_edges);
    ui.set_s_save(entry.save_position);
}

/// As opções que a própria skin oferece (a cidade, a data), com o que o usuário já escolheu.
fn skin_options(s: &State, entry: &SkinEntry) -> Vec<SkinChoice> {
    let Ok(skin) = kage_skins::Skin::load_with(&entry.ini, s.skins_root(&entry.ini), kage_core::language().code(), &entry.vars) else {
        return Vec::new();
    };
    let options = skin.options().into_iter().map(|o| {
        let (kind, choices) = match o.kind {
            OptionKind::Text | OptionKind::Date => (0, Vec::new()),
            OptionKind::Choice(list) => (1, list),
            OptionKind::Toggle => (2, Vec::new()),
        };
        let labels: Vec<SharedString> = choices.iter().map(|(label, _)| label.into()).collect();
        SkinChoice {
            name: o.name.into(),
            label: o.label.into(),
            help: o.help.into(),
            kind,
            picked: match kind {
                1 => choices.iter().position(|(_, v)| *v == o.value).map_or(-1, |i| i as i32),
                _ => i32::from(o.value == "1"),
            },
            value: o.value.into(),
            labels: ModelRc::new(VecModel::from(labels)),
        }
    });
    options.collect()
}

/// A situação aberta na aba Barra de tarefas.
fn bar_scene(s: &State) -> Option<BarScene> {
    let scene = BarScene::from_index(s.bar_place.max(0) as usize)?;
    if scene == BarScene::BatterySaver && !kage_core::window::has_battery() { Some(BarScene::Desktop) } else { Some(scene) }
}

/// O monitor cuja aparência a aba mostra: o escolhido nela, se ainda está ligado, ou o principal.
fn bar_monitor(s: &State) -> Option<&monitors::Monitor> {
    let chosen = s.bar_monitor.as_deref().and_then(|id| s.monitors.iter().find(|m| m.device.eq_ignore_ascii_case(id)));
    chosen.or_else(|| s.monitors.iter().find(|m| m.primary)).or(s.monitors.first())
}

fn bar_monitor_id(s: &State) -> String {
    bar_monitor(s).map(|m| m.device.clone()).unwrap_or_default()
}

/// As situações que a aba muda: as de todos, ou as do monitor escolhido.
fn bar_scenes_mut(s: &mut State) -> &mut BarScenes {
    let id = bar_monitor_id(s);
    s.config.taskbar.on_mut(&id)
}

/// O wallpaper por trás da prévia: o do monitor que a aba mostra ou, com todas iguais, o primeiro à vista.
fn bar_wallpaper(s: &State) -> Option<String> {
    let own = bar_monitor(s).filter(|_| !s.config.taskbar.sync && s.config.arrangement == Arrangement::PerScreen);
    let own = own.and_then(|m| s.config.screen_wallpaper(&m.device)).map(str::to_string);
    own.or_else(|| used_ids(s).into_iter().next())
}

fn refresh_bar(ui: &App, s: &State) {
    let taskbar = &s.config.taskbar;
    let bar = taskbar.on(&bar_monitor_id(s));
    let rows = bar::rows(taskbar, bar, kage_core::window::has_battery(), s.monitors.len());
    // A bateria pode ter sido tirada com a página dela aberta: a tela e o que ela muda não podem divergir.
    let row = rows.iter().position(|r| r.scene == s.bar_place);
    let place = row.map_or(0, |_| s.bar_place);
    let row = row.unwrap_or(0);
    show_list(ui.get_bar_nav(), rows, |list| ui.set_bar_nav(list));
    ui.set_bar_row(row as i32);
    ui.set_bar_on(taskbar.enabled);
    ui.set_bar_sync(taskbar.sync);
    // Com muitos monitores, o nome inteiro não cabe na linha.
    let short = s.monitors.len() > 4;
    let name = |m: &monitors::Monitor| if short { m.number.to_string() } else { tf("Monitor {}", &[&m.number]) };
    let names: Vec<SharedString> = s.monitors.iter().map(|m| name(m).into()).collect();
    show_list(ui.get_bar_monitors(), names, |list| ui.set_bar_monitors(list));
    let at = bar_monitor(s).and_then(|now| s.monitors.iter().position(|m| m.device == now.device));
    ui.set_bar_monitor(at.unwrap_or(0) as i32);
    let scene = BarScene::from_index(place as usize).unwrap_or(BarScene::Desktop);
    let look = bar.look(scene);
    ui.set_bar_scene_on(bar.is_on(scene));
    ui.set_bar_look(bar::look_item(&look));
    ui.set_bar_style(look.style.index() as i32);
    ui.set_bar_peek(look.peek_button);
    ui.set_bar_line(look.line);
    let rules: Vec<BarWindowItem> =
        bar.mode(scene).map(|m| m.rules.iter().map(|r| bar::window_item(&r.window, &r.look, r.unfocused.as_ref())).collect()).unwrap_or_default();
    show_list(ui.get_bar_rules(), rules, |list| ui.set_bar_rules(list));
    let ignored: Vec<BarWindowItem> = taskbar.ignored.iter().map(|w| bar::window_item(w, &BarLook::default(), None)).collect();
    show_list(ui.get_bar_ignored(), ignored, |list| ui.set_bar_ignored(list));
    // Por trás da prévia, o wallpaper da tela. Até o quadro grande ficar pronto, a miniatura.
    let id = bar_wallpaper(s);
    let (picture, has_picture) = image_or_empty(id.as_deref().map(bar::picture_path));
    let (picture, has_picture) = match id.as_deref().filter(|_| !has_picture) {
        Some(id) => image_or_empty(thumbnail_path(id)),
        None => (picture, has_picture),
    };
    let (blurred, has_blurred) = image_or_empty(id.as_deref().map(bar::blur_path));
    show_image(ui.get_bar_blurred(), if has_blurred { blurred } else { picture.clone() }, |image| ui.set_bar_blurred(image));
    show_image(ui.get_bar_wallpaper(), picture, |image| ui.set_bar_wallpaper(image));
    ui.set_bar_has_wallpaper(has_picture);
}

/// O que muda sem ninguém mexer na aba: o subaplicativo e os outros programas da barra.
fn update_bar_status(ui: &App) {
    if ui.get_tab() != 2 || ui.get_settings_open() {
        return;
    }
    ui.set_bar_running(bar::is_running());
    ui.set_bar_resting(bar::is_resting());
    ui.set_bar_stuck(bar::is_stuck());
    ui.set_bar_usage(bar::usage().map(|u| usage_label(&u)).unwrap_or_default().into());
    ui.set_bar_no_effects(!bar::windows_effects());
    ui.set_bar_windows_11(kage_core::window::windows_build().0 >= kage_core::window::WINDOWS_11);
    ui.set_bar_rival(if ui.get_bar_on() { bar::rival().unwrap_or_default() } else { "" }.into());
}

fn update_engine_status(ui: &App) {
    update_bar_status(ui);
    // O que falta para as páginas pode ter sido instalado com a janela aberta.
    if ui.get_settings_open() || ui.get_dialog() == 1 {
        ui.set_web_ready(webpage::is_ready());
    }
    // A pessoa pode ter mudado na lista do Windows.
    if ui.get_settings_open() || ui.get_tab() == 2 {
        ui.set_start_with_windows(startup::is_enabled(&engine::exe_path()));
    }
    let running = engine::is_running();
    ui.set_engine_running(running);
    let usage = engine::usage().filter(|_| running);
    let memory = usage.map(|u| format!("{} MB", u.memory_mb)).unwrap_or_default();
    let cpu = usage.and_then(|u| u.cpu).map(percent).unwrap_or_default();
    ui.set_engine_detail(usage.map(|u| usage_label(&u)).unwrap_or_default().into());
    ui.set_engine_memory(memory.into());
    ui.set_engine_cpu(cpu.into());
}

/// "RAM 200 MB  ·  CPU 0,3%".
fn usage_label(usage: &engine::Usage) -> String {
    let memory = format!("RAM {} MB", usage.memory_mb);
    match usage.cpu {
        Some(cpu) => format!("{memory}  ·  CPU {}", percent(cpu)),
        None => memory,
    }
}

/// "0,3%". Abaixo de 10% vai com uma casa: tocando vídeo, o motor quase não passa de 1%.
fn percent(share: f32) -> String {
    let number = match share {
        s if s < 0.05 => "0".to_string(),
        s if s < 9.95 => format!("{s:.1}"),
        s => format!("{s:.0}"),
    };
    let number = if kage_core::language() == Language::En { number } else { number.replace('.', ",") };
    format!("{number}%")
}

fn show_toast(ui: &App, timer: &Timer, text: &str) {
    // Mudança que já se vê na tela não precisa de aviso.
    if text.is_empty() {
        return;
    }
    ui.set_toast(text.into());
    let weak = ui.as_weak();
    timer.start(TimerMode::SingleShot, Duration::from_millis(2600), move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_toast("".into());
        }
    });
}

/// O carrossel (ou a bandeja) trocou o wallpaper depois da última leitura: o que não foi mexido aqui
/// vem do disco, senão gravar uma opção qualquer traria o wallpaper anterior de volta.
fn keep_what_the_engine_put(mine: &mut Config, known: &Config, disk: &Config) {
    if mine.screens == known.screens && mine.shared == known.shared && mine.arrangement == known.arrangement {
        mine.screens = disk.screens.clone();
        mine.shared = disk.shared.clone();
    }
    if mine.carousel.changed_at == known.carousel.changed_at {
        mine.carousel.changed_at = disk.carousel.changed_at;
    }
    if mine.carousel.seen == known.carousel.seen {
        mine.carousel.seen = disk.carousel.seen.clone();
    }
    // O submenu da bandeja também liga a barra e troca o estilo dela.
    if mine.taskbar == known.taskbar {
        mine.taskbar = disk.taskbar.clone();
    }
}

/// Grava o config.json. Se o motor gravou algo depois da última leitura (skin arrastada), traz
/// a posição das skins do disco antes, para não desfazer o que o usuário fez na área de trabalho.
fn save(s: &mut State) -> Result<(), String> {
    if config_mtime() != s.known_mtime
        && let Ok(disk) = Config::load_from(&kage_core::config_path())
    {
        for entry in &mut s.config.skins.items {
            if let Some(d) = disk.skin(&entry.id) {
                (entry.x, entry.y, entry.anchor, entry.monitor) = (d.x, d.y, d.anchor, d.monitor.clone());
                // A nota e as tarefas são escritas na própria skin, e quem grava é o motor.
                if s.known.skin(&entry.id).is_some_and(|k| k.vars == entry.vars) {
                    entry.vars = d.vars.clone();
                }
            }
        }
        keep_what_the_engine_put(&mut s.config, &s.known, &disk);
    }
    let result = s.config.save();
    s.known = s.config.clone();
    s.known_mtime = config_mtime();
    result
}

/// A letra acabou de ser apertada (segurar não conta).
fn is_letter(event: &slint::winit_030::winit::event::WindowEvent, letter: &str) -> bool {
    use slint::winit_030::winit::{event::WindowEvent, keyboard::Key};
    let WindowEvent::KeyboardInput { event, .. } = event else { return false };
    event.state.is_pressed() && !event.repeat && matches!(&event.logical_key, Key::Character(typed) if typed.eq_ignore_ascii_case(letter))
}

/// Conta à interface onde o mouse (ou o dedo) apertou.
fn note_press(ui: &App, scale: f32, event: &slint::winit_030::winit::event::WindowEvent) {
    use slint::winit_030::winit::event::{ElementState, TouchPhase, WindowEvent};
    let pointer = ui.global::<Pointer>();
    let at = |x: f64, y: f64| {
        pointer.set_x(x as f32 / scale);
        pointer.set_y(y as f32 / scale);
    };
    match event {
        WindowEvent::CursorMoved { position, .. } => at(position.x, position.y),
        WindowEvent::MouseInput { state: ElementState::Pressed, .. } => pointer.set_presses(pointer.get_presses() + 1),
        // Rolou: o botão da dica saiu de baixo do mouse.
        WindowEvent::MouseWheel { .. } => ui.global::<Tips>().invoke_hush(),
        WindowEvent::Touch(touch) if touch.phase == TouchPhase::Started => {
            at(touch.location.x, touch.location.y);
            pointer.set_presses(pointer.get_presses() + 1);
        }
        _ => {}
    }
}

/// Onde a janela está, para o desenho em Configurações > Geral.
fn show_place(ui: &App, monitors: &[monitors::Monitor]) {
    let Some(spot) = place::spot(ui.window(), monitors) else { return };
    ui.set_window_spot(WindowSpot {
        monitor: spot.monitor as i32,
        x: spot.corner.0,
        y: spot.corner.1,
        w: spot.size.0,
        h: spot.size.1,
        center_x: spot.centered.0,
        center_y: spot.centered.1,
    });
}

/// Guarda o tamanho e a posição da janela, se mudaram.
fn remember_place(ui: &App, state: &Shared) {
    let before = state.borrow().config.window;
    let Some(place) = place::current(ui.window(), before) else { return };
    if before != Some(place) {
        keep_look(&mut state.borrow_mut(), |c| c.window = Some(place));
    }
}

/// Guarda como a barra da esquerda ficou, se mudou.
fn remember_menu(ui: &App, state: &Shared) {
    let menu = SideMenu { closed: ui.get_menu_closed(), width: ui.get_menu_width() };
    if state.borrow().config.side_menu != menu {
        keep_look(&mut state.borrow_mut(), |c| c.side_menu = menu);
    }
}

/// Grava só isto, por cima do que está no disco: é da janela, e o motor não precisa reler nada.
fn keep_look(s: &mut State, change: impl Fn(&mut Config)) {
    change(&mut s.config);
    let up_to_date = config_mtime() == s.known_mtime;
    let saved = Config::edit_file(&kage_core::config_path(), &change);
    // Se o motor gravou algo nesse meio-tempo, a data fica como estava e a janela relê o arquivo.
    if saved.is_ok() && up_to_date {
        s.known_mtime = config_mtime();
    }
}

/// Salva, avisa o motor e atualiza a tela.
fn commit(ui: &App, state: &Shared, timer: &Timer, message: &str) {
    let result = save(&mut state.borrow_mut()).and_then(|_| engine::reload());
    refresh(ui, &state.borrow());
    match result {
        Ok(()) => show_toast(ui, timer, message),
        Err(e) => show_toast(ui, timer, &tf("Não salvou: {}", &[&e])),
    }
}

/// Salva sem recarregar o motor (opções só da janela).
fn save_only(ui: &App, state: &Shared, timer: &Timer, message: &str) {
    let result = save(&mut state.borrow_mut());
    refresh(ui, &state.borrow());
    match result {
        Ok(()) => show_toast(ui, timer, message),
        Err(e) => show_toast(ui, timer, &tf("Não salvou: {}", &[&e])),
    }
}

/// Imagem que o motor faz em segundo plano: miniatura, prévia de skin ou fundo desfocado.
struct Draft {
    output: PathBuf,
    /// Refeita quando este arquivo é mais novo que ela. Sem ele, só quando falta.
    source: Option<PathBuf>,
    make: Box<dyn FnOnce(&Path) -> bool + Send>,
}

impl Draft {
    fn new(output: PathBuf, make: impl FnOnce(&Path) -> bool + Send + 'static) -> Self {
        Self { output, source: None, make: Box::new(make) }
    }

    fn is_needed(&self) -> bool {
        let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        match (modified(&self.output), self.source.as_deref().and_then(modified)) {
            (None, _) => true,
            (Some(done), Some(source)) => done < source,
            _ => false,
        }
    }
}

/// Quantas imagens o motor faz ao mesmo tempo.
const DRAFTS_TOGETHER: usize = 2;

/// Faz as que faltam, fora da linha da tela (até a conferência do que falta). Cada uma pronta entra
/// no card dela na hora.
fn spawn_drafts(ui: &App, drafts: Vec<Draft>) {
    let lines = drafts.len().min(DRAFTS_TOGETHER);
    let queue = Arc::new(Mutex::new(VecDeque::from(drafts)));
    for _ in 0..lines {
        let (queue, weak) = (queue.clone(), ui.as_weak());
        std::thread::spawn(move || {
            loop {
                let Some(draft) = queue.lock().ok().and_then(|mut q| q.pop_front()) else { return };
                if !draft.is_needed() || !(draft.make)(&draft.output) {
                    continue;
                }
                let (weak, output) = (weak.clone(), draft.output);
                let _ = slint::invoke_from_event_loop(move || {
                    pictures::changed(&output);
                    if let Some(ui) = weak.upgrade() {
                        refresh_soon(&ui);
                    }
                });
            }
        });
    }
}

/// Atualiza o resto da janela (diálogos, monitores) uma vez por leva, e não a cada imagem pronta.
fn refresh_soon(ui: &App) {
    thread_local! {
        static PLANNED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if PLANNED.replace(true) {
        return;
    }
    let weak = ui.as_weak();
    Timer::single_shot(Duration::from_millis(250), move || {
        PLANNED.set(false);
        if let Some(ui) = weak.upgrade() {
            ui.invoke_refresh_library();
        }
    });
}

/// As fotos da página seguinte, quando a tela sossegar: abrindo ou rolando, elas disputariam com as que
/// a pessoa está vendo.
fn plan_next_page(ui: &App) {
    thread_local! {
        static CALM: Timer = Timer::default();
    }
    let weak = ui.as_weak();
    CALM.with(|calm| {
        calm.start(TimerMode::SingleShot, CALM_AFTER, move || {
            if let Some(ui) = weak.upgrade() {
                ui.invoke_prepare_next_page();
            }
        });
    });
}

/// A miniatura de um wallpaper, se faltar.
fn thumbnail_draft(w: &Wallpaper) -> Draft {
    let input = w.path.clone();
    Draft::new(thumbnail_file(&w.id), move |out| engine::make_thumbnail(&input, out))
}

/// Gera as miniaturas que faltam (o motor faz o trabalho). As das páginas vão em outra fila: sem internet
/// cada uma espera um bom tempo, e as dos arquivos não podem ficar atrás delas.
fn spawn_thumbnails(ui: &App, s: &State) {
    let (pages, files): (Vec<&Wallpaper>, Vec<&Wallpaper>) = s.config.library.iter().partition(|w| w.kind == MediaKind::Web);
    spawn_drafts(ui, files.into_iter().map(thumbnail_draft).collect());
    if !pages.is_empty() && webpage::is_ready() {
        let pages = pages.into_iter().map(|w| (w.id.clone(), w.path.clone())).collect();
        s.jobs.shoot_pages(pages, false, files_notifier(ui));
    }
}

/// Prévia de cada skin, desenhada pelo motor; refeita quando o .ini muda.
fn spawn_skin_previews(ui: &App, s: &State) {
    let drafts = s.groups.iter().map(|g| {
        let ini = g.ini.clone();
        let draft = Draft::new(skin_preview_path(&g.key), move |out| engine::render_skin(&ini, out, None));
        Draft { source: Some(g.ini.clone()), ..draft }
    });
    spawn_drafts(ui, drafts.collect());
}

/// Versão desfocada do fundo atual e miniaturas das imagens de fundo, se faltarem.
fn spawn_backdrop(ui: &App, s: &State) {
    let blurred = backdrop_source(s).map(|source| {
        // A foto de uma página pode ser refeita, e o fundo vai atrás.
        let photo = Some(source.clone());
        Draft { source: photo, ..Draft::new(blurred_path(&source), move |out| engine::make_blurred(&source, out)) }
    });
    let small = s.config.general.backdrops.iter().map(|path| {
        let input = path.clone();
        Draft::new(small_path(path), move |out| engine::make_thumbnail(&input, out))
    });
    spawn_drafts(ui, blurred.into_iter().chain(small).collect());
}

/// O wallpaper por trás da prévia da barra.
fn spawn_bar_pictures(ui: &App, s: &State) {
    if let Some(id) = bar_wallpaper(s) {
        spawn_large_picture(ui, s, &id);
    }
}

/// Um quadro grande de um wallpaper, e o mesmo desfocado.
fn spawn_large_picture(ui: &App, s: &State, id: &str) {
    let Some(w) = s.config.wallpaper(id) else { return };
    // De uma página serve a miniatura: abri-la outra vez só para isto pesaria.
    let photo = Some(thumbnail_file(&w.id)).filter(|_| w.kind == MediaKind::Web);
    let (wallpaper, picture) = (photo.clone().unwrap_or_else(|| w.path.clone()), bar::picture_path(&w.id));
    // A desfocada sai por último: existindo ela, a outra também existe.
    let draft = Draft::new(bar::blur_path(&w.id), move |blurred| bar::make_pictures(&wallpaper, &picture, blurred));
    spawn_drafts(ui, vec![Draft { source: photo, ..draft }]);
}

/// Avisa a janela, de outra thread, que há resultado no canal dos arquivos.
fn files_notifier(ui: &App) -> impl Fn() + Send + 'static {
    let weak = ui.as_weak();
    move || {
        let weak = weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                ui.invoke_files_done();
            }
        });
    }
}

// ---------- adicionar ----------

/// Passos do modal "Adicionar" (veja add-dialog.slint).
const CHOOSING: i32 = 0;
const FILE_OVER: i32 = 1;
const WORKING: i32 = 2;
const FINISHED: i32 = 3;

/// Arquivo passando por cima da janela: o modal abre (ou já está aberto) e a área acende.
fn file_over(ui: &App, state: &Shared, path: &Path) {
    let is_media = kage_core::kind_of(path).is_some();
    let kind = match () {
        _ if skinpack::is_pack(path) => 1,
        _ if is_media => 0,
        // Uma pasta pode ser as duas coisas: vale a aba em que a pessoa está.
        _ if path.is_dir() => if ui.get_dialog() == 1 { ui.get_add_kind() } else { (ui.get_tab() == 1) as i32 },
        _ => return,
    };
    let Ok(mut s) = state.try_borrow_mut() else { return };
    // Com uma página ainda abrindo, outros arquivos entram na mesma lista.
    let joins = ui.get_add_step() == WORKING && ui.get_add_kind() == 0 && kind == 0;
    let ready = joins || matches!(ui.get_add_step(), CHOOSING | FINISHED) || s.adding.running == 0 && s.adding.pack.is_none();
    if !matches!(ui.get_dialog(), 0 | 1) || ui.get_add_busy() || !ready || ui.get_add_step() == FILE_OVER {
        return;
    }
    s.adding.opened_by_hover = ui.get_dialog() == 0;
    s.adding.dropped.clear();
    drop(s);
    ui.set_add_kind(kind);
    ui.set_add_step(FILE_OVER);
    ui.set_dialog(1);
}

/// O arquivo saiu de cima sem ser solto.
fn file_gone(ui: &App, state: &Shared) {
    if ui.get_add_step() == FILE_OVER {
        back_to_the_list(ui, state);
        if state.borrow().adding.opened_by_hover {
            ui.set_dialog(0);
        }
    }
}

/// O passo do modal sem nenhum arquivo por cima: a lista do que está entrando, se há, ou a escolha.
fn back_to_the_list(ui: &App, state: &Shared) {
    let working = state.borrow().adding.running > 0 && ui.get_add_kind() == 0;
    ui.set_add_step(if working { WORKING } else { CHOOSING });
}

fn files_dropped(ui: &App, state: &Shared, timer: &Timer) {
    let files = std::mem::take(&mut state.borrow_mut().adding.dropped);
    if ui.get_add_step() != FILE_OVER {
        return;
    }
    back_to_the_list(ui, state);
    if ui.get_add_kind() == 1 {
        match files.into_iter().find(|f| skinpack::is_pack(f) || f.is_dir()) {
            Some(pack) => open_pack(ui, state, pack),
            None => show_toast(ui, timer, t("Solte um pacote .rmskin, .zip ou uma pasta")),
        }
        return;
    }
    let mut media = Vec::new();
    for file in files {
        if file.is_dir() { media.extend(media_in(&file)) } else { media.push(file) }
    }
    add_paths(ui, state, timer, media);
}

/// Vídeos, imagens e GIFs de uma pasta, em ordem. Atalho de página, não: em pasta baixada ele costuma ser
/// propaganda do site.
fn media_in(folder: &Path) -> Vec<PathBuf> {
    let is_file = |p: &PathBuf| kage_core::kind_of(p).is_some_and(|k| k != MediaKind::Web);
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(folder).map(|entries| entries.flatten().map(|e| e.path()).filter(is_file).collect()).unwrap_or_default();
    files.sort();
    files
}

/// Volta o modal ao começo. Com arquivos ainda chegando, só as skins são largadas.
fn reset_adding(ui: &App, state: &Shared) {
    let mut s = state.borrow_mut();
    s.adding.pack = None;
    s.adding.installed.clear();
    if s.adding.running == 0 {
        s.adding.rows.set_vec(Vec::new());
        s.adding.ids.clear();
    }
    ui.set_page_address("".into());
    ui.set_page_warning("".into());
    ui.set_add_step(CHOOSING);
}

fn open_pack(ui: &App, state: &Shared, path: PathBuf) {
    reset_adding(ui, state);
    ui.set_add_kind(1);
    ui.set_add_busy(true);
    ui.set_dialog(1);
    let s = state.borrow();
    s.jobs.open_pack(path, s.skins_path.clone(), files_notifier(ui));
}

/// Desenha a prévia de cada skin do pacote que está sendo conferido.
fn spawn_pack_previews(ui: &App, pack: &skinpack::Pack) {
    let drafts = pack.skins.iter().map(|skin| {
        let (ini, root) = (skin.ini.clone(), pack.root.clone());
        Draft::new(skin.preview.clone(), move |out| engine::render_skin(&ini, out, Some(&root)))
    });
    spawn_drafts(ui, drafts.collect());
}

/// Miniaturas e skins do modal "Adicionar".
fn refresh_adding(ui: &App, s: &State) {
    for (row, id) in s.adding.ids.iter().enumerate() {
        if let (Some(id), Some(mut item)) = (id, s.adding.rows.row_data(row))
            && !item.has_thumb
        {
            (item.thumb, item.has_thumb) = image_or_empty(thumbnail_path(id));
            if item.has_thumb {
                s.adding.rows.set_row_data(row, item);
            }
        }
    }
    let skins: Vec<PackSkin> = match &s.adding.pack {
        Some(pack) => pack
            .skins
            .iter()
            .map(|k| {
                let (preview, has_preview) = image_or_empty(Some(k.preview.clone()));
                PackSkin { name: k.name().into(), preview, has_preview, picked: k.picked, warning: k.support.label().into() }
            })
            .collect(),
        None => s
            .adding
            .installed
            .iter()
            .filter_map(|key| s.groups.iter().find(|g| g.key == *key))
            .map(|g| {
                let (preview, has_preview) = image_or_empty(Some(skin_preview_path(&g.key)));
                PackSkin { name: g.name().into(), preview, has_preview, picked: false, warning: "".into() }
            })
            .collect(),
    };
    ui.set_pack_picked(skins.iter().filter(|k| k.picked).count() as i32);
    show_list_by(ui.get_pack_skins(), skins, PackSkin::same, |list| ui.set_pack_skins(list));
}

/// Leva os arquivos escolhidos para a pasta do Kage; cada um aparece na biblioteca ao chegar.
fn add_paths(ui: &App, state: &Shared, timer: &Timer, mut files: Vec<PathBuf>) {
    files.retain(|f| kage_core::kind_of(f).is_some());
    let (shortcuts, files): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| kage_core::kind_of(f) == Some(MediaKind::Web));
    let refused = if shortcuts.is_empty() { t("Nenhum vídeo, imagem ou GIF para adicionar") } else { add_shortcuts(ui, state, &shortcuts) };
    if !refused.is_empty() && (files.is_empty() || !shortcuts.is_empty()) {
        show_toast(ui, timer, refused);
    }
    if files.is_empty() {
        return;
    }
    let rows = files.iter().map(|file| {
        let kind = kage_core::kind_of(file).unwrap_or(MediaKind::Video);
        let size = std::fs::metadata(file).map(|m| size_label(m.len())).unwrap_or_default();
        AddItem {
            file: file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default().into(),
            note: format!("{} · {size}", kind_name(kind, 0)).into(),
            kind: match kind {
                MediaKind::Image => 1,
                MediaKind::Gif => 2,
                _ => 0,
            },
            ..Default::default()
        }
    });
    let first = open_rows(ui, state, rows.collect());
    state.borrow().jobs.add(files, first, files_notifier(ui));
}

/// Põe as páginas na biblioteca: o Kage guarda o endereço e o motor as abre uma vez, para a foto e o título.
fn add_pages(ui: &App, state: &Shared, pages: Vec<Address>) {
    let rows = pages.iter().map(|address| {
        let page = webpage::address_index(address);
        AddItem { file: webpage::shown(address).into(), note: kind_name(MediaKind::Web, page).into(), page, ..Default::default() }
    });
    let first = open_rows(ui, state, rows.collect());
    state.borrow().jobs.add_pages(pages, first, files_notifier(ui));
}

/// Atalhos de página soltos na janela: só o endereço entra, e o arquivo da pessoa fica onde está. Devolve por
/// que nenhum entrou, ou vazio.
fn add_shortcuts(ui: &App, state: &Shared, files: &[PathBuf]) -> &'static str {
    if !webpage::is_ready() {
        return webpage::problem(Failure::NoRuntime);
    }
    let (mut pages, mut refused) = (Vec::new(), "");
    for file in files {
        match web::read_shortcut(file) {
            None => refused = t("Esse atalho não é de uma página da internet"),
            Some(address) if pages.contains(&address) => {}
            Some(address) if has_page(&state.borrow(), &address) => refused = t("Essa página já está na sua biblioteca"),
            Some(address) => pages.push(address),
        }
    }
    if pages.is_empty() {
        return refused;
    }
    add_pages(ui, state, pages);
    ""
}

fn has_page(s: &State, address: &Address) -> bool {
    s.config.library.iter().any(|w| webpage::address(w).as_ref() == Some(address))
}

/// Mostra no modal o que está entrando. Devolve o número da primeira linha.
fn open_rows(ui: &App, state: &Shared, rows: Vec<AddItem>) -> usize {
    if state.borrow().adding.running == 0 {
        reset_adding(ui, state);
    }
    let mut s = state.borrow_mut();
    let first = s.adding.ids.len();
    for row in rows {
        s.adding.rows.push(row);
        s.adding.ids.push(None);
    }
    s.adding.running += 1;
    ui.set_add_items(ModelRc::from(s.adding.rows.clone()));
    ui.set_add_kind(0);
    ui.set_add_step(WORKING);
    ui.set_dialog(1);
    first
}

/// `page`: qual das páginas é (veja [`webpage::index`]).
fn kind_name(kind: MediaKind, page: i32) -> &'static str {
    match kind {
        MediaKind::Video => t("Vídeo"),
        MediaKind::Image => t("Imagem"),
        MediaKind::Gif => "GIF",
        MediaKind::Web if page == 2 => t("Vídeo do YouTube"),
        MediaKind::Web => t("Página da web"),
    }
}

/// O arquivo ou a página acabou de entrar na lista: grava, mostra a página da grade onde ele ficou e termina a
/// linha dele no modal, com o que `tell` tiver a dizer.
fn settle_row(ui: &App, s: &mut State, timer: &Timer, row: usize, path: &Path, tell: impl FnOnce(&mut AddItem)) -> Option<Wallpaper> {
    // O arquivo já mudou de pasta: grava logo onde ele está.
    if let Err(e) = save(s) {
        show_toast(ui, timer, &tf("Não salvou: {}", &[&e]));
    }
    let w = s.config.library.iter().find(|w| w.path == path).cloned()?;
    let mut item = s.adding.rows.row_data(row)?;
    (item.state, item.progress, item.name) = (2, 1.0, w.title.clone().into());
    tell(&mut item);
    s.adding.rows.set_row_data(row, item);
    s.adding.ids[row] = Some(w.id.clone());
    // Entra no fim da biblioteca: a página aberta passa a ser a dele. Com o modal já fechado a pessoa está
    // noutra coisa, e a grade não pode pular debaixo do mouse.
    if ui.get_dialog() == 1
        && let Some(place) = found_wallpapers(s).iter().position(|f| f.id == w.id) {
        s.page = place / pages::PER_PAGE;
    }
    Some(w)
}

/// A página se chama como o título dela, se ainda não ganhou outro nome. Devolve se mudou.
fn name_page(config: &mut Config, id: &str, title: &str) -> bool {
    let Some(w) = config.library.iter_mut().find(|w| w.id == id) else { return false };
    let Some(address) = webpage::address(w).filter(|a| w.title == kage_core::address_name(a)) else { return false };
    let title = kage_core::page_title(title, &address);
    let changed = w.title != title;
    w.title = title;
    changed
}

/// Tira o wallpaper da tela, se estiver em alguma, e depois da biblioteca. Ele só some da lista
/// quando o arquivo de fato saiu da pasta do Kage.
fn leave_library(ui: &App, state: &Shared, timer: &Timer, id: &str, how: Leave) {
    let (wallpaper, was_on_screen) = {
        let mut s = state.borrow_mut();
        let Some(w) = s.config.wallpaper(id).cloned() else { return };
        // Dois cliques seguidos: o primeiro já está cuidando dele.
        if !s.leaving.insert(id.to_string()) {
            return;
        }
        (w, s.config.take_off_screens(id))
    };
    if was_on_screen {
        commit(ui, state, timer, &tf("Tirando {} da tela…", &[&wallpaper.title]));
        spawn_backdrop(ui, &state.borrow());
    }
    state.borrow().jobs.leave(&wallpaper, how, files_notifier(ui));
}

/// Resultados das threads dos arquivos.
fn files_done(ui: &App, state: &Shared, timer: &Timer) {
    loop {
        let Ok(done) = state.borrow().jobs.receiver.try_recv() else { return };
        match done {
            Done::Copying { row, share } => {
                let s = state.borrow();
                if let Some(mut item) = s.adding.rows.row_data(row) {
                    (item.state, item.progress) = (1, share);
                    s.adding.rows.set_row_data(row, item);
                }
            }
            Done::Added { row, path, origin } => {
                let stayed = origin.is_none() && !kage_core::library::owns(&path, &kage_core::library::dir());
                {
                    let mut s = state.borrow_mut();
                    match origin {
                        Some(origin) => s.config.add_moved(&path, &origin),
                        None => {
                            s.config.add_file(&path);
                        }
                    }
                    let entered = settle_row(ui, &mut s, timer, row, &path, |item| {
                        if stayed {
                            item.note = t("Em uso: ficou na pasta de origem").into();
                        }
                    });
                    if let Some(w) = entered {
                        spawn_drafts(ui, vec![thumbnail_draft(&w)]);
                    }
                }
                refresh(ui, &state.borrow());
            }
            Done::OpeningPage { row } => {
                let s = state.borrow();
                if let Some(mut item) = s.adding.rows.row_data(row) {
                    item.state = 1;
                    s.adding.rows.set_row_data(row, item);
                }
            }
            Done::PageAdded { row, path, title } => {
                {
                    let mut s = state.borrow_mut();
                    let id = s.config.add_file(&path).map(|w| w.id.clone());
                    if let (Some(id), Some(title)) = (id, &title) {
                        name_page(&mut s.config, &id, title);
                    }
                    settle_row(ui, &mut s, timer, row, &path, |item| {
                        if title.is_none() {
                            item.problem = t("Entrou sem foto: a página não abriu agora.").into();
                        }
                    });
                }
                refresh(ui, &state.borrow());
            }
            Done::PageRefused { row, reason } => {
                let s = state.borrow();
                if let Some(mut item) = s.adding.rows.row_data(row) {
                    (item.state, item.problem) = (3, reason.as_str().into());
                    s.adding.rows.set_row_data(row, item);
                }
                // Com o modal aberto, o motivo está na linha dela.
                if ui.get_dialog() != 1 {
                    show_toast(ui, timer, &reason);
                }
            }
            Done::PageShot { id, asked, shot } => {
                let mut s = state.borrow_mut();
                s.shooting.remove(&id);
                // Saiu da biblioteca enquanto abria.
                if s.config.wallpaper(&id).is_none() {
                    let _ = std::fs::remove_file(thumbnail_file(&id));
                    continue;
                }
                match shot {
                    Ok(title) => {
                        let renamed = name_page(&mut s.config, &id, &title);
                        drop(s);
                        pictures::changed(&thumbnail_file(&id));
                        if renamed {
                            save_only(ui, state, timer, "");
                        } else {
                            refresh(ui, &state.borrow());
                        }
                        spawn_backdrop(ui, &state.borrow());
                    }
                    Err(why) if asked => show_toast(ui, timer, webpage::problem(why)),
                    Err(_) => {}
                }
            }
            Done::PagesCleared(done) => {
                ui.set_clearing_pages(false);
                show_toast(ui, timer, if done { t("Dados das páginas apagados") } else { t("Uma página ainda está aberta. Tente de novo daqui a pouco.") });
            }
            Done::AddFinished { added, kept } => {
                let running = {
                    let mut s = state.borrow_mut();
                    s.adding.running = s.adding.running.saturating_sub(1);
                    s.adding.running
                };
                if running == 0 && ui.get_add_step() == WORKING && ui.get_add_kind() == 0 {
                    ui.set_add_entered(state.borrow().adding.ids.iter().flatten().count() as i32);
                    ui.set_add_step(FINISHED);
                }
                // Com o modal fechado, um aviso no canto conta que acabou.
                if ui.get_dialog() != 1 && added > 0 {
                    let note = match kept {
                        0 => t("Clique num deles para aplicar.").to_string(),
                        n => tf("{} não pôde sair da pasta de origem e ficou nela.", &[&n]),
                    };
                    let entered = if added == 1 { t("1 wallpaper na biblioteca.").to_string() } else { tf("{} wallpapers na biblioteca.", &[&added]) };
                    show_toast(ui, timer, &format!("{entered} {note}"));
                }
            }
            Done::PackOpened(result) => {
                ui.set_add_busy(false);
                // Fechou o modal enquanto abria: o pacote é largado.
                if ui.get_dialog() != 1 || ui.get_add_kind() != 1 {
                    continue;
                }
                match result {
                    Ok(pack) => {
                        let count = if pack.skins.len() == 1 { t("1 skin").into() } else { tf("{} skins", &[&pack.skins.len()]) };
                        let note = if pack.author.is_empty() { count } else { tf("{} · por {}", &[&count, &pack.author]) };
                        ui.set_pack_name(pack.name.clone().into());
                        ui.set_pack_note(note.into());
                        spawn_pack_previews(ui, &pack);
                        state.borrow_mut().adding.pack = Some(pack);
                        refresh_adding(ui, &state.borrow());
                        ui.set_add_step(WORKING);
                    }
                    Err(message) => show_toast(ui, timer, &message),
                }
            }
            Done::PackInstalled(result) => {
                ui.set_add_busy(false);
                match result {
                    Ok(configs) => {
                        {
                            let mut s = state.borrow_mut();
                            s.groups = skinlist::groups(skinhome::installed(&s.skins_path, s.rainmeter_path.as_deref()));
                            let keys: Vec<String> = configs.iter().map(|c| skin_key(c)).collect();
                            for key in &keys {
                                s.config.set_hidden(key, false);
                            }
                            s.adding.installed = keys;
                        }
                        // Uma skin que já estava ligada pode ter mudado: o motor lê de novo.
                        commit(ui, state, timer, "");
                        spawn_skin_previews(ui, &state.borrow());
                        ui.set_add_step(FINISHED);
                    }
                    Err(message) => {
                        ui.set_add_step(CHOOSING);
                        show_toast(ui, timer, &message);
                    }
                }
            }
            Done::Left { id, message } => {
                let _ = std::fs::remove_file(kage_core::thumbnails_dir().join(format!("{id}.jpg")));
                let on_screen = {
                    let mut s = state.borrow_mut();
                    s.leaving.remove(&id);
                    // Reaplicado enquanto saía: também deixa a tela.
                    let on_screen = s.config.take_off_screens(&id);
                    s.config.remove(&id);
                    on_screen
                };
                if on_screen {
                    commit(ui, state, timer, &message);
                } else {
                    save_only(ui, state, timer, &message);
                }
            }
            Done::Failed { id, message } => {
                state.borrow_mut().leaving.remove(&id);
                show_toast(ui, timer, &message);
            }
        }
    }
}

fn open_in_explorer(path: &Path, select: bool) {
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new("explorer");
    if select {
        // O Explorer só aceita o caminho entre aspas colado no "/select,".
        command.raw_arg(format!("/select,\"{}\"", path.display()));
    } else {
        command.arg(path);
    }
    let _ = command.spawn();
}

/// Abre um endereço no navegador da pessoa.
fn open_address(url: &str) {
    let url = windows_core::HSTRING::from(url);
    unsafe { ShellExecuteW(None, windows_core::w!("open"), &url, None, None, SW_SHOWNORMAL) };
}

fn size_label(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b => format!("{} KB", b / 1024),
    }
}

/// Liga cada evento da tela à configuração.
fn wire(ui: &App, state: &Shared, timer: &Rc<Timer>) {
    macro_rules! handler {
        ($on:ident, |$ui:ident, $state:ident, $timer:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let weak = ui.as_weak();
            let $state = state.clone();
            let $timer = timer.clone();
            ui.$on(move |$($arg: $ty),*| {
                let Some($ui) = weak.upgrade() else { return };
                let _ = (&$ui, &$state, &$timer);
                $body
            });
        }};
    }

    handler!(on_refresh_library, |ui, state, timer| {
        refresh(&ui, &state.borrow());
    });
    handler!(on_menu_changed, |ui, state, timer| {
        remember_menu(&ui, &state);
    });
    // Arrastando a janela ou deslizando a barra, a largura muda a cada quadro: as fotos esperam parar.
    let sized = Timer::default();
    let first_size = Cell::new(true);
    ui.on_cards_sized(move |width| {
        if first_size.replace(false) {
            pictures::set_card(width);
        } else {
            sized.start(TimerMode::SingleShot, CARDS_SETTLE, move || pictures::set_card(width));
        }
    });
    handler!(on_library_at, |ui, state, timer, first: i32, count: i32| {
        pictures::prepare(&ui.get_wallpapers(), first, count);
        plan_next_page(&ui);
    });
    handler!(on_skins_at, |ui, state, timer, first: i32, count: i32| {
        pictures::prepare(&ui.get_skin_cards(), first, count);
        plan_next_page(&ui);
    });
    handler!(on_prepare_next_page, |ui, state, timer| {
        let s = state.borrow();
        if ui.get_tab() == 1 {
            let found = found_skins(&s);
            let next = Page::new(s.skin_page, found.len()).next(&found);
            pictures::ahead(Frame::Skin, next.iter().map(|g| skin_preview_path(&g.key)));
        } else {
            let found = found_wallpapers(&s);
            let next = Page::new(s.page, found.len()).next(&found);
            pictures::ahead(Frame::Wallpaper, next.iter().map(|w| thumbnail_file(&w.id)));
        }
    });

    // ---------- moldura própria ----------

    handler!(on_drag_window, |ui, state, timer| {
        frame::press_title(ui.window());
    });

    handler!(on_minimize_window, |ui, state, timer| {
        ui.window().set_minimized(true);
    });

    handler!(on_toggle_maximize, |ui, state, timer| {
        frame::toggle_maximize(ui.window());
    });

    handler!(on_close_window, |ui, state, timer| {
        remember_place(&ui, &state);
        // Com o seletor de cor aberto, a barra não pode ficar com a cor que não foi aplicada.
        ui.invoke_forget_bar_color();
        let _ = slint::quit_event_loop();
    });

    handler!(on_set_window_opening, |ui, state, timer, choice: i32| {
        let center = choice == 1;
        state.borrow_mut().config.general.center_window = center;
        if center {
            place::center(ui.window(), &monitors::enumerate());
            remember_place(&ui, &state);
        }
        save_only(&ui, &state, &timer, if center { t("O Kage abre no meio da tela") } else { t("O Kage abre onde você deixar") });
    });

    handler!(on_center_window, |ui, state, timer| {
        place::center(ui.window(), &monitors::enumerate());
        remember_place(&ui, &state);
        show_toast(&ui, &timer, t("Janela no meio da tela"));
    });

    handler!(on_reset_window, |ui, state, timer| {
        place::reset(ui.window(), (ui.get_default_width(), ui.get_default_height()), &monitors::enumerate());
        remember_place(&ui, &state);
        show_toast(&ui, &timer, t("Janela de volta ao padrão, no meio da tela"));
    });

    handler!(on_resize_window, |ui, state, timer, edge: i32| {
        frame::start_resize(ui.window(), edge);
    });

    handler!(on_open_color_settings, |ui, state, timer| {
        let _ = std::process::Command::new("explorer").arg("ms-settings:colors").spawn();
    });

    // ---------- biblioteca ----------

    handler!(on_pick_wallpaper, |ui, state, timer, id: SharedString| {
        let ask = {
            let s = state.borrow();
            s.monitors.len() > 1 && s.config.general.ask_monitor
        };
        if ask {
            ask_where(&ui, &mut state.borrow_mut(), &id);
            return;
        }
        let message = apply_directly(&mut state.borrow_mut(), &id);
        ui.set_dialog(0);
        commit(&ui, &state, &timer, &message);
        spawn_backdrop(&ui, &state.borrow());
    });

    handler!(on_close_use, |ui, state, timer| {
        state.borrow_mut().pending = None;
        // Veio do "Usar" de um arquivo recém-adicionado: volta para a lista deles.
        let from_adding = ui.get_add_kind() == 0 && ui.get_add_step() == FINISHED;
        ui.set_dialog(if from_adding { 1 } else { 0 });
    });

    // ---------- adicionar ----------

    handler!(on_add_again, |ui, state, timer| {
        reset_adding(&ui, &state);
    });

    handler!(on_add_page, |ui, state, timer, text: SharedString| {
        if text.trim().is_empty() {
            return;
        }
        match Address::parse(&text) {
            None => ui.set_page_warning(t("Esse endereço não é de uma página. Confira e tente de novo.").into()),
            Some(address) if has_page(&state.borrow(), &address) => ui.set_page_warning(t("Essa página já está na sua biblioteca").into()),
            Some(address) => add_pages(&ui, &state, vec![address]),
        }
    });

    handler!(on_install_web, |ui, state, timer| {
        open_address(webpage::INSTALLER);
    });

    handler!(on_rename_added, |ui, state, timer, row: i32, text: SharedString| {
        let title = text.trim().to_string();
        let mut s = state.borrow_mut();
        let Some(Some(id)) = s.adding.ids.get(row as usize).cloned() else { return };
        if title.is_empty() {
            return;
        }
        if let Some(w) = s.config.library.iter_mut().find(|w| w.id == id) {
            w.title = title;
        }
        let _ = save(&mut s);
    });

    handler!(on_use_added, |ui, state, timer, row: i32| {
        let Some(Some(id)) = state.borrow().adding.ids.get(row as usize).cloned() else { return };
        refresh(&ui, &state.borrow());
        if state.borrow().monitors.len() > 1 {
            ask_where(&ui, &mut state.borrow_mut(), &id);
        } else {
            ui.invoke_pick_wallpaper(id.into());
        }
    });

    handler!(on_add_pack, |ui, state, timer| {
        let file = rfd::FileDialog::new().set_title(t("Escolher pacote de skins")).add_filter(t("Pacotes de skins"), &["rmskin", "zip"]).pick_file();
        if let Some(file) = file {
            open_pack(&ui, &state, file);
        }
    });

    handler!(on_add_pack_folder, |ui, state, timer| {
        if let Some(folder) = rfd::FileDialog::new().set_title(t("Escolher a pasta da skin")).pick_folder() {
            open_pack(&ui, &state, folder);
        }
    });

    handler!(on_toggle_pack_skin, |ui, state, timer, row: i32| {
        if let Some(skin) = state.borrow_mut().adding.pack.as_mut().and_then(|p| p.skins.get_mut(row as usize)) {
            skin.picked = !skin.picked;
        }
        refresh_adding(&ui, &state.borrow());
    });

    handler!(on_install_pack, |ui, state, timer| {
        if ui.get_add_busy() {
            return;
        }
        let Some(pack) = state.borrow_mut().adding.pack.take() else { return };
        ui.set_add_busy(true);
        let s = state.borrow();
        s.jobs.install_pack(pack, s.skins_path.clone(), files_notifier(&ui));
    });

    handler!(on_use_pack_skin, |ui, state, timer, row: i32| {
        let key = state.borrow().adding.installed.get(row as usize).cloned();
        if let Some(key) = key {
            ui.invoke_open_skin(key.into());
        }
    });

    // ---------- carrossel ----------

    handler!(on_set_carousel_on, |ui, state, timer, on: bool| {
        let message = {
            let mut s = state.borrow_mut();
            s.config.carousel.enabled = on;
            s.config.carousel.changed_at = kage_core::unix_now();
            // Ligado com a tela vazia: já começa pelo primeiro.
            if on && s.config.current_wallpaper().is_none() {
                next_in_carousel(&mut s);
            }
            match on {
                true => tf("Carrossel ligado: troca a cada {}", &[&carousel::time_label(carousel::time_index(s.config.carousel.every_secs))]),
                false => t("Carrossel desligado").to_string(),
            }
        };
        commit(&ui, &state, &timer, &message);
    });

    handler!(on_set_carousel_time, |ui, state, timer, index: i32| {
        {
            let c = &mut state.borrow_mut().config.carousel;
            c.every_secs = carousel::TIMES[index.clamp(0, carousel::TIMES.len() as i32 - 1) as usize].0;
            c.changed_at = kage_core::unix_now();
        }
        commit(&ui, &state, &timer, "");
    });

    handler!(on_set_carousel_order, |ui, state, timer, index: i32| {
        {
            let c = &mut state.borrow_mut().config.carousel;
            c.shuffle = index == 1;
            c.seen.clear();
        }
        commit(&ui, &state, &timer, "");
    });

    handler!(on_set_carousel_which, |ui, state, timer, index: i32| {
        state.borrow_mut().config.carousel.only_chosen = index == 1;
        commit(&ui, &state, &timer, "");
    });

    handler!(on_toggle_carousel_item, |ui, state, timer, index: i32| {
        {
            let mut s = state.borrow_mut();
            let Some(id) = s.config.library.get(index as usize).map(|w| w.id.clone()) else { return };
            let chosen = &mut s.config.carousel.chosen;
            match chosen.iter().position(|c| *c == id) {
                Some(at) => {
                    chosen.remove(at);
                }
                None => chosen.push(id),
            }
        }
        commit(&ui, &state, &timer, "");
    });

    handler!(on_next_in_carousel, |ui, state, timer| {
        let changed = next_in_carousel(&mut state.borrow_mut());
        commit(&ui, &state, &timer, if changed { "" } else { t("Não há outro wallpaper para trocar") });
        spawn_backdrop(&ui, &state.borrow());
    });

    handler!(on_swap_wallpaper, |ui, state, timer| {
        ui.set_dialog(0);
        ui.set_settings_open(false);
        ui.set_tab(0);
        let s = state.borrow();
        let place = match (s.config.arrangement, s.monitors.get(s.selected)) {
            (Arrangement::PerScreen, Some(m)) if s.monitors.len() > 1 => tf("Clique no wallpaper que vai para o monitor {}", &[&m.number]),
            _ => t("Clique no wallpaper que vai para a tela").into(),
        };
        show_toast(&ui, &timer, &place);
    });

    handler!(on_clear_monitor, |ui, state, timer| {
        let message = {
            let mut s = state.borrow_mut();
            match (s.config.arrangement, s.monitors.get(s.selected).cloned()) {
                (Arrangement::PerScreen, Some(m)) => {
                    s.config.assign(&m.device, None);
                    tf("Monitor {} sem wallpaper", &[&m.number])
                }
                _ => {
                    s.config.clear_wallpapers();
                    t("Monitores sem wallpaper").to_string()
                }
            }
        };
        commit(&ui, &state, &timer, &message);
    });

    handler!(on_apply_to_monitor, |ui, state, timer, index: i32| {
        let message = {
            let mut s = state.borrow_mut();
            let (Some(id), Some(monitor)) = (s.pending.take(), s.monitors.get(index as usize).cloned()) else { return };
            let all = devices(&s);
            s.config.put_on_screen(&all, &monitor.device, &id);
            s.config.carousel.changed_at = kage_core::unix_now();
            s.selected = index as usize;
            tf("{} no monitor {}", &[&title_of(&s, &id), &monitor.number])
        };
        ui.set_dialog(0);
        commit(&ui, &state, &timer, &message);
        spawn_backdrop(&ui, &state.borrow());
    });

    handler!(on_apply_to_all, |ui, state, timer, mode: i32| {
        let message = {
            let mut s = state.borrow_mut();
            let Some(id) = s.pending.take() else { return };
            s.config.arrangement = if mode == 1 { Arrangement::Span } else { Arrangement::Duplicate };
            s.config.shared = Some(id.clone());
            s.config.carousel.changed_at = kage_core::unix_now();
            let how = if mode == 1 { t("atravessando todos os monitores") } else { t("em todos os monitores") };
            format!("{} {how}", title_of(&s, &id))
        };
        ui.set_dialog(0);
        commit(&ui, &state, &timer, &message);
        spawn_backdrop(&ui, &state.borrow());
    });

    handler!(on_set_ask_monitor, |ui, state, timer, ask: bool| {
        state.borrow_mut().config.general.ask_monitor = ask;
        save_only(&ui, &state, &timer, if ask { t("Vai perguntar o monitor") } else { t("Aplica direto no último monitor") });
    });

    handler!(on_remove_wallpaper, |ui, state, timer, id: SharedString| {
        leave_library(&ui, &state, &timer, &id, Leave::Back);
    });

    handler!(on_trash_wallpaper, |ui, state, timer, id: SharedString| {
        leave_library(&ui, &state, &timer, &id, Leave::Trash);
    });

    handler!(on_files_done, |ui, state, timer| {
        files_done(&ui, &state, &timer);
    });

    handler!(on_reveal_wallpaper, |ui, state, timer, id: SharedString| {
        match state.borrow().config.wallpaper(&id).map(|w| w.path.clone()) {
            Some(path) if path.exists() => open_in_explorer(&path, true),
            _ => show_toast(&ui, &timer, t("O arquivo não está mais nesse lugar")),
        }
    });

    handler!(on_about_wallpaper, |ui, state, timer, id: SharedString| {
        let s = state.borrow();
        let Some(w) = s.config.wallpaper(&id) else { return };
        let (thumb, has_thumb) = thumbnail(w);
        ui.set_about_title(w.title.clone().into());
        ui.set_about_kind(kind_name(w.kind, webpage::index(w)).into());
        ui.set_about_page(webpage::index(w));
        ui.set_about_address(webpage::address(w).map(|a| webpage::shown(&a)).unwrap_or_default().into());
        let size = std::fs::metadata(&w.path).map(|m| size_label(m.len())).unwrap_or_else(|_| t("arquivo não encontrado").into());
        ui.set_about_size(size.into());
        ui.set_about_path(w.path.display().to_string().into());
        ui.set_about_thumb(thumb);
        ui.set_about_has_thumb(has_thumb);
        ui.set_dialog(4);
    });

    handler!(on_preview_wallpaper, |ui, state, timer, id: SharedString| {
        let s = state.borrow();
        let w = s.config.wallpaper(&id);
        match w.map(|w| w.path.clone()) {
            // A página abre pelo endereço que o Kage leu e conferiu, e não pelo arquivo.
            Some(path) if path.exists() && let Some(address) = w.and_then(webpage::address) => open_address(&address.url()),
            // Abre no programa padrão do Windows para esse tipo de arquivo.
            Some(path) if path.exists() => open_in_explorer(&path, false),
            _ => show_toast(&ui, &timer, t("O arquivo não está mais nesse lugar")),
        }
    });

    handler!(on_customize_wallpaper, |ui, state, timer, id: SharedString| {
        let mut s = state.borrow_mut();
        let Some(w) = s.config.wallpaper(&id).cloned() else { return };
        s.menu_target = Some(id.to_string());
        ui.set_about_title(w.title.clone().into());
        ui.set_look_speed(w.look.speed);
        ui.set_look_brightness(w.look.brightness);
        ui.set_look_contrast(w.look.contrast);
        ui.set_look_saturation(w.look.saturation);
        ui.set_about_page(webpage::index(&w));
        // A velocidade é do vídeo e do GIF; de uma página qualquer, ninguém a muda.
        ui.set_look_moves(w.kind != MediaKind::Image && webpage::index(&w) != 1);
        ui.set_dialog(5);
    });

    handler!(on_set_look, |ui, state, timer, field: SharedString, value: f32| {
        let value = value.round();
        let message = {
            let mut s = state.borrow_mut();
            let Some(id) = s.menu_target.clone() else { return };
            let Some(w) = s.config.library.iter_mut().find(|w| w.id == id) else { return };
            let (slot, label) = match field.as_str() {
                "speed" => (&mut w.look.speed, t("Velocidade")),
                "brightness" => (&mut w.look.brightness, t("Brilho")),
                "contrast" => (&mut w.look.contrast, t("Contraste")),
                _ => (&mut w.look.saturation, t("Saturação")),
            };
            *slot = value;
            format!("{label}: {value}%")
        };
        let look = state.borrow().menu_target.clone().and_then(|id| state.borrow().config.wallpaper(&id).map(|w| w.look));
        if let Some(look) = look {
            ui.set_look_speed(look.speed);
            ui.set_look_brightness(look.brightness);
            ui.set_look_contrast(look.contrast);
            ui.set_look_saturation(look.saturation);
        }
        commit(&ui, &state, &timer, &message);
    });

    handler!(on_reset_look, |ui, state, timer| {
        {
            let mut s = state.borrow_mut();
            let Some(id) = s.menu_target.clone() else { return };
            let Some(w) = s.config.library.iter_mut().find(|w| w.id == id) else { return };
            w.look = Look::default();
        }
        let look = Look::default();
        ui.set_look_speed(look.speed);
        ui.set_look_brightness(look.brightness);
        ui.set_look_contrast(look.contrast);
        ui.set_look_saturation(look.saturation);
        commit(&ui, &state, &timer, t("Ajustes do wallpaper restaurados"));
    });

    handler!(on_share_wallpaper, |ui, state, timer, id: SharedString| {
        let Some(path) = state.borrow().config.wallpaper(&id).map(|w| w.path.clone()) else { return };
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let Some(target) = rfd::FileDialog::new().set_title(t("Salvar uma cópia do wallpaper")).set_file_name(&name).save_file()
        else {
            return;
        };
        match std::fs::copy(&path, &target) {
            Ok(_) => show_toast(&ui, &timer, &tf("Cópia salva em {}", &[&target.display()])),
            Err(e) => show_toast(&ui, &timer, &tf("Não copiou: {}", &[&e])),
        }
    });

    handler!(on_copy_address, |ui, state, timer, id: SharedString| {
        let Some(address) = state.borrow().config.wallpaper(&id).and_then(webpage::address) else { return };
        let copied = arboard::Clipboard::new().and_then(|mut c| c.set_text(address.url())).is_ok();
        show_toast(&ui, &timer, if copied { t("Endereço copiado") } else { t("Não copiou: outro programa está usando a área de transferência") });
    });

    handler!(on_shoot_wallpaper, |ui, state, timer, id: SharedString| {
        if !webpage::is_ready() {
            show_toast(&ui, &timer, webpage::problem(Failure::NoRuntime));
            return;
        }
        let mut s = state.borrow_mut();
        let Some(path) = s.config.wallpaper(&id).map(|w| w.path.clone()) else { return };
        if !path.exists() {
            show_toast(&ui, &timer, t("O arquivo não está mais nesse lugar"));
            return;
        }
        if s.shooting.insert(id.to_string()) {
            s.jobs.shoot_pages(vec![(id.to_string(), path)], true, files_notifier(&ui));
            show_toast(&ui, &timer, t("Abrindo a página para uma foto nova…"));
        }
    });

    handler!(on_edit_wallpaper, |ui, state, timer, id: SharedString| {
        let title = title_of(&state.borrow(), &id);
        state.borrow_mut().menu_target = Some(id.to_string());
        ui.set_edit_title(title.into());
        ui.set_dialog(6);
    });

    handler!(on_rename_wallpaper, |ui, state, timer, text: SharedString| {
        let title = text.trim().to_string();
        if title.is_empty() {
            show_toast(&ui, &timer, t("Digite um nome"));
            return;
        }
        {
            let mut s = state.borrow_mut();
            let Some(id) = s.menu_target.clone() else { return };
            let Some(w) = s.config.library.iter_mut().find(|w| w.id == id) else { return };
            w.title = title.clone();
        }
        ui.set_dialog(0);
        save_only(&ui, &state, &timer, &tf("Agora se chama {}", &[&title]));
    });

    handler!(on_add_files, |ui, state, timer| {
        let Some(files) = rfd::FileDialog::new()
            .set_title(t("Adicionar wallpapers"))
            .add_filter(t("Vídeos, imagens e GIFs"), kage_core::SUPPORTED_EXTENSIONS)
            .pick_files()
        else {
            return;
        };
        add_paths(&ui, &state, &timer, files);
    });

    handler!(on_add_folder, |ui, state, timer| {
        let Some(folder) = rfd::FileDialog::new().set_title(t("Escolher pasta de wallpapers")).pick_folder() else { return };
        add_paths(&ui, &state, &timer, media_in(&folder));
    });

    handler!(on_set_filter, |ui, state, timer, filter: i32| {
        turn_library(&ui, &state, |s| (s.filter, s.page) = (filter, 0));
    });

    handler!(on_search_changed, |ui, state, timer, text: SharedString| {
        turn_library(&ui, &state, |s| (s.search, s.page) = (text.to_string(), 0));
    });

    handler!(on_go_library_page, |ui, state, timer, page: i32| {
        turn_library(&ui, &state, |s| s.page = page.max(1) as usize - 1);
    });

    handler!(on_skin_search_changed, |ui, state, timer, text: SharedString| {
        turn_skins(&ui, &state, |s| (s.skin_search, s.skin_page) = (text.to_string(), 0));
    });

    handler!(on_go_skin_page, |ui, state, timer, page: i32| {
        turn_skins(&ui, &state, |s| s.skin_page = page.max(1) as usize - 1);
    });

    handler!(on_brand_shown, |ui, state, timer| {
        draw_brand(&ui, None);
    });

    handler!(on_banner_shown, |ui, state, timer| {
        // A tela que muda no meio de outra coisa pede a faixa de novo no fim dela.
        if let Ok(s) = state.try_borrow() {
            draw_banner(&ui, &s);
        }
    });

    handler!(on_prepare_banner, |ui, state, timer| {
        spawn_banner(&ui, &state.borrow());
    });

    handler!(on_carousel_shown, |ui, state, timer| {
        refresh_carousel(&ui, &state.borrow());
    });

    ui.global::<Search>().on_matches(|text, typed| search::Query::new(&typed).matches(&text));

    handler!(on_select_monitor, |ui, state, timer, index: i32| {
        state.borrow_mut().selected = index.max(0) as usize;
        refresh(&ui, &state.borrow());
    });

    handler!(on_set_arrangement, |ui, state, timer, index: i32| {
        let label = {
            let mut s = state.borrow_mut();
            let arrangement = match index {
                1 => Arrangement::Span,
                2 => Arrangement::Duplicate,
                _ => Arrangement::PerScreen,
            };
            // De um em cada para um só: vai o do monitor escolhido.
            if arrangement != Arrangement::PerScreen && s.config.arrangement == Arrangement::PerScreen {
                let from_selected =
                    s.monitors.get(s.selected).and_then(|m| s.config.screen_wallpaper(&m.device)).map(str::to_string);
                let any = s.config.screens.iter().find_map(|a| a.wallpaper.clone());
                s.config.shared = from_selected.or(any).or(s.config.shared.take());
            }
            // Para Tela vindo de Span ou Duplicar: cada monitor fica com o que mostrava.
            if arrangement == Arrangement::PerScreen
                && s.config.arrangement != Arrangement::PerScreen
                && let Some(shared) = s.config.shared.clone()
            {
                let all = devices(&s);
                for device in &all {
                    s.config.assign(device, Some(&shared));
                }
                // Com o carrossel ligado, separa já: iguais, trocariam juntos.
                if s.config.carousel.enabled
                    && let Some(keep) = s.monitors.get(s.selected).map(|m| m.device.clone())
                {
                    s.config.separate_screens(&all, &keep, seed(), |w| w.path.is_file());
                    s.config.carousel.changed_at = kage_core::unix_now();
                }
            }
            s.config.arrangement = arrangement;
            [t("Um wallpaper em cada monitor"), t("Um wallpaper atravessando todos"), t("O mesmo wallpaper em todos")][index.clamp(0, 2) as usize]
        };
        commit(&ui, &state, &timer, label);
    });

    handler!(on_set_fit, |ui, state, timer, index: i32| {
        state.borrow_mut().config.fit = match index {
            1 => Fit::Fit,
            2 => Fit::Stretch,
            _ => Fit::Fill,
        };
        commit(&ui, &state, &timer, [t("Ajuste: preencher"), t("Ajuste: ajustar"), t("Ajuste: esticar")][index.clamp(0, 2) as usize]);
    });

    // ---------- desempenho ----------

    handler!(on_set_rule, |ui, state, timer, name: SharedString, index: i32| {
        {
            let p = &mut state.borrow_mut().config.performance;
            match name.as_str() {
                "fullscreen" => p.fullscreen = rule_from(index),
                "focus" => p.focus = rule_from(index),
                "battery" => p.battery = rule_from(index),
                "saver" => p.battery_saver = rule_from(index),
                "remote" => p.remote_desktop = rule_from(index),
                "scope" => p.scope = if index == 1 { Scope::All } else { Scope::PerScreen },
                _ => return,
            }
        }
        commit(&ui, &state, &timer, t("Regra salva"));
    });

    handler!(on_set_volume, |ui, state, timer, volume: f32| {
        state.borrow_mut().config.general.volume = volume.round().clamp(0.0, 100.0) as u8;
        commit(&ui, &state, &timer, "");
    });

    handler!(on_set_restart_after_lock, |ui, state, timer, on: bool| {
        state.borrow_mut().config.performance.restart_after_lock = on;
        commit(&ui, &state, &timer, "");
    });

    handler!(on_set_desktop_picture, |ui, state, timer, on: bool| {
        state.borrow_mut().config.general.desktop_picture = on;
        commit(&ui, &state, &timer, if on { t("O papel de parede do Windows acompanha o wallpaper") } else { t("Seu papel de parede do Windows de volta") });
    });

    handler!(on_clear_pages, |ui, state, timer| {
        let s = state.borrow();
        if used_ids(&s).iter().filter_map(|id| s.config.wallpaper(id)).any(|w| w.kind == MediaKind::Web) {
            show_toast(&ui, &timer, t("Uma página está na tela. Troque o wallpaper antes de limpar."));
            return;
        }
        ui.set_clearing_pages(true);
        s.jobs.clear_pages(files_notifier(&ui));
    });

    handler!(on_set_saver_time, |ui, state, timer, index: i32| {
        state.borrow_mut().config.screen_saver.after_secs = SAVER_TIMES.get(index.max(0) as usize).copied().flatten();
        commit(&ui, &state, &timer, "");
    });

    handler!(on_set_saver_lock, |ui, state, timer, on: bool| {
        state.borrow_mut().config.screen_saver.lock_on_return = on;
        commit(&ui, &state, &timer, "");
    });

    handler!(on_set_saver_fade, |ui, state, timer, on: bool| {
        state.borrow_mut().config.screen_saver.fade = on;
        commit(&ui, &state, &timer, "");
    });

    handler!(on_set_release, |ui, state, timer, index: i32| {
        state.borrow_mut().config.performance.release_after_secs =
            RELEASE_CHOICES.get(index.max(0) as usize).copied().flatten();
        commit(&ui, &state, &timer, t("Liberação de memória salva"));
    });

    handler!(on_add_app_rule, |ui, state, timer, exe: SharedString, action: i32| {
        let mut exe = exe.trim().to_ascii_lowercase();
        if exe.is_empty() {
            show_toast(&ui, &timer, t("Digite o nome do programa, como obs64.exe"));
            return;
        }
        if !exe.ends_with(".exe") {
            exe.push_str(".exe");
        }
        let action = match action {
            1 => AppAction::Ignore,
            2 => AppAction::Release,
            _ => AppAction::Pause,
        };
        {
            let apps = &mut state.borrow_mut().config.performance.apps;
            apps.retain(|a| a.exe != exe);
            apps.push(AppRule { exe: exe.clone(), action });
        }
        commit(&ui, &state, &timer, &tf("Regra para {} salva", &[&exe]));
    });

    handler!(on_remove_app_rule, |ui, state, timer, index: i32| {
        {
            let apps = &mut state.borrow_mut().config.performance.apps;
            if (index as usize) < apps.len() {
                apps.remove(index as usize);
            }
        }
        commit(&ui, &state, &timer, t("Regra removida"));
    });

    // ---------- skins ----------

    handler!(on_toggle_skins, |ui, state, timer, enabled: bool| {
        state.borrow_mut().config.skins.enabled = enabled;
        commit(&ui, &state, &timer, if enabled { t("Skins na tela") } else { t("Skins escondidas") });
    });

    handler!(on_set_skin_filter, |ui, state, timer, filter: i32| {
        turn_skins(&ui, &state, |s| {
            let rows = skinlist::filters(&s.groups, &s.config);
            s.skin_filter = rows.get(filter.max(0) as usize).cloned().unwrap_or(Filter::All);
            s.skin_page = 0;
        });
    });

    handler!(on_open_skin, |ui, state, timer, key: SharedString| {
        {
            let mut s = state.borrow_mut();
            s.skin_open = Some(key.to_string());
            s.skin_instance = 0;
        }
        show_open_skin(&ui, &state);
        ui.set_dialog(8);
    });

    handler!(on_preview_skin, |ui, state, timer, key: SharedString| {
        let Some(group) = state.borrow().groups.iter().find(|g| g.key == key.as_str()).cloned() else { return };
        let run = ui.get_viewed_run() + 1;
        ui.set_viewed_run(run);
        ui.set_viewed_skin(key);
        ui.set_viewed_name(group.name().into());
        ui.set_viewed_state(0);
        let weak = ui.as_weak();
        let preview = engine::preview_skin(&group.ini, move |pixels| {
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                // Imagem atrasada de uma visualização que já fechou.
                let Some(ui) = weak.upgrade().filter(|ui| ui.get_viewed_run() == run) else { return };
                match pixels {
                    Some(pixels) => {
                        ui.set_viewed_image(Image::from_rgba8_premultiplied(pixels));
                        ui.set_viewed_state(1);
                    }
                    None if ui.get_viewed_state() == 0 => ui.set_viewed_state(2),
                    None => {}
                }
            });
        });
        if preview.is_none() {
            ui.set_viewed_state(2);
        }
        state.borrow_mut().skin_preview = preview;
        ui.set_dialog(12);
    });

    handler!(on_close_skin_preview, |ui, state, timer| {
        if state.borrow_mut().skin_preview.take().is_some() {
            ui.set_viewed_run(ui.get_viewed_run() + 1);
            ui.set_viewed_image(Image::default());
        }
    });

    handler!(on_open_skin_settings, |ui, state, timer, key: SharedString| {
        {
            let mut s = state.borrow_mut();
            s.skin_open = Some(key.to_string());
            s.skin_instance = 0;
        }
        show_open_skin(&ui, &state);
        ui.set_skin_detail_open(true);
    });

    handler!(on_toggle_skin_screen, |ui, state, timer, index: i32| {
        let message = {
            let mut s = state.borrow_mut();
            let (Some(key), Some(monitor)) = (s.skin_open.clone(), s.monitors.get(index as usize).cloned()) else { return };
            let Some(group) = s.groups.iter().find(|g| g.key == key).cloned() else { return };
            let on_this = |s: &State, e: &SkinEntry| {
                skin_key(&e.config) == key && skin_monitor(s, e).is_some_and(|m| m.device == monitor.device)
            };
            let active_here = s.config.skins.items.iter().position(|e| e.active && on_this(&s, e));
            match active_here {
                Some(i) => {
                    s.config.skins.items[i].active = false;
                    tf("{} desligada na tela {}", &[&group.name(), &monitor.number])
                }
                None if active_count(&s.config) >= MAX_ACTIVE_SKINS => {
                    drop(s);
                    show_toast(&ui, &timer, &tf("Já há {} skins ligadas: desligue uma para ligar outra", &[&MAX_ACTIVE_SKINS]));
                    return;
                }
                None => {
                    let scale = new_skin_scale(&s, &group, &monitor);
                    // Volta com as opções que tinha nessa tela, se já esteve lá.
                    match s.config.skins.items.iter().position(|e| !e.active && on_this(&s, e)) {
                        Some(i) => s.config.skins.items[i].active = true,
                        None => s.config.skins.items.push(SkinEntry {
                            id: kage_core::new_skin_id(),
                            config: group.config.clone(),
                            ini: group.ini.clone(),
                            active: true,
                            anchor: SkinAnchor::Centered,
                            monitor: Some(monitor.device.clone()),
                            height_percent: NEW_SKIN_HEIGHT,
                            scale,
                            ..Default::default()
                        }),
                    }
                    s.config.skins.enabled = true;
                    tf("{} ligada na tela {}", &[&group.name(), &monitor.number])
                }
            }
        };
        commit(&ui, &state, &timer, &message);
    });

    handler!(on_select_skin_instance, |ui, state, timer, index: i32| {
        state.borrow_mut().skin_instance = index.max(0) as usize;
        show_open_skin(&ui, &state);
    });

    handler!(on_set_skin_option, |ui, state, timer, name: SharedString, value: i32| {
        let message = {
            let mut s = state.borrow_mut();
            let Some(index) = current_instance(&s) else { return };
            let monitor_rect = skin_monitor(&s, &s.config.skins.items[index]).map(|m| m.rect);
            let e = &mut s.config.skins.items[index];
            match name.as_str() {
                "anchor" => {
                    e.anchor = if value == 0 { SkinAnchor::Centered } else { SkinAnchor::Free };
                    // Livre sem posição ainda: perto do canto do monitor dela.
                    if e.anchor == SkinAnchor::Free
                        && e.x == 0.0
                        && e.y == 0.0
                        && let Some(r) = monitor_rect
                    {
                        (e.x, e.y) = ((r.left + 100) as f32, (r.top + 100) as f32);
                    }
                    t("Posição salva").to_string()
                }
                "variant" => {
                    let Some(v) = kage_skins::rainmeter::variants(&e.ini).get(value.max(0) as usize).cloned() else { return };
                    e.ini = v;
                    t("Variante trocada").to_string()
                }
                "alpha" => {
                    e.alpha = alpha_for_item(value);
                    t("Transparência salva").to_string()
                }
                "layer" => {
                    e.layer = LAYERS[value.clamp(0, 4) as usize];
                    t("Camada salva").to_string()
                }
                "hover" => {
                    e.on_hover = HOVERS[value.clamp(0, 3) as usize];
                    t("Salvo").to_string()
                }
                "click" => {
                    e.click_through = value != 0;
                    t("Salvo").to_string()
                }
                "drag" => {
                    e.draggable = value != 0;
                    t("Salvo").to_string()
                }
                "keep" => {
                    e.keep_on_screen = value != 0;
                    t("Salvo").to_string()
                }
                "snap" => {
                    e.snap_edges = value != 0;
                    t("Salvo").to_string()
                }
                "save" => {
                    e.save_position = value != 0;
                    t("Salvo").to_string()
                }
                "off" => {
                    e.active = false;
                    s.skin_instance = 0;
                    t("Skin desligada nesta tela").to_string()
                }
                _ => return,
            }
        };
        commit(&ui, &state, &timer, &message);
    });

    handler!(on_set_skin_scale, |ui, state, timer, percent: f32| {
        let percent = (percent / 5.0).round() * 5.0;
        {
            let mut s = state.borrow_mut();
            let Some(index) = current_instance(&s) else { return };
            s.config.skins.items[index].scale = percent.clamp(kage_core::SKIN_SCALE.0, kage_core::SKIN_SCALE.1);
        }
        commit(&ui, &state, &timer, &tf("Skin no tamanho de {}%", &[&percent]));
    });

    // Uma escolha da própria skin. `text` vem dos campos de escrever; `picked`, das listas e chaves.
    handler!(on_set_skin_choice, |ui, state, timer, name: SharedString, text: SharedString, picked: i32| {
        let message = {
            let mut s = state.borrow_mut();
            let Some(index) = current_instance(&s) else { return };
            let entry = s.config.skins.items[index].clone();
            let Ok(skin) =
                kage_skins::Skin::load_with(&entry.ini, s.skins_root(&entry.ini), kage_core::language().code(), &entry.vars)
            else {
                return;
            };
            let Some(option) = skin.options().into_iter().find(|o| o.name == name.as_str()) else { return };
            let value = match option.kind {
                OptionKind::Choice(list) => match list.into_iter().nth(picked.max(0) as usize) {
                    Some((_, value)) => value,
                    None => return,
                },
                OptionKind::Toggle => picked.to_string(),
                OptionKind::Text => text.trim().to_string(),
                OptionKind::Date => {
                    let text = text.trim();
                    if !text.is_empty() && kage_skins::DateTime::parse(text).is_none() {
                        drop(s);
                        show_toast(&ui, &timer, t("Não entendi a data. Use, por exemplo, 31/12/2027"));
                        return;
                    }
                    text.to_string()
                }
            };
            s.config.skins.items[index].vars.insert(option.name, value);
            t("Salvo")
        };
        commit(&ui, &state, &timer, message);
    });

    handler!(on_set_skin_height, |ui, state, timer, percent: f32| {
        let percent = percent.clamp(5.0, 95.0).round();
        {
            let mut s = state.borrow_mut();
            let Some(index) = current_instance(&s) else { return };
            let e = &mut s.config.skins.items[index];
            e.height_percent = percent;
            e.anchor = SkinAnchor::Centered;
        }
        commit(&ui, &state, &timer, &tf("Skin a {}% da altura", &[&percent]));
    });

    handler!(on_set_skin_xy, |ui, state, timer, x: SharedString, y: SharedString| {
        let parse = |v: &str| v.trim().replace(',', ".").parse::<f32>().ok();
        let (Some(x), Some(y)) = (parse(&x), parse(&y)) else {
            show_toast(&ui, &timer, t("Use números, como 984 e 300"));
            return;
        };
        {
            let mut s = state.borrow_mut();
            let Some(index) = current_instance(&s) else { return };
            let e = &mut s.config.skins.items[index];
            (e.x, e.y, e.anchor) = (x, y, SkinAnchor::Free);
        }
        commit(&ui, &state, &timer, t("Posição salva"));
    });

    handler!(on_skin_action, |ui, state, timer, key: SharedString, action: SharedString| {
        let key = if key.is_empty() { state.borrow().skin_open.clone().unwrap_or_default() } else { key.to_string() };
        let (group, current_ini) = {
            let s = state.borrow();
            let Some(group) = s.groups.iter().find(|g| g.key == key).cloned() else { return };
            let ini = current_instance(&s).filter(|_| s.skin_open.as_deref() == Some(&key)).map(|i| s.config.skins.items[i].ini.clone());
            (group, ini)
        };
        let ini = current_ini.unwrap_or_else(|| group.ini.clone());
        match action.as_str() {
            "edit" => {
                let _ = std::process::Command::new("notepad").arg(&ini).spawn();
            }
            "folder" => {
                if let Some(folder) = ini.parent() {
                    open_in_explorer(folder, false);
                }
            }
            "favorite" => {
                let now = {
                    let mut s = state.borrow_mut();
                    let favorite = !s.config.is_favorite(&key);
                    s.config.set_favorite(&key, favorite);
                    favorite
                };
                save_only(&ui, &state, &timer, if now { t("Nos favoritos") } else { t("Fora dos favoritos") });
            }
            "off" => {
                {
                    let mut s = state.borrow_mut();
                    for e in s.config.skins.items.iter_mut().filter(|e| skin_key(&e.config) == key) {
                        e.active = false;
                    }
                }
                commit(&ui, &state, &timer, &tf("{} desligada em todas as telas", &[&group.name()]));
            }
            "hide" => {
                {
                    let mut s = state.borrow_mut();
                    s.config.set_hidden(&key, true);
                    if s.skin_open.as_deref() == Some(&key) {
                        s.skin_open = None;
                    }
                }
                ui.set_skin_detail_open(false);
                commit(&ui, &state, &timer, &tf("{} saiu da lista (os arquivos continuam na pasta)", &[&group.name()]));
            }
            _ => {}
        }
    });

    handler!(on_show_hidden_skins, |ui, state, timer| {
        let count = {
            let mut s = state.borrow_mut();
            let count = s.config.skins.hidden.len();
            s.config.skins.hidden.clear();
            count
        };
        save_only(&ui, &state, &timer, &if count == 1 { t("1 skin de volta à lista").to_string() } else { tf("{} skins de volta à lista", &[&count]) });
    });

    // ---------- geral e sistema ----------

    handler!(on_set_language, |ui, state, timer, index: i32| {
        let language = Language::from_index(index.max(0) as usize);
        state.borrow_mut().config.general.language = language;
        speak(&ui, language);
        // O motor relê a configuração e troca as skins, o menu da bandeja e os avisos.
        commit(&ui, &state, &timer, t("Kage em português"));
        spawn_skin_previews(&ui, &state.borrow());
    });

    handler!(on_set_theme, |ui, state, timer, index: i32| {
        state.borrow_mut().config.general.theme = match index {
            1 => ThemeChoice::Light,
            2 => ThemeChoice::Dark,
            _ => ThemeChoice::System,
        };
        save_only(&ui, &state, &timer, [t("Tema do sistema"), t("Tema claro"), t("Tema escuro")][index.clamp(0, 2) as usize]);
    });

    handler!(on_set_backdrop, |ui, state, timer, index: i32| {
        {
            let mut s = state.borrow_mut();
            s.config.general.backdrop = match index {
                0 => Backdrop::Default,
                1 => Backdrop::Dynamic,
                n => match s.config.general.backdrops.get((n - 2) as usize) {
                    Some(path) => Backdrop::Image(path.clone()),
                    None => return,
                },
            };
        }
        save_only(&ui, &state, &timer, t("Fundo da janela salvo"));
        spawn_backdrop(&ui, &state.borrow());
    });

    handler!(on_add_backdrop, |ui, state, timer| {
        let Some(path) = rfd::FileDialog::new()
            .set_title(t("Imagem de fundo do Kage"))
            .add_filter(t("Imagens"), &["png", "jpg", "jpeg", "bmp", "webp", "gif"])
            .pick_file()
        else {
            return;
        };
        {
            let general = &mut state.borrow_mut().config.general;
            general.backdrops.retain(|b| *b != path);
            general.backdrops.push(path.clone());
            general.backdrop = Backdrop::Image(path);
        }
        save_only(&ui, &state, &timer, t("Imagem de fundo escolhida"));
        spawn_backdrop(&ui, &state.borrow());
    });

    handler!(on_remove_backdrop, |ui, state, timer, index: i32| {
        {
            let general = &mut state.borrow_mut().config.general;
            let at = (index - 2).max(0) as usize;
            if at >= general.backdrops.len() {
                return;
            }
            let removed = general.backdrops.remove(at);
            if general.backdrop == Backdrop::Image(removed) {
                general.backdrop = Backdrop::Default;
            }
        }
        save_only(&ui, &state, &timer, t("Imagem tirada da lista"));
    });

    handler!(on_set_start_with_windows, |ui, state, timer, enabled: bool| {
        match startup::set(enabled, &engine::exe_path()) {
            // Desligado no Gerenciador de Tarefas: só lá, ou nas Configurações do Windows, se libera. A
            // entrada já foi gravada: sem ela, o Kage nem apareceria na lista.
            Ok(()) if enabled && startup::is_blocked() => {
                let _ = std::process::Command::new("explorer").arg("ms-settings:startupapps").spawn();
                show_toast(&ui, &timer, t("O Windows está segurando o Kage: ligue ele nesta lista"));
            }
            Ok(()) => {
                state.borrow_mut().config.general.start_with_windows = enabled;
                save_only(&ui, &state, &timer, if enabled { t("O Kage vai abrir com o Windows") } else { t("O Kage não abre mais com o Windows") });
            }
            Err(e) => show_toast(&ui, &timer, &e),
        }
        ui.set_start_with_windows(startup::is_enabled(&engine::exe_path()));
    });

    handler!(on_start_engine, |ui, state, timer| {
        match engine::start() {
            Ok(()) => show_toast(&ui, &timer, t("Motor iniciado")),
            Err(e) => show_toast(&ui, &timer, &e),
        }
    });

    handler!(on_stop_engine, |ui, state, timer| {
        engine::stop();
        show_toast(&ui, &timer, t("Motor parado"));
    });

    handler!(on_open_data_folder, |ui, state, timer| {
        let dir = kage_core::data_dir();
        let _ = std::fs::create_dir_all(&dir);
        open_in_explorer(&dir, false);
    });

    handler!(on_open_log, |ui, state, timer| {
        let log = kage_core::engine_log_path();
        if log.is_file() {
            let _ = std::process::Command::new("notepad").arg(log).spawn();
        } else {
            show_toast(&ui, &timer, t("O motor ainda não registrou nada"));
        }
    });
}

// ---------- barra de tarefas ----------

/// A aparência fora de foco da regra `i` é a de número `AWAY + i`.
const AWAY: i32 = 1000;

/// A aparência da situação aberta (-1), de uma regra dela ou da regra fora de foco.
fn bar_look(s: &State, target: i32) -> Option<BarLook> {
    // Só olhar não pode dar ao monitor uma aparência própria: ela deixaria de acompanhar a de todos.
    let scene = bar_scene(s)?;
    let bar = s.config.taskbar.on(&bar_monitor_id(s));
    if target < 0 {
        return Some(bar.look(scene));
    }
    let rule = bar.mode(scene)?.rules.get((target % AWAY) as usize)?;
    if target >= AWAY { rule.unfocused } else { Some(rule.look) }
}

/// O mesmo, para mudar.
fn bar_look_mut(s: &mut State, target: i32) -> Option<&mut BarLook> {
    let scene = bar_scene(s)?;
    let bar = bar_scenes_mut(s);
    if target < 0 {
        return Some(bar.look_mut(scene));
    }
    let rule = bar.mode_mut(scene)?.rules.get_mut((target % AWAY) as usize)?;
    if target >= AWAY { rule.unfocused.as_mut() } else { Some(&mut rule.look) }
}

fn edit_bar_look(s: &mut State, target: i32, change: impl FnOnce(&mut BarLook)) {
    if let Some(look) = bar_look_mut(s, target) {
        change(look);
    }
}

/// O monitor em que uma aparência é experimentada, ou nenhum se as barras andam juntas.
fn tried_monitor(s: &State) -> Option<String> {
    (!s.config.taskbar.sync).then(|| bar_monitor_id(s))
}

/// Um monitor ligado ou desligado com a janela aberta.
fn update_monitors(ui: &App, state: &Shared) {
    let now = monitors::enumerate();
    let mut s = state.borrow_mut();
    let places = |list: &[monitors::Monitor]| list.iter().map(|m| (m.device.clone(), m.name.clone(), m.rect)).collect::<Vec<_>>();
    if now.is_empty() || places(&now) == places(&s.monitors) {
        return;
    }
    let selected = s.monitors.get(s.selected).map(|m| m.device.clone());
    s.selected = now.iter().position(|m| Some(&m.device) == selected.as_ref()).or(now.iter().position(|m| m.primary)).unwrap_or(0);
    s.monitors = now;
    drop(s);
    refresh(ui, &state.borrow());
}

fn wire_bar(ui: &App, state: &Shared, timer: &Rc<Timer>) {
    macro_rules! handler {
        ($on:ident, |$ui:ident, $state:ident, $timer:ident $(, $arg:ident : $ty:ty)*| $body:block) => {{
            let weak = ui.as_weak();
            let $state = state.clone();
            let $timer = timer.clone();
            ui.$on(move |$($arg: $ty),*| {
                let Some($ui) = weak.upgrade() else { return };
                let _ = (&$ui, &$state, &$timer);
                $body
            });
        }};
    }

    ui.on_read_color(|text, now| bar::read_color(&text, now));
    ui.on_read_opacity(|text, now| bar::read_opacity(&text, now));
    ui.on_write_color(|color| bar::write_color(color).into());

    let list_programs = |ui: &App| {
        let programs: Vec<SharedString> = bar::open_programs().into_iter().map(Into::into).collect();
        ui.set_bar_open_programs(ModelRc::new(VecModel::from(programs)));
    };
    handler!(on_bar_shown, |ui, state, timer| {
        update_monitors(&ui, &state);
        list_programs(&ui);
        ui.set_windows_color(bar::windows_color());
        update_bar_status(&ui);
        spawn_bar_pictures(&ui, &state.borrow());
    });
    handler!(on_select_bar_row, |ui, state, timer, row: i32| {
        if let Some(place) = ui.get_bar_nav().row_data(row.max(0) as usize) {
            state.borrow_mut().bar_place = place.scene;
            list_programs(&ui);
            refresh_bar(&ui, &state.borrow());
        }
    });
    handler!(on_set_bar_on, |ui, state, timer, on: bool| {
        state.borrow_mut().config.taskbar.enabled = on;
        commit(&ui, &state, &timer, if on { t("Barra de tarefas com a cara do Kage") } else { t("Barra de tarefas como o Windows desenha") });
        update_bar_status(&ui);
    });
    handler!(on_set_bar_sync, |ui, state, timer, on: bool| {
        {
            let mut s = state.borrow_mut();
            let shown = bar_monitor_id(&s);
            // Ligando, vale a aparência que está na tela.
            if on { s.config.taskbar.sync_from(&shown) } else { s.config.taskbar.sync = false }
        }
        commit(&ui, &state, &timer, if on { t("Monitores sincronizados") } else { t("Cada monitor por si") });
    });
    handler!(on_select_bar_monitor, |ui, state, timer, index: i32| {
        let mut s = state.borrow_mut();
        s.bar_monitor = s.monitors.get(index.max(0) as usize).map(|m| m.device.clone());
        drop(s);
        refresh_bar(&ui, &state.borrow());
        spawn_bar_pictures(&ui, &state.borrow());
    });
    handler!(on_copy_bar_to_all, |ui, state, timer| {
        let number = {
            let mut s = state.borrow_mut();
            let id = bar_monitor_id(&s);
            s.config.taskbar.use_everywhere(&id);
            bar_monitor(&s).map_or(1, |m| m.number)
        };
        commit(&ui, &state, &timer, &tf("Aparência do monitor {} em todos", &[&number]));
    });
    handler!(on_set_bar_scene_on, |ui, state, timer, on: bool| {
        {
            let mut s = state.borrow_mut();
            let scene = bar_scene(&s);
            if let Some(mode) = scene.and_then(|scene| bar_scenes_mut(&mut s).mode_mut(scene)) {
                mode.enabled = on;
            }
        }
        commit(&ui, &state, &timer, "");
    });
    handler!(on_set_bar_style, |ui, state, timer, style: i32| {
        edit_bar_look(&mut state.borrow_mut(), -1, |l| l.style = BarStyle::from_index(style.max(0) as usize));
        commit(&ui, &state, &timer, "");
    });
    handler!(on_set_bar_opacity, |ui, state, timer, opacity: f32| {
        edit_bar_look(&mut state.borrow_mut(), -1, |l| l.color = l.color.with_opacity(opacity.round()));
        commit(&ui, &state, &timer, "");
    });
    handler!(on_set_bar_peek, |ui, state, timer, on: bool| {
        edit_bar_look(&mut state.borrow_mut(), -1, |l| l.peek_button = on);
        commit(&ui, &state, &timer, "");
    });
    handler!(on_set_bar_line, |ui, state, timer, on: bool| {
        edit_bar_look(&mut state.borrow_mut(), -1, |l| l.line = on);
        commit(&ui, &state, &timer, "");
    });
    handler!(on_set_bar_blur, |ui, state, timer, radius: f32| {
        edit_bar_look(&mut state.borrow_mut(), -1, |l| l.blur_radius = radius.round() as u16);
        commit(&ui, &state, &timer, "");
    });
    handler!(on_try_bar_blur, |ui, state, timer, radius: f32| {
        let s = state.borrow();
        let enabled = s.config.taskbar.enabled;
        if let Some(look) = bar_look(&s, -1).filter(|_| enabled) {
            bar::try_look(&BarLook { blur_radius: radius.round() as u16, ..look }, tried_monitor(&s).as_deref());
        }
    });
    handler!(on_pick_bar_color, |ui, state, timer, target: i32| {
        let look = bar_look(&state.borrow(), target);
        if let Some(look) = look {
            state.borrow_mut().bar_picking = target;
            ui.set_picking(bar::look_item(&look));
            ui.set_dialog(14);
        }
    });
    // Fora do seletor, quem está sendo arrastada é a opacidade da situação.
    handler!(on_try_bar_color, |ui, state, timer, color: slint::Color, opacity: f32| {
        let s = state.borrow();
        let target = if ui.get_dialog() == 14 { s.bar_picking } else { -1 };
        let enabled = s.config.taskbar.enabled;
        if let Some(look) = bar_look(&s, target).filter(|_| enabled) {
            bar::try_look(&BarLook { color: bar::color_from(color, opacity), ..look }, tried_monitor(&s).as_deref());
        }
    });
    handler!(on_forget_bar_color, |ui, state, timer| {
        // Sai de qualquer diálogo; só o seletor de cor mexe na barra.
        if std::mem::replace(&mut state.borrow_mut().bar_picking, NOT_PICKING) != NOT_PICKING {
            bar::forget_try();
        }
    });
    // Largar um controle deslizante: se a mudança valeu, o motor já recarregou; se não, a barra volta.
    handler!(on_forget_bar_slide, |ui, state, timer| {
        bar::forget_try();
    });
    handler!(on_try_bar_again, |ui, state, timer| {
        bar::forget_try();
        let weak = ui.as_weak();
        Timer::single_shot(Duration::from_millis(300), move || {
            if let Some(ui) = weak.upgrade() {
                update_bar_status(&ui);
            }
        });
    });
    handler!(on_set_bar_color, |ui, state, timer, color: slint::Color, opacity: f32| {
        {
            let mut s = state.borrow_mut();
            let target = s.bar_picking;
            edit_bar_look(&mut s, target, |l| l.color = bar::color_from(color, opacity));
        }
        commit(&ui, &state, &timer, "");
    });
    handler!(on_add_bar_rule, |ui, state, timer, by: i32, text: SharedString| {
        let Some(window) = WindowMatch::typed(WindowBy::from_index(by.max(0) as usize), &text) else {
            show_toast(&ui, &timer, t("Digite ou escolha uma janela"));
            return;
        };
        let message = tf("Regra para {} salva", &[&window.text]);
        {
            let mut s = state.borrow_mut();
            let Some(scene) = bar_scene(&s) else { return };
            let look = bar_scenes_mut(&mut s).look(scene);
            if let Some(mode) = bar_scenes_mut(&mut s).mode_mut(scene) {
                mode.rules.retain(|r| r.window != window);
                mode.rules.push(BarRule { window, look, unfocused: None });
            }
        }
        commit(&ui, &state, &timer, &message);
    });
    handler!(on_set_bar_rule_style, |ui, state, timer, index: i32, style: i32| {
        edit_bar_look(&mut state.borrow_mut(), index, |l| l.style = BarStyle::from_index(style.max(0) as usize));
        commit(&ui, &state, &timer, "");
    });
    handler!(on_set_bar_rule_peek, |ui, state, timer, index: i32, on: bool| {
        edit_bar_look(&mut state.borrow_mut(), index, |l| l.peek_button = on);
        commit(&ui, &state, &timer, "");
    });
    handler!(on_set_bar_rule_line, |ui, state, timer, index: i32, on: bool| {
        edit_bar_look(&mut state.borrow_mut(), index, |l| l.line = on);
        commit(&ui, &state, &timer, "");
    });
    handler!(on_set_bar_rule_away, |ui, state, timer, index: i32, on: bool| {
        {
            let mut s = state.borrow_mut();
            let scene = bar_scene(&s);
            let mode = scene.and_then(|scene| bar_scenes_mut(&mut s).mode_mut(scene));
            if let Some(rule) = mode.and_then(|m| m.rules.get_mut(index.max(0) as usize)) {
                rule.unfocused = on.then_some(rule.look);
            }
        }
        commit(&ui, &state, &timer, "");
    });
    handler!(on_remove_bar_rule, |ui, state, timer, index: i32| {
        {
            let mut s = state.borrow_mut();
            let scene = bar_scene(&s);
            if let Some(mode) = scene.and_then(|scene| bar_scenes_mut(&mut s).mode_mut(scene))
                && (index as usize) < mode.rules.len()
            {
                mode.rules.remove(index as usize);
            }
        }
        commit(&ui, &state, &timer, t("Regra removida"));
    });
    handler!(on_add_bar_ignored, |ui, state, timer, by: i32, text: SharedString| {
        let Some(window) = WindowMatch::typed(WindowBy::from_index(by.max(0) as usize), &text) else {
            show_toast(&ui, &timer, t("Digite ou escolha uma janela"));
            return;
        };
        {
            let ignored = &mut state.borrow_mut().config.taskbar.ignored;
            ignored.retain(|w| *w != window);
            ignored.push(window);
        }
        commit(&ui, &state, &timer, "");
    });
    handler!(on_remove_bar_ignored, |ui, state, timer, index: i32| {
        {
            let ignored = &mut state.borrow_mut().config.taskbar.ignored;
            if (index as usize) < ignored.len() {
                ignored.remove(index as usize);
            }
        }
        commit(&ui, &state, &timer, "");
    });
    handler!(on_close_bar_rival, |ui, state, timer| {
        show_toast(&ui, &timer, &bar::close_rival());
    });
    handler!(on_restart_bar, |ui, state, timer| {
        bar::quit();
        let weak = ui.as_weak();
        Timer::single_shot(Duration::from_millis(600), move || {
            let _ = engine::reload();
            // Se alguém o fechou à força, o motor só abre outro a pedido.
            engine::redo_bar();
            if let Some(ui) = weak.upgrade() {
                update_bar_status(&ui);
            }
        });
        show_toast(&ui, &timer, t("Reiniciando"));
    });
    handler!(on_open_bar_log, |ui, state, timer| {
        bar::write_report();
        let weak = ui.as_weak();
        let timer = timer.clone();
        // O bastante para ele escrever.
        Timer::single_shot(Duration::from_millis(400), move || {
            let log = kage_core::taskbar_log_path();
            if log.is_file() {
                let _ = std::process::Command::new("notepad").arg(log).spawn();
            } else if let Some(ui) = weak.upgrade() {
                show_toast(&ui, &timer, t("A barra ainda não registrou nada"));
            }
        });
    });
    handler!(on_restore_bar, |ui, state, timer| {
        {
            let bar = &mut state.borrow_mut().config.taskbar;
            *bar = Taskbar { enabled: bar.enabled, ..Default::default() };
        }
        commit(&ui, &state, &timer, t("Barra de tarefas no padrão do Kage"));
    });
}

// ---------- atualização e novidades ----------

thread_local! {
    /// Última release achada no GitHub, esperando o "Instalar agora".
    static LATEST: RefCell<Option<update::Release>> = const { RefCell::new(None) };
    /// "Instalar agora" da notificação do Windows: instala assim que a procura achar.
    static INSTALL_WHEN_FOUND: Cell<bool> = const { Cell::new(false) };
}

/// "Depois" na notificação do Windows (`kage:depois/0.2.0`): guarda o prazo.
fn later_from_args() -> bool {
    let Some(version) = std::env::args().skip(1).find_map(|a| {
        let (request, version) = kage_core::url_request(&a)?.split_once('/')?;
        (request == kage_core::URL_LATER).then(|| version.to_string())
    }) else {
        return false;
    };
    let _ = Config::edit_file(&kage_core::config_path(), |c| c.general.announce_later(&version, kage_core::unix_now()));
    true
}

fn text_list(texts: impl IntoIterator<Item = impl Into<SharedString>>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(texts.into_iter().map(Into::into).collect::<Vec<SharedString>>()))
}

fn release_notes_model() -> ModelRc<ReleaseNote> {
    let notes: Vec<ReleaseNote> = notes::NOTES
        .iter()
        .map(|n| ReleaseNote {
            version: n.version.into(),
            date: t(n.date).into(),
            title: t(n.title).into(),
            items: text_list(n.items.iter().map(|i| t(i))),
        })
        .collect();
    ModelRc::new(VecModel::from(notes))
}

/// Primeira abertura de uma versão nova: a tela da atualização conta, uma vez, que deu certo. Na
/// primeira instalação não há "de onde" ter vindo, e só anota a versão.
fn welcome_new_version(ui: &App, state: &Shared) {
    let current = update::current_version();
    let seen = state.borrow().config.general.seen_version.clone();
    if seen == current {
        return;
    }
    if !seen.is_empty() && update::is_newer(&current, &seen) {
        let note = notes::NOTES.iter().find(|n| n.version == current);
        ui.set_update_highlights(text_list(update::highlights(note.into_iter().flat_map(|n| n.items.iter().map(|i| t(i))))));
        ui.set_update_from(seen.into());
        ui.set_update_done(true);
        ui.set_dialog(UPDATE_DIALOG);
        draw_banner(ui, &state.borrow());
        spawn_banner(ui, &state.borrow());
        update::refresh_icons();
    }
    let mut s = state.borrow_mut();
    s.config.general.seen_version = current;
    let _ = save(&mut s);
}

/// Procura a última release em segundo plano. Sozinha (`interactive` falso), avisa num cartão
/// quando há versão nova e fica quieta se a internet falhar.
fn start_update_check(ui: &App, state: &Shared, interactive: bool) {
    if matches!(ui.get_update_state(), SEARCHING | INSTALLING) {
        return;
    }
    let before = ui.get_update_state();
    ui.set_update_state(SEARCHING);
    ui.set_update_detail("".into());
    let general = state.borrow().config.general.clone();
    let weak = ui.as_weak();
    let current = update::current_version();
    std::thread::spawn(move || {
        let result = update::latest();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            let install = INSTALL_WHEN_FOUND.take();
            let on_screen = ui.get_dialog() == UPDATE_DIALOG && !ui.get_update_done();
            match result {
                Ok(Some(release)) if update::is_newer(&release.version, &current) => {
                    ui.set_update_state(FOUND);
                    ui.set_update_version(release.version.clone().into());
                    // Zero: a release ainda não tem os arquivos, e a tela não fala de tamanho.
                    let size = Some(update::download_size(&release)).filter(|&bytes| bytes > 0);
                    ui.set_update_size(size.map(|bytes| format!("{} MB", megabytes(bytes))).unwrap_or_default().into());
                    let notes = update::plain_notes(&release.notes);
                    ui.set_update_changes(text_list(update::highlights(update::note_items(&notes))));
                    ui.set_update_items(text_list(update::whole_list(&notes)));
                    ui.invoke_prepare_banner();
                    // Com a tela da atualização aberta, a pessoa já está vendo o que o cartão diria.
                    if !interactive && !on_screen && general.may_announce(&release.version, kage_core::unix_now()) {
                        ui.set_update_card(true);
                    }
                    LATEST.with(|l| *l.borrow_mut() = Some(release));
                    if install {
                        start_update_install(&ui);
                    }
                }
                Ok(_) => {
                    ui.set_update_state(UP_TO_DATE);
                    ui.set_update_checked(time_label().into());
                }
                Err(e) if interactive || on_screen => {
                    ui.set_update_state(FAILED);
                    ui.set_update_stage(-1);
                    ui.set_update_detail(format!("{}.", capitalized(&e)).into());
                }
                Err(_) => {
                    ui.set_update_state(before);
                }
            }
        });
    });
}

/// Baixa, confere e instala a versão achada; no fim reabre o motor e a janela já na nova. A tela da
/// atualização mostra o andamento; fechada, a instalação segue.
fn start_update_install(ui: &App) {
    let Some(release) = LATEST.with(|l| l.borrow().clone()).filter(|_| ui.get_update_state() != INSTALLING) else { return };
    ui.set_update_stage(update::Stage::Download as i32);
    let Some(dir) = update::install_dir() else {
        return update_failed(ui, t("Não achou a pasta do Kage.").into());
    };
    if update::is_dev_build(&dir) {
        return update_failed(ui, t("Esta cópia foi compilada do código (pasta target): atualize pelo código-fonte.").into());
    }
    ui.set_update_state(INSTALLING);
    ui.set_update_progress(0.0);
    ui.set_update_amount("".into());
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        // Só repassa à janela quando o número inteiro da porcentagem muda.
        let shown = Arc::new(AtomicI32::new(-1));
        let progress = {
            let weak = weak.clone();
            move |done: u64, total: u64| {
                let fraction = if total > 0 { (done as f32 / total as f32).min(1.0) } else { 0.0 };
                let percent = (fraction * 100.0) as i32;
                if shown.swap(percent, Ordering::Relaxed) == percent {
                    return;
                }
                let weak = weak.clone();
                let amount = tf("{} de {} MB", &[&megabytes(done), &megabytes(total)]);
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.set_update_progress(fraction);
                        ui.set_update_amount(amount.into());
                    }
                });
            }
        };
        let entered = |stage: update::Stage| {
            let weak = weak.clone();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    ui.set_update_stage(stage as i32);
                    // A janela vai fechar sozinha: quem tinha saído desta tela vê por quê.
                    if stage == update::Stage::Reopen {
                        ui.set_dialog(UPDATE_DIALOG);
                    }
                }
            });
        };
        let installed = update::apply(&release, &dir, progress, entered);
        if installed.is_ok() {
            entered(update::Stage::Reopen);
            engine::restart();
            std::thread::sleep(TIME_TO_READ);
        }
        let _ = slint::invoke_from_event_loop(move || {
            let Some(ui) = weak.upgrade() else { return };
            match installed {
                Ok(()) => reopen_updated(&ui, &dir),
                Err((stage, why)) => {
                    ui.set_update_stage(stage as i32);
                    update_failed(&ui, format!("{}.", capitalized(&why)));
                }
            }
        });
    });
}

/// A instalação parou, no passo que já está em `update-stage`. Com a tela dela fechada, o cartão conta.
fn update_failed(ui: &App, why: String) {
    ui.set_update_state(FAILED);
    ui.set_update_detail(why.into());
    if ui.get_dialog() != UPDATE_DIALOG {
        ui.set_update_card(true);
    }
}

fn megabytes(bytes: u64) -> u64 {
    (bytes + (1 << 19)) >> 20
}

fn capitalized(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Quanto o "Pronto, reabrindo" fica na tela.
const TIME_TO_READ: Duration = Duration::from_millis(800);

/// Abre a janela da versão nova e fecha esta. A nova espera este processo sair antes de aparecer.
fn reopen_updated(ui: &App, dir: &Path) {
    single::let_go(ui.window());
    let pid = std::process::id().to_string();
    match std::process::Command::new(dir.join("kage.exe")).args([single::AFTER_UPDATE_ARG, &pid]).spawn() {
        Ok(next) => {
            single::allow_front(next.id());
            let _ = ui.hide();
            let _ = slint::quit_event_loop();
        }
        Err(e) => update_failed(ui, tf("A versão nova está instalada, mas não reabriu ({}). Feche o Kage e abra de novo.", &[&e])),
    }
}

fn time_label() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let t = unsafe { GetLocalTime() };
    format!("{:02}:{:02}", t.wHour, t.wMinute)
}

/// Pedido da bandeja (ou da linha de comando): qual tela abrir.
fn run_ui_command(ui: &App, state: &Shared, timer: &Rc<Timer>, command: kage_core::UiCommand) {
    use kage_core::UiCommand;
    match command {
        UiCommand::Show => {}
        UiCommand::Updates => {
            ui.set_update_done(false);
            ui.set_dialog(UPDATE_DIALOG);
            start_update_check(ui, state, true);
        }
        // Já achada pela janela: o cartão dela já apareceu, ou a instalação já começou.
        UiCommand::NewVersion if LATEST.with(|l| l.borrow().is_some()) => {}
        UiCommand::NewVersion => start_update_check(ui, state, false),
        UiCommand::Install => {
            ui.set_update_done(false);
            ui.set_dialog(UPDATE_DIALOG);
            if ui.get_update_state() == FOUND {
                start_update_install(ui);
            } else if ui.get_update_state() != INSTALLING {
                INSTALL_WHEN_FOUND.set(true);
                start_update_check(ui, state, true);
            }
        }
        UiCommand::Customize => {
            // A bandeja pode ter trocado o wallpaper agora há pouco: lê do disco.
            let on_screen = Config::load_from(&kage_core::config_path())
                .ok()
                .and_then(|c| c.current_wallpaper().map(str::to_string))
                .filter(|id| state.borrow().config.wallpaper(id).is_some());
            match on_screen {
                Some(id) => ui.invoke_customize_wallpaper(id.into()),
                None => show_toast(ui, timer, t("Nenhum wallpaper na tela para customizar")),
            }
        }
        UiCommand::News => ui.set_dialog(NEWS_DIALOG),
        UiCommand::Taskbar => {
            ui.set_dialog(0);
            ui.set_settings_open(false);
            ui.set_tab(2);
        }
        UiCommand::BarColor(scene, monitor) => {
            ui.set_settings_open(false);
            ui.set_tab(2);
            update_monitors(ui, state);
            {
                let mut s = state.borrow_mut();
                s.bar_place = scene.index() as i32;
                if let Some(id) = s.monitors.iter().find(|m| m.number == monitor).map(|m| m.device.clone()) {
                    s.bar_monitor = Some(id);
                }
            }
            // A bandeja pode ter mudado o estilo agora há pouco.
            if let Ok(config) = Config::load_from(&kage_core::config_path()) {
                state.borrow_mut().config.taskbar = config.taskbar;
            }
            // O seletor pode estar aberto em outra situação: fecha, para nascer de novo com a cor desta.
            ui.invoke_forget_bar_color();
            ui.set_dialog(0);
            refresh(ui, &state.borrow());
            let weak = ui.as_weak();
            Timer::single_shot(Duration::from_millis(50), move || {
                if let Some(ui) = weak.upgrade() {
                    ui.invoke_pick_bar_color(-1);
                }
            });
        }
    }
}

fn wire_updates(ui: &App, state: &Shared, timer: &Rc<Timer>) {
    {
        let weak = ui.as_weak();
        let state = state.clone();
        let timer = timer.clone();
        ui.on_set_tray_icon(move |enabled| {
            let Some(ui) = weak.upgrade() else { return };
            state.borrow_mut().config.general.tray_icon = enabled;
            commit(&ui, &state, &timer, if enabled { t("Ícone na bandeja do sistema") } else { t("Ícone fora da bandeja; o Kage continua rodando") });
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_check_update(move || {
            if let Some(ui) = weak.upgrade() {
                start_update_check(&ui, &state, true);
            }
        });
    }
    {
        let (weak, state) = (ui.as_weak(), state.clone());
        ui.on_update_later(move || {
            let Some(ui) = weak.upgrade() else { return };
            ui.set_update_card(false);
            let mut s = state.borrow_mut();
            s.config.general.announce_later(&ui.get_update_version(), kage_core::unix_now());
            let _ = save(&mut s);
        });
    }
    {
        let weak = ui.as_weak();
        ui.on_apply_update(move || {
            if let Some(ui) = weak.upgrade() {
                start_update_install(&ui);
            }
        });
    }
    {
        let weak = ui.as_weak();
        let state = state.clone();
        let timer = timer.clone();
        ui.on_set_check_updates(move |enabled| {
            let Some(ui) = weak.upgrade() else { return };
            state.borrow_mut().config.general.check_updates = enabled;
            save_only(&ui, &state, &timer, if enabled { t("O Kage vai procurar versão nova ao abrir") } else { t("O Kage não procura mais versão nova sozinho") });
        });
    }
    ui.on_open_releases(|| {
        let _ = std::process::Command::new("explorer").arg(format!("https://github.com/{}/releases", update::REPO)).spawn();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saver_time_lands_on_the_list() {
        let shown: Vec<i32> = [None, Some(60), Some(3600), Some(5), Some(240), Some(100_000)].map(saver_index).into();
        assert_eq!(shown, [0, 1, 8, 1, 3, 8], "um valor escrito à mão nunca vira Desligado");
    }

    #[test]
    fn small_shares_keep_one_decimal() {
        let dot = if kage_core::language() == Language::En { "." } else { "," };
        assert_eq!(percent(0.01), "0%");
        assert_eq!(percent(0.34), format!("0{dot}3%"));
        assert_eq!(percent(9.96), "10%");
        assert_eq!(percent(12.4), "12%");
    }

    #[test]
    fn image_cache_drops_the_least_used() {
        let mut cache = ImageCache::default();
        let now = SystemTime::UNIX_EPOCH;
        let name = |i: usize| PathBuf::from(format!("{i}.jpg"));
        for i in 0..MAX_IMAGES {
            cache.insert(&name(i), now, Image::default());
        }
        // A primeira voltou a aparecer: quem sai é a segunda.
        assert!(cache.get(&name(0), now).is_some());
        cache.insert(&name(MAX_IMAGES), now, Image::default());
        assert_eq!(cache.images.len(), MAX_IMAGES);
        assert!(cache.get(&name(0), now).is_some());
        assert!(cache.get(&name(1), now).is_none());
        // Miniatura refeita (outra data) não reaproveita a antiga.
        assert!(cache.get(&name(0), now + Duration::from_secs(1)).is_none());
    }
}
