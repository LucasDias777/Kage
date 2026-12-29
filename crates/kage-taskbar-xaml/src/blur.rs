//! O desfoque com raio à escolha. O acrílico do Windows tem raio fixo e textura; aqui um desenho próprio,
//! filho do fundo da barra, desfoca o que está atrás e põe a cor por cima.

use std::ptr::null_mut;

use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl};
use windows::UI::Color;
use windows::UI::Composition::{CompositionEffectSourceParameter, SpriteVisual, Visual};
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL};
use windows::Win32::System::WinRT::Graphics::Direct2D::{
    GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl,
};
use windows::Win32::System::WinRT::RoGetActivationFactory;
use windows_core::{GUID, HSTRING, IUnknown, Interface, PCWSTR, Result, implement};
use windows_numerics::Vector2;

use crate::diagnostics::{IElement, IElementPreview};

/// O desfoque gaussiano do Direct2D (`CLSID_D2D1GaussianBlur`).
const GAUSSIAN: GUID = GUID::from_u128(0x1feb6d69_2fe6_4ac9_8c58_1d7f93e7a6a5);
/// O Direct2D pede o desvio padrão; o raio que se vê é umas três vezes isso.
const RADIUS_TO_DEVIATION: f32 = 3.0;
const BALANCED: u32 = 1;
/// Na borda repete o último ponto, em vez de escurecer.
const HARD_BORDER: u32 = 1;

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Gaussian {
    radius: f32,
    source: IGraphicsEffectSource,
}

impl IGraphicsEffect_Impl for Gaussian_Impl {
    fn Name(&self) -> Result<HSTRING> {
        Ok(HSTRING::from("Desfoque"))
    }

    fn SetName(&self, _: &HSTRING) -> Result<()> {
        Ok(())
    }
}

impl IGraphicsEffectSource_Impl for Gaussian_Impl {}

impl IGraphicsEffectD2D1Interop_Impl for Gaussian_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        Ok(GAUSSIAN)
    }

    fn GetNamedPropertyMapping(&self, _: &PCWSTR, _: *mut u32, _: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        // Só serve para animar uma propriedade pelo nome.
        Err(E_NOTIMPL.into())
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        Ok(3)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        match index {
            0 => PropertyValue::CreateSingle(self.radius / RADIUS_TO_DEVIATION)?.cast(),
            1 => PropertyValue::CreateUInt32(BALANCED)?.cast(),
            2 => PropertyValue::CreateUInt32(HARD_BORDER)?.cast(),
            _ => Err(E_INVALIDARG.into()),
        }
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        if index == 0 { Ok(self.source.clone()) } else { Err(E_INVALIDARG.into()) }
    }

    fn GetSourceCount(&self) -> Result<u32> {
        Ok(1)
    }
}

/// Um desenho do tamanho do elemento em que ele for posto.
fn whole(visual: &SpriteVisual) -> Result<()> {
    visual.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })
}

fn preview() -> Result<IElementPreview> {
    unsafe { RoGetActivationFactory(&HSTRING::from("Windows.UI.Xaml.Hosting.ElementCompositionPreview")) }
}

/// Desfoca o que está atrás do elemento. `argb`: a cor por cima, com a opacidade no byte de cima.
pub fn put(element: &IUnknown, radius: u32, argb: u32) -> Result<()> {
    let element: IElement = element.cast()?;
    let preview = preview()?;
    let compositor = unsafe {
        let mut own = null_mut();
        preview.GetElementVisual(element.as_raw(), &mut own).ok()?;
        Visual::from_raw(own).Compositor()?
    };
    let behind = HSTRING::from("fundo");
    let source: IGraphicsEffectSource = CompositionEffectSourceParameter::Create(&behind)?.cast()?;
    let effect: IGraphicsEffect = Gaussian { radius: radius as f32, source }.into();
    let brush = compositor.CreateEffectFactory(&effect)?.CreateBrush()?;
    brush.SetSourceParameter(&behind, &compositor.CreateBackdropBrush()?)?;
    let blurred = compositor.CreateSpriteVisual()?;
    whole(&blurred)?;
    blurred.SetBrush(&brush)?;
    let [a, r, g, b] = argb.to_be_bytes();
    let tint = compositor.CreateSpriteVisual()?;
    whole(&tint)?;
    tint.SetBrush(&compositor.CreateColorBrushWithColor(Color { A: a, R: r, G: g, B: b })?)?;
    blurred.Children()?.InsertAtTop(&tint)?;
    unsafe { preview.SetElementChildVisual(element.as_raw(), blurred.cast::<Visual>()?.as_raw()).ok() }
}

/// Tira o que [`put`] pôs.
pub fn take(element: &IUnknown) -> Result<()> {
    let element: IElement = element.cast()?;
    unsafe { preview()?.SetElementChildVisual(element.as_raw(), null_mut()).ok() }
}
