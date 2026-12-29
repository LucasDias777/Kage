//! Faz o papel do motor para provar o navegador sozinho, sem janela, sem som e sem tocar nos dados do Kage.
//!
//!   motor prova                        confere tudo o que não depende da internet, com páginas locais
//!   motor foto <endereço> <saida.bmp>  a foto da miniatura
//!   motor <endereço> <passo>...        abre e segue os passos, contando os quadros
//! Passos: `5` (conta por 5 s), `pausa`, `toca`, `reinicia`, `volume=0.5`, `velocidade=2`, `tamanho=1280x720`,
//! `foto=quadro.bmp`, `tela` (alguém pede a tela acesa? há janela à vista?), `fecha` (como se o motor caísse).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::windows::io::AsRawHandle;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kage_core::web::{Address, Failure, Order, Report};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIKeyedMutex;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromRect};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Memory::{FILE_MAP_READ, MapViewOfFile};
use windows::Win32::System::Power::{CallNtPowerInformation, ES_DISPLAY_REQUIRED, SystemExecutionState};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_core::{BOOL, Interface, PCWSTR};

const SIZE: (u32, u32) = (2560, 1440);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["--web"] => std::process::exit(kage_web::run()),
        ["prova"] => prove(),
        ["foto", url, out] => {
            private_data();
            let start = Instant::now();
            match kage_web::shoot(&Address::parse(url).expect("endereço"), SIZE, Duration::from_secs(20)) {
                Ok(shot) => {
                    save(out, &shot.pixels, shot.width, shot.height);
                    println!("foto em {:?}: {:?}", start.elapsed(), shot.title);
                }
                Err(fault) => println!("sem foto em {:?}: {fault:?}", start.elapsed()),
            }
        }
        [url, steps @ ..] => {
            // `local:cores` é uma das páginas de teste daqui.
            let url = url.strip_prefix("local:").map_or(url.to_string(), |page| format!("http://localhost:{}/{page}", serve().0));
            let mut engine = Engine::open(&url, SIZE);
            let ready = engine.wait_ready(60);
            println!("primeira imagem em {:?}: {ready:?}", engine.opened.elapsed());
            for step in steps {
                engine.step(step);
            }
            engine.quit();
        }
        [] => println!("veja o alto de examples/motor.rs"),
    }
}

/// O navegador guarda os dados numa pasta de teste, e não na do Kage de verdade.
fn private_data() {
    // Nenhuma outra linha de execução existe ainda.
    unsafe { std::env::set_var("APPDATA", std::env::temp_dir().join("kage-web-prova")) };
}

struct Picture {
    texture: ID3D11Texture2D,
    mutex: IDXGIKeyedMutex,
    counter: *const AtomicU32,
    size: (u32, u32),
}

struct Engine {
    child: Child,
    /// O navegador e todos os processos que ele abre.
    job: HANDLE,
    orders: Option<ChildStdin>,
    reports: Receiver<Report>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    picture: Option<Picture>,
    opened: Instant,
    /// Os recados que não são `Ready`.
    heard: Vec<Report>,
}

