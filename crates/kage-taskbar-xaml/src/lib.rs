//! Pinta a barra de tarefas do Windows 11, que é desenhada em XAML dentro do Explorer e não obedece por
//! inteiro ao que se pede de fora. O subaplicativo do Kage pede ao Windows para carregar esta DLL no
//! Explorer pela interface de diagnóstico XAML ([`diagnostics`]); ela acha as barras ([`tree`]) e espera
//! os pedidos numa janela só de mensagens ([`order`]).
//!
//! No Windows 10 ela nunca é usada. Se o Kage fechar ou cair, a barra volta ao normal sozinha.

// Os nomes são os da interface da Microsoft.
#[allow(non_snake_case, dead_code)]
mod diagnostics;
mod blur;
mod order;
mod tree;
mod window;

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_FAIL, E_POINTER, HINSTANCE, HWND, LPARAM, LRESULT, S_FALSE, S_OK, WPARAM,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, IClassFactory, IClassFactory_Impl};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
};
use windows::Win32::System::Ole::{IObjectWithSite, IObjectWithSite_Impl};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, HWND_MESSAGE, IsWindow, KillTimer, RegisterClassExW, SetTimer, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_COPYDATA, WM_TIMER, WNDCLASSEXW,
};
use windows_core::{BOOL, GUID, HRESULT, IUnknown, Interface, PCWSTR, Ref, Result, implement};

use diagnostics::{Element, Handle, IDiagnostics, ITree, ITreeCallback2, ITreeCallback_Impl, ITreeCallback2_Impl, Relation};
use order::{CLSID, Order, window_class};
use tree::Tree;

/// De quanto em quanto conferir se quem pediu continua aberto.
const WATCH_MS: u32 = 1000;

const WATCH: usize = 1;

/// A árvore já está sendo avisada. Um segundo pedido de entrada não pode criar outro ouvinte.
static ENTERED: AtomicBool = AtomicBool::new(false);

thread_local! {
    // Nunca é desmontada: o Explorer fecha o XAML dele antes, e soltar os objetos depois disso o derrubaria.
    static TREE: ManuallyDrop<RefCell<Tree>> = ManuallyDrop::default();
    static OWNER: Cell<isize> = const { Cell::new(0) };
    static LISTENING: Cell<bool> = const { Cell::new(false) };
}

/// Um erro nosso não pode sair daqui: derrubaria o Explorer.
fn safely<T>(otherwise: T, work: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or(otherwise)
}

/// Usa a árvore, se ela não estiver sendo mexida agora.
fn with_tree<T>(work: impl FnOnce(&mut Tree) -> T) -> Option<T> {
    TREE.try_with(|tree| tree.try_borrow_mut().ok().map(|mut tree| work(&mut tree))).ok().flatten()
}

/// Um ponteiro COM que vai para outra thread. A interface de diagnóstico aceita chamada de qualquer uma.
struct Anywhere<T>(T);
unsafe impl<T> Send for Anywhere<T> {}

#[implement(IObjectWithSite)]
struct Entrance;

impl IObjectWithSite_Impl for Entrance_Impl {
    fn SetSite(&self, site: Ref<IUnknown>) -> Result<()> {
        let Some(site) = site.as_ref() else { return Ok(()) };
        if ENTERED.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        listen_to_the_tree(site).inspect_err(|_| ENTERED.store(false, Ordering::SeqCst))
    }

    fn GetSite(&self, _: *const GUID, _: *mut *mut c_void) -> Result<()> {
        Err(E_POINTER.into())
    }
}

fn listen_to_the_tree(site: &IUnknown) -> Result<()> {
    let service: ITree = site.cast()?;
    let diagnostics: IDiagnostics = site.cast()?;
    let callback: ITreeCallback2 = Listener { service: service.clone(), diagnostics }.into();
    let bundle = Anywhere((service, callback));
    // Pedir a árvore daqui mesmo travaria: o Windows chama esta função na thread que vai responder.
    let thread = std::thread::Builder::new().spawn(move || {
        let bundle = bundle;
        let (service, callback) = &bundle.0;
        let listening = unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            service.AdviseVisualTreeChange(callback.as_raw())
        };
        if listening.is_err() {
            ENTERED.store(false, Ordering::SeqCst);
        }
        // O Windows guarda o próprio; os nossos ficam até o Explorer fechar.
        std::mem::forget(bundle);
    });
    thread.map(drop).map_err(|_| E_FAIL.into())
}

