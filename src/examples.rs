//! Example library: projects and drawings that come with the program, and "check results",
//! which measures them with the program's own functions and compares every number with one
//! that was worked out by hand (or published by whoever made the drawing).

use crate::app::{App, Defaults};
use crate::cad::{self, CadDrawing};
use crate::cadqty::{self, Scan};
use crate::convert;
use crate::dxfout::{door_swing, outline, Dxf, V};
use crate::i18n::{is_english, t};
use crate::icons::{self, Icon};
use crate::model::*;
use crate::nwlink::{Kind as Nw, Loaded, NwLink, Scene};
use crate::nwqty::{self, Unit};
use crate::schedule::{self, Sched};
use crate::theme;
use crate::underlay::{Underlay, BUILTIN};
use eframe::egui::{self, pos2, vec2, Align2, Color32, Rect, RichText, Sense, Stroke};
use std::borrow::Cow;
use std::sync::Arc;

// ---------------------------------------------------------------------------
// what there is
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What {
    School,
    Office,
    /// a Navisworks model
    Model(&'static str),
    /// a drawing to link: file name, and the tab of "from the drawing" to open
    Drawing(&'static str, usize),
}

pub struct Example {
    pub what: What,
    title: (&'static str, &'static str),
    badge: (&'static str, &'static str),
    about: (&'static str, &'static str),
    source: (&'static str, &'static str),
}

impl Example {
    pub fn title(&self) -> &'static str {
        t(self.title.0, self.title.1)
    }
}

pub const LIST: [Example; 7] = [
    Example {
        what: What::School,
        title: ("학교 증축 - 기계설비", "School extension - MEP"),
        badge: ("프로젝트", "Project"),
        about: ("벽·덕트·배관·전기·장비가 그려진 3개 층 프로젝트입니다. 단가와 금액, 부품도 들어 있습니다.", "Three levels with walls, ducts, pipes, power and equipment, with unit prices and parts."),
        source: ("직접 만든 예제", "Made for this program"),
    },
    Example {
        what: What::Office,
        title: ("소규모 사무실 공조", "Small office HVAC"),
        badge: ("프로젝트", "Project"),
        about: ("손으로 계산하기 쉬운 크기로 만든 20 × 12 m 사무실입니다. 물량표를 '실증 검증'의 계산식과 견줘 보세요.", "A 20 × 12 m office in sizes that are easy to work out by hand. Compare its BOM with the formulas under Check results."),
        source: ("직접 만든 예제", "Made for this program"),
    },
    Example {
        what: What::Drawing("office-plan.dxf", 0),
        title: ("사무실 1층 평면도", "Office floor plan"),
        badge: ("CAD 도면", "CAD drawing"),
        about: ("벽·문·창·기둥·덕트·조명이 그려진 DXF입니다. '모델로 만들기'를 누르면 3D 모델과 물량표가 됩니다.", "A DXF with walls, doors, windows, columns, ducts and lights. 'Build the model' turns it into 3D and a BOM."),
        source: ("직접 만든 예제", "Made for this program"),
    },
    Example {
        what: What::Drawing("parking-sprinkler.dxf", 0),
        title: ("지하주차장 소화 평면도", "Parking garage sprinklers"),
        badge: ("CAD 도면", "CAD drawing"),
        about: ("스프링클러 헤드 135개와 관경이 적힌 배관이 있는 DXF입니다. 헤드 개수와 관경별 길이를 셉니다.", "A DXF with 135 sprinkler heads and pipes marked with their sizes. Counts the heads and measures each pipe size."),
        source: ("직접 만든 예제", "Made for this program"),
    },
    Example {
        what: What::Drawing("floorprint-three-rooms.dxf", 0),
        title: ("방 3개 평면 (공개 도면)", "Three rooms (published drawing)"),
        badge: ("공개 도면", "Published"),
        about: ("방을 재는 앱이 내보낸 DXF입니다. 벽이 한 줄로 그려져 있고, 만든 사람이 면적과 개수를 함께 공개했습니다.", "A DXF exported by a room measuring app. Its walls are single lines, and its author published the areas and counts."),
        source: ("출처: floorprint-sample-exports (trenox1980), CC0 1.0", "Source: floorprint-sample-exports (trenox1980), CC0 1.0"),
    },
    Example {
        what: What::Drawing("cadcraft-02-ahu-schema-a.dwg", 1),
        title: ("공조기 계통도 (실무 도면)", "Air handling unit schematic"),
        badge: ("실무 도면", "Real sheet"),
        about: ("독일의 건물 자동제어 설계에서 쓰인 A2 DWG입니다 (프로젝트 정보는 지워져 있음). 기호 개수를 세어 물량표에 넣습니다.", "An A2 DWG from a German building automation design, with its project data removed. Counts its symbols for the BOM."),
        source: ("출처: cadcraft-sample-dwgs (ohagmann), CC0 1.0", "Source: cadcraft-sample-dwgs (ohagmann), CC0 1.0"),
    },
    Example {
        what: What::Model("coordination.nwd"),
        title: ("사무동 협의 모델 (건축·설비·전기)", "Office coordination model"),
        badge: ("NWD 모델", "NWD model"),
        about: ("건축·기계설비·전기소방 파일을 하나로 모은 2층 사무동 NWD입니다. 부재를 골라 속성을 보고, 물량을 세어 BOM에 넣어 보세요.", "A two-storey office NWD put together from architecture, mechanical and electrical files. Pick its elements, read their properties and count them for the BOM."),
        source: ("직접 만든 예제 (PlanBOM에서 여는 용도)", "Made for this program, to be opened in PlanBOM"),
    },
];

/// In the window: projects, models, drawings.
const ORDER: [usize; 7] = [0, 1, 6, 2, 3, 4, 5];
const CARDS: [&str; 7] = ["example_0", "example_1", "example_2", "example_3", "example_4", "example_5", "example_6"];

/// The file in the language of the program (names in it differ).
fn local_name(name: &str) -> String {
    match name {
        "office-plan.dxf" | "parking-sprinkler.dxf" if is_english() => name.replace(".dxf", "-en.dxf"),
        "coordination.nwd" if is_english() => "coordination-en.nwd".into(),
        _ => name.into(),
    }
}

/// A drawing or a model that comes with the program.
pub fn builtin(name: &str) -> Option<Cow<'static, [u8]>> {
    Some(match name {
        "coordination.nwd" => Cow::Owned(crate::nwsample::coordination(false)),
        "coordination-en.nwd" => Cow::Owned(crate::nwsample::coordination(true)),
        "office-plan.dxf" => Cow::Owned(office_dxf(false).into_bytes()),
        "office-plan-en.dxf" => Cow::Owned(office_dxf(true).into_bytes()),
        "parking-sprinkler.dxf" => Cow::Owned(parking_dxf(false).into_bytes()),
        "parking-sprinkler-en.dxf" => Cow::Owned(parking_dxf(true).into_bytes()),
        "floorprint-three-rooms.dxf" => Cow::Borrowed(include_bytes!("../examples/floorprint-three-rooms.dxf")),
        "floorprint-two-rooms.dxf" => Cow::Borrowed(include_bytes!("../examples/floorprint-two-rooms.dxf")),
        "cadcraft-02-ahu-schema-a.dwg" => Cow::Borrowed(include_bytes!("../examples/cadcraft-02-ahu-schema-a.dwg")),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// example 1: a small office, easy to work out by hand
// ---------------------------------------------------------------------------

fn one_level(name: &str) -> Project {
    let mut p = Project::blank();
    p.name = name.into();
    p.levels.truncate(1);
    p.make_default_views();
    p
}

/// The view that shows every category.
fn all_view(p: &Project) -> usize {
    p.views.iter().position(|v| v.disc == Discipline::Coord).unwrap_or(0)
}

pub fn office_project() -> Project {
    let mut p = one_level(LIST[1].title());
    let h = 4000.0;
    let l = 0;
    for (i, x) in [0.0, 10_000.0, 20_000.0].into_iter().enumerate() {
        p.add(l, Kind::Grid { a: p2(x, -2400.0), b: p2(x, 14_400.0), label: ["A", "B", "C"][i].into() });
    }
    for (i, y) in [0.0, 6000.0, 12_000.0].into_iter().enumerate() {
        p.add(l, Kind::Grid { a: p2(-2400.0, y), b: p2(22_400.0, y), label: (i + 1).to_string() });
    }
    let wall = |p: &mut Project, a: P2, b: P2, wt: WallType| p.add(l, Kind::Wall { a, b, t: wt.thickness(), h, wt });
    let south = wall(&mut p, p2(0.0, 0.0), p2(20_000.0, 0.0), WallType::Ext300);
    wall(&mut p, p2(20_000.0, 0.0), p2(20_000.0, 12_000.0), WallType::Ext300);
    let north = wall(&mut p, p2(20_000.0, 12_000.0), p2(0.0, 12_000.0), WallType::Ext300);
    let west = wall(&mut p, p2(0.0, 12_000.0), p2(0.0, 0.0), WallType::Ext300);
    let mid = wall(&mut p, p2(0.0, 6000.0), p2(20_000.0, 6000.0), WallType::Int200);
    let part = wall(&mut p, p2(10_000.0, 6000.0), p2(10_000.0, 12_000.0), WallType::Int200);
    p.add(l, Kind::Door { host: west, d: 9000.0, w: 1800.0, h: 2100.0, flip: false });
    for d in [2500.0, 11_500.0] {
        p.add(l, Kind::Door { host: mid, d, w: 900.0, h: 2100.0, flip: false });
    }
    p.add(l, Kind::Door { host: part, d: 1000.0, w: 900.0, h: 2100.0, flip: false });
    for d in [3000.0, 7000.0, 13_000.0, 17_000.0] {
        p.add(l, Kind::Window { host: south, d, w: 2400.0, h: 1800.0, sill: 900.0 });
    }
    for d in [5000.0, 15_000.0] {
        p.add(l, Kind::Window { host: north, d, w: 2400.0, h: 1800.0, sill: 900.0 });
    }
    for (a, b, name, num) in [
        (p2(150.0, 150.0), p2(19_850.0, 5900.0), t("사무실", "Open office"), "101"),
        (p2(150.0, 6100.0), p2(9900.0, 11_850.0), t("회의실", "Meeting room"), "102"),
        (p2(10_100.0, 6100.0), p2(19_850.0, 11_850.0), t("기계실", "Mechanical room"), "103"),
    ] {
        p.add(l, Kind::Room { a, b, name: name.into(), num: num.into() });
    }
    // air: from the unit in the mechanical room
    let duct = |p: &mut Project, a: (f32, f32), b: (f32, f32), w: f32, h: f32, z: f32, sys: DuctSys| {
        p.add(l, Kind::Duct { a: p2(a.0, a.1), b: p2(b.0, b.1), w, h, z, sys });
    };
    let sup = DuctSys::Supply;
    p.add(l, Kind::Equip { p: p2(16_500.0, 10_000.0), w: 5000.0, d: 2000.0, h: 2000.0, rot: 0.0, et: EquipType::Ahu, name: "AHU-1".into() });
    duct(&mut p, (14_000.0, 10_000.0), (12_000.0, 10_000.0), 600.0, 400.0, 2950.0, sup);
    duct(&mut p, (12_000.0, 10_000.0), (12_000.0, 3000.0), 600.0, 400.0, 2950.0, sup);
    duct(&mut p, (12_000.0, 3000.0), (2000.0, 3000.0), 400.0, 300.0, 2950.0, sup);
    duct(&mut p, (12_000.0, 3000.0), (18_000.0, 3000.0), 400.0, 300.0, 2950.0, sup);
    for x in [4000.0, 8000.0, 16_000.0] {
        for y in [1500.0, 4500.0] {
            duct(&mut p, (x, 3000.0), (x, y), 250.0, 200.0, 2950.0, sup);
            p.add(l, Kind::Terminal { p: p2(x, y), size: 600.0, flow: 450.0, z: 2700.0, sys: sup });
        }
    }
    duct(&mut p, (14_000.0, 9000.0), (4000.0, 9000.0), 500.0, 300.0, 3350.0, DuctSys::Return);
    for x in [4000.0, 7000.0] {
        p.add(l, Kind::Terminal { p: p2(x, 9000.0), size: 600.0, flow: 1300.0, z: 2700.0, sys: DuctSys::Return });
    }
    // water and fire protection
    let mut pipe = |a: (f32, f32), b: (f32, f32), dia: f32, sys: PipeSys| {
        p.add(l, Kind::Pipe { a: p2(a.0, a.1), b: p2(b.0, b.1), dia, z: 3200.0, sys });
    };
    pipe((17_000.0, 9000.0), (17_000.0, 6600.0), 50.0, PipeSys::HwSupply);
    pipe((17_000.0, 6600.0), (1000.0, 6600.0), 50.0, PipeSys::HwSupply);
    pipe((17_400.0, 9000.0), (17_400.0, 6300.0), 50.0, PipeSys::HwReturn);
    pipe((17_400.0, 6300.0), (1000.0, 6300.0), 50.0, PipeSys::HwReturn);
    pipe((500.0, 5400.0), (19_500.0, 5400.0), 100.0, PipeSys::Fire);
    for i in 0..7 {
        p.add(l, Kind::Sprinkler { p: p2(1000.0 + 3000.0 * i as f32, 5400.0), z: 2700.0 });
    }
    // power
    p.add(l, Kind::Tray { a: p2(1500.0, 700.0), b: p2(18_500.0, 700.0), w: 300.0, h: 100.0, z: 3600.0, sys: crate::model::TraySys::Power });
    p.add(l, Kind::Panel { p: p2(19_400.0, 700.0), w: 800.0, d: 250.0, h: 1800.0, rot: std::f32::consts::FRAC_PI_2, name: "LP-1".into() });
    for x in [2000.0, 6000.0, 10_000.0, 14_000.0, 18_000.0] {
        for y in [2200.0, 3800.0] {
            p.add(l, Kind::Light { p: p2(x, y), w: 1200.0, d: 300.0, z: 2700.0, rot: 0.0 });
        }
    }
    for x in [2500.0, 7500.0, 12_500.0, 17_500.0] {
        p.add(l, Kind::Light { p: p2(x, 11_200.0), w: 1200.0, d: 300.0, z: 2700.0, rot: 0.0 });
    }
    for (a, b) in [(0.0, 10_000.0), (10_000.0, 20_000.0)] {
        p.add(l, Kind::Dim { a: p2(a, 0.0), b: p2(b, 0.0), off: -1500.0 });
    }
    for (a, b) in [(0.0, 6000.0), (6000.0, 12_000.0)] {
        p.add(l, Kind::Dim { a: p2(20_000.0, a), b: p2(20_000.0, b), off: -1500.0 });
    }
    p.prices = schedule::example_prices_for(&p);
    p.example_prices=p.prices.keys().cloned().collect();
    p
}

// ---------------------------------------------------------------------------
// drawings made for the program
// ---------------------------------------------------------------------------

/// A wall of a drawing: ends, thickness, openings as (distance of the middle from `a`, width).
struct W {
    a: V,
    b: V,
    t: f64,
    holes: Vec<(f64, f64)>,
}

fn unit(a: V, b: V) -> (V, f64) {
    let l = (b[0] - a[0]).hypot(b[1] - a[1]);
    ([(b[0] - a[0]) / l, (b[1] - a[1]) / l], l)
}

/// Rectangle along a line, from `s0` to `s1` mm after `a`.
fn strip(a: V, u: V, s0: f64, s1: f64, w: f64) -> [V; 4] {
    let n = [-u[1] * w * 0.5, u[0] * w * 0.5];
    let at = |s: f64, k: f64| [a[0] + u[0] * s + n[0] * k, a[1] + u[1] * s + n[1] * k];
    [at(s0, 1.0), at(s1, 1.0), at(s1, -1.0), at(s0, -1.0)]
}

/// Draw walls as one clean outline; `long`: how far each end runs past its point.
fn draw_walls(d: &mut Dxf, layer: &str, ws: &[W]) {
    let mut r = vec![];
    for w in ws {
        let (u, l) = unit(w.a, w.b);
        // thick outer walls close their corners, inner ones end inside the wall they meet
        let ext = if w.t >= 300.0 { w.t * 0.5 } else { 0.0 };
        let mut holes = w.holes.clone();
        holes.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut s = -ext;
        for (m, wide) in holes {
            r.push(strip(w.a, u, s, m - wide * 0.5, w.t));
            s = m + wide * 0.5;
        }
        r.push(strip(w.a, u, s, l + ext, w.t));
    }
    for (a, b) in outline(&r, &|_, _| true) {
        d.body.line(layer, a, b);
    }
}

fn grid_lines(d: &mut Dxf, xs: &[f64], ys: &[f64], letters: &[&str]) {
    let (x1, y1) = (xs[xs.len() - 1], ys[ys.len() - 1]);
    for (i, x) in xs.iter().enumerate() {
        d.body.line("A-GRID", [*x, -2600.0], [*x, y1 + 3600.0]);
        d.body.circle("A-GRID", [*x, y1 + 4100.0], 500.0);
        d.body.text("A-GRID", [*x, y1 + 4100.0], 420.0, 0.0, &(i + 1).to_string());
    }
    for (i, y) in ys.iter().enumerate() {
        d.body.line("A-GRID", [-3600.0, *y], [x1 + 2600.0, *y]);
        d.body.circle("A-GRID", [-4100.0, *y], 500.0);
        d.body.text("A-GRID", [-4100.0, *y], 420.0, 0.0, letters[i]);
    }
    // dimension chains
    let dim = |d: &mut Dxf, a: V, b: V, off: V| {
        let l = "A-ANNO-DIMS";
        let (p, q) = ([a[0] + off[0], a[1] + off[1]], [b[0] + off[0], b[1] + off[1]]);
        d.body.line(l, p, q);
        for e in [p, q] {
            d.body.line(l, [e[0] - 90.0, e[1] - 90.0], [e[0] + 90.0, e[1] + 90.0]);
        }
        let m = [(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5];
        let (u, len) = unit(a, b);
        let rot = if u[0].abs() > 0.5 { 0.0 } else { 90.0 };
        let m = if rot == 0.0 { [m[0], m[1] + 200.0] } else { [m[0] - 200.0, m[1]] };
        d.body.text(l, m, 250.0, rot, &fmt_len(len as f32));
    };
    for w in xs.windows(2) {
        dim(d, [w[0], y1], [w[1], y1], [0.0, 2400.0]);
    }
    dim(d, [xs[0], y1], [x1, y1], [0.0, 3100.0]);
    for w in ys.windows(2) {
        dim(d, [0.0, w[0]], [0.0, w[1]], [-2400.0, 0.0]);
    }
    dim(d, [0.0, ys[0]], [0.0, y1], [-3100.0, 0.0]);
}

/// Sheet frame with a title, in real size around the plan.
fn sheet(d: &mut Dxf, lo: V, hi: V, title: &str) {
    let l = "A-ANNO-TTLB";
    d.body.rect(l, lo[0], lo[1], hi[0], hi[1]);
    d.body.rect(l, lo[0] + 500.0, lo[1] + 500.0, hi[0] - 500.0, hi[1] - 500.0);
    let (x, y) = (hi[0] - 500.0, lo[1] + 500.0);
    d.body.rect(l, x - 14_000.0, y, x, y + 2600.0);
    d.body.line(l, [x - 14_000.0, y + 1300.0], [x, y + 1300.0]);
    d.body.text(l, [x - 7000.0, y + 1950.0], 600.0, 0.0, title);
    d.body.text(l, [x - 7000.0, y + 650.0], 400.0, 0.0, "S = 1:100");
}

fn door_block(d: &mut Dxf, w: f64) -> String {
    let name = format!("DOOR_{w:.0}x2100").to_uppercase();
    d.block(&name, |b| door_swing(b, w));
    name
}

fn window_lines(d: &mut Dxf, a: V, b: V, t: f64) {
    let (u, l) = unit(a, b);
    for k in [-0.5, -0.1, 0.1, 0.5] {
        let q = strip(a, u, 0.0, l, t * 2.0 * k);
        d.body.line("A-GLAZ", q[0], q[1]);
    }
}

fn box_block(d: &mut Dxf, name: &str, w: f64, h: f64, cross: bool) {
    d.block(name, |b| {
        b.rect("0", -w * 0.5, -h * 0.5, w * 0.5, h * 0.5);
        if cross {
            b.line("0", [-w * 0.5, -h * 0.5], [w * 0.5, h * 0.5]);
            b.line("0", [-w * 0.5, h * 0.5], [w * 0.5, -h * 0.5]);
        }
    });
}

/// Example 2: a 30 × 14 m office floor with its air ducts, lights and power, in millimetres.
fn office_dxf(en: bool) -> String {
    let mut d = Dxf::new(100.0);
    for (n, c, dash) in [
        ("A-GRID", 1, true),
        ("A-WALL", 7, false),
        ("A-DOOR", 3, false),
        ("A-GLAZ", 4, false),
        ("S-COLS", 8, false),
        ("A-AREA-IDEN", 2, false),
        ("A-FURN", 8, false),
        ("A-ANNO-DIMS", 2, false),
        ("A-ANNO-TTLB", 7, false),
        ("M-DUCT-SUPP", 5, false),
        ("M-DIFF-SUPP", 5, false),
        ("M-EQPM", 3, false),
        ("M-ANNO-TEXT", 7, false),
        ("E-LITE", 40, false),
        ("E-TRAY", 32, false),
        ("E-PANL", 12, false),
    ] {
        d.layer(n, c, dash);
    }
    let xs = [0.0, 6000.0, 12_000.0, 18_000.0, 24_000.0, 30_000.0];
    let ys = [0.0, 6000.0, 8000.0, 14_000.0];
    grid_lines(&mut d, &xs, &ys, &["A", "B", "C", "D"]);
    let rooms = |k: usize| xs[k] + 3000.0;

    // outer walls 300, inner walls 200; a window per room, a door per room to the corridor
    let wins: Vec<(f64, f64)> = (0..5).map(|k| (rooms(k), 3000.0)).collect();
    let doors: Vec<(f64, f64)> = (0..5).map(|k| (xs[k] + 4500.0, 1000.0)).collect();
    let mut ws = vec![
        W { a: [0.0, 0.0], b: [30_000.0, 0.0], t: 300.0, holes: wins.clone() },
        W { a: [30_000.0, 0.0], b: [30_000.0, 14_000.0], t: 300.0, holes: vec![(7000.0, 1200.0)] },
        W { a: [0.0, 14_000.0], b: [30_000.0, 14_000.0], t: 300.0, holes: wins },
        W { a: [0.0, 0.0], b: [0.0, 14_000.0], t: 300.0, holes: vec![(7000.0, 1600.0)] },
        W { a: [0.0, 6000.0], b: [30_000.0, 6000.0], t: 200.0, holes: doors.clone() },
        W { a: [0.0, 8000.0], b: [30_000.0, 8000.0], t: 200.0, holes: doors },
    ];
    for x in &xs[1..5] {
        ws.push(W { a: [*x, 0.0], b: [*x, 6000.0], t: 200.0, holes: vec![] });
        ws.push(W { a: [*x, 8000.0], b: [*x, 14_000.0], t: 200.0, holes: vec![] });
    }
    draw_walls(&mut d, "A-WALL", &ws);
    for k in 0..5 {
        for y in [0.0, 14_000.0] {
            window_lines(&mut d, [rooms(k) - 1500.0, y], [rooms(k) + 1500.0, y], 300.0);
        }
    }
    window_lines(&mut d, [30_000.0, 6400.0], [30_000.0, 7600.0], 300.0);
    let one = door_block(&mut d, 1000.0);
    for x in &xs[..5] {
        d.body.insert("A-DOOR", &one, [x + 4000.0, 5900.0], 0.0, 1.0, -1.0);
        d.body.insert("A-DOOR", &one, [x + 4000.0, 8100.0], 0.0, 1.0, 1.0);
    }
    // the entrance has two leaves
    let two = door_block(&mut d, 1600.0);
    d.body.insert("A-DOOR", &two, [150.0, 6200.0], 90.0, 1.0, -1.0);

    for x in xs {
        for y in [0.0, 14_000.0] {
            d.body.rect("S-COLS", x - 300.0, y - 300.0, x + 300.0, y + 300.0);
        }
    }
    let ko = ["사무실", "사무실", "회의실", "대표실", "탕비실", "공조실", "사무실", "사무실", "자료실", "휴게실"];
    let eng = ["Office", "Office", "Meeting", "Director", "Pantry", "AHU room", "Office", "Office", "Archive", "Lounge"];
    for k in 0..10 {
        let (x, y, n) = (xs[k % 5] + 1500.0, if k < 5 { 1500.0 } else { 12_700.0 }, if k < 5 { 101 + k } else { 201 + k - 5 });
        d.body.text("A-AREA-IDEN", [x, y], 300.0, 0.0, if en { eng[k] } else { ko[k] });
        d.body.text("A-AREA-IDEN", [x, y - 450.0], 250.0, 0.0, &n.to_string());
    }
    d.body.text("A-AREA-IDEN", [3600.0, 7650.0], 250.0, 0.0, if en { "Corridor" } else { "복도" });
    box_block(&mut d, "DESK_1400X700", 1400.0, 700.0, false);
    for k in [0usize, 1, 3, 6, 7] {
        for y in if k < 5 { [3500.0, 4600.0] } else { [9500.0, 10_600.0] } {
            d.body.insert("A-FURN", "DESK_1400X700", [xs[k % 5] + 1000.0, y], 0.0, 1.0, 1.0);
        }
    }

    // air: unit in room 201, main in the corridor, one branch per room
    box_block(&mut d, "AHU_2400X1200", 2400.0, 1200.0, true);
    d.body.insert("M-EQPM", "AHU_2400X1200", [2200.0, 11_400.0], 0.0, 1.0, 1.0);
    d.body.text("M-ANNO-TEXT", [2200.0, 12_300.0], 250.0, 0.0, "AHU-1");
    let u = "M-DUCT-SUPP";
    let (x, y) = ([1.0, 0.0], [0.0, 1.0]);
    let mut r = vec![strip([1500.0, 7000.0], y, 0.0, 3800.0, 600.0), strip([1500.0, 7000.0], x, -300.0, 10_500.0, 600.0), strip([12_000.0, 7000.0], x, 0.0, 15_300.0, 400.0)];
    d.body.text(u, [1500.0, 9600.0], 180.0, 90.0, "600x300");
    d.body.text(u, [6000.0, 7000.0], 180.0, 0.0, "600x300");
    d.body.text(u, [18_000.0, 7000.0], 180.0, 0.0, "400x250");
    d.block("DIFF_SA_600", |b| {
        b.rect("0", -300.0, -300.0, 300.0, 300.0);
        b.rect("0", -165.0, -165.0, 165.0, 165.0);
        for (i, j) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            b.line("0", [i * 300.0, j * 300.0], [i * 165.0, j * 165.0]);
        }
    });
    for k in 0..5 {
        for up in [false, true] {
            if up && k == 0 {
                continue;
            }
            let s = if up { 1.0 } else { -1.0 };
            r.push(strip([rooms(k), 7000.0], [0.0, s], 0.0, 3700.0, 300.0));
            d.body.text(u, [rooms(k), 7000.0 + s * 2300.0], 130.0, 90.0, "300x200");
            d.body.insert("M-DIFF-SUPP", "DIFF_SA_600", [rooms(k), 7000.0 + s * 4000.0], 0.0, 1.0, 1.0);
            d.body.text("M-ANNO-TEXT", [rooms(k), 7000.0 + s * 4000.0 - 480.0], 160.0, 0.0, "450 CMH");
        }
    }
    for (a, b) in outline(&r, &|_, _| true) {
        d.body.line(u, a, b);
    }

    // light and power
    box_block(&mut d, "LIGHT_1200X300", 1200.0, 300.0, true);
    for k in 0..5 {
        for y in [2500.0, 11_500.0] {
            for dx in [-1700.0, 1700.0] {
                if k == 0 && y > 7000.0 && dx < 0.0 {
                    continue;
                }
                d.body.insert("E-LITE", "LIGHT_1200X300", [rooms(k) + dx, y], 0.0, 1.0, 1.0);
            }
        }
    }
    for (a, b) in outline(&[strip([800.0, 6450.0], x, 0.0, 27_200.0, 300.0)], &|_, _| true) {
        d.body.line("E-TRAY", a, b);
    }
    d.body.text("E-TRAY", [12_000.0, 6450.0], 150.0, 0.0, "300x100");
    box_block(&mut d, "PANEL_800X250", 800.0, 250.0, false);
    d.body.insert("E-PANL", "PANEL_800X250", [28_900.0, 6225.0], 0.0, 1.0, 1.0);
    d.body.text("M-ANNO-TEXT", [28_900.0, 6550.0], 200.0, 0.0, "LP-1");

    sheet(&mut d, [-6000.0, -8500.0], [36_000.0, 21_200.0], if en { "Office - floor plan (example)" } else { "사무실 1층 평면도 (예제)" });
    d.finish()
}

/// Largest number of heads a pipe size may feed (closed heads, Korean fire code table).
const HEADS: [(u32, f64); 10] = [(2, 25.0), (3, 32.0), (5, 40.0), (10, 50.0), (30, 65.0), (60, 80.0), (80, 90.0), (100, 100.0), (160, 125.0), (u32::MAX, 150.0)];

fn size_for(heads: u32) -> f64 {
    HEADS.iter().find(|h| heads <= h.0).map_or(150.0, |h| h.1)
}

/// Pipes of the parking example: (a, b, size). Heads every 3 m, 15 lines of 9 on one main.
fn parking_pipes() -> Vec<(V, V, f64)> {
    let mut v: Vec<(V, V, f64)> = vec![];
    // same size, same line: one pipe
    let mut put = |a: V, b: V, s: f64| match v.last_mut() {
        Some(q) if q.2 == s && q.1 == a && ((q.0[0] == b[0]) || (q.0[1] == b[1])) => q.1 = b,
        _ => v.push((a, b, s)),
    };
    let x = |i: usize| 1500.0 + 3000.0 * i as f64;
    let y = |j: usize| 1500.0 + 3000.0 * j as f64;
    let main = 15_000.0;
    let mut at = 500.0;
    for i in 0..15 {
        put([at, main], [x(i), main], size_for(135 - 9 * i as u32));
        at = x(i);
    }
    for i in 0..15 {
        // five heads south of the main, four north of it
        for (first, list) in [(main, vec![4usize, 3, 2, 1, 0]), (main, vec![5, 6, 7, 8])] {
            let mut from = first;
            let n = list.len() as u32;
            for (k, j) in list.into_iter().enumerate() {
                put([x(i), from], [x(i), y(j)], size_for(n - k as u32));
                from = y(j);
            }
        }
    }
    v
}

/// Example 3: a 45 × 27 m parking level with sprinklers, in millimetres.
fn parking_dxf(en: bool) -> String {
    let mut d = Dxf::new(100.0);
    for (n, c, dash) in [
        ("A-GRID", 1, true),
        ("S-WALL", 7, false),
        ("S-COLS", 8, false),
        ("A-DOOR", 3, false),
        ("A-AREA-IDEN", 2, false),
        ("A-PRKG", 9, false),
        ("A-ANNO-TEXT", 7, false),
        ("A-ANNO-DIMS", 2, false),
        ("A-ANNO-TTLB", 7, false),
        ("F-PIPE-SPRN", 1, false),
        ("F-SPRN-HEAD", 6, false),
    ] {
        d.layer(n, c, dash);
    }
    let xs: Vec<f64> = (0..6).map(|i| 9000.0 * i as f64).collect();
    let ys: Vec<f64> = (0..4).map(|i| 9000.0 * i as f64).collect();
    grid_lines(&mut d, &xs, &ys, &["A", "B", "C", "D"]);
    // 400 mm walls, a 6 m ramp opening in the south wall, two doors
    let ws = [
        W { a: [0.0, 0.0], b: [45_000.0, 0.0], t: 400.0, holes: vec![(40_500.0, 6000.0)] },
        W { a: [45_000.0, 0.0], b: [45_000.0, 27_000.0], t: 400.0, holes: vec![(20_000.0, 1000.0)] },
        W { a: [0.0, 27_000.0], b: [45_000.0, 27_000.0], t: 400.0, holes: vec![] },
        W { a: [0.0, 0.0], b: [0.0, 27_000.0], t: 400.0, holes: vec![(7000.0, 1000.0)] },
    ];
    draw_walls(&mut d, "S-WALL", &ws);
    let one = door_block(&mut d, 1000.0);
    d.body.insert("A-DOOR", &one, [44_800.0, 19_500.0], 90.0, 1.0, 1.0);
    d.body.insert("A-DOOR", &one, [200.0, 6500.0], 90.0, 1.0, -1.0);
    for x in &xs {
        for y in &ys {
            d.body.rect("S-COLS", x - 400.0, y - 400.0, x + 400.0, y + 400.0);
        }
    }
    // three rows of parking spaces, without the three in front of the ramp
    box_block(&mut d, "PARK_2600X5200", 2600.0, 5200.0, false);
    for (r, y) in [2900.0, 13_500.0, 24_100.0].into_iter().enumerate() {
        for bay in 0..5 {
            for k in 0..3 {
                if r == 0 && bay == 4 {
                    continue;
                }
                d.body.insert("A-PRKG", "PARK_2600X5200", [xs[bay] + 1900.0 + 2600.0 * k as f64, y], 0.0, 1.0, 1.0);
            }
        }
    }
    d.body.text("A-AREA-IDEN", [18_000.0, 8200.0], 600.0, 0.0, if en { "Parking garage" } else { "지하주차장" });
    d.body.text("A-ANNO-TEXT", [40_500.0, 900.0], 350.0, 0.0, if en { "RAMP" } else { "경사로" });

    let l = "F-PIPE-SPRN";
    for (a, b, s) in parking_pipes() {
        d.body.line(l, a, b);
        let m = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let text = format!("{s:.0}A");
        if a[1] == b[1] {
            d.body.text(l, [m[0], m[1] + 190.0], 200.0, 0.0, &text);
        } else {
            d.body.text(l, [m[0] - 190.0, m[1]], 200.0, 90.0, &text);
        }
    }
    d.block("SP_HEAD", |b| {
        b.circle("0", [0.0, 0.0], 100.0);
        b.line("0", [-100.0, 0.0], [100.0, 0.0]);
        b.line("0", [0.0, -100.0], [0.0, 100.0]);
    });
    for i in 0..15 {
        for j in 0..9 {
            d.body.insert("F-SPRN-HEAD", "SP_HEAD", [1500.0 + 3000.0 * i as f64, 1500.0 + 3000.0 * j as f64], 0.0, 1.0, 1.0);
        }
    }
    sheet(&mut d, [-7000.0, -9000.0], [52_400.0, 33_050.0], if en { "Parking level B1 - sprinklers (example)" } else { "지하1층 주차장 소화 평면도 (예제)" });
    d.finish()
}

// ---------------------------------------------------------------------------
// from a drawing to a project without a window
// ---------------------------------------------------------------------------

fn link(path: String, d: &CadDrawing) -> Underlay {
    Underlay { name: crate::underlay::display_name(&path), path, level: 0, unit_mm: d.unit.mm, offset: [0.0, 0.0], rot_deg: 0.0, visible: true, halftone: true, snap: true, hidden_layers: vec![] }
}

/// Everything the program finds in a drawing, built into a new project the way the window does.
pub fn build_all(d: &CadDrawing, path: &str) -> Project {
    let mut p = one_level("drawing");
    let u = link(path.into(), d);
    let (sc, found) = read(d);
    cadqty::build_model(&mut p, &u, d, &sc, &found, &|_| true, &|it| it.target, &Defaults::default());
    p.underlays.push(u);
    p
}

fn read(d: &CadDrawing) -> (Scan, cad::walls::Found) {
    let sc = cadqty::scan(d, d.unit.mm, &[]);
    let found = convert::find_walls(d, d.unit.mm, &sc.own, &sc.wall_layers, Defaults::default().wall_type.thickness() as f64);
    (sc, found)
}

/// What a project holds, counted straight from its elements.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub wall_m: f64,
    pub doors: usize,
    pub windows: usize,
    pub columns: usize,
    pub rooms: usize,
    pub room_m2: f64,
    pub duct_m: f64,
    pub duct_m2: f64,
    pub pipe_m: f64,
    pub tray_m: f64,
    pub terminals: usize,
    pub sprinklers: usize,
    pub lights: usize,
    pub panels: usize,
    pub equipment: usize,
}

impl Totals {
    pub fn of(p: &Project, level: Option<usize>) -> Totals {
        let mut r = Totals::default();
        for e in p.elements.iter().filter(|e| level.map_or(true, |l| e.level == l)) {
            let len = e.length() as f64 / 1000.0;
            match &e.kind {
                Kind::Wall { .. } => r.wall_m += len,
                Kind::Door { .. } => r.doors += 1,
                Kind::Window { .. } => r.windows += 1,
                Kind::Column { .. } => r.columns += 1,
                Kind::Room { a, b, .. } => {
                    r.rooms += 1;
                    r.room_m2 += (b.x as f64 - a.x as f64).abs() * (b.y as f64 - a.y as f64).abs() / 1.0e6;
                }
                Kind::Duct { w, h, .. } => {
                    r.duct_m += len;
                    r.duct_m2 += len * 2.0 * (*w as f64 + *h as f64) / 1000.0;
                }
                Kind::Pipe { .. } => r.pipe_m += len,
                Kind::Tray { .. } => r.tray_m += len,
                Kind::Terminal { .. } => r.terminals += 1,
                Kind::Sprinkler { .. } => r.sprinklers += 1,
                Kind::Light { .. } => r.lights += 1,
                Kind::Panel { .. } => r.panels += 1,
                Kind::Equip { .. } => r.equipment += 1,
                _ => {}
            }
        }
        r
    }
}

// ---------------------------------------------------------------------------
// measured against worked out by hand
// ---------------------------------------------------------------------------

/// One number of the program next to the one it should be.
#[derive(Clone, Debug)]
pub struct Check {
    pub name: String,
    /// how the expected value was worked out, or who published it
    pub how: String,
    pub want: f64,
    pub got: f64,
    pub unit: &'static str,
    /// allowed difference
    pub tol: f64,
}

impl Check {
    pub fn ok(&self) -> bool {
        (self.got - self.want).abs() <= self.tol + 1e-6
    }
}

pub struct Group {
    pub title: String,
    /// the example it belongs to, to open it
    pub example: Option<usize>,
    pub checks: Vec<Check>,
}

impl Group {
    fn new(title: &str, example: Option<usize>) -> Group {
        Group { title: title.into(), example, checks: vec![] }
    }
    /// A count: no difference allowed.
    fn count(&mut self, name: &str, how: &str, want: usize, got: usize) {
        self.checks.push(Check { name: name.into(), how: how.into(), want: want as f64, got: got as f64, unit: "EA", tol: 0.0 });
    }
    /// A measure: half a percent.
    fn size(&mut self, name: &str, how: &str, want: f64, got: f64, unit: &'static str) {
        self.checks.push(Check { name: name.into(), how: how.into(), want, got, unit, tol: want.abs() * 0.005 });
    }
    pub fn good(&self) -> usize {
        self.checks.iter().filter(|c| c.ok()).count()
    }
}

/// Quantity of the BOM rows with a price key.
fn bom(p: &Project, joins: &Joins, key: &str) -> f64 {
    schedule::build(Sched::Bom, p, joins, None).rows.iter().filter_map(|r| r.price.as_ref()).filter(|q| q.0 == key).map(|q| q.1).fold(0.0, |a, b| a + b)
}

/// A number of the last line of a schedule.
fn total(p: &Project, joins: &Joins, s: Sched, col: usize) -> f64 {
    schedule::build(s, p, joins, None).totals.and_then(|r| r.get(col).and_then(|c| c.replace(',', "").parse().ok())).unwrap_or(f64::NAN)
}

pub(crate) fn drawing(name: &str) -> Option<CadDrawing> {
    cad::load_bytes(&builtin(name)?).ok()
}

/// Outside of the outer walls: (width, depth) in metres.
fn outer(p: &Project) -> (f64, f64) {
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for e in &p.elements {
        if let Kind::Wall { a, b, t, .. } = &e.kind {
            for q in [a, b] {
                for (i, x) in [q.x, q.y].into_iter().enumerate() {
                    lo[i] = lo[i].min((x - t * 0.5) as f64);
                    hi[i] = hi[i].max((x + t * 0.5) as f64);
                }
            }
        }
    }
    ((hi[0] - lo[0]) / 1000.0, (hi[1] - lo[1]) / 1000.0)
}

/// Measure every example with the program's own functions.
pub fn verify() -> Vec<Group> {
    let mut out = vec![];

    // the bill of materials of a project
    let p = office_project();
    let j = compute_joins(&p);
    let q = |k: &str| bom(&p, &j, k);
    let n = |k: &str| q(k).round() as usize;
    let mut g = Group::new(t("소규모 사무실 공조 → 물량표(BOM)", "Small office HVAC → bill of materials"), Some(1));
    g.size(t("외벽 면적", "Exterior walls"), "64 m × 4 m − 1.8×2.1 − 6 × 2.4×1.8", 226.30, q("wall:ext300"), "m²");
    g.size(t("내벽 면적", "Interior walls"), "26 m × 4 m − 3 × 0.9×2.1", 98.33, q("wall:int200"), "m²");
    g.count(t("문 900×2100", "Doors 900×2100"), t("그린 개수", "as drawn"), 3, n("door:900x2100"));
    g.count(t("창 2400×1800", "Windows 2400×1800"), t("그린 개수", "as drawn"), 6, n("window:2400x1800"));
    g.size(t("룸 면적 합계", "Room area, total"), "19.7×5.75 + 2 × 9.75×5.75", 225.40, total(&p, &j, Sched::Rooms, 3), "m²");
    g.size(t("급기 덕트 600x400", "Supply duct 600x400"), "2 × (0.6+0.4) × (2+7) m", 18.0, q("duct:600x400"), "m²");
    g.size(t("급기 덕트 400x300", "Supply duct 400x300"), "2 × (0.4+0.3) × (10+6) m", 22.4, q("duct:400x300"), "m²");
    g.size(t("급기 덕트 250x200", "Supply duct 250x200"), "2 × (0.25+0.2) × 6 × 1.5 m", 8.1, q("duct:250x200"), "m²");
    g.size(t("환기 덕트 500x300", "Return duct 500x300"), "2 × (0.5+0.3) × 10 m", 16.0, q("duct:500x300"), "m²");
    g.size(t("덕트 중량 (아연도)", "Duct weight (steel)"), "(34×0.6 + 30.5×0.5) × 7.85", 279.85, total(&p, &j, Sched::Ducts, 5), "kg");
    g.count(t("덕트 엘보 600x400", "Duct elbow 600x400"), t("꺾인 곳 1", "1 turn"), 1, n("fit:duct:elbow:600x400"));
    g.count(t("덕트 티 600x400", "Duct tee 600x400"), t("좌우로 갈라지는 곳 1", "1 split"), 1, n("fit:duct:tee:600x400"));
    g.count(t("덕트 크로스 400x300", "Duct cross 400x300"), t("가지가 양쪽으로 나가는 곳 3", "3 double branches"), 3, n("fit:duct:cross:400x300"));
    g.count(t("디퓨저 600", "Diffusers 600"), "3 × 2", 6, n("term:supply:600"));
    g.size(t("냉온수 배관 50A", "Hydronic pipe 50A"), "2.4+16.0 + 2.7+16.4 m", 37.5, q("pipe:50"), "m");
    g.size(t("소화 배관 100A", "Fire pipe 100A"), "19.5 − 0.5 m", 19.0, q("pipe:100"), "m");
    g.size(t("배관 중량", "Pipe weight"), "(37.5×3.65×56.85 + 19×4.5×109.8) × 0.02466", 423.39, total(&p, &j, Sched::Pipes, 4), "kg");
    g.count(t("스프링클러 헤드", "Sprinkler heads"), t("3 m 간격 7개", "7 at 3 m"), 7, n("sprinkler"));
    g.size(t("케이블 트레이 300x100", "Cable tray 300x100"), "18.5 − 1.5 m", 17.0, q("tray:300x100"), "m");
    g.count(t("조명 1200×300", "Lights 1200×300"), "5 × 2 + 4", 14, n("light:1200x300"));
    out.push(g);

    // a floor plan becomes a model
    if let Some(d) = drawing("office-plan.dxf") {
        let p = build_all(&d, "office-plan.dxf");
        let j = compute_joins(&p);
        let q = |k: &str| bom(&p, &j, k);
        let s = Totals::of(&p, None);
        let mut g = Group::new(t("사무실 평면도(DXF) → 모델", "Office floor plan (DXF) → model"), Some(2));
        let (w, h) = outer(&p);
        g.size(t("건물 가로 (외벽 바깥)", "Building width (outside)"), "30.0 + 0.3 m", 30.3, w, "m");
        g.size(t("건물 세로 (외벽 바깥)", "Building depth (outside)"), "14.0 + 0.3 m", 14.3, h, "m");
        g.size(t("벽 길이 (중심선)", "Walls (centre lines)"), "2×(30+14) + 2×30 + 8×6 m", 196.0, s.wall_m, "m");
        g.count(t("문 (양여닫이 1 포함)", "Doors (one double)"), "5 × 2 + 1", 11, s.doors);
        g.count(t("창", "Windows"), "5 × 2 + 1", 11, s.windows);
        g.count(t("기둥 600×600", "Columns 600×600"), "6 × 2", 12, q("column:600x600").round() as usize);
        g.count(t("룸", "Rooms"), t("방 10 + 복도 1", "10 rooms + corridor"), 11, s.rooms);
        g.size(t("룸 면적 합계", "Room area, total"), "2 × (2×5.75² + 3×5.8×5.75) + 29.7×1.8", 385.81, s.room_m2, "m²");
        g.size(t("덕트 600x300", "Duct 600x300"), "2 × 0.9 × (3.8+10.5) m", 25.74, q("duct:600x300"), "m²");
        g.size(t("덕트 400x250", "Duct 400x250"), "2 × 0.65 × 15.3 m", 19.89, q("duct:400x250"), "m²");
        g.size(t("덕트 300x200", "Duct 300x200"), "2 × 0.5 × 9 × 3.7 m", 33.3, q("duct:300x200"), "m²");
        g.count(t("디퓨저 600", "Diffusers 600"), "5 + 4", 9, q("term:supply:600").round() as usize);
        g.count(t("조명 1200×300", "Lights 1200×300"), "10 × 2 − 1", 19, q("light:1200x300").round() as usize);
        g.size(t("케이블 트레이 300x100", "Cable tray 300x100"), "28.0 − 0.8 m", 27.2, q("tray:300x100"), "m");
        g.count(t("공조기 · 분전반", "Air handler, panel"), "1 + 1", 2, s.equipment + s.panels);
        // the same drawing taken for inches, put right by one known length
        let mut u = link("x".into(), &d);
        u.unit_mm = 25.4;
        let (a, b) = (u.to_world([0.0, 0.0]), u.to_world([6000.0, 0.0]));
        let k = crate::underlay::usual_factor(6000.0 / a.dist(b) as f64);
        u.rescale(a, k);
        let wide = u.to_world([30_150.0, 0.0]).dist(u.to_world([-150.0, 0.0])) as f64 / 1000.0;
        g.size(t("축척 맞추기 (인치로 잘못 읽은 도면)", "Set scale (drawing taken for inches)"), t("그리드 1-2 = 6 m 입력", "grid 1-2 = 6 m typed"), 30.3, wide, "m");
        out.push(g);
    }

    // sprinklers
    if let Some(d) = drawing("parking-sprinkler.dxf") {
        let p = build_all(&d, "parking-sprinkler.dxf");
        let j = compute_joins(&p);
        let q = |k: &str| bom(&p, &j, k);
        let s = Totals::of(&p, None);
        let (sc, _) = read(&d);
        let mut g = Group::new(t("지하주차장 소화 평면도(DXF) → 모델", "Parking garage sprinklers (DXF) → model"), Some(3));
        g.count(t("스프링클러 헤드", "Sprinkler heads"), "15 × 9", 135, s.sprinklers);
        for (size, how, want) in [
            (25, "15 × (6+6) m", 180.0),
            (32, "15 × (3+3) m", 90.0),
            (40, "15 × (4.5+1.5) m", 90.0),
            (50, "1 × 3 m", 3.0),
            (65, "2 × 3 m", 6.0),
            (80, "3 × 3 m", 9.0),
            (90, "2 × 3 m", 6.0),
            (100, "3 × 3 m", 9.0),
            (125, "1 + 3 × 3 m", 10.0),
        ] {
            g.size(&format!("{} {size}A", t("소화 배관", "Fire pipe")), how, want, q(&format!("pipe:{size}")), "m");
        }
        g.count(t("기둥 800×800", "Columns 800×800"), "6 × 4", 24, q("column:800x800").round() as usize);
        g.size(t("벽 길이 (경사로 제외)", "Walls (without the ramp)"), "2×(45+27) − 6 m", 138.0, s.wall_m, "m");
        g.count(t("문", "Doors"), t("동·서쪽 1개씩", "one east, one west"), 2, s.doors);
        g.size(t("주차장 면적 (벽 안쪽)", "Garage area (inside)"), "44.6 × 26.6 m", 1186.36, s.room_m2, "m²");
        let cars = sc.items.iter().find(|i| i.name == "PARK_2600X5200").map_or(0.0, |i| i.qty);
        g.count(t("주차 구획 (심볼 세기)", "Parking spaces (symbols)"), "3 × 15 − 3", 42, cars.round() as usize);
        out.push(g);
    }

    // drawings by others, with published numbers
    let mut g = Group::new(t("공개 도면(CC0) → 모델", "Published drawings (CC0) → model"), Some(4));
    let said = t("만든 사람이 공개한 값", "published by its author");
    if let Some(d) = drawing("floorprint-three-rooms.dxf") {
        let p = build_all(&d, "a.dxf");
        let s = Totals::of(&p, None);
        let area = |k: usize| {
            let mut v: Vec<f64> = p.elements.iter().filter_map(|e| if let Kind::Room { a, b, .. } = &e.kind { Some((b.x as f64 - a.x as f64) * (b.y as f64 - a.y as f64) / 1.0e6) } else { None }).collect();
            v.sort_by(|a, b| b.total_cmp(a));
            v.get(k).copied().unwrap_or(0.0)
        };
        g.size(t("방 3개: 거실 면적", "Three rooms: living room"), said, 17.28, area(0), "m²");
        g.size(t("방 3개: 주방 면적", "Three rooms: kitchen"), said, 8.32, area(1), "m²");
        g.size(t("방 3개: 복도 면적", "Three rooms: hall"), said, 5.04, area(2), "m²");
        g.count(t("방 3개: 문과 개구부", "Three rooms: doors and openings"), &format!("{said} (2 + 1)"), 3, s.doors);
        g.count(t("방 3개: 창", "Three rooms: windows"), said, 3, s.windows);
    }
    if let Some(d) = drawing("floorprint-two-rooms.dxf") {
        let p = build_all(&d, "b.dxf");
        let s = Totals::of(&p, None);
        g.size(t("방 2개: 바닥 면적", "Two rooms: floor area"), &format!("{said} (12 + 8)"), 20.0, s.room_m2, "m²");
        g.size(t("방 2개: 둘레", "Two rooms: perimeter"), &format!("{said} (14 + 12)"), 26.0, s.wall_m, "m");
    }
    out.push(g);

    // a real sheet: symbols counted by eye
    if let Some(d) = drawing("cadcraft-02-ahu-schema-a.dwg") {
        let (sc, _) = read(&d);
        let mut g = Group::new(t("공조기 계통도(실무 DWG) → 기호 세기", "Air handling unit schematic (real DWG) → symbols"), Some(5));
        let eye = t("출력한 그림에서 눈으로 셈", "counted by eye on the picture");
        for (name, key, want) in AHU_SYMBOLS {
            let got = sc.items.iter().find(|i| i.key == key).map_or(0.0, |i| i.qty);
            g.count(t(name.0, name.1), eye, want, got.round() as usize);
        }
        out.push(g);
    }

    // a coordination model: what the list says, and what comes out as elements of its own
    if let Some(f) = builtin("coordination.nwd").and_then(|b| Loaded::read(&b).ok()).map(Arc::new) {
        out.extend(verify_model(&f));
    }

    // out as DXF and in again
    let p = crate::sample::sample_project();
    let j = compute_joins(&p);
    let dxf = crate::dxfout::plan(&p, &j, 0, "1F", 100.0, &|_| true);
    if let Ok(d) = cad::load_bytes(dxf.text.as_bytes()) {
        let (a, b) = (Totals::of(&p, Some(0)), Totals::of(&build_all(&d, "c.dxf"), None));
        let mut g = Group::new(t("학교 1층 → DXF 내보내기 → 다시 읽기", "School level 1 → DXF export → read back"), Some(0));
        let same = t("원래 모델의 값", "the original model");
        g.size(t("벽 길이", "Walls"), same, a.wall_m, b.wall_m, "m");
        g.count(t("문", "Doors"), same, a.doors, b.doors);
        g.count(t("창", "Windows"), same, a.windows, b.windows);
        g.size(t("룸 면적 합계", "Room area, total"), same, a.room_m2, b.room_m2, "m²");
        g.size(t("덕트 길이", "Ducts"), same, a.duct_m, b.duct_m, "m");
        g.size(t("덕트 표면적", "Duct surface"), same, a.duct_m2, b.duct_m2, "m²");
        g.size(t("배관 길이", "Pipes"), same, a.pipe_m, b.pipe_m, "m");
        g.count(t("디퓨저와 그릴", "Diffusers and grilles"), same, a.terminals, b.terminals);
        g.count(t("조명", "Lights"), same, a.lights, b.lights);
        out.push(g);
    }
    out
}

/// The Navisworks example: quantities as the program lists them for the BOM, and the model
/// built from them, which is measured in the shapes and not in what the file says.
fn verify_model(f: &Arc<Loaded>) -> [Group; 2] {
    let link = NwLink::new("coordination.nwd", "coordination.nwd", f.unit_mm());
    let mut p = crate::nwimport::project_from("model", f, &link, &vec![true; f.info.levels.len()]);
    let s = Scene::build(&link, f, Default::default(), None, 0);
    let rows = nwqty::rows(&s, &p.levels, false, false);
    let q = |k: Nw, spec: &str, u: Unit| rows.iter().filter(|r| r.kind == k && (spec.is_empty() || r.spec == spec)).map(|r| r.sum.get(u)).sum::<f64>() + 0.0;
    let n = |k: Nw| q(k, "", Unit::Ea).round() as usize;
    let walls = |t: &str| rows.iter().filter(|r| r.kind == Nw::Wall && r.item.contains(t)).map(|r| r.sum.area).sum::<f64>() + 0.0;

    let mut g = Group::new(t("사무동 협의 모델(NWD) → 물량", "Office coordination model (NWD) → quantities"), Some(6));
    g.count(t("모은 파일", "Files put together"), t("건축 · 기계설비 · 전기소방", "architecture, mechanical, electrical"), 3, crate::nwimport::files_in(f).len());
    g.count(t("레벨", "Levels"), t("1층 · 2층 · 지붕층", "two storeys and the roof"), 3, f.info.levels.len());
    g.size(t("외벽 면적", "Exterior walls"), "2 × (72×3.8 − 6 × 3.0×1.6) − 1.8×2.1", 485.82, walls("300"), "m²");
    g.size(t("내벽 면적", "Interior walls"), "2 × (66.5×3.8 − 6 × 0.9×2.1)", 482.72, walls("150"), "m²");
    g.size(t("바닥 면적 (수직관 구멍 제외)", "Floors (without the holes for risers)"), "2 × 24.3×12.3 − 1.38", 596.40, q(Nw::Floor, "", Unit::M2), "m²");
    g.size(t("기둥 콘크리트", "Concrete of the columns"), "16 × 0.5×0.5×3.8", 15.2, q(Nw::Column, "", Unit::M3), "m³");
    g.count(t("문", "Doors"), "2 × 6 + 1", 13, n(Nw::Door));
    g.count(t("창", "Windows"), "2 × 6", 12, n(Nw::Window));
    g.size(t("급기 덕트 800×400", "Supply duct 800×400"), "2 × 1.2 × (1.3+1.0+2.8+15.2) m", 48.72, q(Nw::Duct, "800×400", Unit::M2), "m²");
    g.size(t("급기 덕트 600×400", "Supply duct 600×400"), "2 × 1.0 × (5.2+3.6+21.2) m", 60.0, q(Nw::Duct, "600×400", Unit::M2), "m²");
    g.size(t("환기 덕트 500×300", "Return duct 500×300"), "2 × 0.8 × (18+3.9+0.95+18+3.7) m", 71.28, q(Nw::Duct, "500×300", Unit::M2), "m²");
    g.size(t("원형 덕트 Ø250", "Round duct Ø250"), "π × 0.25 × (3×3.3 + 2×2.5 + 3×3.4 + 3×2.6) m", 25.84, q(Nw::Duct, "Ø250", Unit::M2), "m²");
    g.count(t("덕트 피팅", "Duct fittings"), t("엘보 6 + 티 2", "6 elbows, 2 tees"), 8, n(Nw::DuctFitting));
    g.count(t("디퓨저와 그릴", "Diffusers and grilles"), "5 + 6 + 2 × 3", 17, n(Nw::Terminal));
    g.size(t("냉수 배관 Ø50", "Chilled water pipe Ø50"), "2 × (1.5 + 7.2) m", 17.4, q(Nw::Pipe, "Ø50", Unit::M), "m");
    g.size(t("소화 배관 Ø100", "Fire pipe Ø100"), "7.7 + 2 × 23 m", 53.7, q(Nw::Pipe, "Ø100", Unit::M), "m");
    g.size(t("소화·응축수 배관 Ø25", "Fire and drain pipe Ø25"), "2×6×(2.9+4.1) + 24×0.95 + 1.8 m", 108.6, q(Nw::Pipe, "Ø25", Unit::M), "m");
    g.count(t("스프링클러 헤드", "Sprinkler heads"), "2 × 6 × 2", 24, n(Nw::Sprinkler));
    g.size(t("케이블 트레이 300×100", "Cable tray 300×100"), "2 × 21 m", 42.0, q(Nw::Tray, "300×100", Unit::M), "m");
    g.count(t("조명", "Lights"), "2 × (12 + 3)", 30, n(Nw::Light));
    g.count(t("공조기 · 펌프 · 분전반", "Air handler, pumps, panels"), "1 + 2 + 2", 5, n(Nw::Equip) + n(Nw::Panel));

    let made = crate::nwbuild::build(&mut p, &s, &|_| true, &Defaults::default());
    let b = Totals::of(&p, None);
    let mut h = Group::new(t("사무동 협의 모델(NWD) → 편집할 수 있는 모델", "Office coordination model (NWD) → editable model"), Some(6));
    h.size(t("벽 길이", "Walls"), "2 × (72.0 + 66.5) m", 277.0, b.wall_m, "m");
    h.count(t("벽에 끼운 문과 창", "Doors and windows in the walls"), "13 + 12", 25, b.doors + b.windows);
    h.count(t("기둥", "Columns"), "2 × 8", 16, b.columns);
    h.size(t("평면 덕트 (꺾이는 중심까지)", "Level ducts (to the middle of the turns)"), "1.4+3.6+15.6+5.6+21.2 + 18.25+4.15+18 + 32.9 m", 120.7, b.duct_m, "m");
    h.size(t("평면 배관", "Level pipes"), "2×1.5 + 2×23 + 2×42 + 1.8 m", 134.8, b.pipe_m, "m");
    h.size(t("케이블 트레이", "Cable trays"), "2 × 21 m", 42.0, b.tray_m, "m");
    h.count(t("디퓨저와 그릴", "Diffusers and grilles"), "11 + 6", 17, b.terminals);
    let flow: f64 = p.elements.iter().map(|e| if let Kind::Terminal { flow, .. } = &e.kind { *flow as f64 } else { 0.0 }).sum();
    h.size(t("풍량 합계", "Air flow, total"), "11 × 900 + 6 × 1600", 19_500.0, flow, "CMH");
    h.count(t("스프링클러 헤드", "Sprinkler heads"), "2 × 12", 24, b.sprinklers);
    h.count(t("조명", "Lights"), "2 × 15", 30, b.lights);
    h.count(t("공조기 · 펌프 · 분전반", "Air handler, pumps, panels"), "1 + 2 + 2", 5, b.equipment + b.panels);
    // what stands in the project is not counted in the model once more
    let left = Scene::build(&link, f, crate::nwbuild::built(&p, &link.name, f), None, 1);
    let still = nwqty::rows(&left, &p.levels, false, false).iter().filter(|r| r.kind == Nw::Duct).map(|r| r.sum.n).sum::<usize>();
    h.count(t("링크에 남은 수직 덕트", "Risers left in the link"), "2 + 2", 4, still);
    debug_assert!(made.skipped == 0);
    [g, h]
}

/// Symbols of the schematic that are easy to tell apart in its picture.
const AHU_SYMBOLS: [((&str, &str), &str, usize); 6] = [
    (("제어기 (오각형 기호)", "Controllers (five-sided symbol)"), "symbol|OC_VORLAGE_REGLER_LINKS_GA_V1", 4),
    (("바늘 달린 계기", "Dials with a hand"), "symbol|OC_VORLAGE_ANALOGE_LVB_GA_V1", 5),
    (("빛살 달린 표시등", "Lamps with rays"), "symbol|OC_VORLAGE_DIGITALE_LVB_GA_V2", 3),
    (("공기 흐름 화살표 ←", "Air flow arrows ←"), "symbol|OC_VORLAGE_PFEIL_LINKS_RLT_V1", 2),
    (("공기 흐름 화살표 →", "Air flow arrows →"), "symbol|OC_VORLAGE_PFEIL_RECHTS_RLT_V1", 2),
    (("신호선 화살촉", "Arrowheads on signal lines"), "symbol|Pfeilsymbol", 10),
];

pub fn verify_csv(groups: &[Group]) -> String {
    let esc = |s: &str| if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() };
    let mut out = String::from("\u{FEFF}");
    out += &[t("예제", "Example"), t("항목", "Item"), t("기준값 계산·출처", "Worked out / source"), t("기준값", "Expected"), t("측정값", "Measured"), t("단위", "Unit"), t("차이", "Difference"), t("허용", "Allowed"), t("판정", "Result")].join(",");
    out.push('\n');
    for g in groups {
        for c in &g.checks {
            let f = |v: f64| if c.unit == "EA" { format!("{v:.0}") } else { format!("{v:.2}") };
            out += &[g.title.clone(), c.name.clone(), c.how.clone(), f(c.want), f(c.got), c.unit.into(), f(c.got - c.want), f(c.tol), if c.ok() { t("일치", "OK").into() } else { t("다름", "Differs").into() }].iter().map(|s| esc(s)).collect::<Vec<_>>().join(",");
            out.push('\n');
        }
    }
    out
}

// ---------------------------------------------------------------------------
// window
// ---------------------------------------------------------------------------

/// Lines of a small picture, in 0..1 of its longer side.
struct Thumb {
    lines: Vec<([f32; 2], [f32; 2], Color32)>,
    /// size relative to the longer side
    size: [f32; 2],
    /// a picture instead of lines
    look: Option<egui::TextureHandle>,
}

/// Room for a small picture in a card.
const PIC: egui::Vec2 = vec2(120.0, 76.0);

fn model_thumb(ctx: &egui::Context, name: &str) -> Thumb {
    let k = ctx.pixels_per_point().clamp(1.0, 3.0);
    let f = builtin(name).and_then(|b| Loaded::read(&b).ok()).map(Arc::new);
    let look = f.map(|f| ctx.load_texture("example_look", crate::nwview::portrait(&f, (PIC.x * k) as usize, (PIC.y * k) as usize), egui::TextureOptions::LINEAR));
    Thumb { lines: vec![], size: [1.0, 1.0], look }
}

#[derive(Default)]
pub struct ExamplesUi {
    pub open: bool,
    /// 0 = examples, 1 = check results
    pub tab: usize,
    thumbs: Vec<Thumb>,
    pub groups: Vec<Group>,
    /// language the results were made in
    lang: bool,
    pub msg: String,
}

fn thumb_of(lines: Vec<([f64; 2], [f64; 2], Color32)>) -> Thumb {
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for (a, b, _) in &lines {
        for q in [a, b] {
            for i in 0..2 {
                lo[i] = lo[i].min(q[i]);
                hi[i] = hi[i].max(q[i]);
            }
        }
    }
    let s = (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1e-9);
    let mut v: Vec<(f64, ([f64; 2], [f64; 2], Color32))> = lines.into_iter().map(|l| ((l.0[0] - l.1[0]).hypot(l.0[1] - l.1[1]) / s, l)).filter(|l| l.0 > 0.006).collect();
    // the longest lines carry the picture
    v.sort_by(|a, b| b.0.total_cmp(&a.0));
    v.truncate(900);
    let at = |q: [f64; 2]| [((q[0] - lo[0]) / s) as f32, ((hi[1] - q[1]) / s) as f32];
    Thumb { lines: v.into_iter().map(|(_, l)| (at(l.0), at(l.1), l.2)).collect(), size: [((hi[0] - lo[0]) / s) as f32, ((hi[1] - lo[1]) / s) as f32], look: None }
}

fn project_thumb(p: &Project) -> Thumb {
    let ink = Color32::from_rgb(0x50, 0x56, 0x60);
    let mut v = vec![];
    for e in p.elements.iter().filter(|e| e.level == 0) {
        let c = match &e.kind {
            Kind::Wall { .. } => ink,
            Kind::Duct { sys, .. } => sys.line(),
            Kind::Pipe { sys, .. } => sys.color(),
            _ => continue,
        };
        if let Some((a, b)) = e.ends() {
            v.push(([a.x as f64, a.y as f64], [b.x as f64, b.y as f64], c));
        }
    }
    thumb_of(v)
}

fn drawing_thumb(d: &CadDrawing) -> Thumb {
    let mut v = vec![];
    for p in &d.prims {
        let c = Color32::from_rgb((p.color[0] as f32 * 0.62) as u8, (p.color[1] as f32 * 0.62) as u8, (p.color[2] as f32 * 0.62) as u8);
        let n = p.pts.len();
        // curves in a few pieces are enough here
        let step = (n / 10).max(1);
        let mut k = 0;
        while k + 1 < n {
            let e = (k + step).min(n - 1);
            v.push((p.pts[k], p.pts[e], c));
            k = e;
        }
        if p.closed && n > 2 {
            v.push((p.pts[n - 1], p.pts[0], c));
        }
    }
    thumb_of(v)
}

impl App {
    pub fn open_examples(&mut self, tab: usize) {
        self.examples.open = true;
        self.examples.tab = tab;
        self.examples.msg.clear();
        if tab == 1 {
            self.examples_measure(false);
        }
    }

    fn examples_measure(&mut self, again: bool) {
        if again || self.examples.groups.is_empty() || self.examples.lang != is_english() {
            self.examples.groups = verify();
            self.examples.lang = is_english();
            // building a project put its parts into the cache: back to the open project's
            crate::parts::sync(&self.proj.parts);
        }
    }

    /// Open an example instead of the current project.
    pub fn load_example(&mut self, i: usize) {
        let Some(ex) = LIST.get(i) else { return };
        if !self.confirm_discard() {
            return;
        }
        match ex.what {
            What::School => self.replace_project(crate::sample::sample_project(), None),
            What::Office => {
                self.replace_project(office_project(), None);
                self.cur_view = all_view(&self.proj);
            }
            What::Drawing(name, tab) => {
                let name = local_name(name);
                let path = format!("{BUILTIN}{name}");
                let d = match self.cad.drawing(&path) {
                    Ok(d) => d,
                    Err(e) => {
                        self.status = e;
                        return;
                    }
                };
                let mut p = one_level(ex.title());
                let mut u = link(path, &d);
                // a sheet to count on reads better in its own colours
                u.halftone = tab == 0;
                p.underlays.push(u);
                self.replace_project(p, None);
                self.cur_view = all_view(&self.proj);
                self.cad_prepare();
                self.zoom_fit_underlay(0);
                self.open_cad_qty(tab);
            }
            What::Model(name) => {
                if self.open_nwd_example(&local_name(name), ex.title()) {
                    // the status bar says what can be done with it
                    self.examples.open = false;
                    self.start.open = false;
                }
                return;
            }
        }
        self.first_fit = [false, false];
        self.maximized = None;
        self.examples.open = false;
        self.start.open = false;
        self.status = format!("{} {}", t("예제를 열었습니다:", "Example opened:"), ex.title());
    }

    /// Save an example drawing or model as a file of its own.
    fn save_example(&mut self, i: usize) {
        let (name, title, filter): (_, _, crate::platform::Filter) = match LIST.get(i).map(|e| e.what) {
            Some(What::Drawing(name, _)) => (name, t("예제 도면 저장", "Save the example drawing"), ("AutoCAD DWG, DXF", &["dwg", "dxf"])),
            Some(What::Model(name)) => (name, t("예제 NWD 저장", "Save the example NWD"), ("Navisworks NWD", &["nwd"])),
            _ => return,
        };
        let name = local_name(name);
        let Some(data) = builtin(&name) else { return };
        if self.save_file(title, &name, filter, &data).is_some() {
            self.examples.msg = self.status.clone();
        }
    }

    pub fn examples_window(&mut self, ctx: &egui::Context) {
        if !self.examples.open {
            return;
        }
        if self.examples.thumbs.is_empty() {
            self.examples.thumbs = LIST
                .iter()
                .map(|e| match e.what {
                    What::School => project_thumb(&crate::sample::sample_project()),
                    What::Office => project_thumb(&office_project()),
                    What::Drawing(n, _) => self.cad.drawing(&format!("{BUILTIN}{}", local_name(n))).map(|d| drawing_thumb(&d)).unwrap_or(Thumb { lines: vec![], size: [1.0, 1.0], look: None }),
                    What::Model(n) => model_thumb(ctx, &local_name(n)),
                })
                .collect();
            crate::parts::sync(&self.proj.parts);
        }
        if self.examples.tab == 1 {
            self.examples_measure(false);
        }
        enum Act {
            Open(usize),
            Save(usize),
            Again,
            Csv,
        }
        let mut act: Option<Act> = None;
        let mut open = true;
        let mut marks: Vec<(&'static str, Rect)> = vec![];
        let screen = ctx.screen_rect();
        let st = &mut self.examples;
        egui::Window::new(t("예제 자료실 · 실증 검증", "Example library · Check results"))
            .id(egui::Id::new("examples_win"))
            .open(&mut open)
            .default_pos([360.0, 130.0])
            .default_width(780.0)
            .default_height((screen.height() - 220.0).clamp(320.0, 660.0))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let a = ui.selectable_label(st.tab == 0, RichText::new(t("예제 자료", "Examples")).strong());
                    let b = ui.selectable_label(st.tab == 1, RichText::new(t("실증 검증", "Check results")).strong());
                    marks.push(("examples_tab0", a.rect));
                    marks.push(("examples_tab1", b.rect));
                    if a.clicked() {
                        st.tab = 0;
                    }
                    if b.clicked() {
                        st.tab = 1;
                    }
                });
                ui.separator();
                if st.tab == 0 {
                    ui.label(RichText::new(t("눌러서 바로 열어 보세요. 지금 프로젝트는 닫히며, 저장하지 않은 내용이 있으면 먼저 묻습니다.", "Click one to open it. The current project closes; you are asked first if it has unsaved changes.")).color(theme::TEXT_DIM));
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().id_salt("examples_list").auto_shrink([false, false]).max_height((ui.available_height() - 24.0).max(200.0)).show(ui, |ui| {
                        for (i, ex) in ORDER.iter().map(|i| (*i, &LIST[*i])) {
                            let (card, r) = ui.allocate_exact_size(vec2(ui.available_width() - 4.0, 92.0), Sense::click());
                            marks.push((CARDS[i], card));
                            let p = ui.painter().clone();
                            let hot = r.hovered();
                            p.rect(card, 4.0, if hot { theme::BTN_HOVER } else { Color32::WHITE }, Stroke::new(1.0, if hot { theme::BTN_HOVER_STROKE } else { Color32::from_rgb(0xD4, 0xDA, 0xE2) }), egui::StrokeKind::Inside);
                            let pic = Rect::from_min_size(card.min + vec2(8.0, 8.0), PIC);
                            p.rect_filled(pic, 3.0, Color32::from_rgb(0xF4, 0xF6, 0xF9));
                            if let Some(tex) = st.thumbs.get(i).and_then(|t| t.look.as_ref()) {
                                p.image(tex.id(), pic, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                            } else if let Some(th) = st.thumbs.get(i) {
                                let k =((pic.width() - 10.0) / th.size[0].max(0.01)).min((pic.height() - 10.0) / th.size[1].max(0.01));
                                let o = pic.center() - vec2(th.size[0], th.size[1]) * k * 0.5;
                                for (a, b, c) in &th.lines {
                                    p.line_segment([pos2(o.x + a[0] * k, o.y + a[1] * k), pos2(o.x + b[0] * k, o.y + b[1] * k)], Stroke::new(0.8, *c));
                                }
                            }
                            let x = pic.right() + 14.0;
                            let tr = p.text(pos2(x, card.top() + 9.0), Align2::LEFT_TOP, ex.title(), theme::bold_font(14.0), theme::TEXT);
                            let badge = p.layout_no_wrap(t(ex.badge.0, ex.badge.1).to_string(), theme::font(10.5), Color32::from_rgb(0x1E, 0x4E, 0x8C));
                            let br = Rect::from_min_size(pos2(tr.right() + 10.0, tr.center().y - 8.0), badge.size() + vec2(12.0, 3.0));
                            p.rect_filled(br, 7.0, Color32::from_rgb(0xDC, 0xE8, 0xF8));
                            p.galley(br.min + vec2(6.0, 1.5), badge, Color32::WHITE);
                            let wide = card.right() - x - 124.0;
                            let g = p.layout(t(ex.about.0, ex.about.1).to_string(), theme::font(12.0), theme::TEXT, wide);
                            p.galley(pos2(x, card.top() + 31.0), g, theme::TEXT);
                            p.text(pos2(x, card.bottom() - 7.0), Align2::LEFT_BOTTOM, t(ex.source.0, ex.source.1), theme::font(10.5), theme::TEXT_DIM);
                            // the buttons on the right
                            let b = Rect::from_min_size(pos2(card.right() - 104.0, card.top() + 14.0), vec2(92.0, 30.0));
                            p.rect_filled(b, 4.0, if hot { Color32::from_rgb(0x2A, 0x74, 0xC8) } else { theme::FILE_TAB });
                            icons::draw(&p, Rect::from_center_size(pos2(b.left() + 20.0, b.center().y), vec2(16.0, 16.0)), if matches!(ex.what, What::Drawing(..)) { Icon::CadModel } else { Icon::Open }, true);
                            p.text(pos2(b.left() + 36.0, b.center().y), Align2::LEFT_CENTER, t("열기", "Open"), theme::bold_font(13.0), Color32::WHITE);
                            let mut saved = false;
                            let save = match ex.what {
                                What::Drawing(..) => Some((t("⬇ 도면 저장", "⬇ Save file"), t("이 도면 파일을 따로 저장합니다 (다른 CAD에서 열어 보기)", "Save this drawing as a file, to open it in another CAD program"))),
                                What::Model(_) => Some((
                                    t("⬇ NWD 저장", "⬇ Save file"),
                                    t("파일로 저장해 '삽입 > NWD 가져오기'를 시험해 볼 수 있습니다. PlanBOM용으로 만든 파일이라 Navisworks에서는 열리지 않을 수 있습니다.", "Save it as a file to try 'Insert > Import NWD'. It was made for PlanBOM; Navisworks itself may not open it."),
                                )),
                                _ => None,
                            };
                            if let Some((label, hint)) = save {
                                let sr = Rect::from_min_size(pos2(b.left(), b.bottom() + 8.0), vec2(b.width(), 22.0));
                                let s = ui.interact(sr, egui::Id::new(("example_save", i)), Sense::click());
                                p.text(sr.center(), Align2::CENTER_CENTER, label, theme::font(11.5), if s.hovered() { theme::FILE_TAB } else { theme::TEXT_DIM });
                                if s.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(hint).clicked() {
                                    act = Some(Act::Save(i));
                                    saved = true;
                                }
                            }
                            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !saved {
                                act = Some(Act::Open(i));
                            }
                            ui.add_space(3.0);
                        }
                    });
                } else {
                    let (good, all) = st.groups.iter().fold((0, 0), |a, g| (a.0 + g.good(), a.1 + g.checks.len()));
                    ui.horizontal(|ui| {
                        let ok = good == all;
                        let col = if ok { Color32::from_rgb(0x1E, 0x7A, 0x3A) } else { Color32::from_rgb(0xB0, 0x20, 0x20) };
                        let s = if is_english() { format!("{} {good} of {all} values match", if ok { "✔" } else { "✖" }) } else { format!("{} {all}개 항목 중 {good}개 일치", if ok { "✔" } else { "✖" }) };
                        ui.label(RichText::new(s).font(theme::bold_font(16.0)).color(col));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(format!("⬇ {}", t("CSV 저장", "Save CSV"))).clicked() {
                                act = Some(Act::Csv);
                            }
                            let r = ui.button(t("다시 재기", "Measure again"));
                            marks.push(("examples_again", r.rect));
                            if r.clicked() {
                                act = Some(Act::Again);
                            }
                        });
                    });
                    ui.label(
                        RichText::new(t(
                            "방금 이 컴퓨터에서 예제를 읽고 잰 값입니다. 기준값은 손으로 계산했거나 도면을 만든 사람이 공개한 값이며, 개수는 똑같아야 하고 길이·면적은 0.5%까지 허용합니다.",
                            "The examples were read and measured on this computer just now. Expected values were worked out by hand or published by the drawing's author. Counts must be equal; lengths and areas may differ by 0.5%.",
                        ))
                        .color(theme::TEXT_DIM),
                    );
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().id_salt("examples_checks").auto_shrink([false, false]).max_height((ui.available_height() - 24.0).max(200.0)).show(ui, |ui| {
                        for (k, g) in st.groups.iter().enumerate() {
                            let ok = g.good() == g.checks.len();
                            let head = RichText::new(format!("{} {}  ({}/{})", if ok { "✔" } else { "✖" }, g.title, g.good(), g.checks.len())).strong().color(if ok { theme::TEXT } else { Color32::from_rgb(0xB0, 0x20, 0x20) });
                            egui::CollapsingHeader::new(head).id_salt(("checks", k)).default_open(true).show(ui, |ui| {
                                egui::Grid::new(("checks_grid", k)).num_columns(6).striped(true).spacing([14.0, 3.0]).show(ui, |ui| {
                                    for h in [t("항목", "Item"), t("기준값 계산 · 출처", "Worked out / source"), t("기준값", "Expected"), t("측정값", "Measured"), t("차이", "Difference"), ""] {
                                        ui.label(RichText::new(h).strong().color(Color32::from_rgb(0x1E, 0x3E, 0x70)));
                                    }
                                    ui.end_row();
                                    for c in &g.checks {
                                        let f = |v: f64| if c.unit == "EA" { format!("{v:.0} EA") } else { format!("{v:.2} {}", c.unit) };
                                        ui.label(&c.name);
                                        ui.label(RichText::new(&c.how).color(theme::TEXT_DIM));
                                        ui.label(f(c.want));
                                        ui.label(RichText::new(f(c.got)).strong());
                                        let d = c.got - c.want;
                                        ui.label(RichText::new(if d.abs() < 0.005 { "0".into() } else { format!("{:+.2}%", d / c.want.abs().max(1e-9) * 100.0) }).color(theme::TEXT_DIM));
                                        ui.label(RichText::new(if c.ok() { t("일치", "OK") } else { t("다름", "Differs") }).strong().color(if c.ok() { Color32::from_rgb(0x1E, 0x7A, 0x3A) } else { Color32::from_rgb(0xB0, 0x20, 0x20) }));
                                        ui.end_row();
                                    }
                                });
                                if let Some(i) = g.example {
                                    if ui.link(format!("{} {}", t("이 예제 열기:", "Open this example:"), LIST[i].title())).clicked() {
                                        act = Some(Act::Open(i));
                                    }
                                }
                            });
                        }
                        ui.add_space(6.0);
                        ui.label(RichText::new(t("개발 중 시험 기록 (이 창에서 다시 재지 않습니다)", "Tests made during development (not repeated in this window)")).strong());
                        ui.label(RichText::new(t(RECORD.0, RECORD.1)).color(theme::TEXT_DIM));
                    });
                }
                if !st.msg.is_empty() {
                    ui.label(RichText::new(&st.msg).color(Color32::from_rgb(0x1E, 0x7A, 0x3A)));
                }
            });
        for (k, r) in marks {
            self.marks.insert(k, r);
        }
        if !open {
            self.examples.open = false;
        }
        match act {
            None => {}
            Some(Act::Open(i)) => self.load_example(i),
            Some(Act::Save(i)) => self.save_example(i),
            Some(Act::Again) => {
                self.examples_measure(true);
                self.examples.msg = t("다시 쟀습니다.", "Measured again.").into();
            }
            Some(Act::Csv) => {
                let csv = verify_csv(&self.examples.groups);
                if self.save_file(t("검증 결과를 CSV로 저장", "Save the results as CSV"), t("실증 검증.csv", "Check results.csv"), ("CSV", &["csv"]), csv.as_bytes()).is_some() {
                    self.examples.msg = self.status.clone();
                }
            }
        }
    }
}

