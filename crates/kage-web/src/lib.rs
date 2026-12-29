//! O navegador dos wallpapers de página da web (WebView2), no processo à parte `kage-engine.exe --web`.
//! A conversa com o motor está em [`kage_core::web`].

mod browser;
mod capture;
mod pace;
mod page;
mod presence;
mod profile;
mod shared;
mod wallpaper;

use std::io::Write;
use std::time::Duration;

use browser::Event;
use kage_core::web::{Address, Failure, Order, Report, data_folder};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
use windows_core::PCWSTR;

/// O processo do navegador: lê as ordens da entrada e conta o que acontece pela saída. Sai quando o motor
/// manda, quando a entrada fecha (o motor caiu) ou quando não dá para continuar. Devolve o código de saída.
pub fn run() -> i32 {
    leash();
    // Linha de execução própria: o WebView2 exige um tipo dela (STA) que o motor pode não ter escolhido.
    let looped = std::thread::spawn(|| {
        let (sender, events) = std::sync::mpsc::channel();
        let (orders, wake) = (sender.clone(), wallpaper::waker());
        std::thread::spawn(move || {
            for line in std::io::stdin().lines().map_while(Result::ok) {
                match serde_json::from_str(&line) {
                    Ok(order) => {
                        let quit = order == Order::Quit;
                        let _ = orders.send(Event::Order(order));
                        wake();
                        if quit {
                            return leave_soon();
                        }
                    }
                    Err(e) => eprintln!("ordem que não entendi: {e}"),
                }
            }
            let _ = orders.send(Event::Gone);
            wake();
            leave_soon();
        });
        wallpaper::run(events, sender, &data_folder())
    });
    let (why, detail) = match looped.join() {
        Ok(Ok(())) => return 0,
        Ok(Err(fault)) => fault,
        Err(_) => (Failure::Crashed, "o navegador parou por um erro do Kage".into()),
    };
    tell(&Report::Failed { why, detail });
    1
}

/// Uma foto da página, para a miniatura.
pub struct Shot {
    /// BGRA, de cima para baixo, sem folga entre as linhas.
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// Vazio se a página não tem título.
    pub title: String,
}

/// Abre a página sem mostrar nada, espera ela se desenhar e tira uma foto. Sem som. `limit`: quanto esperar.
/// De um vídeo do YouTube, a foto é a capa dele. É para um processo que só faz isso: ao sair, ele leva junto
/// todos os que tiver aberto.
pub fn shoot(address: &Address, size: (u32, u32), limit: Duration) -> Result<Shot, (Failure, String)> {
    leash();
    let address = address.clone();
    std::thread::spawn(move || wallpaper::photo(&address, size, limit, &data_folder()))
        .join()
        .unwrap_or_else(|_| Err((Failure::Crashed, "o navegador parou por um erro do Kage".into())))
}

/// Escreve um recado ao motor. Se a saída fechou, o motor já saiu, e quem lê a entrada percebe.
fn tell(report: &Report) {
    let Ok(line) = serde_json::to_string(report) else { return };
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}").and_then(|_| out.flush());
}

/// Prende a este processo os do navegador, que nascem dele: por qualquer motivo que ele saia, o Windows os
/// encerra junto, e nenhum fica para trás.
fn leash() {
    unsafe {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let size = size_of_val(&limits) as u32;
        // O identificador fica aberto de propósito: é o fechamento dele, na saída do processo, que encerra tudo.
        let leashed = CreateJobObjectW(None, PCWSTR::null()).and_then(|job| {
            SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size)?;
            AssignProcessToJobObject(job, GetCurrentProcess())
        });
        if let Err(e) = leashed {
            eprintln!("sem a trava dos processos do navegador: {e}");
        }
    }
}

/// O laço principal tem um segundo e meio para fechar o navegador direito. Se ele travou, o processo sai assim
/// mesmo.
fn leave_soon() {
    std::thread::sleep(Duration::from_millis(1500));
    eprintln!("o navegador não fechou a tempo");
    let _ = unsafe { TerminateProcess(GetCurrentProcess(), 0) };
}
