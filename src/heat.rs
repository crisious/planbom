//! 5B V8: the heatmap's values, straight from the calculations: the duct airflow, the
//! hydronic pipe check, the KEC circuits on the trays, the quantity take-off with the unit
//! prices and the embodied carbon. Nothing is worked out here that a table does not show.

use crate::app::App;
use crate::model::{Kind, PipeSys};
use crate::view3d::{heatmap_color, Face, HeatmapMode};
use eframe::egui::Color32;
use std::collections::HashMap;
use std::sync::Arc;

/// An element the mode judges but has no value for.
pub const GREY: Color32 = Color32::from_rgb(0xB8, 0xBE, 0xC6);
/// Over the limit.
pub const RED: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);

/// One element's value.
#[derive(Clone, Debug, PartialEq)]
pub struct Heat {
    pub v: f64,
    /// The limit it is judged by; None: scaled by the largest value shown
    pub limit: Option<f64>,
    /// What the value is and where it comes from (the tooltip)
    pub text: String,
}

impl Heat {
    pub fn over(&self) -> bool {
        self.limit.is_some_and(|l| self.v > l)
    }
}

/// How the colours are scaled.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Scale {
    /// By the largest value shown
    #[default]
    Max,
    /// One limit for all (a setting)
    Limit(f64),
    /// Each element by its own limit (the KEC limit of its circuit)
    Each,
}

#[derive(Clone, Debug, Default)]
pub struct HeatMap {
    pub mode: HeatmapMode,
    pub values: HashMap<u64, Heat>,
    /// Elements the mode judges that have no value, and why
    pub none: HashMap<u64, String>,
    pub scale: Scale,
    /// Where the values and limits come from
    pub note: String,
}

/// What of a heatmap is shown: the largest value, the top of the scale, how many are over
/// their limit and how many have no value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HeatShown {
    pub max: f64,
    /// The top of a scale without a limit: the largest value, or with `TOP_FROM` values or
    /// more the one at 95 % of them (`capped`), so that one large value does not make all
    /// the others blue
    pub top: f64,
    pub capped: bool,
    pub over: usize,
    pub none: usize,
    pub judged: usize,
}

/// Values shown from which the top of a scale without a limit is the one at 95 %.
pub const TOP_FROM: usize = 20;

/// The colour of a value: 0.66 of the scale at the limit, red over it; without a limit the
/// share of the top of the scale, from blue to amber: red means only over a limit. A value
/// that is not a number is grey (no value).
pub fn heat_colour(h: &Heat, top: f64) -> Color32 {
    if !h.v.is_finite() || h.limit.is_some_and(|l| !l.is_finite()) {
        return GREY;
    }
    match h.limit {
        Some(l) if h.v > l => RED,
        Some(l) if l > 0.0 => heatmap_color((0.66 * h.v / l) as f32),
        Some(_) => heatmap_color(0.0),
        None => heatmap_color(if top > 0.0 { 0.66 * (h.v / top).min(1.0) as f32 } else { 0.0 }),
    }
}

/// Does an element have a value to colour by?
fn valued(h: &Heat) -> bool {
    h.v.is_finite() && h.limit.is_none_or(f64::is_finite)
}

/// The value at 95 % of them (the nearest rank), or the largest with fewer than `TOP_FROM`.
/// 5B-1 (review 2, later 2): a map that is mostly 0 has 0 there; then the largest is the
/// top, so that the few above 0 are not all "or more".
pub fn scale_top(mut v: Vec<f64>) -> (f64, bool) {
    v.sort_by(f64::total_cmp);
    match v.len() {
        0 => (0.0, false),
        n if n < TOP_FROM => (v[n - 1], false),
        n => match v[(n * 95).div_ceil(100) - 1] {
            t if t > 0.0 => (t, true),
            _ => (v[n - 1], false),
        },
    }
}

/// An element the mode does not judge: pale, so that the judged ones stand out.
fn pale(c: Color32) -> Color32 {
    let f = |a: u8| (a as f32 + (255.0 - a as f32) * 0.75).round() as u8;
    Color32::from_rgba_unmultiplied(f(c.r()), f(c.g()), f(c.b()), c.a())
}

