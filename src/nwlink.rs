//! Navisworks models linked into a project: which elements are in them, what they are, where
//! they stand and which of them are shown.
//!
//! The reader (`nwd`) only knows trees, properties and triangles. Here the tree becomes a
//! list of elements - one duct, one wall, one pump - with the values people count by.

use crate::cad::{layer_role, LayerRole};
use crate::i18n::t;
use crate::model::{DuctSys, PipeSys, Project};
use crate::nwd::{self, FxMap, NwModel, NONE, PV};
use crate::platform::Job;
use crate::raster::{Part, BUILDING, SERVICE};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// A linked model as stored in the project file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NwLink {
    pub path: String,
    pub name: String,
    /// millimetres per unit of the file
    pub unit_mm: f64,
    /// model position (mm) of the file's origin
    pub offset: [f64; 3],
    #[serde(default)]
    pub rot_deg: f64,
    #[serde(default = "yes")]
    pub visible: bool,
    /// shown in the plans too
    #[serde(default = "yes")]
    pub plan: bool,
    /// height above the level at which plans cut through the building (mm)
    #[serde(default = "cut_height")]
    pub cut: f32,
    /// grey ducts, pipes and trays get the colour of their system
    #[serde(default = "yes")]
    pub systems: bool,
    /// what was turned into elements of the project is no longer shown in the link
    #[serde(default = "yes")]
    pub replace: bool,
    /// what was hidden in Navisworks when the file was saved is hidden here too
    #[serde(default = "yes")]
    pub file_hidden: bool,
    /// what is not shown: "kind:rooms", or places in the tree (names joined by [`SEP`])
    #[serde(default)]
    pub hidden: Vec<String>,
    /// elements that are in the model twice at the same place count twice in the quantities
    #[serde(default)]
    pub twins: bool,
}

fn yes() -> bool {
    true
}
fn cut_height() -> f32 {
    1200.0
}

/// Between the names in the path of a node.
pub const SEP: char = '\u{1f}';

// ---------------------------------------------------------------------------
// what an element is
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Duct,
    DuctFitting,
    DuctAccessory,
    Terminal,
    Pipe,
    PipeFitting,
    PipeAccessory,
    Sprinkler,
    Plumbing,
    Tray,
    TrayFitting,
    Conduit,
    ConduitFitting,
    Equip,
    Panel,
    Device,
    Light,
    Insulation,
    Wall,
    Curtain,
    Door,
    Window,
    Column,
    Beam,
    /// Steel plates, gratings and panels
    Plate,
    /// Bolts, nuts and washers of steel work
    Bolt,
    Foundation,
    Floor,
    Ceiling,
    Roof,
    Stair,
    Rebar,
    Furniture,
    Site,
    Other,
    Room,
    /// Centre lines, levels, room borders: help for drawing, nothing to build
    Helper,
}

impl Kind {
    pub const ALL: [Kind; 37] = [
        Kind::Duct,
        Kind::DuctFitting,
        Kind::DuctAccessory,
        Kind::Terminal,
        Kind::Pipe,
        Kind::PipeFitting,
        Kind::PipeAccessory,
        Kind::Sprinkler,
        Kind::Plumbing,
        Kind::Tray,
        Kind::TrayFitting,
        Kind::Conduit,
        Kind::ConduitFitting,
        Kind::Equip,
        Kind::Panel,
        Kind::Device,
        Kind::Light,
        Kind::Insulation,
        Kind::Wall,
        Kind::Curtain,
        Kind::Door,
        Kind::Window,
        Kind::Column,
        Kind::Beam,
        Kind::Plate,
        Kind::Bolt,
        Kind::Foundation,
        Kind::Floor,
        Kind::Ceiling,
        Kind::Roof,
        Kind::Stair,
        Kind::Rebar,
        Kind::Furniture,
        Kind::Site,
        Kind::Other,
        Kind::Room,
        Kind::Helper,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Duct => t("덕트", "Ducts"),
            Kind::DuctFitting => t("덕트 피팅", "Duct fittings"),
            Kind::DuctAccessory => t("덕트 부속품", "Duct accessories"),
            Kind::Terminal => t("공기 터미널", "Air terminals"),
            Kind::Pipe => t("배관", "Pipes"),
            Kind::PipeFitting => t("배관 피팅", "Pipe fittings"),
            Kind::PipeAccessory => t("배관 부속품", "Pipe accessories"),
            Kind::Sprinkler => t("스프링클러", "Sprinklers"),
            Kind::Plumbing => t("위생기구", "Plumbing fixtures"),
            Kind::Tray => t("케이블 트레이", "Cable trays"),
            Kind::TrayFitting => t("케이블 트레이 피팅", "Cable tray fittings"),
            Kind::Conduit => t("전선관", "Conduits"),
            Kind::ConduitFitting => t("전선관 피팅", "Conduit fittings"),
            Kind::Equip => t("기계 장비", "Mechanical equipment"),
            Kind::Panel => t("전기 장비", "Electrical equipment"),
            Kind::Device => t("전기 기구", "Electrical devices"),
            Kind::Light => t("조명기구", "Lighting fixtures"),
            Kind::Insulation => t("보온재", "Insulation"),
            Kind::Wall => t("벽", "Walls"),
            Kind::Curtain => t("커튼월", "Curtain walls"),
            Kind::Door => t("문", "Doors"),
            Kind::Window => t("창", "Windows"),
            Kind::Column => t("기둥", "Columns"),
            Kind::Beam => t("보", "Beams and framing"),
            Kind::Plate => t("판재·그레이팅", "Plates and gratings"),
            Kind::Bolt => t("볼트", "Bolts"),
            Kind::Foundation => t("기초", "Foundations"),
            Kind::Floor => t("바닥", "Floors"),
            Kind::Ceiling => t("천장", "Ceilings"),
            Kind::Roof => t("지붕", "Roofs"),
            Kind::Stair => t("계단·난간", "Stairs and railings"),
            Kind::Rebar => t("철근", "Rebar"),
            Kind::Furniture => t("가구", "Furniture"),
            Kind::Site => t("대지", "Site"),
            Kind::Other => t("기타", "Other"),
            Kind::Room => t("룸·공간", "Rooms and spaces"),
            Kind::Helper => t("보조선·레벨·점검 공간", "Helper lines, levels, spaces"),
        }
    }

    /// Name in the project file.
    pub fn key(self) -> String {
        format!("kind:{self:?}").to_lowercase()
    }

    /// Ducts, pipes, electrical things: plans show them for the whole storey.
    pub fn is_service(self) -> bool {
        self <= Kind::Insulation
    }

    /// From the name of a Revit category, in English or Korean.
    fn of_category(s: &str) -> Option<Kind> {
        let s = s.trim().to_lowercase();
        let has = |w: &[&str]| w.iter().any(|w| s.contains(w));
        if s.starts_with('<') || has(&["separation", "center line", "centerline", "중심선", "구분"]) || ["lines", "levels", "grids", "선", "레벨", "그리드", "reference planes", "참조 평면", "scope boxes", "views", "cameras", "카메라"].contains(&s.as_str()) {
            return Some(Kind::Helper);
        }
        if has(&["insulation", "lining", "단열재", "보온", "라이닝"]) && has(&["duct", "pipe", "덕트", "배관"]) {
            return Some(Kind::Insulation);
        }
        let fitting = has(&["fitting", "피팅", "부속"]) && !has(&["액세서리", "accessor"]);
        let accessory = has(&["accessor", "액세서리", "부속품"]);
        Some(if has(&["cable tray", "케이블 트레이"]) {
            if fitting { Kind::TrayFitting } else { Kind::Tray }
        } else if has(&["conduit", "전선관"]) {
            if fitting { Kind::ConduitFitting } else { Kind::Conduit }
        } else if has(&["air terminal", "공기 터미널", "에어 터미널", "공조 터미널"]) {
            Kind::Terminal
        } else if has(&["duct", "덕트"]) {
            if accessory {
                Kind::DuctAccessory
            } else if fitting {
                Kind::DuctFitting
            } else {
                Kind::Duct
            }
        } else if has(&["pipe", "배관", "파이프"]) {
            if accessory {
                Kind::PipeAccessory
            } else if fitting {
                Kind::PipeFitting
            } else {
                Kind::Pipe
            }
        } else if has(&["sprinkler", "스프링클러"]) {
            Kind::Sprinkler
        } else if has(&["plumbing", "위생", "배관 설비"]) {
            Kind::Plumbing
        } else if has(&["mechanical equipment", "mechanical control", "기계 장비", "기계 설비"]) {
            Kind::Equip
        } else if has(&["electrical equipment", "전기 장비", "전기 시설물"]) {
            Kind::Panel
        } else if has(&["lighting fixture", "조명설비", "조명 설비", "조명기구", "조명 기구", "조명 시설물"]) {
            Kind::Light
        } else if has(&["electrical fixture", "lighting device", "device", "전기 설비", "전기 기구", "조명 장치", "장치"]) {
            Kind::Device
        } else if has(&["curtain", "커튼"]) {
            Kind::Curtain
        } else if has(&["wall sweep", "walls", "벽"]) {
            Kind::Wall
        } else if has(&["door"]) || s == "문" {
            Kind::Door
        } else if has(&["window", "창"]) {
            Kind::Window
        } else if has(&["column", "기둥"]) {
            Kind::Column
        } else if has(&["rebar", "reinforcement", "철근", "보강"]) {
            Kind::Rebar
        } else if has(&["foundation", "기초"]) {
            Kind::Foundation
        } else if has(&["framing", "truss", "stiffener", "beam", "structural connection", "프레임", "트러스", "보강재", "골조", "가새"]) {
            Kind::Beam
        } else if has(&["railing", "stair", "ramp", "landing", "runs", "supports", "baluster", "난간", "계단", "경사로"]) {
            Kind::Stair
        } else if has(&["floor", "slab edge", "바닥"]) {
            Kind::Floor
        } else if has(&["ceiling", "천장"]) {
            Kind::Ceiling
        } else if has(&["roof", "gutter", "fascia", "soffit", "지붕", "홈통", "처마"]) {
            Kind::Roof
        } else if s == "rooms" || s == "spaces" || s == "areas" || has(&["룸", "공간", "hvac zone"]) || s == "실" {
            Kind::Room
        } else if has(&["furniture", "casework", "specialty", "가구", "케이스워크", "수납장", "특수"]) {
            Kind::Furniture
        } else if has(&["topography", "toposolid", "site", "planting", "parking", "pads", "entourage", "지형", "대지", "조경", "식재", "주차", "점경", "수목"]) {
            Kind::Site
        } else {
            return None;
        })
    }

    /// From Revit's own number of the category (only newer files have it).
    fn of_number(n: i64) -> Option<Kind> {
        Some(match n {
            -2008000 | -2008020 | -2008193 => Kind::Duct,
            -2008010 => Kind::DuctFitting,
            -2008016 => Kind::DuctAccessory,
            -2008013 => Kind::Terminal,
            -2008044 | -2008050 | -2008161 => Kind::Pipe,
            -2008049 => Kind::PipeFitting,
            -2008055 => Kind::PipeAccessory,
            -2008099 => Kind::Sprinkler,
            -2001160 => Kind::Plumbing,
            -2008130 => Kind::Tray,
            -2008126 => Kind::TrayFitting,
            -2008132 => Kind::Conduit,
            -2008128 => Kind::ConduitFitting,
            -2001140 => Kind::Equip,
            -2001040 => Kind::Panel,
            -2001060 | -2008087 | -2008083 | -2008081 | -2008085 | -2008079 | -2008077 | -2008075 => Kind::Device,
            -2001120 => Kind::Light,
            -2008122 | -2008123 | -2008124 => Kind::Insulation,
            -2000011 => Kind::Wall,
            -2000170 | -2000171 => Kind::Curtain,
            -2000023 => Kind::Door,
            -2000014 => Kind::Window,
            -2000100 | -2001330 => Kind::Column,
            -2001320 => Kind::Beam,
            -2001300 => Kind::Foundation,
            -2000032 => Kind::Floor,
            -2000038 => Kind::Ceiling,
            -2000035 => Kind::Roof,
            -2000120 | -2000126 | -2000180 => Kind::Stair,
            -2009000 => Kind::Rebar,
            -2000080 | -2001000 | -2001350 => Kind::Furniture,
            -2001340 | -2001260 | -2001360 | -2001180 => Kind::Site,
            -2000160 | -2003600 | -2003200 => Kind::Room,
            -2000051 | -2000240 | -2000220 => Kind::Helper,
            _ => return None,
        })
    }

    /// From the names of a layer and a block.
    fn of_names(layer: &str, block: &str) -> Kind {
        for n in [block, layer] {
            let k = match layer_role(n) {
                LayerRole::Duct => Kind::Duct,
                LayerRole::Pipe => Kind::Pipe,
                LayerRole::Sprinkler => Kind::Sprinkler,
                LayerRole::Tray => Kind::Tray,
                LayerRole::Terminal => Kind::Terminal,
                LayerRole::Light => Kind::Light,
                LayerRole::Panel => Kind::Panel,
                LayerRole::Equip => Kind::Equip,
                LayerRole::Column => Kind::Column,
                LayerRole::Door => Kind::Door,
                LayerRole::Window => Kind::Window,
                LayerRole::Wall => Kind::Wall,
                LayerRole::Room | LayerRole::Note | LayerRole::Other => Kind::Other,
            };
            if k != Kind::Other {
                return k;
            }
        }
        Kind::Other
    }
}