/// What was tested while the program was made, on drawings that do not come with it.
const RECORD: (&str, &str) = (
    "• 공개 주택 평면도 663장(DXF)에서 벽·문·창을 자동으로 찾아 설계 데이터와 비교: 단위와 건물 크기는 663장 모두 일치, 벽 길이 99.9%, 문 5,584개 중 5,566개, 창과 유리문 8,269개 중 8,268개를 찾았고, 636장은 벽·문·창이 모두 맞았습니다. 벽으로 둘러싸인 방은 4,615개 중 4,612개의 크기가 4 cm 이내로 맞았습니다. 미닫이 유리문은 창으로 셉니다.\n• 독일 건물 자동제어 실무 도면 15장(DWG, A2)에서 기호를 셌고, 그중 한 장을 눈으로 세어 견줬습니다.\n• AutoCAD R13~2018 형식의 DWG·DXF 표본과 국립문화유산연구원의 경주 황복사지 삼층석탑 도면 15장(공공누리 제1유형)을 빠진 객체 없이 읽었습니다. R12 DWG는 지원하지 않습니다(DXF로 저장하면 됩니다).\n• 내보낸 학교 1층 DXF를 다른 사람이 만든 읽기 도구(dxf-parser)로 열어 문·창·기둥·기구 개수가 같은 것을 확인했습니다.\n• 인터넷에 공개된 Navisworks 파일 24개(Revit·AutoCAD 등에서 나온 NWD·NWC·NWF)로 시험했습니다. 모델이 든 18개는 다른 사람이 만든 읽기 도구(NwcIO)와 부재·삼각형 수와 크기가 모두 같았고, 오래된 형식 2개와 NWF 3개, Navisworks 파일이 아닌 1개는 읽지 않고 까닭을 알려 줍니다. 단위가 적혀 있지 않은 1개는 크기로 단위를 짐작하고 확인을 부탁합니다.\n• NWD 예제를 측량 좌표로 옮기고(동쪽 203 km·북쪽 551 km·위로 31.5 m) 3 km 밖에 표지 하나를 둔 파일도 새 프로젝트로 가져와 보았습니다. 레벨은 Revit 높이(0·4·8 m)에 맞게 놓이고, 평면과 3D 모두 건물이 화면에 크게 보입니다.\n• 비공개 플랜트 모델 1개(NWD 162 MB, 플랜트 설계 프로그램과 철골 IFC를 모은 파일 4개, 부재 약 34만 개)를 데스크톱(약 3초)과 웹에서 열어 보았습니다. 같은 자리에 두 번 든 부재 6,520개는 한 번만 세고, 선뿐인 철골 표식 약 9만 3천 개와 점검·통행 공간 상자 250여 개는 물량에서 뺍니다. 피트와 미터로 만든 파일들이 같은 자리에 맞게 놓인 것도 확인했습니다.",
    "• Walls, doors and windows found in 663 published house plans (DXF) compared with their design data: units and building size right in all 663, wall length 99.9%, 5,566 of 5,584 doors, 8,268 of 8,269 windows and glass doors; in 636 plans all walls, doors and windows were right. Of 4,615 rooms with walls all around, 4,612 had the right size within 4 cm. Sliding glass doors count as windows.\n• Symbols counted in 15 real German building automation sheets (DWG, A2); one of them was also counted by eye.\n• DWG and DXF samples from R13 to 2018 and 15 survey drawings of a stone pagoda (Korean National Research Institute of Cultural Heritage, KOGL type 1) were read without missing objects. R12 DWG is not supported (save it as DXF).\n• The exported DXF of the school's level 1 was opened with a reader made by others (dxf-parser): the same numbers of doors, windows, columns and fixtures.\n• 24 Navisworks files published on the internet (NWD, NWC and NWF from Revit, AutoCAD and others) were read. For the 18 that hold a model, elements, triangles and sizes were all the same as with a reader made by others (NwcIO); 2 files of an old format, 3 NWF files and 1 file that is no Navisworks file are refused with the reason. For 1 file without a unit the unit is guessed from its size, and the person is asked to check it.\n• The NWD example moved into survey coordinates (203 km east, 551 km north, 31.5 m up), with a marker 3 km away, was imported as a new project too: its levels come out at the heights Revit gives them (0, 4 and 8 m), and the building fills the plan and the 3D view.\n• A private plant model (NWD, 162 MB, four files from a plant design program and steel IFC, about 340,000 elements) was opened on the desktop (about 3 s) and on the web. 6,520 elements that are in it twice at the same place are counted once; some 93,000 steel marks that are only lines and about 250 boxes of access spaces are left out of the quantities. Its files made in feet and in metres lie where they should.",
);