/// The edges of a judged element.
fn dark(c: Color32) -> Color32 {
    let f = |a: u8| (a as f32 * 0.7).round() as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

impl HeatMap {
    /// Colour the faces, and say what of the map they show.
    pub fn paint(&self, faces: &mut [Face]) -> HeatShown {
        let mut seen: HashMap<u64, ()> = HashMap::new();
        let mut s = HeatShown::default();
        let mut shown = vec![];
        for f in faces.iter() {
            if f.id != 0 && seen.insert(f.id, ()).is_none() {
                if let Some(h) = self.values.get(&f.id).filter(|h| valued(h)) {
                    s.max = s.max.max(h.v);
                    s.over += h.over() as usize;
                    s.judged += 1;
                    shown.push(h.v);
                } else if self.none.contains_key(&f.id) || self.values.contains_key(&f.id) {
                    s.none += 1;
                    s.judged += 1;
                }
            }
        }
        (s.top, s.capped) = if self.scale == Scale::Max { scale_top(shown) } else { (s.max, false) };
        for f in faces.iter_mut() {
            // a judged element's edges in a darker shade of its colour: thin pipes and trays
            // show mostly their edges
            match self.values.get(&f.id) {
                Some(h) if f.id != 0 => (f.color, f.edge) = (heat_colour(h, s.top), dark(heat_colour(h, s.top))),
                _ if f.id != 0 && self.none.contains_key(&f.id) => (f.color, f.edge) = (GREY, dark(GREY)),
                _ => {
                    f.color = pale(f.color);
                    f.edge = pale(f.edge);
                }
            }
        }
        s
    }

    /// The tooltip of an element: its value, limit and verdict, or why it has none.
    pub fn tip(&self, id: u64) -> Option<String> {
        if let Some(h) = self.values.get(&id).filter(|h| valued(h)) {
            return Some(h.text.clone());
        }
        if self.values.contains_key(&id) {
            return Some(crate::i18n::t("값 없음: 숫자가 아님", "No value: not a number").into());
        }
        self.none.get(&id).map(|w| format!("{}: {w}", crate::i18n::t("값 없음", "No value")))
    }
}

fn verdict(over: bool) -> &'static str {
    if over {
        crate::i18n::t("한도 초과", "over the limit")
    } else {
        crate::i18n::t("한도 안", "within the limit")
    }
}