/// The air system a text speaks of ("Supply Air", "급기 1", "EA-3").
pub fn duct_sys(s: &str) -> Option<DuctSys> {
    let l = s.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| l.contains(w));
    if has(&["exhaust", "배기", "배연", "smoke"]) {
        Some(DuctSys::Exhaust)
    } else if has(&["return", "환기", "리턴", "relief", "extract"]) {
        Some(DuctSys::Return)
    } else if has(&["supply", "급기", "공급", "outside air", "outdoor", "fresh", "외기"]) {
        Some(DuctSys::Supply)
    } else {
        let word = |w: &[&str]| l.split(|c: char| !c.is_alphabetic()).any(|x| w.contains(&x));
        if word(&["ea", "eag", "kea", "tea"]) {
            Some(DuctSys::Exhaust)
        } else if word(&["ra", "rag"]) {
            Some(DuctSys::Return)
        } else if word(&["sa", "sag", "oa"]) {
            Some(DuctSys::Supply)
        } else {
            None
        }
    }
}

/// The pipe system a text speaks of ("Domestic Cold Water", "소화", "CHWR").
pub fn pipe_sys(s: &str) -> Option<PipeSys> {
    let l = s.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| l.contains(w));
    let word = |w: &[&str]| l.split(|c: char| !c.is_alphabetic()).any(|x| w.contains(&x));
    Some(if has(&["fire", "sprinkler", "소화", "스프링클러", "hydrant"]) || word(&["fp", "sp"]) {
        PipeSys::Fire
    } else if has(&["sanit", "vent", "waste", "storm", "drain", "condens", "sewer", "soil", "오수", "배수", "통기", "우수", "잡배수", "응축", "하수"]) || word(&["ss", "sd"]) {
        PipeSys::Sanitary
    } else if has(&["return", "환수", "리턴"]) || word(&["chwr", "hwr", "cwr", "hhwr", "cdwr"]) {
        PipeSys::HwReturn
    } else if has(&["domestic hot", "급탕"]) || word(&["dhw"]) {
        PipeSys::HotWater
    } else if has(&["domestic", "cold water", "급수", "potable", "상수"]) || word(&["dcw"]) {
        PipeSys::ColdWater
    } else if has(&["hydronic", "supply", "chilled", "heating", "hot water", "냉수", "온수", "냉온수", "공급"]) || word(&["chws", "hws", "cws", "hhws", "cdws"]) {
        PipeSys::HwSupply
    } else {
        return None;
    })
}

// ---------------------------------------------------------------------------
// the elements of a file
// ---------------------------------------------------------------------------

/// Where the properties of an element come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Src {
    Revit,
    /// AVEVA E3D or PDMS
    Plant,
    Ifc,
    /// A drawing or another program: layers and blocks
    Other,
}

/// One element. The texts are numbers in the model's book, 0 when there is none.
/// Lengths in mm, areas in mm², volumes in mm³, weights in kg; 0 when the file does not say.
#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub node: u32,
    pub kind: Kind,
    pub src: Src,
    pub category: u32,
    pub family: u32,
    pub typ: u32,
    pub size: u32,
    pub level: u32,
    pub system: u32,
    pub mark: u32,
    pub flow: u32,
    /// Number of the element in Revit
    pub id: i64,
    pub len: f64,
    pub area: f64,
    pub vol: f64,
    pub kg: f64,
    /// Pieces: `Info::order[first..first + count]`
    pub first: u32,
    pub count: u32,
}