#[cfg(test)]
mod tests {
    use super::*;

    /// scoring-17: the built-in drawings with no run record: the garage's 6 m vehicle
    /// entrance (a gap between walls on one line) is information, not an open room.
    #[test]
    fn example_drawings_have_no_architecture_faults() {
        for name in ["office-plan.dxf", "parking-sprinkler.dxf"] {
            let p = build_all(&drawing(name).unwrap(), name);
            let card = crate::bimcheck::evaluate_bim_gates(&p, &crate::bimcheck::BimCheckConfig::default());
            let arch: Vec<String> = card.defects.iter().filter(|d| d.check == "ARCH_GEOM" && d.severity != crate::bimcheck::DefectSeverity::Info).map(|d| format!("{} {}", d.code, d.message)).collect();
            assert!(arch.is_empty(), "{name}: {arch:?}");
            assert_eq!(card.checks.iter().find(|c| c.code == "ARCH_GEOM").unwrap().ratio, 1.0, "{name}");
            if name.starts_with("parking") {
                let d = card.defects.iter().find(|d| d.code == "ARCH_DOORWAY").expect("doorway");
                assert!(d.message.contains("6000 mm"), "{}", d.message);
            }
        }
    }

    #[test]
    fn every_example_measures_right() {
        let mut bad = 0;
        for g in verify() {
            eprintln!("{} {}/{}", g.title, g.good(), g.checks.len());
            for c in &g.checks {
                eprintln!("   {} {:<42} want {:>9.2} got {:>9.2} {}  ({})", if c.ok() { "ok " } else { "BAD" }, c.name, c.want, c.got, c.unit, c.how);
                bad += !c.ok() as usize;
            }
        }
        assert_eq!(bad, 0, "{bad} values differ");
    }

