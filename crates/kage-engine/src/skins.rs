//! Skins do Rainmeter no motor: mede e desenha o `Frame` do kage-skins com DirectWrite e Direct2D.
//!
//! Cada skin vira uma imagem com fundo transparente, refeita só quando o que ela mostra muda
//! (no relógio, uma vez por minuto), e vai para a janela dela (ver `skinhost`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kage_skins::{
    Align, BackgroundFit, BackgroundImage, Clip, Color, DateTime, Effect, Frame, ImageItem, Item, PathItem, Seg, ShapeKind,
    Skin, SystemProbe, TextMeasurer, TextStyle,
};
use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_FILL_MODE_WINDING, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_BITMAP_OPTIONS_GDI_COMPATIBLE,
    D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_BRUSH_PROPERTIES1, D2D1_BITMAP_PROPERTIES1, D2D1_BRUSH_PROPERTIES, D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_ROUND,
    D2D1_DASH_STYLE_SOLID, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_LINE_JOIN_MITER, D2D1_LINE_JOIN_ROUND,
    D2D1_MAP_OPTIONS_READ, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES, ID2D1Factory, ID2D1PathGeometry,
    D2D1_TEXT_ANTIALIAS_MODE_ALIASED, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1Bitmap1, ID2D1Image,
    ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_FAR,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, DWriteCreateFactory,
    IDWriteFactory5, IDWriteFontCollection, IDWriteFontCollection1, IDWriteTextFormat,
    IDWriteTextLayout, IDWriteTextLayout1,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA, IWICBitmapFrameEncode,
    WICBitmapEncoderNoCache, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::IPropertyBag2;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows_core::{BOOL, HSTRING, Interface, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::gpu::Gpu;
use crate::image::StillImage;

/// DirectWrite com as fontes de cada skin (`@Resources\Fonts`) carregadas sem instalar no Windows.
pub struct TextEngine {
    factory: IDWriteFactory5,
    collections: RefCell<HashMap<PathBuf, Option<IDWriteFontCollection1>>>,
}

impl TextEngine {
    pub fn new() -> Result<Self> {
        Ok(Self { factory: unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? }, collections: RefCell::default() })
    }

    fn collection(&self, dir: &Path) -> Option<IDWriteFontCollection1> {
        if let Some(cached) = self.collections.borrow().get(dir) {
            return cached.clone();
        }
        let loaded = self.load_collection(dir).ok().flatten();
        self.collections.borrow_mut().insert(dir.to_path_buf(), loaded.clone());
        loaded
    }

    fn load_collection(&self, dir: &Path) -> Result<Option<IDWriteFontCollection1>> {
        let Ok(entries) = std::fs::read_dir(dir) else { return Ok(None) };
        unsafe {
            let builder = self.factory.CreateFontSetBuilder()?;
            let mut any = false;
            for path in entries.flatten().map(|e| e.path()) {
                let is_font = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc"));
                if is_font {
                    let file = self.factory.CreateFontFileReference(&HSTRING::from(path.as_os_str()), None)?;
                    builder.AddFontFile(&file)?;
                    any = true;
                }
            }
            if !any {
                return Ok(None);
            }
            let set = builder.CreateFontSet()?;
            Ok(Some(self.factory.CreateFontCollectionFromFontSet(&set)?))
        }
    }

    fn format(&self, style: &TextStyle) -> Result<IDWriteTextFormat> {
        let family = HSTRING::from(style.face.as_str());
        // Fonte da skin, se ela tiver; senão, as fontes instaladas no Windows.
        let private = style
            .fonts_dir
            .as_deref()
            .and_then(|d| self.collection(d))
            .filter(|c| has_family(c, &family));
        let weight = if style.bold { DWRITE_FONT_WEIGHT_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
        let slant = if style.italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL };
        unsafe {
            let collection: Option<IDWriteFontCollection> = private.map(|c| c.cast()).transpose()?;
            self.factory.CreateTextFormat(
                &family,
                collection.as_ref(),
                weight,
                slant,
                DWRITE_FONT_STRETCH_NORMAL,
                style.size_px.max(1.0),
                w!("pt-br"),
            )
        }
    }

    /// Layout do texto como o Rainmeter 4.5 monta (TextFormatD2D.cpp). Com `AccurateText=0`
    /// entra o espaçamento da imitação do GDI; na medição ele vem depois e vence o
    /// InlineSetting, no desenho é o contrário.
    fn layout(&self, text: &str, style: &TextStyle, measuring: bool, max: (f32, f32)) -> Result<IDWriteTextLayout> {
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let format = self.format(style)?;
        unsafe {
            let layout = self.factory.CreateTextLayout(&utf16, &format, max.0.max(1.0), max.1.max(1.0))?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let layout1: IDWriteTextLayout1 = layout.cast()?;
            let all = DWRITE_TEXT_RANGE { startPosition: 0, length: utf16.len() as u32 };
            if style.gdi_emulation {
                let em = style.size_px / 6.0 / 24.0;
                layout1.SetCharacterSpacing(em, em, 0.0, all)?;
            }
            if let Some((leading, trailing, minimum)) = style.spacing
                && !(measuring && style.gdi_emulation)
            {
                layout1.SetCharacterSpacing(leading, trailing, minimum, all)?;
            }
            Ok(layout)
        }
    }

    /// Reticências no que não cabe, com ou sem quebra de linha.
    fn clip(&self, layout: &IDWriteTextLayout, clip: Clip) -> Result<()> {
        if clip == Clip::None {
            return Ok(());
        }
        let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() };
        unsafe {
            if clip == Clip::Wrap {
                layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            }
            let sign = self.factory.CreateEllipsisTrimmingSign(&layout.cast::<IDWriteTextFormat>()?)?;
            layout.SetTrimming(&trimming, &sign)
        }
    }
}