impl Engine {
    fn open(url: &str, (width, height): (u32, u32)) -> Self {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .arg("--web")
            .env("APPDATA", std::env::temp_dir().join("kage-web-prova"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, reports) = channel();
        let (out, thread) = (child.stdout.take().unwrap(), unsafe { GetCurrentThreadId() });
        // Cria a fila de mensagens antes de alguém mandar uma.
        let _ = unsafe { PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE) };
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(serde_json::from_str(&line).unwrap_or_else(|e| panic!("saída fora do contrato ({e}): {line}")));
                let _ = unsafe { PostThreadMessageW(thread, WM_NULL, WPARAM(0), LPARAM(0)) };
            }
        });
        let (mut device, mut context) = (None, None);
        unsafe {
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            let (made, ctx) = (Some(&raw mut device), Some(&raw mut context));
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), flags, None, D3D11_SDK_VERSION, made, None, ctx).unwrap();
        }
        let job = unsafe { CreateJobObjectW(None, PCWSTR::null()).unwrap() };
        unsafe { AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())).unwrap() };
        let mut engine = Self {
            job,
            orders: child.stdin.take(),
            child,
            reports,
            device: device.unwrap(),
            context: context.unwrap(),
            picture: None,
            opened: Instant::now(),
            heard: Vec::new(),
        };
        engine.send(&Order::Open { url: url.into(), width, height, engine: std::process::id(), thread, adapter: None, start: None });
        engine
    }

    fn send(&mut self, order: &Order) {
        if let Some(orders) = &mut self.orders {
            let _ = writeln!(orders, "{}", serde_json::to_string(order).unwrap());
        }
    }

    fn processes(&self) -> Vec<u32> {
        // Dois números de 32 bits (quantos são) e a lista.
        let mut list = [0usize; 129];
        let size = size_of_val(&list) as u32;
        unsafe { QueryInformationJobObject(Some(self.job), JobObjectBasicProcessIdList, list.as_mut_ptr().cast(), size, None).unwrap() };
        let listed = (list[0] >> 32).min(128);
        list[1..=listed].iter().map(|&id| id as u32).collect()
    }

    /// As janelas de topo dos processos do navegador que o Windows dá como visíveis e que encostam num monitor.
    /// Não pode haver nenhuma, senão o motor acha que algo cobre o wallpaper.
    fn visible_windows(&self) -> Vec<String> {
        unsafe extern "system" fn each(window: HWND, found: LPARAM) -> BOOL {
            unsafe {
                let (mut owner, mut class) = (0, [0u16; 64]);
                GetWindowThreadProcessId(window, Some(&mut owner));
                let length = GetClassNameW(window, &mut class) as usize;
                let mut area = RECT::default();
                let _ = GetWindowRect(window, &mut area);
                let seen = IsWindowVisible(window).as_bool() && !MonitorFromRect(&area, MONITOR_DEFAULTTONULL).is_invalid();
                let found = &mut *(found.0 as *mut Vec<(u32, bool, String)>);
                found.push((owner, seen, format!("{} {area:?}", String::from_utf16_lossy(&class[..length]))));
            }
            BOOL(1)
        }
        let mut found: Vec<(u32, bool, String)> = Vec::new();
        unsafe { EnumWindows(Some(each), LPARAM(&raw mut found as isize)).unwrap() };
        let ours = self.processes();
        found.retain(|(owner, ..)| ours.contains(owner));
        println!("       {} processos, {} janelas escondidas ou fora dos monitores", ours.len(), found.iter().filter(|w| !w.1).count());
        found.into_iter().filter(|w| w.1).map(|w| w.2).collect()
    }

    fn number(&self) -> u32 {
        self.picture.as_ref().map_or(0, |p| unsafe { &*p.counter }.load(Ordering::Acquire))
    }

    /// Espera até a próxima mensagem (quadro ou recado). Verdadeiro se veio uma imagem nova (`Ready`).
    fn turn(&mut self, limit: Duration) -> bool {
        unsafe {
            MsgWaitForMultipleObjectsEx(None, limit.as_millis() as u32, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            while PeekMessageW(&mut MSG::default(), None, 0, 0, PM_REMOVE).as_bool() {}
        }
        let mut ready = false;
        while let Ok(report) = self.reports.try_recv() {
            let Report::Ready { width, height, texture, counter } = report else {
                println!("  recado: {report:?}");
                self.heard.push(report);
                continue;
            };
            unsafe {
                let handle = HANDLE(texture as *mut _);
                let texture: ID3D11Texture2D = self.device.cast::<ID3D11Device1>().unwrap().OpenSharedResource1(handle).unwrap();
                let mapping = HANDLE(counter as *mut _);
                let counter = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 4).Value.cast_const().cast();
                CloseHandle(handle).unwrap();
                CloseHandle(mapping).unwrap();
                self.picture = Some(Picture { mutex: texture.cast().unwrap(), texture, counter, size: (width, height) });
            }
            ready = true;
        }
        ready
    }

    fn wait_ready(&mut self, seconds: u64) -> Option<(u32, u32)> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(seconds) && !self.heard.iter().any(|r| matches!(r, Report::Failed { .. })) {
            if self.turn(Duration::from_millis(100)) {
                return self.picture.as_ref().map(|p| p.size);
            }
        }
        None
    }

    /// Quadros novos em `time`, e o maior intervalo entre dois.
    fn count(&mut self, time: Duration) -> (u32, Duration) {
        let (start, first) = (Instant::now(), self.number());
        let (mut seen, mut last, mut gap) = (first, start, Duration::ZERO);
        while start.elapsed() < time {
            self.turn(Duration::from_millis(50).min(time.saturating_sub(start.elapsed())));
            let now = self.number();
            if now != seen {
                gap = gap.max(last.elapsed());
                (seen, last) = (now, Instant::now());
            }
        }
        (seen.wrapping_sub(first), gap)
    }

    fn pixels(&self) -> (Vec<u8>, u32, u32) {
        let Picture { texture, mutex, size, .. } = self.picture.as_ref().unwrap();
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            (desc.Usage, desc.BindFlags, desc.CPUAccessFlags, desc.MiscFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, 0);
            let mut copy = None;
            self.device.CreateTexture2D(&desc, None, Some(&mut copy)).unwrap();
            let copy = copy.unwrap();
            mutex.AcquireSync(0, 1000).unwrap();
            self.context.CopyResource(&copy, texture);
            mutex.ReleaseSync(0).unwrap();
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map)).unwrap();
            let line = size.0 as usize * 4;
            let rows = (0..size.1 as usize).flat_map(|y| std::slice::from_raw_parts(map.pData.cast::<u8>().add(y * map.RowPitch as usize), line));
            let pixels = rows.copied().collect();
            self.context.Unmap(&copy, 0);
            (pixels, size.0, size.1)
        }
    }

    /// BGRA de um ponto da imagem.
    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let (pixels, width, _) = self.pixels();
        let from = ((y * width + x) * 4) as usize;
        pixels[from..from + 4].try_into().unwrap()
    }

    fn step(&mut self, step: &str) {
        let (name, value) = step.split_once('=').unwrap_or((step, ""));
        match name {
            "pausa" => self.send(&Order::Play { on: false }),
            "toca" => self.send(&Order::Play { on: true }),
            "reinicia" => self.send(&Order::Restart),
            "volume" => self.send(&Order::Volume { level: value.parse().unwrap() }),
            "velocidade" => self.send(&Order::Speed { rate: value.parse().unwrap() }),
            "tamanho" => {
                let (width, height) = value.split_once('x').unwrap();
                self.send(&Order::Resize { width: width.parse().unwrap(), height: height.parse().unwrap() });
                println!("{:?}", self.wait_ready(10));
            }
            "foto" => {
                let (pixels, width, height) = self.pixels();
                save(value, &pixels, width, height);
            }
            "tela" => println!("tela acesa: {}, janelas visíveis: {:?}", display_is_wanted(), self.visible_windows()),
            "fecha" => self.orders = None,
            seconds => {
                let time = Duration::from_secs_f64(seconds.parse().unwrap_or_else(|_| panic!("passo desconhecido: {step}")));
                let (frames, gap) = self.count(time);
                println!("{frames} quadros em {time:?} ({:.1}/s), maior intervalo {gap:?}", f64::from(frames) / time.as_secs_f64());
            }
        }
    }

    /// Quanto leva até ninguém pedir a tela acesa.
    fn wait_dark(&mut self) -> Option<Duration> {
        let start = Instant::now();
        while display_is_wanted() {
            if start.elapsed() > Duration::from_secs(3) {
                return None;
            }
            self.turn(Duration::from_millis(5));
        }
        Some(start.elapsed())
    }

    /// Espera o navegador sair. Devolve o código e quanto levou.
    fn gone(&mut self) -> (Option<i32>, Duration) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if let Some(status) = self.child.try_wait().unwrap() {
                return (status.code(), start.elapsed());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        (None, start.elapsed())
    }

    fn quit(&mut self) {
        self.send(&Order::Quit);
        println!("saiu: {:?}", self.gone());
    }
}