/// The values of a mode, from the engines (called only when the mode is on).
pub fn heat_values(app: &mut App, mode: HeatmapMode) -> HeatMap {
    use crate::i18n::t;
    let mut hm = HeatMap { mode, ..Default::default() };
    match mode {
        HeatmapMode::None => {}
        HeatmapMode::DuctVelocity | HeatmapMode::DuctFriction => {
            let vel = mode == HeatmapMode::DuctVelocity;
            let air = app.airflow();
            let lim = app.air.lim;
            let (limit, unit) = if vel { (lim.v_max, "m/s") } else { (lim.r_max, "Pa/m") };
            hm.scale = Scale::Limit(limit);
            hm.note = format!("{} {limit:.2} {unit} ({})", t("한도", "Limit"), t("설정값", "setting"));
            for d in &air.ducts {
                let x = if vel { d.v } else { d.r };
                if d.state == crate::airflow::State::NoAir || !d.measured() || !x.is_finite() {
                    hm.none.insert(d.id, d.state.name().to_string());
                    continue;
                }
                let text = format!("{x:.2} {unit}, {} {limit:.2} {unit} ({}): {}", t("한도", "limit"), t("설정값", "setting"), verdict(x > limit));
                hm.values.insert(d.id, Heat { v: x, limit: Some(limit), text });
            }
            for e in &app.proj.elements {
                if matches!(e.kind, Kind::Duct { .. }) && !hm.values.contains_key(&e.id) {
                    hm.none.entry(e.id).or_insert_with(|| t("풍량 계산에 없음", "Not in the airflow").into());
                }
            }
        }
        HeatmapMode::PipeVelocity | HeatmapMode::PipeFriction => {
            let vel = mode == HeatmapMode::PipeVelocity;
            let cfg = crate::mepeng::HydronicConfig { level: None, ..app.mepeng.hydro_cfg.clone() };
            let rep = crate::mepeng::analyze_hydronics(&app.proj, &cfg);
            let (limit, unit) = if vel { (cfg.max_velocity_ms as f64, "m/s") } else { (cfg.max_friction_pa_m as f64, "Pa/m") };
            hm.scale = Scale::Limit(limit);
            hm.note = format!("{} {limit:.2} {unit} ({}), {}", t("한도", "Limit"), t("설정값", "setting"), t("유량 표식(Q=)이 있는 배관만", "only pipes with a Q= tag"));
            for r in &rep.rows {
                if !r.flow_from_tag {
                    hm.none.insert(r.id, t("유량 표식(Q=) 없음", "No Q= flow tag").into());
                    continue;
                }
                let x = if vel { r.velocity_ms as f64 } else { r.friction_pa_m as f64 };
                let text = format!("{x:.2} {unit} ({:.1} LPM), {} {limit:.2} {unit} ({}): {}", r.flow_lpm, t("한도", "limit"), t("설정값", "setting"), verdict(x > limit));
                hm.values.insert(r.id, Heat { v: x, limit: Some(limit), text });
            }
            for e in &app.proj.elements {
                if let Kind::Pipe { sys, .. } = &e.kind {
                    if hm.values.contains_key(&e.id) || hm.none.contains_key(&e.id) {
                        continue;
                    }
                    let why = match sys {
                        PipeSys::Fire => t("소화배관은 평가 안 함", "Fire pipes are not judged"),
                        PipeSys::Sanitary => t("배수관은 평가 안 함", "Drain pipes are not judged"),
                        _ => t("유량 없음", "No flow"),
                    };
                    hm.none.insert(e.id, why.into());
                }
            }
        }
        HeatmapMode::VoltageDrop => {
            let cfg = crate::mepeng::TrayConfig { level: None, ..app.mepeng.tray_cfg.clone() };
            let rep = crate::mepeng::analyze_cable_trays(&app.proj, &cfg);
            hm.scale = Scale::Each;
            hm.note = t("KEC 회로 결과: 트레이를 지나는 가장 나쁜 회로, 한도는 회로마다", "KEC circuits: the worst circuit on the tray, each with its own limit").into();
            for r in &rep.rows {
                match &r.worst_circuit {
                    Some(c) if r.sys.is_power() => {
                        let (v, l) = (c.total_drop_pct as f64, c.limit_pct as f64);
                        let text = format!("{}: {}: {}", t("한도에 가장 가까운 회로", "The circuit nearest its limit"), c.text(), verdict(v > l));
                        hm.values.insert(r.id, Heat { v, limit: Some(l), text });
                    }
                    _ => {
                        hm.none.insert(r.id, r.drop_text());
                    }
                }
            }
        }
        HeatmapMode::Cost => {
            let holes = crate::schedule::openings(&app.proj);
            hm.scale = Scale::Max;
            hm.note = t("수량표 수량 x 단가", "Take-off quantity x unit price").into();
            for e in &app.proj.elements {
                let Some((key, q)) = crate::schedule::quantity_with(e, &holes) else { continue };
                match app.proj.prices.get(&key) {
                    Some(&up) if up > 0.0 => {
                        let v = (up * q).round();
                        let text = format!("{key}: {q:.2} x {} = {}{}", crate::schedule::won(up), crate::schedule::won(v), t("원", " KRW"));
                        hm.values.insert(e.id, Heat { v, limit: None, text });
                    }
                    _ => {
                        hm.none.insert(e.id, format!("{} ({key})", t("단가 없음", "No unit price")));
                    }
                }
            }
        }
        HeatmapMode::EmbodiedCarbon => {
            hm.scale = Scale::Max;
            hm.note = t("장비는 유형별 고정 질량", "Equipment: a fixed mass per type").into();
            for (id, v) in crate::hvacload::element_embodied_carbon_map(&app.proj) {
                hm.values.insert(id, Heat { v: v as f64, limit: None, text: format!("{v:.1} kgCO2e") });
            }
        }
    }
    hm
}

impl App {
    /// The heatmap of the current mode, made again only when what it reads changes.
    pub fn heat_map(&mut self) -> Option<Arc<HeatMap>> {
        use std::hash::{Hash, Hasher};
        if self.heatmap_mode == HeatmapMode::None {
            self.heat = None;
            return None;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.heatmap_mode as u8, self.heat_stamp()).hash(&mut h);
        let key = h.finish();
        if let Some((k, m)) = &self.heat {
            if *k == key {
                return Some(m.clone());
            }
        }
        let m = Arc::new(heat_values(self, self.heatmap_mode));
        self.heat = Some((key, m.clone()));
        Some(m)
    }
}

/// The words of the legend: the grey line, the lines under it, and the ticks under the bar
/// (where on it, 0..1, and what).
pub fn legend_text(hm: &HeatMap, s: HeatShown, linked: bool) -> (String, Vec<String>, Vec<(f32, String)>) {
    use crate::i18n::t;
    let cost = hm.mode == HeatmapMode::Cost;
    let num = |v: f64| if cost { crate::schedule::won(v) } else { format!("{v:.2}") };
    let mut lines: Vec<String> = vec![];
    if hm.scale != Scale::Max {
        lines.push(format!("{} {}{}", t("한도 초과", "Over the limit"), s.over, t("개", "")));
    }
    let grey = format!("{} {}{}", if cost { t("단가 없음", "No unit price") } else { t("값 없음", "No value") }, s.none, t("개", ""));
    lines.push(hm.note.clone());
    if cost {
        lines.push(t("피팅과 입상 금액은 색에 들어가지 않음", "Fittings and risers are not in the colours").into());
    }
    lines.push(t("옅은 요소: 이 모드가 보지 않는 것", "Pale: not judged by this mode").into());
    if linked {
        lines.push(t("링크 모델은 평가 안 함", "Linked models are not judged").into());
    }
    let mut ticks = vec![(0.0, "0".to_string())];
    match hm.scale {
        Scale::Limit(l) => {
            ticks.push((0.33, num(l * 0.5)));
            ticks.push((0.66, format!("{} {}", t("한도", "limit"), num(l))));
        }
        Scale::Each => {
            ticks.push((0.33, t("한도의 1/2", "half the limit").into()));
            ticks.push((0.66, t("회로 한도", "circuit limit").into()));
        }
        Scale::Max if s.top > 0.0 => {
            ticks.push((0.5, num(s.top * 0.5)));
            ticks.push((1.0, if s.capped { format!("{} {}", num(s.top), t("이상", "or more")) } else { num(s.top) }));
        }
        Scale::Max => {}
    }
    (grey, lines, ticks)
}