/// Deslocamento horizontal do desenho na imitação do GDI (Canvas.cpp): à esquerda entra
/// tamanho/6, à direita sai tamanho/6, centralizado fica onde está.
fn gdi_offset(style: &TextStyle, align: Align) -> f32 {
    if !style.gdi_emulation {
        return 0.0;
    }
    match align {
        Align::Start => style.size_px / 6.0,
        Align::End => -style.size_px / 6.0,
        Align::Center => 0.0,
    }
}

fn has_family(collection: &IDWriteFontCollection1, family: &HSTRING) -> bool {
    let (mut index, mut exists) = (0u32, BOOL(0));
    unsafe { collection.FindFamilyName(family, &mut index, &mut exists).is_ok() && exists.as_bool() }
}

/// Largura do medidor como o Rainmeter calcula: `width` (sem o espaço do fim); com
/// `AccurateText=1` arredonda para cima, na imitação do GDI soma tamanho/6 de cada lado.
fn meter_size(layout: &IDWriteTextLayout, style: &TextStyle) -> (f32, f32) {
    let mut m = DWRITE_TEXT_METRICS::default();
    if unsafe { layout.GetMetrics(&mut m) }.is_err() {
        return (0.0, 0.0);
    }
    let width = if style.gdi_emulation { m.width + 2.0 * style.size_px / 6.0 } else { m.width.ceil() };
    (width, m.height)
}

/// O que o kage-skins precisa para posicionar texto e imagem.
pub struct Measurer<'a> {
    pub text: &'a TextEngine,
    pub gpu: &'a Gpu,
}

impl TextMeasurer for Measurer<'_> {
    fn measure_text(&self, text: &str, style: &TextStyle) -> (f32, f32) {
        self.text
            .layout(text, style, true, (100_000.0, 100_000.0))
            .map(|l| meter_size(&l, style))
            .unwrap_or((0.0, 0.0))
    }

    fn image_size(&self, path: &Path) -> Option<(f32, f32)> {
        unsafe {
            let decoder = self
                .gpu
                .wic
                .CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
                .ok()?;
            let (mut w, mut h) = (0u32, 0u32);
            decoder.GetFrame(0).ok()?.GetSize(&mut w, &mut h).ok()?;
            Some((w as f32, h as f32))
        }
    }
}

/// Imagens das skins já na GPU, por arquivo.
#[derive(Default)]
pub struct ImageCache {
    bitmaps: HashMap<PathBuf, Option<ID2D1Bitmap1>>,
}

/// Passou disto, a memória começa de novo: cada música nova traz uma capa.
const MAX_BITMAPS: usize = 48;

impl ImageCache {
    fn get(&mut self, gpu: &Gpu, path: &Path) -> Option<ID2D1Bitmap1> {
        if self.bitmaps.len() >= MAX_BITMAPS && !self.bitmaps.contains_key(path) {
            self.bitmaps.clear();
        }
        self.bitmaps
            .entry(path.to_path_buf())
            .or_insert_with(|| StillImage::open(gpu, path).ok().map(|i| i.bitmap))
            .clone()
    }
}

