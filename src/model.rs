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
    /// The code written to and read from IFC (stage 5 O4); the variant's name.
    pub fn code(self) -> &'static str {
        match self { DuctSys::Supply => "Supply", DuctSys::Return => "Return", DuctSys::Exhaust => "Exhaust" }
    }
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.code() == code)
    }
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
    /// The code written to and read from IFC (stage 5 O4); the variant's name.
    pub fn code(self) -> &'static str {
        match self { PipeSys::HwSupply => "HwSupply", PipeSys::HwReturn => "HwReturn", PipeSys::ColdWater => "ColdWater", PipeSys::HotWater => "HotWater", PipeSys::Sanitary => "Sanitary", PipeSys::Fire => "Fire" }
    }
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.code() == code)
    }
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

/// System of a cable tray (4C W2): power (the default, every tray of older files) or
/// communication. Trays of different systems never join; a communication tray feeds no
/// light or equipment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TraySys {
    #[default]
    Power,
    Comm,
}

impl TraySys {
    pub const ALL: [TraySys; 2] = [TraySys::Power, TraySys::Comm];
    /// Power is not written to files, so older files are saved byte for byte as before.
    pub fn is_power(&self) -> bool {
        *self == TraySys::Power
    }
    pub fn name(self) -> &'static str {
        match self {
            TraySys::Power => t("전력", "Power"),
            TraySys::Comm => t("통신", "Communication"),
        }
    }
    /// `power` / `comm` (PlanScript `sys=`, MCP).
    pub fn key(self) -> &'static str {
        match self {
            TraySys::Power => "power",
            TraySys::Comm => "comm",
        }
    }
    pub fn from_key(s: &str) -> Option<TraySys> {
        match s.trim().to_ascii_lowercase().as_str() {
            "power" => Some(TraySys::Power),
            "comm" => Some(TraySys::Comm),
            _ => None,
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
    /// The code written to and read from IFC (stage 5 O4); the variant's name.
    pub fn code(self) -> &'static str {
        match self { WallType::Ext300 => "Ext300", WallType::Int200 => "Int200", WallType::Part100 => "Part100", WallType::Parapet => "Parapet" }
    }
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.code() == code)
    }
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
    /// The code written to and read from IFC (stage 5 O4); the variant's name.
    pub fn code(self) -> &'static str {
        match self { EquipType::Ahu => "Ahu", EquipType::Fcu => "Fcu", EquipType::Fan => "Fan", EquipType::Pump => "Pump", EquipType::Chiller => "Chiller", EquipType::Custom(_) => "Custom" }
    }
    pub fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.code() == code)
    }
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
    Tray {
        a: P2,
        b: P2,
        w: f32,
        h: f32,
        z: f32,
        #[serde(default, skip_serializing_if = "TraySys::is_power")]
        sys: TraySys,
    },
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
        if self.note.starts_with("RISER ") {
            if let (Kind::Duct { a,b,.. } | Kind::Pipe { a,b,.. } | Kind::Tray { a,b,.. }, Some(i)) =
                (&self.kind, self.note.find("OUT="))
            {
                if let Some(endpoint) = crate::mepnet::outer_end(self, *a, *b) {
                    let out = endpoint + dv;
                    let len = self.note[i..].find(char::is_whitespace).unwrap_or(self.note.len() - i);
                    self.note.replace_range(i..i+len, &format!("OUT={:.1},{:.1}", out.x, out.y));
                    if !self.note.split_whitespace().any(|s| s.starts_with("END=")) {
                        self.note.push_str(if endpoint == *a { " END=A" } else { " END=B" });
                    }
                }
            }
        }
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
            // 4C W2: only a communication tray names its system, so power stays as it was
            Kind::Tray { sys: sys @ TraySys::Comm, .. } => format!(" ({})", sys.name()),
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
    /// Original browser upload name, carried by whole-project history only.
    #[serde(skip)]
    pub web_file: Option<String>,
    pub levels: Vec<Level>,
    pub views: Vec<ViewDef>,
    pub elements: Vec<Element>,
    pub next_id: u64,
    /// CAD drawings (DWG/DXF) linked under the plans
    #[serde(default)]
    pub underlays: crate::underlay::Underlays,
    /// Unit prices (KRW) by price key, see `schedule::price_key`
    #[serde(default)]
    pub prices: std::collections::BTreeMap<String, f64>,
    #[serde(default,skip_serializing_if="std::collections::BTreeSet::is_empty")]
    pub example_prices:std::collections::BTreeSet<String>,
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
    /// Original IFC levels whose height had to be assumed. Import provenance,
    /// not live level indices: re-export of an unchanged value must say so.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ifc_assumed_heights: Vec<Level>,
    /// 2f 1: the run record, one row per storey a run made (empty: no run).
    #[serde(default, skip_serializing_if = "crate::runtable::RunTable::is_empty")]
    pub run_table: crate::runtable::RunTable,
    /// Stage 5 O1: this project's IFC GlobalId (22 characters). Every IFC, BCF
    /// and COBie identifier of the project is made from it, so two projects do
    /// not share GUIDs. Empty only in a project made in code; the old seeds are
    /// used then.
    #[serde(default)]
    pub guid: String,
    /// GlobalIds read from an IFC file, by element id, when they differ from
    /// what `openbim::element_guid` would make. Pruned on load and save; an
    /// undone delete gets its GUID back because the entry stays until then.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub ifc_guids: std::collections::BTreeMap<u64, String>,
    /// Stage 5 O8: the COBie contact and site a person entered. Nothing is made up
    /// when it is empty; the COBie export is then marked incomplete.
    #[serde(default, skip_serializing_if = "CobieInfo::is_empty")]
    pub cobie: CobieInfo,
}

