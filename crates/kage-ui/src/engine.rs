//! Conversa com o motor (`kage-engine.exe`, na mesma pasta desta janela).

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::thread::LocalKey;
use std::time::{Duration, Instant};

use kage_core::web::Failure;
use serde::Deserialize;
use windows::Win32::Foundation::{CloseHandle, FILETIME, HWND, LPARAM, WPARAM};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId, PostMessageW};
use windows_core::HSTRING;

/// O motor roda sem janela de console.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn exe_path() -> PathBuf {
    std::env::current_exe().unwrap_or_default().with_file_name("kage-engine.exe")
}

fn window() -> Option<HWND> {
    let class = HSTRING::from(kage_core::ENGINE_WINDOW_CLASS);
    unsafe { FindWindowW(&class, None) }.ok().filter(|h| !h.is_invalid())
}

pub fn is_running() -> bool {
    window().is_some()
}

pub fn start() -> Result<(), String> {
    Command::new(exe_path())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("não abriu o motor ({}): {e}", exe_path().display()))
}

/// Avisa o motor que a configuração mudou; se ele não estiver aberto, abre.
pub fn reload() -> Result<(), String> {
    match window() {
        Some(hwnd) => unsafe { PostMessageW(Some(hwnd), kage_core::MSG_RELOAD, WPARAM(0), LPARAM(0)) }
            .map_err(|e| e.to_string()),
        None => start(),
    }
}

/// Pede ao motor para refazer a barra de tarefas, abrindo o subaplicativo se ele não estiver aberto.
pub fn redo_bar() {
    if let Some(hwnd) = window() {
        let _ = unsafe { PostMessageW(Some(hwnd), kage_core::MSG_START_OVER, WPARAM(0), LPARAM(0)) };
    }
}

pub fn stop() {
    if let Some(hwnd) = window() {
        let _ = unsafe { PostMessageW(Some(hwnd), kage_core::MSG_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

/// Fecha o motor e abre de novo, com o .exe que estiver na pasta. Parado, continua parado.
pub fn restart() {
    if !is_running() {
        return;
    }
    stop();
    for _ in 0..50 {
        if !is_running() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = start();
}

/// O que o motor gasta agora.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Usage {
    /// RAM privada.
    pub memory_mb: u64,
    /// Parte do processador inteiro, em %, como no Gerenciador de Tarefas. `None` na primeira leitura:
    /// é a diferença entre duas.
    pub cpu: Option<f32>,
}

/// Leituras mais juntas que isto dão uma porcentagem que pula: vale a anterior.
const CPU_WINDOW: Duration = Duration::from_millis(1000);

pub struct CpuReading {
    pid: u32,
    spent: Duration,
    at: Instant,
    cpu: Option<f32>,
}

/// O gasto do motor aberto, para o rodapé.
pub fn usage() -> Option<Usage> {
    thread_local! {
        static LAST: RefCell<Option<CpuReading>> = const { RefCell::new(None) };
    }
    usage_of(window()?, &LAST)
}

/// O gasto do processo dono de uma janela. `last` guarda a leitura anterior dele.
pub fn usage_of(window: HWND, last: &'static LocalKey<RefCell<Option<CpuReading>>>) -> Option<Usage> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    let (memory_mb, spent) = measure(pid)?;
    let at = Instant::now();
    let cpu = last.with_borrow_mut(|last| {
        let previous = last.as_ref().filter(|l| l.pid == pid);
        if let Some(l) = previous.filter(|l| at - l.at < CPU_WINDOW) {
            return l.cpu;
        }
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let cpu = previous.map(|l| cpu_share(spent.saturating_sub(l.spent), at - l.at, cores));
        *last = Some(CpuReading { pid, spent, at, cpu });
        cpu
    });
    Some(Usage { memory_mb, cpu })
}

/// Tempo de processador gasto num intervalo, em % de todos os núcleos juntos.
fn cpu_share(spent: Duration, elapsed: Duration, cores: usize) -> f32 {
    if elapsed.is_zero() {
        return 0.0;
    }
    (spent.as_secs_f32() / elapsed.as_secs_f32() / cores.max(1) as f32 * 100.0).clamp(0.0, 100.0)
}

/// RAM privada em MB e tempo de processador desde que o processo abriu.
fn measure(pid: u32) -> Option<(u64, Duration)> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, false, pid).ok()?;
        let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
        let memory = K32GetProcessMemoryInfo(
            process,
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        );
        let [mut created, mut ended, mut kernel, mut user] = [FILETIME::default(); 4];
        let times = GetProcessTimes(process, &mut created, &mut ended, &mut kernel, &mut user);
        let _ = CloseHandle(process);
        if !memory.as_bool() || times.is_err() {
            return None;
        }
        // Em passos de 100 nanossegundos.
        let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        let spent = Duration::from_nanos((ticks(kernel) + ticks(user)) * 100);
        Some((counters.PrivateUsage as u64 / (1024 * 1024), spent))
    }
}

fn run(args: &[&std::ffi::OsStr]) -> bool {
    Command::new(exe_path()).args(args).creation_flags(CREATE_NO_WINDOW).status().is_ok_and(|s| s.success())
}

/// Miniatura pelo próprio motor (ele já tem o decodificador de vídeo).
pub fn make_thumbnail(input: &Path, output: &Path) -> bool {
    run(&["--thumbnail".as_ref(), input.as_os_str(), output.as_os_str()])
}

/// Quanto esperar uma página se desenhar para a foto dela.
const SHOT_LIMIT: Duration = Duration::from_secs(40);
/// Quanto esperar o navegador fechar depois da resposta.
const SHOT_LEAVES: Duration = Duration::from_secs(5);

/// Abre uma página sem mostrar nada, guarda a foto dela e devolve o título. A foto de antes, se há, só
/// sai com a nova pronta.
pub fn shoot_page(shortcut: &Path, output: &Path) -> Result<String, Failure> {
    let fresh = output.with_extension("nova.jpg");
    if let Some(folder) = output.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let mut child = Command::new(exe_path())
        .arg("--web-shot")
        .args([shortcut, &fresh])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| Failure::Crashed)?;
    let answer = child.stdout.take().and_then(|out| first_line(out, SHOT_LIMIT));
    if answer.is_some() {
        let asked = Instant::now();
        while matches!(child.try_wait(), Ok(None)) && asked.elapsed() < SHOT_LEAVES {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    // Já saiu, na grande maioria das vezes, e isto não faz nada.
    let _ = child.kill();
    let _ = child.wait();
    let shot = answer.map_or(Err(Failure::Network), |line| read_shot(&line));
    match shot {
        Ok(_) => _ = std::fs::rename(&fresh, output),
        Err(_) => _ = std::fs::remove_file(&fresh),
    }
    shot
}

/// A primeira linha que o processo escreve; vazia se ele sai sem dizer nada, `None` se passa do tempo.
/// Em outra thread porque os filhos do navegador podem segurar a saída aberta.
fn first_line(from: impl Read + Send + 'static, limit: Duration) -> Option<String> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(from).read_line(&mut line);
        let _ = sender.send(line);
    });
    receiver.recv_timeout(limit).ok()
}

