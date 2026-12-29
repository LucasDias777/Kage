//! A entrega dos quadros ao motor: uma textura dividida entre os dois processos e a contagem dos quadros.

use std::sync::atomic::{AtomicU32, Ordering};

use windows::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, HANDLE, INVALID_HANDLE_VALUE, LPARAM, WAIT_OBJECT_0, WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX, D3D11_RESOURCE_MISC_SHARED_NTHANDLE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{DXGI_SHARED_RESOURCE_READ, DXGI_SHARED_RESOURCE_WRITE, IDXGIKeyedMutex, IDXGIResource1};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, INFINITE, OpenProcess, PROCESS_DUP_HANDLE, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_NULL};
use windows_core::{Error, Interface, PCWSTR, Result};

/// Quanto esperar o motor largar a textura. Passou disso, o quadro fica para a próxima volta.
const PATIENCE_MS: u32 = 8;

/// Um identificador do Windows que se fecha sozinho.
pub struct Handle(pub HANDLE);

// Um identificador é só um número: vale em qualquer linha de execução do processo.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// O processo do motor.
pub struct Engine {
    process: Handle,
    thread: u32,
    /// A placa de vídeo dele: uma textura dividida não atravessa placas.
    pub adapter: Option<i64>,
}

impl Engine {
    pub fn open(process: u32, thread: u32, adapter: Option<i64>) -> Result<Self> {
        let process = unsafe { OpenProcess(PROCESS_DUP_HANDLE | PROCESS_SYNCHRONIZE, false, process) }?;
        Ok(Self { process: Handle(process), thread, adapter })
    }

    /// Só volta quando o motor sair.
    pub fn wait_exit(&self) {
        unsafe { WaitForSingleObject(self.process.0, INFINITE) };
    }

    /// Copia um identificador nosso para dentro do motor, que passa a ser o dono da cópia.
    fn give(&self, handle: &Handle) -> Result<u64> {
        let mut copy = HANDLE::default();
        unsafe { DuplicateHandle(GetCurrentProcess(), handle.0, self.process.0, &mut copy, 0, false, DUPLICATE_SAME_ACCESS) }?;
        Ok(copy.0 as u64)
    }

    /// Acorda o laço do motor. Falha só se ele já saiu.
    fn poke(&self) {
        let _ = unsafe { PostThreadMessageW(self.thread, WM_NULL, WPARAM(0), LPARAM(0)) };
    }
}

/// Memória dividida com o número do último quadro.
struct Counter {
    mapping: Handle,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

impl Counter {
    fn new() -> Result<Self> {
        unsafe {
            let mapping = Handle(CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, 4, PCWSTR::null())?);
            let view = MapViewOfFile(mapping.0, FILE_MAP_ALL_ACCESS, 0, 0, 4);
            if view.Value.is_null() { Err(Error::from_thread()) } else { Ok(Self { mapping, view }) }
        }
    }

    fn set(&self, number: u32) {
        unsafe { AtomicU32::from_ptr(self.view.Value.cast()) }.store(number, Ordering::Release);
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        let _ = unsafe { UnmapViewOfFile(self.view) };
    }
}

/// A textura de um tamanho. Mudou o tamanho, nasce outra.
pub struct Shared {
    texture: ID3D11Texture2D,
    mutex: IDXGIKeyedMutex,
    handle: Handle,
    counter: Counter,
    frames: u32,
}

impl Shared {
    pub fn new(device: &ID3D11Device, (width, height): (u32, u32)) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0 | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0) as u32,
        };
        unsafe {
            let mut texture = None;
            device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            let texture = texture.ok_or_else(Error::empty)?;
            let access = DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0;
            let handle = Handle(texture.cast::<IDXGIResource1>()?.CreateSharedHandle(None, access, PCWSTR::null())?);
            Ok(Self { mutex: texture.cast()?, texture, handle, counter: Counter::new()?, frames: 0 })
        }
    }

    /// Copia o quadro. Falso se o motor está com a textura agora: tentar de novo daqui a pouco.
    pub fn put(&mut self, context: &ID3D11DeviceContext, frame: &ID3D11Texture2D) -> Result<bool> {
        unsafe {
            // Direto na tabela da interface: "tempo esgotado" é um código de sucesso, que o `AcquireSync` do
            // crate devolve como se a textura fosse nossa.
            let got = (Interface::vtable(&self.mutex).AcquireSync)(Interface::as_raw(&self.mutex), 0, PATIENCE_MS);
            match got.0 as u32 {
                code if code == WAIT_OBJECT_0.0 => {}
                code if code == WAIT_TIMEOUT.0 => return Ok(false),
                // Inclui "abandonada": quem a segurava caiu, e ela não serve mais.
                _ => return Err(got.into()),
            }
            context.CopyResource(&self.texture, frame);
            self.mutex.ReleaseSync(0)?;
        }
        Ok(true)
    }

    /// Conta o quadro que o [`Self::put`] entregou e acorda o motor.
    pub fn announce(&mut self, engine: &Engine) {
        // O zero quer dizer "nenhum ainda".
        self.frames = self.frames.checked_add(1).unwrap_or(1);
        self.counter.set(self.frames);
        engine.poke();
    }

    /// Cópias da textura e do contador no processo do motor, nesta ordem.
    pub fn give_to(&self, engine: &Engine) -> Result<(u64, u64)> {
        Ok((engine.give(&self.handle)?, engine.give(&self.counter.mapping)?))
    }
}
