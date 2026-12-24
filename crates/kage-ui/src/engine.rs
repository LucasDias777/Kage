//! Conversa com o motor (`kage-engine.exe`, na mesma pasta desta janela).

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ};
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
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let _ = start();
}

/// RAM privada do motor em MB, para o rodapé.
pub fn memory_mb() -> Option<u64> {
    let hwnd = window()?;
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, false, pid).ok()?;
        let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
        let ok = K32GetProcessMemoryInfo(
            process,
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
            size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        );
        let _ = CloseHandle(process);
        ok.as_bool().then_some(counters.PrivateUsage as u64 / (1024 * 1024))
    }
}

fn run(args: &[&std::ffi::OsStr]) -> bool {
    Command::new(exe_path()).args(args).creation_flags(CREATE_NO_WINDOW).status().is_ok_and(|s| s.success())
}

/// Miniatura pelo próprio motor (ele já tem o decodificador de vídeo).
pub fn make_thumbnail(input: &Path, output: &Path) -> bool {
    run(&["--thumbnail".as_ref(), input.as_os_str(), output.as_os_str()])
}

/// Imagem minúscula que a janela aumenta e fica desfocada (fundo "Dinâmico").
pub fn make_blurred(input: &Path, output: &Path) -> bool {
    run(&["--shrink".as_ref(), input.as_os_str(), output.as_os_str(), "48".as_ref()])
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
        let _ = self.0.kill();
        let _ = self.0.wait();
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
}