/// What is known about a file apart from where it stands.
pub struct Info {
    pub items: Vec<Item>,
    /// Numbers of the model's pieces, one element after the other
    pub order: Vec<u32>,
    /// Storeys: name and height (mm from the file's origin), lowest first
    pub levels: Vec<(String, f64)>,
    /// How far the shapes lie above the heights Revit gives their levels (mm, already added
    /// to `levels`). Revit measures a level from the project's base point, but a model
    /// exported in survey coordinates is measured from the survey point.
    pub lift: f64,
    /// How many elements of each kind
    pub kinds: BTreeMap<Kind, usize>,
    /// The elements come from Revit with their categories and properties
    pub revit: bool,
}

/// A file that was read.
pub struct Loaded {
    pub m: NwModel,
    pub info: Info,
    /// See `measures()`
    pub measured: OnceLock<Vec<crate::nwqty::Measure>>,
    /// See `body()`
    body: OnceLock<([f64; 3], [f64; 3])>,
    /// See `ground()`
    ground: OnceLock<f64>,
    /// See `twins()`
    twins: OnceLock<Vec<u32>>,
}

/// A property of Revit that matters here.
#[derive(Clone, Copy, PartialEq)]
enum Want {
    No,
    Name,
    Type,
    Family,
    Category,
    CategoryId,
    Id,
    Length,
    Area,
    Volume,
    Size,
    Level,
    System,
    SystemClass,
    Mark,
    Flow,
    Elevation,
    Diameter,
}

fn want(internal: &str) -> Want {
    match internal {
        "LcRevitPropertyElementName" => Want::Name,
        "LcRevitPropertyElementType" => Want::Type,
        "LcRevitPropertyElementFamily" => Want::Family,
        "LcRevitPropertyElementCategory" => Want::Category,
        "LcRevitPropertyElementCategoryId" => Want::CategoryId,
        "LcRevitPropertyElementId" => Want::Id,
        "lcldrevit_parameter_-1004005" => Want::Length,
        "lcldrevit_parameter_-1012805" | "lcldrevit_parameter_-1114120" => Want::Area,
        "lcldrevit_parameter_-1012806" => Want::Volume,
        "lcldrevit_parameter_-1114240" => Want::Size,
        "lcldrevit_parameter_-1114000" | "lcldrevit_parameter_-1001352" | "lcldrevit_parameter_-1002062" | "lcldrevit_parameter_-1001107" | "lcldrevit_parameter_-1001365" | "lcldrevit_parameter_-1008000" => Want::Level,
        "lcldrevit_parameter_-1140333" | "lcldrevit_parameter_-1140334" => Want::System,
        "lcldrevit_parameter_-1140325" => Want::SystemClass,
        "lcldrevit_parameter_-1001203" => Want::Mark,
        "lcldrevit_parameter_-1013405" | "lcldrevit_parameter_-1140213" => Want::Flow,
        "lcldrevit_parameter_-1007102" => Want::Elevation,
        "lcldrevit_parameter_-1140225" => Want::Diameter,
        _ => Want::No,
    }
}

/// `Level "Level 1", #311` → `Level 1`
fn quoted(s: &str) -> &str {
    let Some(a) = s.find('"') else { return s };
    let rest = &s[a + 1..];
    let end = rest.rfind("\", #").or_else(|| rest.rfind('"')).unwrap_or(rest.len());
    &rest[..end]
}

/// Does this node only sort others (a file, a layer, a category)?
fn sorts(n: &nwd::Node) -> bool {
    n.tag == 32 || n.flags & 0x8_0000 != 0
}

/// Texts found while reading, kept until the book may be changed.
#[derive(Clone)]
struct Draft {
    kind: Option<Kind>,
    src: Src,
    texts: [Option<Txt>; 8],
    id: i64,
    len: f64,
    area: f64,
    vol: f64,
    kg: f64,
}

impl Default for Draft {
    fn default() -> Draft {
        Draft { kind: None, src: Src::Other, texts: Default::default(), id: 0, len: 0.0, area: 0.0, vol: 0.0, kg: 0.0 }
    }
}

/// A text of the book, or one to be put in.
#[derive(Clone)]
pub(crate) enum Txt {
    Old(u32),
    New(String),
}

const CATEGORY: usize = 0;
const FAMILY: usize = 1;
const TYPE: usize = 2;
const SIZE: usize = 3;
const LEVEL: usize = 4;
const SYSTEM: usize = 5;
const MARK: usize = 6;
const FLOW: usize = 7;

impl Loaded {
    pub fn read(d: &[u8]) -> Result<Loaded, nwd::NwErr> {
        let mut m = nwd::load(d)?;
        let info = elements(&mut m);
        if m.warns.contains(&nwd::Warn::Units) && units_line_up(&m, &info) {
            m.warns.retain(|w| *w != nwd::Warn::Units);
        }
        Ok(Loaded { m, info, measured: OnceLock::new(), body: OnceLock::new(), ground: OnceLock::new(), twins: OnceLock::new() })
    }

    /// Elements that are in the model twice at the same place: for each element the one it is
    /// a copy of, or NONE. A model put in twice, or the same steel from a plant program and
    /// from a steel program; the quantities count such things once.
    pub fn twins(&self) -> &[u32] {
        self.twins.get_or_init(|| twins_of(self))
    }

    /// How many elements are copies of others.
    pub fn twin_count(&self) -> usize {
        self.twins().iter().filter(|t| **t != NONE).count()
    }

    /// Box of an element in the file's units; None for one without shapes.
    pub fn item_box(&self, it: &Item) -> Option<([f64; 3], [f64; 3])> {
        item_box(&self.m, &self.info.order, it)
    }

    /// The box around the building in the file's units: things that lie far away from all the
    /// others (a stray object, a part placed by mistake kilometres off) would make it tiny in
    /// the views. The ground around it counts only when there is nothing else.
    pub fn body(&self) -> ([f64; 3], [f64; 3]) {
        *self.body.get_or_init(|| {
            let mm = self.unit_mm();
            let of = |ground: bool| {
                let boxes: Vec<_> = self.info.items.iter().filter(|it| ground || !matches!(it.kind, Kind::Site | Kind::Room | Kind::Helper)).filter_map(|it| self.item_box(it)).collect();
                main_part(&boxes, STRAY / mm)
            };
            of(false).or_else(|| of(true)).unwrap_or((self.m.lo, self.m.hi))
        })
    }

    /// The height (file units) the model stands on when it has no levels: the foot of most of
    /// it, not that of a pit or of something lying below the rest.
    pub fn ground(&self) -> f64 {
        *self.ground.get_or_init(|| {
            let lowest = self.body().0[2];
            let mut z: Vec<f64> = self.info.items.iter().filter(|it| !matches!(it.kind, Kind::Site | Kind::Room | Kind::Helper)).filter_map(|it| self.item_box(it)).map(|b| b.0[2]).collect();
            if z.len() < 50 {
                return lowest;
            }
            let k = z.len() / 50;
            z.select_nth_unstable_by(k, f64::total_cmp);
            z[k].max(lowest)
        })
    }

    pub fn text(&self, i: u32) -> &str {
        self.m.book.s(i)
    }

    /// The element a node belongs to, or the elements inside it: a range of numbers.
    pub fn items_in(&self, node: u32) -> std::ops::Range<usize> {
        let it = &self.info.items;
        let end = self.m.nodes.get(node as usize).map(|n| n.end).unwrap_or(node + 1);
        let a = it.partition_point(|i| i.node < node);
        let b = it.partition_point(|i| i.node < end);
        if a == b && a > 0 && self.m.nodes[it[a - 1].node as usize].end > node {
            return a - 1..a; // inside an element
        }
        a..b
    }

    /// "Rectangular Duct : 600×400", "3D Solid"
    pub fn label(&self, i: usize) -> String {
        let Some(it) = self.info.items.get(i) else { return String::new() };
        let mut parts: Vec<&str> = vec![];
        for s in [it.family, it.typ, it.size] {
            let s = self.text(s);
            if !s.is_empty() && !parts.contains(&s) {
                parts.push(s);
            }
        }
        if parts.is_empty() {
            parts.push(self.m.name(it.node));
        }
        parts.join(" : ")
    }

    /// The colour of the system an element belongs to, as the program's own ducts and pipes have it.
    pub fn system_colour(&self, it: &Item) -> Option<[u8; 3]> {
        let s = self.text(it.system);
        let c = match it.kind {
            Kind::Duct | Kind::DuctFitting | Kind::DuctAccessory | Kind::Terminal => duct_sys(s)?.solid(),
            Kind::Pipe | Kind::PipeFitting | Kind::PipeAccessory => pipe_sys(s)?.color(),
            Kind::Sprinkler => return Some([0xE0, 0x30, 0x30]),
            Kind::Tray | Kind::TrayFitting | Kind::Conduit | Kind::ConduitFitting => return Some([0xE8, 0xB0, 0x6C]),
            _ => return None,
        };
        Some([c.r(), c.g(), c.b()])
    }

