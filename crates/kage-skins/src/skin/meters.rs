//! Medidores das skins do Kage: gráfico com histórico, calendário do mês, ondas do som e a Lua.

use super::{MeterRect, Skin};
use crate::color::Color;
use crate::draw::{Align, Clip, Item, PathItem, ShapeItem, ShapeKind, TextItem, TextStyle};
use crate::moon;
use crate::path::{self, Seg};
use crate::strftime::DateTime;

/// Pontos guardados por medida num gráfico: 8 minutos a um por segundo.
const HISTORY: usize = 480;

impl Skin {
    /// Guarda o valor atual das medidas que algum gráfico mostra.
    pub(super) fn remember(&mut self) {
        for name in self.graphed.clone() {
            let Some(value) = self.measure_value(&name) else { continue };
            let history = self.history.entry(name).or_default();
            history.push_back(value);
            if history.len() > HISTORY {
                history.pop_front();
            }
        }
    }

    /// Tem gráfico, que só mostra algo depois de juntar valores.
    pub fn has_graphs(&self) -> bool {
        !self.graphed.is_empty()
    }

    /// Medidas citadas por medidores de gráfico.
    pub(super) fn find_graphed(&self) -> Vec<String> {
        let mut names = Vec::new();
        for meter in &self.meters {
            let kind = self.option(meter, "Meter").unwrap_or_default().to_ascii_lowercase();
            if matches!(kind.as_str(), "line" | "histogram") {
                names.extend(["MeasureName", "MeasureName2"].iter().filter_map(|k| self.option(meter, k)).map(|n| n.to_ascii_lowercase()));
            }
        }
        names.sort();
        names.dedup();
        names
    }

    fn declared(&self, meter: &str, x: f32, y: f32) -> MeterRect {
        let size = |key: &str| self.number(meter, key).unwrap_or(0.0) as f32;
        MeterRect { anchor_x: x, anchor_y: y, left: x, top: y, w: size("W"), h: size("H") }
    }

    /// `Meter=Line` (linha, com `FillColor` embaixo dela) e `Meter=Histogram` (barrinhas). O mais
    /// novo fica à direita. `AutoScale=1` estica pelo maior valor à vista, no mínimo `MinScale`.
    pub(super) fn graph_meter(&self, meter: &str, x: f32, y: f32, bars: bool, items: &mut Vec<Item>) -> MeterRect {
        let rect = self.declared(meter, x, y);
        if rect.w <= 0.0 || rect.h <= 0.0 {
            return rect;
        }
        let step = self.number(meter, "Step").unwrap_or(4.0).max(1.0) as f32;
        let shown = (rect.w / step).floor() as usize + usize::from(!bars);
        let series: Vec<(String, &str, &str)> = [("MeasureName", "LineColor", "FillColor"), ("MeasureName2", "LineColor2", "FillColor2")]
            .into_iter()
            .filter_map(|(name, line, fill)| Some((self.option(meter, name)?.to_ascii_lowercase(), line, fill)))
            .collect();
        let values = |name: &str| -> Vec<f64> {
            self.history.get(name).map(|h| h.iter().rev().take(shown).rev().copied().collect()).unwrap_or_default()
        };
        let auto = self.flag(meter, "AutoScale", false);
        let floor = self.number(meter, "MinScale").unwrap_or(1.0).max(f64::MIN_POSITIVE);
        let top = series.iter().flat_map(|(name, ..)| values(name)).fold(floor, f64::max);
        for (name, line_key, fill_key) in &series {
            let max = if auto { top } else { self.measure(name).map_or(1.0, |m| if m.max > 0.0 { m.max } else { 1.0 }) };
            let heights: Vec<f32> = values(name).iter().map(|v| (v / max).clamp(0.0, 1.0) as f32 * rect.h).collect();
            let color = self.color(meter, line_key).unwrap_or(Color::WHITE);
            if bars {
                let wide = self.number(meter, "BarWidth").map_or(step * 0.6, |v| v as f32).min(step);
                for (i, h) in heights.iter().rev().enumerate() {
                    items.push(Item::Shape(ShapeItem {
                        kind: ShapeKind::Rectangle { radius: 0.0 },
                        x: x + rect.w - step * i as f32 - wide,
                        y: y + rect.h - h.max(1.0),
                        w: wide,
                        h: h.max(1.0),
                        fill: Some(color),
                        stroke: None,
                    }));
                }
                continue;
            }
            let points: Vec<(f32, f32)> =
                heights.iter().rev().enumerate().map(|(i, h)| (x + rect.w - step * i as f32, y + rect.h - h)).rev().collect();
            if points.len() < 2 {
                continue;
            }
            if let Some(fill) = self.color(meter, fill_key).filter(|c| c.a > 0) {
                let mut area = path::polyline(&points);
                area.extend([Seg::Line(points[points.len() - 1].0, y + rect.h), Seg::Line(points[0].0, y + rect.h), Seg::Close]);
                items.push(Item::Path(PathItem { segs: area, fill: Some(fill), stroke: None, round: false }));
            }
            let width = self.number(meter, "LineWidth").unwrap_or(1.0) as f32;
            items.push(Item::Path(PathItem { segs: path::polyline(&points), fill: None, stroke: Some((color, width)), round: true }));
        }
        rect
    }

