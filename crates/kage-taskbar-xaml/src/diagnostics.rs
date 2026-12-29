//! A interface de diagnóstico XAML do Windows (`xamlOM.h`), a que o Visual Studio usa para mostrar e mudar
//! a árvore de um programa aberto. O crate `windows` não a traz: só o que se usa aqui está declarado, com
//! os outros métodos marcando o lugar na tabela.

use std::ffi::c_void;

use windows_core::{BSTR, HRESULT, IUnknown, IUnknown_Vtbl, PCWSTR, interface};

/// O número de um elemento na árvore.
pub type Handle = u64;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SourceInfo {
    pub file: *const u16,
    pub line: u32,
    pub column: u32,
    pub position: u32,
    pub hash: *const u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Relation {
    pub parent: Handle,
    pub child: Handle,
    pub index: u32,
}

/// Os textos são de quem chama: aqui só se lê.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Element {
    pub handle: Handle,
    pub source: SourceInfo,
    pub kind: *const u16,
    pub name: *const u16,
    pub children: u32,
}

pub const ADDED: i32 = 0;
/// O valor foi posto no próprio elemento, e não veio de um estilo ou modelo.
pub const LOCAL: i32 = 4;

#[repr(C)]
pub struct PropertySource {
    pub handle: Handle,
    pub target: *const u16,
    pub name: *const u16,
    pub origin: i32,
    pub source: SourceInfo,
}

#[repr(C)]
pub struct PropertyValue {
    pub index: u32,
    pub kind: *const u16,
    pub declaring_kind: *const u16,
    pub value_kind: *const u16,
    pub item_kind: *const u16,
    pub value: *const u16,
    pub overridden: i32,
    pub bits: i64,
    pub name: *const u16,
    /// Posição em [`PropertySource`] de onde o valor vem.
    pub chain: u32,
}

/// O valor é o número de outro objeto da árvore.
pub const VALUE_IS_HANDLE: i64 = 0x1;

#[interface("AA7A8931-80E4-4FEC-8F3B-553F87B4966E")]
pub unsafe trait ITreeCallback: IUnknown {
    pub unsafe fn OnVisualTreeChange(&self, relation: Relation, element: Element, change: i32) -> HRESULT;
}

#[interface("BAD9EB88-AE77-4397-B948-5FA2DB0A19EA")]
pub unsafe trait ITreeCallback2: ITreeCallback {
    pub unsafe fn OnElementStateChanged(&self, element: Handle, state: i32, context: PCWSTR) -> HRESULT;
}

#[interface("A593B11A-D17F-48BB-8F66-83910731C8A5")]
pub unsafe trait ITree: IUnknown {
    pub unsafe fn AdviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
    pub unsafe fn UnadviseVisualTreeChange(&self, callback: *mut c_void) -> HRESULT;
    unsafe fn GetEnums(&self, count: *mut u32, enums: *mut *mut c_void) -> HRESULT;
    /// Os dois textos são só lidos.
    pub unsafe fn CreateInstance(&self, kind: *const u16, value: *const u16, handle: *mut Handle) -> HRESULT;
    pub unsafe fn GetPropertyValuesChain(
        &self,
        element: Handle,
        source_count: *mut u32,
        sources: *mut *mut PropertySource,
        value_count: *mut u32,
        values: *mut *mut PropertyValue,
    ) -> HRESULT;
    pub unsafe fn SetProperty(&self, element: Handle, value: Handle, index: u32) -> HRESULT;
    pub unsafe fn ClearProperty(&self, element: Handle, index: u32) -> HRESULT;
}