fn save(path: &str, pixels: &[u8], width: u32, height: u32) {
    let mut file = std::fs::File::create(path).unwrap();
    let mut head = Vec::from(*b"BM");
    // Altura negativa: linhas de cima para baixo.
    for word in [54 + pixels.len() as u32, 0, 54, 40, width, height.wrapping_neg(), 0x0020_0001, 0, pixels.len() as u32, 0, 0, 0, 0] {
        head.extend(word.to_le_bytes());
    }
    file.write_all(&head).unwrap();
    file.write_all(pixels).unwrap();
}

const COLORS: &str = "<title>Cores</title><body style='margin:0;overflow:hidden'><script>
let n = 0; const c = ['rgb(255,0,0)', 'rgb(0,255,0)', 'rgb(0,0,255)', 'rgb(200,100,50)']
;(function f() { document.body.style.background = c[n++ % 4]; requestAnimationFrame(f) })()
setInterval(() => fetch(`/diz?raf=${n}&tamanho=${innerWidth}x${innerHeight}@${devicePixelRatio}`), 1000)</script>";
/// Comprida, para a barra de rolagem querer aparecer.
const STILL: &str = "<body style='margin:0;background:rgb(12,34,56)'><p style='color:#fff'>parada</p><div style='height:9000px'></div>";
/// Muda um pixel a cada 300 ms.
const CLOCK: &str = "<body style='margin:0;background:#000'><div id=d style='position:absolute;left:2000px;top:1000px;width:1px;height:1px'></div>
<script>let n = 0; setInterval(() => d.style.background = n++ % 2 ? '#fff' : '#123456', 300)</script>";
/// Tudo o que uma página mal-intencionada tentaria.
const ABUSE: &str = "<title>Abuso</title><body style='background:rgb(1,2,3)'><iframe src='/dentro' style='width:50px;height:50px'></iframe><script>
const say = (what, value) => fetch(`/diz?${what}=${encodeURIComponent(value)}`)
addEventListener('beforeunload', e => { e.preventDefault(); e.returnValue = 'x' })
const start = performance.now()
alert('oi'); const yes = confirm('?'), typed = prompt('?'); print()
say('avisos', `${yes},${typed},${performance.now() - start < 1000}`)
say('janela', window.open('https://example.com') === null)
say('ponte', typeof chrome.webview?.hostObjects?.sync)
navigator.geolocation.getCurrentPosition(() => say('local', 'sim'), e => say('local', e.code))
navigator.mediaDevices?.getUserMedia({ video: true, audio: true }).then(() => say('camera', 'sim'), e => say('camera', e.name))
navigator.mediaDevices?.getDisplayMedia({ video: true }).then(() => say('tela', 'sim'), e => say('tela', e.name))
Notification.requestPermission().then(p => say('avisar', p))
const go = (href, download) => { const a = document.createElement('a'); a.href = href; if (download) a.download = 'x.txt'; document.body.append(a); a.click() }
setTimeout(() => go('mailto:a@b.c'), 300)
setTimeout(() => go('kage-teste-inexistente:1'), 600)
setTimeout(() => go('/arquivo', true), 900)
setTimeout(() => { location.href = 'file:///C:/Windows/win.ini' }, 1200)
setTimeout(() => say('fim', location.pathname), 2000)</script>";
/// O volume pedido chega nos três tipos de som, na página e na de dentro. O arquivo é silêncio puro.
const SOUND: &str = "<body><video id=v loop></video><script>
const where = top === window ? 'fora' : 'dentro'
if (where === 'fora') document.body.append(Object.assign(document.createElement('iframe'), { src: '/som' }))
v.src = '/silencio'; v.volume = 0.8; v.play()
const loose = new Audio('/silencio'); loose.loop = true; loose.play()
const ctx = new AudioContext(), node = new ConstantSourceNode(ctx, { offset: 0 })
let gain; const real = GainNode; node.connect(ctx.destination); node.start()
const true_volume = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(HTMLVideoElement.prototype), 'volume')
setInterval(() => fetch(`/diz?som=${where}:${v.volume}:${v.playbackRate}:${v.paused}:${loose.paused}:${ctx.state}:${v.currentTime.toFixed(1)}`), 200)</script>";