fn color_f(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.r as f32 / 255.0, g: c.g as f32 / 255.0, b: c.b as f32 / 255.0, a: c.a as f32 / 255.0 }
}

fn bitmap_props(options: windows::Win32::Graphics::Direct2D::D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: 96.0,
        dpiY: 96.0,
        bitmapOptions: options,
        ..Default::default()
    }
}

/// Imagem do tamanho da janela da skin, que o GDI também lê (para o `UpdateLayeredWindow`).
pub fn layered_bitmap(gpu: &Gpu, width: u32, height: u32) -> Result<ID2D1Bitmap1> {
    let size = D2D_SIZE_U { width: width.max(1), height: height.max(1) };
    let options = D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_GDI_COMPATIBLE;
    unsafe { gpu.d2d.CreateBitmap(size, None, 0, &bitmap_props(options)) }
}

/// Desenha o frame com fundo transparente e, antes de fechar o desenho, chama `present` (que
/// pega o DC da imagem e atualiza a janela da skin).
pub fn render_layered(
    text: &TextEngine,
    gpu: &Gpu,
    target: &ID2D1Bitmap1,
    frame: &Frame,
    images: &mut ImageCache,
    scale: f32,
    present: &dyn Fn() -> Result<()>,
) -> Result<()> {
    paint(text, gpu, target, frame, images, (0.0, 0.0), scale, Some(present))
}

/// Contorno do Direct2D a partir do que a skin pediu, deslocado para o lugar dela.
fn geometry(factory: &ID2D1Factory, segs: &[Seg], origin: (f32, f32)) -> Result<ID2D1PathGeometry> {
    let at = |x: f32, y: f32| Vector2 { X: origin.0 + x, Y: origin.1 + y };
    unsafe {
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.SetFillMode(D2D1_FILL_MODE_WINDING);
        // Depois de fechar um contorno, o próximo pode começar sem dizer onde: no mesmo ponto.
        let (mut open, mut start) = (false, at(0.0, 0.0));
        for seg in segs {
            if let Seg::Move(x, y) = *seg {
                if open {
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
                start = at(x, y);
                sink.BeginFigure(start, D2D1_FIGURE_BEGIN_FILLED);
                open = true;
                continue;
            }
            if !open {
                sink.BeginFigure(start, D2D1_FIGURE_BEGIN_FILLED);
                open = true;
            }
            match *seg {
                Seg::Line(x, y) => sink.AddLine(at(x, y)),
                Seg::Cubic([x1, y1, x2, y2, x, y]) => {
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: at(x1, y1), point2: at(x2, y2), point3: at(x, y) });
                }
                Seg::Close => {
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    open = false;
                }
                Seg::Move(..) => {}
            }
        }
        if open {
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
        }
        sink.Close()?;
        Ok(path)
    }
}

/// Pontas e quinas redondas ou retas.
fn stroke_style(factory: &ID2D1Factory, round: bool) -> Result<ID2D1StrokeStyle> {
    let (cap, join) = if round { (D2D1_CAP_STYLE_ROUND, D2D1_LINE_JOIN_ROUND) } else { (D2D1_CAP_STYLE_FLAT, D2D1_LINE_JOIN_MITER) };
    let style = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: cap,
        endCap: cap,
        dashCap: cap,
        lineJoin: join,
        miterLimit: 10.0,
        dashStyle: D2D1_DASH_STYLE_SOLID,
        dashOffset: 0.0,
    };
    unsafe { factory.CreateStrokeStyle(&style, None) }
}

fn draw_path(gpu: &Gpu, p: &PathItem, origin: (f32, f32)) -> Result<()> {
    let dc = &gpu.d2d;
    unsafe {
        let factory = dc.GetFactory()?;
        let shape = geometry(&factory, &p.segs, origin)?;
        if let Some(fill) = p.fill.filter(|c| c.a > 0) {
            dc.FillGeometry(&shape, &dc.CreateSolidColorBrush(&color_f(fill), None)?, None);
        }
        if let Some((color, width)) = p.stroke {
            dc.DrawGeometry(&shape, &dc.CreateSolidColorBrush(&color_f(color), None)?, width, &stroke_style(&factory, p.round)?);
        }
    }
    Ok(())
}

