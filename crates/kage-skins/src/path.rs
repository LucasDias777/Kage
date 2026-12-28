//! Contornos livres das skins do Kage: arcos dos mostradores, painel de cantos cortados e ícones no
//! formato do SVG. Tudo vira retas e curvas de Bézier já na posição final; o motor só repassa.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    /// Dois pontos de controle e o fim.
    Cubic([f32; 6]),
    Close,
}

/// Arco de elipse em curvas de no máximo 90°, sem o `Move` do começo. Ângulos em radianos, no
/// sentido do relógio (o y da tela cresce para baixo).
fn arc_curves(center: (f64, f64), radii: (f64, f64), rotation: f64, start: f64, sweep: f64) -> Vec<Seg> {
    let count = (sweep.abs() / std::f64::consts::FRAC_PI_2 - 1e-9).ceil().max(1.0);
    let step = sweep / count;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let (sin_r, cos_r) = rotation.sin_cos();
    let map = |x: f64, y: f64| {
        let (x, y) = (x * radii.0, y * radii.1);
        ((center.0 + x * cos_r - y * sin_r) as f32, (center.1 + x * sin_r + y * cos_r) as f32)
    };
    (0..count as usize)
        .map(|i| {
            let (a, b) = (start + step * i as f64, start + step * (i + 1) as f64);
            let ((sa, ca), (sb, cb)) = (a.sin_cos(), b.sin_cos());
            let (p1, p2, p3) = (map(ca - k * sa, sa + k * ca), map(cb + k * sb, sb - k * cb), map(cb, sb));
            Seg::Cubic([p1.0, p1.1, p2.0, p2.1, p3.0, p3.1])
        })
        .collect()
}

/// Arco de círculo: 0° em cima, crescendo no sentido do relógio.
pub fn ring(cx: f32, cy: f32, radius: f32, start: f32, sweep: f32) -> Vec<Seg> {
    let sweep = sweep.clamp(-360.0, 360.0);
    if sweep.abs() < 0.01 || radius <= 0.0 {
        return Vec::new();
    }
    let from = f64::from(start - 90.0).to_radians();
    let (sin, cos) = from.sin_cos();
    let radius = f64::from(radius);
    let mut out = vec![Seg::Move((f64::from(cx) + radius * cos) as f32, (f64::from(cy) + radius * sin) as f32)];
    out.extend(arc_curves((cx.into(), cy.into()), (radius, radius), 0.0, from, f64::from(sweep).to_radians()));
    if sweep.abs() >= 359.99 {
        out.push(Seg::Close);
    }
    out
}

/// Retângulo com o canto de cima à esquerda e o de baixo à direita cortados a 45°, como as letras
/// da Kage Display.
pub fn chamfer(x: f32, y: f32, w: f32, h: f32, cut: f32) -> Vec<Seg> {
    let cut = cut.min(w / 2.0).min(h / 2.0).max(0.0);
    vec![
        Seg::Move(x + cut, y),
        Seg::Line(x + w, y),
        Seg::Line(x + w, y + h - cut),
        Seg::Line(x + w - cut, y + h),
        Seg::Line(x, y + h),
        Seg::Line(x, y + cut),
        Seg::Close,
    ]
}

/// Linha quebrada pelos pontos dados.
pub fn polyline(points: &[(f32, f32)]) -> Vec<Seg> {
    points.iter().enumerate().map(|(i, &(x, y))| if i == 0 { Seg::Move(x, y) } else { Seg::Line(x, y) }).collect()
}

/// Canto de cima à esquerda e canto de baixo à direita dos pontos do contorno.
pub fn bounds(segs: &[Seg]) -> Option<(f32, f32, f32, f32)> {
    let mut b: Option<(f32, f32, f32, f32)> = None;
    let mut add = |x: f32, y: f32| {
        b = Some(b.map_or((x, y, x, y), |(l, t, r, d)| (l.min(x), t.min(y), r.max(x), d.max(y))));
    };
    for seg in segs {
        match *seg {
            Seg::Move(x, y) | Seg::Line(x, y) => add(x, y),
            Seg::Cubic([x1, y1, x2, y2, x, y]) => {
                add(x1, y1);
                add(x2, y2);
                add(x, y);
            }
            Seg::Close => {}
        }
    }
    b
}

/// Lê os números e as letras do atributo `d` do SVG.
struct Reader<'a> {
    text: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn skip(&mut self) {
        while self.text.get(self.at).is_some_and(|c| c.is_ascii_whitespace() || *c == b',') {
            self.at += 1;
        }
    }

    fn command(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.text.get(self.at)?;
        c.is_ascii_alphabetic().then(|| {
            self.at += 1;
            c
        })
    }

    fn number(&mut self) -> Option<f64> {
        self.skip();
        let start = self.at;
        let mut dot = false;
        while let Some(&c) = self.text.get(self.at) {
            let sign = matches!(c, b'-' | b'+') && (self.at == start || matches!(self.text[self.at - 1], b'e' | b'E'));
            let exponent = matches!(c, b'e' | b'E') && self.at > start;
            if !(c.is_ascii_digit() || sign || exponent || (c == b'.' && !dot)) {
                break;
            }
            dot |= c == b'.';
            self.at += 1;
        }
        std::str::from_utf8(&self.text[start..self.at]).ok()?.parse().ok()
    }

    /// As marcas do arco vêm coladas: `a2 2 0 01-2 2`.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.text.get(self.at)?;
        self.at += 1;
        matches!(c, b'0' | b'1').then_some(c == b'1')
    }
}