#[implement(ITreeCallback2)]
struct Listener {
    service: ITree,
    diagnostics: IDiagnostics,
}

impl ITreeCallback_Impl for Listener_Impl {
    unsafe fn OnVisualTreeChange(&self, relation: Relation, element: Element, change: i32) -> HRESULT {
        safely((), || {
            // Pintar mexe na árvore e pode chamar isto de novo, no meio: o que o Kage pôs não interessa.
            let has_bars = with_tree(|tree| {
                tree.connect(&self.service, &self.diagnostics);
                tree.change(&relation, &element, change);
                tree.has_bars()
            });
            if has_bars == Some(true) && !LISTENING.replace(true) {
                listen();
            }
        });
        S_OK
    }
}

impl ITreeCallback2_Impl for Listener_Impl {
    unsafe fn OnElementStateChanged(&self, _: Handle, _: i32, _: PCWSTR) -> HRESULT {
        S_OK
    }
}

/// Abre a janela de mensagens, na thread da barra.
fn listen() {
    unsafe {
        let name = window_class();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(on_message),
            hInstance: this_module(),
            lpszClassName: PCWSTR(name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let _ = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            &name,
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(this_module()),
            None,
        );
    }
}

unsafe extern "system" fn on_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_COPYDATA => LRESULT(safely(false, || attend(window, lparam)) as isize),
        WM_TIMER => {
            safely((), || check_owner(window));
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// Atende um pedido. Falso se não deu para pintar agora.
fn attend(window: HWND, lparam: LPARAM) -> bool {
    let Some(data) = (unsafe { (lparam.0 as *const COPYDATASTRUCT).as_ref() }) else { return false };
    if data.lpData.is_null() {
        return false;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), data.cbData as usize) };
    let Some(order) = Order::read(data.dwData, bytes) else { return false };
    OWNER.set(order.owner);
    let Some((done, in_use)) = with_tree(|tree| (tree.obey(&order), tree.is_in_use())) else { return false };
    // Só há o que vigiar com alguma barra mudada.
    unsafe {
        if in_use {
            SetTimer(Some(window), WATCH, WATCH_MS, None);
        } else {
            let _ = KillTimer(Some(window), WATCH);
        }
    }
    done
}

/// Se quem pediu fechou, devolve tudo ao Windows.
fn check_owner(window: HWND) {
    let owner = OWNER.get();
    if owner != 0 && unsafe { IsWindow(Some(HWND(owner as *mut c_void))) }.as_bool() {
        return;
    }
    // Com a árvore ocupada, tenta de novo na próxima.
    if with_tree(Tree::restore).is_some() {
        OWNER.set(0);
        let _ = unsafe { KillTimer(Some(window), WATCH) };
    }
}

fn this_module() -> HINSTANCE {
    let mut module = Default::default();
    // Presa na memória: a janela e o aviso da árvore continuam chamando o código daqui.
    let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN;
    let _ = unsafe { GetModuleHandleExW(flags, PCWSTR(this_module as *const u16), &mut module) };
    module.into()
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, wanted: *const GUID, out: *mut *mut c_void) -> Result<()> {
        if !outer.is_none() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let entrance: IUnknown = Entrance.into();
        unsafe { entrance.query(wanted, out) }.ok()
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

/// # Safety
/// Chamada pelo COM, com os ponteiros que ele garante.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn DllGetClassObject(class: *const GUID, wanted: *const GUID, out: *mut *mut c_void) -> HRESULT {
    if class.is_null() || wanted.is_null() || out.is_null() {
        return E_POINTER;
    }
    if unsafe { *class } != CLSID {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    this_module();
    let factory: IUnknown = Factory.into();
    unsafe { factory.query(wanted, out) }
}

/// Nunca sai: ver [`this_module`].
#[unsafe(no_mangle)]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}