/// Imagem com cantos arredondados (a capa do disco), cobrindo o retângulo inteiro se a skin pedir.
fn draw_rounded(gpu: &Gpu, bitmap: &ID2D1Bitmap1, img: &ImageItem, origin: (f32, f32)) -> Result<()> {
    let dc = &gpu.d2d;
    let size = unsafe { bitmap.GetSize() };
    let (sx, sy) = (img.w / size.width.max(1.0), img.h / size.height.max(1.0));
    let (sx, sy) = if img.cover { (sx.max(sy), sx.max(sy)) } else { (sx, sy) };
    let (left, top) = (origin.0 + img.x, origin.1 + img.y);
    let place = Matrix3x2 {
        M11: sx,
        M12: 0.0,
        M21: 0.0,
        M22: sy,
        M31: left + (img.w - size.width * sx) / 2.0,
        M32: top + (img.h - size.height * sy) / 2.0,
    };
    let look = D2D1_BITMAP_BRUSH_PROPERTIES1 {
        extendModeX: D2D1_EXTEND_MODE_CLAMP,
        extendModeY: D2D1_EXTEND_MODE_CLAMP,
        interpolationMode: D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    };
    let brush = D2D1_BRUSH_PROPERTIES { opacity: f32::from(img.alpha) / 255.0, transform: place };
    let rect = D2D_RECT_F { left, top, right: left + img.w, bottom: top + img.h };
    unsafe {
        let brush = dc.CreateBitmapBrush(bitmap, Some(&look), Some(&brush))?;
        dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect, radiusX: img.radius, radiusY: img.radius }, &brush);
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn paint(
    text: &TextEngine,
    gpu: &Gpu,
    target: &ID2D1Bitmap1,
    frame: &Frame,
    images: &mut ImageCache,
    offset: (f32, f32),
    scale: f32,
    present: Option<&dyn Fn() -> Result<()>>,
) -> Result<()> {
    let dc = &gpu.d2d;
    let (ox, oy) = offset;
    unsafe {
        dc.SetTarget(target);
        dc.BeginDraw();
        dc.Clear(Some(&color_f(Color { r: 0, g: 0, b: 0, a: 0 })));
        // O "Tamanho" da skin aumenta o desenho, e não a imagem pronta: a letra continua nítida.
        dc.SetTransform(&Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: 0.0, M32: 0.0 });
        if let Some(bg) = frame.background {
            let brush = dc.CreateSolidColorBrush(&color_f(bg), None)?;
            dc.FillRectangle(&D2D_RECT_F { left: ox, top: oy, right: ox + frame.width, bottom: oy + frame.height }, &brush);
        }
        if let Some(bg) = &frame.background_image
            && let Some(bitmap) = images.get(gpu, &bg.path)
        {
            draw_background(gpu, &bitmap, bg, (ox, oy), (frame.width, frame.height));
        }
        for item in &frame.items {
            match item {
                Item::Text(t) => {
                    // O texto fica dentro do retângulo do medidor e o DirectWrite alinha.
                    let Ok(layout) = text.layout(&t.text, &t.style, false, (t.width, t.height)) else { continue };
                    let _ = text.clip(&layout, t.clip);
                    let _ = layout.SetTextAlignment(match t.h_align {
                        Align::Start => DWRITE_TEXT_ALIGNMENT_LEADING,
                        Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                        Align::End => DWRITE_TEXT_ALIGNMENT_TRAILING,
                    });
                    let _ = layout.SetParagraphAlignment(match t.v_align {
                        Align::Start => DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
                        Align::Center => DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
                        Align::End => DWRITE_PARAGRAPH_ALIGNMENT_FAR,
                    });
                    dc.SetTextAntialiasMode(if t.antialias {
                        D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE
                    } else {
                        D2D1_TEXT_ANTIALIAS_MODE_ALIASED
                    });
                    let left = t.left + gdi_offset(&t.style, t.h_align);
                    let at = |dx: f32, dy: f32| Vector2 { X: ox + left + dx, Y: oy + t.top + dy };
                    if let Some((effect, effect_color)) = t.effect {
                        let brush = dc.CreateSolidColorBrush(&color_f(effect_color), None)?;
                        let offsets: &[(f32, f32)] = match effect {
                            Effect::Shadow => &[(1.0, 1.0)],
                            Effect::Border => &[(-1.0, -1.0), (0.0, -1.0), (1.0, -1.0), (-1.0, 0.0), (1.0, 0.0), (-1.0, 1.0), (0.0, 1.0), (1.0, 1.0)],
                        };
                        for (dx, dy) in offsets {
                            dc.DrawTextLayout(at(*dx, *dy), &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                        }
                    }
                    let brush = dc.CreateSolidColorBrush(&color_f(t.color), None)?;
                    dc.DrawTextLayout(at(0.0, 0.0), &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
                }
                Item::Image(img) => {
                    let Some(bitmap) = images.get(gpu, &img.path) else { continue };
                    if img.radius > 0.0 || img.cover {
                        draw_rounded(gpu, &bitmap, img, (ox, oy))?;
                        continue;
                    }
                    let dest = D2D_RECT_F { left: ox + img.x, top: oy + img.y, right: ox + img.x + img.w, bottom: oy + img.y + img.h };
                    dc.DrawBitmap(&bitmap, Some(&dest), img.alpha as f32 / 255.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None);
                }
                Item::Shape(s) => {
                    let rect = D2D_RECT_F { left: ox + s.x, top: oy + s.y, right: ox + s.x + s.w, bottom: oy + s.y + s.h };
                    match s.kind {
                        ShapeKind::Rectangle { radius } => {
                            let rounded = D2D1_ROUNDED_RECT { rect, radiusX: radius, radiusY: radius };
                            if let Some(fill) = s.fill {
                                let brush = dc.CreateSolidColorBrush(&color_f(fill), None)?;
                                dc.FillRoundedRectangle(&rounded, &brush);
                            }
                            if let Some((color, width)) = s.stroke {
                                let brush = dc.CreateSolidColorBrush(&color_f(color), None)?;
                                dc.DrawRoundedRectangle(&rounded, &brush, width, None::<&ID2D1StrokeStyle>);
                            }
                        }
                        ShapeKind::Ellipse => {
                            let ellipse = D2D1_ELLIPSE {
                                point: Vector2 { X: (rect.left + rect.right) / 2.0, Y: (rect.top + rect.bottom) / 2.0 },
                                radiusX: s.w / 2.0,
                                radiusY: s.h / 2.0,
                            };
                            if let Some(fill) = s.fill {
                                let brush = dc.CreateSolidColorBrush(&color_f(fill), None)?;
                                dc.FillEllipse(&ellipse, &brush);
                            }
                            if let Some((color, width)) = s.stroke {
                                let brush = dc.CreateSolidColorBrush(&color_f(color), None)?;
                                dc.DrawEllipse(&ellipse, &brush, width, None::<&ID2D1StrokeStyle>);
                            }
                        }
                    }
                }
                Item::Path(p) => draw_path(gpu, p, (ox, oy))?,
                Item::Line(l) => {
                    let brush = dc.CreateSolidColorBrush(&color_f(l.color), None)?;
                    let style = if l.round { Some(stroke_style(&dc.GetFactory()?, true)?) } else { None };
                    dc.DrawLine(
                        Vector2 { X: ox + l.from.0, Y: oy + l.from.1 },
                        Vector2 { X: ox + l.to.0, Y: oy + l.to.1 },
                        &brush,
                        l.width,
                        style.as_ref(),
                    );
                }
            }
        }
        dc.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: 0.0, M32: 0.0 });
        // O DC do GDI só existe entre o BeginDraw e o EndDraw.
        let presented = present.map_or(Ok(()), |p| p());
        let done = dc.EndDraw(None, None);
        dc.SetTarget(None::<&ID2D1Image>);
        presented.and(done)
    }
}