    /// Millimetres of the file's unit, or the likeliest one when the file does not say.
    pub fn unit_mm(&self) -> f64 {
        self.m.unit_mm.unwrap_or_else(|| guess_unit([0, 1, 2].map(|k| self.m.hi[k] - self.m.lo[k])))
    }

    /// Path of a node as stored in the project.
    pub fn path_of(&self, node: u32) -> String {
        let mut names = vec![];
        let mut n = node;
        while n != 0 && n != NONE {
            let x = &self.m.nodes[n as usize];
            // several with the same name side by side: say which
            let mut before = 0;
            for c in self.m.children(x.parent) {
                if c == n {
                    break;
                }
                if self.m.nodes[c as usize].name == x.name {
                    before += 1;
                }
            }
            let name = self.text(x.name);
            names.push(if before > 0 { format!("{name}#{before}") } else { name.to_string() });
            n = x.parent;
        }
        names.reverse();
        names.join(&SEP.to_string())
    }

    pub fn node_at(&self, path: &str) -> Option<u32> {
        let mut n = 0;
        for name in path.split(SEP) {
            let (plain, before) = match name.rsplit_once('#') {
                Some((p, k)) => match k.parse::<usize>() {
                    Ok(k) => (p, k),
                    Err(_) => (name, 0),
                },
                None => (name, 0),
            };
            // a name may end in "#3" by itself
            let mut found = self.m.children(n).filter(|c| self.m.name(*c) == plain).nth(before);
            if found.is_none() {
                found = self.m.children(n).find(|c| self.m.name(*c) == name);
            }
            n = found?;
        }
        Some(n)
    }

    /// The topmost nodes that are hidden in the file itself.
    pub fn hidden_in_file(&self) -> Vec<u32> {
        let mut out = vec![];
        let mut i = 1;
        while let Some(n) = self.m.nodes.get(i) {
            if n.hidden() {
                out.push(i as u32);
                i = n.end as usize;
            } else {
                i += 1;
            }
        }
        out
    }
}

/// The unit that gives a model a size like a building: the file does not say.
fn guess_unit(size: [f64; 3]) -> f64 {
    let most = size[0].max(size[1]).max(size[2]);
    if most <= 0.0 {
        return 1.0;
    }
    let far = |u: f64| (most * u / 30_000.0).ln().abs();
    [1.0, 1000.0, 25.4, 304.8, 10.0].into_iter().min_by(|a, b| far(*a).total_cmp(&far(*b))).unwrap_or(1.0)
}

