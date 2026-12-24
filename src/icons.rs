//! Small vector icons drawn with the painter (no image files needed).

use eframe::egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Shape, Stroke};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Select,
    Wall,
    Door,
    Window,
    Column,
    Room,
    Grid,
    Duct,
    DuctSupply,
    DuctReturn,
    DuctExhaust,
    Terminal,
    Equip,
    Pipe,
    Sprinkler,
    Tray,
    Light,
    Panel,
    Dim,
    Text,
    Measure,
    Move,
    Copy,
    Rotate,
    Mirror,
    Delete,
    Undo,
    Redo,
    Open,
    Save,
    New,
    View3d,
    Plan,
    Schedule,
    Visibility,
    Level,
    Tile,
    ZoomFit,
    ZoomIn,
    ZoomOut,
    Home,
    Settings,
    Export,
    Help,
    Lang,
    Properties,
    Browser,
    Detail,
    Style,
    Hide,
    Crop,
    Check,
    Filter,
    Sample,
    TagOn,
    LinkCad,
    ManageLinks,
    Part,
    PartNew,
    PartPlace,
    Export3d,
    /// bill of materials with a sparkle: the AI BOM draft
    AiBom,
    /// bill of materials with a pencil: the BOM draft from the model
    BomDraft,
    /// plan lines turning into a solid: a drawing becomes the model
    CadModel,
    /// a drawing with counted symbols
    CadCount,
    /// a ruler on a drawing: set its scale by a known length
    CadScale,
    /// a drawing sheet going out: DXF export
    ExportDxf,
    /// a check list: measured against expected
    Verify,
    /// a stack of drawings: the example library
    Examples,
    /// solid blocks and a chain link: import a Navisworks model
    LinkNwd,
    /// solid blocks: a linked Navisworks model
    NwdModel,
    /// a duct and a pipe crossing with a red mark: interference check
    Clash,
    /// a duct with air arrows and a gauge: airflow and velocity
    Airflow,
    /// a grid of the same box: array copy
    Array,
}

const INK: Color32 = Color32::from_rgb(0x3A, 0x3F, 0x47);
const GRAY: Color32 = Color32::from_rgb(0x9A, 0xA0, 0xA8);
const LGRAY: Color32 = Color32::from_rgb(0xD6, 0xDA, 0xDF);
const BLUE: Color32 = Color32::from_rgb(0x2F, 0x5F, 0xD0);
const LBLUE: Color32 = Color32::from_rgb(0x9F, 0xBE, 0xF0);
const DUCT_TOP: Color32 = Color32::from_rgb(0xC9, 0xCF, 0xE8);
const DUCT_FRONT: Color32 = Color32::from_rgb(0x8C, 0x96, 0xC8);
const DUCT_SIDE: Color32 = Color32::from_rgb(0x6A, 0x74, 0xAE);
const MAG: Color32 = Color32::from_rgb(0xB8, 0x2C, 0x9C);
const RED: Color32 = Color32::from_rgb(0xD0, 0x2A, 0x2A);
const GREEN: Color32 = Color32::from_rgb(0x2E, 0x9A, 0x48);
const ORANGE: Color32 = Color32::from_rgb(0xD9, 0x82, 0x1E);
const YELLOW: Color32 = Color32::from_rgb(0xF2, 0xC6, 0x2C);

