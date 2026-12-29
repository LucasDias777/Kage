//! Motor do Kage: toca vídeos, imagens e GIFs atrás dos ícones da área de trabalho.
//!
//! Uso normal: `kage-engine` sem argumentos lê `%APPDATA%\Kage\config.json` e recarrega quando a
//! janela do Kage avisa. O resto serve para teste e para a janela:
//!   kage-engine --thumbnail <arquivo> <saida.jpg>
//!   kage-engine --shrink <arquivo> <saida.jpg> <largura>   (fundo desfocado da janela)
//!   kage-engine <arquivo>                         o mesmo wallpaper em todos os monitores
//!   kage-engine --span <arquivo>                  um wallpaper esticado por todos os monitores
//!   kage-engine --screen 1=<arquivo> --screen 2=<arquivo>   um wallpaper por monitor
//! Opções:
//!   --mode fill|fit|stretch     --seconds N
//!   --fullscreen pause|continue --focus pause|continue      --pause-scope screen|all
//!   --battery pause|continue    --battery-saver pause|continue --remote pause|continue
//!   --app <programa.exe>=pause|ignore|release (pode repetir)
//!   --release-after <segundos>|off   (padrão 120)
//!   --skins                       desenha as skins ativas do Rainmeter.ini
//! Conferência de skin: kage-engine --render-skin <skin.ini> <saida.png> [pasta das skins]
//! Visualização na janela do Kage: kage-engine --preview-skin <skin.ini>   (imagens pela saída)
//! Barra de tarefas: kage-engine --taskbar [processo do motor]   (o motor abre e fecha sozinho)
//! Página da web: kage-engine --web   (o navegador de uma página; o motor abre e fecha sozinho)
//! Foto de uma página: kage-engine --web-shot <atalho.url> <saida.jpg>   (o título ou a falha pela saída, em JSON)

// Na versão final o motor é programa de janela: iniciando com o Windows, não abre console. Chamado
// de um terminal, ele se liga ao console de quem chamou para as mensagens continuarem aparecendo.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod carousel;
mod desktop;
mod from_config;
mod gpu;
mod image;
mod input;
mod layout;
mod media;
mod monitors;
mod now_playing;
mod pause;
mod probe;
#[cfg(test)]
mod resume_probe;
mod saver;
mod scene;
mod skinhost;
mod skins;
mod sound;
mod static_wallpaper;
mod still;
mod surface;
mod sysinfo;
mod taskbar;
mod thumb;
mod toast;
mod tray;
mod video;
mod watch;
mod web;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, ERROR_INVALID_WINDOW_HANDLE, RECT};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_FULL, MFShutdown, MFStartup};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, PostMessageW, QS_ALLINPUT,
    TranslateMessage,
};
use windows_core::BOOL;

use media::Source;
use pause::{AppAction, Reason, Rule, Rules, Scope};
use scene::Scene;

static RUNNING: AtomicBool = AtomicBool::new(true);

const DEFAULT_RELEASE_AFTER: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FitMode {
    Fill,
    Fit,
    Stretch,
}

/// Como os wallpapers se distribuem pelos monitores: Tela, Span ou Duplicar.
#[derive(Clone, Debug, PartialEq)]
enum Arrangement {
    /// O mesmo wallpaper em todos os monitores.
    Duplicate(PathBuf),
    /// Um wallpaper esticado pela tela virtual inteira.
    Span(PathBuf),
    /// Um wallpaper por monitor, pelo número dele.
    PerScreen(Vec<(usize, PathBuf)>),
}

/// De onde vêm as skins no modo de teste. No modo normal elas vêm do config.json, pelo `SkinHost`.
#[derive(Clone, Debug, PartialEq)]
enum SkinSource {
    None,
    /// As ativas no Rainmeter.ini (opção --skins).
    Rainmeter,
}

#[derive(Debug, PartialEq)]
struct Args {
    arrangement: Arrangement,
    mode: FitMode,
    seconds: Option<u64>,
    rules: Rules,
    release_after: Option<Duration>,
    skins: SkinSource,
    /// Ajustes do "Customizar" de cada arquivo.
    looks: Vec<(PathBuf, kage_core::Look)>,
}

/// O que a cena faz quando a janela do Kage manda recarregar: aplica as skins na hora e diz se
/// o wallpaper mudou (aí a cena é refeita).
type OnReload<'a> = dyn FnMut(&mut skinhost::SkinHost) -> bool + 'a;

/// Por que a cena terminou.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Reload,
    Quit,
    /// O driver de vídeo foi trocado ou reiniciado: a GPU precisa ser criada de novo.
    GpuLost,
    /// O Explorer reiniciou e levou a camada atrás dos ícones: as telas são presas de novo.
    DesktopLost,
}

/// Espera entre tentativas de criar a GPU de novo enquanto o driver de vídeo termina de instalar.
const GPU_RETRY: Duration = Duration::from_secs(2);
/// Pausa depois de um erro das skins, para não tentar de novo sem parar.
const ERROR_PAUSE: Duration = Duration::from_secs(1);
/// Quanto esperar o Explorer voltar depois de reiniciar, antes de desistir do wallpaper.
const WORKERW_WAIT: Duration = Duration::from_secs(60);

