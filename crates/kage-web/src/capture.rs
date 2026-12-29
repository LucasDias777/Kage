//! A imagem da página: a captura do Windows tira quadros do visual em que o navegador desenha, sem janela
//! nenhuma, e uma linha de execução própria os entrega ao motor.
//!
//! O Windows manda um quadro a cada vez que compõe a tela, tenha a página mudado ou não. Comparar com o
//! anterior na placa de vídeo é o que faz uma página parada não custar nada ao motor.

use std::collections::VecDeque;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kage_core::web::Report;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_UNORDERED_ACCESS, D3D11_BOX, D3D11_BUFFER_DESC, D3D11_BUFFER_UAV, D3D11_BUFFER_UAV_FLAG_RAW, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_UAV_DIMENSION_BUFFER, D3D11_UNORDERED_ACCESS_VIEW_DESC,
    D3D11_UNORDERED_ACCESS_VIEW_DESC_0, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Buffer,
    ID3D11ComputeShader, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11UnorderedAccessView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_TYPELESS;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIDevice, IDXGIFactory4};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows_core::{Error, Interface, Ref, Result};

use crate::browser::Event;
use crate::pace::Pace;
use crate::shared::{Engine, Shared};

/// Um vídeo que continua preto depois disto é preto mesmo.
const DARK_LIMIT: Duration = Duration::from_secs(3);
/// Quanto esperar o primeiro quadro de uma captura recém-aberta.
const FIRST_FRAME: Duration = Duration::from_millis(250);
/// Quanto esperar os seguintes. Com o monitor redesenhando qualquer coisa eles vêm sem parar; sem um nesse
/// tempo, a tela toda está parada, e a página também.
const NEXT_FRAME: Duration = Duration::from_millis(50);

enum Command {
    Show { size: (u32, u32), video: bool },
    Hide,
    Renew,
    Photo(Sender<Option<Vec<u8>>>),
    Quit,
}

#[derive(Default)]
struct Mail {
    commands: VecDeque<Command>,
    arrived: bool,
}

/// Os pedidos da linha principal e o aviso de quadro novo, para a linha da captura esperar pelos dois juntos.
#[derive(Default)]
struct Post {
    mail: Mutex<Mail>,
    bell: Condvar,
}

impl Post {
    fn change(&self, act: impl FnOnce(&mut Mail)) {
        act(&mut self.mail.lock().unwrap_or_else(PoisonError::into_inner));
        self.bell.notify_one();
    }

    /// Espera até `limit` (sem ele, para sempre) por um pedido ou, com `frames`, por um quadro.
    fn rest(&self, limit: Option<Duration>, frames: bool) -> MutexGuard<'_, Mail> {
        let mail = self.mail.lock().unwrap_or_else(PoisonError::into_inner);
        let idle = |mail: &mut Mail| mail.commands.is_empty() && !(frames && mail.arrived);
        match limit {
            Some(limit) => self.bell.wait_timeout_while(mail, limit, idle).unwrap_or_else(PoisonError::into_inner).0,
            None => self.bell.wait_while(mail, idle).unwrap_or_else(PoisonError::into_inner),
        }
    }

    fn command(&self, limit: Option<Duration>) -> Option<Command> {
        self.rest(limit, false).commands.pop_front()
    }

    /// Espera um quadro. Falso se antes dele chegou um pedido.
    fn frame(&self, limit: Duration) -> bool {
        self.rest(Some(limit), true).commands.is_empty()
    }

    fn asked(&self) -> bool {
        !self.mail.lock().unwrap_or_else(PoisonError::into_inner).commands.is_empty()
    }
}

/// A captura, do lado da linha principal.
pub struct Capture {
    post: Arc<Post>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// `engine`: a quem entregar os quadros. Sem ele, a captura só serve para tirar foto.
    pub fn start(item: GraphicsCaptureItem, engine: Option<Arc<Engine>>, events: Sender<Event>, wake: impl Fn() + Send + 'static) -> Self {
        let post = Arc::new(Post::default());
        let mine = post.clone();
        let thread = std::thread::spawn(move || {
            let tell = move |event| {
                let _ = events.send(event);
                wake();
            };
            if let Err(e) = Taker::new(item, engine, mine).and_then(|mut taker| taker.run(&tell)) {
                tell(Event::CaptureLost(e.to_string()));
            }
        });
        Self { post, thread: Some(thread) }
    }

    /// Passa a entregar a página, que já está desenhada neste tamanho. `video`: um player, que fica todo preto por
    /// até um segundo antes do primeiro quadro; espera por ele.
    pub fn show(&self, size: (u32, u32), video: bool) {
        self.post.change(|mail| mail.commands.push_back(Command::Show { size, video }));
    }

