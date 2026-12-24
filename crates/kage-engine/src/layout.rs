//! Onde a mídia aparece em cada monitor: que pedaço dela e em que retângulo.
//!
//! O encaixe é calculado num "canvas" em coordenadas de tela. Em Tela e Duplicar o canvas é o
//! próprio monitor; em Span é a tela virtual inteira e cada monitor recorta o pedaço dele, então a
//! emenda entre monitores fica contínua.

use windows::Win32::Foundation::RECT;

use crate::FitMode;

/// Retângulo normalizado (0 a 1) dentro da mídia.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NormRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl NormRect {
    pub const FULL: Self = Self { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 };
}

/// Pedaço da mídia (`source`) e o retângulo onde ele é desenhado (`target`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub source: NormRect,
    pub target: RECT,
}

/// Encaixa a mídia no canvas. O destino sai nas mesmas coordenadas do canvas.
pub fn place(media: (u32, u32), canvas: RECT, mode: FitMode) -> Placement {
    let canvas_w = (canvas.right - canvas.left) as f32;
    let canvas_h = (canvas.bottom - canvas.top) as f32;
    let media_aspect = media.0 as f32 / media.1.max(1) as f32;
    let canvas_aspect = canvas_w / canvas_h.max(1.0);

    match mode {
        FitMode::Stretch => Placement { source: NormRect::FULL, target: canvas },
        // Preencher: corta as sobras da mídia para cobrir o canvas inteiro.
        FitMode::Fill => {
            let mut source = NormRect::FULL;
            if media_aspect > canvas_aspect {
                let margin = (1.0 - canvas_aspect / media_aspect) / 2.0;
                source.left = margin;
                source.right = 1.0 - margin;
            } else {
                let margin = (1.0 - media_aspect / canvas_aspect) / 2.0;
                source.top = margin;
                source.bottom = 1.0 - margin;
            }
            Placement { source, target: canvas }
        }
        // Ajustar: mídia inteira visível, com faixas pretas.
        FitMode::Fit => {
            let sliver = (canvas_w - canvas_h * media_aspect).abs().min((canvas_h - canvas_w / media_aspect).abs());
            if sliver < 2.0 {
                return place(media, canvas, FitMode::Fill);
            }
            let mut target = canvas;
            if media_aspect > canvas_aspect {
                let height = (canvas_w / media_aspect).round() as i32;
                target.top = canvas.top + ((canvas_h as i32 - height) / 2);
                target.bottom = target.top + height;
            } else {
                let width = (canvas_h * media_aspect).round() as i32;
                target.left = canvas.left + ((canvas_w as i32 - width) / 2);
                target.right = target.left + width;
            }
            Placement { source: NormRect::FULL, target }
        }
    }
}

/// Recorta o encaixe para um monitor. O destino volta em coordenadas locais do monitor
/// (0,0 no canto dele). `None` quando a mídia não chega nesse monitor.
pub fn clip(placement: &Placement, monitor: RECT) -> Option<Placement> {
    let t = placement.target;
    let left = t.left.max(monitor.left);
    let top = t.top.max(monitor.top);
    let right = t.right.min(monitor.right);
    let bottom = t.bottom.min(monitor.bottom);
    if left >= right || top >= bottom {
        return None;
    }

    let target_w = (t.right - t.left) as f32;
    let target_h = (t.bottom - t.top) as f32;
    let s = placement.source;
    let (source_w, source_h) = (s.right - s.left, s.bottom - s.top);
    let source = NormRect {
        left: s.left + (left - t.left) as f32 / target_w * source_w,
        right: s.left + (right - t.left) as f32 / target_w * source_w,
        top: s.top + (top - t.top) as f32 / target_h * source_h,
        bottom: s.top + (bottom - t.top) as f32 / target_h * source_h,
    };
    Some(Placement {
        source,
        target: RECT {
            left: left - monitor.left,
            top: top - monitor.top,
            right: right - monitor.left,
            bottom: bottom - monitor.top,
        },
    })
}