/// Um vídeo com som (mudo de nascença), gravado pela própria página.
const VIDEO: &str = "<body style='margin:0;background:#000'><video id=v loop style='width:100vw;height:100vh'></video><script>
const canvas = Object.assign(document.createElement('canvas'), { width: 640, height: 360 }), pen = canvas.getContext('2d')
let n = 0; const draw = setInterval(() => { pen.fillStyle = `hsl(${n++ * 20},90%,50%)`; pen.fillRect(0, 0, 640, 360) }, 33)
const ctx = new AudioContext(), out = new MediaStreamAudioDestinationNode(ctx), zero = new ConstantSourceNode(ctx, { offset: 0 })
zero.connect(out); zero.start()
const recorder = new MediaRecorder(new MediaStream([...canvas.captureStream(30).getTracks(), ...out.stream.getTracks()])), parts = []
recorder.ondataavailable = e => parts.push(e.data)
recorder.onstop = () => { clearInterval(draw); ctx.close(); v.src = URL.createObjectURL(new Blob(parts, { type: recorder.mimeType })); v.play().then(() => fetch('/diz?video=sim')) }
recorder.start(); setTimeout(() => recorder.stop(), 2000)</script>";

/// Algum programa pede a tela acesa, pela mesma conta que o motor faz para o protetor de tela.
fn display_is_wanted() -> bool {
    let mut state = 0u32;
    let asked = unsafe { CallNtPowerInformation(SystemExecutionState, None, 0, Some((&raw mut state).cast()), 4) };
    asked.is_ok() && state & ES_DISPLAY_REQUIRED.0 != 0
}