fn elements(m: &mut NwModel) -> Info {
    let n = m.nodes.len();
    // plant and IFC models only have plain groups: their types say what holds things
    let types = crate::nwplant::Types::read(m);
    let pkeys = if types.any { crate::nwplant::keys(m) } else { vec![] };
    // the element of every node: the first node on the way down that is a thing of its own
    let mut of = vec![NONE; n];
    for i in 1..n {
        let x = &m.nodes[i];
        let up = of.get(x.parent as usize).copied().unwrap_or(NONE);
        of[i] = if up != NONE {
            up
        } else if sorts(x) || types.any && types.role(i as u32) == crate::nwplant::Role::Holds {
            NONE
        } else {
            i as u32
        };
    }
    let own = |f: &nwd::Frag| of[f.node as usize].min(f.node);
    let mut order: Vec<u32> = (0..m.frags.len() as u32).collect();
    order.sort_by_key(|i| {
        let f = &m.frags[*i as usize];
        (own(f), f.node, *i)
    });

    let wants: Vec<Want> = (0..m.book.key_count()).map(|k| want(m.book.internal(k as u32))).collect();
    let element_tab = m.book.find("LcRevitData_Element").unwrap_or(NONE);
    let type_tab = m.book.find("LcRevitData_Type").unwrap_or(NONE);
    let unit = m.unit_mm.unwrap_or(1.0);

    let mut drafts: Vec<(u32, u32, u32, Draft)> = vec![];
    let mut revit = false;
    let mut i = 0;
    while i < order.len() {
        let node = own(&m.frags[order[i] as usize]);
        let first = i;
        while i < order.len() && own(&m.frags[order[i] as usize]) == node {
            i += 1;
        }
        let mut d = Draft::default();
        let mut known = false;
        let mut class = None;
        let mut level = 0;
        for tab in m.node_tabs(node) {
            let of_type = m.book.tabs[*tab as usize].internal == type_tab;
            if m.book.tabs[*tab as usize].internal != element_tab && !of_type {
                continue;
            }
            for p in m.book.tab_props(*tab) {
                let w = wants[p.key as usize];
                if w == Want::No || of_type && !matches!(w, Want::Name | Want::Diameter) {
                    continue;
                }
                known |= !of_type;
                let text = |i: u32| {
                    let s = m.book.s(i);
                    let q = quoted(s);
                    if q.len() == s.len() { Txt::Old(i) } else { Txt::New(q.to_string()) }
                };
                match (w, p.v) {
                    (Want::Category, PV::Str(s)) => d.texts[CATEGORY] = Some(Txt::Old(s)),
                    (Want::Family, PV::Str(s)) => d.texts[FAMILY] = Some(Txt::Old(s)),
                    (Want::Type, PV::Str(s)) => d.texts[TYPE] = Some(Txt::Old(s)),
                    (Want::Name, PV::Str(s)) if d.texts[TYPE].is_none() => d.texts[TYPE] = Some(Txt::Old(s)),
                    (Want::CategoryId, PV::Int(v)) => d.kind = d.kind.or(Kind::of_number(v)),
                    (Want::Id, PV::Int(v)) => d.id = v,
                    (Want::Length, PV::Len(v)) => d.len = v * unit,
                    (Want::Area, PV::Area(v)) => d.area = v * unit * unit,
                    (Want::Volume, PV::Vol(v)) => d.vol = v * unit * unit * unit,
                    (Want::Size, PV::Str(s)) => d.texts[SIZE] = Some(Txt::New(tidy_size(m.book.s(s)))),
                    // the level it stands on comes before the one it is listed under
                    (Want::Level, PV::Str(s)) => {
                        let rank = match m.book.internal(p.key) {
                            "lcldrevit_parameter_-1114000" => 4,
                            "lcldrevit_parameter_-1001352" | "lcldrevit_parameter_-1001107" | "lcldrevit_parameter_-1008000" => 3,
                            _ => 1,
                        };
                        let name = quoted(m.book.s(s));
                        if rank > level && !name.is_empty() && !name.starts_with('<') {
                            level = rank;
                            d.texts[LEVEL] = Some(text(s));
                        }
                    }
                    (Want::System, PV::Str(s)) => d.texts[SYSTEM] = Some(text(s)),
                    (Want::SystemClass, PV::Str(s)) => class = Some(s),
                    (Want::Mark, PV::Str(s)) => d.texts[MARK] = Some(Txt::Old(s)),
                    (Want::Flow, PV::Str(s)) => d.texts[FLOW] = Some(Txt::Old(s)),
                    _ => {}
                }
            }
        }
        if d.texts[SYSTEM].is_none() {
            d.texts[SYSTEM] = class.map(Txt::Old);
        }
        let x = m.nodes[node as usize];
        let plant = if known || !types.any { None } else { types.element(m, node) };
        if known {
            revit = true;
            d.src = Src::Revit;
            if d.kind.is_none() {
                d.kind = d.texts[CATEGORY].as_ref().and_then(|c| match c {
                    Txt::Old(i) => Kind::of_category(m.book.s(*i)),
                    Txt::New(s) => Kind::of_category(s),
                });
            }
            if d.texts[LEVEL].is_none() {
                // the first line below the file is the level it is listed under
                let mut up = node;
                while m.nodes[up as usize].depth > 1 && m.nodes[m.nodes[up as usize].parent as usize].tag == 53 {
                    up = m.nodes[up as usize].parent;
                }
                let top = &m.nodes[up as usize];
                if up != node && m.book.internal(top.kind) == "LcRevitLayer" && !m.name(up).starts_with('<') {
                    d.texts[LEVEL] = Some(Txt::Old(top.name));
                }
            }
        } else if let Some((kind, shape, from_ifc)) = plant {
            d.kind = Some(kind);
            d.src = if from_ifc { Src::Ifc } else { Src::Plant };
            let s = crate::nwplant::said(m, &pkeys, node, kind, from_ifc);
            d.texts[CATEGORY] = Some(Txt::Old(types.of(node)));
            d.texts[FAMILY] = s.family;
            d.texts[TYPE] = s.typ;
            d.texts[SIZE] = s.size;
            d.texts[MARK] = s.mark;
            d.kg = s.kg;
            // a length without its unit, and a section that stands: the shape tells
            if s.len > 0.0 || shape {
                if let Some((lo, hi)) = box_of(m, &order, first as u32, (i - first) as u32) {
                    let e = [0, 1, 2].map(|k| (hi[k] - lo[k]) * unit);
                    d.len = crate::nwplant::fit_length(s.len, (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt());
                    if shape && e[2] > 2.5 * e[0].max(e[1]) {
                        d.kind = Some(Kind::Column);
                    }
                }
            }
            // steel of only lines: a mark where steel brought in from elsewhere goes, nothing to
            // count (the line of a pipe still has its length)
            let lines = (first..i).all(|k| m.frags.get(order[k] as usize).and_then(|f| m.geos.recs.get(f.rec as usize)).is_some_and(|r| r.kind != nwd::RecKind::Tri));
            if lines && i > first && !d.kind.is_some_and(|k| k.is_service()) {
                d.kind = Some(Kind::Helper);
            }
        } else {
            // a drawing or another program: the layer sorts it, the block says what it is
            let layer = if x.parent != NONE { m.nodes[x.parent as usize].name } else { 0 };
            let mut what = x.name;
            if x.flags & 0x4_0000 != 0 {
                if let Some(c) = m.children(node).next() {
                    what = m.nodes[c as usize].name;
                }
            }
            d.kind = Some(Kind::of_names(m.book.s(layer), m.book.s(what)));
            // a box for a space kept free ("/AREA2_ACCESS"), as plant models have them
            if matches!(d.kind, Some(Kind::Equip | Kind::Other)) && crate::nwplant::is_space(m.book.s(x.name)) {
                d.kind = Some(Kind::Helper);
            }
            d.texts[CATEGORY] = Some(Txt::Old(layer));
            d.texts[TYPE] = Some(Txt::Old(if what == 0 { m.book.key_pair(x.kind).0 } else { what }));
        }
        drafts.push((node, first as u32, (i - first) as u32, d));
    }

    // storeys
    let mut levels: Vec<(String, f64)> = vec![];
    let data_tab = m.book.find("LcRevitData_Parameter").unwrap_or(NONE);
    let mut seen = HashSet::new();
    for (ti, tab) in m.book.tabs.iter().enumerate() {
        if tab.internal != data_tab {
            continue;
        }
        let (mut name, mut z) = (0, None);
        for p in m.book.tab_props(ti as u32) {
            match (wants[p.key as usize], p.v) {
                (Want::Name, PV::Str(s)) => name = s,
                (Want::Elevation, PV::Len(v)) => z = Some(v * unit),
                _ => {}
            }
        }
        if let Some(z) = z.filter(|z| name != 0 && z.is_finite() && seen.insert(name)) {
            levels.push((m.book.s(name).to_string(), z));
        }
    }
    levels.sort_by(|a, b| a.1.total_cmp(&b.1));

    let mut kinds = BTreeMap::new();
    let items: Vec<Item> = drafts
        .into_iter()
        .map(|(node, first, count, d)| {
            let kind = d.kind.unwrap_or(Kind::Other);
            *kinds.entry(kind).or_default() += 1;
            let mut s = [0u32; 8];
            for (k, x) in d.texts.into_iter().enumerate() {
                s[k] = match x {
                    None => 0,
                    Some(Txt::Old(i)) => i,
                    Some(Txt::New(x)) => m.book.put(&x),
                };
            }
            Item {
                node,
                kind,
                src: d.src,
                category: s[CATEGORY],
                family: s[FAMILY],
                typ: s[TYPE],
                size: s[SIZE],
                level: s[LEVEL],
                system: s[SYSTEM],
                mark: s[MARK],
                flow: s[FLOW],
                id: d.id,
                len: d.len,
                area: d.area,
                vol: d.vol,
                kg: d.kg,
                first,
                count,
            }
        })
        .collect();
    let lift = lift_of(m, &order, &items, &levels);
    for l in &mut levels {
        l.1 += lift;
    }
    Info { items, order, levels, lift, kinds, revit }
}

/// Things lying further than this (mm) from the rest of a model are strays.
pub const STRAY: f64 = 300_000.0;

fn item_box(m: &NwModel, order: &[u32], it: &Item) -> Option<([f64; 3], [f64; 3])> {
    box_of(m, order, it.first, it.count)
}

/// Box of the pieces `order[first..first + count]` in file units.
fn box_of(m: &NwModel, order: &[u32], first: u32, count: u32) -> Option<([f64; 3], [f64; 3])> {
    let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
    for k in first..first + count {
        let f = m.frags.get(*order.get(k as usize)? as usize)?;
        let (p, r) = (m.poses.get(f.pose as usize)?, m.geos.recs.get(f.rec as usize)?);
        for a in 0..3 {
            let (mut mid, mut ext) = (p.t[a], 0.0);
            for j in 0..3 {
                mid += p.m[j][a] as f64 * (r.lo[j] + r.hi[j]) as f64 * 0.5;
                ext += (p.m[j][a] as f64 * (r.hi[j] - r.lo[j]) as f64 * 0.5).abs();
            }
            lo[a] = lo[a].min(mid - ext);
            hi[a] = hi[a].max(mid + ext);
        }
    }
    (lo[0] <= hi[0] && lo.iter().chain(&hi).all(|v| v.is_finite())).then_some((lo, hi))
}

/// How far the shapes of a Revit model lie above the heights of their levels, in the units of
/// `levels`. Walls, columns and doors stand on their level and floors end on it, so most of
/// them are off by the same amount when the model was exported in survey coordinates.
fn lift_of(m: &NwModel, order: &[u32], items: &[Item], levels: &[(String, f64)]) -> f64 {
    let unit = m.unit_mm.unwrap_or(1.0);
    let heights: HashMap<u32, f64> = levels.iter().filter_map(|(n, z)| Some((m.book.find(n)?, *z))).collect();
    let mut d: Vec<f64> = items
        .iter()
        .filter_map(|it| {
            let top = match it.kind {
                Kind::Floor => true,
                Kind::Wall | Kind::Column | Kind::Door => false,
                _ => return None,
            };
            let z = heights.get(&it.level)?;
            let (lo, hi) = item_box(m, order, it)?;
            Some(if top { hi[2] } else { lo[2] } * unit - z)
        })
        .collect();
    let mm = if m.unit_mm.is_some() { 1.0 } else { guess_unit([0, 1, 2].map(|k| m.hi[k] - m.lo[k])) };
    if d.len() < 3 {
        // services only: they start at or a little above their level, so only a difference
        // larger than that tells of survey coordinates
        let mut d: Vec<f64> = items.iter().filter_map(|it| Some(item_box(m, order, it)?.0[2] * unit - heights.get(&it.level)?)).collect();
        if d.len() < 10 {
            return 0.0;
        }
        d.sort_by(f64::total_cmp);
        let low = d[d.len() / 20];
        return if (low * mm).abs() > 4500.0 { (low * mm / 10.0).round() * 10.0 / mm } else { 0.0 };
    }
    d.sort_by(f64::total_cmp);
    // the largest group of them that are no more than 100 mm apart
    let (mut most, mut at, mut j) = (0, 0, 0);
    for i in 0..d.len() {
        while (d[i] - d[j]) * mm > 100.0 {
            j += 1;
        }
        if i + 1 - j > most {
            (most, at) = (i + 1 - j, j);
        }
    }
    let lift = d[at + most / 2];
    // levels that fit, or no clear answer
    if (lift * mm).abs() < 500.0 || most * 10 < d.len() * 3 {
        return 0.0;
    }
    lift
}

/// The box around most of some boxes: those whose middles lie more than `margin`, and more
/// than twice the size of the whole, away from the middle 90 % of them are left out.
pub fn main_part(boxes: &[([f64; 3], [f64; 3])], margin: f64) -> Option<([f64; 3], [f64; 3])> {
    let n = boxes.len();
    let mut keep = [(f64::MIN, f64::MAX); 3];
    // a few things are all there is: none of them is a stray
    if n >= 20 {
        for (a, k) in keep.iter_mut().enumerate() {
            let mut c: Vec<f64> = boxes.iter().map(|b| (b.0[a] + b.1[a]) * 0.5).collect();
            c.sort_by(f64::total_cmp);
            let (p, q) = (c[n / 20], c[n - 1 - n / 20]);
            let m = ((q - p) * 2.0).max(margin);
            *k = (p - m, q + m);
        }
    }
    let mut r: Option<([f64; 3], [f64; 3])> = None;
    for (lo, hi) in boxes {
        if (0..3).any(|a| !(keep[a].0..=keep[a].1).contains(&((lo[a] + hi[a]) * 0.5))) {
            continue;
        }
        let x = r.get_or_insert((*lo, *hi));
        for a in 0..3 {
            x.0[a] = x.0[a].min(lo[a]);
            x.1[a] = x.1[a].max(hi[a]);
        }
    }
    r
}

/// Files made in other units, put together: Navisworks scales each one to the unit of the
/// whole when it puts them together, and then they lie on one another, as they should. Only a
/// file that lies apart from those of another unit may have been given a wrong unit (a model
/// in feet taken for metres lies 3.28 times as far from the origin).
fn units_line_up(m: &NwModel, info: &Info) -> bool {
    let mm = m.unit_mm.unwrap_or_else(|| guess_unit([0, 1, 2].map(|k| m.hi[k] - m.lo[k])));
    let mut parts = vec![];
    for s in m.sources.iter().filter(|s| nwd::unit_of_code(s.unit).is_some()) {
        let end = m.nodes.get(s.node as usize).map_or(s.node, |n| n.end);
        let boxes: Vec<_> = info.items.iter().filter(|it| (s.node..end).contains(&it.node)).filter_map(|it| item_box(m, &info.order, it)).collect();
        // too little to tell where it lies
        if boxes.len() < 20 {
            continue;
        }
        if let Some((lo, hi)) = main_part(&boxes, STRAY / mm) {
            parts.push((s.unit, lo, hi));
        }
    }
    let meet = |a: &([f64; 3], [f64; 3]), b: &([f64; 3], [f64; 3])| (0..2).all(|k| a.0[k] <= b.1[k] && b.0[k] <= a.1[k]);
    parts.iter().all(|a| parts.iter().filter(|b| b.0 != a.0).all(|b| meet(&(a.1, a.2), &(b.1, b.2))))
}

/// See `Loaded::twins`: the same kind and name at the same place (to 5 mm), or the same steel
/// from a plant program and from IFC at the same place; the one from IFC has its weight.
fn twins_of(f: &Loaded) -> Vec<u32> {
    let items = &f.info.items;
    let mut out = vec![NONE; items.len()];
    let step = 5.0 / f.unit_mm().max(1e-9);
    let boxes: Vec<Option<[i64; 6]>> = items
        .iter()
        .map(|it| {
            let (lo, hi) = f.item_box(it).filter(|_| it.kind != Kind::Helper)?;
            let r = |v: f64| (v / step).round() as i64;
            Some([r(lo[0]), r(lo[1]), r(lo[2]), r(hi[0]), r(hi[1]), r(hi[2])])
        })
        .collect();
    let mut first: HashMap<(Kind, &str, [i64; 6]), u32> = HashMap::with_capacity(items.len());
    for (i, it) in items.iter().enumerate() {
        let Some(b) = boxes[i] else { continue };
        let k = *first.entry((it.kind, f.m.name(it.node), b)).or_insert(i as u32);
        if k != i as u32 {
            out[i] = k;
        }
    }
    // a section standing upright is a column in one program and a beam in the other
    let group = |k: Kind| if k == Kind::Column { Kind::Beam } else { k };
    let mut ifc: HashMap<(Kind, [i64; 6]), u32> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        if let (Src::Ifc, Some(b)) = (it.src, boxes[i]) {
            ifc.entry((group(it.kind), b)).or_insert(i as u32);
        }
    }
    if !ifc.is_empty() {
        for (i, it) in items.iter().enumerate() {
            if let (Src::Plant, Some(b), NONE) = (it.src, boxes[i], out[i]) {
                if let Some(k) = ifc.get(&(group(it.kind), b)) {
                    out[i] = *k;
                }
            }
        }
    }
    out
}