/// Quadro intermediário de um vídeo, para quando ele não pode ir direto do Media Engine para a tela.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// Tamanho pedido ao Media Engine.
    pub size: (u32, u32),
    /// Pedaço dele que vai para o destino do encaixe.
    pub part: RECT,
    /// Verdadeiro quando o vídeo pode ir direto para a tela, sem este quadro.
    pub direct: bool,
}

/// O Media Engine nunca deforma: ele guarda a proporção e completa com preto. No Esticar isso
/// deixava faixas, então o quadro sai inteiro e o Direct2D o estica. No Preencher, o recorte
/// arredondado para pixels do vídeo deixava uma linha preta na borda: o quadro sai com uma folga
/// em volta, que fica fora da tela.
pub fn frame(placement: &Placement, media: (u32, u32)) -> Frame {
    let (s, t) = (placement.source, placement.target);
    let part_w = (s.right - s.left) as f64 * media.0 as f64;
    let part_h = (s.bottom - s.top) as f64 * media.1 as f64;
    let (target_w, target_h) = (t.right - t.left, t.bottom - t.top);
    let scale = (target_w as f64 / part_w.max(1.0)).max(target_h as f64 / part_h.max(1.0));
    let whole = |w: i32, h: i32, direct| Frame {
        size: (w as u32, h as u32),
        part: RECT { left: 0, top: 0, right: w, bottom: h },
        direct,
    };
    if part_w * scale - target_w as f64 >= 1.0 || part_h * scale - target_h as f64 >= 1.0 {
        // Mais pixels do que o vídeo tem não melhoram nada e custam memória.
        let scale = scale.min(1.0);
        return whole((part_w * scale).round().max(1.0) as i32, (part_h * scale).round().max(1.0) as i32, false);
    }
    if s == NormRect::FULL {
        return whole(target_w, target_h, true);
    }
    // Um pixel do vídeo, já no tamanho da tela, mais um de arredondamento.
    let slack = scale.ceil() as i32 + 1;
    Frame {
        size: ((target_w + 2 * slack) as u32, (target_h + 2 * slack) as u32),
        part: RECT { left: slack, top: slack, right: slack + target_w, bottom: slack + target_h },
        direct: false,
    }
}