/// The legend at the top left of the 3D view: the kind and unit, 0, the middle, the limit,
/// how many are over it and how many have no value (grey), and where the values come from.
pub fn paint_legend(painter: &eframe::egui::Painter, rect: eframe::egui::Rect, hm: &HeatMap, s: HeatShown, linked: bool) {
    use eframe::egui::{pos2, vec2, Align2, Rect, Stroke};
    let ink = Color32::from_rgb(0x1E, 0x29, 0x3B);
    let dim = Color32::from_rgb(0x47, 0x55, 0x69);
    let small = crate::theme::font(8.5);
    let (grey_line, lines, ticks) = legend_text(hm, s, linked);
    let w = 250.0;
    let h = 50.0 + 13.0 * (lines.len() as f32 + 1.0);
    let br = Rect::from_min_size(pos2(rect.left() + 8.0, rect.top() + 8.0), vec2(w, h));
    painter.rect_filled(br, 4.0, Color32::from_rgba_unmultiplied(255, 255, 255, 235));
    painter.rect_stroke(br, 4.0, Stroke::new(1.0, Color32::from_rgb(0xCB, 0xD5, 0xE1)), eframe::egui::StrokeKind::Inside);
    let title = format!("{} ({})", hm.mode.label(), hm.mode.unit());
    painter.text(pos2(br.left() + 6.0, br.top() + 5.0), Align2::LEFT_TOP, title, crate::theme::font(10.5), ink);
    let bar = Rect::from_min_size(pos2(br.left() + 6.0, br.top() + 22.0), vec2(w - 12.0, 8.0));
    let steps = 24;
    for i in 0..steps {
        let (u0, u1) = (i as f32 / steps as f32, (i + 1) as f32 / steps as f32);
        let seg = Rect::from_min_max(pos2(bar.left() + bar.width() * u0, bar.top()), pos2(bar.left() + bar.width() * u1, bar.bottom()));
        painter.rect_filled(seg, 0.0, bar_colour(hm.scale, u0, u1));
    }
    let at = |u: f32| bar.left() + bar.width() * u;
    for (u, text) in ticks {
        let align = if u == 0.0 { Align2::LEFT_TOP } else if u == 1.0 { Align2::RIGHT_TOP } else { Align2::CENTER_TOP };
        painter.line_segment([pos2(at(u), bar.top() - 2.0), pos2(at(u), bar.bottom() + 2.0)], Stroke::new(1.0, ink));
        painter.text(pos2(at(u), bar.bottom() + 2.0), align, text, small.clone(), dim);
    }
    let mut y = bar.bottom() + 16.0;
    // the grey box of the elements without a value
    let sw = Rect::from_min_size(pos2(br.left() + 6.0, y + 1.0), vec2(10.0, 9.0));
    painter.rect_filled(sw, 1.0, GREY);
    painter.text(pos2(sw.right() + 4.0, y), Align2::LEFT_TOP, grey_line, small.clone(), ink);
    y += 13.0;
    for l in lines {
        painter.text(pos2(br.left() + 6.0, y), Align2::LEFT_TOP, l, small.clone(), dim);
        y += 13.0;
    }
}

/// The colour of the bar from u0 to u1 (of 0..1): with a limit the last third is over it,
/// red; without one the bar runs from blue to amber, as the elements.
pub fn bar_colour(scale: Scale, u0: f32, u1: f32) -> Color32 {
    match scale {
        Scale::Max => heatmap_color(0.66 * (u0 + u1) * 0.5),
        _ if u0 >= 0.66 => RED,
        _ => heatmap_color((u0 + u1) * 0.5),
    }
}

#[cfg(test)]
#[path = "heat_tests.rs"]
mod tests;
