//! Building model: levels, views and elements (walls, doors, ducts, pipes, ...).
//! All lengths are millimetres. Plan coordinates: x to the east, y to the north.

use crate::i18n::t;
use eframe::egui::Color32;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::ops::{Add, Mul, Neg, Sub};

// ---------------------------------------------------------------------------
// 2D point
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct P2 {
    pub x: f32,
    pub y: f32,
}

pub const fn p2(x: f32, y: f32) -> P2 {
    P2 { x, y }
}

impl P2 {
    pub fn len(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }
    pub fn dot(self, o: P2) -> f32 {
        self.x * o.x + self.y * o.y
    }
    pub fn cross(self, o: P2) -> f32 {
        self.x * o.y - self.y * o.x
    }
    pub fn norm(self) -> P2 {
        let l = self.len();
        if l > 1e-6 {
            p2(self.x / l, self.y / l)
        } else {
            p2(1.0, 0.0)
        }
    }
    /// Rotated 90° counter-clockwise.
    pub fn perp(self) -> P2 {
        p2(-self.y, self.x)
    }
    pub fn dist(self, o: P2) -> f32 {
        (self - o).len()
    }
    pub fn lerp(self, o: P2, k: f32) -> P2 {
        self + (o - self) * k
    }
    pub fn rotate_about(self, c: P2, ang: f32) -> P2 {
        let (s, co) = ang.sin_cos();
        let d = self - c;
        c + p2(d.x * co - d.y * s, d.x * s + d.y * co)
    }
    pub fn mirror_x(self, cx: f32) -> P2 {
        p2(2.0 * cx - self.x, self.y)
    }
}