/// O `d` de um `<path>` do SVG, com o canto em (x, y) e o tamanho multiplicado por `scale`.
/// Lê até onde entender: um desenho estragado sai pela metade em vez de derrubar a skin.
pub fn svg(d: &str, x: f32, y: f32, scale: f32) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut r = Reader { text: d.as_bytes(), at: 0 };
    let (mut cur, mut start) = ((0.0f64, 0.0f64), (0.0f64, 0.0f64));
    // Último ponto de controle, para o S e o T.
    let mut control: Option<(f64, f64, bool)> = None;
    let mut command = 0u8;
    let to = |p: (f64, f64)| (x + p.0 as f32 * scale, y + p.1 as f32 * scale);
    while r.at < r.text.len() {
        if let Some(c) = r.command() {
            command = c;
        } else if command == 0 {
            break;
        }
        r.skip();
        let relative = command.is_ascii_lowercase();
        let base = if relative { cur } else { (0.0, 0.0) };
        let step: Option<()> = (|| {
            let point = |r: &mut Reader| Some((base.0 + r.number()?, base.1 + r.number()?));
            let mut next_control = None;
            match command.to_ascii_uppercase() {
                b'M' => {
                    cur = point(&mut r)?;
                    start = cur;
                    let p = to(cur);
                    out.push(Seg::Move(p.0, p.1));
                    // Depois do M, os pontos seguintes são retas.
                    command = if relative { b'l' } else { b'L' };
                }
                b'L' => {
                    cur = point(&mut r)?;
                    let p = to(cur);
                    out.push(Seg::Line(p.0, p.1));
                }
                b'H' | b'V' => {
                    let v = r.number()?;
                    if command.eq_ignore_ascii_case(&b'H') { cur.0 = base.0 + v } else { cur.1 = base.1 + v }
                    let p = to(cur);
                    out.push(Seg::Line(p.0, p.1));
                }
                b'C' | b'S' => {
                    let mirrored = match control {
                        Some((cx, cy, true)) => (2.0 * cur.0 - cx, 2.0 * cur.1 - cy),
                        _ => cur,
                    };
                    let c1 = if command.eq_ignore_ascii_case(&b'C') { point(&mut r)? } else { mirrored };
                    let (c2, end) = (point(&mut r)?, point(&mut r)?);
                    let (a, b, p) = (to(c1), to(c2), to(end));
                    out.push(Seg::Cubic([a.0, a.1, b.0, b.1, p.0, p.1]));
                    next_control = Some((c2.0, c2.1, true));
                    cur = end;
                }
                b'Q' | b'T' => {
                    let mirrored = match control {
                        Some((cx, cy, false)) => (2.0 * cur.0 - cx, 2.0 * cur.1 - cy),
                        _ => cur,
                    };
                    let q = if command.eq_ignore_ascii_case(&b'Q') { point(&mut r)? } else { mirrored };
                    let end = point(&mut r)?;
                    let third = |p: (f64, f64)| (p.0 + (q.0 - p.0) * 2.0 / 3.0, p.1 + (q.1 - p.1) * 2.0 / 3.0);
                    let (a, b, p) = (to(third(cur)), to(third(end)), to(end));
                    out.push(Seg::Cubic([a.0, a.1, b.0, b.1, p.0, p.1]));
                    next_control = Some((q.0, q.1, false));
                    cur = end;
                }
                b'A' => {
                    let (rx, ry, turn) = (r.number()?, r.number()?, r.number()?);
                    let (large, clockwise) = (r.flag()?, r.flag()?);
                    let end = point(&mut r)?;
                    for seg in svg_arc(cur, end, (rx, ry), turn.to_radians(), large, clockwise) {
                        out.push(match seg {
                            Seg::Cubic(c) => {
                                let at = |i: usize| to((f64::from(c[i]), f64::from(c[i + 1])));
                                let (a, b, p) = (at(0), at(2), at(4));
                                Seg::Cubic([a.0, a.1, b.0, b.1, p.0, p.1])
                            }
                            _ => {
                                let p = to(end);
                                Seg::Line(p.0, p.1)
                            }
                        });
                    }
                    cur = end;
                }
                b'Z' => {
                    out.push(Seg::Close);
                    cur = start;
                    command = 0;
                }
                _ => return None,
            }
            control = next_control;
            Some(())
        })();
        if step.is_none() {
            break;
        }
        r.skip();
    }
    out
}

