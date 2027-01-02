//! Properties palette, project browser and dialog windows.

use crate::app::{App, Pane, Tool};
use crate::i18n::t;
use crate::icons::{self, Icon};
use crate::model::*;
use crate::schedule::Sched;
use crate::theme;
use crate::view3d::VisualStyle;
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, RichText, Sense, Stroke, UiBuilder};
use std::collections::BTreeSet;

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum PVal {
    F(f32),
    S(String),
    B(bool),
    Ds(DuctSys),
    Ps(PipeSys),
    Ts(crate::model::TraySys),
    Wt(WallType),
    Et(EquipType),
    Lvl(usize),
    Ro(String),
}

struct Field {
    key: &'static str,
    label: &'static str,
    group: u8,
    val: PVal,
    min: f32,
    max: f32,
}

const G_CONS: u8 = 0;
const G_DIM: u8 = 1;
const G_SYS: u8 = 2;
const G_TEXT: u8 = 3;
const G_ID: u8 = 4;

fn group_name(g: u8) -> &'static str {
    match g {
        G_CONS => t("구속조건", "Constraints"),
        G_DIM => t("치수", "Dimensions"),
        G_SYS => t("기계", "Mechanical"),
        G_TEXT => t("텍스트", "Text"),
        _ => t("식별 데이터", "Identity Data"),
    }
}

fn fl(key: &'static str, label: &'static str, group: u8, v: f32, min: f32, max: f32) -> Field {
    Field { key, label, group, val: PVal::F(v), min, max }
}
fn fv(key: &'static str, label: &'static str, group: u8, val: PVal) -> Field {
    Field { key, label, group, val, min: 0.0, max: 0.0 }
}

fn fields(e: &Element, proj: &Project) -> Vec<Field> {
    let mut f = vec![];
    let ro = |key: &'static str, label: &'static str, group: u8, s: String| fv(key, label, group, PVal::Ro(s));
    if !matches!(e.kind, Kind::Door { .. } | Kind::Window { .. } | Kind::Grid { .. }) {
        f.push(fv("level", t("레벨", "Level"), G_CONS, PVal::Lvl(e.level)));
    }
    match &e.kind {
        Kind::Wall { a, b, t: th, h, wt } => {
            f.push(fv("wt", t("벽 유형", "Wall type"), G_CONS, PVal::Wt(*wt)));
            f.push(fl("h", t("높이", "Unconnected height"), G_CONS, *h, 100.0, 30000.0));
            f.push(fl("t", t("두께", "Thickness"), G_DIM, *th, 50.0, 2000.0));
            f.push(ro("len", t("길이", "Length"), G_DIM, fmt_len(a.dist(*b))));
            f.push(ro("area", t("면적", "Area"), G_DIM, format!("{:.2} m²", a.dist(*b) * h / 1.0e6)));
        }
        Kind::Door { d, w, h, flip, host } => {
            f.push(ro("host", t("호스트", "Host"), G_CONS, format!("{} #{}", Cat::Wall.name(), host)));
            f.push(fl("d", t("벽 시작점에서 거리", "Distance from wall start"), G_CONS, *d, 0.0, 1.0e6));
            f.push(fl("w", t("폭", "Width"), G_DIM, *w, 300.0, 5000.0));
            f.push(fl("h", t("높이", "Height"), G_DIM, *h, 1000.0, 5000.0));
            f.push(fv("flip", t("반대쪽으로 열기", "Flip swing"), G_DIM, PVal::B(*flip)));
        }
        Kind::Window { d, w, h, sill, host } => {
            f.push(ro("host", t("호스트", "Host"), G_CONS, format!("{} #{}", Cat::Wall.name(), host)));
            f.push(fl("d", t("벽 시작점에서 거리", "Distance from wall start"), G_CONS, *d, 0.0, 1.0e6));
            f.push(fl("sill", t("창대 높이", "Sill height"), G_CONS, *sill, 0.0, 5000.0));
            f.push(fl("w", t("폭", "Width"), G_DIM, *w, 200.0, 10000.0));
            f.push(fl("h", t("높이", "Height"), G_DIM, *h, 200.0, 5000.0));
        }
        Kind::Column { w, d, h, .. } => {
            f.push(fl("h", t("높이", "Height"), G_CONS, *h, 100.0, 30000.0));
            f.push(fl("w", t("폭", "Width"), G_DIM, *w, 50.0, 5000.0));
            f.push(fl("dd", t("깊이", "Depth"), G_DIM, *d, 50.0, 5000.0));
        }
        Kind::Room { a, b, name, num } => {
            f.push(fv("num", t("번호", "Number"), G_ID, PVal::S(num.clone())));
            f.push(fv("name", t("이름", "Name"), G_ID, PVal::S(name.clone())));
            let (w, h) = ((b.x - a.x).abs(), (b.y - a.y).abs());
            f.push(ro("area", t("면적", "Area"), G_DIM, format!("{:.2} m²", w * h / 1.0e6)));
            f.push(ro("perim", t("둘레", "Perimeter"), G_DIM, fmt_len(2.0 * (w + h))));
        }
        Kind::Grid { label, .. } => {
            f.push(fv("label", t("이름", "Name"), G_ID, PVal::S(label.clone())));
            f.push(ro("len", t("길이", "Length"), G_DIM, fmt_len(e.length())));
        }
        Kind::Duct { w, h, z, sys, a, b } => {
            f.push(fl("z", t("간격띄우기", "Offset"), G_CONS, *z, 0.0, 20000.0));
            f.push(fl("w", t("폭", "Width"), G_DIM, *w, 50.0, 4000.0));
            f.push(fl("h", t("높이", "Height"), G_DIM, *h, 50.0, 3000.0));
            f.push(ro("len", t("길이", "Length"), G_DIM, fmt_len(a.dist(*b))));
            f.push(ro("area", t("표면적", "Surface area"), G_DIM, format!("{:.2} m²", 2.0 * (w + h) * a.dist(*b) / 1.0e6)));
            f.push(fv("sys", t("시스템 유형", "System type"), G_SYS, PVal::Ds(*sys)));
        }
        Kind::Pipe { dia, z, sys, a, b } => {
            f.push(fl("z", t("간격띄우기", "Offset"), G_CONS, *z, 0.0, 20000.0));
            f.push(fl("dia", t("지름", "Diameter"), G_DIM, *dia, 10.0, 600.0));
            f.push(ro("len", t("길이", "Length"), G_DIM, fmt_len(a.dist(*b))));
            f.push(fv("psys", t("시스템 유형", "System type"), G_SYS, PVal::Ps(*sys)));
        }
        Kind::Tray { w, h, z, a, b, sys } => {
            f.push(fl("z", t("간격띄우기", "Offset"), G_CONS, *z, 0.0, 20000.0));
            f.push(fl("w", t("폭", "Width"), G_DIM, *w, 50.0, 2000.0));
            f.push(fl("h", t("높이", "Height"), G_DIM, *h, 20.0, 500.0));
            f.push(ro("len", t("길이", "Length"), G_DIM, fmt_len(a.dist(*b))));
            f.push(fv("tsys", t("시스템 유형", "System type"), G_SYS, PVal::Ts(*sys)));
        }
        Kind::Terminal { size, flow, z, sys, .. } => {
            f.push(fl("z", t("간격띄우기", "Offset"), G_CONS, *z, 0.0, 20000.0));
            f.push(fl("size", t("크기", "Size"), G_DIM, *size, 100.0, 2000.0));
            f.push(fl("flow", t("풍량 (m³/h)", "Airflow (m³/h)"), G_SYS, *flow, 0.0, 50000.0));
            f.push(fv("sys", t("시스템 유형", "System type"), G_SYS, PVal::Ds(*sys)));
        }
        Kind::Equip { w, d, h, rot, et: EquipType::Custom(pid), name, .. } => {
            // size and mass come from the part model (edit it in Part Modeling)
            f.push(fl("rot", t("회전 (°)", "Rotation (°)"), G_CONS, rot.to_degrees().rem_euclid(360.0), -360.0, 720.0));
            f.push(fv("et", t("장비 유형", "Equipment type"), G_SYS, PVal::Et(EquipType::Custom(*pid))));
            f.push(ro("w", t("폭", "Width"), G_DIM, format!("{:.0}", w)));
            f.push(ro("dd", t("깊이", "Depth"), G_DIM, format!("{:.0}", d)));
            f.push(ro("hh", t("높이", "Height"), G_DIM, format!("{:.0}", h)));
            if let Some(info) = crate::parts::info(*pid) {
                f.push(ro("mat", t("재질", "Material"), G_DIM, info.material.name().to_string()));
                f.push(ro("mass", t("질량", "Mass"), G_DIM, format!("{:.2} kg", info.mass)));
            }
            f.push(fv("name", t("장비 번호", "Tag"), G_ID, PVal::S(name.clone())));
        }
        Kind::Equip { w, d, h, rot, et, name, .. } => {
            f.push(fl("rot", t("회전 (°)", "Rotation (°)"), G_CONS, rot.to_degrees().rem_euclid(360.0), -360.0, 720.0));
            f.push(fv("et", t("장비 유형", "Equipment type"), G_SYS, PVal::Et(*et)));
            f.push(fl("w", t("폭", "Width"), G_DIM, *w, 100.0, 20000.0));
            f.push(fl("dd", t("깊이", "Depth"), G_DIM, *d, 100.0, 20000.0));
            f.push(fl("hh", t("높이", "Height"), G_DIM, *h, 100.0, 10000.0));
            f.push(fv("name", t("장비 번호", "Tag"), G_ID, PVal::S(name.clone())));
        }
        Kind::Sprinkler { z, .. } => {
            f.push(fl("z", t("간격띄우기", "Offset"), G_CONS, *z, 0.0, 20000.0));
        }
        Kind::Light { w, d, z, rot, .. } => {
            f.push(fl("z", t("간격띄우기", "Offset"), G_CONS, *z, 0.0, 20000.0));
            f.push(fl("rot", t("회전 (°)", "Rotation (°)"), G_CONS, rot.to_degrees().rem_euclid(360.0), -360.0, 720.0));
            f.push(fl("w", t("폭", "Width"), G_DIM, *w, 100.0, 5000.0));
            f.push(fl("dd", t("깊이", "Depth"), G_DIM, *d, 100.0, 5000.0));
        }
        Kind::Panel { w, d, h, name, .. } => {
            f.push(fl("w", t("폭", "Width"), G_DIM, *w, 100.0, 5000.0));
            f.push(fl("dd", t("깊이", "Depth"), G_DIM, *d, 100.0, 5000.0));
            f.push(fl("hh", t("높이", "Height"), G_DIM, *h, 100.0, 5000.0));
            f.push(fv("name", t("패널 이름", "Panel name"), G_ID, PVal::S(name.clone())));
        }
        Kind::Dim { a, b, off } => {
            f.push(fl("off", t("치수선 간격", "Line offset"), G_CONS, *off, -1.0e6, 1.0e6));
            f.push(ro("len", t("값", "Value"), G_DIM, fmt_len(a.dist(*b))));
        }
        Kind::Text { s, size, .. } => {
            f.push(fv("text", t("문자", "Text"), G_TEXT, PVal::S(s.clone())));
            f.push(fl("tsize", t("문자 크기 (mm)", "Text size (mm)"), G_TEXT, *size, 0.5, 50.0));
        }
    }
    let _ = proj;
    f.push(fv("mark", t("마크", "Mark"), G_ID, PVal::S(e.mark.clone())));
    f.push(fv("note", t("주석", "Comments"), G_ID, PVal::S(e.note.clone())));
    f
}