/// Imagem de fundo da skin: tamanho natural, ladrilhada ou esticada em 9 partes (os cantos
/// ficam do tamanho original e só o miolo estica, como o BackgroundMode=3 do Rainmeter).
fn draw_background(gpu: &Gpu, bitmap: &ID2D1Bitmap1, bg: &BackgroundImage, origin: (f32, f32), size: (f32, f32)) {
    let dc = &gpu.d2d;
    let (ox, oy) = origin;
    let image = unsafe { bitmap.GetSize() };
    let (iw, ih) = (image.width, image.height);
    if iw <= 0.0 || ih <= 0.0 {
        return;
    }
    let draw = |src: D2D_RECT_F, dst: D2D_RECT_F| {
        if src.right > src.left && src.bottom > src.top && dst.right > dst.left && dst.bottom > dst.top {
            unsafe { dc.DrawBitmap(bitmap, Some(&dst), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, Some(&src), None) };
        }
    };
    let rect = |l: f32, t: f32, r: f32, b: f32| D2D_RECT_F { left: l, top: t, right: r, bottom: b };
    match bg.fit {
        BackgroundFit::Natural => draw(rect(0.0, 0.0, iw, ih), rect(ox, oy, ox + iw, oy + ih)),
        BackgroundFit::Tiled => {
            let mut y = 0.0;
            while y < size.1 {
                let mut x = 0.0;
                while x < size.0 {
                    draw(rect(0.0, 0.0, iw, ih), rect(ox + x, oy + y, ox + x + iw, oy + y + ih));
                    x += iw;
                }
                y += ih;
            }
        }
        BackgroundFit::Scaled => {
            let (l, t, r, b) = bg.margins;
            let src_x = [0.0, l, iw - r, iw];
            let src_y = [0.0, t, ih - b, ih];
            let dst_x = [0.0, l, size.0 - r, size.0];
            let dst_y = [0.0, t, size.1 - b, size.1];
            for row in 0..3 {
                for col in 0..3 {
                    draw(
                        rect(src_x[col], src_y[row], src_x[col + 1], src_y[row + 1]),
                        rect(ox + dst_x[col], oy + dst_y[row], ox + dst_x[col + 1], oy + dst_y[row + 1]),
                    );
                }
            }
        }
    }
}