#[interface("18C9E2B6-3F43-4116-9F2B-FF935D7770D2")]
pub unsafe trait IDiagnostics: IUnknown {
    unsafe fn GetDispatcher(&self, out: *mut *mut c_void) -> HRESULT;
    unsafe fn GetUiLayer(&self, out: *mut *mut c_void) -> HRESULT;
    unsafe fn GetApplication(&self, out: *mut *mut c_void) -> HRESULT;
    pub unsafe fn GetIInspectableFromHandle(&self, handle: Handle, out: *mut *mut c_void) -> HRESULT;
    unsafe fn GetHandleFromIInspectable(&self, object: *mut c_void, out: *mut Handle) -> HRESULT;
    unsafe fn HitTest(&self, area: *const c_void, count: *mut u32, out: *mut *mut Handle) -> HRESULT;
    pub unsafe fn RegisterInstance(&self, object: *mut c_void, out: *mut Handle) -> HRESULT;
}

/// A janela que guarda uma ilha XAML (`windows.ui.xaml.hosting.desktopwindowxamlsource.h`).
#[interface("3CBCF1BF-2F76-4E9C-96AB-E84B37972554")]
pub unsafe trait IIslandNative: IUnknown {
    unsafe fn AttachToWindow(&self, parent: *mut c_void) -> HRESULT;
    pub unsafe fn WindowHandle(&self, out: *mut *mut c_void) -> HRESULT;
}

/// Um texto que o Windows mandou, sem tomar posse dele.
pub unsafe fn text(raw: *const u16) -> String {
    if raw.is_null() { String::new() } else { unsafe { PCWSTR(raw).to_string() }.unwrap_or_default() }
}

/// Toma posse de um texto devolvido, para ele ser liberado.
pub unsafe fn release(raw: *const u16) {
    drop(unsafe { BSTR::from_raw(raw) });
}

/// Um elemento da tela (`windows.ui.xaml.h`).
#[interface("676D0BE9-B65C-41C6-BA40-58CF87F201C1")]
pub unsafe trait IElement: IUnknown {}

/// A parte do elemento que diz em que árvore ele está. Os três primeiros lugares são de todo objeto do
/// Windows Runtime.
#[interface("D531C629-AD2C-5F6B-ADCF-FB87287D18D7")]
pub unsafe trait IElementRoot: IUnknown {
    unsafe fn GetIids(&self, count: *mut u32, ids: *mut *mut c_void) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    unsafe fn ActualOffset(&self, out: *mut c_void) -> HRESULT;
    unsafe fn ActualSize(&self, out: *mut c_void) -> HRESULT;
    pub unsafe fn XamlRoot(&self, out: *mut *mut c_void) -> HRESULT;
}

/// A raiz de uma árvore XAML.
#[interface("34B50756-1696-5B6D-8E9B-C71464CCAD5A")]
pub unsafe trait IRoot: IUnknown {
    unsafe fn GetIids(&self, count: *mut u32, ids: *mut *mut c_void) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    pub unsafe fn Content(&self, out: *mut *mut c_void) -> HRESULT;
}

/// Uma ilha XAML dentro de uma janela comum (`windows.ui.xaml.hosting.h`).
#[interface("D585BFE1-00FF-51BE-BA1D-A1329956EA0A")]
pub unsafe trait IIsland: IUnknown {
    unsafe fn GetIids(&self, count: *mut u32, ids: *mut *mut c_void) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    pub unsafe fn Content(&self, out: *mut *mut c_void) -> HRESULT;
}

/// Liga um elemento XAML aos desenhos por baixo dele.
#[interface("08C92B38-EC99-4C55-BC85-A1C180B27646")]
pub unsafe trait IElementPreview: IUnknown {
    unsafe fn GetIids(&self, count: *mut u32, ids: *mut *mut c_void) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    pub unsafe fn GetElementVisual(&self, element: *mut c_void, out: *mut *mut c_void) -> HRESULT;
    unsafe fn GetElementChildVisual(&self, element: *mut c_void, out: *mut *mut c_void) -> HRESULT;
    /// Nulo tira o que estiver lá.
    pub unsafe fn SetElementChildVisual(&self, element: *mut c_void, visual: *mut c_void) -> HRESULT;
}