fn set_field(e: &mut Element, key: &str, val: &PVal) {
    let num = match val {
        PVal::F(v) => *v,
        _ => 0.0,
    };
    match (key, val) {
        ("level", PVal::Lvl(l)) => {
            e.level = *l;
            return;
        }
        ("mark", PVal::S(s)) => {
            e.mark = s.clone();
            return;
        }
        ("note", PVal::S(s)) => {
            e.note = s.clone();
            return;
        }
        _ => {}
    }
    match &mut e.kind {
        Kind::Wall { t: th, h, wt, .. } => match (key, val) {
            ("wt", PVal::Wt(w)) => {
                *wt = *w;
                *th = w.thickness();
            }
            ("h", _) => *h = num,
            ("t", _) => *th = num,
            _ => {}
        },
        Kind::Door { d, w, h, flip, .. } => match (key, val) {
            ("d", _) => *d = num,
            ("w", _) => *w = num,
            ("h", _) => *h = num,
            ("flip", PVal::B(b)) => *flip = *b,
            _ => {}
        },
        Kind::Window { d, w, h, sill, .. } => match key {
            "d" => *d = num,
            "w" => *w = num,
            "h" => *h = num,
            "sill" => *sill = num,
            _ => {}
        },
        Kind::Column { w, d, h, .. } => match key {
            "w" => *w = num,
            "dd" => *d = num,
            "h" => *h = num,
            _ => {}
        },
        Kind::Room { name, num: n, .. } => match (key, val) {
            ("name", PVal::S(s)) => *name = s.clone(),
            ("num", PVal::S(s)) => *n = s.clone(),
            _ => {}
        },
        Kind::Grid { label, .. } => {
            if let ("label", PVal::S(s)) = (key, val) {
                *label = s.clone();
            }
        }
        Kind::Duct { w, h, z, sys, .. } => match (key, val) {
            ("z", _) => *z = num,
            ("w", _) => *w = num,
            ("h", _) => *h = num,
            ("sys", PVal::Ds(s)) => *sys = *s,
            _ => {}
        },
        Kind::Pipe { dia, z, sys, .. } => match (key, val) {
            ("z", _) => *z = num,
            ("dia", _) => *dia = num,
            ("psys", PVal::Ps(s)) => *sys = *s,
            _ => {}
        },
        Kind::Tray { w, h, z, sys, .. } => match (key, val) {
            ("z", _) => *z = num,
            ("w", _) => *w = num,
            ("h", _) => *h = num,
            ("tsys", PVal::Ts(s)) => *sys = *s,
            _ => {}
        },
        Kind::Terminal { size, flow, z, sys, .. } => match (key, val) {
            ("z", _) => *z = num,
            ("size", _) => *size = num,
            ("flow", _) => *flow = num,
            ("sys", PVal::Ds(s)) => *sys = *s,
            _ => {}
        },
        Kind::Equip { w, d, h, rot, et, name, .. } => match (key, val) {
            ("rot", _) => *rot = num.to_radians(),
            ("et", PVal::Et(x)) => {
                *et = *x;
                let (a, b, c) = x.size();
                *w = a;
                *d = b;
                *h = c;
            }
            ("w", _) if !et.is_custom() => *w = num,
            ("dd", _) if !et.is_custom() => *d = num,
            ("hh", _) if !et.is_custom() => *h = num,
            ("name", PVal::S(s)) => *name = s.clone(),
            _ => {}
        },
        Kind::Sprinkler { z, .. } => {
            if key == "z" {
                *z = num;
            }
        }
        Kind::Light { w, d, z, rot, .. } => match key {
            "z" => *z = num,
            "rot" => *rot = num.to_radians(),
            "w" => *w = num,
            "dd" => *d = num,
            _ => {}
        },
        Kind::Panel { w, d, h, name, .. } => match (key, val) {
            ("w", _) => *w = num,
            ("dd", _) => *d = num,
            ("hh", _) => *h = num,
            ("name", PVal::S(s)) => *name = s.clone(),
            _ => {}
        },
        Kind::Dim { off, .. } => {
            if key == "off" {
                *off = num;
            }
        }
        Kind::Text { s, size, .. } => match (key, val) {
            ("text", PVal::S(x)) => *s = x.clone(),
            ("tsize", _) => *size = num,
            _ => {}
        },
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Preset {
    Wall(WallType),
    Duct(f32, f32),
    Pipe(f32),
    Tray(f32, f32),
    Term(f32),
    Equip(EquipType),
    Door(f32, f32),
    Win(f32, f32),
    Col(f32, f32),
    Light(f32, f32),
    Text(f32),
}

fn presets(cat: Cat) -> Vec<(String, Preset)> {
    match cat {
        Cat::Wall => WallType::ALL.iter().map(|w| (w.name().to_string(), Preset::Wall(*w))).collect(),
        Cat::Duct => [(200.0, 200.0), (250.0, 200.0), (300.0, 250.0), (400.0, 250.0), (400.0, 300.0), (500.0, 300.0), (600.0, 400.0), (800.0, 400.0), (1000.0, 500.0)]
            .iter()
            .map(|(w, h)| (format!("{} {:.0}x{:.0}", t("사각 덕트", "Rect. duct"), w, h), Preset::Duct(*w, *h)))
            .collect(),
        Cat::Pipe => [15.0, 20.0, 25.0, 32.0, 40.0, 50.0, 65.0, 80.0, 100.0, 125.0, 150.0, 200.0].iter().map(|d| (format!("{} Ø{:.0}", t("강관", "Steel"), d), Preset::Pipe(*d))).collect(),
        Cat::Tray => [(100.0, 50.0), (200.0, 100.0), (300.0, 100.0), (450.0, 100.0), (600.0, 150.0)].iter().map(|(w, h)| (format!("{:.0}x{:.0}", w, h), Preset::Tray(*w, *h))).collect(),
        Cat::Terminal => [300.0, 450.0, 600.0].iter().map(|s| (format!("{:.0}x{:.0}", s, s), Preset::Term(*s))).collect(),
        Cat::Equip => EquipType::ALL
            .iter()
            .map(|e| (e.name().to_string(), Preset::Equip(*e)))
            .chain(crate::parts::library().into_iter().map(|(id, n)| (format!("{} {}", t("부품:", "Part:"), n), Preset::Equip(EquipType::Custom(id)))))
            .collect(),
        Cat::Door => [(800.0, 2100.0), (900.0, 2100.0), (1000.0, 2100.0), (1200.0, 2100.0), (1800.0, 2100.0)].iter().map(|(w, h)| (format!("{:.0} x {:.0}", w, h), Preset::Door(*w, *h))).collect(),
        Cat::Window => [(900.0, 1200.0), (1200.0, 1500.0), (1800.0, 1500.0), (2400.0, 1800.0)].iter().map(|(w, h)| (format!("{:.0} x {:.0}", w, h), Preset::Win(*w, *h))).collect(),
        Cat::Column => [(400.0, 400.0), (500.0, 500.0), (600.0, 600.0), (800.0, 800.0)].iter().map(|(w, h)| (format!("{:.0} x {:.0}", w, h), Preset::Col(*w, *h))).collect(),
        Cat::Light => [(600.0, 600.0), (1200.0, 300.0), (1200.0, 600.0)].iter().map(|(w, h)| (format!("{:.0} x {:.0}", w, h), Preset::Light(*w, *h))).collect(),
        Cat::Text => [2.0, 2.5, 3.0, 3.5, 5.0].iter().map(|s| (format!("{:.1}mm", s), Preset::Text(*s))).collect(),
        _ => vec![],
    }
}

fn apply_preset(k: &mut Kind, p: Preset) {
    match (k, p) {
        (Kind::Wall { wt, t: th, .. }, Preset::Wall(w)) => {
            *wt = w;
            *th = w.thickness();
        }
        (Kind::Duct { w, h, .. }, Preset::Duct(a, b)) | (Kind::Tray { w, h, .. }, Preset::Tray(a, b)) => {
            *w = a;
            *h = b;
        }
        (Kind::Pipe { dia, .. }, Preset::Pipe(d)) => *dia = d,
        (Kind::Terminal { size, .. }, Preset::Term(s)) => *size = s,
        (Kind::Equip { et, w, d, h, .. }, Preset::Equip(e)) => {
            *et = e;
            let (a, b, c) = e.size();
            *w = a;
            *d = b;
            *h = c;
        }
        (Kind::Door { w, h, .. }, Preset::Door(a, b)) | (Kind::Window { w, h, .. }, Preset::Win(a, b)) => {
            *w = a;
            *h = b;
        }
        (Kind::Column { w, d, .. }, Preset::Col(a, b)) | (Kind::Light { w, d, .. }, Preset::Light(a, b)) => {
            *w = a;
            *d = b;
        }
        (Kind::Text { size, .. }, Preset::Text(s)) => *size = s,
        _ => {}
    }
}

pub fn cat_icon(c: Cat) -> Icon {
    match c {
        Cat::Wall => Icon::Wall,
        Cat::Door => Icon::Door,
        Cat::Window => Icon::Window,
        Cat::Column => Icon::Column,
        Cat::Room => Icon::Room,
        Cat::Grid => Icon::Grid,
        Cat::Duct => Icon::Duct,
        Cat::Pipe => Icon::Pipe,
        Cat::Tray => Icon::Tray,
        Cat::Terminal => Icon::Terminal,
        Cat::Equip => Icon::Equip,
        Cat::Sprinkler => Icon::Sprinkler,
        Cat::Light => Icon::Light,
        Cat::Panel => Icon::Panel,
        Cat::Dim => Icon::Dim,
        Cat::Text => Icon::Text,
    }
}

/// Two-column property row; returns (label rect, value rect).
pub(crate) fn row(ui: &mut egui::Ui, label: &str, h: f32) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let split = rect.left() + (rect.width() * 0.47).round();
    let lr = Rect::from_min_max(rect.min, pos2(split, rect.max.y));
    let vr = Rect::from_min_max(pos2(split, rect.min.y), rect.max);
    let p = ui.painter();
    p.rect_filled(lr, 0.0, Color32::from_rgb(0xF7, 0xF8, 0xFA));
    p.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, theme::GRID_LINE));
    p.line_segment([pos2(split, rect.top()), pos2(split, rect.bottom())], Stroke::new(1.0, theme::GRID_LINE));
    p.with_clip_rect(lr.shrink2(vec2(3.0, 0.0))).text(pos2(lr.left() + 6.0, lr.center().y), Align2::LEFT_CENTER, label, theme::font(12.0), theme::TEXT);
    vr
}

pub(crate) fn group_header(ui: &mut egui::Ui, label: &str, open: &mut bool) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, 0.0, theme::GROUP_ROW);
    p.line_segment([rect.left_bottom(), rect.right_bottom()], Stroke::new(1.0, theme::GRID_LINE));
    p.text(pos2(rect.left() + 6.0, rect.center().y), Align2::LEFT_CENTER, label, theme::bold_font(12.0), theme::TEXT);
    p.text(pos2(rect.right() - 12.0, rect.center().y), Align2::CENTER_CENTER, if *open { "⏶" } else { "⏷" }, theme::font(10.0), theme::TEXT_DIM);
    if resp.clicked() {
        *open = !*open;
    }
}

pub(crate) fn value_text(ui: &mut egui::Ui, vr: Rect, s: &str, dim: bool) {
    ui.painter().with_clip_rect(vr).text(pos2(vr.left() + 6.0, vr.center().y), Align2::LEFT_CENTER, s, theme::font(12.0), if dim { theme::TEXT_DIM } else { theme::TEXT });
}

pub(crate) fn in_rect<R>(ui: &mut egui::Ui, r: Rect, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.scope_builder(UiBuilder::new().max_rect(r), f).inner
}