/// "600 mmx400 mm" → "600×400", "40 mmø" → "Ø40", "300ø-250ø" → "Ø300-Ø250"
fn tidy_size(s: &str) -> String {
    let s = s.replace(" mm", "").replace("mm", "").replace(['ø', 'φ', '⌀'], "Ø");
    s.split('-')
        .map(|p| {
            let p = p.trim();
            match p.strip_suffix('Ø') {
                Some(d) => format!("Ø{}", d.trim()),
                None => p.replace(['x', 'X'], "×"),
            }
        })
        .collect::<Vec<_>>()
        .join("-")
}

// ---------------------------------------------------------------------------
// a link in its place
// ---------------------------------------------------------------------------

/// A linked model ready to be drawn. Built again when the link changes.
#[derive(Clone)]
pub struct Scene {
    pub link: NwLink,
    pub file: Arc<Loaded>,
    /// One for each number in `Info::order`
    pub parts: Arc<Vec<Part>>,
    /// Numbers of the parts that are shown
    pub shown: Vec<u32>,
    /// World position (mm) the parts are measured from
    pub org: [f64; 3],
    /// Box of each element in the world (mm)
    pub boxes: Arc<Vec<([f32; 3], [f32; 3])>>,
    /// Elements that were turned into elements of the project
    pub built: HashSet<u32>,
    /// Elements that are out of sight for a while
    pub temp: Option<Arc<HashSet<u32>>>,
    /// Parts of the tree that are off, as ranges of nodes in order
    pub gone: Vec<(u32, u32)>,
    /// Box of everything that is shown
    pub lo: [f32; 3],
    pub hi: [f32; 3],
    /// A number that changes with every new scene
    pub serial: u64,
}

impl NwLink {
    /// A link at the origin that shows everything one wants to see.
    pub fn new(path: &str, name: &str, unit_mm: f64) -> NwLink {
        NwLink {
            path: path.to_string(),
            name: name.to_string(),
            unit_mm,
            offset: [0.0; 3],
            rot_deg: 0.0,
            visible: true,
            plan: true,
            cut: cut_height(),
            systems: true,
            replace: true,
            file_hidden: true,
            // rooms are blocks of air, helper lines are no parts of the building
            hidden: vec![Kind::Room.key(), Kind::Helper.key()],
            twins: false,
        }
    }

    /// Switch a part of the tree on or off.
    pub fn show_node(&mut self, f: &Loaded, node: u32, on: bool) {
        let Some(end) = f.m.nodes.get(node as usize).map(|n| n.end) else { return };
        let around = |n: u32| n <= node && f.m.nodes[n as usize].end > node;
        if on && self.file_hidden {
            let own = f.hidden_in_file();
            if own.iter().any(|h| around(*h) || (node..end).contains(h)) {
                // from here on it is this link that says what is off
                self.file_hidden = false;
                self.hidden.extend(own.iter().map(|h| f.path_of(*h)));
            }
        }
        let mut whole = None;
        self.hidden.retain(|h| {
            if h.starts_with("kind:") {
                return true;
            }
            match f.node_at(h) {
                // inside the part: no longer of interest
                Some(n) if (node..end).contains(&n) => false,
                Some(n) if on && around(n) => {
                    whole = Some(whole.map_or(n, |w: u32| w.min(n)));
                    false
                }
                _ => true,
            }
        });
        if !on {
            self.hidden.push(f.path_of(node));
        } else if let Some(top) = whole {
            // something around it was off: everything else in there stays off
            let mut n = node;
            while n != top && n != 0 && n != NONE {
                let up = f.m.nodes[n as usize].parent;
                for c in f.m.children(up).filter(|c| *c != n) {
                    let p = f.path_of(c);
                    if !self.hidden.contains(&p) {
                        self.hidden.push(p);
                    }
                }
                n = up;
            }
        }
    }

    /// World position (mm) of a point of the file.
    pub fn to_world(&self, p: [f64; 3]) -> [f64; 3] {
        let (s, c) = self.rot_deg.to_radians().sin_cos();
        let q = [p[0] * self.unit_mm, p[1] * self.unit_mm, p[2] * self.unit_mm];
        [self.offset[0] + q[0] * c - q[1] * s, self.offset[1] + q[0] * s + q[1] * c, self.offset[2] + q[2]]
    }

    pub fn hides(&self, k: Kind) -> bool {
        let k = k.key();
        self.hidden.iter().any(|h| *h == k)
    }

