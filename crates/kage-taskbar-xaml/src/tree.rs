//! As barras de tarefas na árvore XAML do Explorer: acha o fundo e a linha de cima de cada uma, troca o
//! pincel e devolve o original. Tudo na thread da barra, a única que pode mexer nos elementos.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::ptr::{null, null_mut};

use windows::Win32::Foundation::{E_POINTER, HWND};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, IsWindow};
use windows_core::{BSTR, HRESULT, IUnknown, Interface, Result};

use crate::blur;
use crate::diagnostics::*;
use crate::order::{ACRYLIC, BLUR, NORMAL, OPAQUE, Order};

const FRAME: &str = "Taskbar.TaskbarFrame";
const ISLAND: &str = "Windows.UI.Xaml.Hosting.DesktopWindowXamlSource";
const FILL: &str = "BackgroundFill";
const LINE: &str = "BackgroundStroke";

/// Fundos que saíram da árvore pintados e ainda podem voltar. Passando disto, a lista recomeça.
const MAX_ASLEEP: usize = 32;
/// O mesmo para os que esperam a moldura: há outras telas no Explorer com nomes iguais.
const MAX_WAITING: usize = 64;

/// O objeto por trás de um número da árvore.
unsafe fn object(diagnostics: &IDiagnostics, handle: Handle) -> Result<IUnknown> {
    let mut raw = null_mut();
    unsafe {
        diagnostics.GetIInspectableFromHandle(handle, &mut raw).ok()?;
        owned(raw)
    }
}

/// Toma posse de um objeto que o Windows devolveu. Dois são o mesmo quando o `IUnknown` deles é o mesmo.
unsafe fn owned(raw: *mut c_void) -> Result<IUnknown> {
    // Pode vir sucesso com ponteiro nulo.
    if raw.is_null() { Err(E_POINTER.into()) } else { unsafe { IUnknown::from_raw(raw) }.cast() }
}

struct Property {
    name: String,
    index: u32,
    /// O objeto que está nela.
    handle: Option<Handle>,
    /// Posto no próprio elemento, e não por um estilo ou modelo.
    is_local: bool,
}

/// Um elemento que o Kage pinta.
struct Part {
    element: Handle,
    property: u32,
    /// O pincel de fábrica, para devolver. Fica o objeto, e não o número dele: trocado, ninguém mais o
    /// segurava e o número deixava de valer. Sem ele, limpar a propriedade basta.
    original: Option<IUnknown>,
    /// O pincel do Kage que está nele. Também é o objeto: o número muda quando o elemento sai e volta.
    ours: Option<IUnknown>,
    /// Tem o desenho de [`blur`] por cima.
    blurred: bool,
    /// Acabou de entrar e ainda não se sabe em que barra: o pedido guardado dela falta aplicar.
    is_new: bool,
}

/// O que pôr num elemento.
#[derive(Clone, Copy)]
enum Paint {
    /// O que o Windows tinha posto.
    Original,
    Brush(Handle),
    /// Desfoque com a cor (`0xAARRGGBB`) por cima.
    Blur { radius: u32, argb: u32 },
}

#[derive(Default)]
pub struct Tree {
    service: Option<ITree>,
    diagnostics: Option<IDiagnostics>,
    /// Pai de cada elemento.
    parents: HashMap<Handle, Handle>,
    frames: HashSet<Handle>,
    /// As ilhas XAML. A janela de cada uma é perguntada na hora do uso: a ilha aparece na árvore antes de
    /// ganhar janela.
    islands: HashSet<Handle>,
    fills: Vec<Part>,
    lines: Vec<Part>,
    asleep: Vec<Part>,
    /// Retângulos com o nome certo que ainda não chegaram a uma moldura (é um fundo?). Na árvore que já
    /// existia, o Windows conta de cima para baixo; no que nasce depois, os filhos vêm antes dos pais.
    waiting: Vec<(Handle, bool)>,
    /// O último pedido de cada barra, para um fundo que nascer depois.
    orders: HashMap<isize, Order>,
}