/// O arco do SVG, dado pelas pontas (o centro sai da conta do anexo F.6 da especificação).
fn svg_arc(from: (f64, f64), to: (f64, f64), radii: (f64, f64), turn: f64, large: bool, clockwise: bool) -> Vec<Seg> {
    let (mut rx, mut ry) = (radii.0.abs(), radii.1.abs());
    if from == to {
        return Vec::new();
    }
    if rx == 0.0 || ry == 0.0 {
        return vec![Seg::Line(to.0 as f32, to.1 as f32)];
    }
    let (sin, cos) = turn.sin_cos();
    let (dx, dy) = ((from.0 - to.0) / 2.0, (from.1 - to.1) / 2.0);
    let (x1, y1) = (cos * dx + sin * dy, -sin * dx + cos * dy);
    let needed = (x1 / rx).powi(2) + (y1 / ry).powi(2);
    if needed > 1.0 {
        rx *= needed.sqrt();
        ry *= needed.sqrt();
    }
    let top = (rx * ry).powi(2) - (rx * y1).powi(2) - (ry * x1).powi(2);
    let factor = (top.max(0.0) / ((rx * y1).powi(2) + (ry * x1).powi(2))).sqrt() * if large == clockwise { -1.0 } else { 1.0 };
    let (cx1, cy1) = (factor * rx * y1 / ry, -factor * ry * x1 / rx);
    let center = (cos * cx1 - sin * cy1 + (from.0 + to.0) / 2.0, sin * cx1 + cos * cy1 + (from.1 + to.1) / 2.0);
    let start = ((y1 - cy1) / ry).atan2((x1 - cx1) / rx);
    let end = ((-y1 - cy1) / ry).atan2((-x1 - cx1) / rx);
    let full = std::f64::consts::TAU;
    let sweep = match (end - start, clockwise) {
        (d, true) if d < 0.0 => d + full,
        (d, false) if d > 0.0 => d - full,
        (d, _) => d,
    };
    arc_curves(center, (rx, ry), turn, start, sweep)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn end(segs: &[Seg]) -> (f32, f32) {
        match segs.last().unwrap() {
            Seg::Move(x, y) | Seg::Line(x, y) | Seg::Cubic([_, _, _, _, x, y]) => (x.round(), y.round()),
            Seg::Close => panic!("terminou fechado"),
        }
    }

    #[test]
    fn ring_starts_at_the_top_and_goes_clockwise() {
        let quarter = ring(100.0, 100.0, 50.0, 0.0, 90.0);
        assert!(matches!(quarter[0], Seg::Move(x, y) if (x - 100.0).abs() < 0.01 && (y - 50.0).abs() < 0.01));
        assert_eq!(end(&quarter), (150.0, 100.0));
        assert_eq!(end(&ring(100.0, 100.0, 50.0, 0.0, 270.0)), (50.0, 100.0));
        assert_eq!(ring(0.0, 0.0, 10.0, 0.0, 360.0).last(), Some(&Seg::Close));
        assert!(ring(0.0, 0.0, 10.0, 0.0, 0.0).is_empty(), "0% não desenha nada");
    }

    #[test]
    fn svg_reads_relative_absolute_and_glued_numbers() {
        assert_eq!(svg("M1 2l3-4", 10.0, 20.0, 2.0), vec![Seg::Move(12.0, 24.0), Seg::Line(18.0, 16.0)]);
        assert_eq!(svg("m1,1h2v2H0V0z", 0.0, 0.0, 1.0).len(), 6);
        // Dois pontos decimais colados: ".5.5" são dois números.
        assert_eq!(svg("M.5.5", 0.0, 0.0, 1.0), vec![Seg::Move(0.5, 0.5)]);
        // Depois do M, mais pontos são retas; depois do z, o próximo m parte do começo.
        assert_eq!(svg("M0 0 5 5", 0.0, 0.0, 1.0)[1], Seg::Line(5.0, 5.0));
        assert_eq!(svg("M2 2h4zm1 1", 0.0, 0.0, 1.0).last(), Some(&Seg::Move(3.0, 3.0)));
    }

    #[test]
    fn svg_arcs_end_where_they_should() {
        // Meia volta de raio 5 com as marcas coladas, como o Lucide escreve.
        let half = svg("M0 0a5 5 0 0110 0", 0.0, 0.0, 1.0);
        assert_eq!(end(&half), (10.0, 0.0));
        let (_, top, _, _) = bounds(&half).unwrap();
        assert!((-7.0..-4.9).contains(&top), "passa por cima: {top}");
        assert_eq!(svg("M0 0 lixo", 0.0, 0.0, 1.0), vec![Seg::Move(0.0, 0.0)], "o que não entende, para");
    }

    #[test]
    fn chamfer_cuts_two_opposite_corners() {
        let panel = chamfer(0.0, 0.0, 100.0, 50.0, 10.0);
        assert_eq!(panel[0], Seg::Move(10.0, 0.0));
        assert_eq!(panel[2..4], [Seg::Line(100.0, 40.0), Seg::Line(90.0, 50.0)]);
        assert_eq!(bounds(&panel), Some((0.0, 0.0, 100.0, 50.0)));
    }
}