    pub fn show_kind(&mut self, k: Kind, on: bool) {
        let key = k.key();
        self.hidden.retain(|h| *h != key);
        if !on {
            self.hidden.push(key);
        }
    }
}

impl Scene {
    /// Does this link put the model into the same place with the same colours?
    fn same_place(&self, l: &NwLink) -> bool {
        let o = &self.link;
        o.path == l.path && o.unit_mm == l.unit_mm && o.offset == l.offset && o.rot_deg == l.rot_deg && o.systems == l.systems
    }

    /// The same model in the same place, but other things shown.
    fn with(&self, link: &NwLink, built: HashSet<u32>, temp: Option<Arc<HashSet<u32>>>, serial: u64) -> Scene {
        let mut s = Scene { link: link.clone(), built, temp, serial, ..self.clone() };
        s.choose();
        s
    }

    pub fn build(link: &NwLink, file: &Arc<Loaded>, built: HashSet<u32>, temp: Option<Arc<HashSet<u32>>>, serial: u64) -> Scene {
        let m = &file.m;
        let mid = [0, 1, 2].map(|k| (m.lo[k] + m.hi[k]) * 0.5);
        let org = link.to_world(mid);
        let (s, c) = link.rot_deg.to_radians().sin_cos();
        let u = link.unit_mm;
        let (sf, cf, uf) = (s as f32, c as f32, u as f32);
        let turn = |v: [f32; 3]| [(v[0] * cf - v[1] * sf) * uf, (v[0] * sf + v[1] * cf) * uf, v[2] * uf];
        let mut parts = Vec::with_capacity(file.info.order.len());
        for (i, it) in file.info.items.iter().enumerate() {
            let class = if it.kind.is_service() { SERVICE } else { BUILDING };
            let colour = if link.systems { file.system_colour(it) } else { None };
            for k in it.first..it.first + it.count {
                let f = &m.frags[file.info.order[k as usize] as usize];
                let p = &m.poses[f.pose as usize];
                let d = [0, 1, 2].map(|k| (p.t[k] - mid[k]) * u);
                let [r, g, b, a] = f.rgba;
                let grey = r.max(g).max(b) - r.min(g).min(b) < 40;
                parts.push(Part {
                    rec: f.rec,
                    item: i as u32,
                    rgba: match colour {
                        Some([r, g, b]) if grey => [r, g, b, a],
                        _ => f.rgba,
                    },
                    m: p.m.map(turn),
                    t: [(d[0] * c - d[1] * s) as f32, (d[0] * s + d[1] * c) as f32, d[2] as f32],
                    class,
                });
            }
        }
        let boxes = file
            .info
            .items
            .iter()
            .map(|it| {
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for p in &parts[it.first as usize..(it.first + it.count) as usize] {
                    let r = &m.geos.recs[p.rec as usize];
                    let c = [0, 1, 2].map(|k| (r.lo[k] + r.hi[k]) * 0.5);
                    let h = [0, 1, 2].map(|k| (r.hi[k] - r.lo[k]) * 0.5);
                    for a in 0..3 {
                        let mid = p.m[0][a] * c[0] + p.m[1][a] * c[1] + p.m[2][a] * c[2] + p.t[a] + org[a] as f32;
                        let ext = (p.m[0][a] * h[0]).abs() + (p.m[1][a] * h[1]).abs() + (p.m[2][a] * h[2]).abs();
                        lo[a] = lo[a].min(mid - ext);
                        hi[a] = hi[a].max(mid + ext);
                    }
                }
                (lo, hi)
            })
            .collect();
        let mut out = Scene { link: link.clone(), file: file.clone(), parts: Arc::new(parts), shown: vec![], org, boxes: Arc::new(boxes), built, temp, gone: vec![], lo: [0.0; 3], hi: [0.0; 3], serial };
        out.choose();
        out
    }

    /// Is this node, or something around it, switched off in the tree?
    pub fn is_off(&self, node: u32) -> bool {
        inside(&self.gone, node)
    }

    /// Which parts are shown.
    fn choose(&mut self) {
        let f = &self.file;
        let off: HashSet<Kind> = Kind::ALL.into_iter().filter(|k| self.link.hides(*k)).collect();
        let mut gone: Vec<u32> = self.link.hidden.iter().filter(|h| !h.starts_with("kind:")).filter_map(|h| f.node_at(h)).collect();
        if self.link.file_hidden {
            gone.extend(f.hidden_in_file());
        }
        let mut gone: Vec<(u32, u32)> = gone.into_iter().map(|n| (n, f.m.nodes[n as usize].end)).collect();
        gone.sort_unstable();
        gone.dedup_by(|b, a| b.0 < a.1);
        let hides = |n: u32| inside(&gone, n);
        self.shown.clear();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for (i, it) in f.info.items.iter().enumerate() {
            let away = self.link.replace && self.built.contains(&(i as u32)) || self.temp.as_ref().is_some_and(|t| t.contains(&(i as u32)));
            if away || off.contains(&it.kind) || !gone.is_empty() && hides(it.node) {
                continue;
            }
            let before = self.shown.len();
            for k in it.first..it.first + it.count {
                if gone.is_empty() || !hides(f.m.frags[f.info.order[k as usize] as usize].node) {
                    self.shown.push(k);
                }
            }
            if self.shown.len() > before {
                for a in 0..3 {
                    lo[a] = lo[a].min(self.boxes[i].0[a]);
                    hi[a] = hi[a].max(self.boxes[i].1[a]);
                }
            }
        }
        if lo[0] > hi[0] {
            (lo, hi) = ([0.0; 3], [0.0; 3]);
        }
        self.lo = lo;
        self.hi = hi;
        self.gone = gone;
    }

    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    /// Is any part of this element shown?
    pub fn shows(&self, item: usize) -> bool {
        let Some(it) = self.file.info.items.get(item) else { return false };
        let a = self.shown.partition_point(|p| *p < it.first);
        self.shown.get(a).is_some_and(|p| *p < it.first + it.count)
    }
}

/// Is a node in one of these ranges (in order, none inside another)?
fn inside(gone: &[(u32, u32)], n: u32) -> bool {
    let i = gone.partition_point(|g| g.0 <= n);
    i > 0 && gone[i - 1].1 > n
}

/// Files that were read, and the links of the project in their places.
#[derive(Default)]
pub struct NwCache {
    files: HashMap<String, Result<Arc<Loaded>, String>>,
    /// Files that are being read
    jobs: HashMap<String, Job<Result<Loaded, String>>>,
    /// One for each link of the project; None while its file is read or missing
    pub scenes: Vec<Option<Arc<Scene>>>,
    /// Elements that are out of sight for a while, by the name of the link
    temp: HashMap<String, Arc<HashSet<u32>>>,
    serial: u64,
    /// The state of the project the scenes fit to
    rev: Option<u64>,
}

/// Something about a link that others have to know.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum News {
    /// Its file was read: this scene is the first one
    Read(usize),
    /// More or fewer of its elements stand in the project now
    Built(usize),
}

impl NwCache {
    /// The file of a link, read when it is needed for the first time. None while it is read.
    pub fn file(&mut self, path: &str) -> Option<Result<Arc<Loaded>, String>> {
        if let Some(r) = self.files.get(path) {
            return Some(r.clone());
        }
        let ko = !crate::i18n::is_english();
        let r = if let Some(name) = path.strip_prefix(crate::underlay::BUILTIN) {
            match crate::examples::builtin(name) {
                Some(d) => Loaded::read(&d).map(Arc::new).map_err(|e| e.text(ko)),
                None => Err(t("이 버전에는 없는 예제 모델입니다.", "This example model is not in this version.").to_string()),
            }
        } else if crate::platform::WEB || path.starts_with("web:") {
            Err(t("이 파일을 다시 선택해 주세요. 웹에서는 파일을 기억할 수 없습니다.", "Please pick this file again. A web page can't keep files.").to_string())
        } else {
            let job = self.jobs.entry(path.to_string()).or_insert_with(|| {
                let p = path.to_string();
                Job::new(move || {
                    let d = std::fs::read(Path::new(&p)).map_err(|e| format!("{} ({e})", if ko { "파일을 찾을 수 없습니다" } else { "The file is not there" }))?;
                    Loaded::read(&d).map_err(|e| e.text(ko))
                })
            });
            let out = job.poll()?;
            self.jobs.remove(path);
            out.unwrap_or_else(|| Err(stopped().to_string())).map(Arc::new)
        };
        self.files.insert(path.to_string(), r.clone());
        Some(r)
    }