/// A resposta do `--web-shot`: `{"title":"..."}` ou `{"failure":"..."}`.
fn read_shot(line: &str) -> Result<String, Failure> {
    #[derive(Deserialize)]
    struct Shot {
        title: Option<String>,
        failure: Option<Failure>,
    }
    match serde_json::from_str(line) {
        Ok(Shot { failure: Some(why), .. }) => Err(why),
        Ok(Shot { title, .. }) => Ok(title.unwrap_or_default()),
        Err(_) => Err(Failure::Crashed),
    }
}

/// Imagem minúscula que a janela aumenta e fica desfocada (fundo "Dinâmico").
pub fn make_blurred(input: &Path, output: &Path) -> bool {
    run(&["--shrink".as_ref(), input.as_os_str(), output.as_os_str(), "48".as_ref()])
}

/// Um quadro do wallpaper com esta largura.
pub fn make_sized(input: &Path, output: &Path, width: u32) -> bool {
    run(&["--shrink".as_ref(), input.as_os_str(), output.as_os_str(), width.to_string().as_ref()])
}

/// Prévia da skin desenhada pelo motor, com fundo transparente. `root` é a pasta das skins, quando
/// ela ainda não está instalada.
pub fn render_skin(ini: &Path, output: &Path, root: Option<&Path>) -> bool {
    if let Some(dir) = output.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut args = vec!["--render-skin".as_ref(), ini.as_os_str(), output.as_os_str()];
    args.extend(root.map(Path::as_os_str));
    run(&args)
}

/// Maior lado aceito de uma skin, para uma largura estragada não pedir memória demais.
const MAX_SKIN: u32 = 8192;

/// Skin sendo desenhada pelo motor para a visualização. Largada, o motor para de desenhar.
pub struct SkinPreview(Child);