/// Um servidor para as páginas locais. Guarda o que elas dizem.
fn serve() -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let said = Arc::new(Mutex::new(Vec::new()));
    let heard = said.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let heard = heard.clone();
            std::thread::spawn(move || {
                let mut head = [0; 4096];
                let read = stream.read(&mut head).unwrap_or(0);
                let head = String::from_utf8_lossy(&head[..read]);
                let path = head.split(' ').nth(1).unwrap_or("/");
                let (kind, body) = match path.split('?').next().unwrap_or_default() {
                    "/cores" => ("text/html", COLORS.into()),
                    "/parada" => ("text/html", STILL.into()),
                    "/relogio" => ("text/html", CLOCK.into()),
                    "/abuso" => ("text/html", ABUSE.into()),
                    "/video" => ("text/html", VIDEO.into()),
                    "/som" => ("text/html", SOUND.into()),
                    "/dentro" => ("text/html", "<script>print();alert(1)</script>".into()),
                    "/silencio" => ("audio/wav", silence()),
                    "/arquivo" => ("application/octet-stream", b"oi".to_vec()),
                    _ => ("text/plain", Vec::new()),
                };
                if path.starts_with("/diz?") {
                    heard.lock().unwrap().push(path[5..].to_string());
                }
                let status = if path.starts_with("/nada") { "404 Not Found" } else { "200 OK" };
                let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(head.as_bytes()).and_then(|_| stream.write_all(&body));
            });
        }
    });
    (port, said)
}