    /// Is a file being read?
    pub fn busy(&self) -> bool {
        !self.jobs.is_empty()
    }

    /// Put in a file that was read elsewhere, in place of the one with the same path.
    pub fn put(&mut self, path: &str, f: Arc<Loaded>) {
        self.forget(path);
        self.files.insert(path.to_string(), Ok(f));
    }

    pub fn forget(&mut self, path: &str) {
        self.files.remove(path);
        self.jobs.remove(path);
        for s in &mut self.scenes {
            if s.as_ref().is_some_and(|s| s.link.path == path) {
                *s = None;
            }
        }
    }

    /// Bring the scenes up to date with the links of the project and with what was built from
    /// them. `rev` changes with every change of the project's elements.
    pub fn sync(&mut self, proj: &Project, rev: u64) -> Vec<News> {
        let links = &proj.nwlinks;
        let look = self.rev != Some(rev);
        self.rev = Some(rev);
        let mut news = vec![];
        self.scenes.resize_with(links.len(), || None);
        for (i, l) in links.iter().enumerate() {
            // a link that moved up in the list keeps its scene
            if !self.scenes[i].as_ref().is_some_and(|s| s.link == *l) {
                if let Some(k) = (i + 1..self.scenes.len()).find(|k| self.scenes[*k].as_ref().is_some_and(|s| s.link == *l)) {
                    self.scenes.swap(i, k);
                }
            }
            let temp = self.temp.get(&l.name).cloned();
            let old = self.scenes[i].clone();
            let first = old.as_ref().map_or(true, |s| s.link.path != l.path);
            if let Some(s) = old.filter(|s| s.same_place(l)) {
                let same = s.link == *l && s.temp.as_ref().map(Arc::as_ptr) == temp.as_ref().map(Arc::as_ptr);
                if same && !look {
                    continue;
                }
                let built = crate::nwbuild::built(proj, &l.name, &s.file);
                let more = built != s.built;
                if more {
                    news.push(News::Built(i));
                }
                if more || !same {
                    self.serial += 1;
                    self.scenes[i] = Some(Arc::new(s.with(l, built, temp, self.serial)));
                }
                continue;
            }
            self.scenes[i] = match self.file(&l.path) {
                Some(Ok(f)) => {
                    self.serial += 1;
                    if first {
                        news.push(News::Read(i));
                    }
                    let built = crate::nwbuild::built(proj, &l.name, &f);
                    Some(Arc::new(Scene::build(l, &f, built, temp, self.serial)))
                }
                _ => None,
            };
        }
        news
    }

    /// Put elements of a link out of sight for a while.
    pub fn hide_for_now(&mut self, link: &str, items: impl IntoIterator<Item = u32>) {
        let mut s: HashSet<u32> = self.temp.get(link).map(|s| (**s).clone()).unwrap_or_default();
        s.extend(items);
        self.temp.insert(link.to_string(), Arc::new(s));
    }

    /// Bring back everything that was put out of sight for a while.
    pub fn show_again(&mut self) {
        self.temp.clear();
    }

    /// Is something out of sight for a while?
    pub fn hides_for_now(&self) -> bool {
        !self.temp.is_empty()
    }

    /// Forget everything about the project that was open.
    pub fn clear(&mut self) {
        self.clear_keeping(&std::collections::HashSet::new());
    }

    /// Forget the project that was open, but keep the files read for `keep` (the links of
    /// the projects undo and redo can bring back: on the web they cannot be read again,
    /// studio-18).
    pub fn clear_keeping(&mut self, keep: &std::collections::HashSet<String>) {
        self.scenes.clear();
        self.jobs.clear();
        self.temp.clear();
        self.rev = None;
        // files are large: only those of the examples and the kept ones stay
        self.files.retain(|p, _| p.starts_with(crate::underlay::BUILTIN) || keep.contains(p));
    }

    pub fn scene(&self, i: usize) -> Option<&Arc<Scene>> {
        self.scenes.get(i)?.as_ref()
    }
}

/// Reading broke off without an answer.
pub fn stopped() -> &'static str {
    t("파일을 읽다가 멈췄습니다. 손상된 파일이거나 메모리가 부족할 수 있습니다.", "Reading the file broke off. It may be damaged, or there is not enough memory.")
}

/// Texts by how often they occur, for lists to choose from.
pub fn tally<'a>(it: impl Iterator<Item = &'a str>) -> Vec<(&'a str, usize)> {
    let mut m: FxMap<&str, usize> = Default::default();
    for s in it {
        *m.entry(s).or_default() += 1;
    }
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_are_known_in_both_languages() {
        for (s, k) in [
            ("Ducts", Kind::Duct),
            ("덕트", Kind::Duct),
            ("Flex Ducts", Kind::Duct),
            ("Duct Fittings", Kind::DuctFitting),
            ("덕트 피팅", Kind::DuctFitting),
            ("덕트 액세서리", Kind::DuctAccessory),
            ("Pipe Accessories", Kind::PipeAccessory),
            ("배관 부속품", Kind::PipeAccessory),
            ("Pipe Insulations", Kind::Insulation),
            ("배관", Kind::Pipe),
            ("Cable Tray Fittings", Kind::TrayFitting),
            ("케이블 트레이", Kind::Tray),
            ("전선관 피팅", Kind::ConduitFitting),
            ("Air Terminals", Kind::Terminal),
            ("에어 터미널", Kind::Terminal),
            ("Electrical Equipment", Kind::Panel),
            ("Electrical Fixtures", Kind::Device),
            ("조명 설비", Kind::Light),
            ("Walls", Kind::Wall),
            ("벽", Kind::Wall),
            ("Curtain Wall Mullions", Kind::Curtain),
            ("Structural Columns", Kind::Column),
            ("구조 기둥", Kind::Column),
            ("Structural Foundations", Kind::Foundation),
            ("Structural Rebar", Kind::Rebar),
            ("Rooms", Kind::Room),
            ("<Room Separation>", Kind::Helper),
            ("Center line", Kind::Helper),
            ("Windows", Kind::Window),
            ("문", Kind::Door),
        ] {
            assert_eq!(Kind::of_category(s), Some(k), "{s}");
        }
        assert_eq!(Kind::of_category("Generic Models"), None);
        assert_eq!(Kind::of_names("M-DUCT-SUPPLY", "3D Solid"), Kind::Duct);
        assert_eq!(Kind::of_names("0", "PUMP-01"), Kind::Equip);
    }

    #[test]
    fn values_are_written_the_short_way() {
        assert_eq!(quoted("Level \"Level 1\", #311"), "Level 1");
        assert_eq!(quoted("LevelType \"1/4\" Head\", #305"), "1/4\" Head");
        assert_eq!(quoted("plain"), "plain");
        assert_eq!(tidy_size("600 mmx400 mm"), "600×400");
        assert_eq!(tidy_size("40 mmø"), "Ø40");
        assert_eq!(tidy_size("300ø-250x250"), "Ø300-250×250");
    }

    #[test]
    fn a_stray_far_away_is_no_part_of_the_building() {
        // 100 pieces of a building 30 × 20 m, a wing 200 m away and a marker 3 km off
        let mut b: Vec<([f64; 3], [f64; 3])> = (0..100).map(|i| ([(i % 10) as f64 * 3000.0, (i / 10) as f64 * 2000.0, 0.0], [(i % 10) as f64 * 3000.0 + 500.0, (i / 10) as f64 * 2000.0 + 500.0, 3000.0])).collect();
        b.extend((0..8).map(|i| ([230_000.0 + i as f64 * 1000.0, 0.0, 0.0], [230_500.0 + i as f64 * 1000.0, 500.0, 3000.0])));
        b.push(([3_000_000.0, 0.0, 0.0], [3_001_000.0, 1000.0, 1000.0]));
        let (lo, hi) = main_part(&b, STRAY).unwrap();
        assert_eq!((lo, hi), ([0.0, 0.0, 0.0], [237_500.0, 18_500.0, 3000.0]));
        // a few things are all there is
        assert_eq!(main_part(&b[100..], STRAY).map(|r| r.1[0]), Some(3_001_000.0));
        assert_eq!(main_part(&[], STRAY), None);
    }

    #[test]
    fn a_model_without_a_unit_gets_the_size_of_a_building() {
        assert_eq!(guess_unit([1200.0, 700.0, 505.0]), 25.4);
        assert_eq!(guess_unit([24.0, 12.0, 9.0]), 1000.0);
        assert_eq!(guess_unit([48000.0, 20000.0, 9000.0]), 1.0);
        assert_eq!(guess_unit([0.0; 3]), 1.0);
    }
}