impl Drop for SkinPreview {
    fn drop(&mut self) {
        // Sem esperar ele sair: isso travava a janela até o motor largar a placa de vídeo.
        let _ = self.0.kill();
    }
}

/// Uma imagem da skin: RGBA com o alfa já multiplicado.
pub type SkinPixels = slint::SharedPixelBuffer<slint::Rgba8Pixel>;

/// Liga a visualização. `show` recebe cada imagem nova, em outra thread, e `None` quando acaba.
pub fn preview_skin(ini: &Path, show: impl Fn(Option<SkinPixels>) + Send + 'static) -> Option<SkinPreview> {
    let mut child = Command::new(exe_path())
        .arg("--preview-skin")
        .arg(ini)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;
    let mut frames = child.stdout.take()?;
    std::thread::spawn(move || {
        while let Some(pixels) = read_skin(&mut frames) {
            show(Some(pixels));
        }
        show(None);
    });
    Some(SkinPreview(child))
}

fn read_skin(from: &mut impl Read) -> Option<SkinPixels> {
    let mut header = [0u8; 8];
    from.read_exact(&mut header).ok()?;
    let [width, height] = [0, 4].map(|i| u32::from_le_bytes([header[i], header[i + 1], header[i + 2], header[i + 3]]));
    if !(1..=MAX_SKIN).contains(&width) || !(1..=MAX_SKIN).contains(&height) {
        return None;
    }
    let mut pixels = SkinPixels::new(width, height);
    from.read_exact(pixels.make_mut_bytes()).ok()?;
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skin_frames_are_read_one_by_one() {
        let frame = |w: u32, h: u32, fill: u8| {
            let mut bytes = [w.to_le_bytes(), h.to_le_bytes()].concat();
            bytes.extend(vec![fill; (w * h * 4) as usize]);
            bytes
        };
        let stream = [frame(2, 3, 7), frame(4, 1, 9), frame(2, 2, 1)[..12].to_vec()].concat();
        let mut from = stream.as_slice();
        let first = read_skin(&mut from).unwrap();
        assert_eq!((first.width(), first.height(), first.as_bytes()[0]), (2, 3, 7));
        let second = read_skin(&mut from).unwrap();
        assert_eq!((second.width(), second.height(), second.as_bytes()[15]), (4, 1, 9));
        assert!(read_skin(&mut from).is_none(), "o motor saiu no meio da imagem");
        assert!(read_skin(&mut [0u8; 8].as_slice()).is_none(), "tamanho zero");
        assert!(read_skin(&mut [255u8; 8].as_slice()).is_none(), "tamanho absurdo");
    }

    #[test]
    fn the_answer_about_a_page_is_one_line() {
        assert_eq!(read_shot("{\"title\":\"Chuva à noite\"}\r\n"), Ok("Chuva à noite".into()));
        assert_eq!(read_shot("{\"title\":\"\"}"), Ok(String::new()));
        for (name, why) in [("no_runtime", Failure::NoRuntime), ("network", Failure::Network), ("refused", Failure::Refused), ("crashed", Failure::Crashed)] {
            assert_eq!(read_shot(&format!("{{\"failure\":\"{name}\"}}")), Err(why));
        }
        assert_eq!(read_shot(""), Err(Failure::Crashed), "o motor saiu sem responder");
        assert_eq!(first_line("um\ndois".as_bytes(), Duration::from_secs(5)).as_deref(), Some("um\n"));
        assert_eq!(first_line(std::io::empty(), Duration::from_secs(5)).as_deref(), Some(""));
        let (reader, _still_open) = std::io::pipe().unwrap();
        assert_eq!(first_line(reader, Duration::from_millis(50)), None, "passou do tempo");
    }

    #[test]
    fn cpu_is_a_share_of_the_whole_processor() {
        let two = Duration::from_secs(2);
        assert_eq!(cpu_share(two, two, 16), 6.25, "um núcleo inteiro de 16");
        assert_eq!(cpu_share(Duration::ZERO, two, 16), 0.0);
        assert_eq!(cpu_share(Duration::from_secs(40), two, 16), 100.0, "nunca passa do todo");
        assert_eq!(cpu_share(two, Duration::ZERO, 16), 0.0);
    }

    #[test]
    fn measures_a_running_process() {
        let (_, before) = measure(std::process::id()).unwrap();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(80) {
            std::hint::spin_loop();
        }
        let (memory, after) = measure(std::process::id()).unwrap();
        assert!(memory > 0 && after > before, "{memory} MB, {before:?} -> {after:?}");
        assert!(measure(0).is_none(), "processo que não abre");
    }
}