/// Menor retângulo que contém todos os monitores (a tela virtual do Span).
pub fn bounding(rects: impl IntoIterator<Item = RECT>) -> RECT {
    rects.into_iter().fold(
        RECT { left: i32::MAX, top: i32::MAX, right: i32::MIN, bottom: i32::MIN },
        |acc, r| RECT {
            left: acc.left.min(r.left),
            top: acc.top.min(r.top),
            right: acc.right.max(r.right),
            bottom: acc.bottom.max(r.bottom),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    const EPS: f32 = 1e-4;

    #[test]
    fn fill_crops_wide_media_on_narrower_screen() {
        let p = place((4096, 2304), rect(0, 0, 1920, 1200), FitMode::Fill);
        assert!(p.source.left > 0.0 && p.source.right < 1.0);
        assert_eq!((p.source.top, p.source.bottom), (0.0, 1.0));
        assert_eq!(p.target, rect(0, 0, 1920, 1200));
    }

    #[test]
    fn fit_letterboxes_wide_media() {
        let p = place((3840, 1600), rect(0, 0, 2560, 1440), FitMode::Fit);
        assert_eq!(p.source, NormRect::FULL);
        assert!(p.target.top > 0 && p.target.bottom < 1440);
        assert_eq!(p.target.right - p.target.left, 2560);
    }

    #[test]
    fn same_aspect_fills_without_crop() {
        let p = place((3840, 2160), rect(0, 0, 2560, 1440), FitMode::Fill);
        assert!(p.source.left.abs() < EPS && (p.source.right - 1.0).abs() < EPS);
    }

    #[test]
    fn clip_on_own_monitor_returns_local_target() {
        let monitor = rect(-1920, 0, 0, 1080);
        let p = place((3840, 2160), monitor, FitMode::Fill);
        let local = clip(&p, monitor).unwrap();
        assert_eq!(local.target, rect(0, 0, 1920, 1080));
        assert_eq!(local.source, p.source);
    }

    #[test]
    fn span_is_continuous_across_the_seam() {
        // Dois monitores: 1080p à esquerda e 1440p como principal.
        let left = rect(-1920, 0, 0, 1080);
        let main = rect(0, 0, 2560, 1440);
        let canvas = bounding([left, main]);
        assert_eq!(canvas, rect(-1920, 0, 2560, 1440));

        let p = place((3840, 2160), canvas, FitMode::Fill);
        let a = clip(&p, left).unwrap();
        let b = clip(&p, main).unwrap();
        // O pedaço da esquerda termina exatamente onde o da direita começa.
        assert!((a.source.right - b.source.left).abs() < EPS);
        // A mídia toda é usada na horizontal, de ponta a ponta.
        assert!(a.source.left.abs() < EPS && (b.source.right - 1.0).abs() < EPS);
        // O monitor menor mostra só a faixa de cima do canvas.
        assert!(a.source.bottom < b.source.bottom);
    }

    #[test]
    fn video_goes_straight_to_the_screen_only_when_the_shape_matches() {
        let full_hd = rect(0, 0, 1920, 1080);
        for media in [(3840, 2160), (4096, 2304), (1280, 720)] {
            for mode in [FitMode::Fill, FitMode::Fit, FitMode::Stretch] {
                let f = frame(&place(media, full_hd, mode), media);
                assert!(f.direct, "mesma proporção: nenhum passo a mais ({media:?}, {mode:?})");
            }
        }
        // Ajustar não recorta nem deforma: vai direto, no retângulo entre as faixas.
        assert!(frame(&place((3840, 2160), rect(0, 0, 1920, 1200), FitMode::Fit), (3840, 2160)).direct);

        // Preencher com recorte: folga em volta e o miolo do tamanho exato da tela.
        let f = frame(&place((1920, 1080), rect(0, 0, 1080, 1920), FitMode::Fill), (1920, 1080));
        assert!(!f.direct);
        assert_eq!((f.part.right - f.part.left, f.part.bottom - f.part.top), (1080, 1920));
        assert_eq!(f.size, (1080 + 2 * f.part.left as u32, 1920 + 2 * f.part.top as u32));
        assert!(f.part.left >= 2);
    }

    #[test]
    fn stretching_keeps_the_whole_frame_in_its_own_shape() {
        for media in [(3840u32, 2160u32), (4096, 2304), (1920, 1080), (1280, 720), (1080, 1920)] {
            for (w, h) in [(1920, 1200), (3440, 1440), (1080, 1920), (1280, 1024)] {
                let p = place(media, rect(0, 0, w, h), FitMode::Stretch);
                assert_eq!(p.target, rect(0, 0, w, h), "esticado, cobre a tela toda");
                let f = frame(&p, media);
                if media.0 as i32 * h == media.1 as i32 * w {
                    assert!(f.direct);
                    continue;
                }
                assert!(!f.direct);
                assert_eq!(f.part, rect(0, 0, f.size.0 as i32, f.size.1 as i32));
                assert!(f.size.0 <= media.0 && f.size.1 <= media.1, "nunca maior que o vídeo");
                let (before, after) = (media.0 as f64 / media.1 as f64, f.size.0 as f64 / f.size.1 as f64);
                assert!((before / after - 1.0).abs() < 0.002, "o quadro guarda a proporção do vídeo");
            }
        }
    }

    #[test]
    fn fit_ignores_a_sliver_from_rounding() {
        // 1366x768 não é 16:9 exato: sobraria uma linha preta de 1 pixel.
        let screen = rect(0, 0, 1366, 768);
        assert_eq!(place((1920, 1080), screen, FitMode::Fit).target, screen);
        assert_ne!(place((1920, 1080), rect(0, 0, 1360, 768), FitMode::Fill).source, NormRect::FULL);
    }

    #[test]
    fn clip_outside_media_is_none() {
        let p = Placement { source: NormRect::FULL, target: rect(0, 0, 100, 100) };
        assert!(clip(&p, rect(200, 0, 300, 100)).is_none());
    }
}