    /// Para de entregar. O motor continua com o último quadro.
    pub fn hide(&self) {
        self.post.change(|mail| mail.commands.push_back(Command::Hide));
    }

    /// O próximo quadro vai numa textura nova, mesmo que o tamanho seja igual.
    pub fn renew(&self) {
        self.post.change(|mail| mail.commands.push_back(Command::Renew));
    }

    /// O último quadro em BGRA, sem folga entre as linhas.
    pub fn photo(&self) -> Option<Vec<u8>> {
        let (tx, rx) = std::sync::mpsc::channel();
        self.post.change(|mail| mail.commands.push_back(Command::Photo(tx)));
        // Com prazo: se a captura acabou de cair, ninguém responde.
        rx.recv_timeout(Duration::from_secs(2)).ok().flatten()
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.post.change(|mail| mail.commands.push_back(Command::Quit));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Um quadro emprestado pelo Windows. Enquanto existe, o Windows não desenha por cima dele.
struct Frame {
    lent: Direct3D11CaptureFrame,
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
}

impl Drop for Frame {
    fn drop(&mut self) {
        let _ = self.lent.Close();
    }
}

/// A captura ligada, num tamanho. São dois quadros emprestados: o último entregue e o que o Windows enche.
struct Camera {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: (u32, u32),
    /// O último quadro entregue, com que os próximos são comparados.
    last: Option<Frame>,
    /// Com a página parada, o segundo quadro fica preso até a próxima olhada: sem ter onde desenhar, o Windows
    /// não copia a página a cada quadro do monitor.
    held: Option<Frame>,
    /// Um quadro ficou preso, e o que mudou nesse meio-tempo pode ter passado sem ninguém ver.
    blind: bool,
    pace: Pace,
}

impl Drop for Camera {
    fn drop(&mut self) {
        (self.last, self.held) = (None, None);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

struct Taker {
    item: GraphicsCaptureItem,
    engine: Option<Arc<Engine>>,
    post: Arc<Post>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    lender: IDirect3DDevice,
    compare: Compare,
    camera: Option<Camera>,
    shared: Option<(Shared, (u32, u32))>,
    /// Até quando não entregar uma imagem preta.
    dark_until: Option<Instant>,
}

fn adapter(luid: i64) -> Option<IDXGIAdapter> {
    let luid = LUID { LowPart: luid as u32, HighPart: (luid >> 32) as i32 };
    unsafe { CreateDXGIFactory1::<IDXGIFactory4>().and_then(|factory| factory.EnumAdapterByLuid(luid)) }.ok()
}

impl Taker {
    fn new(item: GraphicsCaptureItem, engine: Option<Arc<Engine>>, post: Arc<Post>) -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            // A mesma placa de vídeo que o motor usa. A padrão muda quando a pessoa troca o monitor principal.
            let adapter = engine.as_ref().and_then(|e| e.adapter).and_then(adapter);
            let mut device = None;
            D3D11CreateDevice(
                adapter.as_ref(),
                if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE },
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let device = device.ok_or_else(Error::empty)?;
            // A captura do Windows usa o mesmo dispositivo noutra linha de execução.
            let _ = device.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            let lender = CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)?.cast()?;
            let (context, compare) = (device.GetImmediateContext()?, Compare::new(&device)?);
            Ok(Self { item, engine, post, device, context, lender, compare, camera: None, shared: None, dark_until: None })
        }
    }

    fn run(&mut self, tell: &dyn Fn(Event)) -> Result<()> {
        loop {
            let limit = self.camera.as_ref().map(|c| c.pace.wait(Instant::now()));
            match self.post.command(limit) {
                Some(Command::Show { size, video }) => {
                    let now = Instant::now();
                    self.camera = Some(self.open(size, Pace::new(now))?);
                    self.dark_until = video.then(|| now + DARK_LIMIT);
                }
                Some(Command::Hide) => self.camera = None,
                Some(Command::Renew) => self.shared = None,
                Some(Command::Photo(reply)) => {
                    let last = self.camera.as_ref().and_then(|c| Some((c.last.as_ref()?, c.size)));
                    let _ = reply.send(last.and_then(|(frame, size)| self.pixels(&frame.texture, size).ok()));
                }
                Some(Command::Quit) => return Ok(()),
                None => {
                    if let Some(camera) = self.camera.take() {
                        self.camera = Some(self.look(camera, tell)?);
                    }
                }
            }
        }
    }

    fn open(&self, size: (u32, u32), pace: Pace) -> Result<Camera> {
        let area = SizeInt32 { Width: size.0 as i32, Height: size.1 as i32 };
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&self.lender, DirectXPixelFormat::B8G8R8A8UIntNormalized, 2, area)?;
        let post = self.post.clone();
        pool.FrameArrived(&TypedEventHandler::new(move |_: Ref<Direct3D11CaptureFramePool>, _| {
            post.change(|mail| mail.arrived = true);
            Ok(())
        }))?;
        let session = pool.CreateCaptureSession(&self.item)?;
        // Um Windows mais antigo não tem a opção, e nele o ponteiro também não entra na imagem de um visual.
        let _ = session.SetIsCursorCaptureEnabled(false);
        session.StartCapture()?;
        Ok(Camera { pool, session, size, last: None, held: None, blind: false, pace })
    }