impl Tree {
    pub fn connect(&mut self, service: &ITree, diagnostics: &IDiagnostics) {
        if self.service.is_none() {
            self.service = Some(service.clone());
            self.diagnostics = Some(diagnostics.clone());
        }
    }

    pub fn has_bars(&self) -> bool {
        !self.fills.is_empty()
    }

    /// Alguma barra está diferente de como o Windows desenha.
    pub fn is_in_use(&self) -> bool {
        self.orders.values().any(|order| !order.is_plain())
    }

    /// Um elemento entrou ou saiu da árvore.
    pub fn change(&mut self, relation: &Relation, element: &Element, change: i32) {
        if change != ADDED {
            self.forget(element.handle);
            return;
        }
        if relation.parent != 0 {
            self.parents.insert(element.handle, relation.parent);
        }
        let kind = unsafe { text(element.kind) };
        let name = unsafe { text(element.name) };
        // No simulador do projeto, a moldura é um Grid com este nome.
        let is_frame = kind == FRAME || (cfg!(feature = "simulator") && name == "TaskbarFrame");
        if kind == ISLAND {
            self.islands.insert(element.handle);
        } else if is_frame {
            self.frames.insert(element.handle);
        } else if name == FILL || name == LINE {
            let is_known = self.fills.iter().chain(&self.lines).any(|p| p.element == element.handle);
            if !is_known && !self.waiting.iter().any(|(e, _)| *e == element.handle) {
                if self.waiting.len() >= MAX_WAITING {
                    self.waiting.remove(0);
                }
                self.waiting.push((element.handle, name == FILL));
            }
        }
        self.settle();
    }

    /// Recebe os que chegaram a uma moldura e pinta os que chegaram a uma barra.
    fn settle(&mut self) {
        for (element, is_fill) in std::mem::take(&mut self.waiting) {
            if !self.is_under_a_frame(element) {
                self.waiting.push((element, is_fill));
                continue;
            }
            let known = self.asleep.iter().position(|p| p.element == element).map(|n| self.asleep.swap_remove(n));
            let Ok(part) = known.map_or_else(|| self.examine(element), Ok) else { continue };
            let part = Part { is_new: true, ..part };
            if is_fill { self.fills.push(part) } else { self.lines.push(part) }
        }
        // A barra foi refeita (outro monitor, o Explorer mudou de tamanho): continua como estava pedida.
        let mut again = Vec::new();
        for n in 0..self.fills.len() + self.lines.len() {
            let part = self.fills.iter().chain(&self.lines).nth(n).filter(|p| p.is_new).map(|p| p.element);
            let Some(island) = part.and_then(|element| self.island_above(element)) else { continue };
            if let Some(part) = self.fills.iter_mut().chain(&mut self.lines).nth(n) {
                part.is_new = false;
            }
            let bar = self.island_window(island).ok();
            again.extend(bar.and_then(|bar| self.orders.get(&bar).copied()).filter(|order| !again.contains(order)));
        }
        for order in again {
            self.obey(&order);
        }
    }

    fn forget(&mut self, element: Handle) {
        self.parents.remove(&element);
        self.islands.remove(&element);
        self.frames.remove(&element);
        self.waiting.retain(|(e, _)| *e != element);
        for parts in [&mut self.fills, &mut self.lines] {
            if let Some(n) = parts.iter().position(|p| p.element == element) {
                let part = parts.swap_remove(n);
                // Se ele voltar, o que está nele é nosso, e não o de fábrica.
                if part.ours.is_some() {
                    if self.asleep.len() >= MAX_ASLEEP {
                        self.asleep.clear();
                    }
                    self.asleep.push(part);
                }
            }
        }
    }