impl App {
    pub fn dock(&mut self, ui: &mut egui::Ui) {
        let avail = ui.available_rect_before_wrap();
        // The panel is as wide as what is in it: claim all of it, or it gets a pixel
        // narrower with every frame and never keeps the width it was dragged to.
        ui.expand_to_include_rect(avail);
        self.marks.insert("dock", avail);
        self.marks.insert("dock_edge", Rect::from_center_size(pos2(avail.right() + 2.0, avail.center().y), vec2(4.0, 4.0)));
        if self.show_props && self.show_browser {
            let h =crate::model::clamp_mid(avail.height() * 0.47, 220.0, avail.height() - 140.0);
            let r1 = Rect::from_min_size(avail.min, vec2(avail.width(), h));
            let r2 = Rect::from_min_max(pos2(avail.left(), r1.bottom() + 5.0), avail.max);
            self.panel_frame(ui, r1, 0);
            self.panel_frame(ui, r2, 1);
        } else if self.show_props {
            self.panel_frame(ui, avail, 0);
        } else {
            self.panel_frame(ui, avail, 1);
        }
    }

    fn panel_frame(&mut self, ui: &mut egui::Ui, rect: Rect, which: u8) {
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 2.0, theme::PANEL_BG);
        let hr = Rect::from_min_size(rect.min, vec2(rect.width(), 22.0));
        painter.rect_filled(hr, egui::CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 }, theme::PANEL_HEADER);
        painter.line_segment([hr.left_bottom(), hr.right_bottom()], Stroke::new(1.0, theme::PANEL_HEADER_STROKE));
        painter.rect_stroke(rect, 2.0, Stroke::new(1.0, theme::PANEL_HEADER_STROKE), egui::StrokeKind::Inside);
        let title = if which == 0 {
            t("속성", "Properties").to_string()
        } else {
            format!("{} - {}", t("프로젝트 탐색기", "Project Browser"), self.proj.name)
        };
        painter.with_clip_rect(hr.shrink(2.0)).text(pos2(hr.left() + 7.0, hr.center().y), Align2::LEFT_CENTER, title, theme::font(12.0), theme::TEXT);
        let cr = Rect::from_center_size(pos2(hr.right() - 12.0, hr.center().y), vec2(14.0, 14.0));
        let cresp = ui.interact(cr, egui::Id::new(("panel_close", which)), Sense::click());
        painter.rect(cr, 2.0, if cresp.hovered() { theme::BTN_HOVER } else { Color32::from_rgb(0xEE, 0xF2, 0xF7) }, Stroke::new(1.0, Color32::from_rgb(0xA8, 0xB4, 0xC4)), egui::StrokeKind::Inside);
        painter.line_segment([cr.center() + vec2(-3.0, -3.0), cr.center() + vec2(3.0, 3.0)], Stroke::new(1.2, theme::TEXT));
        painter.line_segment([cr.center() + vec2(3.0, -3.0), cr.center() + vec2(-3.0, 3.0)], Stroke::new(1.2, theme::TEXT));
        if cresp.on_hover_text(t("닫기 (뷰 탭에서 다시 열기)", "Close (reopen from the View tab)")).clicked() {
            if which == 0 {
                self.show_props = false;
            } else {
                self.show_browser = false;
            }
        }
        let body = Rect::from_min_max(pos2(rect.left() + 1.0, hr.bottom() + 1.0), pos2(rect.right() - 1.0, rect.bottom() - 1.0));
        in_rect(ui, body, |ui| {
            ui.set_clip_rect(body);
            if which == 0 {
                self.properties(ui, body);
            } else {
                self.browser(ui, body);
            }
        });
    }

    // ------------------------------------------------------------------
    // properties
    // ------------------------------------------------------------------

    pub(crate) fn proto(&self) -> Option<Element> {
        let d = &self.defaults;
        let o = p2(0.0, 0.0);
        let x = p2(1000.0, 0.0);
        let kind = match self.tool {
            Tool::Wall => Kind::Wall { a: o, b: x, t: d.wall_type.thickness(), h: d.wall_h, wt: d.wall_type },
            Tool::Duct => Kind::Duct { a: o, b: x, w: d.duct_w, h: d.duct_h, z: d.duct_z, sys: d.duct_sys },
            Tool::Pipe => Kind::Pipe { a: o, b: x, dia: d.pipe_dia, z: d.pipe_z, sys: d.pipe_sys },
            Tool::Tray => Kind::Tray { a: o, b: x, w: d.tray_w, h: d.tray_h, z: d.tray_z, sys: d.tray_sys },
            Tool::Terminal => Kind::Terminal { p: o, size: d.term_size, flow: d.term_flow, z: 2700.0, sys: d.term_sys },
            Tool::Equip => {
                let (w, dd, h) = d.equip_type.size();
                Kind::Equip { p: o, w, d: dd, h, rot: d.rot, et: d.equip_type, name: d.equip_type.prefix().to_string() }
            }
            Tool::Door => Kind::Door { host: 0, d: 0.0, w: d.door_w, h: d.door_h, flip: false },
            Tool::Window => Kind::Window { host: 0, d: 0.0, w: d.win_w, h: d.win_h, sill: d.win_sill },
            Tool::Column => Kind::Column { p: o, w: d.col_w, d: d.col_d, h: d.wall_h },
            Tool::Light => Kind::Light { p: o, w: d.light_w, d: d.light_d, z: 2700.0, rot: d.rot },
            Tool::Text => Kind::Text { p: o, s: String::new(), size: d.text_size },
            Tool::Sprinkler => Kind::Sprinkler { p: o, z: 2700.0 },
            Tool::Panel => Kind::Panel { p: o, w: 800.0, d: 250.0, h: 1800.0, rot: d.rot, name: "EP".into() },
            Tool::Room => Kind::Room { a: o, b: x, name: t("룸", "Room").into(), num: String::new() },
            Tool::Grid => Kind::Grid { a: o, b: x, label: String::new() },
            Tool::Dim => Kind::Dim { a: o, b: x, off: 0.0 },
            _ => return None,
        };
        Some(Element { id: 0, level: self.level(), kind, mark: String::new(), note: String::new() })
    }

    pub(crate) fn apply_proto(&mut self, e: &Element) {
        let d = &mut self.defaults;
        match &e.kind {
            Kind::Wall { h, wt, .. } => {
                d.wall_h = *h;
                d.wall_type = *wt;
            }
            Kind::Duct { w, h, z, sys, .. } => {
                d.duct_w = *w;
                d.duct_h = *h;
                d.duct_z = *z;
                d.duct_sys = *sys;
            }
            Kind::Pipe { dia, z, sys, .. } => {
                d.pipe_dia = *dia;
                d.pipe_z = *z;
                d.pipe_sys = *sys;
            }
            Kind::Tray { w, h, z, sys, .. } => {
                d.tray_w = *w;
                d.tray_h = *h;
                d.tray_z = *z;
                d.tray_sys = *sys;
            }
            Kind::Terminal { size, flow, sys, .. } => {
                d.term_size = *size;
                d.term_flow = *flow;
                d.term_sys = *sys;
            }
            Kind::Equip { et, rot, .. } => {
                d.equip_type = *et;
                d.rot = *rot;
            }
            Kind::Door { w, h, .. } => {
                d.door_w = *w;
                d.door_h = *h;
            }
            Kind::Window { w, h, sill, .. } => {
                d.win_w = *w;
                d.win_h = *h;
                d.win_sill = *sill;
            }
            Kind::Column { w, d: dd, .. } => {
                d.col_w = *w;
                d.col_d = *dd;
            }
            Kind::Light { w, d: dd, rot, .. } => {
                d.light_w = *w;
                d.light_d = *dd;
                d.rot = *rot;
            }
            Kind::Text { size, .. } => d.text_size = *size,
            _ => {}
        }
    }

    /// Push an undo state, merging rapid edits of the same field of the same elements.
    fn edit_snapshot(&mut self, now: f64, key: &str, sel: &[u64]) {
        let (joins, mark) = self.joins_last_edit(key, sel.to_vec(), now);
        if !joins {
            self.snapshot();
        }
        self.last_edit = Some(crate::undo::EditMark { seq: self.undo_seq, ..mark });
        self.dirty = true;
    }

    /// One field of the Properties palette written to the elements `sel` at time `now` (s).
    pub(crate) fn apply_prop(&mut self, now: f64, sel: &[u64], key: &str, val: &PVal) {
        self.edit_snapshot(now, key, sel);
        for id in sel {
            if let Some(e) = self.proj.get_mut(*id) {
                set_field(e, key, val);
            }
        }
        self.changed();
    }

    fn properties(&mut self, ui: &mut egui::Ui, body: Rect) {
        if self.sel.is_empty() && self.tool == Tool::Select && !self.nwv.sel.is_empty() {
            self.nwd_properties(ui, body);
            return;
        }
        let sel: Vec<u64> = self.sel.iter().copied().filter(|i| self.proj.get(*i).is_some()).collect();
        let first = sel.first().and_then(|i| self.proj.get(*i)).cloned();
        let same_cat = first.as_ref().map(|f| sel.iter().all(|i| self.proj.get(*i).map(|e| e.cat()) == Some(f.cat()))).unwrap_or(false);
        let proto = if sel.is_empty() { self.proto() } else { None };
        let ctx_el: Option<Element> = if !sel.is_empty() { if same_cat { first.clone() } else { None } } else { proto.clone() };

        // ---- type selector ----
        let (tr, tresp) = ui.allocate_exact_size(vec2(body.width(), 56.0), Sense::click());
        let painter = ui.painter().clone();
        painter.rect_filled(tr, 0.0, Color32::WHITE);
        painter.line_segment([tr.left_bottom(), tr.right_bottom()], Stroke::new(1.0, theme::GRID_LINE));
        let (icon, l1, l2) = match (&ctx_el, sel.is_empty()) {
            (Some(e), _) => (cat_icon(e.cat()), e.family_name().to_string(), e.type_name()),
            (None, false) => (Icon::Filter, t("다중 범주", "Multiple Categories").to_string(), format!("{} {}", sel.len(), t("개 선택", "selected"))),
            (None, true) => (Icon::Plan, if self.view().ceiling { t("천장 평면", "Ceiling Plan") } else { t("평면", "Floor Plan") }.to_string(), self.view().disc.name().to_string()),
        };
        icons::draw(&painter, Rect::from_min_size(tr.min + vec2(8.0, 8.0), vec2(40.0, 40.0)), icon, true);
        painter.with_clip_rect(tr).text(tr.min + vec2(58.0, 18.0), Align2::LEFT_CENTER, l1, theme::font(12.5), theme::TEXT);
        painter.with_clip_rect(tr).text(tr.min + vec2(58.0, 37.0), Align2::LEFT_CENTER, l2, theme::font(12.5), Color32::from_rgb(0x44, 0x48, 0x50));
        let can_pick = ctx_el.as_ref().map(|e| !presets(e.cat()).is_empty()).unwrap_or(false);
        theme::down_mark(&painter, pos2(tr.right() - 12.0, tr.center().y), 4.0, if can_pick { theme::TEXT } else { theme::TEXT_DIM });
        if tresp.hovered() && can_pick {
            painter.rect_stroke(tr.shrink(1.0), 1.0, Stroke::new(1.0, theme::BTN_HOVER_STROKE), egui::StrokeKind::Inside);
        }
        let pop_id = egui::Id::new("type_selector_popup");
        if tresp.clicked() && can_pick {
            ui.memory_mut(|m| m.toggle_popup(pop_id));
        }
        let mut chosen: Option<Preset> = None;
        if let Some(e) = &ctx_el {
            let list = presets(e.cat());
            egui::popup_below_widget(ui, pop_id, &tresp, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                ui.set_min_width(body.width() - 10.0);
                ui.label(RichText::new(e.family_name()).strong());
                for (name, p) in list {
                    if ui.selectable_label(e.type_name().contains(name.split(' ').last().unwrap_or("")), name).clicked() {
                        chosen = Some(p);
                    }
                }
            });
        }
        if let Some(p) = chosen {
            if sel.is_empty() {
                if let Some(mut e) = proto.clone() {
                    apply_preset(&mut e.kind, p);
                    self.apply_proto(&e);
                }
            } else {
                self.snapshot();
                for id in &sel {
                    if let Some(e) = self.proj.get_mut(*id) {
                        apply_preset(&mut e.kind, p);
                    }
                }
                self.changed();
            }
        }

        // ---- instance row ----
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            let w = (body.width() - 110.0).max(80.0);
            if sel.is_empty() && proto.is_none() {
                let cur = self.cur_view;
                let label = format!("{}: {}", t("평면", "Floor Plan"), self.view().name);
                let mut pick = cur;
                egui::ComboBox::from_id_salt("prop_view_pick").selected_text(label).width(w).show_ui(ui, |ui| {
                    for (i, v) in self.proj.views.iter().enumerate() {
                        ui.selectable_value(&mut pick, i, format!("{}: {}", t("평면", "Floor Plan"), v.name));
                    }
                });
                if pick != cur {
                    self.open_view(pick);
                }
            } else {
                let label = if !sel.is_empty() {
                    match &first {
                        Some(f) if same_cat => format!("{} ({})", f.cat().name(), sel.len()),
                        _ => format!("{} ({})", t("공통", "Common"), sel.len()),
                    }
                } else {
                    format!("{}: {}", t("새", "New"), self.tool.name())
                };
                let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
                ui.painter().rect(r, 2.0, Color32::WHITE, Stroke::new(1.0, Color32::from_rgb(0xBC, 0xC3, 0xCC)), egui::StrokeKind::Inside);
                ui.painter().text(pos2(r.left() + 6.0, r.center().y), Align2::LEFT_CENTER, label, theme::font(12.0), theme::TEXT);
            }
            ui.add_enabled(false, egui::Button::new(t("유형 편집", "Edit Type")).small())
                .on_disabled_hover_text(t("유형은 위의 유형 선택기에서 바꿉니다.", "Change the type with the type selector above."));
        });
        ui.add_space(3.0);

        // ---- property grid ----
        let grid_h = (ui.available_height() - 30.0).max(40.0);
        let mut apply_field: Option<(String, PVal)> = None;
        let mut proto_change: Option<Element> = None;
        egui::ScrollArea::vertical().id_salt("props_scroll").max_height(grid_h).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            match (&ctx_el, sel.is_empty()) {
                (Some(e), _) => {
                    let mut flds = fields(e, &self.proj);
                    if sel.is_empty() {
                        flds.retain(|f| !matches!(f.key, "level" | "mark" | "note" | "len" | "area" | "perim" | "d" | "host" | "name" | "label" | "num" | "text" | "off"));
                    } else if sel.len() > 1 {
                        flds.retain(|f| !matches!(f.val, PVal::Ro(_)) && !matches!(f.key, "name" | "label" | "num" | "text" | "d"));
                    }
                    let mut groups: Vec<u8> = flds.iter().map(|f| f.group).collect();
                    groups.sort();
                    groups.dedup();
                    for g in groups {
                        let key = format!("pg_{}", g);
                        let mut open = *self.browser_open.get(&key).unwrap_or(&true);
                        group_header(ui, group_name(g), &mut open);
                        self.browser_open.insert(key, open);
                        if !open {
                            continue;
                        }
                        for f in flds.iter_mut().filter(|f| f.group == g) {
                            let vr = row(ui, f.label, 22.0);
                            let inner = vr.shrink2(vec2(2.0, 1.5));
                            let id = egui::Id::new(("prop", f.key));
                            let changed = match &mut f.val {
                                PVal::F(v) => {
                                    let speed = if f.key == "tsize" { 0.1 } else { 5.0 };
                                    let dec = if f.key == "tsize" { 1 } else { 0 };
                                    // a value outside the range (as models built from Navisworks
                                    // have) stays as it is until it is edited
                                    ui.put(inner, egui::DragValue::new(v).speed(speed).range(f.min..=f.max).clamp_existing_to_range(false).max_decimals(dec)).changed()
                                }
                                PVal::S(s) => ui.put(inner, egui::TextEdit::singleline(s).margin(vec2(4.0, 1.0))).changed(),
                                PVal::B(b) => ui.put(inner, egui::Checkbox::without_text(b)).changed(),
                                PVal::Ro(s) => {
                                    value_text(ui, vr, s, true);
                                    false
                                }
                                PVal::Ds(s) => {
                                    let mut c = false;
                                    in_rect(ui, inner, |ui| {
                                        egui::ComboBox::from_id_salt(id).selected_text(s.name()).width(inner.width() - 6.0).show_ui(ui, |ui| {
                                            for x in DuctSys::ALL {
                                                c |= ui.selectable_value(s, x, x.name()).changed();
                                            }
                                        });
                                    });
                                    c
                                }
                                PVal::Ps(s) => {
                                    let mut c = false;
                                    in_rect(ui, inner, |ui| {
                                        egui::ComboBox::from_id_salt(id).selected_text(s.name()).width(inner.width() - 6.0).show_ui(ui, |ui| {
                                            for x in PipeSys::ALL {
                                                c |= ui.selectable_value(s, x, x.name()).changed();
                                            }
                                        });
                                    });
                                    c
                                }
                                PVal::Ts(s) => {
                                    let mut c = false;
                                    in_rect(ui, inner, |ui| {
                                        egui::ComboBox::from_id_salt(id).selected_text(s.name()).width(inner.width() - 6.0).show_ui(ui, |ui| {
                                            for x in crate::model::TraySys::ALL {
                                                c |= ui.selectable_value(s, x, x.name()).changed();
                                            }
                                        });
                                    });
                                    c
                                }
                                PVal::Wt(s) => {
                                    let mut c = false;
                                    in_rect(ui, inner, |ui| {
                                        egui::ComboBox::from_id_salt(id).selected_text(s.name()).width(inner.width() - 6.0).show_ui(ui, |ui| {
                                            for x in WallType::ALL {
                                                c |= ui.selectable_value(s, x, x.name()).changed();
                                            }
                                        });
                                    });
                                    c
                                }
                                PVal::Et(s) => {
                                    let mut c = false;
                                    in_rect(ui, inner, |ui| {
                                        egui::ComboBox::from_id_salt(id).selected_text(s.label()).width(inner.width() - 6.0).show_ui(ui, |ui| {
                                            for x in EquipType::ALL {
                                                c |= ui.selectable_value(s, x, x.name()).changed();
                                            }
                                            for (pid, n) in crate::parts::library() {
                                                c |= ui.selectable_value(s, EquipType::Custom(pid), n).changed();
                                            }
                                        });
                                    });
                                    c
                                }
                                PVal::Lvl(l) => {
                                    let mut c = false;
                                    let names: Vec<String> = self.proj.levels.iter().map(|l| l.name.clone()).collect();
                                    in_rect(ui, inner, |ui| {
                                        egui::ComboBox::from_id_salt(id).selected_text(names.get(*l).cloned().unwrap_or_default()).width(inner.width() - 6.0).show_ui(ui, |ui| {
                                            for (i, n) in names.iter().enumerate() {
                                                c |= ui.selectable_value(l, i, n.clone()).changed();
                                            }
                                        });
                                    });
                                    c
                                }
                            };
                            if changed {
                                if sel.is_empty() {
                                    let mut e2 = e.clone();
                                    set_field(&mut e2, f.key, &f.val);
                                    proto_change = Some(e2);
                                } else {
                                    apply_field = Some((f.key.to_string(), f.val.clone()));
                                }
                            }
                        }
                    }
                }
                (None, false) => {
                    // mixed selection: common identity fields only
                    let mut open = true;
                    group_header(ui, group_name(G_ID), &mut open);
                    let vr = row(ui, t("선택한 범주", "Categories"), 22.0);
                    let cats: BTreeSet<Cat> = sel.iter().filter_map(|i| self.proj.get(*i).map(|e| e.cat())).collect();
                    let s = cats.iter().map(|c| c.name()).collect::<Vec<_>>().join(", ");
                    value_text(ui, vr, &s, true);
                    let mut note = first.as_ref().map(|e| e.note.clone()).unwrap_or_default();
                    let vr = row(ui, t("주석", "Comments"), 22.0);
                    if ui.put(vr.shrink2(vec2(2.0, 1.5)), egui::TextEdit::singleline(&mut note)).changed() {
                        apply_field = Some(("note".into(), PVal::S(note)));
                    }
                    let total: f32 = sel.iter().filter_map(|i| self.proj.get(*i)).map(|e| e.length()).sum();
                    let vr = row(ui, t("길이 합계", "Total length"), 22.0);
                    value_text(ui, vr, &format!("{} mm", fmt_len(total)), true);
                }
                (None, true) => self.view_properties(ui),
            }
        });
        if let Some(e2) = proto_change {
            self.apply_proto(&e2);
        }
        if let Some((key, val)) = apply_field {
            self.apply_prop(ui.input(|i| i.time), &sel, &key, &val);
        }

        // ---- bottom ----
        let br = Rect::from_min_max(pos2(body.left(), body.bottom() - 28.0), body.max);
        ui.painter().line_segment([br.left_top(), br.right_top()], Stroke::new(1.0, theme::GRID_LINE));
        let link = ui.put(Rect::from_min_size(br.min + vec2(6.0, 5.0), vec2(120.0, 18.0)), egui::Link::new(RichText::new(t("속성 도움말", "Properties help")).size(12.0)));
        if link.clicked() {
            self.help_open = true;
        }
        ui.put(Rect::from_min_size(pos2(br.right() - 76.0, br.top() + 4.0), vec2(70.0, 20.0)), egui::Button::new(t("적용", "Apply")).sense(Sense::hover()));
    }

    fn view_properties(&mut self, ui: &mut egui::Ui) {
        let vi = self.cur_view;
        let mut open = *self.browser_open.get("pg_view_g").unwrap_or(&true);
        group_header(ui, t("그래픽", "Graphics"), &mut open);
        self.browser_open.insert("pg_view_g".into(), open);
        if open {
            let vr = row(ui, t("뷰 축척", "View Scale"), 22.0);
            let mut sc = self.proj.views[vi].scale;
            in_rect(ui, vr.shrink2(vec2(2.0, 1.5)), |ui| {
                egui::ComboBox::from_id_salt("vp_scale").selected_text(format!("1 : {}", sc)).width(vr.width() - 10.0).show_ui(ui, |ui| {
                    for s in [20u32, 50, 100, 200, 500] {
                        ui.selectable_value(&mut sc, s, format!("1 : {}", s));
                    }
                });
            });
            self.proj.views[vi].scale = sc;
            let vr = row(ui, t("축척 값 1:", "Scale Value 1:"), 22.0);
            value_text(ui, vr, &sc.to_string(), true);
            let vr = row(ui, t("모델 표시", "Display Model"), 22.0);
            value_text(ui, vr, t("보통", "Normal"), false);
            let vr = row(ui, t("상세 수준", "Detail Level"), 22.0);
            let mut dl = self.proj.views[vi].detail;
            in_rect(ui, vr.shrink2(vec2(2.0, 1.5)), |ui| {
                egui::ComboBox::from_id_salt("vp_detail").selected_text(dl.name()).width(vr.width() - 10.0).show_ui(ui, |ui| {
                    for d in Detail::ALL {
                        ui.selectable_value(&mut dl, d, d.name());
                    }
                });
            });
            self.proj.views[vi].detail = dl;
            let vr = row(ui, t("부품 가시성", "Parts Visibility"), 22.0);
            value_text(ui, vr, t("원본 표시", "Show Original"), false);
            let vr = row(ui, t("가시성/그래픽 재지정", "Visibility/Graphics"), 22.0);
            if ui.put(vr.shrink2(vec2(3.0, 2.0)), egui::Button::new(t("편집...", "Edit..."))).clicked() {
                self.vv_open = true;
            }
            let vr = row(ui, t("분야", "Discipline"), 22.0);
            let mut disc = self.proj.views[vi].disc;
            in_rect(ui, vr.shrink2(vec2(2.0, 1.5)), |ui| {
                egui::ComboBox::from_id_salt("vp_disc").selected_text(disc.name()).width(vr.width() - 10.0).show_ui(ui, |ui| {
                    for d in Discipline::ALL {
                        ui.selectable_value(&mut disc, d, d.name());
                    }
                });
            });
            if disc != self.proj.views[vi].disc {
                let ceiling = self.proj.views[vi].ceiling;
                let (h, ht) = disc.defaults(ceiling);
                let v = &mut self.proj.views[vi];
                v.disc = disc;
                v.hidden = h;
                v.halftone = ht;
            }
            let vr = row(ui, t("자르기 영역 표시", "Crop Region Visible"), 22.0);
            ui.put(vr.shrink2(vec2(4.0, 1.5)), egui::Checkbox::without_text(&mut self.proj.views[vi].crop_visible));
            let vr = row(ui, t("태그 표시", "Show Tags"), 22.0);
            ui.put(vr.shrink2(vec2(4.0, 1.5)), egui::Checkbox::without_text(&mut self.tags_on));
        }
        let mut open = *self.browser_open.get("pg_view_e").unwrap_or(&true);
        group_header(ui, t("범위", "Extents"), &mut open);
        self.browser_open.insert("pg_view_e".into(), open);
        if open {
            let lvl = self.proj.views[vi].level;
            let vr = row(ui, t("연관 레벨", "Associated Level"), 22.0);
            value_text(ui, vr, &self.proj.level_name(lvl), true);
            let vr = row(ui, t("레벨 고도", "Level Elevation"), 22.0);
            value_text(ui, vr, &fmt_len(self.proj.levels.get(lvl).map(|l| l.elev).unwrap_or(0.0)), true);
        }
        let mut open = *self.browser_open.get("pg_view_i").unwrap_or(&true);
        group_header(ui, t("식별 데이터", "Identity Data"), &mut open);
        self.browser_open.insert("pg_view_i".into(), open);
        if open {
            let vr = row(ui, t("뷰 이름", "View Name"), 22.0);
            ui.put(vr.shrink2(vec2(2.0, 1.5)), egui::TextEdit::singleline(&mut self.proj.views[vi].name).margin(vec2(4.0, 1.0)));
            let vr = row(ui, t("하위 분야", "Sub-Discipline"), 22.0);
            ui.put(vr.shrink2(vec2(2.0, 1.5)), egui::TextEdit::singleline(&mut self.proj.views[vi].sub).margin(vec2(4.0, 1.0)));
        }
        let mut open = *self.browser_open.get("pg_view_3").unwrap_or(&true);
        group_header(ui, t("3D 뷰", "3D View"), &mut open);
        self.browser_open.insert("pg_view_3".into(), open);
        if open {
            let vr = row(ui, t("비주얼 스타일", "Visual Style"), 22.0);
            let mut st = self.style3d;
            in_rect(ui, vr.shrink2(vec2(2.0, 1.5)), |ui| {
                egui::ComboBox::from_id_salt("vp_style").selected_text(st.name()).width(vr.width() - 10.0).show_ui(ui, |ui| {
                    for s in [VisualStyle::Wireframe, VisualStyle::Hidden, VisualStyle::Shaded, VisualStyle::Consistent] {
                        ui.selectable_value(&mut st, s, s.name());
                    }
                });
            });
            self.style3d = st;
            let vr = row(ui, t("모든 레벨 표시", "Show All Levels"), 22.0);
            let mut all = self.all_levels_3d;
            if ui.put(vr.shrink2(vec2(4.0, 1.5)), egui::Checkbox::without_text(&mut all)).changed() {
                self.all_levels_3d = all;
                self.cam3d_init = false;
            }
        }
    }

    pub fn open_view(&mut self, vi: usize) {
        if vi >= self.proj.views.len() {
            return;
        }
        let old_level = self.level();
        self.cur_view = vi;
        self.pts.clear();
        if self.level() != old_level {
            self.sel.clear();
            if !self.all_levels_3d {
                self.cam3d_init = false;
            }
        }
        if self.maximized == Some(Pane::ThreeD) {
            self.maximized = None;
        }
        self.active_pane = Pane::Plan;
        self.status = format!("{}: {}", t("뷰 열기", "Opened view"), self.view().name);
    }

    // ------------------------------------------------------------------
    // project browser
    // ------------------------------------------------------------------

    fn browser(&mut self, ui: &mut egui::Ui, body: Rect) {
        #[derive(Clone)]
        enum Act {
            None,
            View(usize),
            ThreeD(u8),
            Sched(Sched),
            SelectCat(Cat),
            CadLink(usize),
            LinkCad,
            NwLink(usize),
            LinkNwd,
            Part(u64),
            NewPart,
        }
        struct Node {
            key: String,
            label: String,
            depth: usize,
            parent: bool,
            act: Act,
            bold: bool,
            icon: Option<Icon>,
        }
        let mut nodes: Vec<Node> = vec![];
        let def_open = |k: &str| matches!(k, "views" | "mech" | "mech/hvac" | "mech/hvac/plans" | "mech/hvac/3d" | "scheds");
        let is_open = |s: &Self, k: &str| *s.browser_open.get(k).unwrap_or(&def_open(k));
        let push = |nodes: &mut Vec<Node>, key: &str, label: String, depth: usize, parent: bool, act: Act, bold: bool, icon: Option<Icon>| {
            nodes.push(Node { key: key.to_string(), label, depth, parent, act, bold, icon });
        };
        let view_list = |s: &Self, disc: Discipline, ceiling: bool| -> Vec<(usize, String)> {
            s.proj.views.iter().enumerate().filter(|(_, v)| v.disc == disc && v.ceiling == ceiling).map(|(i, v)| (i, v.name.clone())).collect()
        };
        let cur = self.cur_view;
        push(&mut nodes, "views", format!("{} ({})", t("뷰", "Views"), t("분야", "Discipline")), 0, true, Act::None, false, Some(Icon::Browser));
        if is_open(self, "views") {
            let groups: [(&str, String, Vec<(&str, String, Discipline, bool)>); 4] = [
                (
                    "mech",
                    t("기계", "Mechanical").to_string(),
                    vec![("mech/hvac", "HVAC".to_string(), Discipline::Mech, false), ("mech/plumb", t("배관", "Plumbing").to_string(), Discipline::Plumb, false)],
                ),
                ("elec", t("전기", "Electrical").to_string(), vec![("elec/power", t("전력", "Power").to_string(), Discipline::Elec, false)]),
                ("arch", t("건축", "Architectural").to_string(), vec![("arch/main", t("건축", "Architecture").to_string(), Discipline::Arch, false)]),
                ("coord", t("조정", "Coordination").to_string(), vec![("coord/main", t("조정", "Coordination").to_string(), Discipline::Coord, false)]),
            ];
            for (gk, gl, subs) in groups.iter() {
                push(&mut nodes, gk, gl.clone(), 1, true, Act::None, false, None);
                if !is_open(self, gk) {
                    continue;
                }
                for (sk, sl, disc, _) in subs {
                    push(&mut nodes, sk, sl.clone(), 2, true, Act::None, false, None);
                    if !is_open(self, sk) {
                        continue;
                    }
                    let pk = format!("{}/plans", sk);
                    push(&mut nodes, &pk, format!("{} ({})", t("평면", "Floor Plans"), "Floor Plan"), 3, true, Act::None, false, None);
                    if is_open(self, &pk) {
                        for (i, name) in view_list(self, *disc, false) {
                            push(&mut nodes, &format!("v{}", i), name, 4, false, Act::View(i), i == cur, Some(Icon::Plan));
                        }
                    }
                    if *disc == Discipline::Mech {
                        let ck = format!("{}/ceil", sk);
                        push(&mut nodes, &ck, format!("{} ({})", t("천장 평면", "Ceiling Plans"), "Ceiling Plan"), 3, true, Act::None, false, None);
                        if is_open(self, &ck) {
                            for (i, name) in view_list(self, *disc, true) {
                                push(&mut nodes, &format!("v{}", i), name, 4, false, Act::View(i), i == cur, Some(Icon::Plan));
                            }
                        }
                        let tk = format!("{}/3d", sk);
                        push(&mut nodes, &tk, format!("{} ({})", t("3D 뷰", "3D Views"), "3D View"), 3, true, Act::None, false, None);
                        if is_open(self, &tk) {
                            let presets = [
                                ("{3D}", 0u8),
                                (t("{3D} - 모든 레벨", "{3D} - All Levels"), 1),
                                (t("남동 등각", "SE Isometric"), 2),
                                (t("위에서 보기", "Top Down"), 3),
                            ];
                            for (name, k) in presets {
                                push(&mut nodes, &format!("3d{}", k), name.to_string(), 4, false, Act::ThreeD(k), self.view3d_name == name, Some(Icon::View3d));
                            }
                        }
                        let ek = format!("{}/elev", sk);
                        push(&mut nodes, &ek, format!("{} ({})", t("입면도", "Elevations"), "Building Elevation"), 3, true, Act::None, false, None);
                        if is_open(self, &ek) {
                            for (name, k) in [(t("남측 입면", "South"), 4u8), (t("동측 입면", "East"), 5)] {
                                push(&mut nodes, &format!("3d{}", k), name.to_string(), 4, false, Act::ThreeD(k), false, Some(Icon::View3d));
                            }
                        }
                    }
                }
            }
        }
        push(&mut nodes, "legends", t("범례", "Legends").to_string(), 0, false, Act::None, false, Some(Icon::Properties));
        push(&mut nodes, "scheds", format!("{}/{}", t("집계표", "Schedules"), t("수량", "Quantities")), 0, true, Act::None, false, Some(Icon::Schedule));
        if is_open(self, "scheds") {
            for s in Sched::ALL {
                push(&mut nodes, &format!("s{:?}", s), s.title().to_string(), 1, false, Act::Sched(s), self.schedule == Some(s), Some(Icon::Schedule));
            }
        }
        push(&mut nodes, "fams", t("패밀리", "Families").to_string(), 0, true, Act::None, false, Some(Icon::Equip));
        if is_open(self, "fams") {
            for c in Cat::ALL {
                if matches!(c, Cat::Dim | Cat::Text | Cat::Grid | Cat::Room) {
                    continue;
                }
                push(&mut nodes, &format!("f{:?}", c), c.name().to_string(), 1, false, Act::SelectCat(c), false, Some(cat_icon(c)));
            }
            // parametric parts from the part modeller
            push(&mut nodes, "fparts", format!("{} ({})", t("모델링 부품", "Modelled Parts"), self.proj.parts.len()), 1, true, Act::None, false, Some(Icon::Part));
            if is_open(self, "fparts") {
                for p in &self.proj.parts {
                    push(&mut nodes, &format!("part{}", p.id), p.name.clone(), 2, false, Act::Part(p.id), self.parts_ui.open == Some(p.id), Some(Icon::Part));
                }
                push(&mut nodes, "partnew", t("새 부품...", "New part...").to_string(), 2, false, Act::NewPart, false, Some(Icon::PartNew));
            }
        }
        push(&mut nodes, "groups", t("그룹", "Groups").to_string(), 0, false, Act::None, false, Some(Icon::Copy));
        push(&mut nodes, "links", t("링크", "Links").to_string(), 0, true, Act::None, false, Some(Icon::LinkCad));
        if is_open(self, "links") {
            push(&mut nodes, "cadlinks", format!("{} ({})", t("CAD 링크", "CAD Links"), self.proj.underlays.len()), 1, true, Act::None, false, None);
            if is_open(self, "cadlinks") {
                for (i, u) in self.proj.underlays.iter().enumerate() {
                    let label = format!("{} [{}]", u.name, self.proj.level_name(u.level));
                    push(&mut nodes, &format!("cad{}", i), label, 2, false, Act::CadLink(i), false, Some(Icon::LinkCad));
                }
                push(&mut nodes, "cadadd", t("CAD 도면 링크...", "Link CAD drawing...").to_string(), 2, false, Act::LinkCad, false, Some(Icon::Open));
            }
            push(&mut nodes, "nwlinks", format!("{} ({})", t("NWD 모델", "NWD Models"), self.proj.nwlinks.len()), 1, true, Act::None, false, None);
            if is_open(self, "nwlinks") {
                for (i, l) in self.proj.nwlinks.iter().enumerate() {
                    let shown = if l.visible { "" } else { t(" (숨김)", " (hidden)") };
                    push(&mut nodes, &format!("nwd{}", i), format!("{}{shown}", l.name), 2, false, Act::NwLink(i), self.nwui.open && self.nwui.which == i, Some(Icon::NwdModel));
                }
                push(&mut nodes, "nwdadd", t("NWD 모델 가져오기...", "Import NWD model...").to_string(), 2, false, Act::LinkNwd, false, Some(Icon::Open));
            }
        }

        let mut toggle: Option<String> = None;
        let mut act: Act = Act::None;
        egui::ScrollArea::both().id_salt("browser_scroll").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let rh = 19.0;
            for n in &nodes {
                let x0 = 6.0 + n.depth as f32 * 15.0;
                let gal = ui.painter().layout_no_wrap(n.label.clone(), if n.bold { theme::bold_font(12.0) } else { theme::font(12.0) }, theme::TEXT);
                let w = (x0 + 40.0 + gal.size().x).max(body.width() - 14.0);
                let (r, resp) = ui.allocate_exact_size(vec2(w, rh), Sense::click());
                let p = ui.painter();
                if resp.hovered() {
                    p.rect_filled(Rect::from_min_max(pos2(r.left() + x0 + 10.0, r.top()), pos2(r.left() + x0 + 34.0 + gal.size().x + 4.0, r.bottom())), 2.0, theme::BTN_HOVER);
                }
                // dotted guides
                for d in 0..n.depth {
                    let gx = r.left() + 6.0 + d as f32 * 15.0 + 4.5;
                    let mut y = r.top();
                    while y < r.bottom() {
                        p.line_segment([pos2(gx, y), pos2(gx, (y + 1.0).min(r.bottom()))], Stroke::new(1.0, Color32::from_rgb(0xA0, 0xA0, 0xA0)));
                        y += 2.0;
                    }
                }
                let bx = r.left() + x0;
                if n.parent {
                    let br = Rect::from_center_size(pos2(bx + 4.5, r.center().y), vec2(9.0, 9.0));
                    p.rect(br, 0.0, Color32::WHITE, Stroke::new(1.0, Color32::from_rgb(0x90, 0x98, 0xA4)), egui::StrokeKind::Inside);
                    p.line_segment([br.center() - vec2(2.5, 0.0), br.center() + vec2(2.5, 0.0)], Stroke::new(1.0, theme::TEXT));
                    let open = is_open(self, &n.key);
                    if !open {
                        p.line_segment([br.center() - vec2(0.0, 2.5), br.center() + vec2(0.0, 2.5)], Stroke::new(1.0, theme::TEXT));
                    }
                } else {
                    let mut x = bx;
                    while x < bx + 9.0 {
                        p.line_segment([pos2(x, r.center().y), pos2(x + 1.0, r.center().y)], Stroke::new(1.0, Color32::from_rgb(0xA0, 0xA0, 0xA0)));
                        x += 2.0;
                    }
                }
                let mut tx = bx + 13.0;
                if let Some(ic) = n.icon {
                    icons::draw(p, Rect::from_min_size(pos2(tx, r.top() + 2.0), vec2(15.0, 15.0)), ic, true);
                    tx += 18.0;
                }
                p.galley(pos2(tx, r.center().y - gal.size().y * 0.5), gal, theme::TEXT);
                if resp.clicked() {
                    if n.parent {
                        toggle = Some(n.key.clone());
                    } else {
                        act = n.act.clone();
                    }
                }
                if resp.double_clicked() && n.parent {
                    toggle = Some(n.key.clone());
                }
            }
        });
        if let Some(k) = toggle {
            let o = *self.browser_open.get(&k).unwrap_or(&def_open(&k));
            self.browser_open.insert(k, !o);
        }
        match act {
            Act::None => {}
            Act::View(i) => self.open_view(i),
            Act::ThreeD(k) => {
                let (name, yaw, pitch, all) = match k {
                    0 => ("{3D}".to_string(), -2.25, 0.62, false),
                    1 => (t("{3D} - 모든 레벨", "{3D} - All Levels").to_string(), -2.25, 0.5, true),
                    2 => (t("남동 등각", "SE Isometric").to_string(), -0.8, 0.6, false),
                    3 => (t("위에서 보기", "Top Down").to_string(), -std::f32::consts::FRAC_PI_2, 1.553, false),
                    4 => (t("남측 입면", "South").to_string(), -std::f32::consts::FRAC_PI_2, 0.0, true),
                    _ => (t("동측 입면", "East").to_string(), 0.0, 0.0, true),
                };
                self.view3d_name = name;
                self.all_levels_3d = all;
                self.set_view_dir(yaw, pitch);
                if self.maximized == Some(Pane::Plan) {
                    self.maximized = None;
                }
                self.active_pane = Pane::ThreeD;
            }
            Act::Sched(s) => self.schedule = Some(s),
            Act::SelectCat(c) => {
                let lvl = self.level();
                self.set_tool(Tool::Select);
                self.sel = self.proj.elements.iter().filter(|e| e.level == lvl && e.cat() == c && self.visible_in_plan(e)).map(|e| e.id).collect();
                self.status = format!("{}: {} {}", c.name(), self.sel.len(), t("개 선택", "selected"));
            }
            Act::CadLink(i) => {
                self.cad_manage = true;
                if let Some(lvl) = self.proj.underlays.get(i).map(|u| u.level) {
                    if self.level() != lvl {
                        if let Some(vi) = self.proj.views.iter().position(|v| v.level == lvl && !v.ceiling) {
                            self.open_view(vi);
                        }
                    }
                    self.cad_prepare();
                    self.zoom_fit_underlay(i);
                }
            }
            Act::LinkCad => self.link_cad(),
            Act::NwLink(i) => {
                self.open_nwd(0);
                self.nwd_which(i);
            }
            Act::LinkNwd => self.link_nwd(),
            Act::Part(id) => self.open_part(id),
            Act::NewPart => self.part_new(),
        }
    }

    // ------------------------------------------------------------------
    // dialogs
    // ------------------------------------------------------------------

    pub fn windows(&mut self, ctx: &egui::Context) {
        // start screen (a modal on top of everything else)
        self.start_window(ctx);
        self.schedule_window(ctx);
        self.aibom_window(ctx);
        self.aiauto_window(ctx);
        self.options_window(ctx);
        self.cad_windows(ctx);
        self.cad_qty_window(ctx);
        self.nwd_import_windows(ctx);
        self.nwd_window(ctx);
        self.examples_window(ctx);
        self.dxf_window(ctx);
        self.parts_window(ctx);
        self.clash_window(ctx);
        self.airflow_window(ctx);
        self.array_window(ctx);
        if let Some(act) = crate::kestimate::show_window(ctx, &self.proj, &mut self.kestimate) {
            match act {
                crate::kestimate::KEstimateAction::ExportCsv(csv) => {
                    self.save_file(t("CSV 내보내기", "Export CSV"), "korean_estimate.csv", ("CSV", &["csv"]), csv.as_bytes());
                    self.kestimate.last_status.clone_from(&self.status);
                }
                crate::kestimate::KEstimateAction::ExportC3rXml(xml) => {
                    self.save_file(t("C3R XML 내보내기", "Export C3R XML"), "korean_estimate_c3r.xml", ("C3R XML", &["xml"]), xml.as_bytes());
                    self.kestimate.last_status.clone_from(&self.status);
                }
            }
        }
        if let Some(a) = self.openbim.show(ctx, &self.proj, &self.bcf) {
            self.openbim_action(a);
        }
        crate::mepeng::show_window(ctx, &mut self.mepeng, &mut self.proj);
        if let Some(before) = self.mepeng.pending_before.take() {
            self.push_undo_from(&before);
        }
        let file = self.file.clone();
        if self.autobim.open{
            if self.settings.ai_enabled&&self.settings.ai_mode==crate::aicli::AiMode::LocalCli{self.aicli.ensure_detected(&self.settings.cli);}
            let active=self.settings.ai_enabled&&self.settings.ai_mode==crate::aicli::AiMode::LocalCli;
            self.autobim.providers=if active{self.aicli.ready(&self.settings.cli)}else{vec![]};
            self.autobim.cli_messages=std::array::from_fn(|i|if self.aicli.probing[i]{"확인 중".into()}else{self.aicli.status[i].message.clone()});
            if !active {self.autobim.approval=None;}
            if active&&!self.autobim.running&&self.autobim.approval.as_ref().is_none_or(|q|!q.for_file(&file)){
                self.autobim.approval=Some(self.aicli.consent(file.clone(),ctx));
            }
        }else{self.autobim.approval=None;}
        match crate::autobim::show_window(ctx, &self.proj, file.as_deref(), &mut self.autobim) {
            crate::autobim::AutoBimUiAction::None => {}
            crate::autobim::AutoBimUiAction::Close => self.autobim.open = false,
            crate::autobim::AutoBimUiAction::ApplyProject { project, summary, keep_file, start, record } => {
                match self.apply_run_result(project, keep_file, start.as_deref(), record) {
                    Ok(()) => self.status = summary,
                    Err(e) => {
                        self.status = e.clone();
                        self.autobim.status_msg = e;
                    }
                }
            }
            crate::autobim::AutoBimUiAction::SavePackageZip { package, name } => {
                // stage 5 O11: a ZIP the plain format cannot hold is said, not saved empty
                match crate::autobim::build_delivery_zip(&package) {
                    Err(e) => self.status = format!("납품 패키지 ZIP을 만들지 못함: {e}"),
                    Ok(zip_bytes) => {
                        let filename = name;
                        match crate::platform::save(
                            t("납품 패키지 ZIP 저장", "Save delivery package ZIP"),
                            &filename,
                            ("ZIP", &["zip"]),
                            None,
                            &zip_bytes,
                        ) {
                            Ok(Some(msg)) => {
                                self.status = format!("납품 패키지 ZIP 저장 ({} bytes): {msg}", zip_bytes.len());
                            }
                            Ok(None) => {}
                            Err(e) => {
                                self.status = format!("납품 패키지 ZIP 저장 실패: {e}");
                            }
                        }
                    }
                }
            }
        }
        self.revdiff_window(ctx);
        if self.vv_open {
            let vi = self.cur_view;
            let mut open = true;
            let title = format!("{}: {}", t("가시성/그래픽 재지정", "Visibility/Graphic Overrides"), self.proj.views[vi].name);
            egui::Window::new(title).id(egui::Id::new("vv_win")).open(&mut open).resizable(false).default_pos([420.0, 200.0]).show(ctx, |ui| {
                ui.label(RichText::new(t("범주별로 이 뷰에서 표시와 하프톤(흐리게)을 정합니다.", "Choose which categories show in this view, and which are halftone.")).color(theme::TEXT_DIM));
                ui.add_space(4.0);
                egui::Grid::new("vv_grid").striped(true).spacing([18.0, 4.0]).show(ui, |ui| {
                    ui.label(RichText::new(t("범주", "Category")).strong());
                    ui.label(RichText::new(t("표시", "Visible")).strong());
                    ui.label(RichText::new(t("하프톤", "Halftone")).strong());
                    ui.end_row();
                    for c in Cat::ALL {
                        let v = &mut self.proj.views[vi];
                        ui.horizontal(|ui| {
                            icons::draw(ui.painter(), Rect::from_min_size(ui.cursor().min, vec2(16.0, 16.0)), cat_icon(c), true);
                            ui.add_space(20.0);
                            ui.label(c.name());
                        });
                        let mut vis = !v.hidden.contains(&c);
                        if ui.checkbox(&mut vis, "").changed() {
                            if vis {
                                v.hidden.retain(|x| *x != c);
                            } else {
                                v.hidden.push(c);
                            }
                        }
                        let mut ht = v.halftone.contains(&c);
                        if ui.checkbox(&mut ht, "").changed() {
                            if ht {
                                v.halftone.push(c);
                            } else {
                                v.halftone.retain(|x| *x != c);
                            }
                        }
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button(t("모두 표시", "Show all")).clicked() {
                        self.proj.views[vi].hidden.clear();
                    }
                    if ui.button(t("분야 기본값", "Discipline defaults")).clicked() {
                        let v = &mut self.proj.views[vi];
                        let (h, ht) = v.disc.defaults(v.ceiling);
                        v.hidden = h;
                        v.halftone = ht;
                    }
                });
            });
            self.vv_open = open;
        }
        if self.levels_open {
            let mut open = true;
            let mut add = false;
            let mut remove: Option<usize> = None;
            // studio-11: an edit here is an undo step (edits in a row are one) and unsaved
            let before_levels = (self.proj.levels.clone(), self.proj.views.clone());
            egui::Window::new(t("레벨", "Levels")).id(egui::Id::new("levels_win")).open(&mut open).resizable(false).default_pos([420.0, 220.0]).show(ctx, |ui| {
                egui::Grid::new("lvl_grid").striped(true).spacing([10.0, 4.0]).show(ui, |ui| {
                    ui.label(RichText::new(t("이름", "Name")).strong());
                    ui.label(RichText::new(t("고도 (mm)", "Elevation (mm)")).strong());
                    ui.label(RichText::new(t("층고 (mm)", "Height (mm)")).strong());
                    ui.label(RichText::new(t("요소", "Elements")).strong());
                    ui.label("");
                    ui.end_row();
                    let counts: Vec<usize> = (0..self.proj.levels.len()).map(|i| self.proj.elements.iter().filter(|e| e.level == i).count()).collect();
                    let n = self.proj.levels.len();
                    for (i, l) in self.proj.levels.iter_mut().enumerate() {
                        ui.add(egui::TextEdit::singleline(&mut l.name).desired_width(110.0));
                        ui.add(egui::DragValue::new(&mut l.elev).speed(10.0).max_decimals(0));
                        ui.add(egui::DragValue::new(&mut l.height).speed(10.0).range(1000.0..=20000.0).clamp_existing_to_range(false).max_decimals(0));
                        ui.label(counts[i].to_string());
                        if ui.add_enabled(counts[i] == 0 && n > 1, egui::Button::new(t("삭제", "Delete"))).clicked() {
                            remove = Some(i);
                        }
                        ui.end_row();
                    }
                });
                ui.add_space(6.0);
                if ui.button(format!("+ {}", t("레벨 추가 (평면 뷰도 함께 생성)", "Add level (creates plan views)"))).clicked() {
                    add = true;
                }
            });
            self.record_level_edit(before_levels.0, before_levels.1, add);
            if add {
                let name = self.proj.next_level_name();
                self.proj.push_level(name.clone(), 4000.0);
                self.status = format!("{} '{}'", t("레벨을 추가했습니다:", "Level added:"), name);
            }
            if let Some(i) = remove {
                // 2c 3.2: one function moves everything that names a storey
                self.remove_level(i);
            }
            self.levels_open = open;
        }
        if self.help_open {
            let mut open = true;
            egui::Window::new(t("도움말 - 사용 방법", "Help - How to use")).id(egui::Id::new("help_win")).open(&mut open).default_width(470.0).default_pos([360.0, 160.0]).show(ctx, |ui| {
                let max_h = (ui.ctx().screen_rect().height() - 230.0).max(200.0);
                egui::ScrollArea::vertical().id_salt("help_scroll").max_height(max_h).show(ui, |ui| {
                ui.label(RichText::new(t("평면에서 그리기", "Drawing in the plan")).strong());
                ui.label(t(
                    "• 리본에서 도구(벽, 덕트, 배관...)를 누르고 평면을 클릭해 시작점과 끝점을 찍습니다.\n• 그리는 중 숫자를 입력하고 Enter를 누르면 그 길이로 그려집니다.\n• 끝점·중간점·교차점에 자동으로 맞춰지며, 0/45/90°로 정렬됩니다.\n• ESC 또는 오른쪽 클릭으로 체인을 끝내고, 한 번 더 ESC로 도구를 끝냅니다.",
                    "• Pick a tool (wall, duct, pipe...) in the ribbon, then click start and end points in the plan.\n• While drawing, type a number and press Enter to draw that length.\n• Points snap to ends, midpoints and intersections, and align to 0/45/90°.\n• ESC or right-click ends a chain; ESC again leaves the tool.",
                ));
                ui.add_space(4.0);
                ui.label(RichText::new(t("선택과 수정", "Selecting and editing")).strong());
                ui.label(t(
                    "• 클릭 선택, CTRL 추가, SHIFT 제외. 왼→오 끌기는 완전히 포함된 것만, 오→왼 끌기는 걸친 것도 선택합니다.\n• 선택한 요소를 끌면 이동하고, 끝의 파란 점을 끌면 길이를 바꿉니다. 연결된 덕트/벽은 따라옵니다.\n• 속성 창에서 크기, 시스템, 높이를 바로 고칠 수 있습니다.",
                    "• Click selects, CTRL adds, SHIFT removes. Drag left-to-right for a window box, right-to-left for crossing.\n• Drag a selected element to move it, drag the blue end dots to stretch it. Connected ducts/walls follow.\n• Edit size, system and height in the Properties palette.",
                ));
                ui.add_space(4.0);
                ui.label(RichText::new(t("CAD 도면에서 모델과 물량 만들기", "Model and quantities from a CAD drawing")).strong());
                ui.label(t(
                    "• '삽입' 탭의 'CAD 링크'로 DWG/DXF를 평면 아래에 깐 뒤 '모델로 만들기'를 누르면 벽·문·창·룸·기둥과 덕트·배관·기구를 찾아 미리 보여 주고, 켜 둔 것만 3D 모델로 만듭니다. Ctrl+Z 한 번으로 모두 되돌립니다.\n• '물량 세기'는 심볼 개수, 선 길이, 면적을 셉니다. BOM 칸을 켜면 물량표에 들어가고, 품목명을 알기 쉽게 바꿀 수 있습니다.\n• 도면 크기가 실제와 다르면 '축척 맞추기'에서 두 점을 찍고 실제 길이를 입력합니다.\n• '평면 DXF'는 지금 보는 층을 다른 CAD에서 열 수 있는 도면으로 저장합니다.\n• 처음이라면 '예제 자료실'의 도면으로 해 보세요. '실증 검증'에서는 이 예제들을 잰 값과 기준값을 견줘 볼 수 있습니다.",
                    "• Put a DWG/DXF under the plan with 'Link CAD' (Insert tab), then press 'Build Model': walls, doors, windows, rooms, columns, ducts, pipes and fixtures are found and shown first, and what you keep ticked becomes a 3D model. One Ctrl+Z takes all of it back.\n• 'Count quantities' counts symbols and measures lines and areas. Tick BOM to list an item; you can give it a clearer name.\n• If the drawing has the wrong size, 'Set Scale' asks for two points and their real distance.\n• 'Plan DXF' saves the level you see as a drawing for other CAD programs.\n• New to this? Try the drawings in the 'Example Library'. 'Check results' compares what the program measures in them with known values.",
                ));
                ui.add_space(4.0);
                ui.label(RichText::new(t("Navisworks 모델 (NWD)", "Navisworks models (NWD)")).strong());
                ui.label(t(
                    "• '삽입' 탭의 'NWD 가져오기'를 누르거나 파일을 창에 끌어다 놓으면 NWD·NWC를 읽어 3D 뷰와 평면에 함께 보여 줍니다. 아무것도 없는 프로젝트라면 파일의 레벨로 새 프로젝트를 만듭니다.\n• 부재를 누르면 속성 창에 Revit 속성이 보이고, 오른쪽 클릭 메뉴로 같은 유형 선택·숨기기·트리에서 보기를 합니다. HH로 숨기고 HR로 다시 봅니다.\n• 'NWD 물량'에서 종류·이름·규격·시스템별 개수와 길이·면적·체적을 세어 BOM 칸을 켜면 물량표와 금액에 들어갑니다.\n• '요소로 만들기'는 덕트·배관·벽·문·창·기구를 고칠 수 있는 요소로 바꿉니다. 만든 부재는 NWD 물량에서 빠지므로 두 번 세지 않습니다.\n• 측량 좌표로 내보낸 모델은 가운데로 옮기고 Revit 레벨 높이에 맞춰 놓습니다. 멀리 떨어진 부재가 있어도 화면은 건물에 맞춰집니다.\n• 플랜트 설계 프로그램(E3D·PDMS 등)과 철골 프로그램(Tekla 등, IFC)에서 온 모델은 배관·이음·밸브, 케이블 트레이, 장비, 철골 보·기둥, 판재·그레이팅, 볼트로 나누고, 배관 사양·구경, 철골 규격, 파일에 적힌 중량을 물량에 넣습니다. 철골은 규격별로 묶어 무게(kg)로, 판재는 두께별(PL10 등)로 셉니다. 층이 하나뿐인 모델은 평면에 모든 높이의 배관·트레이·장비를 보여 줍니다.\n• 같은 자리에 같은 부재가 한 번 더 들어 있으면(같은 모델을 두 번 넣었거나, 같은 철골이 플랜트 모델과 IFC에 함께 있으면) 가져오기 창에서 알려 주고 물량에서는 한 번만 셉니다. 'NWD 물량'의 '모두 세기'로 모두 셀 수도 있습니다. 선 하나뿐인 철골 표식과, 점검·통행에 비워 둘 공간을 나타낸 상자(이름이 '-VOLUME'으로 끝나거나 ACCESS·MAINTENANCE가 든 것)는 보조로 보고 세지 않으며 처음에는 숨겨 둡니다.\n• 아주 오래된 Navisworks 형식과 NWF(파일 목록만 있는 파일)는 읽지 못합니다. 새 버전에서 NWD로 저장해 주세요.",
                    "• 'Import NWD' on the Insert tab, or dropping a file on the window, reads an NWD or NWC and shows it in the 3D view and the plans. An empty project gets the levels of the file.\n• Click an element to see its Revit properties in the Properties palette; the right-click menu selects the same type, hides, or shows it in the tree. HH hides, HR shows again.\n• 'Quantities' in the Navisworks group counts and measures by kind, name, size and system; tick BOM to list a row with its price.\n• 'Build elements' turns ducts, pipes, walls, doors, windows and fixtures into editable elements. What was built leaves the NWD quantities, so nothing is counted twice.\n• A model exported in survey coordinates is moved to the middle and put onto the heights Revit gives its levels. Something lying far away does not make the building small in the views.\n• Models from plant design programs (E3D, PDMS and the like) and steel programs (Tekla and the like, through IFC) are sorted into pipes, fittings and valves, cable trays, equipment, steel beams and columns, plates and gratings, and bolts; pipe specs and bores, steel sizes and the weights written in the file go into the quantities. Steel is listed by section and weighed in kg, plates by thickness (PL10 and so on). With a single level, the plan shows pipes, trays and equipment at all heights.\n• When the same element is in the model twice at the same place (a model put in twice, or the same steel in the plant model and in IFC), the import dialog says so and the quantities count it once; 'Count all' in Quantities counts every copy. Steel that is only a line, and boxes that keep a space free for access or maintenance (names ending in '-VOLUME', or with ACCESS or MAINTENANCE), are taken for helpers: not counted, and hidden at first.\n• Files of a very old Navisworks format and NWF files (lists of files only) can't be read: save them as NWD with a newer release.",
                ));
                ui.add_space(4.0);
                ui.label(RichText::new(t("부품 모델링", "Part modeling")).strong());
                ui.label(t(
                    "• '부품 모델링' 탭에서 새 부품을 만들거나 편집합니다. 돌출·잘라내기·구멍·회전·패턴·대칭 복사를 피처 트리에 순서대로 쌓습니다.\n• 매개변수(예: W, OD)와 수식(W/2-30)으로 치수를 정하면 값을 바꿀 때 모양이 따라 바뀝니다.\n• '건물에 배치'로 평면에 놓으면 3D 뷰, 장비 집계표, 물량표와 금액에 들어갑니다. STL·OBJ·glTF로 내보낼 수 있습니다.",
                    "• On the Part Modeling tab, create or edit a part. Stack extrude, cut, hole, revolve, pattern and mirror features in the feature tree.\n• Drive sizes with parameters (e.g. W, OD) and formulas (W/2-30); change a value and the shape follows.\n• 'Place in building' puts it in the plan, the 3D view, the equipment schedule, the BOM and amounts. Export to STL, OBJ or glTF.",
                ));
                ui.add_space(4.0);
                ui.label(RichText::new(t("BOM 초안", "BOM draft")).strong());
                ui.label(t(
                    "• 해석 탭·애드인 탭·파일 메뉴의 'BOM 초안'을 누르면 지금까지 그린 모델로 물량표 초안이 바로 만들어집니다 (AI 사용 안 함). 모델 산출 물량에 행거·보온·플렉시블·댐퍼·점검구·밸브·슬리브·기초 같은 시공 부자재와 단가를 규칙으로 더합니다.\n• 손대지 않은 초안은 모델을 고칠 때마다 따라 바뀝니다. 줄을 끄거나 수량·단가를 고치면 그대로 두고, 모델이 바뀌면 '현재 모델로 다시 작성'을 알려 줍니다. CSV 내보내기, 단가를 집계표에 적용, 프로젝트와 함께 저장됩니다.\n• AI 초안(선택 사항)은 관리 탭 또는 파일 메뉴의 '환경 설정'에서 켜고 Anthropic API 키를 넣은 뒤 '설정 완료'를 누르면 쓸 수 있습니다. 물량 요약만 보냅니다.",
                    "• 'BOM Draft' (Analyze tab, Add-Ins tab or File menu) builds a bill of materials draft at once from what has been modelled so far (no AI): the drawing's quantities plus hangers, insulation, flexible ducts, dampers, access doors, valves, sleeves, bases and prices, by rules.\n• An untouched draft follows every model change. Once you switch lines off or edit quantities or prices it is kept, and a notice offers 'Rewrite from the current model' when the model changes. Export CSV, apply prices to the schedules; it is saved with the project.\n• The AI draft (optional) works after you switch it on in 'Options' (Manage tab or File menu), enter an Anthropic API key and press 'Finish setup'. Only a quantity summary is sent.",
                ));
                ui.add_space(4.0);
                ui.label(RichText::new(t("단축키", "Shortcuts")).strong());
                egui::Grid::new("keys").striped(true).show(ui, |ui| {
                    for (k, d) in [
                        ("WA / DR / WN / CL / RM", t("벽 / 문 / 창 / 기둥 / 룸", "Wall / Door / Window / Column / Room")),
                        ("DT / PI / CT", t("덕트 / 배관 / 케이블 트레이", "Duct / Pipe / Cable tray")),
                        ("AT / ME / SK / LF / EE", t("터미널 / 장비 / 스프링클러 / 조명 / 전기 장비", "Terminal / Equipment / Sprinkler / Light / Panel")),
                        ("GR / DI / TX", t("그리드 / 치수 / 텍스트", "Grid / Dimension / Text")),
                        ("MV / CO / AR / RO / MM / SL", t("이동 / 복사 / 배열 / 회전 / 대칭 / 분할", "Move / Copy / Array / Rotate / Mirror / Split")),
                        ("ZF  VV  HH  HR  SA", t("줌 맞춤, 가시성, 숨기기, 다시 표시, 같은 유형 선택", "Zoom fit, visibility, hide, reveal, select same type")),
                        ("Ctrl+Z / Ctrl+Y", t("실행 취소 / 다시 실행", "Undo / Redo")),
                        ("Ctrl+S / Ctrl+O / Ctrl+N", t("저장 / 열기 / 새로 만들기", "Save / Open / New")),
                        (t("휠, 가운데/오른쪽 끌기", "Wheel, middle/right drag"), t("확대·축소, 화면 이동", "Zoom, pan")),
                        (t("3D: 왼쪽 끌기", "3D: left drag"), t("궤도 회전 (Shift+끌기: 이동)", "Orbit (Shift+drag pans)")),
                    ] {
                        ui.label(RichText::new(k).monospace());
                        ui.label(d);
                        ui.end_row();
                    }
                });
                });
            });
            self.help_open = open;
        }
        if self.check_open {
            self.ensure_joins();
            let mut open = true;
            let mut goto: Option<(u64, P2)> = None;
            let lvl = self.level();
            // made again only when the model or the level changes: a model built from a large
            // NWD can have a hundred thousand open ends
            if !self.check_list.as_ref().is_some_and(|(r, l, _)| *r == self.rev && *l == lvl) {
                let at: std::collections::HashMap<u64, usize> = self.proj.elements.iter().enumerate().map(|(i, e)| (e.id, i)).collect();
                let list = self
                    .joins
                    .open_ends
                    .iter()
                    .filter_map(|(id, p)| {
                        let e = &self.proj.elements[*at.get(id)?];
                        (e.level == lvl).then(|| (*id, *p, e.describe()))
                    })
                    .collect();
                self.check_list = Some((self.rev, lvl, list));
            }
            let ends = self.check_list.as_ref().map_or(&[][..], |c| c.2.as_slice());
            egui::Window::new(t("시스템 연결 검사", "System Connection Check")).id(egui::Id::new("check_win")).open(&mut open).default_pos([640.0, 260.0]).default_width(340.0).show(ctx, |ui| {
                if ends.is_empty() {
                    ui.label(RichText::new(t("✔ 현재 레벨에 연결되지 않은 덕트/배관 끝이 없습니다.", "✔ No open duct or pipe ends on this level.")).color(Color32::from_rgb(0x1E, 0x8E, 0x3E)));
                } else {
                    ui.label(format!("{} {}", ends.len(), t("개의 열린 끝이 있습니다 (평면에 주황색 원으로 표시). 클릭하면 이동합니다.", "open ends found (orange circles in the plan). Click to go there.")));
                    let row = ui.text_style_height(&egui::TextStyle::Body);
                    egui::ScrollArea::vertical().max_height(260.0).show_rows(ui, row, ends.len(), |ui, range| {
                        for (id, p, label) in &ends[range] {
                            if ui.link(format!("{}  @ ({}, {})", label, fmt_len(p.x), fmt_len(p.y))).clicked() {
                                goto = Some((*id, *p));
                            }
                        }
                    });
                }
            });
            if let Some((id, p)) = goto {
                self.sel.clear();
                self.sel.insert(id);
                self.plan_cam.center = p;
                self.plan_cam.scale = self.plan_cam.scale.max(0.08);
            }
            self.check_open = open;
        }
    }

    pub fn revdiff_window(&mut self, ctx: &egui::Context) {
        if !self.revdiff.open {
            return;
        }
        let mut open = self.revdiff.open;
        egui::Window::new(t("도면 인식 & 리비전 비교 (VE)", "Raster Underlay & Revision Diff (VE)"))
            .id(egui::Id::new("revdiff_win"))
            .open(&mut open)
            .default_size([520.0, 380.0])
            .show(ctx, |ui| {
                ui.checkbox(&mut self.revdiff.show_overlay, t("리비전 비교 오버레이 표시", "Show revision diff overlay"));
                ui.checkbox(&mut self.revdiff.show_removed, t("삭제된 요소 표시", "Show removed elements"));
                ui.horizontal(|ui| {
                    ui.label(t("실측 거리 (mm):", "Real distance (mm):"));
                    ui.add(egui::DragValue::new(&mut self.revdiff.real_mm_input).speed(100.0).range(100.0..=500000.0));
                });
                ui.horizontal(|ui| {
                    ui.label(t("일치 임계값:", "Match score:"));
                    ui.add(egui::Slider::new(&mut self.revdiff.min_score, 0.5..=0.98));
                });
                ui.horizontal(|ui| {
                    if ui.button(t("매칭 결과 배치", "Place matched symbols")).clicked() {
                        if !self.revdiff.matches.is_empty() && self.revdiff.sheet.is_some() {
                            self.snapshot();
                            let sheet = self.revdiff.sheet.as_ref().unwrap();
                            let placed = crate::revdiff::place_matched_symbols(
                                &mut self.proj,
                                self.cur_view,
                                sheet,
                                &self.revdiff.matches,
                                self.revdiff.placement_kind,
                            );
                            self.dirty = true;
                            self.rev += 1;
                            self.revdiff.status = format!("{}{}", placed.len(), t("개 배치 완료", " placed"));
                        }
                    }
                    if ui.button(t("비교 CSV 저장", "Export Diff CSV")).clicked() {
                        if let Some(rep) = &self.revdiff.report {
                            let csv = crate::revdiff::export_revision_diff_csv(rep);
                            self.save_file(t("비교 CSV 저장", "Export Diff CSV"), "revision_diff.csv", ("CSV", &["csv"]), csv.as_bytes());
                            self.revdiff.status.clone_from(&self.status);
                        }
                    }
                });
                if let Some(rep) = &self.revdiff.report {
                    ui.separator();
                    ui.label(format!(
                        "{}: +{} / -{} / ~{}",
                        t("변경 요약", "Summary"),
                        rep.added,
                        rep.removed,
                        rep.modified
                    ));
                }
                if !self.revdiff.status.is_empty() {
                    ui.separator();
                    ui.label(&self.revdiff.status);
                }
            });
        self.revdiff.open = open;
    }
}