    /// `Meter=Spectrum`: o som que está tocando, em barras do grave ao agudo. `Mirror=1` cresce do
    /// meio para cima e para baixo; `CenterOut=1` põe o grave no meio.
    pub(super) fn spectrum_meter(&self, meter: &str, x: f32, y: f32, items: &mut Vec<Item>) -> MeterRect {
        let rect = self.declared(meter, x, y);
        let bands = self.bands.get(meter).map(Vec::as_slice).unwrap_or_default();
        if bands.is_empty() || rect.w <= 0.0 {
            return rect;
        }
        let color = self.color(meter, "BarColor").unwrap_or(Color::WHITE);
        let mirror = self.flag(meter, "Mirror", false);
        let levels: Vec<f32> = match self.flag(meter, "CenterOut", false) {
            true => bands.iter().rev().chain(bands.iter().skip(1)).copied().collect(),
            false => bands.to_vec(),
        };
        let step = rect.w / levels.len() as f32;
        let wide = self.number(meter, "BarWidth").map_or(step * 0.5, |v| v as f32).min(step);
        let round = self.flag(meter, "Round", true);
        for (i, level) in levels.iter().enumerate() {
            // Parada, cada barra vira um pontinho.
            let h = (level.clamp(0.0, 1.0) * rect.h).max(wide.min(rect.h).min(4.0));
            items.push(Item::Shape(ShapeItem {
                kind: ShapeKind::Rectangle { radius: if round { wide / 2.0 } else { 0.0 } },
                x: x + step * i as f32 + (step - wide) / 2.0,
                y: if mirror { y + (rect.h - h) / 2.0 } else { y + rect.h - h },
                w: wide,
                h,
                fill: Some(color),
                stroke: None,
            }));
        }
        rect
    }

    /// Quantas faixas de som cada medidor de ondas pede; `None` para os núcleos do processador
    /// (`Source=Cores`), uma barra por núcleo.
    pub(super) fn spectrum_requests(&self) -> Vec<(String, Option<usize>)> {
        self.meters
            .iter()
            .filter(|m| self.option(m, "Meter").is_some_and(|k| k.eq_ignore_ascii_case("spectrum")))
            .map(|m| {
                let cores = self.option(m, "Source").is_some_and(|s| s.eq_ignore_ascii_case("Cores"));
                (m.clone(), (!cores).then(|| self.number(m, "Bars").unwrap_or(32.0).clamp(1.0, 256.0) as usize))
            })
            .collect()
    }