fn exit_code(result: windows_core::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Erro: {error}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let mut raw: Vec<String> = std::env::args().skip(1).collect();
    // O navegador de uma página divide só o programa com o motor: nada do que vem depois vale para ele.
    if raw.first().is_some_and(|a| a == web::ARG) {
        return ExitCode::from(u8::try_from(kage_web::run()).unwrap_or(1));
    }
    #[cfg(not(debug_assertions))]
    unsafe {
        let _ = windows::Win32::System::Console::AttachConsole(windows::Win32::System::Console::ATTACH_PARENT_PROCESS);
    }
    // As imagens da janela do Kage saem no idioma escolhido nela, ou no que vier em --language.
    if raw.first().is_some_and(|a| a == "--render-skin" || a == "--preview-skin") {
        let asked = raw.iter().position(|a| a == "--language").filter(|i| i + 1 < raw.len()).map(|i| raw.drain(i..i + 2).next_back());
        kage_core::set_language(match asked.flatten() {
            Some(code) => kage_core::Language::ALL.into_iter().find(|l| l.code() == code).unwrap_or_default(),
            None => kage_core::Config::load_from(&kage_core::config_path()).map(|c| c.general.language).unwrap_or_default(),
        });
    }
    if raw.is_empty() {
        // Sem console, o erro só chega a alguém pelo registro.
        return exit_code(run_from_config().inspect_err(|e| log(&format!("O motor não abriu: {e}"))));
    }
    if raw.first().is_some_and(|a| a == taskbar::ARG) {
        LOG_OF_TASKBAR.store(true, Ordering::Relaxed);
        return exit_code(kage_taskbar::run(raw.get(1).and_then(|pid| pid.parse().ok()), log));
    }
    let of_page = raw.first().is_some_and(|a| a == "--thumbnail")
        && raw.get(1).is_some_and(|f| media::kind_of(Path::new(f)) == Some(media::MediaKind::Web));
    if of_page || raw.first().is_some_and(|a| a == "--web-shot") {
        let (Some(shortcut), Some(output)) = (raw.get(1), raw.get(2)) else {
            eprintln!("Uso: kage-engine --web-shot <atalho.url> <saida.jpg>");
            return ExitCode::from(2);
        };
        let shot = web::shoot(Path::new(shortcut), Path::new(output));
        if !of_page {
            // A janela pode ter fechado enquanto a página abria: sem ninguém ouvindo, `println!` derrubaria tudo.
            let _ = std::io::Write::write_all(&mut std::io::stdout(), format!("{}\n", web::answer(&shot)).as_bytes());
        }
        return match shot {
            Ok(_) => ExitCode::SUCCESS,
            Err((_, detail)) => {
                eprintln!("Erro: {detail}");
                ExitCode::FAILURE
            }
        };
    }
    if matches!(raw.first().map(String::as_str), Some("--thumbnail" | "--shrink")) {
        let (Some(input), Some(output)) = (raw.get(1), raw.get(2)) else {
            eprintln!("Uso: kage-engine --thumbnail <arquivo> <saida.jpg> | --shrink <arquivo> <saida.jpg> <largura>");
            return ExitCode::from(2);
        };
        let width = raw.get(3).and_then(|w| w.parse().ok()).filter(|_| raw[0] == "--shrink");
        return exit_code(with_media_foundation(|| {
            let wic = imaging()?;
            match width {
                Some(width) => thumb::make_sized(&wic, Path::new(input), Path::new(output), width),
                None => thumb::make(&wic, Path::new(input), Path::new(output)),
            }
        }));
    }
    if raw.first().map(String::as_str) == Some("--render-skin") {
        let (Some(ini), Some(out)) = (raw.get(1), raw.get(2)) else {
            eprintln!("Uso: kage-engine --render-skin <skin.ini> <saida.png> [pasta das skins]");
            return ExitCode::from(2);
        };
        // A pasta vem quando a skin ainda não foi instalada (pacote sendo conferido).
        let root = raw.get(3).map_or_else(|| skinhost::skins_root_for(Path::new(ini)), PathBuf::from);
        return match with_media_foundation(|| render_skin(Path::new(ini), Path::new(out), &root)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Erro: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if raw.first().map(String::as_str) == Some("--preview-skin") {
        let Some(ini) = raw.get(1) else {
            eprintln!("Uso: kage-engine --preview-skin <skin.ini>");
            return ExitCode::from(2);
        };
        return exit_code(with_media_foundation(|| preview_skin(Path::new(ini))));
    }
    let args = match parse_args(raw.into_iter()) {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            eprintln!(
                "Uso: kage-engine <arquivo> | --span <arquivo> | --screen N=<arquivo> ... [opções]\n\
                 Veja as opções no topo de src/main.rs."
            );
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Erro: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Quem lê e grava imagens.
fn imaging() -> windows_core::Result<windows::Win32::Graphics::Imaging::IWICImagingFactory> {
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
    unsafe { CoCreateInstance(&windows::Win32::Graphics::Imaging::CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn parse_rule(value: Option<String>, option: &str) -> Result<Rule, String> {
    match value.as_deref() {
        Some("pause") => Ok(Rule::Pause),
        Some("continue") => Ok(Rule::Continue),
        other => Err(format!("{option} aceita pause ou continue, não {other:?}")),
    }
}

fn parse_args(mut raw: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut duplicate = None;
    let mut span = None;
    let mut screens: Vec<(usize, PathBuf)> = Vec::new();
    let mut mode = FitMode::Fill;
    let mut seconds = None;
    let mut rules = Rules::default();
    let mut release_after = Some(DEFAULT_RELEASE_AFTER);
    let mut skins = SkinSource::None;

    while let Some(arg) = raw.next() {
        match arg.as_str() {
            "--span" => span = Some(PathBuf::from(raw.next().ok_or("--span precisa de um arquivo")?)),
            "--screen" => {
                let value = raw.next().ok_or("--screen precisa de N=arquivo")?;
                let (number, file) = value.split_once('=').ok_or(format!("use N=arquivo em vez de {value}"))?;
                let number = number.trim().parse().map_err(|_| format!("monitor inválido: {number}"))?;
                screens.push((number, PathBuf::from(file)));
            }
            "--mode" => {
                mode = match raw.next().as_deref() {
                    Some("fill") => FitMode::Fill,
                    Some("fit") => FitMode::Fit,
                    Some("stretch") => FitMode::Stretch,
                    other => return Err(format!("modo inválido: {other:?}")),
                };
            }
            "--seconds" => {
                let value = raw.next().ok_or("--seconds precisa de um número")?;
                seconds = Some(value.parse().map_err(|_| format!("segundos inválidos: {value}"))?);
            }
            "--fullscreen" => rules.fullscreen = parse_rule(raw.next(), "--fullscreen")?,
            "--focus" => rules.focus = parse_rule(raw.next(), "--focus")?,
            "--battery" => rules.battery = parse_rule(raw.next(), "--battery")?,
            "--battery-saver" => rules.battery_saver = parse_rule(raw.next(), "--battery-saver")?,
            "--remote" => rules.remote_desktop = parse_rule(raw.next(), "--remote")?,
            "--pause-scope" => {
                rules.scope = match raw.next().as_deref() {
                    Some("screen") => Scope::PerScreen,
                    Some("all") => Scope::All,
                    other => return Err(format!("--pause-scope aceita screen ou all, não {other:?}")),
                };
            }
            "--app" => {
                let value = raw.next().ok_or("--app precisa de programa.exe=ação")?;
                let (exe, action) = value.split_once('=').ok_or(format!("use programa.exe=ação em vez de {value}"))?;
                let action = match action {
                    "pause" => AppAction::Pause,
                    "ignore" => AppAction::Ignore,
                    "release" => AppAction::Release,
                    other => return Err(format!("ação de app inválida: {other}")),
                };
                rules.apps.push((exe.trim().to_ascii_lowercase(), action));
            }
            "--skins" => skins = SkinSource::Rainmeter,
            "--release-after" => {
                let value = raw.next().ok_or("--release-after precisa de segundos ou off")?;
                release_after = match value.as_str() {
                    "off" => None,
                    n => Some(Duration::from_secs(n.parse().map_err(|_| format!("segundos inválidos: {n}"))?)),
                };
            }
            _ if arg.starts_with("--") => return Err(format!("opção desconhecida: {arg}")),
            _ if duplicate.is_none() => duplicate = Some(PathBuf::from(arg)),
            _ => return Err(format!("argumento a mais: {arg}")),
        }
    }

    let arrangement = match (duplicate, span, screens.is_empty()) {
        (Some(file), None, true) => Arrangement::Duplicate(file),
        (None, Some(file), true) => Arrangement::Span(file),
        (None, None, false) => Arrangement::PerScreen(screens),
        (None, None, true) => return Err("informe um arquivo".into()),
        _ => return Err("escolha só uma disposição: arquivo, --span ou --screen".into()),
    };
    for file in arrangement_files(&arrangement) {
        if !file.is_file() {
            return Err(format!("arquivo não encontrado: {}", file.display()));
        }
        if media::kind_of(file).is_none() {
            return Err(format!("formato não suportado: {}", file.display()));
        }
    }
    Ok(Args { arrangement, mode, seconds, rules, release_after, skins, looks: Vec::new() })
}

fn arrangement_files(arrangement: &Arrangement) -> Vec<&Path> {
    match arrangement {
        Arrangement::Duplicate(file) | Arrangement::Span(file) => vec![file.as_path()],
        Arrangement::PerScreen(list) => list.iter().map(|(_, file)| file.as_path()).collect(),
    }
}

fn run(args: &Args) -> windows_core::Result<()> {
    with_media_foundation(|| {
        unsafe {
            let _ = SetConsoleCtrlHandler(Some(on_ctrl_c), true);
        }
        let _window = watch::SystemWindow::create()?;
        let gpu = gpu::Gpu::new()?;
        let mut host = skinhost::SkinHost::new(false)?;
        if args.skins == SkinSource::Rainmeter {
            host.apply(&skinhost::rainmeter_entries(), &[], &monitors::enumerate());
        }
        play(args, &gpu, &mut host, &mut |_| false, &mut None).map(|_| ())
    })
}

fn load_config() -> kage_core::Config {
    let config = kage_core::Config::load_from(&kage_core::config_path()).unwrap_or_else(|e| {
        log(&e);
        kage_core::Config::default()
    });
    kage_core::set_language(config.general.language);
    // Fora dos argumentos da cena: mudar estes dois não pode refazê-la, senão o vídeo reiniciaria.
    sound::configure(&config.general);
    watch::set_restart_after_lock(config.performance.restart_after_lock);
    config
}

/// As skins que o motor deve abrir (nenhuma com o desenho de skins desligado).
fn skin_list(config: &kage_core::Config) -> Vec<kage_core::SkinEntry> {
    if config.skins.enabled { config.skins.items.clone() } else { Vec::new() }
}

/// Modo normal: lê a configuração, toca, e aplica o que a janela do Kage mudar. As skins vivem
/// fora da cena do wallpaper: mudar só skin não reinicia o vídeo, e sem wallpaper elas continuam.
fn run_from_config() -> windows_core::Result<()> {
    if let Some(engine) = watch::running_engine() {
        unsafe {
            let _ = PostMessageW(Some(engine), kage_core::MSG_RELOAD, WPARAM(0), LPARAM(0));
        }
        println!("O motor do Kage já está rodando; pedi para ele recarregar a configuração.");
        return Ok(());
    }
    with_media_foundation(|| {
        unsafe {
            let _ = SetConsoleCtrlHandler(Some(on_ctrl_c), true);
        }
        let window = watch::SystemWindow::create()?;
        log(&format!("Motor do Kage iniciado. Configuração: {}", kage_core::config_path().display()));
        let mut config = load_config();
        tray::init(window.hwnd());
        tray::set_visible(config.general.tray_icon);
        carousel::configure(&config.carousel);
        saver::configure(&config.screen_saver);
        // Antes da placa de vídeo: a barra não depende dela.
        taskbar::follow(&config.taskbar);
        let Some(mut gpu) = wait_for_gpu() else {
            taskbar::stop();
            tray::remove();
            return Ok(());
        };
        let mut host = skinhost::SkinHost::new(true)?;
        // Já passou da hora enquanto o computador estava desligado: começa pelo próximo.
        carousel::poll(true);
        if watch::take_reload() {
            config = load_config();
            saver::configure(&config.screen_saver);
        }
        // A cena que sai numa troca, até a nova ter o que mostrar.
        let mut leaving: Option<Scene> = None;
        loop {
            if gpu.is_lost() {
                saver::stop(&gpu, None);
                leaving = None;
                match recreate_gpu(&mut host) {
                    Some(fresh) => gpu = fresh,
                    None => break,
                }
            }
            let monitors = monitors::enumerate();
            if adopt_monitor_ids(&config, &monitors) {
                config = load_config();
            }
            host.apply(&skin_list(&config), &config.skins.favorites, &monitors);
            still::configure(config.general.desktop_picture);
            let scene = from_config::args(&config, &monitors);
            let mut fresh = None;
            let outcome = {
                let mut on_reload = |host: &mut skinhost::SkinHost| {
                    let next = load_config();
                    tray::set_visible(next.general.tray_icon);
                    carousel::configure(&next.carousel);
                    saver::configure(&next.screen_saver);
                    taskbar::follow(&next.taskbar);
                    // Fora da cena: ligar ou desligar não recomeça o vídeo.
                    still::configure(next.general.desktop_picture);
                    let monitors = monitors::enumerate();
                    host.apply(&skin_list(&next), &next.skins.favorites, &monitors);
                    let rebuild = from_config::args(&next, &monitors) != scene;
                    fresh = Some(next);
                    rebuild
                };
                match &scene {
                    Some(args) => match play(args, &gpu, &mut host, &mut on_reload, &mut leaving) {
                        Ok(outcome) => outcome,
                        Err(_) if gpu.is_lost() => Outcome::GpuLost,
                        // A troca do papel de parede levou a camada atrás dos ícones no meio da montagem.
                        Err(e) if still::shaken() && e.code() == ERROR_INVALID_WINDOW_HANDLE.to_hresult() => {
                            Outcome::DesktopLost
                        }
                        Err(e) => {
                            log(&format!("Erro: {e}"));
                            saver::stop(&gpu, leaving.as_mut());
                            // No carrossel, o wallpaper anterior fica na tela até o próximo abrir.
                            if !config.carousel.enabled {
                                leaving = None;
                            }
                            // A imagem dele fica parada; o som não pode continuar sozinho.
                            if let Some(before) = &mut leaving {
                                before.silence();
                            }
                            if leaving.is_none() {
                                gpu.trim();
                                desktop::refresh_wallpaper();
                            }
                            carousel::skip_soon();
                            idle(&gpu, &mut host, &mut on_reload)
                        }
                    },
                    None => {
                        saver::stop(&gpu, leaving.as_mut());
                        still::scene(Vec::new(), &monitors.iter().collect::<Vec<_>>());
                        if leaving.take().is_some() {
                            gpu.trim();
                            desktop::refresh_wallpaper();
                        }
                        log(&format!("Nenhum wallpaper escolhido; {} skin(s) na tela.", host.len()));
                        idle(&gpu, &mut host, &mut on_reload)
                    }
                }
            };
            if let Some(next) = fresh {
                config = next;
            }
            // Só uma cena que passa as telas para a seguinte segue com o protetor de tela por cima.
            if leaving.is_none() || outcome != Outcome::Reload {
                saver::stop(&gpu, leaving.as_mut());
            }
            match outcome {
                Outcome::Quit => break,
                Outcome::Reload => log("Configuração mudou; refazendo a cena do wallpaper."),
                Outcome::GpuLost | Outcome::DesktopLost => {}
            }
        }
        saver::close(&gpu);
        tray::remove();
        taskbar::stop();
        still::finish();
        // Uma página da cena que ficou para trás também precisa fechar.
        drop(leaving);
        web::finish();
        log("Motor do Kage encerrado.");
        Ok(())
    })
}

/// Cria a GPU de novo depois que o driver de vídeo foi trocado ou reiniciado. Enquanto o driver
/// termina de instalar a criação pode falhar: tenta de novo a cada `GPU_RETRY`, atendendo as
/// mensagens. `None` quando pedem para encerrar no meio.
fn recreate_gpu(host: &mut skinhost::SkinHost) -> Option<gpu::Gpu> {
    log("A placa de vídeo reiniciou (driver trocado ou recuperado); refazendo a GPU, o wallpaper e as skins.");
    host.release_gpu();
    let fresh = wait_for_gpu();
    if fresh.is_some() {
        log("GPU pronta de novo.");
    }
    fresh
}

/// Cria a GPU, esperando enquanto ela não está pronta (driver instalando, computador ligando). `None` se
/// pediram para fechar no meio.
fn wait_for_gpu() -> Option<gpu::Gpu> {
    let mut last_error = None;
    loop {
        pump_messages();
        if !RUNNING.load(Ordering::SeqCst) || watch::quit_requested() {
            return None;
        }
        match gpu::Gpu::new() {
            Ok(fresh) if !fresh.is_lost() => return Some(fresh),
            Ok(_) => {}
            Err(e) => {
                let message = format!("A GPU ainda não está pronta: {e}");
                if last_error.as_ref() != Some(&message) {
                    log(&message);
                    last_error = Some(message);
                }
            }
        }
        taskbar::poll();
        tray::poll();
        unsafe {
            MsgWaitForMultipleObjects(None, false, GPU_RETRY.as_millis() as u32, QS_ALLINPUT);
        }
    }
}

/// Grava no config a identificação estável dos monitores no lugar do nome do Windows
/// (`\\.\DISPLAY1`), que muda numa troca de driver. Verdadeiro quando gravou.
fn adopt_monitor_ids(config: &kage_core::Config, monitors: &[monitors::Monitor]) -> bool {
    let pairs = monitors::id_pairs(monitors);
    if !config.clone().adopt_monitor_ids(&pairs) {
        return false;
    }
    match kage_core::Config::edit_file(&kage_core::config_path(), |c| {
        c.adopt_monitor_ids(&pairs);
    }) {
        Ok(_) => {
            log("Monitores agora guardados pelo modelo da tela, que não muda com o driver de vídeo.");
            true
        }
        Err(e) => {
            log(&format!("Não gravou a identificação dos monitores: {e}"));
            false
        }
    }
}

/// Sem wallpaper: só as skins, até a janela do Kage mandar recarregar ou encerrar.
fn idle(gpu: &gpu::Gpu, host: &mut skinhost::SkinHost, on_reload: &mut OnReload) -> Outcome {
    let mut last_error: Option<String> = None;
    loop {
        pump_messages();
        if !RUNNING.load(Ordering::SeqCst) || watch::quit_requested() {
            return Outcome::Quit;
        }
        carousel::poll(!tray::user_paused());
        taskbar::poll();
        tray::poll();
        if watch::take_reload() && on_reload(host) {
            return Outcome::Reload;
        }
        // Sem cena não há protetor de tela, mas um pode estar terminando de sair.
        saver::attend(gpu, &mut [], &[], None, &mut []);
        if watch::take_explorer_restart() {
            log("O Explorer reiniciou; recolocando as skins na camada certa.");
            host.restack();
        }
        let now = Instant::now();
        let failed = match host.tick(gpu, now, &[]) {
            Ok(()) => {
                last_error = None;
                false
            }
            Err(_) if gpu.is_lost() => return Outcome::GpuLost,
            Err(e) => {
                // O mesmo erro uma vez só no log, e uma pausa antes de tentar de novo: a skin que
                // falhou continua pendente e, sem a pausa, o laço giraria sem parar.
                let message = format!("Skins: {e}");
                if last_error.as_ref() != Some(&message) {
                    log(&message);
                    last_error = Some(message);
                }
                true
            }
        };
        let wake = if failed { now + ERROR_PAUSE } else { host.next_wake(now, &[]).min(now + Duration::from_secs(1)) };
        let wake = carousel::next_wake(now, !tray::user_paused()).map_or(wake, |at| wake.min(at));
        let timeout = wake.saturating_duration_since(Instant::now()).as_millis() as u32;
        unsafe {
            MsgWaitForMultipleObjects(None, false, timeout, QS_ALLINPUT);
        }
    }
}

fn with_media_foundation(work: impl FnOnce() -> windows_core::Result<()>) -> windows_core::Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
    }
    let result = work();
    unsafe {
        let _ = MFShutdown();
        CoUninitialize();
    }
    result
}

fn render_skin(ini: &Path, out: &Path, root: &Path) -> windows_core::Result<()> {
    let gpu = gpu::Gpu::new()?;
    let mut skin = load_skin(ini, root)?;
    skin.show_example();
    // Imagem de exemplo no lugar da capa do disco.
    let package = ini.strip_prefix(root).ok().and_then(|p| p.components().next()).map(|p| root.join(p));
    let cover = package.map(|p| p.join("@Resources").join("Capa.png")).filter(|c| c.is_file());
    let (w, h) = skins::render_to_png(&gpu, &mut skin, &kage_skins::Demo { cover, ..Default::default() }, &skins::local_datetime(), out)?;
    println!("Skin {} desenhada em {w}x{h}: {}", skin.config, out.display());
    Ok(())
}

fn load_skin(ini: &Path, root: &Path) -> windows_core::Result<kage_skins::Skin> {
    kage_skins::Skin::load_with(ini, root, kage_core::language().code(), &Default::default())
        .map_err(|e| windows_core::Error::new(E_FAIL, e))
}

/// Desenha a skin para a janela do Kage, sem pô-la na área de trabalho. Cada imagem sai como
/// largura, altura (u32) e os pixels. Quando a janela fecha a entrada, ou o próprio Kage, acaba.
fn preview_skin(ini: &Path) -> windows_core::Result<()> {
    use std::io::Write;
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        std::process::exit(0);
    });
    let gpu = gpu::Gpu::new()?;
    let mut skin = load_skin(ini, &skinhost::skins_root_for(ini))?;
    let mut out = std::io::stdout().lock();
    skins::preview(&gpu, &mut skin, kage_core::language().code(), |width, height, pixels| {
        let header = [width.to_le_bytes(), height.to_le_bytes()].concat();
        out.write_all(&header).and_then(|_| out.write_all(pixels)).and_then(|_| out.flush()).is_ok()
    })
}

/// Motivos de pausa em que o monitor nem aparece: não adianta atualizar skin nele.
fn hides(reason: &Reason) -> bool {
    matches!(reason, Reason::Covered | Reason::Fullscreen | Reason::Locked)
}

/// Monitor escondido cujo vídeo segue tocando em outro monitor: a imagem dele é refeita poucas
/// vezes por segundo, para já estar no ponto certo quando a janela da frente sair. Parada, ela
/// aparecia no ponto antigo e pulava para o atual.
const HIDDEN_REFRESH: Duration = Duration::from_millis(250);

/// Quanto a cena anterior espera pela nova antes de sair de qualquer jeito. Uma página demora mais que um arquivo;
/// passado o tempo dela, a tela fica com a última imagem da cena anterior, parada, até ela abrir.
const HAND_OVER_LIMIT: Duration = Duration::from_secs(5);
const PAGE_HAND_OVER_LIMIT: Duration = Duration::from_secs(20);

/// A cena anterior acaba. Cada tela que ainda não tem imagem própria fica com a janela dela e com o que ela
/// mostrava, em vez de deixar à vista o papel de parede do Windows.
fn retire(gpu: &gpu::Gpu, surfaces: &mut [surface::Surface], mut old: Scene) {
    for s in surfaces.iter_mut().filter(|s| s.is_waiting()) {
        if let Ok(Some(picture)) = old.snapshot(gpu, s.monitor.rect) {
            s.hold(picture);
        }
        if let Some(screen) = old.screen(s.monitor.rect) {
            s.adopt(screen);
        }
    }
    let uncovers = old.uncovers();
    drop(old);
    if uncovers && !still::repaint_soon() {
        desktop::refresh_wallpaper();
    }
}

/// A miniatura da página no encaixe desta tela, para quando não há nada nela: o Windows acabou de ligar.
fn page_thumbnail(
    gpu: &gpu::Gpu,
    s: &mut surface::Surface,
    file: &Path,
    fit: impl Fn(&mut surface::Surface, (u32, u32)),
) -> windows_core::Result<surface::Snapshot> {
    let image = image::StillImage::open(gpu, file)?;
    fit(s, image.size);
    let picture = s.blank(gpu)?;
    s.compose_bitmap(gpu, Some(&image.bitmap), image.size, &picture.texture)?;
    Ok(picture)
}

/// Se o quadro novo da fonte vai para esta tela agora.
fn draws(reason: &Option<Reason>, since_last: Duration) -> bool {
    match reason {
        None => true,
        Some(r) => hides(r) && since_last >= HIDDEN_REFRESH,
    }
}

fn play(
    args: &Args,
    gpu: &gpu::Gpu,
    host: &mut skinhost::SkinHost,
    on_reload: &mut OnReload,
    leaving: &mut Option<Scene>,
) -> windows_core::Result<Outcome> {
    let all = monitors::enumerate();
    for m in &all {
        log(&format!(
            "Monitor {}: {} ({}) {}x{}{}",
            m.number,
            m.device_name,
            m.id,
            m.width(),
            m.height(),
            if m.primary { " (principal)" } else { "" }
        ));
    }

    // Cada arquivo abre uma fonte só, mesmo que apareça em vários monitores.
    let assignments: Vec<(&monitors::Monitor, &Path)> = match &args.arrangement {
        Arrangement::Duplicate(file) | Arrangement::Span(file) => {
            all.iter().map(|m| (m, file.as_path())).collect()
        }
        Arrangement::PerScreen(list) => {
            let mut out = Vec::new();
            for (number, file) in list {
                let monitor = all.iter().find(|m| m.number == *number).ok_or_else(|| {
                    windows_core::Error::new(E_INVALIDARG, format!("o monitor {number} não existe"))
                })?;
                out.push((monitor, file.as_path()));
            }
            out
        }
    };

    let mut workerw = wait_for_workerw()?;

    let look_of = |file: &Path| args.looks.iter().find(|(p, _)| p == file).map(|(_, l)| *l).unwrap_or_default();

    let mut opened: Vec<Option<Source>> = Vec::new();
    // Mídia que já está na cena anterior: passa para esta e o vídeo segue de onde está.
    let mut kept: Vec<(usize, usize)> = Vec::new();
    let mut source_files: Vec<PathBuf> = Vec::new();
    let mut index_of: HashMap<PathBuf, usize> = HashMap::new();
    let mut surfaces = Vec::new();
    for (monitor, file) in &assignments {
        let key = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
        let index = match index_of.get(&key) {
            Some(&i) => i,
            None => {
                let index = opened.len();
                match leaving.as_ref().and_then(|b| b.find(file, &look_of(file))) {
                    Some(slot) => {
                        kept.push((index, slot));
                        opened.push(None);
                    }
                    None => opened.push(Some(Source::open(gpu, file)?)),
                }
                source_files.push(file.to_path_buf());
                index_of.insert(key, index);
                index
            }
        };
        surfaces.push(match leaving {
            Some(b) if b.covers(monitor.rect) => surface::Surface::waiting(monitor, index),
            _ => surface::Surface::new(gpu, workerw, monitor, index)?,
        });
    }

    wait_until_ready(&opened.iter().flatten().collect::<Vec<_>>(), &mut || {
        if let Some(before) = leaving {
            before.tick(gpu);
            // Se a pessoa voltar com a cena nova ainda abrindo, a anterior volta para a área de trabalho.
            saver::attend(gpu, &mut [], &[], Some(before), &mut []);
        }
    })?;
    // Até aqui, um arquivo que não abre deixa a cena anterior inteira com quem chamou.
    let mut before = leaving.take();
    for (index, slot) in kept {
        opened[index] = before.as_mut().and_then(|b| b.take(slot));
    }
    // Só agora, com a nova pronta para tocar: o que passou para ela segue com som, sem corte.
    if let Some(before) = &mut before {
        before.silence();
    }
    let mut sources: Vec<Source> = opened.into_iter().flatten().collect();
    if sources.len() != source_files.len() {
        return Err(windows_core::Error::new(E_FAIL, "uma mídia da cena anterior se perdeu na troca"));
    }

    // "Customizar": velocidade na fonte, cores na tela.
    for (source, file) in sources.iter_mut().zip(&source_files) {
        let look = look_of(file);
        if look != kage_core::Look::default() {
            log(&format!(
                "Customizar {}: velocidade {}%, brilho {}%, contraste {}%, saturação {}%",
                file.display(),
                look.speed,
                look.brightness,
                look.contrast,
                look.saturation
            ));
        }
        match source {
            Source::Video(video) => video.rate = (look.speed / 100.0).clamp(0.25, 4.0) as f64,
            Source::Gif(gif) => gif.speed = look.speed / 100.0,
            Source::Web(web) => web.rate = (look.speed / 100.0).clamp(0.25, 4.0) as f64,
            Source::Still(_) => {}
        }
    }
    for s in &mut surfaces {
        s.set_colors(gpu, &look_of(&source_files[s.source]))?;
    }

    // Encaixe de cada tela; no Span o canvas é a tela virtual inteira.
    let is_span = matches!(args.arrangement, Arrangement::Span(_));
    let span_canvas = layout::bounding(surfaces.iter().map(|s| s.monitor.rect));
    let fit = |s: &mut surface::Surface, size: (u32, u32)| {
        let canvas = if is_span { span_canvas } else { s.monitor.rect };
        s.set_placement(layout::clip(&layout::place(size, canvas, args.mode), s.monitor.rect), size);
    };
    for (i, source) in sources.iter_mut().enumerate() {
        let Source::Web(web) = source else { continue };
        web.start_over();
        web.adapter = gpu.adapter_id();
        web.set_size(web::page_size(surfaces.iter().filter(|s| s.source == i).map(|s| s.monitor.rect), is_span));
        // Sem cena anterior para mostrar enquanto a página abre. Sem miniatura também, fica o que o Windows tem.
        let thumbnail = kage_core::thumbnails_dir().join(format!("{}.jpg", kage_core::wallpaper_id(&source_files[i])));
        for s in surfaces.iter_mut().filter(|s| s.source == i && !s.is_waiting() && web.picture().is_none()) {
            if let Ok(picture) = page_thumbnail(gpu, s, &thumbnail, &fit) {
                s.hold(picture);
            }
        }
    }
    let mut sizes: Vec<(u32, u32)> = sources.iter().map(|s| s.size().unwrap_or((1920, 1080))).collect();
    for s in &mut surfaces {
        fit(s, sizes[s.source]);
    }

    for (i, source) in sources.iter().enumerate() {
        let (w, h) = source.size().unwrap_or((0, 0));
        let kind = match source {
            Source::Video(_) => "vídeo",
            Source::Still(_) => "imagem",
            Source::Gif(_) => "GIF",
            Source::Web(web) if web.is_youtube() => "vídeo do YouTube",
            Source::Web(_) => "página",
        };
        let screens: Vec<String> =
            surfaces.iter().filter(|s| s.source == i).map(|s| s.monitor.number.to_string()).collect();
        log(&format!("Fonte {}: {kind} {w}x{h} no(s) monitor(es) {}", i + 1, screens.join(", ")));
    }
    log(&format!(
        "Disposição {}, modo {:?}, liberar memória {}",
        arrangement_name(&args.arrangement),
        args.mode,
        match args.release_after {
            Some(d) => format!("após {} s pausado", d.as_secs()),
            None => "nunca".into(),
        }
    ));

    let voices = surfaces.iter().filter(|s| matches!(sources[s.source], Source::Video(_) | Source::Web(_)));
    let speaker = sound::speaker(voices.map(|s| (&s.monitor, s.source)));
    let targets = surfaces.iter().map(|s| {
        let file = &source_files[s.source];
        let video = match &sources[s.source] {
            Source::Video(_) => true,
            Source::Web(web) => web.is_youtube(),
            Source::Still(_) | Source::Gif(_) => false,
        };
        still::Target::new(&s.monitor, file, &look_of(file), s.placement(), video)
    });
    let without: Vec<_> = all.iter().filter(|m| !surfaces.iter().any(|s| s.monitor == **m)).collect();
    still::scene(targets.collect(), &without);

    let monitor_rects: Vec<RECT> = surfaces.iter().map(|s| s.monitor.rect).collect();
    let all_rects: Vec<RECT> = all.iter().map(|m| m.rect).collect();
    let mut watcher = watch::Watcher::new(!args.rules.apps.is_empty())?;
    let mut reasons: Vec<Option<Reason>> = vec![None; surfaces.len()];
    let mut drawn_once = vec![false; surfaces.len()];
    let mut drawn_at = vec![Instant::now(); surfaces.len()];
    // A imagem da página que cada tela mostra.
    let mut drawn_frame = vec![0u64; surfaces.len()];
    let mut paused_since: Vec<Option<Instant>> = vec![None; sources.len()];
    let mut release_now = false;
    let mut first_decision = true;
    let mut trims = TrimSchedule::default();

    let started = Instant::now();
    let deadline = args.seconds.map(|s| started + Duration::from_secs(s));
    let opens_page = sources.iter().any(|s| matches!(s, Source::Web(web) if web.picture().is_none()));
    let hand_over_limit = if opens_page { PAGE_HAND_OVER_LIMIT } else { HAND_OVER_LIMIT };
    let mut presented = 0u64;
    let mut outcome = Outcome::Quit;
    let mut hand_over = false;
    let mut moved = false;

    while RUNNING.load(Ordering::SeqCst) {
        pump_messages();
        let now = Instant::now();
        if deadline.is_some_and(|d| now >= d) || watch::quit_requested() {
            break;
        }
        if watch::take_reload() {
            if on_reload(host) {
                outcome = Outcome::Reload;
                hand_over = true;
                break;
            }
            log("Configuração mudou sem mexer no wallpaper; a cena continua.");
        }
        if watcher.display_changed() {
            if gpu.is_lost() {
                outcome = Outcome::GpuLost;
                break;
            }
            // Monitor ligado, desligado ou com resolução nova: monta as telas de novo. Jogo em tela
            // cheia também dispara este aviso sem mudar tamanho nenhum; aí cada tela continua no
            // encaixe que já tem, e o vídeo volta de onde parou.
            if monitors::enumerate() != all {
                log("Os monitores mudaram; reorganizando as telas.");
                outcome = Outcome::Reload;
                break;
            }
            log("O Windows avisou de mudança de tela, mas os monitores são os mesmos; a cena continua.");
        }
        // Explorer reiniciado (instalador, travamento, Gerenciador de Tarefas): a camada atrás dos
        // ícones morre junto e as telas presas nela somem, sem erro nenhum ao apresentar quadros.
        let taskbar_again = watch::take_explorer_restart();
        // A imagem do Kage como papel de parede do Windows também pode levar a camada, ou trocá-la por
        // outra. O Explorer é o mesmo: basta prender as telas na camada nova, e o vídeo nem para.
        moved |= still::take_layer().is_some_and(|layer| layer != workerw);
        if !taskbar_again && still::shaken() && (moved || !desktop::is_alive(workerw)) {
            let Ok(layer) = scene::hang_again(gpu, &mut surfaces, &sources, &mut drawn_once) else {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            };
            (workerw, moved) = (layer, false);
            host.restack();
            log("A camada atrás dos ícones mudou com o papel de parede do Windows; as telas foram para a nova.");
        }
        if taskbar_again || !desktop::is_alive(workerw) {
            host.restack();
            // O aviso da barra nova chega depois da camada nova: se esta cena já está na camada
            // de agora (foi montada depois do reinício), não há o que refazer.
            let current = taskbar_again && desktop::is_alive(workerw) && desktop::find_workerw().ok() == Some(workerw);
            if !current {
                log("O Explorer reiniciou e levou a camada atrás dos ícones; prendendo o wallpaper de novo.");
                outcome = Outcome::DesktopLost;
                break;
            }
        }

        // 1. Decide quem toca, a partir da foto mais recente das janelas.
        if watcher.due(now) {
            for s in &surfaces {
                match s.keep_in_place(workerw) {
                    Ok(true) => log(&format!("Monitor {}: a tela saiu do lugar e foi recolocada.", s.monitor.number)),
                    Ok(false) => {}
                    // A camada sumiu desde a conferência lá de cima: a próxima volta cuida disso.
                    Err(_) if !s.is_alive() => {}
                    Err(e) => return Err(e),
                }
            }
            let decision = pause::evaluate(&monitor_rects, &watcher.snapshot(), &args.rules);
            for (j, reason) in decision.per_monitor.into_iter().enumerate() {
                if first_decision || reason != reasons[j] {
                    let number = surfaces[j].monitor.number;
                    match &reason {
                        Some(r) => log(&format!("Monitor {number}: pausado ({})", r.describe())),
                        None => log(&format!("Monitor {number}: tocando")),
                    }
                }
                reasons[j] = reason;
            }
            release_now = decision.release_now;
            first_decision = false;
        }
        if saver::attend(gpu, &mut surfaces, &sources, before.as_mut(), &mut drawn_once) {
            trims.schedule(now, (gpu.video_memory_mb(), private_memory_mb()));
        }
        let page = sources.iter().any(|s| matches!(s, Source::Web(web) if web.is_playing()));
        saver::consider(&all_rects, &reasons, watcher.is_fullscreen(), page);
        // O protetor de tela manda na pausa enquanto cobre os monitores.
        let forced = saver::reason().map(|r| vec![r; surfaces.len()]);
        let seen = forced.as_ref().unwrap_or(&reasons);
        let visible = !tray::user_paused() && !seen.iter().all(|r| r.as_ref().is_some_and(hides));
        carousel::poll(visible);
        taskbar::poll();
        tray::poll();
        if let Some(before) = &mut before {
            before.tick(gpu);
        }

        if watch::take_restart() {
            log("Computador desbloqueado; os wallpapers recomeçam do início.");
            for source in &mut sources {
                match source {
                    Source::Video(video) => video.restart(),
                    Source::Gif(gif) => gif.restart(now),
                    Source::Web(web) => web.restart(),
                    Source::Still(_) => {}
                }
            }
        }

        // 2. Aplica nas fontes: uma fonte toca se algum monitor dela está tocando.
        let release_after = if release_now { Some(Duration::ZERO) } else { args.release_after };
        for (i, source) in sources.iter_mut().enumerate() {
            // "Pausar wallpapers" da bandeja vale para todas as telas, até tirar a marca. Uma tela
            // recém-montada recebe o primeiro quadro mesmo pausada: sem ele, ficaria vazia até a
            // janela da frente sair.
            let mut screens = surfaces.iter().enumerate().filter(|(_, s)| s.source == i && !release_now);
            let playing = !tray::user_paused() && screens.clone().any(|(j, _)| seen[j].is_none());
            let wanted = playing || screens.clone().any(|(j, _)| !drawn_once[j]);
            // Quem toca só para dar esse primeiro quadro a uma tela pausada fica mudo. E o protetor de tela não
            // liga o som de um vídeo que estava calado.
            let heard = playing && surfaces.iter().zip(&reasons).any(|(s, r)| s.source == i && r.is_none());
            let volume = if heard && speaker == Some(i) { sound::level() } else { 0.0 };
            match source {
                Source::Video(video) => {
                    video.volume = volume;
                    let was_released = video.is_released();
                    video.set_playing(gpu, wanted)?;
                    if wanted && was_released {
                        log(&format!("Fonte {}: reabrindo do ponto {:.1} s", i + 1, video.resume_position()));
                    }
                    if video.is_playing() {
                        paused_since[i] = None;
                    } else {
                        let since = *paused_since[i].get_or_insert(now);
                        let expired = args.release_after.is_some_and(|d| now.duration_since(since) >= d);
                        if release_now || expired {
                            let before = (gpu.video_memory_mb(), private_memory_mb());
                            if video.release() {
                                log(&format!(
                                    "Fonte {}: decodificador liberado (posição {:.1} s guardada)",
                                    i + 1,
                                    video.resume_position()
                                ));
                                trims.schedule(now, before);
                            }
                        }
                    }
                }
                Source::Gif(gif) => gif.set_playing(wanted, now),
                Source::Web(web) => {
                    web.volume = volume;
                    web.hush = saver::hushes_pages();
                    // Pausada, a página ainda deve a primeira imagem a uma tela à vista ou sem nada para mostrar.
                    let owes = web.picture().is_none()
                        && screens.any(|(j, s)| !(drawn_once[j] || s.is_holding()) || !seen[j].as_ref().is_some_and(hides));
                    if web.drive(playing || owes, release_after, now) {
                        trims.schedule(now, (gpu.video_memory_mb(), private_memory_mb()));
                    }
                }
                Source::Still(_) => {}
            }
        }

        // O desligamento do decodificador termina em outra thread; a limpeza da GPU só
        // devolve a memória depois disso, por isso roda mais de uma vez.
        if let Some(before) = trims.run_due(now, gpu) {
            log(&format!(
                "Memória devolvida: VRAM {} → {} MB, RAM privada {} → {} MB",
                before.0,
                gpu.video_memory_mb(),
                before.1,
                private_memory_mb()
            ));
        }

        // 3. Quadros novos.
        let mut changed = vec![false; sources.len()];
        for (i, source) in sources.iter_mut().enumerate() {
            changed[i] = match source {
                Source::Video(video) => video.tick()?,
                Source::Gif(gif) => gif.advance(now)?,
                Source::Web(web) => {
                    let changed = web.tick(gpu, now)?;
                    if web.take_failure() {
                        carousel::skip_soon();
                    }
                    if web.size() != sizes[i] {
                        sizes[i] = web.size();
                        surfaces.iter_mut().filter(|s| s.source == i).for_each(|s| fit(s, sizes[i]));
                    }
                    changed
                }
                Source::Still(_) => false,
            };
        }

        // 4. Skins, cada uma na sua janela; nos monitores cobertos por tela cheia elas não redesenham.
        let hidden: Vec<RECT> = if saver::covers_screen() {
            all_rects.clone()
        } else {
            surfaces
                .iter()
                .enumerate()
                .filter(|(j, _)| seen[*j].as_ref().is_some_and(hides))
                .map(|(_, s)| s.monitor.rect)
                .collect()
        };
        host.tick(gpu, now, &hidden)?;

        // 5. Desenha o conteúdo novo. Imagem e GIF aparecem pelo menos uma vez, mesmo pausados.
        for (j, s) in surfaces.iter_mut().enumerate() {
            let is_new = match &sources[s.source] {
                // Uma página parada não manda outro quadro: o que não foi desenhado na pausa ainda falta.
                Source::Web(web) => web.frame() != drawn_frame[j],
                _ => changed[s.source],
            };
            // A primeira imagem da mídia vai para a tela mesmo pausada; a guardada só segura o lugar dela.
            let is_first = !drawn_once[j] || s.is_holding();
            let content_changed = is_new && (is_first || draws(&seen[j], now.saturating_duration_since(drawn_at[j])));
            if drawn_once[j] && !content_changed && !s.is_fading() {
                continue;
            }
            let has_picture = match &sources[s.source] {
                Source::Video(_) => content_changed,
                Source::Web(web) => web.picture().is_some(),
                Source::Still(_) | Source::Gif(_) => true,
            };
            // A imagem que a tela guardava some aos poucos por cima da primeira da mídia.
            if has_picture
                && let Some(held) = s.release_held()
                && !seen[j].as_ref().is_some_and(hides)
            {
                s.fade_from(held);
            }
            // Primeira imagem desta tela: assume a janela da cena anterior, que some aos poucos por
            // cima da nova. Onde ninguém vê, a troca é direta.
            if s.is_waiting()
                && has_picture
                && let Some(before) = &mut before
            {
                if !seen[j].as_ref().is_some_and(hides)
                    && let Ok(Some(picture)) = before.snapshot(gpu, s.monitor.rect)
                {
                    s.fade_from(picture);
                }
                if let Some(screen) = before.screen(s.monitor.rect) {
                    s.adopt(screen);
                }
            }
            let drew = match &sources[s.source] {
                Source::Video(video) => match video.player() {
                    Some(player) if content_changed || s.is_fading() => s.draw_video(gpu, player).map(|_| true),
                    _ => Ok(false),
                },
                Source::Still(img) => s.draw_bitmap(gpu, Some(&img.bitmap), img.size).map(|_| true),
                Source::Gif(gif) => s.draw_bitmap(gpu, Some(&gif.bitmap), gif.size).map(|_| true),
                Source::Web(web) => match web.picture() {
                    Some((bitmap, size)) => {
                        drawn_frame[j] = web.frame();
                        s.draw_bitmap(gpu, Some(bitmap), size).map(|_| true)
                    }
                    None => s.draw_held(gpu),
                },
            };
            let drew = match drew {
                // A janela do protetor de tela pode sumir no meio de um quadro; a cena não acaba por isso.
                Err(e) if s.is_covered() && !gpu.is_lost() => {
                    saver::draw_failed(&e);
                    false
                }
                drew => drew?,
            };
            if drew {
                drawn_once[j] = true;
                drawn_at[j] = now;
                presented += 1;
                // A imagem guardada não é a deste wallpaper: não serve para a área de trabalho do Windows.
                if !matches!(&sources[s.source], Source::Web(web) if web.picture().is_none()) {
                    still::drawn(j, now);
                }
            }
        }

        // Uma página que não abriu e não tem miniatura não tem o que mostrar: no protetor o monitor dela fica
        // preto, e os outros não esperam por ele.
        let blank = |s: &surface::Surface| matches!(&sources[s.source], Source::Web(w) if w.picture().is_none()) && !s.is_holding();
        saver::painted(surfaces.iter().zip(&drawn_once).all(|(s, drawn)| *drawn || blank(s)));

        // A nova cena já tem imagem em todas as telas (ou um vídeo dela não vem): a anterior acaba.
        if (drawn_once.iter().all(|d| *d) || started.elapsed() > hand_over_limit)
            && let Some(old) = before.take()
        {
            let memory = (gpu.video_memory_mb(), private_memory_mb());
            retire(gpu, &mut surfaces, old);
            trims.schedule(now, memory);
        }
        // Com a troca terminada, um quadro desta cena vira o papel de parede do Windows.
        if before.is_none() && still::poll(gpu, &mut surfaces, &sources, now) {
            trims.schedule(now, (gpu.video_memory_mb(), private_memory_mb()));
        }

        // 6. Dorme até a próxima coisa que importa.
        let video_playing = sources.iter().any(|s| matches!(s, Source::Video(v) if v.is_playing()));
        if video_playing || before.is_some() || surfaces.iter().any(surface::Surface::is_fading) {
            unsafe {
                let _ = DwmFlush();
            }
        } else {
            let mut wake = watcher.next_wake(now);
            for (i, source) in sources.iter().enumerate() {
                match source {
                    Source::Gif(gif) if gif.playing => wake = wake.min(gif.next_due()),
                    Source::Video(v) if !v.is_released() => {
                        if let (Some(since), Some(after)) = (paused_since[i], args.release_after) {
                            wake = wake.min(since + after);
                        }
                    }
                    Source::Web(web) => {
                        if let Some(t) = web.next_wake(now, release_after) {
                            wake = wake.min(t);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(d) = deadline {
                wake = wake.min(d);
            }
            if let Some(t) = trims.next() {
                wake = wake.min(t);
            }
            wake = wake.min(host.next_wake(now, &hidden));
            if let Some(t) = carousel::next_wake(now, visible) {
                wake = wake.min(t);
            }
            if let Some(t) = still::next_wake(now) {
                wake = wake.min(t);
            }
            if let Some(t) = saver::next_wake() {
                wake = wake.min(t);
            }
            let timeout = wake.saturating_duration_since(Instant::now()).as_millis() as u32;
            unsafe {
                MsgWaitForMultipleObjects(None, false, timeout, QS_ALLINPUT);
            }
        }
    }

    let elapsed = started.elapsed().as_secs_f64();
    log(&format!(
        "Fim: {presented} quadros apresentados em {elapsed:.1} s ({:.1} por segundo, somando as telas)",
        presented as f64 / elapsed.max(0.001)
    ));
    drop(watcher);
    // Trocado de novo antes de esta cena aparecer inteira: a próxima ainda precisa do que está na tela.
    if hand_over && let Some(old) = before.take() {
        retire(gpu, &mut surfaces, old);
    }
    drop(before);
    if hand_over {
        let media = source_files.into_iter().zip(sources).map(|(file, source)| {
            let look = look_of(&file);
            (file, look, source)
        });
        *leaving = Some(Scene::new(surfaces, media.collect()));
        return Ok(outcome);
    }
    drop(surfaces);
    drop(sources);
    // A GPU continua para as skins e a próxima cena; a memória desta volta para o driver.
    gpu.trim();
    desktop::refresh_wallpaper();
    Ok(outcome)
}

/// A camada atrás dos ícones. Logo depois de o Explorer reiniciar ela ainda não existe: tenta de
/// novo a cada meio segundo, atendendo as mensagens, por até `WORKERW_WAIT`.
fn wait_for_workerw() -> windows_core::Result<windows::Win32::Foundation::HWND> {
    let started = Instant::now();
    let mut waiting = false;
    loop {
        match desktop::find_workerw() {
            Ok(workerw) => {
                if waiting {
                    log("O Explorer voltou; o wallpaper está atrás dos ícones de novo.");
                }
                return Ok(workerw);
            }
            Err(e) if started.elapsed() >= WORKERW_WAIT => return Err(e),
            Err(_) if !waiting => {
                log("Esperando o Explorer voltar para prender o wallpaper atrás dos ícones.");
                waiting = true;
            }
            Err(_) => {}
        }
        pump_messages();
        if !RUNNING.load(Ordering::SeqCst) || watch::quit_requested() {
            return Err(windows_core::Error::new(E_FAIL, "o motor está encerrando"));
        }
        unsafe {
            MsgWaitForMultipleObjects(None, false, 500, QS_ALLINPUT);
        }
    }
}

fn arrangement_name(arrangement: &Arrangement) -> &'static str {
    match arrangement {
        Arrangement::Duplicate(_) => "Duplicar",
        Arrangement::Span(_) => "Span",
        Arrangement::PerScreen(_) => "Tela",
    }
}

/// Espera os vídeos lerem o cabeçalho para saber o tamanho de cada um. `meanwhile` mantém viva a
/// cena que ainda está na tela.
fn wait_until_ready(sources: &[&Source], meanwhile: &mut dyn FnMut()) -> windows_core::Result<()> {
    let opened = Instant::now();
    while !sources.iter().all(|s| s.is_ready()) {
        for source in sources {
            if let Source::Video(video) = source
                && let Some(player) = video.player()
                && let Some(hr) = player.error()
            {
                return Err(windows_core::Error::new(hr, "o Media Engine não abriu o vídeo"));
            }
        }
        if opened.elapsed() > Duration::from_secs(10) {
            for source in sources {
                if let Source::Video(video) = source
                    && let Some(player) = video.player()
                {
                    let (ready, network, code) = player.debug_state();
                    eprintln!("Estado do Media Engine: ready={ready} network={network} erro={code}");
                }
            }
            return Err(windows_core::Error::new(E_FAIL, "o vídeo não carregou em 10 s"));
        }
        pump_messages();
        meanwhile();
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

/// Limpezas da GPU agendadas depois de soltar um decodificador.
#[derive(Default)]
struct TrimSchedule {
    pending: Vec<Instant>,
    /// (VRAM, RAM privada) antes da liberação, para o registro final.
    before: Option<(u64, u64)>,
}

impl TrimSchedule {
    const DELAYS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];

    fn schedule(&mut self, now: Instant, before: (u64, u64)) {
        self.pending = Self::DELAYS.iter().map(|d| now + *d).collect();
        self.before.get_or_insert(before);
    }

    fn next(&self) -> Option<Instant> {
        self.pending.first().copied()
    }

    /// Roda a limpeza que venceu. Na última, devolve a medida de antes para o registro.
    fn run_due(&mut self, now: Instant, gpu: &gpu::Gpu) -> Option<(u64, u64)> {
        if self.pending.first().is_none_or(|t| now < *t) {
            return None;
        }
        self.pending.remove(0);
        gpu.trim();
        if self.pending.is_empty() { self.before.take() } else { None }
    }
}

/// Memória privada (comprometida) do processo, em MB.
fn private_memory_mb() -> u64 {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
    };
    if ok.as_bool() { counters.PrivateUsage as u64 / (1024 * 1024) } else { 0 }
}

/// Registro no console e em `%APPDATA%\Kage\engine.log` (o motor aberto pela janela não tem console).
/// Este processo é o da barra de tarefas, com registro próprio.
static LOG_OF_TASKBAR: AtomicBool = AtomicBool::new(false);

fn log(message: &str) {
    use std::io::Write;
    use std::sync::{Mutex, OnceLock};

    static FILE: OnceLock<Mutex<Option<std::fs::File>>> = OnceLock::new();
    let t = unsafe { GetLocalTime() };
    let line = format!("[{:02}:{:02}:{:02}] {message}", t.wHour, t.wMinute, t.wSecond);
    println!("{line}");
    // Os testes não escrevem no registro de quem os roda.
    if cfg!(test) {
        return;
    }
    let file = FILE.get_or_init(|| {
        let path =
            if LOG_OF_TASKBAR.load(Ordering::Relaxed) { kage_core::taskbar_log_path() } else { kage_core::engine_log_path() };
        let _ = std::fs::create_dir_all(kage_core::data_dir());
        // Recomeça o arquivo quando passa de 1 MB.
        let too_big = std::fs::metadata(&path).is_ok_and(|m| m.len() > 1024 * 1024);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(!too_big)
            .truncate(too_big)
            .open(path)
            .ok();
        Mutex::new(file)
    });
    if let Ok(mut guard) = file.lock()
        && let Some(f) = guard.as_mut()
    {
        let _ = writeln!(f, "{line}");
    }
}

fn pump_messages() {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn on_ctrl_c(_: u32) -> BOOL {
    RUNNING.store(false, Ordering::SeqCst);
    BOOL(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> impl Iterator<Item = String> {
        list.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter()
    }

    /// Cria arquivos vazios com as extensões pedidas numa pasta temporária do teste.
    fn temp_files(names: &[&str]) -> Vec<String> {
        let dir = std::env::temp_dir().join(format!("kage-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        names
            .iter()
            .map(|n| {
                let path = dir.join(n);
                std::fs::write(&path, b"").unwrap();
                path.to_string_lossy().to_string()
            })
            .collect()
    }

    #[test]
    fn single_file_means_duplicate() {
        let f = temp_files(&["a.mp4"]);
        let parsed = parse_args(args(&[&f[0], "--seconds", "5"])).unwrap();
        assert_eq!(parsed.arrangement, Arrangement::Duplicate(PathBuf::from(&f[0])));
        assert_eq!(parsed.seconds, Some(5));
        assert_eq!(parsed.rules, Rules::default());
        assert_eq!(parsed.release_after, Some(DEFAULT_RELEASE_AFTER));
    }

    #[test]
    fn span_and_mode() {
        let f = temp_files(&["b.mp4"]);
        let parsed = parse_args(args(&["--span", &f[0], "--mode", "fit"])).unwrap();
        assert_eq!(parsed.arrangement, Arrangement::Span(PathBuf::from(&f[0])));
        assert_eq!(parsed.mode, FitMode::Fit);
    }

    #[test]
    fn one_file_per_screen() {
        let f = temp_files(&["c.mp4", "d.png"]);
        let one = format!("1={}", f[0]);
        let two = format!("2={}", f[1]);
        let parsed = parse_args(args(&["--screen", &one, "--screen", &two])).unwrap();
        assert_eq!(
            parsed.arrangement,
            Arrangement::PerScreen(vec![(1, PathBuf::from(&f[0])), (2, PathBuf::from(&f[1]))])
        );
    }

    #[test]
    fn hidden_screens_keep_up_slowly_and_paused_ones_stay_still() {
        let soon = Duration::from_millis(33);
        assert!(draws(&None, soon), "à mostra, todo quadro vai para a tela");
        for hidden in [Reason::Covered, Reason::Fullscreen] {
            assert!(!draws(&Some(hidden.clone()), soon));
            assert!(draws(&Some(hidden), HIDDEN_REFRESH), "escondida, acompanha de longe o outro monitor");
        }
        assert!(!draws(&Some(Reason::Focus), Duration::from_secs(60)), "pausada à mostra fica parada");
    }

    #[test]
    fn pause_options() {
        let f = temp_files(&["g.mp4"]);
        let parsed = parse_args(args(&[
            &f[0],
            "--focus",
            "pause",
            "--fullscreen",
            "continue",
            "--pause-scope",
            "all",
            "--app",
            "OBS64.exe=release",
            "--app",
            "code.exe=ignore",
            "--release-after",
            "off",
        ]))
        .unwrap();
        assert_eq!(parsed.rules.focus, Rule::Pause);
        assert_eq!(parsed.rules.fullscreen, Rule::Continue);
        assert_eq!(parsed.rules.scope, Scope::All);
        assert_eq!(
            parsed.rules.apps,
            vec![("obs64.exe".to_string(), AppAction::Release), ("code.exe".to_string(), AppAction::Ignore)]
        );
        assert_eq!(parsed.release_after, None);
    }

    #[test]
    fn rejects_mixed_arrangements_and_bad_input() {
        let f = temp_files(&["e.mp4", "f.txt"]);
        assert!(parse_args(args(&[])).is_err());
        assert!(parse_args(args(&[&f[0], "--span", &f[0]])).is_err());
        assert!(parse_args(args(&[&f[0], "--mode", "zoom"])).is_err());
        assert!(parse_args(args(&[&f[1]])).is_err(), "extensão .txt não é mídia");
        assert!(parse_args(args(&["--screen", "1"])).is_err(), "falta o =arquivo");
        assert!(parse_args(args(&[&f[0], "--focus", "talvez"])).is_err());
        assert!(parse_args(args(&[&f[0], "--app", "x.exe=kill"])).is_err());
    }
}