    fn ancestors(&self, element: Handle) -> impl Iterator<Item = Handle> + '_ {
        std::iter::successors(self.parents.get(&element).copied(), |e| self.parents.get(e).copied()).take(64)
    }

    fn is_under_a_frame(&self, element: Handle) -> bool {
        self.ancestors(element).any(|e| self.frames.contains(&e))
    }

    fn island_above(&self, element: Handle) -> Option<Handle> {
        self.ancestors(element).find(|e| self.islands.contains(e))
    }

    /// A barra de tarefas (`Shell_TrayWnd` ou a de outro monitor) a que o elemento pertence.
    fn window_of(&self, element: Handle) -> Option<isize> {
        let island = self.island_above(element);
        let island = island.or_else(|| self.island_with(element));
        // Com uma ilha só, não há dúvida de qual é.
        let island = island.or_else(|| (self.islands.len() == 1).then(|| self.islands.iter().next().copied()).flatten());
        self.island_window(island?).ok().filter(|window| *window != 0)
    }

    /// A ilha que mostra este elemento, pelo conteúdo: o Windows nem sempre diz de quem o topo é filho.
    fn island_with(&self, element: Handle) -> Option<Handle> {
        let diagnostics = self.diagnostics.as_ref()?;
        let content_of = |raw: &mut dyn FnMut(*mut *mut c_void) -> HRESULT| unsafe {
            let mut out = null_mut();
            raw(&mut out).ok()?;
            owned(out)
        };
        let mine = unsafe {
            let element: IElementRoot = object(diagnostics, element).ok()?.cast().ok()?;
            let mut root = null_mut();
            element.XamlRoot(&mut root).ok().ok()?;
            let root: IRoot = owned(root).ok()?.cast().ok()?;
            content_of(&mut |out| root.Content(out)).ok()?
        };
        self.islands.iter().copied().find(|&island| {
            let content = unsafe { object(diagnostics, island) }.and_then(|i| i.cast::<IIsland>());
            content.and_then(|i| content_of(&mut |out| unsafe { i.Content(out) })).is_ok_and(|content| content == mine)
        })
    }

    fn island_window(&self, element: Handle) -> Result<isize> {
        let diagnostics = self.diagnostics.as_ref().ok_or(windows_core::Error::empty())?;
        unsafe {
            let island: IIslandNative = object(diagnostics, element)?.cast()?;
            let mut window = null_mut();
            island.WindowHandle(&mut window).ok()?;
            Ok(GetAncestor(HWND(window), GA_ROOT).0 as isize)
        }
    }

    /// As propriedades de um elemento, sem as que outra de cima já encobre.
    fn properties(&self, element: Handle) -> Result<Vec<Property>> {
        let service = self.service.as_ref().ok_or(windows_core::Error::empty())?;
        let (mut source_count, mut value_count) = (0u32, 0u32);
        let (mut sources, mut values) = (null_mut::<PropertySource>(), null_mut::<PropertyValue>());
        let mut found = Vec::new();
        unsafe {
            service.GetPropertyValuesChain(element, &mut source_count, &mut sources, &mut value_count, &mut values).ok()?;
            for n in 0..value_count as usize {
                let value = &*values.add(n);
                if value.overridden == 0 {
                    let handle = (value.bits & VALUE_IS_HANDLE != 0).then(|| text(value.value).parse().ok()).flatten();
                    // De onde o valor vem: a posição em `sources`.
                    let is_local = value.chain < source_count && (*sources.add(value.chain as usize)).origin == LOCAL;
                    found.push(Property { name: text(value.name), index: value.index, handle, is_local });
                }
                for raw in [value.kind, value.declaring_kind, value.value_kind, value.item_kind, value.value, value.name] {
                    release(raw);
                }
            }
            for n in 0..source_count as usize {
                let source = &*sources.add(n);
                for raw in [source.target, source.name, source.source.file, source.source.hash] {
                    release(raw);
                }
            }
            CoTaskMemFree(Some(values.cast()));
            CoTaskMemFree(Some(sources.cast()));
        }
        Ok(found)
    }

    fn fill_of(&self, element: Handle) -> Result<Property> {
        self.properties(element)?.into_iter().find(|p| p.name == "Fill").ok_or(windows_core::Error::empty())
    }

    /// Acha a propriedade `Fill` do retângulo e o pincel que está nela.
    fn examine(&self, element: Handle) -> Result<Part> {
        let fill = self.fill_of(element)?;
        Ok(Part { element, property: fill.index, original: self.brush_in(&fill).filter(|_| fill.is_local), ours: None, blurred: false, is_new: false })
    }

    fn brush_in(&self, fill: &Property) -> Option<IUnknown> {
        unsafe { object(self.diagnostics.as_ref()?, fill.handle?) }.ok()
    }

    /// O Explorer pode ter trocado o pincel (outro tema, outra cor): o novo é que passa a ser o de fábrica.
    fn review(&self, part: &mut Part) {
        let Ok(fill) = self.fill_of(part.element) else { return };
        let now = self.brush_in(&fill);
        if part.ours.is_none() || now != part.ours {
            // O que vem de um estilo volta sozinho ao limpar a propriedade.
            part.original = now.filter(|_| fill.is_local);
            part.ours = None;
        }
    }

    /// Pinta a barra do pedido. Falso se ela ainda não apareceu na árvore, ou se o Windows recusou.
    pub fn obey(&mut self, order: &Order) -> bool {
        self.orders.retain(|bar, _| unsafe { IsWindow(Some(HWND(*bar as *mut c_void))) }.as_bool());
        self.orders.insert(order.bar, *order);
        let (mut found, mut worked) = (false, true);
        self.each_part(|tree, part, is_fill| {
            if tree.window_of(part.element) != Some(order.bar) {
                return;
            }
            tree.review(part);
            found |= is_fill;
            worked &= match tree.wanted(order, part, is_fill) {
                Some(paint) => tree.paint(part, paint),
                None => false,
            };
        });
        if found {
            crate::window::keep_clean(order.bar, order.style != NORMAL);
        }
        found && worked
    }

    /// Tudo como o Windows desenha.
    pub fn restore(&mut self) {
        for (bar, _) in std::mem::take(&mut self.orders) {
            crate::window::keep_clean(bar, false);
        }
        self.each_part(|tree, part, _| {
            tree.review(part);
            tree.paint(part, Paint::Original);
        });
    }

    /// Passa por todos os fundos e linhas.
    fn each_part(&mut self, mut work: impl FnMut(&Self, &mut Part, bool)) {
        let (mut fills, mut lines) = (std::mem::take(&mut self.fills), std::mem::take(&mut self.lines));
        for part in &mut fills {
            work(self, part, true);
        }
        for part in &mut lines {
            work(self, part, false);
        }
        (self.fills, self.lines) = (fills, lines);
    }

    /// O que o pedido quer neste elemento. `None` se o Windows não fez o pincel.
    fn wanted(&self, order: &Order, part: &mut Part, is_fill: bool) -> Option<Paint> {
        if !is_fill {
            return if order.line != 0 { Some(Paint::Original) } else { self.solid(0).map(Paint::Brush) };
        }
        let alpha = order.color & 0xFF;
        let rgb = order.color >> 8;
        match order.style {
            NORMAL => Some(Paint::Original),
            OPAQUE => self.solid(0xFF00_0000 | rgb).map(Paint::Brush),
            BLUR => Some(Paint::Blur { radius: order.blur, argb: alpha << 24 | rgb }),
            ACRYLIC => self.acrylic(part, rgb, alpha, true).map(Paint::Brush),
            _ => self.solid(alpha << 24 | rgb).map(Paint::Brush),
        }
    }

    fn paint(&self, part: &mut Part, paint: Paint) -> bool {
        match paint {
            Paint::Blur { radius, argb } => {
                if self.blur(part, radius, argb) {
                    return true;
                }
                // Sem o desenho próprio, o acrílico sem textura é o mais parecido.
                let brush = self.acrylic(part, argb & 0xFF_FFFF, argb >> 24, false);
                self.unblur(part);
                brush.is_some_and(|brush| self.set(part, brush))
            }
            Paint::Brush(brush) => {
                self.unblur(part);
                self.set(part, brush)
            }
            Paint::Original => {
                self.unblur(part);
                self.give_back(part)
            }
        }
    }

    fn set(&self, part: &mut Part, brush: Handle) -> bool {
        let (Some(service), Some(diagnostics)) = (&self.service, &self.diagnostics) else { return false };
        let Ok(object) = (unsafe { object(diagnostics, brush) }) else { return false };
        let done = unsafe { service.SetProperty(part.element, brush, part.property) }.is_ok();
        if done {
            part.ours = Some(object);
        }
        done
    }

    fn give_back(&self, part: &mut Part) -> bool {
        let Some(service) = &self.service else { return false };
        if part.ours.is_none() {
            return true;
        }
        let back = part.original.as_ref().and_then(|brush| self.register(brush));
        let back = back.map(|brush| unsafe { service.SetProperty(part.element, brush, part.property) });
        let done = back.is_some_and(HRESULT::is_ok) || unsafe { service.ClearProperty(part.element, part.property) }.is_ok();
        if done {
            part.ours = None;
        }
        done
    }

    /// O fundo fica transparente e o desfoque vai num desenho por cima dele.
    fn blur(&self, part: &mut Part, radius: u32, argb: u32) -> bool {
        let Some(clear) = self.solid(0) else { return false };
        let element = self.diagnostics.as_ref().and_then(|d| unsafe { object(d, part.element) }.ok());
        if !element.is_some_and(|element| blur::put(&element, radius, argb).is_ok()) {
            return false;
        }
        part.blurred = true;
        self.set(part, clear)
    }

    fn unblur(&self, part: &mut Part) {
        if part.blurred {
            let element = self.diagnostics.as_ref().and_then(|d| unsafe { object(d, part.element) }.ok());
            part.blurred = !element.is_some_and(|element| blur::take(&element).is_ok());
        }
    }

    fn register(&self, brush: &IUnknown) -> Option<Handle> {
        let mut handle = 0;
        unsafe { self.diagnostics.as_ref()?.RegisterInstance(brush.as_raw(), &mut handle) }.is_ok().then_some(handle)
    }

    fn create(&self, kind: &str, value: &str) -> Option<Handle> {
        let service = self.service.as_ref()?;
        let (kind, value) = (BSTR::from(kind), BSTR::from(value));
        // Sem valor, o Windows quer ponteiro nulo; o texto vazio ele recusa.
        let value = if value.is_empty() { null() } else { value.as_ptr() };
        let mut made = 0;
        unsafe { service.CreateInstance(kind.as_ptr(), value, &mut made) }.is_ok().then_some(made)
    }

    /// `argb`: opacidade no byte de cima.
    fn solid(&self, argb: u32) -> Option<Handle> {
        self.create("Windows.UI.Xaml.Media.SolidColorBrush", &format!("#{argb:08X}"))
    }

    /// O acrílico do Windows. Sem a luminosidade, sobra só o desfoque. A origem é o que está atrás do
    /// elemento: a outra, a da janela inteira, vira cor lisa sempre que a janela perde o foco.
    fn acrylic(&self, part: &mut Part, rgb: u32, alpha: u32, textured: bool) -> Option<Handle> {
        // O Windows só conta as propriedades do acrílico depois que um já esteve num elemento: no primeiro
        // do processo, põe e começa de novo.
        let (brush, known) = (0..3).find_map(|_| {
            let brush = self.create("Windows.UI.Xaml.Media.AcrylicBrush", "")?;
            let known = self.properties(brush).ok()?;
            if known.iter().any(|p| p.name == "TintColor") {
                return Some((brush, known));
            }
            self.set(part, brush);
            None
        })?;
        let opacity = f64::from(alpha) / 255.0;
        let light = if textured { "" } else { "0" };
        let wanted = [
            ("BackgroundSource", "Windows.UI.Xaml.Media.AcrylicBackgroundSource", "Backdrop".to_string()),
            ("TintColor", "Windows.UI.Color", format!("#FF{rgb:06X}")),
            ("TintOpacity", "Double", opacity.to_string()),
            ("TintLuminosityOpacity", "Double", light.to_string()),
            ("FallbackColor", "Windows.UI.Color", format!("#{alpha:02X}{rgb:06X}")),
        ];
        for (name, kind, value) in wanted.iter().filter(|(_, _, value)| !value.is_empty()) {
            let property = known.iter().find(|p| p.name == *name);
            if let (Some(property), Some(value)) = (property, self.create(kind, value)) {
                let _ = unsafe { self.service.as_ref()?.SetProperty(brush, value, property.index) };
            }
        }
        Some(brush)
    }
}