/// Onde a skin fica na tela virtual.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placement {
    /// Canto no X e Y dados, como no Rainmeter.
    Free { x: f32, y: f32 },
    /// Centralizada na horizontal dentro de `area` (um monitor), com o centro da skin em
    /// `height` (0 a 1) da altura do monitor.
    Centered { area: RECT, height: f32 },
}

/// Canto da skin de tamanho `size` conforme a posição pedida.
pub fn place_skin(placement: Placement, size: (f32, f32)) -> (f32, f32) {
    match placement {
        Placement::Free { x, y } => (x, y),
        Placement::Centered { area, height } => {
            let (aw, ah) = ((area.right - area.left) as f32, (area.bottom - area.top) as f32);
            let x = area.left as f32 + (aw - size.0) / 2.0;
            let y = area.top as f32 + ah * height - size.1 / 2.0;
            // A skin inteira dentro do monitor.
            let y = y.clamp(area.top as f32, (area.bottom as f32 - size.1).max(area.top as f32));
            (x.round(), y.round())
        }
    }
}

pub fn local_datetime() -> DateTime {
    crate::probe::computer::datetime(&unsafe { GetLocalTime() })
}

/// Traz a imagem da placa de vídeo para a memória: BGRA, sem sobra no fim das linhas.
fn read_back(gpu: &Gpu, target: &ID2D1Bitmap1, size: D2D_SIZE_U) -> Result<Vec<u8>> {
    let stride = size.width as usize * 4;
    let mut pixels = vec![0u8; stride * size.height as usize];
    unsafe {
        let readable = gpu.d2d.CreateBitmap(
            size,
            None,
            0,
            &bitmap_props(D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW),
        )?;
        readable.CopyFromBitmap(None, target, None)?;
        let mapped = readable.Map(D2D1_MAP_OPTIONS_READ)?;
        for row in 0..size.height as usize {
            let src = std::slice::from_raw_parts(mapped.bits.add(row * mapped.pitch as usize), stride);
            pixels[row * stride..(row + 1) * stride].copy_from_slice(src);
        }
        readable.Unmap()?;
    }
    Ok(pixels)
}

/// Alfa a partir do qual um ponto conta como visível: muita skin pinta a janela inteira com um
/// fundo quase transparente só para pegar o clique.
const VISIBLE_ALPHA: u8 = 12;

/// Parte da imagem em que se vê alguma coisa: esquerda, cima, direita e baixo.
fn visible_area(pixels: &[u8], width: usize) -> Option<[usize; 4]> {
    let mut area: Option<[usize; 4]> = None;
    for (i, _) in pixels.as_chunks::<4>().0.iter().enumerate().filter(|(_, p)| p[3] >= VISIBLE_ALPHA) {
        let (x, y) = (i % width, i / width);
        area = Some(join([x, y, x + 1, y + 1], area));
    }
    area
}