impl Add for P2 {
    type Output = P2;
    fn add(self, o: P2) -> P2 {
        p2(self.x + o.x, self.y + o.y)
    }
}
impl Sub for P2 {
    type Output = P2;
    fn sub(self, o: P2) -> P2 {
        p2(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f32> for P2 {
    type Output = P2;
    fn mul(self, k: f32) -> P2 {
        p2(self.x * k, self.y * k)
    }
}
impl Neg for P2 {
    type Output = P2;
    fn neg(self) -> P2 {
        p2(-self.x, -self.y)
    }
}

/// Closest point on segment a-b to p, and its parameter (0..1).
pub fn seg_closest(p: P2, a: P2, b: P2) -> (P2, f32) {
    let ab = b - a;
    let l2 = ab.dot(ab);
    if l2 < 1e-6 {
        return (a, 0.0);
    }
    let k = ((p - a).dot(ab) / l2).clamp(0.0, 1.0);
    (a + ab * k, k)
}

pub fn seg_dist(p: P2, a: P2, b: P2) -> f32 {
    p.dist(seg_closest(p, a, b).0)
}

pub fn point_in_poly(p: P2, poly: &[P2]) -> bool {
    let mut inside = false;
    let n = poly.len();
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
            if p.x < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

/// Intersection point of two segments, if they cross.
pub fn seg_intersect(a: P2, b: P2, c: P2, d: P2) -> Option<P2> {
    let r = b - a;
    let s = d - c;
    let den = r.cross(s);
    if den.abs() < 1e-6 {
        return None;
    }
    let tt = (c - a).cross(s) / den;
    let u = (c - a).cross(r) / den;
    if (0.0..=1.0).contains(&tt) && (0.0..=1.0).contains(&u) {
        Some(a + r * tt)
    } else {
        None
    }
}

/// Corners of a rectangle of width `w` around the segment a-b, extended by ea/eb at the ends.
pub fn band(a: P2, b: P2, w: f32, ea: f32, eb: f32) -> [P2; 4] {
    let d = (b - a).norm();
    let n = d.perp() * (w * 0.5);
    let a2 = a - d * ea;
    let b2 = b + d * eb;
    [a2 + n, b2 + n, b2 - n, a2 - n]
}

/// Corners of a rotated rectangle (w along local x, d along local y).
pub fn rect_corners(c: P2, w: f32, d: f32, rot: f32) -> [P2; 4] {
    let (s, co) = rot.sin_cos();
    let ux = p2(co, s) * (w * 0.5);
    let uy = p2(-s, co) * (d * 0.5);
    [c - ux - uy, c + ux - uy, c + ux + uy, c - ux + uy]
}

// ---------------------------------------------------------------------------
// Categories and types
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Cat {
    Wall,
    Door,
    Window,
    Column,
    Room,
    Grid,
    Duct,
    Pipe,
    Tray,
    Terminal,
    Equip,
    Sprinkler,
    Light,
    Panel,
    Dim,
    Text,
}

impl Cat {
    pub const ALL: [Cat; 16] = [
        Cat::Wall,
        Cat::Door,
        Cat::Window,
        Cat::Column,
        Cat::Room,
        Cat::Grid,
        Cat::Duct,
        Cat::Pipe,
        Cat::Tray,
        Cat::Terminal,
        Cat::Equip,
        Cat::Sprinkler,
        Cat::Light,
        Cat::Panel,
        Cat::Dim,
        Cat::Text,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Cat::Wall => t("벽", "Walls"),
            Cat::Door => t("문", "Doors"),
            Cat::Window => t("창", "Windows"),
            Cat::Column => t("기둥", "Columns"),
            Cat::Room => t("룸", "Rooms"),
            Cat::Grid => t("그리드", "Grids"),
            Cat::Duct => t("덕트", "Ducts"),
            Cat::Pipe => t("배관", "Pipes"),
            Cat::Tray => t("케이블 트레이", "Cable Trays"),
            Cat::Terminal => t("공기 터미널", "Air Terminals"),
            Cat::Equip => t("기계 장비", "Mechanical Equipment"),
            Cat::Sprinkler => t("스프링클러", "Sprinklers"),
            Cat::Light => t("조명기구", "Lighting Fixtures"),
            Cat::Panel => t("전기 장비", "Electrical Equipment"),
            Cat::Dim => t("치수", "Dimensions"),
            Cat::Text => t("텍스트 주석", "Text Notes"),
        }
    }

    pub fn is_arch(self) -> bool {
        matches!(self, Cat::Wall | Cat::Door | Cat::Window | Cat::Column | Cat::Room)
    }

    /// Linear elements that join to each other at their ends.
    pub fn is_linear_mep(self) -> bool {
        matches!(self, Cat::Duct | Cat::Pipe | Cat::Tray)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum DuctSys {
    Supply,
    Return,
    Exhaust,
}

impl DuctSys {
    pub const ALL: [DuctSys; 3] = [DuctSys::Supply, DuctSys::Return, DuctSys::Exhaust];
    pub fn name(self) -> &'static str {
        match self {
            DuctSys::Supply => t("공급 공기", "Supply Air"),
            DuctSys::Return => t("환기 공기", "Return Air"),
            DuctSys::Exhaust => t("배기 공기", "Exhaust Air"),
        }
    }
    pub fn line(self) -> Color32 {
        match self {
            DuctSys::Supply => Color32::from_rgb(0x2F, 0x2F, 0xC8),
            DuctSys::Return => Color32::from_rgb(0xC4, 0x1E, 0xC4),
            DuctSys::Exhaust => Color32::from_rgb(0x1E, 0x8C, 0x3C),
        }
    }
    pub fn fill(self) -> Color32 {
        match self {
            DuctSys::Supply => Color32::from_rgb(0x7C, 0x7C, 0xD4),
            DuctSys::Return => Color32::from_rgb(0xE6, 0x8C, 0xE6),
            DuctSys::Exhaust => Color32::from_rgb(0x96, 0xD6, 0xA6),
        }
    }
    /// Base colour for the shaded 3D view.
    pub fn solid(self) -> Color32 {
        match self {
            DuctSys::Supply => Color32::from_rgb(0x58, 0x58, 0xE8),
            DuctSys::Return => Color32::from_rgb(0xD8, 0x5A, 0xD8),
            DuctSys::Exhaust => Color32::from_rgb(0x4C, 0xB4, 0x64),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PipeSys {
    HwSupply,
    HwReturn,
    ColdWater,
    HotWater,
    Sanitary,
    Fire,
}

impl PipeSys {
    pub const ALL: [PipeSys; 6] = [
        PipeSys::HwSupply,
        PipeSys::HwReturn,
        PipeSys::ColdWater,
        PipeSys::HotWater,
        PipeSys::Sanitary,
        PipeSys::Fire,
    ];
    pub fn name(self) -> &'static str {
        match self {
            PipeSys::HwSupply => t("냉온수 공급", "Hydronic Supply"),
            PipeSys::HwReturn => t("냉온수 환수", "Hydronic Return"),
            PipeSys::ColdWater => t("급수", "Domestic Cold Water"),
            PipeSys::HotWater => t("급탕", "Domestic Hot Water"),
            PipeSys::Sanitary => t("오수", "Sanitary"),
            PipeSys::Fire => t("소화", "Fire Protection"),
        }
    }
    pub fn color(self) -> Color32 {
        match self {
            PipeSys::HwSupply => Color32::from_rgb(0xD0, 0x24, 0x8C),
            PipeSys::HwReturn => Color32::from_rgb(0x1C, 0x7C, 0xD6),
            PipeSys::ColdWater => Color32::from_rgb(0x00, 0x9C, 0x6A),
            PipeSys::HotWater => Color32::from_rgb(0xE0, 0x6C, 0x00),
            PipeSys::Sanitary => Color32::from_rgb(0x84, 0x58, 0x2A),
            PipeSys::Fire => Color32::from_rgb(0xD0, 0x10, 0x10),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum WallType {
    Ext300,
    Int200,
    Part100,
    Parapet,
}

impl WallType {
    pub const ALL: [WallType; 4] = [WallType::Ext300, WallType::Int200, WallType::Part100, WallType::Parapet];
    pub fn name(self) -> &'static str {
        match self {
            WallType::Ext300 => t("외벽 - 콘크리트 300mm", "Exterior - Concrete 300mm"),
            WallType::Int200 => t("내벽 - 블록 200mm", "Interior - Block 200mm"),
            WallType::Part100 => t("칸막이 - 경량 100mm", "Partition - Stud 100mm"),
            WallType::Parapet => t("파라펫 - 200mm", "Parapet - 200mm"),
        }
    }
    pub fn thickness(self) -> f32 {
        match self {
            WallType::Ext300 => 300.0,
            WallType::Int200 => 200.0,
            WallType::Part100 => 100.0,
            WallType::Parapet => 200.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EquipType {
    Ahu,
    Fcu,
    Fan,
    Pump,
    Chiller,
    /// A part designed in the part modeller (`Project::parts`, by id).
    Custom(u64),
}

impl EquipType {
    pub const ALL: [EquipType; 5] = [EquipType::Ahu, EquipType::Fcu, EquipType::Fan, EquipType::Pump, EquipType::Chiller];
    pub fn name(self) -> &'static str {
        match self {
            EquipType::Ahu => t("공조기 (AHU)", "Air Handling Unit"),
            EquipType::Fcu => t("팬코일 유닛 (FCU)", "Fan Coil Unit"),
            EquipType::Fan => t("송풍기", "Fan"),
            EquipType::Pump => t("펌프", "Pump"),
            EquipType::Chiller => t("냉동기", "Chiller"),
            EquipType::Custom(_) => t("사용자 부품", "Custom part"),
        }
    }
    /// Display name: the part's own name for modelled parts.
    pub fn label(self) -> String {
        match self {
            EquipType::Custom(id) => crate::parts::part_name(id).unwrap_or_else(|| self.name().to_string()),
            _ => self.name().to_string(),
        }
    }
    pub fn is_custom(self) -> bool {
        matches!(self, EquipType::Custom(_))
    }
    pub fn prefix(self) -> &'static str {
        match self {
            EquipType::Ahu => "AHU",
            EquipType::Fcu => "FCU",
            EquipType::Fan => "EF",
            EquipType::Pump => "P",
            EquipType::Chiller => "CH",
            EquipType::Custom(_) => "PT",
        }
    }
    /// Default size (w, d, h).
    pub fn size(self) -> (f32, f32, f32) {
        match self {
            EquipType::Ahu => (5000.0, 2000.0, 2000.0),
            EquipType::Fcu => (1200.0, 600.0, 300.0),
            EquipType::Fan => (900.0, 900.0, 900.0),
            EquipType::Pump => (800.0, 500.0, 600.0),
            EquipType::Chiller => (3200.0, 1600.0, 2000.0),
            EquipType::Custom(id) => crate::parts::natural_size(id).unwrap_or((1000.0, 1000.0, 1000.0)),
        }
    }
    /// Height above level of the bottom of the unit.
    pub fn base(self) -> f32 {
        match self {
            EquipType::Fcu => 2800.0,
            _ => 0.0,
        }
    }
}

// ---------------------------------------------------------------------------
// Elements
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Kind {
    Wall { a: P2, b: P2, t: f32, h: f32, wt: WallType },
    Door { host: u64, d: f32, w: f32, h: f32, flip: bool },
    Window { host: u64, d: f32, w: f32, h: f32, sill: f32 },
    Column { p: P2, w: f32, d: f32, h: f32 },
    Room { a: P2, b: P2, name: String, num: String },
    Grid { a: P2, b: P2, label: String },
    Duct { a: P2, b: P2, w: f32, h: f32, z: f32, sys: DuctSys },
    Pipe { a: P2, b: P2, dia: f32, z: f32, sys: PipeSys },
    Tray { a: P2, b: P2, w: f32, h: f32, z: f32 },
    Terminal { p: P2, size: f32, flow: f32, z: f32, sys: DuctSys },
    Equip { p: P2, w: f32, d: f32, h: f32, rot: f32, et: EquipType, name: String },
    Sprinkler { p: P2, z: f32 },
    Light { p: P2, w: f32, d: f32, z: f32, rot: f32 },
    Panel { p: P2, w: f32, d: f32, h: f32, rot: f32, name: String },
    Dim { a: P2, b: P2, off: f32 },
    Text { p: P2, s: String, size: f32 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Element {
    pub id: u64,
    pub level: usize,
    pub kind: Kind,
    #[serde(default)]
    pub mark: String,
    #[serde(default)]
    pub note: String,
}

impl Element {
    pub fn cat(&self) -> Cat {
        match &self.kind {
            Kind::Wall { .. } => Cat::Wall,
            Kind::Door { .. } => Cat::Door,
            Kind::Window { .. } => Cat::Window,
            Kind::Column { .. } => Cat::Column,
            Kind::Room { .. } => Cat::Room,
            Kind::Grid { .. } => Cat::Grid,
            Kind::Duct { .. } => Cat::Duct,
            Kind::Pipe { .. } => Cat::Pipe,
            Kind::Tray { .. } => Cat::Tray,
            Kind::Terminal { .. } => Cat::Terminal,
            Kind::Equip { .. } => Cat::Equip,
            Kind::Sprinkler { .. } => Cat::Sprinkler,
            Kind::Light { .. } => Cat::Light,
            Kind::Panel { .. } => Cat::Panel,
            Kind::Dim { .. } => Cat::Dim,
            Kind::Text { .. } => Cat::Text,
        }
    }

    /// End points of line-like elements.
    pub fn ends(&self) -> Option<(P2, P2)> {
        match &self.kind {
            Kind::Wall { a, b, .. }
            | Kind::Grid { a, b, .. }
            | Kind::Duct { a, b, .. }
            | Kind::Pipe { a, b, .. }
            | Kind::Tray { a, b, .. }
            | Kind::Dim { a, b, .. } => Some((*a, *b)),
            _ => None,
        }
    }

    pub fn set_ends(&mut self, na: P2, nb: P2) {
        match &mut self.kind {
            Kind::Wall { a, b, .. }
            | Kind::Grid { a, b, .. }
            | Kind::Duct { a, b, .. }
            | Kind::Pipe { a, b, .. }
            | Kind::Tray { a, b, .. }
            | Kind::Dim { a, b, .. } => {
                *a = na;
                *b = nb;
            }
            _ => {}
        }
    }

    /// Width across a line-like element (wall thickness, duct width, pipe diameter).
    pub fn width(&self) -> f32 {
        match &self.kind {
            Kind::Wall { t, .. } => *t,
            Kind::Duct { w, .. } => *w,
            Kind::Pipe { dia, .. } => *dia,
            Kind::Tray { w, .. } => *w,
            _ => 0.0,
        }
    }

    pub fn length(&self) -> f32 {
        self.ends().map(|(a, b)| a.dist(b)).unwrap_or(0.0)
    }

    /// Insertion point for point-like elements.
    pub fn point(&self) -> Option<P2> {
        match &self.kind {
            Kind::Column { p, .. }
            | Kind::Terminal { p, .. }
            | Kind::Equip { p, .. }
            | Kind::Sprinkler { p, .. }
            | Kind::Light { p, .. }
            | Kind::Panel { p, .. }
            | Kind::Text { p, .. } => Some(*p),
            _ => None,
        }
    }

    /// Move the element (hosted doors/windows move with their wall instead).
    pub fn translate(&mut self, dv: P2) {
        match &mut self.kind {
            Kind::Wall { a, b, .. }
            | Kind::Grid { a, b, .. }
            | Kind::Duct { a, b, .. }
            | Kind::Pipe { a, b, .. }
            | Kind::Tray { a, b, .. }
            | Kind::Dim { a, b, .. }
            | Kind::Room { a, b, .. } => {
                *a = *a + dv;
                *b = *b + dv;
            }
            Kind::Column { p, .. }
            | Kind::Terminal { p, .. }
            | Kind::Equip { p, .. }
            | Kind::Sprinkler { p, .. }
            | Kind::Light { p, .. }
            | Kind::Panel { p, .. }
            | Kind::Text { p, .. } => *p = *p + dv,
            Kind::Door { .. } | Kind::Window { .. } => {}
        }
    }

    /// Rotate about a centre by `ang` radians.
    pub fn rotate(&mut self, c: P2, ang: f32) {
        match &mut self.kind {
            Kind::Wall { a, b, .. }
            | Kind::Grid { a, b, .. }
            | Kind::Duct { a, b, .. }
            | Kind::Pipe { a, b, .. }
            | Kind::Tray { a, b, .. }
            | Kind::Dim { a, b, .. } => {
                *a = a.rotate_about(c, ang);
                *b = b.rotate_about(c, ang);
            }
            Kind::Room { a, b, .. } => {
                let p1 = a.rotate_about(c, ang);
                let p2_ = b.rotate_about(c, ang);
                *a = p2(p1.x.min(p2_.x), p1.y.min(p2_.y));
                *b = p2(p1.x.max(p2_.x), p1.y.max(p2_.y));
            }
            Kind::Equip { p, rot, .. } | Kind::Light { p, rot, .. } | Kind::Panel { p, rot, .. } => {
                *p = p.rotate_about(c, ang);
                *rot += ang;
            }
            Kind::Column { p, w, d, .. } => {
                *p = p.rotate_about(c, ang);
                std::mem::swap(w, d);
            }
            Kind::Terminal { p, .. } | Kind::Sprinkler { p, .. } | Kind::Text { p, .. } => {
                *p = p.rotate_about(c, ang);
            }
            Kind::Door { .. } | Kind::Window { .. } => {}
        }
    }

    /// Mirror about the vertical line x = cx.
    pub fn mirror(&mut self, cx: f32) {
        match &mut self.kind {
            Kind::Wall { a, b, .. }
            | Kind::Grid { a, b, .. }
            | Kind::Duct { a, b, .. }
            | Kind::Pipe { a, b, .. }
            | Kind::Tray { a, b, .. }
            | Kind::Dim { a, b, .. } => {
                *a = a.mirror_x(cx);
                *b = b.mirror_x(cx);
            }
            Kind::Room { a, b, .. } => {
                let x1 = 2.0 * cx - a.x;
                let x2 = 2.0 * cx - b.x;
                a.x = x1.min(x2);
                b.x = x1.max(x2);
            }
            Kind::Equip { p, rot, .. } | Kind::Light { p, rot, .. } | Kind::Panel { p, rot, .. } => {
                *p = p.mirror_x(cx);
                *rot = std::f32::consts::PI - *rot;
            }
            Kind::Column { p, .. } | Kind::Terminal { p, .. } | Kind::Sprinkler { p, .. } | Kind::Text { p, .. } => {
                *p = p.mirror_x(cx);
            }
            Kind::Door { flip, .. } => *flip = !*flip,
            Kind::Window { .. } => {}
        }
    }

    /// Short type name, e.g. "400x300".
    pub fn type_name(&self) -> String {
        match &self.kind {
            Kind::Wall { wt, .. } => wt.name().to_string(),
            Kind::Door { w, h, .. } => format!("{} {:.0} x {:.0}", if door_leaves(*w) == 2 { t("양여닫이", "Double-Flush") } else { t("외여닫이", "Single-Flush") }, w, h),
            Kind::Window { w, h, .. } => format!("{} {:.0} x {:.0}", t("고정창", "Fixed"), w, h),
            Kind::Column { w, d, .. } => format!("{:.0} x {:.0}", w, d),
            Kind::Room { name, .. } => name.clone(),
            Kind::Grid { .. } => t("6.5mm 버블", "6.5mm Bubble").to_string(),
            Kind::Duct { w, h, .. } => format!("{:.0}x{:.0}", w, h),
            Kind::Pipe { dia, .. } => format!("Ø{:.0}", dia),
            Kind::Tray { w, h, .. } => format!("{:.0}x{:.0}", w, h),
            Kind::Terminal { size, sys, .. } => {
                if *sys == DuctSys::Supply {
                    format!("{} {:.0}x{:.0}", t("4방향 디퓨저", "4-Way Diffuser"), size, size)
                } else {
                    format!("{} {:.0}x{:.0}", t("리턴 그릴", "Return Grille"), size, size)
                }
            }
            Kind::Equip { et, .. } => et.label(),
            Kind::Sprinkler { .. } => t("펜던트형 K80", "Pendent K80").to_string(),
            Kind::Light { w, d, .. } => format!("{} {:.0}x{:.0}", t("LED 매입등", "LED Troffer"), w, d),
            Kind::Panel { .. } => t("분전반", "Panelboard").to_string(),
            Kind::Dim { .. } => t("선형 - 2.5mm", "Linear - 2.5mm").to_string(),
            Kind::Text { size, .. } => format!("{:.1}mm", size),
        }
    }

    /// Family name, e.g. "Rectangular Duct".
    pub fn family_name(&self) -> &'static str {
        match &self.kind {
            Kind::Wall { .. } => t("기본 벽", "Basic Wall"),
            Kind::Door { .. } => t("문", "Door"),
            Kind::Window { .. } => t("창", "Window"),
            Kind::Column { .. } => t("직사각형 기둥", "Rectangular Column"),
            Kind::Room { .. } => t("룸", "Room"),
            Kind::Grid { .. } => t("그리드", "Grid"),
            Kind::Duct { .. } => t("사각 덕트", "Rectangular Duct"),
            Kind::Pipe { .. } => t("배관 유형 - 강관", "Pipe Types - Steel"),
            Kind::Tray { .. } => t("사다리형 케이블 트레이", "Ladder Cable Tray"),
            Kind::Terminal { .. } => t("공기 터미널", "Air Terminal"),
            Kind::Equip { et: EquipType::Custom(_), .. } => t("모델링 부품", "Modelled Part"),
            Kind::Equip { .. } => t("기계 장비", "Mechanical Equipment"),
            Kind::Sprinkler { .. } => t("스프링클러 헤드", "Sprinkler Head"),
            Kind::Light { .. } => t("조명기구", "Lighting Fixture"),
            Kind::Panel { .. } => t("전기 장비", "Electrical Equipment"),
            Kind::Dim { .. } => t("평행 치수", "Aligned Dimension"),
            Kind::Text { .. } => t("텍스트", "Text"),
        }
    }

    /// Text shown on hover and in lists: "Ducts : Rectangular Duct : 400x300".
    pub fn describe(&self) -> String {
        let extra = match &self.kind {
            Kind::Duct { sys, .. } | Kind::Terminal { sys, .. } => format!(" ({})", sys.name()),
            Kind::Pipe { sys, .. } => format!(" ({})", sys.name()),
            Kind::Equip { name, .. } | Kind::Panel { name, .. } => format!(" [{}]", name),
            Kind::Room { num, .. } => format!(" {}", num),
            Kind::Grid { label, .. } => format!(" {}", label),
            _ => String::new(),
        };
        format!("{} : {} : {}{}", self.cat().name(), self.family_name(), self.type_name(), extra)
    }
}

// ---------------------------------------------------------------------------
// Levels and views
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Level {
    pub name: String,
    pub elev: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Discipline {
    Mech,
    Plumb,
    Elec,
    Arch,
    Coord,
}

impl Discipline {
    pub const ALL: [Discipline; 5] = [Discipline::Mech, Discipline::Plumb, Discipline::Elec, Discipline::Arch, Discipline::Coord];
    pub fn name(self) -> &'static str {
        match self {
            Discipline::Mech => t("기계", "Mechanical"),
            Discipline::Plumb => t("배관", "Plumbing"),
            Discipline::Elec => t("전기", "Electrical"),
            Discipline::Arch => t("건축", "Architectural"),
            Discipline::Coord => t("조정", "Coordination"),
        }
    }
    /// Default (hidden, halftone) categories for a view of this discipline.
    pub fn defaults(self, ceiling: bool) -> (Vec<Cat>, Vec<Cat>) {
        let arch = vec![Cat::Wall, Cat::Door, Cat::Window, Cat::Column, Cat::Room];
        let mut hidden: Vec<Cat> = match self {
            Discipline::Mech => vec![Cat::Tray, Cat::Light, Cat::Panel],
            Discipline::Plumb => vec![Cat::Duct, Cat::Terminal, Cat::Tray, Cat::Light, Cat::Panel],
            Discipline::Elec => vec![Cat::Duct, Cat::Pipe, Cat::Terminal, Cat::Sprinkler],
            Discipline::Arch => vec![Cat::Duct, Cat::Pipe, Cat::Tray, Cat::Terminal, Cat::Equip, Cat::Sprinkler, Cat::Light, Cat::Panel],
            Discipline::Coord => vec![],
        };
        if ceiling {
            for c in [Cat::Duct, Cat::Pipe, Cat::Tray, Cat::Equip, Cat::Panel, Cat::Door] {
                if !hidden.contains(&c) {
                    hidden.push(c);
                }
            }
            hidden.retain(|c| !matches!(c, Cat::Light | Cat::Terminal | Cat::Sprinkler));
        }
        let halftone = match self {
            Discipline::Arch => vec![],
            _ => arch,
        };
        (hidden, halftone)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Detail {
    Coarse,
    Medium,
    Fine,
}

impl Detail {
    pub const ALL: [Detail; 3] = [Detail::Coarse, Detail::Medium, Detail::Fine];
    pub fn name(self) -> &'static str {
        match self {
            Detail::Coarse => t("낮음", "Coarse"),
            Detail::Medium => t("보통", "Medium"),
            Detail::Fine => t("높음", "Fine"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ViewDef {
    pub name: String,
    pub level: usize,
    pub disc: Discipline,
    pub ceiling: bool,
    pub scale: u32,
    pub detail: Detail,
    pub hidden: Vec<Cat>,
    pub halftone: Vec<Cat>,
    #[serde(default = "yes")]
    pub crop_visible: bool,
    #[serde(default)]
    pub sub: String,
}

fn yes() -> bool {
    true
}

impl ViewDef {
    pub fn new(name: &str, level: usize, disc: Discipline, ceiling: bool, sub: &str) -> Self {
        let (hidden, halftone) = disc.defaults(ceiling);
        ViewDef {
            name: name.to_string(),
            level,
            disc,
            ceiling,
            scale: 100,
            detail: if disc == Discipline::Arch { Detail::Medium } else { Detail::Fine },
            hidden,
            halftone,
            crop_visible: true,
            sub: sub.to_string(),
        }
    }
    pub fn shows(&self, c: Cat) -> bool {
        !self.hidden.contains(&c)
    }
    pub fn is_halftone(&self, c: Cat) -> bool {
        self.halftone.contains(&c)
    }
}

// ---------------------------------------------------------------------------
// Project
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub levels: Vec<Level>,
    pub views: Vec<ViewDef>,
    pub elements: Vec<Element>,
    pub next_id: u64,
    /// CAD drawings (DWG/DXF) linked under the plans
    #[serde(default)]
    pub underlays: Vec<crate::underlay::Underlay>,
    /// Unit prices (KRW) by price key, see `schedule::price_key`
    #[serde(default)]
    pub prices: std::collections::BTreeMap<String, f64>,
    /// Parametric parts made in the part modeller
    #[serde(default)]
    pub parts: Vec<crate::parts::PartDef>,
    /// Bill of materials draft (AI or built-in rules), kept with the project
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bom_draft: Option<crate::aibom::BomDraft>,
    /// Quantities counted in linked drawings, listed in the BOM
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cad_qty: Vec<crate::cadqty::CadQty>,
    /// Navisworks models (NWD/NWC) linked into the 3D view and the plans
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nwlinks: Vec<crate::nwlink::NwLink>,
}

impl Project {
    pub fn blank() -> Self {
        let mut p = Project {
            name: t("새 프로젝트", "New Project").to_string(),
            levels: vec![
                Level { name: t("1층", "Level 1").into(), elev: 0.0, height: 4000.0 },
                Level { name: t("2층", "Level 2").into(), elev: 4000.0, height: 4000.0 },
            ],
            views: vec![],
            elements: vec![],
            next_id: 1,
            underlays: vec![],
            prices: Default::default(),
            parts: vec![],
            bom_draft: None,
            cad_qty: vec![],
            nwlinks: vec![],
        };
        p.make_default_views();
        p
    }

    pub fn make_default_views(&mut self) {
        self.views.clear();
        for (i, l) in self.levels.clone().iter().enumerate() {
            self.views.push(ViewDef::new(&format!("{} - HVAC", l.name), i, Discipline::Mech, false, "HVAC"));
        }
        for (i, l) in self.levels.clone().iter().enumerate() {
            self.views.push(ViewDef::new(&format!("{} - {}", l.name, t("천장", "Ceiling")), i, Discipline::Mech, true, "HVAC"));
        }
        for (i, l) in self.levels.clone().iter().enumerate() {
            self.views.push(ViewDef::new(&format!("{} - {}", l.name, t("배관", "Plumbing")), i, Discipline::Plumb, false, t("배관", "Plumbing")));
        }
        for (i, l) in self.levels.clone().iter().enumerate() {
            self.views.push(ViewDef::new(&format!("{} - {}", l.name, t("전력", "Power")), i, Discipline::Elec, false, t("전력", "Power")));
        }
        for (i, l) in self.levels.clone().iter().enumerate() {
            self.views.push(ViewDef::new(&l.name.to_string(), i, Discipline::Arch, false, ""));
        }
        for (i, l) in self.levels.clone().iter().enumerate() {
            self.views.push(ViewDef::new(&format!("{} - {}", l.name, t("조정", "Coordination")), i, Discipline::Coord, false, ""));
        }
    }

    pub fn new_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn add(&mut self, level: usize, kind: Kind) -> u64 {
        let id = self.new_id();
        self.elements.push(Element { id, level, kind, mark: String::new(), note: String::new() });
        id
    }

    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.elements.iter().position(|e| e.id == id)
    }

    pub fn get(&self, id: u64) -> Option<&Element> {
        self.elements.iter().find(|e| e.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Element> {
        self.elements.iter_mut().find(|e| e.id == id)
    }

    /// Centre, direction and thickness of a hosted opening.
    pub fn host_frame(&self, host: u64, d: f32) -> Option<(P2, P2, f32, f32)> {
        let w = self.get(host)?;
        if let Kind::Wall { a, b, t, h, .. } = &w.kind {
            let dir = (*b - *a).norm();
            Some((*a + dir * d, dir, *t, *h))
        } else {
            None
        }
    }

    /// Remove elements, plus doors/windows hosted by removed walls.
    pub fn remove(&mut self, ids: &BTreeSet<u64>) {
        let mut all = ids.clone();
        for e in &self.elements {
            if let Kind::Door { host, .. } | Kind::Window { host, .. } = &e.kind {
                if ids.contains(host) {
                    all.insert(e.id);
                }
            }
        }
        self.elements.retain(|e| !all.contains(&e.id));
    }

    /// Bounding box of everything on a level (or all levels).
    pub fn bounds(&self, level: Option<usize>) -> Option<(P2, P2)> {
        let mut lo = p2(f32::MAX, f32::MAX);
        let mut hi = p2(f32::MIN, f32::MIN);
        let mut any = false;
        for e in &self.elements {
            if let Some(l) = level {
                if e.level != l && e.cat() != Cat::Grid {
                    continue;
                }
            }
            for p in self.elem_points(e) {
                lo = p2(lo.x.min(p.x), lo.y.min(p.y));
                hi = p2(hi.x.max(p.x), hi.y.max(p.y));
                any = true;
            }
        }
        if any {
            Some((lo, hi))
        } else {
            None
        }
    }

    /// Characteristic points of an element (used for bounds and box selection).
    pub fn elem_points(&self, e: &Element) -> Vec<P2> {
        match &e.kind {
            Kind::Wall { a, b, t, .. } => band(*a, *b, *t, 0.0, 0.0).to_vec(),
            Kind::Duct { a, b, w, .. } | Kind::Tray { a, b, w, .. } => band(*a, *b, *w, 0.0, 0.0).to_vec(),
            Kind::Pipe { a, b, .. } | Kind::Grid { a, b, .. } | Kind::Dim { a, b, .. } => vec![*a, *b],
            Kind::Room { a, b, .. } => vec![*a, *b],
            Kind::Column { p, w, d, .. } => rect_corners(*p, *w, *d, 0.0).to_vec(),
            Kind::Terminal { p, size, .. } => rect_corners(*p, *size, *size, 0.0).to_vec(),
            Kind::Equip { p, w, d, rot, .. } | Kind::Panel { p, w, d, rot, .. } | Kind::Light { p, w, d, rot, .. } => {
                rect_corners(*p, *w, *d, *rot).to_vec()
            }
            Kind::Sprinkler { p, .. } => vec![*p + p2(-100.0, -100.0), *p + p2(100.0, 100.0)],
            Kind::Text { p, s, size } => {
                let w = s.chars().count() as f32 * size * 70.0;
                vec![*p, *p + p2(w, size * 100.0)]
            }
            Kind::Door { host, d, w, .. } | Kind::Window { host, d, w, .. } => {
                if let Some((c, dir, th, _)) = self.host_frame(*host, *d) {
                    band(c - dir * (w * 0.5), c + dir * (w * 0.5), th, 0.0, 0.0).to_vec()
                } else {
                    vec![]
                }
            }
        }
    }

    pub fn level_name(&self, l: usize) -> String {
        self.levels.get(l).map(|l| l.name.clone()).unwrap_or_else(|| "?".into())
    }
}

// ---------------------------------------------------------------------------
// Joins and fittings (derived data)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FitKind {
    Elbow,
    Tee,
    Cross,
    Transition,
}

impl FitKind {
    pub fn name(self) -> &'static str {
        match self {
            FitKind::Elbow => t("엘보", "Elbow"),
            FitKind::Tee => t("티", "Tee"),
            FitKind::Cross => t("크로스", "Cross"),
            FitKind::Transition => t("레듀서", "Transition"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Fitting {
    pub p: P2,
    pub level: usize,
    pub cat: Cat,
    pub kind: FitKind,
    pub size: String,
    pub sys: String,
    pub ids: Vec<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct Joins {
    /// How far to extend each end of a line element so corners close.
    pub ext: HashMap<u64, (f32, f32)>,
    pub fittings: Vec<Fitting>,
    /// Ends of ducts/pipes that connect to nothing (open ends).
    pub open_ends: Vec<(u64, P2)>,
}

const JOIN_TOL: f32 = 2.0;

fn size_label(e: &Element) -> String {
    match &e.kind {
        Kind::Duct { w, h, .. } => format!("{:.0}x{:.0}", w, h),
        Kind::Pipe { dia, .. } => format!("Ø{:.0}", dia),
        Kind::Tray { w, h, .. } => format!("{:.0}x{:.0}", w, h),
        _ => String::new(),
    }
}

fn sys_label(e: &Element) -> String {
    match &e.kind {
        Kind::Duct { sys, .. } => sys.name().to_string(),
        Kind::Pipe { sys, .. } => sys.name().to_string(),
        Kind::Tray { .. } => t("전기", "Electrical").to_string(),
        _ => String::new(),
    }
}

/// Boxes in the cells of grids, to find the ones near a place without looking at all of
/// them. A box goes in the finest grid where it lies over few cells; each next grid has
/// cells 8 times as large.
pub(crate) struct BoxGrid {
    n: usize,
    min: P2,
    levels: Vec<GridLevel>,
    /// Boxes without a sensible place (not finite): near every place
    always: Vec<u32>,
}

struct GridLevel {
    cell: f32,
    w: usize,
    h: usize,
    /// Where the boxes of each cell start in `items` (one more than there are cells)
    starts: Vec<u32>,
    items: Vec<u32>,
}

impl GridLevel {
    /// The cell a place falls in; places outside fall in the cells at the edge.
    fn at(&self, min: P2, p: P2) -> (usize, usize) {
        let f = |v: f32, n: usize| ((v / self.cell).floor().max(0.0) as usize).min(n - 1);
        (f(p.x - min.x, self.w), f(p.y - min.y, self.h))
    }

    /// The cells a box lies over: (lowest x, lowest y, highest x, highest y).
    fn span(&self, min: P2, lo: P2, hi: P2) -> (usize, usize, usize, usize) {
        let ((x0, y0), (x1, y1)) = (self.at(min, lo), self.at(min, hi));
        (x0, y0, x1.max(x0), y1.max(y0))
    }

    fn cell(&self, x: usize, y: usize) -> &[u32] {
        let c = y * self.w + x;
        &self.items[self.starts[c] as usize..self.starts[c + 1] as usize]
    }
}

impl BoxGrid {
    /// The most cells a box lies over in its grid.
    const WIDE: usize = 64;

    /// `boxes` are (lowest corner, highest corner).
    pub(crate) fn new(boxes: &[(P2, P2)]) -> Self {
        let n = boxes.len();
        let fine = |(a, b): &(P2, P2)| a.x.is_finite() && a.y.is_finite() && b.x.is_finite() && b.y.is_finite();
        let mut lo = P2 { x: f32::MAX, y: f32::MAX };
        let mut hi = P2 { x: f32::MIN, y: f32::MIN };
        let mut todo: Vec<u32> = vec![];
        let mut always: Vec<u32> = vec![];
        for (i, bx) in boxes.iter().enumerate() {
            if fine(bx) {
                lo = P2 { x: lo.x.min(bx.0.x), y: lo.y.min(bx.0.y) };
                hi = P2 { x: hi.x.max(bx.1.x), y: hi.y.max(bx.1.y) };
                todo.push(i as u32);
            } else {
                always.push(i as u32);
            }
        }
        let mut g = BoxGrid { n, min: lo, levels: vec![], always };
        if todo.is_empty() {
            return g;
        }
        let (sx, sy) = ((hi.x - lo.x).max(0.0), (hi.y - lo.y).max(0.0));
        // about one box a cell, at most 1024 cells a side
        let mut cell = (sx.max(1.0) * sy.max(1.0) / todo.len() as f32).sqrt().max(sx / 1024.0).max(sy / 1024.0).max(100.0);
        while !todo.is_empty() {
            let (w, h) = ((sx / cell) as usize + 1, (sy / cell) as usize + 1);
            let mut lv = GridLevel { cell, w, h, starts: vec![0; w * h + 1], items: vec![] };
            // the boxes over few cells go in this grid, the others in the next
            let mut here = vec![];
            let mut rest = vec![];
            for i in todo {
                let (a, b) = boxes[i as usize];
                let s = lv.span(g.min, a, b);
                if (s.2 + 1 - s.0) * (s.3 + 1 - s.1) <= Self::WIDE || (w <= 2 && h <= 2) {
                    for y in s.1..=s.3 {
                        for x in s.0..=s.2 {
                            lv.starts[y * w + x + 1] += 1;
                        }
                    }
                    here.push((i, s));
                } else {
                    rest.push(i);
                }
            }
            for k in 1..lv.starts.len() {
                lv.starts[k] += lv.starts[k - 1];
            }
            let mut next = lv.starts.clone();
            lv.items = vec![0; lv.starts[w * h] as usize];
            for (i, s) in here {
                for y in s.1..=s.3 {
                    for x in s.0..=s.2 {
                        let c = y * w + x;
                        lv.items[next[c] as usize] = i;
                        next[c] += 1;
                    }
                }
            }
            g.levels.push(lv);
            todo = rest;
            cell *= 8.0;
        }
        g
    }

    /// The boxes that may hold a place, each once, the lowest numbers first.
    fn near_point(&self, p: P2, out: &mut Vec<u32>) {
        out.clear();
        out.extend_from_slice(&self.always);
        for lv in &self.levels {
            let (x, y) = lv.at(self.min, p);
            out.extend_from_slice(lv.cell(x, y));
        }
        out.sort_unstable();
    }

    /// The boxes that may meet a box, some more than once.
    pub(crate) fn near_box(&self, lo: P2, hi: P2, out: &mut Vec<u32>) {
        out.clear();
        out.extend_from_slice(&self.always);
        for lv in &self.levels {
            let s = lv.span(self.min, lo, hi);
            if (s.2 + 1 - s.0) * (s.3 + 1 - s.1) > (lv.w * lv.h / 4).max(Self::WIDE) {
                // most of the grid: all of them
                out.clear();
                out.extend(0..self.n as u32);
                return;
            }
            for y in s.1..=s.3 {
                for x in s.0..=s.2 {
                    out.extend_from_slice(lv.cell(x, y));
                }
            }
        }
    }
}

/// A box around a place, `r` out on every side.
fn around(p: P2, r: f32) -> (P2, P2) {
    (P2 { x: p.x - r, y: p.y - r }, P2 { x: p.x + r, y: p.y + r })
}

/// Where line elements meet: the corners to close, the fittings and the open ends. Only
/// elements near each other are compared, so that it stays quick with hundreds of thousands
/// of them (built from a large model); it gives what comparing all of them would.
pub fn compute_joins(proj: &Project) -> Joins {
    let mut out = Joins::default();
    // line elements by (level, category), in a fixed order
    let mut groups: std::collections::BTreeMap<(usize, Cat), Vec<usize>> = Default::default();
    for (i, e) in proj.elements.iter().enumerate() {
        let c = e.cat();
        if matches!(c, Cat::Wall | Cat::Duct | Cat::Pipe | Cat::Tray) && e.ends().is_some() {
            groups.entry((e.level, c)).or_default().push(i);
        }
    }
    // point elements that terminate ducts/pipes (terminals, equipment), by level
    let mut terminators: HashMap<usize, Vec<(P2, f32)>> = HashMap::new();
    for e in &proj.elements {
        let t = match &e.kind {
            Kind::Terminal { p, size, .. } => (*p, *size * 0.75),
            Kind::Equip { p, w, d, .. } => (*p, w.max(*d) * 0.75),
            Kind::Sprinkler { p, .. } => (*p, 150.0),
            Kind::Light { p, w, .. } => (*p, *w),
            Kind::Panel { p, w, d, .. } => (*p, w.max(*d)),
            _ => continue,
        };
        terminators.entry(e.level).or_default().push(t);
    }
    let term_grids: HashMap<usize, BoxGrid> = terminators.iter().map(|(l, ts)| (*l, BoxGrid::new(&ts.iter().map(|(p, r)| around(*p, r.max(0.0) + 1.0)).collect::<Vec<_>>()))).collect();
    let mut near: Vec<u32> = vec![];

    for ((level, cat), idxs) in &groups {
        // nodes for fittings: (point, list of (element idx, is_end, dir out))
        struct Node {
            p: P2,
            items: Vec<(usize, bool, P2)>,
        }
        let mut nodes: Vec<Node> = vec![];
        // the nodes by cells of 16 mm: one within JOIN_TOL is in the cell of a point or next to it
        let mut node_cells: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        let node_cell = |p: P2| ((p.x / 16.0).floor() as i64, (p.y / 16.0).floor() as i64);
        // the elements of the group, each with the box where an end can meet it
        let ends: Vec<(P2, P2)> = idxs.iter().map(|&i| proj.elements[i].ends().unwrap()).collect();
        let grid = BoxGrid::new(
            &idxs
                .iter()
                .zip(&ends)
                .map(|(&i, (a, b))| {
                    let r = (proj.elements[i].width() * 0.5).max(0.0) + JOIN_TOL + 1.0;
                    (P2 { x: a.x.min(b.x) - r, y: a.y.min(b.y) - r }, P2 { x: a.x.max(b.x) + r, y: a.y.max(b.y) + r })
                })
                .collect::<Vec<_>>(),
        );
        let no_terms = BoxGrid::new(&[]);
        let terms = term_grids.get(level).unwrap_or(&no_terms);
        let level_terms: &[(P2, f32)] = terminators.get(level).map_or(&[], |v| v.as_slice());
        for (gi, &i) in idxs.iter().enumerate() {
            let e = &proj.elements[i];
            let (a, b) = ends[gi];
            let dir = (b - a).norm();
            let mut ext = (0.0f32, 0.0f32);
            for (end_i, (p, out_dir)) in [(a, -dir), (b, dir)].into_iter().enumerate() {
                let mut connected = false;
                grid.near_point(p, &mut near);
                for &gj in &near {
                    let gj = gj as usize;
                    if gj == gi {
                        continue;
                    }
                    let o = &proj.elements[idxs[gj]];
                    let (oa, ob) = ends[gj];
                    let odir = (ob - oa).norm();
                    let half = o.width() * 0.5;
                    if p.dist(oa) < JOIN_TOL || p.dist(ob) < JOIN_TOL {
                        connected = true;
                        let cosang = dir.dot(odir).abs();
                        if cosang < 0.97 {
                            let v = if end_i == 0 { &mut ext.0 } else { &mut ext.1 };
                            *v = v.max(half);
                        }
                    } else {
                        let (q, k) = seg_closest(p, oa, ob);
                        if k > 0.001 && k < 0.999 && p.dist(q) <= half + JOIN_TOL {
                            connected = true;
                            let v = if end_i == 0 { &mut ext.0 } else { &mut ext.1 };
                            *v = v.max(half - p.dist(q)).max(0.0);
                        }
                    }
                }
                if *cat != Cat::Wall {
                    // register node: the first one made within JOIN_TOL
                    let (cx, cy) = node_cell(p);
                    let mut found: Option<u32> = None;
                    for dy in -1i64..=1 {
                        for dx in -1i64..=1 {
                            let Some(list) = node_cells.get(&(cx.saturating_add(dx), cy.saturating_add(dy))) else { continue };
                            for &k in list {
                                if nodes[k as usize].p.dist(p) < JOIN_TOL && found.is_none_or(|f| k < f) {
                                    found = Some(k);
                                }
                            }
                        }
                    }
                    match found {
                        Some(k) => nodes[k as usize].items.push((i, true, out_dir)),
                        None => {
                            node_cells.entry((cx, cy)).or_default().push(nodes.len() as u32);
                            nodes.push(Node { p, items: vec![(i, true, out_dir)] });
                        }
                    }
                    if !connected {
                        let r = e.width().max(0.0) + 1.0;
                        let (lo, hi) = around(p, r);
                        terms.near_box(lo, hi, &mut near);
                        let ends_at_terminal = near.iter().any(|k| {
                            let (tp, r) = level_terms[*k as usize];
                            tp.dist(p) <= r + e.width()
                        });
                        if !ends_at_terminal {
                            out.open_ends.push((e.id, p));
                        }
                    }
                }
            }
            out.ext.insert(e.id, ext);
        }
        if *cat == Cat::Wall {
            continue;
        }
        // pass-through connections (an end that lands on another element's middle)
        for n in nodes.iter_mut() {
            grid.near_point(n.p, &mut near);
            for &gj in &near {
                let j = idxs[gj as usize];
                let o = &proj.elements[j];
                let (oa, ob) = ends[gj as usize];
                let (q, k) = seg_closest(n.p, oa, ob);
                if k > 0.001 && k < 0.999 && n.p.dist(q) <= o.width() * 0.5 + JOIN_TOL {
                    let od = (ob - oa).norm();
                    n.items.push((j, false, od));
                    n.items.push((j, false, -od));
                }
            }
        }
        for n in &nodes {
            let count = n.items.len();
            if count < 2 {
                continue;
            }
            let main = n
                .items
                .iter()
                .map(|(i, _, _)| *i)
                .max_by(|x, y| proj.elements[*x].width().total_cmp(&proj.elements[*y].width()))
                .unwrap();
            let kind = match count {
                2 => {
                    let d0 = n.items[0].2;
                    let d1 = n.items[1].2;
                    if d0.dot(d1) < -0.97 {
                        let w0 = proj.elements[n.items[0].0].width();
                        let w1 = proj.elements[n.items[1].0].width();
                        let s0 = size_label(&proj.elements[n.items[0].0]);
                        let s1 = size_label(&proj.elements[n.items[1].0]);
                        if (w0 - w1).abs() > 0.5 || s0 != s1 {
                            Some(FitKind::Transition)
                        } else {
                            None
                        }
                    } else {
                        Some(FitKind::Elbow)
                    }
                }
                3 => Some(FitKind::Tee),
                _ => Some(FitKind::Cross),
            };
            if let Some(kind) = kind {
                let me = &proj.elements[main];
                let mut ids: Vec<u64> = n.items.iter().map(|(i, _, _)| proj.elements[*i].id).collect();
                ids.dedup();
                out.fittings.push(Fitting {
                    p: n.p,
                    level: *level,
                    cat: *cat,
                    kind,
                    size: size_label(me),
                    sys: sys_label(me),
                    ids,
                });
            }
        }
    }
    out
}

/// The first way of finding joins, comparing every pair: what `compute_joins` must give.
#[cfg(test)]
fn compute_joins_slow(proj: &Project) -> Joins {
    let mut out = Joins::default();
    // group line elements by (level, category)
    let mut groups: HashMap<(usize, Cat), Vec<usize>> = HashMap::new();
    for (i, e) in proj.elements.iter().enumerate() {
        let c = e.cat();
        if matches!(c, Cat::Wall | Cat::Duct | Cat::Pipe | Cat::Tray) {
            groups.entry((e.level, c)).or_default().push(i);
        }
    }
    // point elements that terminate ducts/pipes (terminals, equipment)
    let mut terminators: Vec<(usize, P2, f32)> = vec![];
    for e in &proj.elements {
        match &e.kind {
            Kind::Terminal { p, size, .. } => terminators.push((e.level, *p, *size * 0.75)),
            Kind::Equip { p, w, d, .. } => terminators.push((e.level, *p, w.max(*d) * 0.75)),
            Kind::Sprinkler { p, .. } => terminators.push((e.level, *p, 150.0)),
            Kind::Light { p, w, .. } => terminators.push((e.level, *p, *w)),
            Kind::Panel { p, w, d, .. } => terminators.push((e.level, *p, w.max(*d))),
            _ => {}
        }
    }

    for ((level, cat), idxs) in &groups {
        // nodes for fittings: (point, list of (element idx, is_end, dir out))
        struct Node {
            p: P2,
            items: Vec<(usize, bool, P2)>,
        }
        let mut nodes: Vec<Node> = vec![];
        for &i in idxs {
            let e = &proj.elements[i];
            let (a, b) = e.ends().unwrap();
            let dir = (b - a).norm();
            let mut ext = (0.0f32, 0.0f32);
            for (end_i, (p, out_dir)) in [(a, -dir), (b, dir)].into_iter().enumerate() {
                let mut connected = false;
                for &j in idxs {
                    if j == i {
                        continue;
                    }
                    let o = &proj.elements[j];
                    let (oa, ob) = o.ends().unwrap();
                    let odir = (ob - oa).norm();
                    let half = o.width() * 0.5;
                    if p.dist(oa) < JOIN_TOL || p.dist(ob) < JOIN_TOL {
                        connected = true;
                        let cosang = dir.dot(odir).abs();
                        if cosang < 0.97 {
                            let v = if end_i == 0 { &mut ext.0 } else { &mut ext.1 };
                            *v = v.max(half);
                        }
                    } else {
                        let (q, k) = seg_closest(p, oa, ob);
                        if k > 0.001 && k < 0.999 && p.dist(q) <= half + JOIN_TOL {
                            connected = true;
                            let v = if end_i == 0 { &mut ext.0 } else { &mut ext.1 };
                            *v = v.max(half - p.dist(q)).max(0.0);
                        }
                    }
                }
                if *cat != Cat::Wall {
                    // register node
                    let found = nodes.iter_mut().find(|n| n.p.dist(p) < JOIN_TOL);
                    match found {
                        Some(n) => n.items.push((i, true, out_dir)),
                        None => nodes.push(Node { p, items: vec![(i, true, out_dir)] }),
                    }
                    if !connected {
                        let ends_at_terminal = terminators
                            .iter()
                            .any(|(l, tp, r)| *l == *level && tp.dist(p) <= *r + e.width());
                        if !ends_at_terminal {
                            out.open_ends.push((e.id, p));
                        }
                    }
                }
            }
            out.ext.insert(e.id, ext);
        }
        if *cat == Cat::Wall {
            continue;
        }
        // pass-through connections (an end that lands on another element's middle)
        for n in nodes.iter_mut() {
            for &j in idxs {
                let o = &proj.elements[j];
                let (oa, ob) = o.ends().unwrap();
                let (q, k) = seg_closest(n.p, oa, ob);
                if k > 0.001 && k < 0.999 && n.p.dist(q) <= o.width() * 0.5 + JOIN_TOL {
                    let od = (ob - oa).norm();
                    n.items.push((j, false, od));
                    n.items.push((j, false, -od));
                }
            }
        }
        for n in &nodes {
            let count = n.items.len();
            if count < 2 {
                continue;
            }
            let main = n
                .items
                .iter()
                .map(|(i, _, _)| *i)
                .max_by(|x, y| proj.elements[*x].width().total_cmp(&proj.elements[*y].width()))
                .unwrap();
            let kind = match count {
                2 => {
                    let d0 = n.items[0].2;
                    let d1 = n.items[1].2;
                    if d0.dot(d1) < -0.97 {
                        let w0 = proj.elements[n.items[0].0].width();
                        let w1 = proj.elements[n.items[1].0].width();
                        let s0 = size_label(&proj.elements[n.items[0].0]);
                        let s1 = size_label(&proj.elements[n.items[1].0]);
                        if (w0 - w1).abs() > 0.5 || s0 != s1 {
                            Some(FitKind::Transition)
                        } else {
                            None
                        }
                    } else {
                        Some(FitKind::Elbow)
                    }
                }
                3 => Some(FitKind::Tee),
                _ => Some(FitKind::Cross),
            };
            if let Some(kind) = kind {
                let me = &proj.elements[main];
                let mut ids: Vec<u64> = n.items.iter().map(|(i, _, _)| proj.elements[*i].id).collect();
                ids.dedup();
                out.fittings.push(Fitting {
                    p: n.p,
                    level: *level,
                    cat: *cat,
                    kind,
                    size: size_label(me),
                    sys: sys_label(me),
                    ids,
                });
            }
        }
    }
    out
}

/// Round to a step.
pub fn snap_to(v: f32, step: f32) -> f32 {
    (v / step).round() * step
}

/// Doors from 1.3 m wide have two leaves.
pub fn door_leaves(w: f32) -> usize {
    if w >= 1300.0 {
        2
    } else {
        1
    }
}

pub fn fmt_len(mm: f32) -> String {
    let v = mm.round() as i64;
    let s = v.abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if v < 0 {
        format!("-{}", out)
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What joins say, in a fixed order.
    fn said(j: &Joins) -> (Vec<String>, Vec<String>, Vec<String>) {
        let mut ext: Vec<String> = j.ext.iter().map(|(k, v)| format!("{k} {v:?}")).collect();
        let mut fit: Vec<String> = j.fittings.iter().map(|f| format!("{f:?}")).collect();
        let mut open: Vec<String> = j.open_ends.iter().map(|o| format!("{o:?}")).collect();
        ext.sort();
        fit.sort();
        open.sort();
        (ext, fit, open)
    }

    /// Numbers from 0 to 1 that come out the same each time.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }
    }

    /// Runs of walls, ducts, pipes and trays that meet end to end, in corners, tees and
    /// crosses and on each other's middles, with terminals and equipment at some ends.
    fn runs(seed: u64, n: usize) -> Project {
        let mut r = Dice(seed);
        let mut p = Project::blank();
        for _ in 0..n {
            let lv = (r.roll() < 0.3) as usize;
            // on a 1 m grid, so that many ends meet
            let x = (r.roll() * 30.0).floor() * 1000.0;
            let y = (r.roll() * 30.0).floor() * 1000.0;
            let len = ((r.roll() * 4.0).floor() + 1.0) * 1000.0;
            let (a, b) = match (r.roll() * 4.0) as u32 {
                0 => (p2(x, y), p2(x + len, y)),
                1 => (p2(x, y), p2(x, y + len)),
                2 => (p2(x + len, y), p2(x, y)),
                _ => (p2(x, y), p2(x + len * 0.6, y + len * 0.8)),
            };
            let w = [100.0, 200.0, 300.0, 400.0][(r.roll() * 4.0) as usize % 4];
            match (r.roll() * 4.0) as u32 {
                0 => p.add(lv, Kind::Duct { a, b, w, h: 200.0, z: 2800.0, sys: DuctSys::Supply }),
                1 => p.add(lv, Kind::Pipe { a, b, dia: w * 0.25, z: 2600.0, sys: PipeSys::ColdWater }),
                2 => p.add(lv, Kind::Tray { a, b, w, h: 100.0, z: 3000.0 }),
                _ => p.add(lv, Kind::Wall { a, b, t: w, h: 3000.0, wt: WallType::Int200 }),
            };
            if r.roll() < 0.2 {
                p.add(lv, Kind::Terminal { p: b, size: 400.0, flow: 300.0, z: 2700.0, sys: DuctSys::Supply });
            }
            if r.roll() < 0.1 {
                p.add(lv, Kind::Equip { p: a, w: 800.0, d: 600.0, h: 1000.0, rot: 0.0, et: EquipType::Pump, name: String::new() });
            }
        }
        // one very long run, over most of the others
        p.add(0, Kind::Duct { a: p2(-500.0, 15_000.0), b: p2(40_000.0, 15_000.0), w: 600.0, h: 300.0, z: 3000.0, sys: DuctSys::Return });
        p
    }

    #[test]
    fn joins_found_near_each_other_are_those_of_all_pairs() {
        let mut projects = vec![crate::sample::sample_project(), crate::examples::office_project()];
        projects.extend((1..8).map(|s| runs(s, 500)));
        for (k, p) in projects.iter().enumerate() {
            let (quick, slow) = (said(&compute_joins(p)), said(&compute_joins_slow(p)));
            assert!(!slow.1.is_empty(), "project {k} has no fittings to compare");
            assert_eq!(quick, slow, "project {k}");
        }
    }

    #[test]
    fn joins_of_many_elements_are_quick() {
        // what building from a large plant model leaves: many short pipes and much equipment
        let mut p = Project::blank();
        for i in 0..100_000u32 {
            let at = p2((i % 400) as f32 * 120.0, (i / 400) as f32 * 120.0);
            p.add(0, Kind::Equip { p: at, w: 80.0, d: 80.0, h: 80.0, rot: 0.0, et: EquipType::Pump, name: String::new() });
        }
        for i in 0..20_000u32 {
            let s = p2((i % 100) as f32 * 480.0 + 60.0, (i / 100) as f32 * 150.0 + 60.0);
            p.add(0, Kind::Pipe { a: s, b: s + p2(360.0, 0.0), dia: 25.0, z: 2800.0, sys: PipeSys::ColdWater });
        }
        let t = std::time::Instant::now();
        let j = compute_joins(&p);
        let took = t.elapsed().as_secs_f32();
        assert_eq!(j.ext.len(), 20_000);
        assert!(took < 2.0, "{took} s");
    }
}