/// Stage 5 O8: what only a person can give for COBie (the Contact row and
/// Facility.SiteName). The email is personal data: it is written into the COBie
/// file and the project only, never into run records, messages or summaries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CobieInfo {
    pub email: String,
    pub company: String,
    pub phone: String,
    pub category: String,
    pub site_name: String,
    /// Also list duct, pipe and tray pieces as components (off: managed assets only;
    /// the connections between pieces are then left out too).
    pub include_segments: bool,
}

impl CobieInfo {
    pub fn is_empty(&self) -> bool {
        *self == CobieInfo::default()
    }
    /// The email in the form `[^@]+@[^.]+\..+`, trimmed; `None` when it is not.
    pub fn valid_email(&self) -> Option<&str> {
        let e = self.email.trim();
        let (user, host) = e.split_once('@')?;
        let (name, rest) = host.split_once('.')?;
        (!user.is_empty() && !name.is_empty() && !rest.is_empty() && !host.contains('@') && !e.chars().any(char::is_whitespace)).then_some(e)
    }
}

// 2e 1.1: some storeys by list index, lowest floor first. What a run designs and what
/// a record scores: the storeys of a run are found by floor height, so they need not be
/// next to each other in the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Storeys(pub Vec<usize>);

impl Storeys {
    pub fn contains(&self, l: &usize) -> bool {
        self.0.contains(l)
    }
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().copied()
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn lowest(&self) -> Option<usize> {
        self.0.first().copied()
    }
    pub fn top(&self) -> Option<usize> {
        self.0.last().copied()
    }
    /// The storeys of both, each once, in the order of `p`'s floors.
    pub fn with(&self, o: &Storeys, p: &Project) -> Storeys {
        let mut v: Vec<usize> = self.0.iter().chain(o.0.iter()).copied().collect();
        v.sort_by(|&a, &b| p.levels.get(a).map_or(0.0, |l| l.elev).total_cmp(&p.levels.get(b).map_or(0.0, |l| l.elev)).then(a.cmp(&b)));
        v.dedup();
        Storeys(v)
    }
}

impl From<std::ops::Range<usize>> for Storeys {
    fn from(r: std::ops::Range<usize>) -> Self {
        Storeys(r.collect())
    }
}

impl Project {
    /// Stage 5 O1 (5A-1 review A1): a model in use has a project GUID of its own, or two
    /// different models would give their elements the same GlobalIds. `true` when one was
    /// made now.
    pub fn ensure_guid(&mut self) -> bool {
        if !self.guid.is_empty() {
            return false;
        }
        self.guid = crate::openbim::fresh_project_guid(&self.name);
        true
    }

    pub fn blank() -> Self {
        let mut p = Project {
            web_file: None,
            name: t("새 프로젝트", "New Project").to_string(),
            levels: vec![
                Level { name: t("1층", "Level 1").into(), elev: 0.0, height: 4000.0 },
                Level { name: t("2층", "Level 2").into(), elev: 4000.0, height: 4000.0 },
            ],
            views: vec![],
            elements: vec![],
            next_id: 1,
            underlays: Default::default(),
            prices: Default::default(),
            example_prices: Default::default(),
            parts: vec![],
            bom_draft: None,
            cad_qty: vec![],
            nwlinks: vec![],
            ifc_assumed_heights: Vec::new(),
            run_table: Default::default(),
            guid: String::new(),
            ifc_guids: Default::default(),
            cobie: Default::default(),
        };
        p.make_default_views();
        p
    }

    /// Drop the read GlobalIds of elements no longer in the project.
    pub fn prune_ifc_guids(&mut self) {
        if self.ifc_guids.is_empty() {
            return;
        }
        let ids: BTreeSet<u64> = self.elements.iter().map(|e| e.id).collect();
        self.ifc_guids.retain(|id, _| ids.contains(id));
    }