fn join(a: [usize; 4], b: Option<[usize; 4]>) -> [usize; 4] {
    let Some(b) = b else { return a };
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn crop(pixels: &[u8], width: usize, area: [usize; 4]) -> Vec<u8> {
    let [left, top, right, bottom] = area;
    (top..bottom).flat_map(|y| &pixels[(y * width + left) * 4..(y * width + right) * 4]).copied().collect()
}

/// Desenha a skin em memória, no ritmo dela, e entrega cada imagem nova: largura, altura e os
/// pixels RGBA com o alfa já multiplicado. Vai até `show` devolver `false`. A sobra vazia em volta
/// fica de fora, para a skin aparecer no meio da visualização.
pub fn preview(gpu: &Gpu, skin: &mut Skin, language: &str, mut show: impl FnMut(u32, u32, &[u8]) -> bool) -> Result<()> {
    let text = TextEngine::new()?;
    let mut images = ImageCache::default();
    let system = crate::sysinfo::WinSystem::new(language);
    system.prime();
    let mut last: Option<Frame> = None;
    // Só cresce: um texto que encurta não faz a skin andar de lado.
    let mut area: Option<[usize; 4]> = None;
    loop {
        let frame = skin.update(&local_datetime(), &Measurer { text: &text, gpu }, &system);
        if last.as_ref() != Some(&frame) {
            let size = D2D_SIZE_U { width: frame.width.ceil().max(1.0) as u32, height: frame.height.ceil().max(1.0) as u32 };
            let target = unsafe { gpu.d2d.CreateBitmap(size, None, 0, &bitmap_props(D2D1_BITMAP_OPTIONS_TARGET))? };
            paint(&text, gpu, &target, &frame, &mut images, (0.0, 0.0), 1.0, None)?;
            let mut pixels = read_back(gpu, &target, size)?;
            pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
            let (width, height) = (size.width as usize, size.height as usize);
            area = visible_area(&pixels, width).map(|seen| join(seen, area)).or(area);
            // A janela da skin pode ter encolhido desde a última imagem.
            let [left, top, right, bottom] = area.unwrap_or([0, 0, width, height]);
            let part = [left.min(width - 1), top.min(height - 1), right.min(width), bottom.min(height)];
            if !show((part[2] - part[0]) as u32, (part[3] - part[1]) as u32, &crop(&pixels, width, part)) {
                return Ok(());
            }
            last = Some(frame);
        }
        // Update=-1 no .ini: a skin só se desenha uma vez.
        std::thread::sleep(Duration::from_millis(skin.update_ms.unwrap_or(60_000).max(33)));
    }
}

/// O Direct2D devolve a cor já multiplicada pela transparência; o PNG guarda a cor pura.
fn straight_alpha(pixels: &mut [u8]) {
    for p in pixels.as_chunks_mut::<4>().0 {
        let alpha = p[3] as u32;
        if alpha != 0 && alpha != 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
}

/// Só o que se vê da skin, com a mesma margem em volta: imagem, largura e altura. Muita skin nasce
/// deslocada na própria janela (o dia da semana do Relógio muda de largura), e a prévia saía torta.
fn centered(pixels: &[u8], width: usize, margin: usize) -> (Vec<u8>, usize, usize) {
    let area = visible_area(pixels, width).unwrap_or([0, 0, width, pixels.len() / 4 / width.max(1)]);
    let (w, h) = (area[2] - area[0], area[3] - area[1]);
    let part = crop(pixels, width, area);
    let (full_w, full_h) = (w + margin * 2, h + margin * 2);
    let mut framed = vec![0u8; full_w * full_h * 4];
    for (y, line) in part.chunks_exact((w * 4).max(1)).enumerate() {
        let start = ((y + margin) * full_w + margin) * 4;
        framed[start..start + line.len()].copy_from_slice(line);
    }
    (framed, full_w, full_h)
}

/// Desenha a skin e salva em PNG, com fundo transparente e ela no meio: a imagem do card na janela do
/// Kage. `system` traz números de exemplo, senão a skin da música ou do clima sairia vazia.
pub fn render_to_png(gpu: &Gpu, skin: &mut Skin, system: &dyn SystemProbe, now: &DateTime, out: &Path) -> Result<(u32, u32)> {
    let text = TextEngine::new()?;
    let mut images = ImageCache::default();
    let measurer = Measurer { text: &text, gpu };
    // Os gráficos precisam de passado para ter o que mostrar.
    let steps = if skin.has_graphs() { 160 } else { 1 };
    let mut frame = skin.update(now, &measurer, system);
    for _ in 1..steps {
        frame = skin.update(now, &measurer, system);
    }
    // Folga para o que passa um pouco da janela da skin; a margem da imagem é posta depois.
    const MARGIN: f32 = 24.0;
    let size = D2D_SIZE_U { width: (frame.width + MARGIN * 2.0) as u32, height: (frame.height + MARGIN * 2.0) as u32 };
    unsafe {
        let target = gpu.d2d.CreateBitmap(size, None, 0, &bitmap_props(D2D1_BITMAP_OPTIONS_TARGET))?;
        // Fundo transparente: a janela do Kage põe a prévia no card e também sobre o wallpaper.
        paint(&text, gpu, &target, &frame, &mut images, (MARGIN, MARGIN), 1.0, None)?;

        let mut pixels = read_back(gpu, &target, size)?;
        straight_alpha(&mut pixels);
        let (pixels, width, height) = centered(&pixels, size.width as usize, MARGIN as usize);
        let size = D2D_SIZE_U { width: width as u32, height: height as u32 };
        let stride = size.width as usize * 4;

        let stream = gpu.wic.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(out.as_os_str()), GENERIC_WRITE.0)?;
        let encoder = gpu.wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame_encode: Option<IWICBitmapFrameEncode> = None;
        let mut options: Option<IPropertyBag2> = None;
        encoder.CreateNewFrame(&mut frame_encode, &mut options)?;
        let frame_encode = frame_encode.expect("CreateNewFrame sem quadro");
        frame_encode.Initialize(options.as_ref())?;
        frame_encode.SetSize(size.width, size.height)?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame_encode.SetPixelFormat(&mut format)?;
        let source = gpu.wic.CreateBitmapFromMemory(size.width, size.height, &GUID_WICPixelFormat32bppBGRA, stride as u32, &pixels)?;
        frame_encode.WriteSource(&source, std::ptr::null())?;
        frame_encode.Commit()?;
        encoder.Commit()?;
        for warning in &skin.warnings {
            eprintln!("Aviso: {warning}");
        }
        Ok((size.width, size.height))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: RECT = RECT { left: 0, top: 0, right: 2560, bottom: 1440 };

    #[test]
    fn centered_skin_is_horizontally_centered_at_the_height_asked() {
        // A Mond: ~600 x 120 px no monitor principal.
        assert_eq!(place_skin(Placement::Centered { area: MAIN, height: 0.5 }, (600.0, 120.0)), (980.0, 660.0));
        assert_eq!(place_skin(Placement::Centered { area: MAIN, height: 0.25 }, (600.0, 120.0)), (980.0, 300.0));
    }

    #[test]
    fn card_preview_is_centered_whatever_the_drawing() {
        // 6 x 3 com o desenho encostado à direita.
        let mut pixels = vec![0u8; 6 * 3 * 4];
        for (x, y) in [(4, 1), (5, 1)] {
            pixels[(y * 6 + x) * 4 + 3] = 255;
        }
        let (framed, w, h) = centered(&pixels, 6, 2);
        assert_eq!((w, h, framed.len()), (6, 5, 6 * 5 * 4));
        assert_eq!(visible_area(&framed, w), Some([2, 2, 4, 3]), "mesma sobra dos quatro lados");
        let (empty, w, h) = centered(&[0u8; 3 * 2 * 4], 3, 1);
        assert_eq!((w, h, empty.len()), (5, 4, 5 * 4 * 4), "skin que não desenha nada não quebra");
    }

    #[test]
    fn preview_leaves_out_the_empty_border() {
        // 5 x 4 com fundo quase transparente e dois pontos visíveis.
        let mut pixels = [0u8, 0, 0, 1].repeat(20);
        pixels[(5 + 2) * 4 + 3] = 255;
        pixels[(2 * 5 + 3) * 4..(2 * 5 + 4) * 4].copy_from_slice(&[9, 8, 7, 200]);
        let area = visible_area(&pixels, 5).unwrap();
        assert_eq!(area, [2, 1, 4, 3]);
        let cut = crop(&pixels, 5, area);
        assert_eq!((cut.len(), &cut[12..]), (16, &[9u8, 8, 7, 200][..]));
        assert_eq!(join([2, 1, 4, 3], Some([0, 2, 3, 4])), [0, 1, 4, 4]);
        assert_eq!(visible_area(&[0u8, 0, 0, 1].repeat(20), 5), None);
    }

    #[test]
    fn centered_skin_stays_inside_its_monitor() {
        let left = RECT { left: -1920, top: 0, right: 0, bottom: 1080 };
        let (x, y) = place_skin(Placement::Centered { area: left, height: 0.0 }, (400.0, 200.0));
        assert_eq!((x, y), (-1160.0, 0.0));
        let (_, y) = place_skin(Placement::Centered { area: left, height: 1.0 }, (400.0, 200.0));
        assert_eq!(y, 880.0);
    }

    #[test]
    fn free_skin_keeps_its_corner() {
        assert_eq!(place_skin(Placement::Free { x: 984.0, y: 300.0 }, (600.0, 120.0)), (984.0, 300.0));
    }
}