    /// `Meter=Calendar`: os dias do mês em 6 fileiras, com o de hoje marcado. `MonthOffset` anda
    /// pelos meses e `FirstDay` diz em que dia a semana começa (0 = domingo).
    pub(super) fn calendar_meter(&self, meter: &str, x: f32, y: f32, items: &mut Vec<Item>) -> MeterRect {
        let size = |key: &str, default: f64| self.number(meter, key).unwrap_or(default) as f32;
        let (cw, ch) = (size("CellW", 36.0), size("CellH", 30.0));
        let rect = MeterRect { anchor_x: x, anchor_y: y, left: x, top: y, w: cw * 7.0, h: ch * 6.0 };
        let Some(today) = self.now else { return rect };
        let shown = shift_month(&today, self.number(meter, "MonthOffset").unwrap_or(0.0) as i32);
        let first_day = self.number(meter, "FirstDay").unwrap_or(0.0).clamp(0.0, 6.0) as u32;
        let lead = (DateTime::weekday_of(shown.year, shown.month, 1) + 7 - first_day) % 7;
        let length = DateTime::month_length(shown.year, shown.month);
        let before = shift_month(&shown, -1);
        let before_length = DateTime::month_length(before.year, before.month);
        let color = |key: &str, default: Color| self.color(meter, key).unwrap_or(default);
        let normal = color("FontColor", Color::WHITE);
        let (muted, weekend) = (color("MutedColor", Color { a: 90, ..normal }), color("WeekendColor", normal));
        let style = TextStyle {
            face: self.option(meter, "FontFace").filter(|f| !f.is_empty()).unwrap_or_else(|| "Arial".into()),
            size_px: size("FontSize", 10.0) * 4.0 / 3.0,
            bold: false,
            italic: false,
            spacing: None,
            fonts_dir: Some(self.fonts_dir.clone()),
            gdi_emulation: false,
        };
        for cell in 0..42u32 {
            let (column, row) = (cell % 7, cell / 7);
            let (day, inside) = match cell {
                c if c < lead => (before_length - lead + c + 1, false),
                c if c < lead + length => (c - lead + 1, true),
                c => (c - lead - length + 1, false),
            };
            let is_today = inside && (shown.year, shown.month, day) == (today.year, today.month, today.day);
            let (left, top) = (x + cw * column as f32, y + ch * row as f32);
            if is_today {
                let side = cw.min(ch) * 0.94;
                items.push(Item::Path(PathItem {
                    segs: path::chamfer(left + (cw - side) / 2.0, top + (ch - side) / 2.0, side, side, side * 0.24),
                    fill: Some(color("TodayColor", Color::WHITE)),
                    stroke: None,
                    round: false,
                }));
            }
            let week = (column + first_day) % 7;
            items.push(Item::Text(TextItem {
                text: day.to_string(),
                style: style.clone(),
                color: match (is_today, inside, week == 0 || week == 6) {
                    (true, ..) => color("TodayFontColor", Color::BLACK),
                    (_, false, _) => muted,
                    (_, _, true) => weekend,
                    _ => normal,
                },
                left,
                top,
                width: cw,
                height: ch,
                h_align: Align::Center,
                v_align: Align::Center,
                antialias: true,
                effect: None,
                clip: Clip::None,
            }));
        }
        rect
    }

    /// `Meter=Moon`: a Lua de hoje, com raio `R`. `South=1` desenha como se vê do hemisfério sul,
    /// onde a crescente acende pelo lado esquerdo.
    pub(super) fn moon_meter(&self, meter: &str, x: f32, y: f32, items: &mut Vec<Item>) -> MeterRect {
        let r = self.number(meter, "R").unwrap_or(40.0).max(1.0) as f32;
        let rect = MeterRect { anchor_x: x, anchor_y: y, left: x, top: y, w: r * 2.0, h: r * 2.0 };
        let Some(now) = self.now else { return rect };
        let phase = moon::at(&now).phase as f32;
        let (cx, cy) = (x + r, y + r);
        let disc = |radius: f32, x: f32, y: f32, fill, stroke| {
            Item::Shape(ShapeItem { kind: ShapeKind::Ellipse, x: x - radius, y: y - radius, w: radius * 2.0, h: radius * 2.0, fill, stroke })
        };
        items.push(disc(r, cx, cy, self.color(meter, "DarkColor"), None));
        let light = self.color(meter, "LightColor").unwrap_or(Color::WHITE);
        items.push(Item::Path(PathItem { segs: lit_side(cx, cy, r, phase, self.flag(meter, "South", false)), fill: Some(light), stroke: None, round: false }));
        if let Some(spots) = self.color(meter, "SpotColor").filter(|c| c.a > 0) {
            for (dx, dy, size) in [(-0.34, -0.30, 0.22), (0.18, -0.46, 0.13), (0.34, 0.06, 0.17), (-0.12, 0.30, 0.26), (0.30, 0.52, 0.10), (-0.56, 0.16, 0.10)] {
                items.push(disc(r * size, cx + r * dx, cy + r * dy, Some(spots), None));
            }
        }
        rect
    }
}