    /// `f` sees the project as its file holds it (read GlobalIds of removed elements
    /// left out); the open project keeps them, so undoing a delete after a save
    /// brings the element back with its GlobalId (5A-1 review B3).
    pub fn as_saved<R>(&mut self, f: impl FnOnce(&Project) -> R) -> R {
        let kept = self.ifc_guids.clone();
        self.prune_ifc_guids();
        let r = f(self);
        self.ifc_guids = kept;
        r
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

    /// Add a storey on top of the highest one, with the plan views the Levels window
    /// makes (HVAC, architecture, coordination); returns its index. The window, runs and
    /// SHAFT use this or push_level_at. LEVEL adds a storey without views.
    pub fn push_level(&mut self, name: String, height: f32) -> usize {
        let top = self.next_level_elev();
        self.push_level_at(name, top, height)
    }

    /// `push_level` at a given floor (2g 1.1: on top of one building of several).
    pub fn push_level_at(&mut self, name: String, top: f32, height: f32) -> usize {
        let n = self.levels.len();
        self.levels.push(Level { name: name.clone(), elev: top, height });
        for (disc, suffix, sub) in [
            (Discipline::Mech, " - HVAC".to_string(), "HVAC"),
            (Discipline::Arch, String::new(), ""),
            (Discipline::Coord, format!(" - {}", t("조정", "Coordination")), ""),
        ] {
            self.views.push(ViewDef::new(&format!("{name}{suffix}"), n, disc, false, sub));
        }
        n
    }

    /// The storeys in floor-height order (equal floors by list order); the saved list
    /// keeps its own order (2c 2.1).
    pub fn levels_by_height(&self) -> Vec<usize> {
        let mut v: Vec<usize> = (0..self.levels.len()).collect();
        v.sort_by(|&a, &b| self.levels[a].elev.total_cmp(&self.levels[b].elev).then(a.cmp(&b)));
        v
    }

    // A spaced "B 1F" is a basement on its own. A parallel A 1F (or a
    // named tower) distinguishes a building letter from the basement prefix.
    fn level_mark(&self, l: usize) -> Option<StoreyMark<'_>> {
        let level = self.levels.get(l)?;
        let mut m = storey_mark(&level.name)?;
        if !m.gap.is_empty() && !m.suf.is_empty() && m.pre.len() == 1 && m.pre.is_ascii() {
            let prefix = m.head.trim_end();
            let named = prefix.split_whitespace().last().is_some_and(|w|
                ["tower", "block", "wing", "building"].iter().any(|k| w.eq_ignore_ascii_case(k)));
            // A counterpart on one storey establishes the letter for this
            // series, including additional floors of the taller tower.
            // With staggered towers the overlap can be smaller than half
            // a floor. Both series must then have another consecutive
            // storey ascending in number and elevation (unlike B2 to B1).
            let ascending = |base: &Level, mark: StoreyMark<'_>| self.levels.iter().any(|other| {
                let Some(next) = storey_mark(&other.name) else { return false };
                next.head.trim_end() == mark.head.trim_end() && next.pre.eq_ignore_ascii_case(mark.pre)
                    && next.gap.is_empty() == mark.gap.is_empty() && next.suf.eq_ignore_ascii_case(mark.suf)
                    && next.n.abs_diff(mark.n) == 1
                    && next.n.cmp(&mark.n) == other.elev.total_cmp(&base.elev)
            });
            let parallel = self.levels.iter().any(|peer| {
                let Some(x) = storey_mark(&peer.name) else { return false };
                if x.head.trim_end() != prefix || !x.pre.eq_ignore_ascii_case(m.pre)
                    || x.gap.is_empty() || !x.suf.eq_ignore_ascii_case(m.suf)
                    || x.n.cmp(&m.n) != peer.elev.total_cmp(&level.elev) {
                    return false;
                }
                self.levels.iter().any(|other| {
                    let Some(o) = storey_mark(&other.name) else { return false };
                    let Some(letter) = o.head.trim_end().strip_prefix(prefix).map(str::trim) else { return false };
                    let overlap = (peer.elev+peer.height).min(other.elev+other.height) - peer.elev.max(other.elev);
                    o.pre.is_empty() && o.n == x.n && letter.len() == 1 && letter.as_bytes()[0].is_ascii_alphabetic()
                        && !letter.eq_ignore_ascii_case(m.pre)
                        && (overlap >= peer.height.min(other.height)*0.5
                            || (overlap > 0.0 && ascending(peer,x) && ascending(other,o)))
                })
            });
            if named || parallel {
                m.head = &level.name[..m.head.len() + m.pre.len() + m.gap.len()];
                m.pre = "";
                m.gap = "";
            }
        }
        Some(m)
    }

    /// 2g 1.1: the building (`동`) a storey's name puts it in: the head of its storey
    /// mark (`A동` of `A동 2F`), none for a bare `Level 3` or a name without a mark.
    pub fn storey_head(&self, l: usize) -> Option<String> {
        let m = self.level_mark(l)?;
        let mut h = m.head.trim().trim_end_matches(['-', '_']).trim();
        if m.pre.is_empty() && m.suf.is_empty() {
            let label = h.split_whitespace().last()?;
            h = h[..h.len() - label.len()].trim_end();
        }
        (!h.is_empty()).then(|| h.to_string())
    }

    /// 2g 1.1: the storeys by building, each lowest first. Two heads are two buildings
    /// when storeys overlap by more than half (also exactly half for matching floor numbers) of the shorter storey
    /// height; a head that overlaps no other (`저층부`) and a storey with no head (a
    /// shared basement, the roof) belong to every building. One building: one list of all.
    pub fn storey_columns(&self) -> Vec<Vec<usize>> {
        let order = self.levels_by_height();
        let heads: Vec<Option<String>> = (0..self.levels.len()).map(|i| self.storey_head(i)).collect();
        let span = |i: usize| (self.levels[i].elev, self.levels[i].elev + self.levels[i].height.max(1.0));
        let mut apart: Vec<String> = Vec::new();
        for &i in &order {
            let Some(hi) = &heads[i] else { continue };
            for &j in &order {
                let Some(hj) = &heads[j] else { continue };
                if hi == hj {
                    continue;
                }
                let ((a0, a1), (b0, b1)) = (span(i), span(j));
                let over = a1.min(b1) - a0.max(b0);
                let half = 0.5 * self.levels[i].height.max(1.0).min(self.levels[j].height.max(1.0));
                let matching = over == half && self.level_mark(i).zip(self.level_mark(j)).is_some_and(|(a,b)| a.n == b.n);
                if (over > half || matching) && !apart.contains(hi) {
                    apart.push(hi.clone());
                }
            }
        }
        if apart.is_empty() {
            return vec![order];
        }
        apart
            .iter()
            .map(|h| order.iter().copied().filter(|&i| heads[i].as_ref().is_none_or(|x| x == h || !apart.contains(x))).collect())
            .collect()
    }

    /// 2g 1.1: the storeys just above (`up`) or below `l` in each building it is in;
    /// one storey when the way is clear, two or more when the buildings (or two storeys
    /// on one floor that names cannot tell apart) give different ones.
    pub fn storeys_next(&self, l: usize, up: bool) -> Vec<usize> {
        let Some(z) = self.levels.get(l).map(|x| x.elev) else { return Vec::new() };
        let mut out: Vec<usize> = Vec::new();
        for col in self.storey_columns().iter().filter(|c| c.contains(&l)) {
            let past: Vec<usize> = if up {
                col.iter().copied().filter(|&x| self.levels[x].elev > z + 1.0).collect()
            } else {
                col.iter().rev().copied().filter(|&x| self.levels[x].elev < z - 1.0).collect()
            };
            let Some(&first) = past.first() else { continue };
            let zf = self.levels[first].elev;
            for x in past.into_iter().filter(|&x| (self.levels[x].elev - zf).abs() <= 1.0) {
                if !out.contains(&x) {
                    out.push(x);
                }
            }
        }
        out.sort_by(|&a, &b| self.levels[a].elev.total_cmp(&self.levels[b].elev).then(a.cmp(&b)));
        out
    }

    /// 2g 1.2: what a command says when the storey above or below `l` is not one:
    /// `지하1층 위층이 A동 1F와 B동 1F로 둘입니다. 동마다 따로 실행하세요`.
    pub fn next_storey_problem(&self, l: usize, up: bool) -> Option<String> {
        let n = self.storeys_next(l, up);
        (n.len() > 1).then(|| {
            let names: Vec<String> = n.iter().map(|&x| self.level_name(x)).collect();
            if self.storey_columns().len() == 1 {
                return format!("{}에서 같은 높이의 층이 여러 개입니다 ({}). 층 번호를 지정하세요", self.level_name(l), names.join(", "));
            }
            let how = if n.len() == 2 { "둘" } else { "여럿" };
            format!("{} {}층이 {}로 {how}입니다. 동마다 따로 실행하세요", self.level_name(l), if up { "위" } else { "아래" }, names.join("와 "))
        })
    }

    /// The storey just below `l` by floor height in its building (2c 2.1, 2g 1.1); 2e
    /// 1.1: a floor within 1 mm of `l`'s is neither above nor below it. None also when
    /// there are two (`next_storey_problem`).
    pub fn level_below(&self, l: usize) -> Option<usize> {
        let n = self.storeys_next(l, false);
        (n.len() == 1).then(|| n[0])
    }

    /// The storey just above `l` in its building (2c 2.1, 2e 1.1, 2g 1.1).
    pub fn level_above(&self, l: usize) -> Option<usize> {
        let n = self.storeys_next(l, true);
        (n.len() == 1).then(|| n[0])
    }

    /// 2e 1.1: `from` and the storeys above it in its building, `n` in all at most
    /// (fewer when the model has fewer, or where the way up is not one), lowest first.
    pub fn storeys_up(&self, from: usize, n: usize) -> Storeys {
        let mut v = Vec::new();
        let mut at = (from < self.levels.len()).then_some(from);
        // A shared landing does not erase a known starting tower.
        let cols = self.storey_columns();
        while let Some(l) = at.filter(|_| v.len() < n) {
            v.push(l);
            let next: Vec<_> = self.storeys_next(l,true).into_iter().filter(|x|
                cols.iter().any(|c| c.contains(&from) && c.contains(x))).collect();
            at = (next.len() == 1).then(||next[0]);
        }
        Storeys(v)
    }

    /// 2e 1.1, 2g 1.1: the storeys whose floors lie from `a`'s floor to `b`'s (either
    /// order) in the building that has both, lowest first; storeys on one floor with `a`
    /// or `b` count once, by `a` or `b`. Two storeys of no one building: the two.
    pub fn storeys_between(&self, a: usize, b: usize) -> Storeys {
        let (Some(za), Some(zb)) = (self.levels.get(a).map(|l| l.elev), self.levels.get(b).map(|l| l.elev)) else {
            return Storeys::default();
        };
        let (lo, hi) = if za <= zb { (a, b) } else { (b, a) };
        let (zlo, zhi) = (za.min(zb), za.max(zb));
        let cols = self.storey_columns();
        let Some(col) = cols.iter().find(|c| c.contains(&a) && c.contains(&b)) else {
            let mut v = vec![lo, hi];
            v.dedup();
            return Storeys(v);
        };
        let mut v = vec![lo];
        for &x in col {
            let z = self.levels[x].elev;
            if z <= zlo + 1.0 || z > zhi + 1.0 {
                continue;
            }
            let x = if (z - zhi).abs() <= 1.0 { hi } else { x };
            if v.iter().any(|&y| (self.levels[y].elev - self.levels[x].elev).abs() <= 1.0) {
                continue;
            }
            v.push(x);
        }
        if !v.contains(&hi) {
            v.push(hi);
        }
        Storeys(v)
    }

    /// 2g 1.1: where a storey on top of `l`'s building goes, and its name: the top
    /// storey of that building plus its height, the next name from that storey.
    pub fn next_level_in(&self, l: usize) -> (f32, String) {
        let cols = self.storey_columns();
        let Some(col) = cols.iter().find(|c| c.contains(&l)).filter(|_| cols.len() > 1) else {
            return (self.next_level_elev(), self.next_level_name());
        };
        let top = *col.last().unwrap_or(&l);
        let t = &self.levels[top];
        (t.elev + t.height, self.next_name_from(top))
    }

    /// The names of storeys `a` to `b` for a note or a reply: `1F`, or `1F~3F`.
    pub fn span_name(&self, s: &Storeys) -> String {
        match (s.lowest(), s.top()) {
            (Some(a), Some(b)) if a != b => format!("{}~{}", self.level_name(a), self.level_name(b)),
            (Some(a), _) => self.level_name(a),
            _ => String::new(),
        }
    }

    /// Where a new storey on top goes: the highest floor plus its storey height; 0 when
    /// there is no storey (2c 2.3).
    pub fn next_level_elev(&self) -> f32 {
        self.levels_by_height().last().map_or(0.0, |&i| self.levels[i].elev + self.levels[i].height)
    }

    /// The name of a new storey on top (2c 2.3): the top storey's name with the next
    /// number (`3F` -> `4F`, `3층` -> `4층`, `L3` -> `L4`); above basements
    /// `B2`, `B1`, then `1F`; any other name: the storeys at or above 0 plus one and
    /// `F`. Names already used are skipped.
    pub fn next_level_name(&self) -> String {
        match self.levels_by_height().last() {
            Some(&top) => self.next_name_from(top),
            None => "1F".to_string(),
        }
    }

    /// The name of a storey on top of `top` (2c 2.3, 2e 1.2, 2g 2.1: the spacing of the
    /// name is kept, `지하 1층` -> `1층`, `A동 지하 1층` -> `A동 1층`).
    pub fn next_name_from(&self, top_l: usize) -> String {
        let used = |s: &str| self.levels.iter().any(|l| l.name.eq_ignore_ascii_case(s));
        let pick = |pre: &str, mut n: u32, suf: &str| {
            while used(&format!("{pre}{n}{suf}")) {
                n += 1;
            }
            format!("{pre}{n}{suf}")
        };
        if top_l >= self.levels.len() { return pick("", 1, "F"); }
        // 2e 1.2: from the top storey's mark, its building name kept (`101동 2F` ->
        // `101동 3F`); above the lowest basement number comes the first storey
        if let Some(m) = self.level_mark(top_l) {
            let head = m.head;
            let gap = m.gap;
            if m.basement() {
                if m.n > 1 && !used(&format!("{head}{}{gap}{}{}", m.pre, m.n - 1, m.suf)) {
                    return format!("{head}{}{gap}{}{}", m.pre, m.n - 1, m.suf);
                }
                let first = if m.pre == "지하" { "층" } else { "F" };
                return pick(head, 1, first);
            }
            return pick(&format!("{head}{}{gap}", m.pre), m.n + 1, m.suf);
        }
        let above = self.levels.iter().filter(|l| l.elev >= -0.5).count() as u32;
        pick("", above + 1, "F")
    }

    /// What room numbers on storey `l` start with (2c 2.3, 2e 1.2, 2g 2.2).
    pub fn storey_tag(&self, l: usize) -> String {
        self.storey_tags().get(l).cloned().unwrap_or_else(|| (l + 1).to_string())
    }

    /// 2g 2.2: the tags of all storeys, made at once so that no two are the same. A
    /// storey mark gives `B1`, `PH1` or `2`; two storeys with one mark take their
    /// building names (`A-1`), else their order. A storey without a number: an English
    /// name of three letters or fewer as it is (`G01`), `RF` for a roof or penthouse,
    /// its place above ground by height when no other storey has that tag, else the tag
    /// of the storey below with `M` (`1M`, then `1M2`; `0M` with none below).
    pub fn storey_tags(&self) -> Vec<String> {
        let order = self.levels_by_height();
        let own = |i: usize| -> Option<(String, String)> {
            let m = self.level_mark(i)?;
            let tag = if m.basement() {
                format!("B{}", m.n)
            } else if m.special() {
                format!("{}{}", m.pre.to_ascii_uppercase(), m.n)
            } else {
                m.n.to_string()
            };
            Some((tag, self.storey_head(i).unwrap_or_default()))
        };
        let mut tags: Vec<Option<String>> = vec![None; self.levels.len()];
        let marks: Vec<Option<(String, String)>> = (0..self.levels.len()).map(own).collect();
        for &l in &order {
            let Some((tag, head)) = &marks[l] else { continue };
            let same: Vec<(usize, &String)> = order.iter().filter_map(|&i| marks[i].as_ref().filter(|(t, _)| t == tag).map(|(_, h)| (i, h))).collect();
            tags[l] = Some(if same.len() <= 1 {
                tag.clone()
            } else {
                let heads: std::collections::BTreeSet<&str> = same.iter().map(|(_, h)| h.as_str()).collect();
                if !head.is_empty() && heads.len() == same.len() {
                    format!("{head}-{tag}")
                } else {
                    let k = same.iter().position(|(i, _)| *i == l).unwrap_or(0);
                    if k == 0 { tag.clone() } else { format!("{tag}-{}", k + 1) }
                }
            });
        }
        let ground = order.iter().filter(|&&i| self.levels[i].elev < -0.5).count();
        for (p, &l) in order.iter().enumerate() {
            if tags[l].is_some() {
                continue;
            }
            let name = self.levels[l].name.trim();
            let taken = |t: &str, tags: &[Option<String>]| tags.iter().flatten().any(|x| x == t);
            let tag = if !name.is_empty() && name.len() <= 3 && name.chars().all(|c| c.is_ascii_alphanumeric()) && !taken(name, &tags) {
                name.to_string()
            } else if (name.contains("옥상") || name.contains("옥탑") || name.eq_ignore_ascii_case("roof")) && !taken("RF", &tags) {
                "RF".to_string()
            } else {
                let by_place = if p >= ground { (p - ground + 1).to_string() } else { format!("B{}", ground - p) };
                // the place number must not be the tag of any other storey, those not made yet included
                let other_marks = marks.iter().enumerate().any(|(i, m)| i != l && m.as_ref().is_some_and(|(t, _)| *t == by_place));
                if !taken(&by_place, &tags) && !other_marks {
                    by_place
                } else {
                    let below = if p == 0 { "0".to_string() } else { tags[order[p - 1]].clone().unwrap_or_else(|| "0".to_string()) };
                    let mut k = 1;
                    loop {
                        let t = if k == 1 { format!("{below}M") } else { format!("{below}M{k}") };
                        if !taken(&t, &tags) {
                            break t;
                        }
                        k += 1;
                    }
                }
            };
            tags[l] = Some(tag);
        }
        // the whole list differs: anything still twice gets its order by height
        let mut out: Vec<String> = tags.into_iter().map(|t| t.unwrap_or_default()).collect();
        for &l in &order {
            let dup = order.iter().take_while(|&&i| i != l).filter(|&&i| out[i] == out[l]).count();
            if dup > 0 {
                let mut k = dup + 1;
                while out.contains(&format!("{}-{k}", out[l])) {
                    k += 1;
                }
                out[l] = format!("{}-{k}", out[l]);
            }
        }
        out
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

    pub fn check_opening(&self,host:u64,d:f32,w:f32)->Result<(),String>{
        let Some(Kind::Wall{a,b,..})=self.get(host).map(|e|&e.kind) else{return Err(format!("host #{host}: 벽 번호가 필요합니다."));};
        let (low,high)=(w/2.,(*b-*a).len()-w/2.);
        if !(w>0. && d>=low && d<=high){return Err(format!("문 또는 창의 중심 거리 d={d}: 허용 범위 {low}~{high} mm"));}
        Ok(())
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
        crate::mepnet::remember_removed_peers(self, &all);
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

pub(crate) const JOIN_TOL: f32 = 2.0;

fn size_label(e: &Element) -> String {
    match &e.kind {
        Kind::Duct { w, h, .. } => format!("{:.0}x{:.0}", w, h),
        Kind::Pipe { dia, .. } => format!("Ø{:.0}", dia),
        Kind::Tray { w, h, .. } => format!("{:.0}x{:.0}", w, h),
        _ => String::new(),
    }
}

/// 4C W2: a communication tray joins only communication trays (its own group, after
/// the power group of the same level, so a model without one groups as before).
fn join_comm(e: &Element) -> bool {
    matches!(e.kind, Kind::Tray { sys: TraySys::Comm, .. })
}

fn sys_label(e: &Element) -> String {
    match &e.kind {
        Kind::Duct { sys, .. } => sys.name().to_string(),
        Kind::Pipe { sys, .. } => sys.name().to_string(),
        Kind::Tray { sys: TraySys::Comm, .. } => t("통신", "Communication").to_string(),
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
    let mut groups: std::collections::BTreeMap<(usize, Cat, bool), Vec<usize>> = Default::default();
    for (i, e) in proj.elements.iter().enumerate() {
        let c = e.cat();
        if matches!(c, Cat::Wall | Cat::Duct | Cat::Pipe | Cat::Tray) && e.ends().is_some() {
            groups.entry((e.level, c, join_comm(e))).or_default().push(i);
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

    for ((level, cat, _), idxs) in &groups {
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
    let mut groups: HashMap<(usize, Cat, bool), Vec<usize>> = HashMap::new();
    for (i, e) in proj.elements.iter().enumerate() {
        let c = e.cat();
        if matches!(c, Cat::Wall | Cat::Duct | Cat::Pipe | Cat::Tray) {
            groups.entry((e.level, c, join_comm(e))).or_default().push(i);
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

    for ((level, cat, _), idxs) in &groups {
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
                2 => p.add(lv, Kind::Tray { a, b, w, h: 100.0, z: 3000.0, sys: crate::model::TraySys::Power }),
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

/// One undo step: the elements (most edits), or the whole project and its file path
/// (a new model, an IFC, a file through MCP).
#[derive(Clone, Debug)]
pub enum UndoEntry {
    Quantity(Box<crate::cadqty::QuantityEdit>),
    Elements(Vec<Element>, u64),
    /// The project, its file path and the run record kept with it (item 2).
    Whole(Box<Project>, Option<std::path::PathBuf>, Option<std::sync::Arc<crate::autobim::RunRecord>>),
    /// Elements, storeys and the run record: a change that added, removed or changed a
    /// level (3, commands-15; 2c 3.1), a run on the current model, a deleted part. Undo
    /// leaves everything else as it is; what is on a storey goes and comes with it.
    Model(Box<ModelSnap>),
}

/// What a `Model` undo entry keeps (2c 3.1).
#[derive(Clone, Debug)]
pub struct ModelSnap {
    pub elements: Vec<Element>,
    pub levels: Vec<Level>,
    pub next_id: u64,
    /// Which views there are; of these and the next two only what is on a storey the
    /// other side does not have is put back (`ModelSnap::swap`).
    pub views: Vec<ViewDef>,
    pub underlays: crate::underlay::Underlays,
    pub cad_qty: Vec<crate::cadqty::CadQty>,
    pub run: Option<std::sync::Arc<crate::autobim::RunRecord>>,
    /// 2f 1: the run table goes with the storeys.
    pub table: crate::runtable::RunTable,
    /// Where the change adds or removes storeys (`LevelMap::at`; on top unless said).
    pub at: usize,
    /// Drawings and parts the change itself puts in or takes out.
    pub own: crate::undo::Own,
}

/// The state kept outside the project that a `Model` entry swaps with it.
pub struct UndoSide<'a> {
    pub cur_view: &'a mut usize,
    pub run: &'a mut Option<std::sync::Arc<crate::autobim::RunRecord>>,
}

impl ModelSnap {
    /// The model part of `p` and the run record, before a change that adds storeys on
    /// top or none (`at` says where otherwise).
    pub fn of(p: &Project, run: Option<std::sync::Arc<crate::autobim::RunRecord>>) -> ModelSnap {
        ModelSnap { elements: p.elements.clone(), levels: p.levels.clone(), next_id: p.next_id, views: p.views.clone(), underlays: p.underlays.clone(), cad_qty: p.cad_qty.clone(), run, table: p.run_table.clone(), at: p.levels.len(), own: Default::default() }
    }
}

impl Project {
    /// Take the model part of `from` (elements, storeys, next id) and keep this
    /// project's views and settings; views of storeys this project did not have are
    /// added (2c 3.1, 4.2), and the drawings the run linked: those after the `had` it
    /// started with (undo-1). Returns the step that undoes it; `run`: the record kept so far.
    pub fn take_model(&mut self, mut from: Project, had: usize, run: Option<std::sync::Arc<crate::autobim::RunRecord>>) -> UndoEntry {
        let mut undo = ModelSnap::of(self, run);
        let start = had.min(from.underlays.len());
        let new = from.underlays.split_off(start);
        undo.own.underlays = (self.underlays.len()..).zip(new.iter().cloned()).collect();
        for link in &new {
            // A third same-name link cannot change an already ambiguous source.
            // Freezing it to zero here would outlive model undo and make the
            // unchanged original file look different on reopen, dropping redo.
            let mut matches = self.underlays.iter().filter(|u| u.name == link.name && u.level == link.level);
            if matches.nth(1).is_none() {
                self.bind_old_quantities(&link.name, link.level);
            }
        }
        undo.capture_run_ids(self);
        self.underlays.extend(new);
        let old = self.levels.len();
        let added: Vec<ViewDef> = from.views.into_iter().filter(|v| v.level >= old).collect();
        self.elements = from.elements;
        self.levels = from.levels;
        self.next_id = from.next_id;
        self.run_table = from.run_table;
        self.views.extend(added);
        let n = self.levels.len();
        self.views.retain(|v| v.level < n);
        if self.views.is_empty() {
            self.make_default_views();
        }
        UndoEntry::Model(Box::new(undo))
    }

    /// Remove storey `i`; everything else that names a storey by number moves with
    /// `Project::renumber` (2c 3.2). The run record is the caller's
    /// (`RunRecord::without_level`).
    pub fn remove_level(&mut self, i: usize) {
        if i >= self.levels.len() {
            return;
        }
        self.renumber(&crate::undo::LevelMap::removed(self.levels.len(), i));
        self.levels.remove(i);
        if self.views.is_empty() && !self.levels.is_empty() {
            self.make_default_views();
        }
    }

    /// Elements, storeys and prices are the same (what a `현재 모델` run must start
    /// from, 2c 4.2).
    pub fn same_model(&self, other: &Project) -> bool {
        let j = |p: &Project| serde_json::to_string(&(&p.elements, &p.levels, &p.prices, &p.run_table)).ok();
        j(self) == j(other)
    }
}

/// 2e 1.2: the storey mark at the end of a storey name: `3F`, `3층`, `L3`, `B1`,
/// `B1F`, `BF1`, `P1`, `지하1층`, `PH1`, `R1`, `M2`, `옥탑1층`, or a bare number
/// after `Level`/`Floor` or alone. `head` is what comes before it (a building name).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StoreyMark<'a> {
    pub head: &'a str,
    pub pre: &'a str,
    /// 2g 2.1: the spaces between `pre` and the number (`지하 1층`)
    pub gap: &'a str,
    pub n: u32,
    pub suf: &'a str,
}

impl StoreyMark<'_> {
    /// Below ground: `B`, `BF`, `P` or `지하`.
    pub fn basement(&self) -> bool {
        ["B", "BF", "P", "지하"].iter().any(|p| self.pre.eq_ignore_ascii_case(p))
    }
    /// Penthouse, roof or mezzanine: the letters stay on the number (`PH101`, `M201`).
    pub fn special(&self) -> bool {
        ["PH", "R", "M", "옥탑", "중"].iter().any(|p| self.pre.eq_ignore_ascii_case(p))
    }
}

pub fn storey_mark(name: &str) -> Option<StoreyMark<'_>> {
    let t = name.trim_end();
    let e = t.rfind(|c: char| c.is_ascii_digit())? + 1;
    let suf = &t[e..];
    if !["", "F", "f", "층", "FL", "fl"].contains(&suf) {
        return None;
    }
    let s = t[..e].rfind(|c: char| !c.is_ascii_digit()).map_or(0, |k| k + t[k..].chars().next().map_or(1, char::len_utf8));
    let n: u32 = t[s..e].parse().ok()?;
    let whole = &t[..s];
    // the longest known prefix right before the number, not glued to another word; 2g
    // 2.1: spaces between it and the number are skipped (`지하 2층`, `B 1F`)
    let find = |before: &str| {
        ["지하", "옥탑", "중", "PH", "BF", "B", "P", "R", "M", "L"]
            .into_iter()
            .find(|p| before.len() >= p.len() && before.is_char_boundary(before.len() - p.len()) && before[before.len() - p.len()..].eq_ignore_ascii_case(p) && before[..before.len() - p.len()].chars().last().is_none_or(|c| !c.is_ascii_alphanumeric()))
            .map(|p| before.len() - p.len())
    };
    let trimmed = whole.trim_end();
    let (before, gap) = match find(whole) {
        Some(_) => (whole, ""),
        None if trimmed.len() < whole.len() && find(trimmed).is_some() => (trimmed, &whole[trimmed.len()..]),
        None => (whole, ""),
    };
    let pre = find(before).map_or("", |k| &before[k..]);
    let head = &before[..before.len() - pre.len()];
    if pre.is_empty() && suf.is_empty() {
        // a bare number: alone or after Level / Floor
        let w = head.trim_end();
        let word = w.rsplit(|c: char| c.is_whitespace()).next().unwrap_or("");
        if !(w.is_empty() || ["level", "floor", "storey", "lv"].contains(&word.to_ascii_lowercase().as_str())) || (!w.is_empty() && w.len() == head.len()) {
            return None;
        }
    } else if pre.is_empty() && head.chars().last().is_some_and(|c| c.is_ascii_alphabetic()) {
        // `Zone3F`: a word with a number in it, not a mark
        return None;
    }
    Some(StoreyMark { head, pre, gap, n, suf })
}

/// Name, height and storey height of every level.
fn level_keys(p: &Project) -> Vec<(String, u32, u32)> {
    p.levels.iter().map(|l| (l.name.clone(), l.elev.to_bits(), l.height.to_bits())).collect()
}

impl UndoEntry {
    /// The entry that undoes going from `before` to `after`: the elements, with the
    /// storeys and the run record when a level was added or changed; `None` when nothing
    /// changed. (The view shown is no part of a step any more; `planscript.rs` still
    /// gives it.)
    pub fn for_change(before: &Project, after: &Project, elements_changed: bool, _cur_view: usize, run: Option<std::sync::Arc<crate::autobim::RunRecord>>) -> Option<UndoEntry> {
        if level_keys(before) != level_keys(after) || before.views.len() != after.views.len() || before.run_table != after.run_table {
            Some(UndoEntry::Model(Box::new(ModelSnap::of(before, run))))
        } else if elements_changed {
            Some(UndoEntry::Elements(before.elements.clone(), before.next_id))
        } else {
            None
        }
    }

    /// Put the saved elements (and storeys, what is on them and the run record) into
    /// `proj` and `side` and return the entry that redoes it. A `Whole` entry swaps
    /// the whole project (its path and record are the caller's).
    pub(crate) fn try_swap_into(self, proj: &mut Project, side: UndoSide) -> Result<UndoEntry, UndoEntry> {
        Ok(match self {
            UndoEntry::Elements(els, nid) => {
                let cur = std::mem::replace(&mut proj.elements, els);
                let back = UndoEntry::Elements(cur, proj.next_id);
                proj.next_id = nid;
                back
            }
            UndoEntry::Quantity(mut e) => {
                if !e.swap(proj) { return Err(UndoEntry::Quantity(e)); }
                UndoEntry::Quantity(e)
            }
            UndoEntry::Model(s) => UndoEntry::Model(Box::new(s.swap(proj, side))),
            UndoEntry::Whole(p, f, r) => {
                let cur = std::mem::replace(proj, *p);
                UndoEntry::Whole(Box::new(cur), f, r)
            }
        })
    }

    #[cfg(test)]
    pub fn swap_into(self, proj: &mut Project, side: UndoSide) -> UndoEntry {
        self.try_swap_into(proj, side).expect("test model step must be applicable")
    }
}

/// `v` clamped to `lo..=hi`; when the range is empty (`lo > hi`, a part smaller than
/// its margins) the middle of the two, so it never panics like `f32::clamp`.
/// A CSV text cell: quoted (inner quotes doubled) when it holds a comma, quote or line
/// break, so every row keeps the header's column count (deliverables-8).
pub fn csv_text(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Stage 5 O12: every CSV file a person opens is made here. It starts with
/// U+FEFF so a spreadsheet reads it as UTF-8; each cell is written by
/// [`csv_text`] (quoted when it holds a comma, quote or line break); each row
/// ends with a line feed. Rows may be shorter than the header (a sheet with
/// sections); callers keep the header's width where the file is one table.
pub fn csv_file(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut out = String::from('\u{FEFF}');
    out.push_str(&headers.iter().map(|h| csv_text(h)).collect::<Vec<_>>().join(","));
    out.push('\n');
    for r in rows {
        out.push_str(&r.iter().map(|c| csv_text(c)).collect::<Vec<_>>().join(","));
        out.push('\n');
    }
    out
}

/// The records of CSV text made of [`csv_text`] cells (quotes, doubled quotes
/// and line breaks in quotes), for writers whose rows are formatted as text
/// before [`csv_file`] writes the file. A leading U+FEFF is skipped.
pub fn csv_records(text: &str) -> Vec<Vec<String>> {
    let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
    let mut out = vec![];
    let mut row: Vec<String> = vec![];
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    let mut any = false;
    while let Some(c) = chars.next() {
        match (quoted, c) {
            (true, '"') if chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            (true, '"') => quoted = false,
            (true, _) => cell.push(c),
            (false, '"') if cell.is_empty() => quoted = true,
            (false, ',') => {
                row.push(std::mem::take(&mut cell));
                any = true;
            }
            (false, '\n') => {
                if any || !cell.is_empty() {
                    row.push(std::mem::take(&mut cell));
                }
                out.push(std::mem::take(&mut row));
                any = false;
            }
            (false, _) => cell.push(c),
        }
    }
    if any || !cell.is_empty() {
        row.push(cell);
        out.push(row);
    }
    out
}

pub fn clamp_mid(v: f32, lo: f32, hi: f32) -> f32 {
    if lo > hi {
        (lo + hi) * 0.5
    } else {
        v.max(lo).min(hi)
    }
}

/// Common file boundary for the editor, MCP, CLI and revisions.
pub const RUN_WARNING:&str="실행 기록을 읽지 못함. 다른 이름으로 저장하세요.";
pub fn read_project(bytes: &[u8]) -> Result<Project,String>{
    let (p,lost)=read_project_report(bytes)?;
    if lost {eprintln!("{RUN_WARNING}");}
    Ok(p)
}
pub fn read_project_report(bytes:&[u8])->Result<(Project,bool),String>{
    let bytes=bytes.strip_prefix(&[239,187,191]).unwrap_or(bytes);
    let (p,lost)=match serde_json::from_slice(bytes){
        Ok(p)=>(p,false),
        Err(e)=>{
            let mut v:serde_json::Value=serde_json::from_slice(bytes).map_err(|_|e.to_string())?;
            let table=v.as_object_mut().and_then(|o|o.remove("run_table")).ok_or_else(||e.to_string())?;
            if serde_json::from_value::<crate::runtable::RunTable>(table).is_ok(){return Err(e.to_string());}
            (serde_json::from_value(v).map_err(|_|e.to_string())?,true)
        }
    };
    let mut p:Project=p;
    // Stage 5 O1: a file saved before the project GUID gets one from its bytes,
    // the same every time this file is opened.
    if p.guid.is_empty(){p.guid=crate::openbim::ifc_guid_from_bytes(bytes);}
    p.prune_ifc_guids();
    crate::app::prepare_editor_project(p).map(|p|(p,lost))
}