    /// Uma olhada na página: pega um quadro e, se ele mudou, entrega.
    fn look(&mut self, mut camera: Camera, tell: &dyn Fn(Event)) -> Result<Camera> {
        let still = camera.pace.still(Instant::now());
        camera.held = None;
        let mut frame = self.next(&camera, if camera.last.is_none() { FIRST_FRAME } else { NEXT_FRAME })?;
        let mut hold = still;
        if frame.is_none() && camera.blind {
            if self.post.asked() {
                return Ok(camera);
            }
            // O monitor parou enquanto o quadro estava preso, e nada mais vem até algo mudar. Uma captura nova
            // sempre começa com um quadro do que há agora.
            let last = camera.last.take();
            camera = self.open(camera.size, camera.pace)?;
            camera.last = last;
            frame = self.next(&camera, FIRST_FRAME)?;
            hold = false;
        }
        camera.blind &= frame.is_none();
        let now = Instant::now();
        let changed = match (&frame, &camera.last) {
            (None, _) => false,
            (Some(_), None) => true,
            (Some(frame), Some(last)) => self.compare.differs(&self.device, &self.context, &last.view, &frame.view)?,
        };
        if changed && let Some(new) = frame.take() {
            let dark = self.dark_until.is_some_and(|until| now < until) && self.is_dark(&new.texture, camera.size)?;
            if !dark && self.deliver(&new, camera.size, tell)? {
                self.dark_until = None;
                camera.last = Some(new);
                camera.pace.moved(now);
                return Ok(camera);
            }
        } else if hold && frame.is_some() {
            (camera.held, camera.blind) = (frame, true);
        }
        camera.pace.same(now);
        Ok(camera)
    }

    /// O próximo quadro, ou nada se o Windows não mandou ou se chegou um pedido.
    fn next(&self, camera: &Camera, limit: Duration) -> Result<Option<Frame>> {
        let until = Instant::now() + limit;
        loop {
            self.post.change(|mail| mail.arrived = false);
            if let Ok(lent) = camera.pool.TryGetNextFrame() {
                let area = lent.ContentSize()?;
                let texture: ID3D11Texture2D = unsafe { lent.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()? };
                let mut view = None;
                unsafe { self.device.CreateShaderResourceView(&texture, None, Some(&mut view))? };
                let frame = Frame { lent, texture, view: view.ok_or_else(Error::empty)? };
                if (area.Width as u32, area.Height as u32) == camera.size {
                    return Ok(Some(frame));
                }
                // Ainda do tamanho antigo: o próximo já vem certo.
                continue;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || !self.post.frame(left) {
                return Ok(None);
            }
        }
    }

    /// Entrega o quadro ao motor. Falso se ele está com a textura agora.
    fn deliver(&mut self, frame: &Frame, size: (u32, u32), tell: &dyn Fn(Event)) -> Result<bool> {
        let Some(engine) = self.engine.clone() else {
            tell(Event::Shown);
            return Ok(true);
        };
        let first = self.shared.as_ref().is_none_or(|(_, s)| *s != size);
        if first {
            self.shared = Some((Shared::new(&self.device, size)?, size));
        }
        let Some((shared, _)) = &mut self.shared else { return Ok(false) };
        if !shared.put(&self.context, &frame.texture)? {
            return Ok(false);
        }
        shared.announce(&engine);
        if first {
            let (texture, counter) = shared.give_to(&engine)?;
            crate::tell(&Report::Ready { width: size.0, height: size.1, texture, counter });
            tell(Event::Shown);
        }
        Ok(true)
    }

    /// Só linhas longe do meio e das bordas, onde o player põe os botões e o título.
    fn is_dark(&self, texture: &ID3D11Texture2D, (width, height): (u32, u32)) -> Result<bool> {
        let mut bright = 0;
        for tenth in [3, 4, 6, 7] {
            let line = self.read(texture, (width, 1), height * tenth / 10)?;
            bright += line.chunks_exact(4).filter(|p| p[..3].iter().any(|&c| c > 24)).count();
        }
        Ok(bright < width as usize / 25)
    }

    fn pixels(&self, texture: &ID3D11Texture2D, size: (u32, u32)) -> Result<Vec<u8>> {
        self.read(texture, size, 0)
    }

    /// Copia para a memória as linhas a partir de `top`.
    fn read(&self, texture: &ID3D11Texture2D, (width, height): (u32, u32), top: u32) -> Result<Vec<u8>> {
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            (desc.Width, desc.Height, desc.MiscFlags) = (width, height, 0);
            (desc.Usage, desc.BindFlags, desc.CPUAccessFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32);
            let mut copy = None;
            self.device.CreateTexture2D(&desc, None, Some(&mut copy))?;
            let copy = copy.ok_or_else(Error::empty)?;
            let part = D3D11_BOX { left: 0, top, front: 0, right: width, bottom: top + height, back: 1 };
            self.context.CopySubresourceRegion(&copy, 0, 0, 0, 0, texture, 0, Some(&part));
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let line = width as usize * 4;
            let mut pixels = Vec::with_capacity(line * height as usize);
            for y in 0..height as usize {
                pixels.extend_from_slice(std::slice::from_raw_parts(map.pData.cast::<u8>().add(y * map.RowPitch as usize), line));
            }
            self.context.Unmap(&copy, 0);
            Ok(pixels)
        }
    }
}