/// Primeiro dia do mês `offset` meses adiante; no mês de hoje, continua sendo hoje.
pub(super) fn shift_month(date: &DateTime, offset: i32) -> DateTime {
    if offset == 0 {
        return *date;
    }
    let months = date.year * 12 + date.month as i32 - 1 + offset;
    let (year, month) = (months.div_euclid(12), months.rem_euclid(12) as u32 + 1);
    DateTime {
        year,
        month,
        day: 1,
        weekday: DateTime::weekday_of(year, month, 1),
        hour: 0,
        minute: 0,
        second: 0,
        day_of_year: (DateTime::days(year, month, 1) - DateTime::days(year, 1, 1) + 1) as u32,
    }
}

/// A parte acesa: meia borda da Lua fechada pela elipse que separa o dia da noite.
fn lit_side(cx: f32, cy: f32, r: f32, phase: f32, south: bool) -> Vec<Seg> {
    let waxing = phase < 0.5;
    // Largura da elipse para o lado aceso: r na lua nova, 0 no quarto, -r na cheia.
    let edge = (phase * std::f32::consts::TAU).cos() * r;
    let side = if waxing != south { 1.0 } else { -1.0 };
    // Meia elipse em duas curvas, de cima para baixo ou de baixo para cima.
    const K: f32 = 0.552_284_8;
    let half = |w: f32, down: bool| {
        let s = if down { 1.0 } else { -1.0 };
        [
            Seg::Cubic([cx + w * K, cy - r * s, cx + w, cy - r * K * s, cx + w, cy]),
            Seg::Cubic([cx + w, cy + r * K * s, cx + w * K, cy + r * s, cx, cy + r * s]),
        ]
    };
    let mut segs = vec![Seg::Move(cx, cy - r)];
    segs.extend(half(r * side, true));
    segs.extend(half(edge * side, false));
    segs.push(Seg::Close);
    segs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Largura da parte acesa na linha do meio, em relação ao diâmetro.
    fn width(phase: f32) -> f32 {
        let segs = lit_side(0.0, 0.0, 1.0, phase, false);
        let middle: Vec<f32> = segs.iter().filter_map(|s| if let Seg::Cubic([.., x, y]) = s { (y.abs() < 1e-3).then_some(*x) } else { None }).collect();
        (middle[0] - middle[1]).abs() / 2.0
    }

    #[test]
    fn moon_fills_up_and_empties() {
        for (phase, wanted) in [(0.0, 0.0), (0.25, 0.5), (0.5, 1.0), (0.75, 0.5), (0.999, 0.0)] {
            assert!((width(phase) - wanted).abs() < 0.02, "fase {phase}: {}", width(phase));
        }
        // No hemisfério norte a crescente acende à direita; no sul, à esquerda.
        let side = |phase, south| match lit_side(0.0, 0.0, 1.0, phase, south)[1] {
            Seg::Cubic([.., x, _]) => x,
            _ => panic!(),
        };
        assert_eq!([side(0.2, false), side(0.2, true), side(0.8, false), side(0.8, true)], [1.0, -1.0, -1.0, 1.0]);
    }

    #[test]
    fn months_go_over_the_year_end() {
        let december = DateTime::parse("2026-12-27").unwrap();
        let next = shift_month(&december, 1);
        assert_eq!((next.year, next.month, next.day, next.weekday), (2027, 1, 1, 5));
        assert_eq!((shift_month(&december, -12).year, shift_month(&december, 0).day), (2025, 27));
    }
}