fn arc(c: Pos2, r: f32, a0: f32, a1: f32, n: usize) -> Vec<Pos2> {
    (0..=n)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            pos2(c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect()
}

pub fn draw(p: &Painter, r: Rect, icon: Icon, enabled: bool) {
    let s = r.width().min(r.height());
    let o = r.center() - vec2(s, s) * 0.5;
    let q = |x: f32, y: f32| pos2(o.x + x * s, o.y + y * s);
    let lw = (s / 16.0).max(1.0);
    let st = |c: Color32| Stroke::new(lw, if enabled { c } else { GRAY });
    let fc = |c: Color32| if enabled { c } else { LGRAY };
    let poly = |pts: Vec<Pos2>, fill: Color32, stroke: Stroke| {
        p.add(Shape::convex_polygon(pts, fc(fill), stroke));
    };
    let line = |a: Pos2, b: Pos2, stroke: Stroke| {
        p.line_segment([a, b], stroke);
    };
    let iso_box = |x0: f32, y0: f32, w: f32, h: f32, dep: f32, top: Color32, front: Color32, side: Color32| {
        // front face
        poly(vec![q(x0, y0 + dep), q(x0 + w, y0 + dep), q(x0 + w, y0 + dep + h), q(x0, y0 + dep + h)], front, st(INK));
        // top face
        poly(vec![q(x0, y0 + dep), q(x0 + dep, y0), q(x0 + w + dep, y0), q(x0 + w, y0 + dep)], top, st(INK));
        // side face
        poly(vec![q(x0 + w, y0 + dep), q(x0 + w + dep, y0), q(x0 + w + dep, y0 + h), q(x0 + w, y0 + dep + h)], side, st(INK));
    };
    match icon {
        Icon::Select => {
            let pts = vec![q(0.3, 0.12), q(0.3, 0.8), q(0.45, 0.65), q(0.56, 0.9), q(0.66, 0.85), q(0.55, 0.61), q(0.75, 0.6)];
            p.add(Shape::closed_line(pts.clone(), st(INK)));
            p.add(Shape::convex_polygon(vec![q(0.31, 0.16), q(0.31, 0.77), q(0.72, 0.6)], fc(Color32::WHITE), Stroke::NONE));
            p.add(Shape::closed_line(pts, st(INK)));
        }
        Icon::Wall => {
            poly(vec![q(0.1, 0.3), q(0.9, 0.3), q(0.9, 0.72), q(0.1, 0.72)], Color32::from_rgb(0xC9, 0xB8, 0xA6), st(INK));
            line(q(0.1, 0.51), q(0.9, 0.51), st(INK));
            for x in [0.3, 0.55, 0.8] {
                line(q(x, 0.3), q(x, 0.51), st(INK));
            }
            for x in [0.2, 0.43, 0.68] {
                line(q(x, 0.51), q(x, 0.72), st(INK));
            }
        }
        Icon::Door => {
            poly(vec![q(0.05, 0.75), q(0.25, 0.75), q(0.25, 0.85), q(0.05, 0.85)], GRAY, st(INK));
            poly(vec![q(0.75, 0.75), q(0.95, 0.75), q(0.95, 0.85), q(0.75, 0.85)], GRAY, st(INK));
            line(q(0.25, 0.75), q(0.25, 0.25), Stroke::new(lw * 1.6, if enabled { Color32::from_rgb(0x8B, 0x5A, 0x2B) } else { GRAY }));
            p.add(Shape::line(arc(q(0.25, 0.75), 0.5 * s, -FRAC_PI_2, 0.0, 12), st(BLUE)));
        }
        Icon::Window => {
            poly(vec![q(0.08, 0.4), q(0.92, 0.4), q(0.92, 0.62), q(0.08, 0.62)], Color32::WHITE, st(INK));
            line(q(0.08, 0.47), q(0.92, 0.47), st(LBLUE));
            line(q(0.08, 0.55), q(0.92, 0.55), st(BLUE));
            poly(vec![q(0.08, 0.3), q(0.2, 0.3), q(0.2, 0.72), q(0.08, 0.72)], GRAY, st(INK));
            poly(vec![q(0.8, 0.3), q(0.92, 0.3), q(0.92, 0.72), q(0.8, 0.72)], GRAY, st(INK));
        }
        Icon::Column => {
            iso_box(0.3, 0.12, 0.3, 0.7, 0.12, LGRAY, Color32::from_rgb(0xB4, 0xB8, 0xBE), Color32::from_rgb(0x8E, 0x94, 0x9C));
        }
        Icon::Room => {
            poly(vec![q(0.12, 0.18), q(0.88, 0.18), q(0.88, 0.82), q(0.12, 0.82)], Color32::from_rgb(0xE8, 0xF2, 0xE0), st(INK));
            line(q(0.12, 0.18), q(0.88, 0.82), Stroke::new(lw * 0.7, if enabled { GREEN } else { GRAY }));
            line(q(0.88, 0.18), q(0.12, 0.82), Stroke::new(lw * 0.7, if enabled { GREEN } else { GRAY }));
        }
        Icon::Grid => {
            p.circle(q(0.5, 0.22), s * 0.17, fc(Color32::WHITE), st(INK));
            p.text(q(0.5, 0.22), eframe::egui::Align2::CENTER_CENTER, "1", eframe::egui::FontId::proportional(s * 0.22), if enabled { INK } else { GRAY });
            let pts = [q(0.5, 0.39), q(0.5, 0.95)];
            p.extend(Shape::dashed_line(&pts, st(INK), s * 0.12, s * 0.06));
        }
        Icon::Duct | Icon::DuctSupply | Icon::DuctReturn | Icon::DuctExhaust => {
            let (top, front, side) = match icon {
                Icon::DuctReturn => (Color32::from_rgb(0xF0, 0xC8, 0xEC), Color32::from_rgb(0xD8, 0x86, 0xCE), Color32::from_rgb(0xB8, 0x60, 0xAC)),
                Icon::DuctExhaust => (Color32::from_rgb(0xC8, 0xEC, 0xD0), Color32::from_rgb(0x84, 0xC8, 0x92), Color32::from_rgb(0x5C, 0xA4, 0x6C)),
                Icon::DuctSupply => (Color32::from_rgb(0xC6, 0xCE, 0xF6), Color32::from_rgb(0x7C, 0x8A, 0xE6), Color32::from_rgb(0x5A, 0x66, 0xC8)),
                _ => (DUCT_TOP, DUCT_FRONT, DUCT_SIDE),
            };
            if icon == Icon::Duct {
                iso_box(0.08, 0.28, 0.6, 0.3, 0.22, top, front, side);
            } else {
                iso_box(0.1, 0.3, 0.55, 0.26, 0.2, top, front, side);
            }
        }
        Icon::Terminal => {
            poly(vec![q(0.12, 0.12), q(0.88, 0.12), q(0.88, 0.88), q(0.12, 0.88)], Color32::from_rgb(0xEE, 0xF1, 0xFA), st(INK));
            poly(vec![q(0.32, 0.32), q(0.68, 0.32), q(0.68, 0.68), q(0.32, 0.68)], Color32::from_rgb(0xC6, 0xCE, 0xF0), st(BLUE));
            for (a, b) in [((0.12, 0.12), (0.32, 0.32)), ((0.88, 0.12), (0.68, 0.32)), ((0.88, 0.88), (0.68, 0.68)), ((0.12, 0.88), (0.32, 0.68))] {
                line(q(a.0, a.1), q(b.0, b.1), st(BLUE));
            }
        }
        Icon::Equip => {
            iso_box(0.08, 0.2, 0.6, 0.5, 0.2, Color32::from_rgb(0xDC, 0xE2, 0xD6), Color32::from_rgb(0xB0, 0xBC, 0xA4), Color32::from_rgb(0x8C, 0x9A, 0x80));
            p.circle_stroke(q(0.38, 0.65), s * 0.15, st(INK));
            for k in 0..3 {
                let a = k as f32 * TAU / 3.0;
                line(q(0.38, 0.65), q(0.38 + 0.13 * a.cos(), 0.65 + 0.13 * a.sin()), st(INK));
            }
        }
        Icon::Pipe => {
            let a = q(0.15, 0.8);
            let b = q(0.85, 0.2);
            line(a, b, Stroke::new(s * 0.2, if enabled { INK } else { GRAY }));
            line(a, b, Stroke::new(s * 0.13, if enabled { Color32::from_rgb(0xC8, 0xCC, 0xD4) } else { LGRAY }));
            line(q(0.3, 0.67), q(0.7, 0.33), Stroke::new(s * 0.04, if enabled { Color32::WHITE } else { LGRAY }));
            p.circle(q(0.85, 0.2), s * 0.11, fc(Color32::from_rgb(0xE8, 0xEA, 0xEE)), st(INK));
        }
        Icon::Sprinkler => {
            line(q(0.5, 0.1), q(0.5, 0.5), Stroke::new(lw * 2.0, if enabled { RED } else { GRAY }));
            poly(vec![q(0.35, 0.5), q(0.65, 0.5), q(0.58, 0.62), q(0.42, 0.62)], Color32::from_rgb(0xE8, 0x9A, 0x9A), st(RED));
            line(q(0.25, 0.72), q(0.75, 0.72), st(RED));
            for x in [0.25, 0.5, 0.75] {
                line(q(x, 0.78), q(x + (x - 0.5) * 0.4, 0.92), st(LBLUE));
            }
        }
        Icon::Tray => {
            let c = if enabled { ORANGE } else { GRAY };
            line(q(0.1, 0.65), q(0.6, 0.15), Stroke::new(lw * 1.5, c));
            line(q(0.4, 0.85), q(0.9, 0.35), Stroke::new(lw * 1.5, c));
            for k in 0..6 {
                let f = 0.08 + k as f32 * 0.17;
                let a = q(0.1 + 0.5 * f, 0.65 - 0.5 * f);
                let b = q(0.4 + 0.5 * f, 0.85 - 0.5 * f);
                line(a, b, Stroke::new(lw, c));
            }
        }
        Icon::Light => {
            poly(vec![q(0.15, 0.28), q(0.85, 0.28), q(0.85, 0.48), q(0.15, 0.48)], Color32::from_rgb(0xFF, 0xF4, 0xC4), st(INK));
            for k in 0..5 {
                let x = 0.2 + k as f32 * 0.15;
                line(q(x, 0.58), q(x + (x - 0.5) * 0.3, 0.85), st(YELLOW));
            }
        }
        Icon::Panel => {
            poly(vec![q(0.22, 0.1), q(0.78, 0.1), q(0.78, 0.9), q(0.22, 0.9)], Color32::from_rgb(0xE4, 0xE6, 0xEA), st(INK));
            poly(vec![q(0.55, 0.2), q(0.38, 0.52), q(0.5, 0.52), q(0.44, 0.8), q(0.64, 0.44), q(0.52, 0.44)], YELLOW, Stroke::NONE);
            line(q(0.55, 0.2), q(0.38, 0.52), st(ORANGE));
            line(q(0.44, 0.8), q(0.64, 0.44), st(ORANGE));
        }
        Icon::Dim => {
            line(q(0.12, 0.25), q(0.12, 0.75), st(INK));
            line(q(0.88, 0.25), q(0.88, 0.75), st(INK));
            line(q(0.12, 0.6), q(0.88, 0.6), st(BLUE));
            line(q(0.07, 0.67), q(0.17, 0.53), Stroke::new(lw * 1.5, if enabled { INK } else { GRAY }));
            line(q(0.83, 0.67), q(0.93, 0.53), Stroke::new(lw * 1.5, if enabled { INK } else { GRAY }));
            p.text(q(0.5, 0.4), eframe::egui::Align2::CENTER_CENTER, "12", eframe::egui::FontId::proportional(s * 0.3), if enabled { INK } else { GRAY });
        }
        Icon::Text => {
            p.text(q(0.5, 0.52), eframe::egui::Align2::CENTER_CENTER, "A", eframe::egui::FontId::proportional(s * 0.8), if enabled { INK } else { GRAY });
        }
        Icon::Measure => {
            poly(vec![q(0.08, 0.38), q(0.92, 0.38), q(0.92, 0.66), q(0.08, 0.66)], YELLOW, st(INK));
            for k in 0..8 {
                let x = 0.16 + k as f32 * 0.1;
                let hh = if k % 2 == 0 { 0.5 } else { 0.45 };
                line(q(x, 0.38), q(x, hh), st(INK));
            }
        }
        Icon::Move => {
            let c = q(0.5, 0.5);
            for k in 0..4 {
                let a = k as f32 * FRAC_PI_2;
                let d = vec2(a.cos(), a.sin());
                let tip = c + d * s * 0.42;
                line(c, tip, st(INK));
                let n = vec2(-d.y, d.x);
                poly(vec![tip + d * s * 0.04, tip - d * s * 0.12 + n * s * 0.08, tip - d * s * 0.12 - n * s * 0.08], INK, Stroke::NONE);
            }
        }
        Icon::Copy => {
            poly(vec![q(0.12, 0.12), q(0.6, 0.12), q(0.6, 0.6), q(0.12, 0.6)], Color32::WHITE, st(INK));
            poly(vec![q(0.4, 0.4), q(0.88, 0.4), q(0.88, 0.88), q(0.4, 0.88)], LBLUE, st(BLUE));
        }
        Icon::Rotate => {
            p.add(Shape::line(arc(q(0.5, 0.52), s * 0.32, -PI * 0.9, PI * 0.55, 20), Stroke::new(lw * 1.4, if enabled { BLUE } else { GRAY })));
            let tip = q(0.5 + 0.32 * (PI * 0.55).cos(), 0.52 + 0.32 * (PI * 0.55).sin());
            poly(vec![tip + vec2(-s * 0.14, -s * 0.02), tip + vec2(s * 0.06, -s * 0.12), tip + vec2(s * 0.04, s * 0.1)], BLUE, Stroke::NONE);
        }
        Icon::Mirror => {
            poly(vec![q(0.1, 0.8), q(0.42, 0.8), q(0.42, 0.25)], LBLUE, st(BLUE));
            poly(vec![q(0.58, 0.25), q(0.58, 0.8), q(0.9, 0.8)], Color32::WHITE, st(INK));
            p.extend(Shape::dashed_line(&[q(0.5, 0.08), q(0.5, 0.95)], st(RED), s * 0.08, s * 0.05));
        }
        Icon::Delete => {
            let c = if enabled { RED } else { GRAY };
            line(q(0.22, 0.22), q(0.78, 0.78), Stroke::new(lw * 2.4, c));
            line(q(0.78, 0.22), q(0.22, 0.78), Stroke::new(lw * 2.4, c));
        }
        Icon::Undo | Icon::Redo => {
            let flip = icon == Icon::Redo;
            let fx = |x: f32| if flip { 1.0 - x } else { x };
            let pts: Vec<Pos2> = arc(pos2(0.0, 0.0), 1.0, PI * 1.05, PI * 2.05, 14)
                .into_iter()
                .map(|v| q(fx(0.55 + v.x * 0.3), 0.58 + v.y * 0.3))
                .collect();
            p.add(Shape::line(pts, Stroke::new(lw * 1.6, if enabled { Color32::from_rgb(0xE0, 0xE4, 0xEA) } else { GRAY })));
            poly(vec![q(fx(0.1), 0.5), q(fx(0.38), 0.42), q(fx(0.3), 0.72)], if enabled { Color32::from_rgb(0xE0, 0xE4, 0xEA) } else { GRAY }, Stroke::NONE);
        }
        Icon::Open => {
            poly(vec![q(0.08, 0.25), q(0.38, 0.25), q(0.45, 0.33), q(0.85, 0.33), q(0.85, 0.82), q(0.08, 0.82)], Color32::from_rgb(0xE8, 0xB8, 0x48), st(Color32::from_rgb(0x9A, 0x6E, 0x10)));
            poly(vec![q(0.2, 0.45), q(0.98, 0.45), q(0.85, 0.82), q(0.08, 0.82)], Color32::from_rgb(0xF6, 0xD3, 0x6E), st(Color32::from_rgb(0x9A, 0x6E, 0x10)));
        }
        Icon::Save => {
            poly(vec![q(0.12, 0.12), q(0.78, 0.12), q(0.88, 0.22), q(0.88, 0.88), q(0.12, 0.88)], Color32::from_rgb(0x4A, 0x78, 0xD0), st(Color32::from_rgb(0x1E, 0x40, 0x90)));
            poly(vec![q(0.28, 0.12), q(0.7, 0.12), q(0.7, 0.36), q(0.28, 0.36)], Color32::WHITE, Stroke::NONE);
            poly(vec![q(0.24, 0.55), q(0.76, 0.55), q(0.76, 0.88), q(0.24, 0.88)], Color32::from_rgb(0xE6, 0xEC, 0xF6), Stroke::NONE);
        }
        Icon::New => {
            poly(vec![q(0.2, 0.08), q(0.62, 0.08), q(0.8, 0.26), q(0.8, 0.92), q(0.2, 0.92)], Color32::WHITE, st(INK));
            line(q(0.62, 0.08), q(0.62, 0.26), st(INK));
            line(q(0.62, 0.26), q(0.8, 0.26), st(INK));
        }
        Icon::View3d => {
            let top = q(0.5, 0.12);
            let l = q(0.14, 0.32);
            let rr = q(0.86, 0.32);
            let c = q(0.5, 0.52);
            poly(vec![top, rr, c, l], Color32::from_rgb(0xD8, 0xE4, 0xF4), st(INK));
            poly(vec![l, c, q(0.5, 0.92), q(0.14, 0.72)], Color32::from_rgb(0x9C, 0xB6, 0xDC), st(INK));
            poly(vec![c, rr, q(0.86, 0.72), q(0.5, 0.92)], Color32::from_rgb(0x6E, 0x90, 0xC6), st(INK));
        }
        Icon::Plan => {
            poly(vec![q(0.14, 0.1), q(0.66, 0.1), q(0.66, 0.62), q(0.14, 0.62)], Color32::WHITE, st(INK));
            poly(vec![q(0.34, 0.38), q(0.86, 0.38), q(0.86, 0.9), q(0.34, 0.9)], Color32::WHITE, st(INK));
            line(q(0.34, 0.64), q(0.86, 0.64), st(BLUE));
            line(q(0.6, 0.38), q(0.6, 0.9), st(BLUE));
        }
        Icon::Schedule => {
            poly(vec![q(0.1, 0.14), q(0.9, 0.14), q(0.9, 0.86), q(0.1, 0.86)], Color32::WHITE, st(INK));
            poly(vec![q(0.1, 0.14), q(0.9, 0.14), q(0.9, 0.32), q(0.1, 0.32)], LBLUE, st(INK));
            for y in [0.5, 0.68] {
                line(q(0.1, y), q(0.9, y), st(GRAY));
            }
            line(q(0.4, 0.14), q(0.4, 0.86), st(GRAY));
        }
        Icon::Visibility => {
            p.circle(q(0.3, 0.55), s * 0.16, fc(Color32::from_rgb(0xCF, 0xE6, 0xFA)), st(INK));
            p.circle(q(0.7, 0.55), s * 0.16, fc(Color32::from_rgb(0xCF, 0xE6, 0xFA)), st(INK));
            line(q(0.46, 0.55), q(0.54, 0.55), st(INK));
            line(q(0.14, 0.5), q(0.05, 0.35), st(INK));
            line(q(0.86, 0.5), q(0.95, 0.35), st(INK));
        }
        Icon::Level => {
            p.extend(Shape::dashed_line(&[q(0.05, 0.6), q(0.75, 0.6)], st(INK), s * 0.1, s * 0.05));
            poly(vec![q(0.75, 0.6), q(0.95, 0.45), q(0.95, 0.75)], BLUE, Stroke::NONE);
        }
        Icon::Tile => {
            poly(vec![q(0.08, 0.15), q(0.48, 0.15), q(0.48, 0.85), q(0.08, 0.85)], Color32::WHITE, st(INK));
            poly(vec![q(0.52, 0.15), q(0.92, 0.15), q(0.92, 0.85), q(0.52, 0.85)], Color32::WHITE, st(INK));
            poly(vec![q(0.08, 0.15), q(0.48, 0.15), q(0.48, 0.27), q(0.08, 0.27)], LBLUE, Stroke::NONE);
            poly(vec![q(0.52, 0.15), q(0.92, 0.15), q(0.92, 0.27), q(0.52, 0.27)], LBLUE, Stroke::NONE);
        }
        Icon::ZoomFit | Icon::ZoomIn | Icon::ZoomOut => {
            p.circle(q(0.42, 0.42), s * 0.26, fc(Color32::from_rgb(0xEA, 0xF3, 0xFC)), st(INK));
            line(q(0.6, 0.6), q(0.9, 0.9), Stroke::new(lw * 2.4, if enabled { INK } else { GRAY }));
            match icon {
                Icon::ZoomIn => {
                    line(q(0.3, 0.42), q(0.54, 0.42), st(INK));
                    line(q(0.42, 0.3), q(0.42, 0.54), st(INK));
                }
                Icon::ZoomOut => line(q(0.3, 0.42), q(0.54, 0.42), st(INK)),
                _ => {
                    p.rect_stroke(Rect::from_min_max(q(0.32, 0.33), q(0.52, 0.51)), 0.0, st(BLUE), eframe::egui::StrokeKind::Middle);
                }
            }
        }
        Icon::Home => {
            poly(vec![q(0.5, 0.12), q(0.9, 0.5), q(0.1, 0.5)], Color32::from_rgb(0xD0, 0x5A, 0x3A), st(INK));
            poly(vec![q(0.22, 0.5), q(0.78, 0.5), q(0.78, 0.88), q(0.22, 0.88)], Color32::from_rgb(0xF3, 0xEE, 0xE2), st(INK));
            poly(vec![q(0.42, 0.62), q(0.58, 0.62), q(0.58, 0.88), q(0.42, 0.88)], Color32::from_rgb(0x8B, 0x5A, 0x2B), Stroke::NONE);
        }
        Icon::Settings => {
            let c = q(0.5, 0.5);
            for k in 0..8 {
                let a = k as f32 * TAU / 8.0;
                let d = vec2(a.cos(), a.sin());
                line(c + d * s * 0.2, c + d * s * 0.42, Stroke::new(lw * 2.6, if enabled { INK } else { GRAY }));
            }
            p.circle(c, s * 0.27, fc(Color32::from_rgb(0xB8, 0xC0, 0xCC)), st(INK));
            p.circle(c, s * 0.1, fc(Color32::WHITE), st(INK));
        }
        Icon::Export => {
            poly(vec![q(0.12, 0.3), q(0.62, 0.3), q(0.62, 0.9), q(0.12, 0.9)], Color32::WHITE, st(INK));
            for y in [0.45, 0.6, 0.75] {
                line(q(0.2, y), q(0.54, y), st(GREEN));
            }
            line(q(0.45, 0.2), q(0.88, 0.2), Stroke::new(lw * 1.6, if enabled { GREEN } else { GRAY }));
            poly(vec![q(0.95, 0.2), q(0.8, 0.1), q(0.8, 0.3)], GREEN, Stroke::NONE);
        }
        Icon::Help => {
            p.circle(q(0.5, 0.5), s * 0.4, fc(Color32::from_rgb(0x3A, 0x7A, 0xD8)), Stroke::NONE);
            p.text(q(0.5, 0.52), eframe::egui::Align2::CENTER_CENTER, "?", eframe::egui::FontId::proportional(s * 0.6), Color32::WHITE);
        }
        Icon::Lang => {
            p.circle(q(0.5, 0.5), s * 0.4, fc(Color32::from_rgb(0xDD, 0xEE, 0xFF)), st(INK));
            p.add(Shape::ellipse_stroke(q(0.5, 0.5), vec2(s * 0.18, s * 0.4), st(INK)));
            line(q(0.1, 0.5), q(0.9, 0.5), st(INK));
            line(q(0.16, 0.3), q(0.84, 0.3), st(INK));
            line(q(0.16, 0.7), q(0.84, 0.7), st(INK));
        }
        Icon::Properties => {
            poly(vec![q(0.14, 0.1), q(0.86, 0.1), q(0.86, 0.9), q(0.14, 0.9)], Color32::WHITE, st(INK));
            for (k, y) in [0.28, 0.45, 0.62, 0.78].iter().enumerate() {
                line(q(0.24, *y), q(0.44, *y), st(GRAY));
                line(q(0.52, *y), q(if k % 2 == 0 { 0.78 } else { 0.7 }, *y), st(BLUE));
            }
        }
        Icon::Browser => {
            line(q(0.25, 0.2), q(0.25, 0.8), st(GRAY));
            for y in [0.4, 0.6, 0.8] {
                line(q(0.25, y), q(0.42, y), st(GRAY));
                poly(vec![q(0.45, y - 0.07), q(0.88, y - 0.07), q(0.88, y + 0.07), q(0.45, y + 0.07)], Color32::WHITE, st(INK));
            }
            poly(vec![q(0.12, 0.1), q(0.4, 0.1), q(0.4, 0.26), q(0.12, 0.26)], Color32::from_rgb(0xE8, 0xB8, 0x48), st(INK));
        }
        Icon::Detail => {
            line(q(0.12, 0.3), q(0.88, 0.3), Stroke::new(lw * 0.8, if enabled { INK } else { GRAY }));
            line(q(0.12, 0.52), q(0.88, 0.52), Stroke::new(lw * 1.6, if enabled { INK } else { GRAY }));
            line(q(0.12, 0.76), q(0.88, 0.76), Stroke::new(lw * 2.6, if enabled { INK } else { GRAY }));
        }
        Icon::Style => {
            iso_box(0.15, 0.2, 0.45, 0.45, 0.2, Color32::from_rgb(0xF0, 0xF0, 0xF0), Color32::from_rgb(0xB0, 0xB8, 0xC8), Color32::from_rgb(0x84, 0x90, 0xA8));
        }
        Icon::Hide => {
            p.circle(q(0.32, 0.56), s * 0.15, fc(Color32::from_rgb(0x50, 0x80, 0xC8)), st(INK));
            p.circle(q(0.68, 0.56), s * 0.15, fc(Color32::from_rgb(0x50, 0x80, 0xC8)), st(INK));
            line(q(0.47, 0.56), q(0.53, 0.56), st(INK));
        }
        Icon::Crop => {
            line(q(0.25, 0.08), q(0.25, 0.75), st(INK));
            line(q(0.25, 0.75), q(0.92, 0.75), st(INK));
            line(q(0.08, 0.25), q(0.75, 0.25), st(INK));
            line(q(0.75, 0.25), q(0.75, 0.92), st(INK));
        }
        Icon::Check => {
            p.add(Shape::line(vec![q(0.15, 0.55), q(0.4, 0.8), q(0.85, 0.22)], Stroke::new(lw * 2.2, if enabled { GREEN } else { GRAY })));
        }
        Icon::Filter => {
            poly(vec![q(0.1, 0.15), q(0.9, 0.15), q(0.58, 0.52), q(0.42, 0.52)], Color32::from_rgb(0xF0, 0xF0, 0xF0), st(INK));
            poly(vec![q(0.42, 0.52), q(0.58, 0.52), q(0.58, 0.88), q(0.42, 0.8)], Color32::from_rgb(0xF0, 0xF0, 0xF0), st(INK));
        }
        Icon::Sample => {
            poly(vec![q(0.1, 0.45), q(0.5, 0.12), q(0.9, 0.45)], Color32::from_rgb(0x6E, 0x90, 0xC6), st(INK));
            poly(vec![q(0.18, 0.45), q(0.82, 0.45), q(0.82, 0.88), q(0.18, 0.88)], Color32::from_rgb(0xF2, 0xF2, 0xF2), st(INK));
            for x in [0.3, 0.55] {
                poly(vec![q(x, 0.56), q(x + 0.14, 0.56), q(x + 0.14, 0.7), q(x, 0.7)], LBLUE, Stroke::NONE);
            }
        }
        Icon::TagOn => {
            poly(vec![q(0.1, 0.3), q(0.7, 0.3), q(0.9, 0.5), q(0.7, 0.7), q(0.1, 0.7)], Color32::from_rgb(0xFF, 0xF8, 0xD8), st(INK));
            p.circle(q(0.72, 0.5), s * 0.05, fc(INK), Stroke::NONE);
            line(q(0.2, 0.45), q(0.55, 0.45), st(BLUE));
            line(q(0.2, 0.56), q(0.48, 0.56), st(BLUE));
        }
        Icon::LinkCad => {
            // a drawing sheet with plan lines and a chain link
            poly(vec![q(0.1, 0.08), q(0.72, 0.08), q(0.72, 0.78), q(0.1, 0.78)], Color32::WHITE, st(INK));
            line(q(0.18, 0.22), q(0.64, 0.22), st(GRAY));
            line(q(0.18, 0.22), q(0.18, 0.66), st(GRAY));
            line(q(0.18, 0.66), q(0.5, 0.66), st(GRAY));
            line(q(0.42, 0.22), q(0.42, 0.48), st(GRAY));
            line(q(0.18, 0.44), q(0.42, 0.44), st(GRAY));
            let c = if enabled { BLUE } else { GRAY };
            let lk = Stroke::new(lw * 1.4, c);
            p.add(Shape::ellipse_stroke(q(0.66, 0.74), vec2(s * 0.13, s * 0.08), lk));
            p.add(Shape::ellipse_stroke(q(0.82, 0.86), vec2(s * 0.13, s * 0.08), lk));
        }
        Icon::ManageLinks => {
            for (k, y) in [0.14, 0.42, 0.7].into_iter().enumerate() {
                poly(vec![q(0.1, y), q(0.62, y), q(0.62, y + 0.2), q(0.1, y + 0.2)], if k == 0 { Color32::from_rgb(0xE6, 0xEE, 0xFA) } else { Color32::WHITE }, st(INK));
                line(q(0.17, y + 0.1), q(0.5, y + 0.1), st(GRAY));
            }
            let c = if enabled { BLUE } else { GRAY };
            p.circle(q(0.8, 0.52), s * 0.13, fc(c), Stroke::NONE);
            p.circle(q(0.8, 0.52), s * 0.05, fc(Color32::WHITE), Stroke::NONE);
        }
        Icon::Part | Icon::PartNew | Icon::PartPlace => {
            // a bolted flange: disk with a bore and bolt holes
            let (cy, rx, ry, th) = if icon == Icon::PartPlace { (0.34, 0.32, 0.14, 0.1) } else { (0.42, 0.4, 0.18, 0.13) };
            let dark = fc(Color32::from_rgb(0x6A, 0x82, 0xB4));
            let light = fc(Color32::from_rgb(0xBF, 0xD0, 0xEE));
            if icon == Icon::PartPlace {
                poly(vec![q(0.04, 0.92), q(0.22, 0.72), q(0.96, 0.72), q(0.78, 0.92)], Color32::from_rgb(0xEE, 0xF4, 0xEC), st(GREEN));
            }
            p.add(Shape::ellipse_filled(q(0.5, cy + th), vec2(s * rx, s * ry), dark));
            p.add(Shape::rect_filled(Rect::from_min_max(q(0.5 - rx, cy), q(0.5 + rx, cy + th)), 0.0, dark));
            let bottom: Vec<Pos2> = (0..=14).map(|i| {
                let a = PI * i as f32 / 14.0;
                q(0.5 + rx * a.cos(), cy + th + ry * a.sin())
            }).collect();
            p.add(Shape::line(bottom, st(INK)));
            line(q(0.5 - rx, cy), q(0.5 - rx, cy + th), st(INK));
            line(q(0.5 + rx, cy), q(0.5 + rx, cy + th), st(INK));
            p.add(Shape::ellipse_filled(q(0.5, cy), vec2(s * rx, s * ry), light));
            p.add(Shape::ellipse_stroke(q(0.5, cy), vec2(s * rx, s * ry), st(INK)));
            p.add(Shape::ellipse_filled(q(0.5, cy), vec2(s * rx * 0.4, s * ry * 0.4), fc(Color32::WHITE)));
            p.add(Shape::ellipse_stroke(q(0.5, cy), vec2(s * rx * 0.4, s * ry * 0.4), st(INK)));
            for k in 0..6 {
                let a = k as f32 * TAU / 6.0 + 0.52;
                p.add(Shape::ellipse_filled(q(0.5 + rx * 0.72 * a.cos(), cy + ry * 0.72 * a.sin()), vec2(s * 0.035, s * 0.02), fc(INK)));
            }
            if icon == Icon::PartNew {
                let g = if enabled { GREEN } else { GRAY };
                p.circle(q(0.8, 0.8), s * 0.17, g, Stroke::NONE);
                line(q(0.8, 0.69), q(0.8, 0.91), Stroke::new(lw * 1.8, Color32::WHITE));
                line(q(0.69, 0.8), q(0.91, 0.8), Stroke::new(lw * 1.8, Color32::WHITE));
            }
            if icon == Icon::PartPlace {
                let g = if enabled { GREEN } else { GRAY };
                line(q(0.5, cy + th + ry + 0.02), q(0.5, 0.8), Stroke::new(lw * 1.4, g));
                poly(vec![q(0.5, 0.86), q(0.42, 0.76), q(0.58, 0.76)], g, Stroke::NONE);
            }
        }
        Icon::Export3d => {
            iso_box(0.08, 0.36, 0.4, 0.36, 0.16, Color32::from_rgb(0xC9, 0xD8, 0xF0), Color32::from_rgb(0x8C, 0xA6, 0xD6), Color32::from_rgb(0x6A, 0x86, 0xBC));
            let g = if enabled { GREEN } else { GRAY };
            line(q(0.42, 0.2), q(0.84, 0.2), Stroke::new(lw * 1.6, g));
            poly(vec![q(0.96, 0.2), q(0.8, 0.08), q(0.8, 0.32)], GREEN, Stroke::NONE);
        }
        Icon::AiBom => {
            // the schedule sheet...
            poly(vec![q(0.06, 0.26), q(0.74, 0.26), q(0.74, 0.92), q(0.06, 0.92)], Color32::WHITE, st(INK));
            poly(vec![q(0.06, 0.26), q(0.74, 0.26), q(0.74, 0.42), q(0.06, 0.42)], LBLUE, st(INK));
            for y in [0.59, 0.76] {
                line(q(0.06, y), q(0.74, y), st(GRAY));
            }
            line(q(0.3, 0.26), q(0.3, 0.92), st(GRAY));
            // ...with sparkles (two crossed diamonds make a four-pointed star)
            let star = |cx: f32, cy: f32, r: f32, c: Color32| {
                poly(vec![q(cx, cy - r), q(cx + r * 0.28, cy), q(cx, cy + r), q(cx - r * 0.28, cy)], c, Stroke::NONE);
                poly(vec![q(cx - r, cy), q(cx, cy - r * 0.28), q(cx + r, cy), q(cx, cy + r * 0.28)], c, Stroke::NONE);
            };
            star(0.76, 0.24, 0.22, ORANGE);
            star(0.76, 0.24, 0.1, YELLOW);
            star(0.93, 0.5, 0.09, MAG);
        }
        Icon::BomDraft => {
            // the schedule sheet...
            poly(vec![q(0.06, 0.08), q(0.74, 0.08), q(0.74, 0.86), q(0.06, 0.86)], Color32::WHITE, st(INK));
            poly(vec![q(0.06, 0.08), q(0.74, 0.08), q(0.74, 0.25), q(0.06, 0.25)], LBLUE, st(INK));
            for y in [0.45, 0.65] {
                line(q(0.06, y), q(0.74, y), st(GRAY));
            }
            line(q(0.3, 0.08), q(0.3, 0.86), st(GRAY));
            // ...being written with a pencil
            poly(vec![q(0.515, 0.825), q(0.87, 0.47), q(0.97, 0.57), q(0.615, 0.925)], ORANGE, st(INK));
            poly(vec![q(0.813, 0.527), q(0.87, 0.47), q(0.97, 0.57), q(0.913, 0.627)], MAG, st(INK));
            poly(vec![q(0.515, 0.825), q(0.615, 0.925), q(0.47, 0.97)], Color32::from_rgb(0xF0, 0xD8, 0xA8), st(INK));
            p.circle_filled(q(0.485, 0.955), s * 0.025, if enabled { INK } else { GRAY });
        }
        Icon::CadModel => {
            // two plan lines...
            poly(vec![q(0.04, 0.06), q(0.5, 0.06), q(0.5, 0.46), q(0.04, 0.46)], Color32::WHITE, st(INK));
            for (a, b) in [(q(0.12, 0.38), q(0.12, 0.14)), (q(0.12, 0.14), q(0.42, 0.14)), (q(0.2, 0.38), q(0.2, 0.22)), (q(0.2, 0.22), q(0.42, 0.22))] {
                line(a, b, st(GRAY));
            }
            let g = if enabled { GREEN } else { GRAY };
            line(q(0.3, 0.56), q(0.3, 0.72), Stroke::new(lw * 1.6, g));
            line(q(0.3, 0.72), q(0.42, 0.72), Stroke::new(lw * 1.6, g));
            poly(vec![q(0.52, 0.72), q(0.4, 0.63), q(0.4, 0.81)], GREEN, Stroke::NONE);
            // ...become a wall
            iso_box(0.56, 0.44, 0.26, 0.38, 0.13, Color32::from_rgb(0xE8, 0xDC, 0xCE), Color32::from_rgb(0xC9, 0xB8, 0xA6), Color32::from_rgb(0xA8, 0x94, 0x80));
        }
        Icon::CadCount => {
            poly(vec![q(0.06, 0.08), q(0.78, 0.08), q(0.78, 0.8), q(0.06, 0.8)], Color32::WHITE, st(INK));
            for (x, y) in [(0.24, 0.27), (0.52, 0.27), (0.24, 0.57)] {
                p.circle_stroke(q(x, y), s * 0.09, st(BLUE));
                line(q(x - 0.05, y), q(x + 0.05, y), st(BLUE));
                line(q(x, y - 0.05), q(x, y + 0.05), st(BLUE));
            }
            p.circle(q(0.72, 0.72), s * 0.22, if enabled { ORANGE } else { LGRAY }, Stroke::NONE);
            p.text(q(0.72, 0.73), eframe::egui::Align2::CENTER_CENTER, "3", eframe::egui::FontId::proportional(s * 0.34), Color32::WHITE);
        }
        Icon::CadScale => {
            poly(vec![q(0.1, 0.06), q(0.9, 0.06), q(0.9, 0.56), q(0.1, 0.56)], Color32::WHITE, st(INK));
            line(q(0.24, 0.16), q(0.24, 0.44), st(BLUE));
            line(q(0.76, 0.16), q(0.76, 0.44), st(BLUE));
            line(q(0.24, 0.3), q(0.76, 0.3), st(BLUE));
            poly(vec![q(0.04, 0.68), q(0.96, 0.68), q(0.96, 0.92), q(0.04, 0.92)], Color32::from_rgb(0xFF, 0xE9, 0xA8), st(INK));
            for k in 0..8 {
                let x = 0.13 + k as f32 * 0.105;
                line(q(x, 0.68), q(x, if k % 2 == 0 { 0.82 } else { 0.77 }), st(INK));
            }
        }
        Icon::ExportDxf => {
            poly(vec![q(0.1, 0.26), q(0.66, 0.26), q(0.66, 0.92), q(0.1, 0.92)], Color32::WHITE, st(INK));
            for (a, b) in [(q(0.2, 0.8), q(0.2, 0.42)), (q(0.2, 0.42), q(0.56, 0.42)), (q(0.56, 0.42), q(0.56, 0.8)), (q(0.2, 0.62), q(0.38, 0.62)), (q(0.38, 0.62), q(0.38, 0.8))] {
                line(a, b, st(BLUE));
            }
            line(q(0.46, 0.15), q(0.86, 0.15), Stroke::new(lw * 1.6, if enabled { GREEN } else { GRAY }));
            poly(vec![q(0.97, 0.15), q(0.82, 0.04), q(0.82, 0.26)], GREEN, Stroke::NONE);
        }
        Icon::Examples => {
            // two sheets behind, a plan in front
            poly(vec![q(0.3, 0.06), q(0.94, 0.06), q(0.94, 0.62), q(0.3, 0.62)], Color32::from_rgb(0xDD, 0xE6, 0xF5), st(INK));
            poly(vec![q(0.18, 0.2), q(0.82, 0.2), q(0.82, 0.76), q(0.18, 0.76)], Color32::from_rgb(0xEE, 0xF3, 0xFB), st(INK));
            poly(vec![q(0.06, 0.34), q(0.7, 0.34), q(0.7, 0.92), q(0.06, 0.92)], Color32::WHITE, st(INK));
            for (a, b) in [
                (q(0.16, 0.82), q(0.16, 0.46)),
                (q(0.16, 0.46), q(0.6, 0.46)),
                (q(0.6, 0.46), q(0.6, 0.82)),
                (q(0.6, 0.82), q(0.44, 0.82)),
                (q(0.3, 0.82), q(0.16, 0.82)),
                (q(0.38, 0.46), q(0.38, 0.62)),
            ] {
                line(a, b, st(BLUE));
            }
            line(q(0.3, 0.82), q(0.41, 0.73), st(ORANGE));
        }
        Icon::Verify => {
            poly(vec![q(0.14, 0.12), q(0.8, 0.12), q(0.8, 0.92), q(0.14, 0.92)], Color32::WHITE, st(INK));
            poly(vec![q(0.34, 0.05), q(0.6, 0.05), q(0.6, 0.18), q(0.34, 0.18)], GRAY, st(INK));
            for y in [0.36, 0.56, 0.76] {
                p.add(Shape::line(vec![q(0.22, y), q(0.28, y + 0.06), q(0.38, y - 0.07)], Stroke::new(lw * 1.5, if enabled { GREEN } else { GRAY })));
                line(q(0.46, y), q(0.7, y), st(GRAY));
            }
        }
        Icon::LinkNwd | Icon::NwdModel => {
            // a building of blocks with a pipe on it, as a coordination model shows one
            let up = if icon == Icon::LinkNwd { 0.0 } else { 0.06 };
            iso_box(0.06, 0.4 + up, 0.5, 0.34, 0.2, Color32::from_rgb(0xDF, 0xE9, 0xDC), Color32::from_rgb(0xA6, 0xC2, 0x9C), Color32::from_rgb(0x7E, 0x9E, 0x74));
            iso_box(0.2, 0.12 + up, 0.24, 0.24, 0.12, Color32::from_rgb(0xC9, 0xD8, 0xF0), Color32::from_rgb(0x8C, 0xA6, 0xD6), Color32::from_rgb(0x6A, 0x86, 0xBC));
            line(q(0.06, 0.57 + up), q(0.56, 0.57 + up), st(Color32::WHITE));
            if icon == Icon::LinkNwd {
                let c = if enabled { BLUE } else { GRAY };
                let lk = Stroke::new(lw * 1.4, c);
                p.add(Shape::ellipse_stroke(q(0.66, 0.78), vec2(s * 0.13, s * 0.08), lk));
                p.add(Shape::ellipse_stroke(q(0.82, 0.9), vec2(s * 0.13, s * 0.08), lk));
            }
        }
        Icon::Clash => {
            // a duct across, a pipe through it, the clash marked
            poly(vec![q(0.06, 0.34), q(0.94, 0.34), q(0.94, 0.62), q(0.06, 0.62)], DUCT_TOP, st(DUCT_SIDE));
            poly(vec![q(0.4, 0.06), q(0.56, 0.06), q(0.56, 0.94), q(0.4, 0.94)], Color32::from_rgb(0x7C, 0xC8, 0x8C), st(GREEN));
            let c = if enabled { RED } else { GRAY };
            p.circle_stroke(q(0.48, 0.48), s * 0.2, Stroke::new(lw * 1.6, c));
            line(q(0.36, 0.36), q(0.6, 0.6), Stroke::new(lw * 1.4, c));
            line(q(0.36, 0.6), q(0.6, 0.36), Stroke::new(lw * 1.4, c));
        }
        Icon::Airflow => {
            // a duct with the air going through, and a gauge
            poly(vec![q(0.04, 0.5), q(0.62, 0.5), q(0.62, 0.86), q(0.04, 0.86)], DUCT_TOP, st(DUCT_SIDE));
            let a = st(BLUE);
            for y in [0.62, 0.74] {
                line(q(0.12, y), q(0.5, y), a);
                line(q(0.5, y), q(0.43, y - 0.05), a);
                line(q(0.5, y), q(0.43, y + 0.05), a);
            }
            p.circle(q(0.72, 0.34), s * 0.24, fc(Color32::WHITE), st(INK));
            p.add(Shape::line(arc(q(0.72, 0.34), s * 0.17, PI * 0.8, PI * 2.2, 14), st(GREEN)));
            let ang = -PI * 0.25;
            line(q(0.72, 0.34), pos2(o.x + 0.72 * s + ang.cos() * s * 0.16, o.y + 0.34 * s + ang.sin() * s * 0.16), Stroke::new(lw * 1.4, if enabled { RED } else { GRAY }));
        }
        Icon::Array => {
            for (i, (x, y)) in [(0.1, 0.1), (0.4, 0.1), (0.7, 0.1), (0.1, 0.4), (0.4, 0.4), (0.7, 0.4), (0.1, 0.7), (0.4, 0.7), (0.7, 0.7)].into_iter().enumerate() {
                let first = i == 0;
                poly(vec![q(x, y), q(x + 0.2, y), q(x + 0.2, y + 0.2), q(x, y + 0.2)], if first { Color32::WHITE } else { LBLUE }, st(if first { INK } else { BLUE }));
            }
        }
    }
}
