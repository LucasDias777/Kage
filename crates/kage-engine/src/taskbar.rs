//! Abre, avisa e fecha o subaplicativo da barra de tarefas: outro processo deste mesmo programa, com
//! `--taskbar`. À parte, ele não divide a memória do wallpaper, e um problema num não derruba o outro.

use std::cell::RefCell;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command};
use std::time::{Duration, Instant, SystemTime};

use kage_core::{Config, Taskbar, t};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetPropW, PostMessageW};
use windows_core::HSTRING;

use crate::log;

/// O primeiro argumento do subaplicativo; o segundo é o número do processo do motor.
pub const ARG: &str = "--taskbar";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CHECK_EVERY: Duration = Duration::from_secs(2);
/// Quantas vezes seguidas reabrir se ele cair, e o tempo de pé que zera a conta.
const MAX_FALLS: u32 = 3;
const STEADY: Duration = Duration::from_secs(10 * 60);
/// Os códigos de saída a partir daqui são de queda.
const CRASHED: u32 = 0xC000_0000;
/// Quanto esperar ele devolver a barra e sair.
const LEAVING: Duration = Duration::from_millis(1500);

#[derive(Default)]
struct Keeper {
    /// A configuração que ele está seguindo.
    config: Taskbar,
    wanted: bool,
    child: Option<Child>,
    started: Option<Instant>,
    checked: Option<Instant>,
    falls: u32,
    /// Fechado por alguém, ou caindo sem parar: não reabre até a configuração mudar.
    left_alone: bool,
    /// A configuração mudou enquanto ele ainda abria.
    owes_reload: bool,
    /// Quando o config.json foi gravado, na última olhada.
    file_date: Option<SystemTime>,
    /// Ele parou de mexer na barra, porque o Explorer caiu duas vezes seguidas.
    resting: bool,
}

thread_local! {
    static KEEPER: RefCell<Keeper> = RefCell::default();
}

fn window() -> Option<HWND> {
    let class = HSTRING::from(kage_core::TASKBAR_WINDOW_CLASS);
    unsafe { FindWindowW(&class, None) }.ok().filter(|h| !h.is_invalid())
}

fn tell(message: u32) -> bool {
    window().is_some_and(|hwnd| unsafe { PostMessageW(Some(hwnd), message, WPARAM(0), LPARAM(0)) }.is_ok())
}

/// Deixa como a configuração manda. Chamada ao abrir o motor e a cada mudança, de qualquer coisa: a troca de
/// wallpaper do carrossel não pode reabrir o que alguém fechou nem insistir com um Explorer que está caindo.
pub fn follow(config: &Taskbar) {
    KEEPER.with_borrow_mut(|k| {
        if k.wanted == config.enabled && k.config == *config {
            return;
        }
        k.config = config.clone();
        k.wanted = config.enabled;
        k.falls = 0;
        k.left_alone = false;
        if !k.wanted {
            k.owes_reload = false;
            tell(kage_core::MSG_QUIT);
        } else if !tell(kage_core::MSG_RELOAD) {
            if k.is_alive() { k.owes_reload = true } else { k.open() }
        }
    });
}

/// Confere de tempos em tempos se ele continua de pé.
pub fn poll() {
    let now = Instant::now();
    let is_time = KEEPER.with_borrow_mut(|k| {
        let is_time = k.checked.is_none_or(|at| now - at >= CHECK_EVERY);
        if is_time {
            k.checked = Some(now);
        }
        is_time
    });
    if !is_time {
        return;
    }
    // Quem mexe no config.json à mão não avisa.
    if KEEPER.with_borrow_mut(Keeper::file_changed)
        && let Ok(config) = Config::load_from(&kage_core::config_path())
        && !config.taskbar_is_broken
    {
        follow(&config.taskbar);
    }
    KEEPER.with_borrow_mut(|k| {
        if !k.wanted {
            return;
        }
        k.tell_if_resting();
        if k.owes_reload && tell(kage_core::MSG_RELOAD) {
            k.owes_reload = false;
        }
        let ended = k.child.as_mut().and_then(|c| c.try_wait().ok().flatten());
        let Some(status) = ended else {
            // Fechou a pedido (o botão Reiniciar, ou desligar e religar depressa), ou o de um motor anterior
            // ainda estava saindo quando este abriu: a chave está ligada, então abre.
            if k.child.is_none() && !k.left_alone && window().is_none() {
                k.open();
            }
            return;
        };
        k.child = None;
        let code = status.code().unwrap_or_default() as u32;
        if code == 0 {
            return;
        }
        // Saiu sem devolver a barra.
        kage_taskbar::restore_all();
        // O Gerenciador de Tarefas fecha com 1, e aí quem fechou quis fechar.
        if code < CRASHED {
            k.left_alone = true;
            return;
        }
        if k.started.is_some_and(|at| now - at > STEADY) {
            k.falls = 0;
        }
        k.falls += 1;
        if k.falls <= MAX_FALLS {
            log(&format!("A barra de tarefas caiu (0x{code:X}); abrindo de novo."));
            k.open();
        } else {
            k.left_alone = true;
            log("A barra de tarefas caiu várias vezes seguidas; fica como o Windows desenha até você mudar uma opção.");
        }
    });
}

/// "Refazer a barra", na bandeja.
pub fn start_over() {
    if tell(kage_core::MSG_START_OVER) {
        return;
    }
    // Não está aberto: alguém o fechou à força, ou ele caiu vezes demais.
    KEEPER.with_borrow_mut(|k| {
        k.falls = 0;
        k.left_alone = false;
        if k.wanted && !k.is_alive() {
            k.open();
        }
    });
}

/// O motor está fechando: a barra volta ao normal antes. Espera um pouco, para o próximo motor (numa
/// atualização) não encontrar o subaplicativo deste ainda saindo.
pub fn stop() {
    KEEPER.with_borrow_mut(|k| {
        k.wanted = false;
        if tell(kage_core::MSG_QUIT) {
            let limit = Instant::now() + LEAVING;
            while k.is_alive() && Instant::now() < limit {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    });
}

impl Keeper {
    fn is_alive(&mut self) -> bool {
        self.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }

    fn file_changed(&mut self) -> bool {
        let now = std::fs::metadata(kage_core::config_path()).and_then(|m| m.modified()).ok();
        std::mem::replace(&mut self.file_date, now) != now
    }

    /// A barra volta ao normal sem ninguém ter pedido: conta o porquê, mesmo com a janela do Kage fechada.
    fn tell_if_resting(&mut self) {
        let name = HSTRING::from(kage_core::TASKBAR_RESTING_PROP);
        let resting = window().is_some_and(|hwnd| !unsafe { GetPropW(hwnd, &name) }.is_invalid());
        if resting && !self.resting {
            let shown = crate::toast::show_message(t("A barra está em pausa"), t("O Explorer do Windows reiniciou duas vezes seguidas."));
            if let Err(e) = shown {
                log(&format!("Não avisou que a barra está em pausa: {e}"));
            }
        }
        self.resting = resting;
    }

    fn open(&mut self) {
        let program = std::env::current_exe().unwrap_or_default();
        let child = Command::new(program)
            .args([ARG, &std::process::id().to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .inspect_err(|e| log(&format!("Não abriu a barra de tarefas: {e}")));
        self.child = child.ok();
        self.started = Some(Instant::now());
    }
}