/// Dez segundos de silêncio em WAV.
fn silence() -> Vec<u8> {
    let data = 80_000u32;
    let mut wav = Vec::from(*b"RIFF");
    wav.extend((36 + data).to_le_bytes());
    wav.extend(*b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0data");
    wav.extend(data.to_le_bytes());
    wav.resize(wav.len() + data as usize, 128);
    wav
}

fn prove() {
    let (port, said) = serve();
    let local = |path: &str| format!("http://localhost:{port}/{path}");
    let last = |key: &str| said.lock().unwrap().iter().rev().find_map(|s| s.strip_prefix(key)?.strip_prefix('=')).map(str::to_string);
    let second = Duration::from_secs(1);
    let mut wrong = 0;
    let mut check = |what: &str, fine: bool, detail: String| {
        println!("{} {what}: {detail}", if fine { "certo " } else { "ERRADO" });
        wrong += u32::from(!fine);
    };

    let mut engine = Engine::open(&local("cores"), SIZE);
    let ready = engine.wait_ready(20);
    check("primeira imagem", ready == Some(SIZE), format!("{ready:?} em {:?}", engine.opened.elapsed()));
    let colors = [[0, 0, 255, 255], [0, 255, 0, 255], [255, 0, 0, 255], [50, 100, 200, 255]];
    let seen: Vec<_> = (0..12).map(|_| (engine.count(second / 20), engine.at(1280, 720)).1).collect();
    check("cores exatas", seen.iter().all(|c| colors.contains(c)), format!("{:?}", &seen[..4]));
    engine.count(second);
    let (frames, gap) = engine.count(second * 4);
    check("60 quadros por segundo", (215..=245).contains(&frames), format!("{} por segundo, maior intervalo {gap:?}", frames / 4));
    check("tamanho em pixels", last("raf").is_some_and(|s| s.ends_with("tamanho=2560x1440@1")), format!("{:?}", last("raf")));
    check("título", engine.heard.contains(&Report::Title { text: "Cores".into() }), format!("{:?}", engine.heard));
    engine.send(&Order::Resize { width: 1000, height: 700 });
    let ready = engine.wait_ready(5);
    check("tamanho novo", ready == Some((1000, 700)) && colors.contains(&engine.at(999, 699)), format!("{ready:?}"));
    engine.send(&Order::Play { on: false });
    engine.count(second);
    let paused = engine.count(second);
    engine.send(&Order::Play { on: true });
    engine.count(second);
    let played = engine.count(second);
    check("pausa e volta", paused.0 == 0 && played.0 > 50, format!("{} e {} quadros", paused.0, played.0));
    engine.send(&Order::Restart);
    let blank: Vec<_> = (0..20).map(|_| (engine.count(second / 25), engine.at(500, 350)).1).filter(|c| !colors.contains(c)).collect();
    check("recarregar não pisca", blank.is_empty(), format!("{} quadros fora das cores", blank.len()));
    engine.send(&Order::Quit);
    let gone = engine.gone();
    check("sai quando mandam", gone.0 == Some(0) && gone.1 < second * 2, format!("{gone:?}"));

    let mut engine = Engine::open(&local("parada"), SIZE);
    engine.wait_ready(20);
    let color = engine.at(2555, 1000);
    engine.count(second);
    let (frames, _) = engine.count(second * 3);
    check("página parada não manda quadro", frames == 0 && color == [56, 34, 12, 255], format!("{frames} quadros, {color:?}"));
    engine.orders = None;
    let gone = engine.gone();
    check("sai quando o motor cai", gone.0 == Some(0) && gone.1 < second * 2, format!("{gone:?}"));

    let mut engine = Engine::open(&local("relogio"), SIZE);
    engine.wait_ready(20);
    engine.count(second);
    let (frames, _) = engine.count(second * 3);
    check("um pixel que muda é visto", (9..=11).contains(&frames), format!("{frames} quadros de 10"));
    engine.quit();

    let mut engine = Engine::open(&local("abuso"), (800, 600));
    engine.wait_ready(20);
    engine.count(second * 4);
    for (what, wanted) in
        [("avisos", "false,null,true"), ("janela", "true"), ("local", "1"), ("camera", "NotAllowedError"), ("avisar", "denied"), ("fim", "/abuso")]
    {
        let got = last(what).unwrap_or_default().replace("%2C", ",").replace("%2F", "/");
        check(what, got == wanted, got);
    }
    println!("       tela: {:?}, ponte: {:?}", last("tela"), last("ponte"));
    engine.send(&Order::Restart);
    said.lock().unwrap().clear();
    engine.count(second * 3);
    check("recarrega apesar do \"quer sair?\"", last("fim").is_some(), format!("{:?}", last("fim")));
    engine.quit();

    let mut engine = Engine::open(&local("som"), (800, 600));
    engine.wait_ready(20);
    engine.count(second);
    println!("       som: {:?}", said.lock().unwrap().iter().rev().take(2).collect::<Vec<_>>());
    engine.send(&Order::Speed { rate: 2.0 });
    engine.count(second);
    println!("       som em 2x: {:?}", last("som"));
    engine.send(&Order::Play { on: false });
    engine.count(second * 2);
    said.lock().unwrap().clear();
    engine.count(second * 2);
    let awake = said.lock().unwrap().len();
    check("pausada, a página dorme", awake == 0, format!("{awake} recados em 2 s"));
    engine.send(&Order::Play { on: true });
    engine.count(second * 2);
    let sounds: Vec<_> = said.lock().unwrap().iter().rev().take(4).cloned().collect();
    check("volta a tocar", !sounds.is_empty() && sounds.iter().all(|s| s.contains(":false:false:running:")), format!("{sounds:?}"));
    engine.quit();

    if display_is_wanted() {
        println!("       tela acesa: outro programa já a pede agora; sem como provar");
    }
    let mut engine = Engine::open(&local("video"), SIZE);
    engine.wait_ready(20);
    engine.count(second * 4);
    let (frames, _) = engine.count(second * 2);
    check("vídeo", last("video").is_some() && frames > 40, format!("{frames} quadros em 2 s"));
    engine.send(&Order::Play { on: false });
    let released = engine.wait_dark();
    check("em pausa, a tela pode apagar", released.is_some_and(|t| t < second / 5), format!("{released:?}"));
    let windows = engine.visible_windows();
    check("nenhuma janela à vista", windows.is_empty(), format!("{windows:?}"));
    engine.quit();

    // Faz de conta que ninguém mexe no PC, que a tela apagaria em 6 s e que alguém volta em 12.
    unsafe { std::env::set_var("KAGE_WEB_AWAY_TEST", "6-12") };
    for (volume, frozen) in [(0.0, true), (1.0, false)] {
        let mut engine = Engine::open(&local("video"), (800, 600));
        engine.send(&Order::Volume { level: volume });
        engine.wait_ready(20);
        engine.count(second * 4);
        let before = engine.count(second).0;
        engine.count(second * 2);
        let away = (engine.count(second).0, display_is_wanted());
        engine.count(second * 5);
        let back = engine.count(second).0;
        let fine = before > 20 && back > 20 && if frozen { away == (0, false) } else { away.0 > 20 };
        check("sem ninguém, a tela pode apagar", fine, format!("volume {volume}: {} quadros, {away:?}, {back} na volta", before));
        engine.quit();
    }
    unsafe { std::env::remove_var("KAGE_WEB_AWAY_TEST") };

    let mut engine = Engine::open("http://localhost:9/", (800, 600));
    engine.wait_ready(50);
    let failed = matches!(engine.heard.as_slice(), [Report::Failed { why: Failure::Network, .. }]);
    check("site fora do ar", failed && engine.gone().0 == Some(1), format!("{:?} em {:?}", engine.heard, engine.opened.elapsed()));

    println!("{}", if wrong == 0 { "tudo certo".to_string() } else { format!("{wrong} errado(s)") });
    std::process::exit(wrong.min(1) as i32);
}