    #[test]
    fn building_twice_adds_nothing() {
        for name in ["office-plan.dxf", "parking-sprinkler.dxf", "floorprint-three-rooms.dxf"] {
            let d = drawing(name).unwrap();
            let mut p = build_all(&d, name);
            let n = p.elements.len();
            let (sc, found) = read(&d);
            let u = p.underlays[0].clone();
            let b = cadqty::build_model(&mut p, &u, &d, &sc, &found, &|_| true, &|it| it.target, &Defaults::default());
            assert_eq!(p.elements.len(), n, "{name}: {:?}", b.made);
            assert!(b.skipped > 0);
        }
    }

    #[test]
    fn the_model_counts_the_same_in_both_languages() {
        let sums = |name: &str| {
            let f = Arc::new(Loaded::read(&builtin(name).unwrap()).unwrap());
            let link = NwLink::new(name, name, f.unit_mm());
            let p = crate::nwimport::project_from("x", &f, &link, &vec![true; f.info.levels.len()]);
            let s = Scene::build(&link, &f, Default::default(), None, 0);
            let mut v: Vec<(Nw, usize, i64, i64, i64)> = nwqty::rows(&s, &p.levels, true, false).iter().map(|r| (r.kind, r.sum.n, (r.sum.len * 1e3).round() as i64, (r.sum.area * 1e3).round() as i64, (r.sum.vol * 1e3).round() as i64)).collect();
            v.sort();
            (v, p.levels.len())
        };
        let (ko, en) = (sums("coordination.nwd"), sums("coordination-en.nwd"));
        assert_eq!(ko, en);
        assert_eq!(ko.1, 3);
        assert!(ko.0.len() > 30, "{}", ko.0.len());
    }

    #[test]
    fn both_languages_read_the_same() {
        for (a, b) in [("office-plan.dxf", "office-plan-en.dxf"), ("parking-sprinkler.dxf", "parking-sprinkler-en.dxf")] {
            let t = |n: &str| Totals::of(&build_all(&drawing(n).unwrap(), n), None);
            assert_eq!(t(a), t(b));
        }
    }
}