/// Compara dois quadros na placa de vídeo, com o programa de `same.hlsl`.
struct Compare {
    shader: ID3D11ComputeShader,
    /// Quatro bytes que o programa marca se achar diferença, e a cópia que o processador lê.
    flag: ID3D11Buffer,
    view: ID3D11UnorderedAccessView,
    answer: ID3D11Buffer,
}

impl Compare {
    fn new(device: &ID3D11Device) -> Result<Self> {
        let flag = D3D11_BUFFER_DESC {
            ByteWidth: 4,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_UNORDERED_ACCESS.0 as u32,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS.0 as u32,
            ..Default::default()
        };
        let answer =
            D3D11_BUFFER_DESC { ByteWidth: 4, Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default() };
        let raw = D3D11_UNORDERED_ACCESS_VIEW_DESC {
            Format: DXGI_FORMAT_R32_TYPELESS,
            ViewDimension: D3D11_UAV_DIMENSION_BUFFER,
            Anonymous: D3D11_UNORDERED_ACCESS_VIEW_DESC_0 {
                Buffer: D3D11_BUFFER_UAV { FirstElement: 0, NumElements: 1, Flags: D3D11_BUFFER_UAV_FLAG_RAW.0 as u32 },
            },
        };
        let (mut shader, mut flag_made, mut view, mut answer_made) = (None, None, None, None);
        unsafe {
            device.CreateComputeShader(include_bytes!("same.cso"), None, Some(&mut shader))?;
            device.CreateBuffer(&flag, None, Some(&mut flag_made))?;
            device.CreateBuffer(&answer, None, Some(&mut answer_made))?;
            let flag = flag_made.ok_or_else(Error::empty)?;
            device.CreateUnorderedAccessView(&flag, Some(&raw), Some(&mut view))?;
            let made = Error::empty;
            Ok(Self { shader: shader.ok_or_else(made)?, flag, view: view.ok_or_else(made)?, answer: answer_made.ok_or_else(made)? })
        }
    }

    fn differs(
        &self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        before: &ID3D11ShaderResourceView,
        after: &ID3D11ShaderResourceView,
    ) -> Result<bool> {
        unsafe {
            let texture: ID3D11Texture2D = after.GetResource()?.cast()?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            texture.GetDesc(&mut desc);
            context.ClearUnorderedAccessViewUint(&self.view, &[0; 4]);
            context.CSSetShader(&self.shader, None);
            context.CSSetShaderResources(0, Some(&[Some(before.clone()), Some(after.clone())]));
            context.CSSetUnorderedAccessViews(0, 1, Some(&Some(self.view.clone())), None);
            // 64 = 8 linhas de execução por grupo x 8 pixels cada.
            context.Dispatch(desc.Width.div_ceil(64), desc.Height.div_ceil(64), 1);
            context.ClearState();
            context.CopyResource(&self.answer, &self.flag);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            context.Map(&self.answer, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let differs = *map.pData.cast::<u32>() != 0;
            context.Unmap(&self.answer, 0);
            device.GetDeviceRemovedReason()?;
            Ok(differs)
        }
    }
}
